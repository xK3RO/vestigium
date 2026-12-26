//! Watches a range of memory and prints each change to it.

use crate::bytecodealliance::wasmtime::debuggee::{
    Debuggee, Event, EventFuture, Memory, ResumptionValue,
};
use crate::lines::SourceLines;
use crate::names::FunctionNames;
use crate::report::{Place, Report, Writer};
use std::collections::HashMap;

pub fn run(debuggee: &Debuggee, addr: u64, len: u64, json: bool) -> Result<(), String> {
    let Some(memory) = find_memory(debuggee)? else {
        return Err("the program ended without creating a memory".into());
    };
    memory
        .add_watchpoint(debuggee, addr, len)
        .map_err(|e| format!("can't watch address {addr}: {e:?}"))?;

    let read = || {
        memory
            .get_bytes(debuggee, addr, len)
            .map_err(|e| format!("can't read address {addr}: {e:?}"))
    };
    let mut places = Places::default();
    let mut value = read()?;
    let mut report = Report::start(json, addr, &value);

    let mut event = resume(debuggee)?;
    loop {
        // Watchpoints only see writes by the program itself. If the value
        // moved since the last stop, the host wrote it.
        if matches!(event, Event::Watchpoint(_) | Event::Complete) {
            let now = read()?;
            if now != value {
                report.change(&value, &now, &Writer::Host);
                value = now;
            }
        }
        match event {
            Event::Watchpoint(_) => {
                // We stop just before the write, so step over it to see
                // the new value.
                let place = places.current_place(debuggee);
                event = step(debuggee)?;
                if matches!(event, Event::Complete) {
                    return Err("the program ended in the middle of a write".into());
                }
                if matches!(event, Event::Trap) {
                    continue;
                }
                let now = read()?;
                report.change(&value, &now, &place);
                value = now;
                // The step can stop on the next watched write. If so,
                // handle that one before moving on.
                if matches!(event, Event::Breakpoint) {
                    event = resume(debuggee)?;
                }
            }
            Event::Complete => break,
            Event::Trap => {
                report.trap(&places.current_place(debuggee));
                event = resume(debuggee)?;
            }
            _ => event = resume(debuggee)?,
        }
    }
    report.end(&value);
    Ok(())
}

/// Steps until the program has a memory, and returns the first one.
fn find_memory(debuggee: &Debuggee) -> Result<Option<Memory>, String> {
    loop {
        for instance in debuggee.all_instances() {
            if let Ok(memory) = instance.get_memory(debuggee, 0) {
                return Ok(Some(memory));
            }
        }
        if matches!(step(debuggee)?, Event::Complete) {
            return Ok(None);
        }
    }
}

fn resume(debuggee: &Debuggee) -> Result<Event, String> {
    let future = debuggee.continue_(ResumptionValue::Normal);
    EventFuture::finish(future, debuggee).map_err(|e| format!("can't continue: {e:?}"))
}

fn step(debuggee: &Debuggee) -> Result<Event, String> {
    let future = debuggee.single_step(ResumptionValue::Normal);
    EventFuture::finish(future, debuggee).map_err(|e| format!("can't step: {e:?}"))
}

/// Function names and source lines, read once per module.
#[derive(Default)]
struct Places {
    modules: HashMap<u64, (FunctionNames, SourceLines)>,
}

impl Places {
    /// Finds where the program is stopped.
    fn current_place(&mut self, debuggee: &Debuggee) -> Writer {
        self.try_current_place(debuggee)
            .map_or(Writer::Unknown, Writer::Program)
    }

    fn try_current_place(&mut self, debuggee: &Debuggee) -> Option<Place> {
        let frame = debuggee.exit_frames().into_iter().next()?;
        let func = frame.get_func_index(debuggee).ok()?;
        let pc = frame.get_pc(debuggee).ok()?;
        let module = frame.get_instance(debuggee).ok()?.get_module(debuggee);
        let (names, lines) = self.modules.entry(module.unique_id()).or_insert_with(|| {
            let bytes = module.bytecode().unwrap_or_default();
            (FunctionNames::parse(&bytes), SourceLines::parse(&bytes))
        });
        Some(Place {
            function: names.get(func),
            line: lines.get(pc),
            offset: pc,
        })
    }
}
