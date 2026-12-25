//! Watches a range of memory and prints each change to it.

use crate::bytecodealliance::wasmtime::debuggee::{
    Debuggee, Event, EventFuture, Memory, ResumptionValue,
};
use crate::lines::SourceLines;
use crate::names::FunctionNames;
use std::collections::HashMap;

pub fn run(debuggee: &Debuggee, addr: u64, len: u64) -> Result<(), String> {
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
    let mut count = 0;
    println!("address {addr}, {len} bytes");
    println!("  start  {}", show(&value));

    let mut event = resume(debuggee)?;
    loop {
        // Watchpoints only see writes by the program itself. If the value
        // moved since the last stop, the host wrote it.
        if matches!(event, Event::Watchpoint(_) | Event::Complete) {
            let now = read()?;
            if now != value {
                count += 1;
                println!(
                    "  #{count}  {} -> {}  by the host",
                    show(&value),
                    show(&now)
                );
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
                count += 1;
                println!("  #{count}  {} -> {}  by {place}", show(&value), show(&now));
                value = now;
                // The step can stop on the next watched write. If so,
                // handle that one before moving on.
                if matches!(event, Event::Breakpoint) {
                    event = resume(debuggee)?;
                }
            }
            Event::Complete => break,
            Event::Trap => {
                println!(
                    "  the program trapped in {}",
                    places.current_place(debuggee)
                );
                event = resume(debuggee)?;
            }
            _ => event = resume(debuggee)?,
        }
    }
    println!("  end    {}", show(&value));
    println!("writes: {count}");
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
    /// Describes where the program is stopped, like `deposit (offset 0x8c)`,
    /// or `deposit at bank.rs:12 (offset 0x8c)` if the module has debug info.
    fn current_place(&mut self, debuggee: &Debuggee) -> String {
        self.try_current_place(debuggee)
            .unwrap_or_else(|| "an unknown place".into())
    }

    fn try_current_place(&mut self, debuggee: &Debuggee) -> Option<String> {
        let frame = debuggee.exit_frames().into_iter().next()?;
        let func = frame.get_func_index(debuggee).ok()?;
        let pc = frame.get_pc(debuggee).ok()?;
        let module = frame.get_instance(debuggee).ok()?.get_module(debuggee);
        let (names, lines) = self.modules.entry(module.unique_id()).or_insert_with(|| {
            let bytes = module.bytecode().unwrap_or_default();
            (FunctionNames::parse(&bytes), SourceLines::parse(&bytes))
        });
        let line = lines.get(pc).map(|line| format!(" at {line}"));
        Some(format!(
            "{}{} (offset {pc:#x})",
            names.get(func),
            line.unwrap_or_default()
        ))
    }
}

/// Shows 1, 2, 4 and 8 byte values as whole numbers and others as hex bytes.
fn show(bytes: &[u8]) -> String {
    if matches!(bytes.len(), 1 | 2 | 4 | 8) {
        let mut wide = [0; 8];
        wide[..bytes.len()].copy_from_slice(bytes);
        return u64::from_le_bytes(wide).to_string();
    }
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    hex.join(" ")
}
