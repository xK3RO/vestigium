//! Watches a range of memory and prints each change to it.

use crate::bytecodealliance::wasmtime::debuggee::{
    Debuggee, Event, EventFuture, Memory, Module, ResumptionValue, WatchpointHit,
};
use crate::lines::SourceLines;
use crate::names::FunctionNames;
use crate::report::{Place, Report, Watched, Writer};
use crate::variables::{self, Variable};
use crate::{Args, Target};
use std::collections::HashMap;

pub fn run(debuggee: &Debuggee, args: &Args) -> Result<(), String> {
    let Some((memory, module)) = find_memory(debuggee)? else {
        return Err("the program ended without creating a memory".into());
    };
    let found = match &args.target {
        Target::Address(addr) => Variable::at(*addr),
        Target::Variable(name) => variables::find(&module.bytecode().unwrap_or_default(), name)?,
        Target::Global(_) | Target::Local(_) => unreachable!("other files handle these"),
    };
    let len = args.len.or(found.size).unwrap_or(4);
    let format = args.format.unwrap_or(found.format);
    let watch = Watch::start(debuggee, &memory, found.addr, len)?;
    let mut places = Places::default();
    let mut value = watch.read()?;
    let mut report = Report::start(args.output, format, Watched::Address(found.addr), &value);

    let mut event = resume(debuggee)?;
    loop {
        if matches!(event, Event::Watchpoint(_) | Event::Complete) {
            watch.check_host(&mut value, &mut report)?;
        }
        event = match event {
            Event::Watchpoint(hit) => watch.write(&hit, &mut value, &mut report, &mut places)?,
            Event::Complete => break,
            Event::Trap => {
                report.trap(&places.current_place(debuggee));
                resume(debuggee)?
            }
            _ => resume(debuggee)?,
        }
    }
    report.end(&value);
    Ok(())
}

/// A watchpoint on some bytes of a memory.
pub struct Watch<'a> {
    debuggee: &'a Debuggee,
    memory: &'a Memory,
    pub addr: u64,
    len: u64,
    memory_size: u64,
}

impl<'a> Watch<'a> {
    pub fn start(
        debuggee: &'a Debuggee,
        memory: &'a Memory,
        addr: u64,
        len: u64,
    ) -> Result<Self, String> {
        let watch = Self {
            debuggee,
            memory,
            addr,
            len,
            memory_size: memory.size_bytes(debuggee),
        };
        watch.watch()?;
        Ok(watch)
    }

    pub fn watch(&self) -> Result<(), String> {
        self.memory
            .add_watchpoint(self.debuggee, self.addr, self.len)
            .map_err(|e| format!("can't watch address {}: {e:?}", self.addr))
    }

    pub fn stop(&self) -> Result<(), String> {
        self.memory
            .remove_watchpoint(self.debuggee, self.addr, self.len)
            .map_err(|e| format!("can't stop watching address {}: {e:?}", self.addr))
    }

    pub fn read(&self) -> Result<Vec<u8>, String> {
        self.memory
            .get_bytes(self.debuggee, self.addr, self.len)
            .map_err(|e| format!("can't read address {}: {e:?}", self.addr))
    }

    /// Watchpoints only see writes by the program itself. If the value moved
    /// since the last stop, the host wrote it.
    pub fn check_host(&self, value: &mut Vec<u8>, report: &mut Report) -> Result<(), String> {
        let now = self.read()?;
        if now != *value {
            report.change(value, &now, &Writer::Host);
            *value = now;
        }
        Ok(())
    }

    /// Reports a write that is about to happen, lets the program do it, and
    /// gives the next event.
    pub fn write(
        &self,
        hit: &WatchpointHit,
        value: &mut Vec<u8>,
        report: &mut Report,
        places: &mut Places,
    ) -> Result<Event, String> {
        let place = places.current_place(self.debuggee);
        if let Some(new) = predict(value, self.addr, hit, self.memory_size) {
            report.change(value, &new, &place);
            *value = new;
            return resume(self.debuggee);
        }
        // Step over the write to see the new value.
        let event = step(self.debuggee)?;
        if matches!(event, Event::Complete) {
            return Err("the program ended in the middle of a write".into());
        }
        if !matches!(event, Event::Trap) {
            let now = self.read()?;
            report.change(value, &now, &place);
            *value = now;
        }
        Ok(event)
    }
}

/// Works out the value after a write, which is much faster than stepping over
/// the write to look. Gives None if the debugger doesn't know the new bytes, or
/// if the write may not fit in the memory and would trap.
fn predict(value: &[u8], addr: u64, hit: &WatchpointHit, memory_size: u64) -> Option<Vec<u8>> {
    let written = hit.value.as_ref()?;
    if hit.address.checked_add(hit.len)? > memory_size {
        return None;
    }
    let mut new = value.to_vec();
    for (at, byte) in (hit.address..).zip(written) {
        // The write can start before the watched bytes, or end after them.
        let index = at.checked_sub(addr).and_then(|i| usize::try_from(i).ok());
        if let Some(watched) = index.and_then(|i| new.get_mut(i)) {
            *watched = *byte;
        }
    }
    Some(new)
}

/// Steps until the program has a memory. Returns the first one, and its module.
fn find_memory(debuggee: &Debuggee) -> Result<Option<(Memory, Module)>, String> {
    loop {
        for instance in debuggee.all_instances() {
            if let Ok(memory) = instance.get_memory(debuggee, 0) {
                return Ok(Some((memory, instance.get_module(debuggee))));
            }
        }
        if matches!(step(debuggee)?, Event::Complete) {
            return Ok(None);
        }
    }
}

pub fn resume(debuggee: &Debuggee) -> Result<Event, String> {
    let future = debuggee.continue_(ResumptionValue::Normal);
    EventFuture::finish(future, debuggee).map_err(|e| format!("can't continue: {e:?}"))
}

pub fn step(debuggee: &Debuggee) -> Result<Event, String> {
    let future = debuggee.single_step(ResumptionValue::Normal);
    EventFuture::finish(future, debuggee).map_err(|e| format!("can't step: {e:?}"))
}

/// Remembers what is slow to find: every question to the debugger waits for
/// another thread, and a loop writes from the same place many times.
#[derive(Default)]
pub struct Places {
    /// Function names and source lines, by module.
    modules: HashMap<u64, (FunctionNames, SourceLines)>,
    /// Places seen before, by instance and bytecode offset.
    seen: HashMap<(u64, u32), Place>,
}

impl Places {
    /// Finds where the program is stopped.
    pub fn current_place(&mut self, debuggee: &Debuggee) -> Writer {
        self.try_current_place(debuggee)
            .map_or(Writer::Unknown, Writer::Program)
    }

    fn try_current_place(&mut self, debuggee: &Debuggee) -> Option<Place> {
        let frame = debuggee.exit_frames().into_iter().next()?;
        let pc = frame.get_pc(debuggee).ok()?;
        let instance = frame.get_instance(debuggee).ok()?;
        let key = (instance.unique_id(), pc);
        if let Some(place) = self.seen.get(&key) {
            return Some(place.clone());
        }
        let func = frame.get_func_index(debuggee).ok()?;
        let module = instance.get_module(debuggee);
        let (names, lines) = self.modules.entry(module.unique_id()).or_insert_with(|| {
            let bytes = module.bytecode().unwrap_or_default();
            (FunctionNames::parse(&bytes), SourceLines::parse(&bytes))
        });
        let place = Place {
            function: names.get(func),
            line: lines.get(pc),
            offset: pc,
        };
        self.seen.insert(key, place.clone());
        Some(place)
    }
}
