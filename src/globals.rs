//! Watches a WebAssembly global and prints each change to it.
//!
//! Globals have no watchpoints. But a module can only change one with a
//! `global.set` that names it, so a breakpoint on each of those does the job.

use crate::Args;
use crate::bytecodealliance::wasmtime::debuggee::{
    Debuggee, Event, Global, Instance, WasmType, WasmValue,
};
use crate::report::{Format, Report, Watched, Writer};
use crate::watch::{Places, resume, step};
use std::collections::HashSet;
use wasmparser::{ExternalKind, KnownCustom, Name, Operator, Parser, Payload};

/// How many steps to wait for another module before giving up.
const GIVE_UP: u32 = 10_000;

pub fn run(debuggee: &Debuggee, which: &str, args: &Args) -> Result<(), String> {
    let (instance, index, global) = find_global(debuggee, which)?;
    let module = instance.get_module(debuggee);
    let bytecode = module.bytecode().unwrap_or_default();
    let sets = find_sets(&bytecode, index);
    for &pc in &sets {
        module
            .add_breakpoint(debuggee, pc)
            .map_err(|e| format!("can't stop at offset {pc:#x}: {e:?}"))?;
    }

    let mut places = Places::default();
    let (mut value, format) = read(debuggee, &global)?;
    let format = args.format.unwrap_or(format);
    let mut report = Report::start(args.output, format, Watched::Global(index), &value);

    let at_set = || is_at_set(debuggee, &instance, &sets).unwrap_or(false);
    // The module may already be stopped at its first write.
    let mut event = if at_set() {
        Event::Breakpoint
    } else {
        resume(debuggee)?
    };
    loop {
        let writing = matches!(event, Event::Breakpoint) && at_set();
        if writing || matches!(event, Event::Complete) {
            let (now, _) = read(debuggee, &global)?;
            if now != value {
                report.change(&value, &now, &Writer::Host);
                value = now;
            }
        }
        match event {
            Event::Complete => break,
            Event::Trap => report.trap(&places.current_place(debuggee)),
            Event::Breakpoint if writing => {
                // We stop just before the write, so step over it.
                let place = places.current_place(debuggee);
                event = step(debuggee)?;
                let (now, _) = read(debuggee, &global)?;
                report.change(&value, &now, &place);
                value = now;
                // The next instruction can be a write too, or the end.
                if !matches!(event, Event::Breakpoint) || at_set() {
                    continue;
                }
            }
            _ => {}
        }
        event = resume(debuggee)?;
    }
    report.end(&value);
    Ok(())
}

fn find_global(debuggee: &Debuggee, which: &str) -> Result<(Instance, u32, Global), String> {
    let mut known = Vec::new();
    let found = find_in_modules(debuggee, |instance, bytecode| {
        let names = names(bytecode);
        let index = find_index(&names, which);
        known.extend(names.into_iter().map(|(name, _)| name));
        let global = instance.get_global(debuggee, index?).ok()?;
        Some((index?, global))
    })?;
    if let Some((instance, (index, global))) = found {
        return Ok((instance, index, global));
    }
    Err(match known[..] {
        [] => format!("can't find the global '{which}'. No global has a name, so use a number"),
        _ => format!(
            "can't find the global '{which}'. The names are: {}",
            known.join(", ")
        ),
    })
}

/// Steps until the program starts a module where `find` gives something. A
/// program can be made of several modules, and they start one after another.
pub fn find_in_modules<T>(
    debuggee: &Debuggee,
    mut find: impl FnMut(&Instance, &[u8]) -> Option<T>,
) -> Result<Option<(Instance, T)>, String> {
    let mut checked = 0;
    let mut steps = 0;
    while steps < GIVE_UP {
        for instance in debuggee.all_instances().into_iter().skip(checked) {
            checked += 1;
            steps = 0;
            let bytecode = instance.get_module(debuggee).bytecode();
            if let Some(found) = find(&instance, &bytecode.unwrap_or_default()) {
                return Ok(Some((instance, found)));
            }
        }
        if matches!(step(debuggee)?, Event::Complete) {
            break;
        }
        steps += 1;
    }
    Ok(None)
}

/// Another instance of the same module has its own globals, so it doesn't count.
fn is_at_set(debuggee: &Debuggee, instance: &Instance, sets: &HashSet<u32>) -> Option<bool> {
    let frame = debuggee.exit_frames().into_iter().next()?;
    let running = frame.get_instance(debuggee).ok()?;
    let pc = frame.get_pc(debuggee).ok()?;
    Some(running.unique_id() == instance.unique_id() && sets.contains(&pc))
}

fn read(debuggee: &Debuggee, global: &Global) -> Result<(Vec<u8>, Format), String> {
    let value = global
        .get(debuggee)
        .map_err(|e| format!("can't read the global: {e:?}"))?;
    to_bytes(&value).ok_or("the global holds a reference, not a number".into())
}

pub fn to_bytes(value: &WasmValue) -> Option<(Vec<u8>, Format)> {
    match value.get_type() {
        WasmType::WasmI32 => Some((value.unwrap_i32().to_le_bytes().into(), Format::Unsigned)),
        WasmType::WasmI64 => Some((value.unwrap_i64().to_le_bytes().into(), Format::Unsigned)),
        WasmType::WasmF32 => Some((value.unwrap_f32().to_le_bytes().into(), Format::Float)),
        WasmType::WasmF64 => Some((value.unwrap_f64().to_le_bytes().into(), Format::Float)),
        WasmType::WasmV128 => Some((value.unwrap_v128(), Format::Unsigned)),
        _ => None,
    }
}

/// Finds a global by its name, or else by its number.
fn find_index(names: &[(String, u32)], which: &str) -> Option<u32> {
    let named = names.iter().find(|(name, _)| name == which);
    named.map(|(_, index)| *index).or(which.parse().ok())
}

/// Names come from the exports and the name section.
fn names(bytecode: &[u8]) -> Vec<(String, u32)> {
    let mut found = Vec::new();
    for payload in Parser::new(0).parse_all(bytecode).flatten() {
        match payload {
            Payload::ExportSection(exports) => {
                let exports = exports.into_iter().flatten();
                let globals = exports.filter(|export| export.kind == ExternalKind::Global);
                found.extend(globals.map(|export| (export.name.to_string(), export.index)));
            }
            Payload::CustomSection(section) => {
                if let KnownCustom::Name(subsections) = section.as_known() {
                    for subsection in subsections.into_iter().flatten() {
                        if let Name::Global(globals) = subsection {
                            let globals = globals.into_iter().flatten();
                            found.extend(globals.map(|g| (g.name.to_string(), g.index)));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    found.sort();
    found.dedup();
    found
}

/// The offset of every `global.set` for this global.
fn find_sets(bytecode: &[u8], index: u32) -> HashSet<u32> {
    let mut sets = HashSet::new();
    for payload in Parser::new(0).parse_all(bytecode).flatten() {
        if let Payload::CodeSectionEntry(body) = payload
            && let Ok(operators) = body.get_operators_reader()
        {
            for (operator, offset) in operators.into_iter_with_offsets().flatten() {
                if matches!(operator, Operator::GlobalSet { global_index } if global_index == index)
                {
                    sets.insert(offset as u32);
                }
            }
        }
    }
    sets
}
