//! Watches one of a function's WebAssembly locals, through all of its calls.
//!
//! Only `local.set` and `local.tee` change a local, and only inside its own
//! function. So this stops at each of those, and where the function starts.

use crate::Args;
use crate::bytecodealliance::wasmtime::debuggee::{Debuggee, Event, Frame, Instance};
use crate::globals::{find_in_modules, to_bytes};
use crate::names::FunctionNames;
use crate::report::{Format, Report, Watched};
use crate::source_locals;
use crate::suggest::did_you_mean;
use crate::variables::{self, FrameVariable};
use crate::watch::{Places, resume};
use std::collections::HashSet;
use wasmparser::{KnownCustom, Name, Operator, Parser, Payload};

/// What to look for, like `count` in the function `work`.
pub struct Wanted {
    pub function: String,
    pub local: String,
}

/// A local that was found, and where the program has to stop.
struct Local {
    /// Counts from the module's first own function, like the debugger does.
    function: u32,
    index: u32,
    start: u32,
    sets: HashSet<u32>,
}

enum Found {
    Local(Local),
    /// A variable from the source code, and its function.
    Variable(u32, FrameVariable),
}

pub fn run(debuggee: &Debuggee, wanted: &Wanted, args: &Args) -> Result<(), String> {
    let mut functions = Vec::new();
    let found = find_in_modules(debuggee, |_, bytecode| {
        functions.extend(FunctionNames::parse(bytecode).all());
        find(bytecode, wanted).transpose()
    })?;
    let (instance, found) = found.ok_or_else(|| {
        let name = &wanted.function;
        let suggestion = did_you_mean(functions, name);
        format!("can't find the function '{name}'.{suggestion}")
    })?;
    match found? {
        Found::Local(local) => run_local(debuggee, &instance, &local, args),
        Found::Variable(function, variable) => {
            source_locals::run(debuggee, &instance, function, variable, args)
        }
    }
}

fn run_local(
    debuggee: &Debuggee,
    instance: &Instance,
    local: &Local,
    args: &Args,
) -> Result<(), String> {
    let module = instance.get_module(debuggee);
    for &pc in local.sets.iter().chain([&local.start]) {
        module
            .add_breakpoint(debuggee, pc)
            .map_err(|e| format!("can't stop at offset {pc:#x}: {e:?}"))?;
    }

    // Another instance of the same module can stop here too, but doesn't count.
    let stopped_in = || {
        let frame = debuggee.exit_frames().into_iter().next()?;
        let running = frame.get_instance(debuggee).ok()?;
        let same = running.unique_id() == instance.unique_id()
            && frame.get_func_index(debuggee).ok()? == local.function;
        same.then_some(frame)
    };
    let mut places = Places::default();
    let mut history: Option<(Report, Vec<u8>)> = None;
    // The module may already be stopped at the function's start.
    let mut event = match stopped_in() {
        Some(_) => Event::Breakpoint,
        None => resume(debuggee)?,
    };
    while !matches!(event, Event::Complete) {
        match event {
            Event::Trap => {
                if let Some((report, _)) = &mut history {
                    report.trap(&places.current_place(debuggee));
                }
            }
            Event::Breakpoint => {
                if let Some(frame) = stopped_in() {
                    let (now, format) = read(debuggee, &frame, local.index)?;
                    let format = args.format.unwrap_or(format);
                    let pc = frame.get_pc(debuggee).unwrap_or_default();
                    let first = history.is_none();
                    let (report, value) = history.get_or_insert_with(|| {
                        let watched = Watched::Local(local.index);
                        (
                            Report::start(args.output, format, watched, &now),
                            now.clone(),
                        )
                    });
                    if pc == local.start {
                        // the first call is already in the report's first line
                        if !first {
                            report.call(&now);
                        }
                    } else if now != *value {
                        // Only this call can change its own local, so another
                        // call has ended since the last stop.
                        report.back(&now);
                    }
                    *value = now;
                    if local.sets.contains(&pc) {
                        let new = top_of_stack(debuggee, &frame)?;
                        report.change(value, &new, &places.current_place(debuggee));
                        *value = new;
                    }
                }
            }
            _ => {}
        }
        event = resume(debuggee)?;
    }
    let (report, value) = history.ok_or("the program never called that function")?;
    report.end(&value);
    Ok(())
}

fn read(debuggee: &Debuggee, frame: &Frame, index: u32) -> Result<(Vec<u8>, Format), String> {
    let locals = frame
        .get_locals(debuggee)
        .map_err(|e| format!("can't read the locals: {e:?}"))?;
    let local = locals.get(index as usize).ok_or("there is no such local")?;
    to_bytes(local).ok_or("the local holds a reference, not a number".into())
}

/// The value that is about to be written.
pub fn top_of_stack(debuggee: &Debuggee, frame: &Frame) -> Result<Vec<u8>, String> {
    let stack = frame
        .get_stack(debuggee)
        .map_err(|e| format!("can't read the stack: {e:?}"))?;
    let new = stack.last().and_then(to_bytes);
    Ok(new.ok_or("can't read the new value")?.0)
}

/// Gives None if this module doesn't have the function.
fn find(bytecode: &[u8], wanted: &Wanted) -> Result<Option<Found>, String> {
    let names = FunctionNames::parse(bytecode);
    let Some(function) = names.find(&wanted.function)? else {
        return Ok(None);
    };
    let known = local_names(bytecode, names.index(function));
    let named = known.iter().find(|(name, _)| *name == wanted.local);
    let index = named.map(|(_, index)| *index);
    let Some(index) = index.or(wanted.local.parse().ok()) else {
        let start = function_start(bytecode, function).ok_or("that function is empty")?;
        let (variable, mut names) = variables::find_in_function(bytecode, start, &wanted.local)?;
        if let Some(variable) = variable {
            return Ok(Some(Found::Variable(function, variable)));
        }
        names.extend(known.into_iter().map(|(name, _)| name));
        return Err(match names[..] {
            [] => format!(
                "can't find '{}' in that function. Was the program compiled with -g?",
                wanted.local
            ),
            _ => format!(
                "can't find the local '{}'. The names are: {}",
                wanted.local,
                names.join(", ")
            ),
        });
    };
    Ok(find_stops(bytecode, function, index).map(Found::Local))
}

fn local_names(bytecode: &[u8], function: u32) -> Vec<(String, u32)> {
    let mut found = Vec::new();
    for payload in Parser::new(0).parse_all(bytecode).flatten() {
        if let Payload::CustomSection(section) = payload
            && let KnownCustom::Name(subsections) = section.as_known()
        {
            for subsection in subsections.into_iter().flatten() {
                if let Name::Local(functions) = subsection {
                    let ours = functions
                        .into_iter()
                        .flatten()
                        .filter(|f| f.index == function);
                    let locals = ours.flat_map(|f| f.names.into_iter().flatten());
                    found.extend(locals.map(|local| (local.name.to_string(), local.index)));
                }
            }
        }
    }
    found
}

/// Finds where the function starts, and every instruction that writes the local.
fn find_stops(bytecode: &[u8], function: u32, index: u32) -> Option<Local> {
    let start = function_start(bytecode, function)?;
    let sets = find_instructions(bytecode, function, |operator, _| {
        writes_local(operator, index)
    });
    Some(Local {
        function,
        index,
        start,
        sets,
    })
}

fn function_start(bytecode: &[u8], function: u32) -> Option<u32> {
    let all = find_instructions(bytecode, function, |_, _| true);
    all.into_iter().min()
}

pub fn writes_local(operator: &Operator, index: u32) -> bool {
    matches!(operator, Operator::LocalSet { local_index } | Operator::LocalTee { local_index }
        if *local_index == index)
}

/// Gives the offsets of the instructions that `wanted` picks. It also gets
/// told whether an instruction is the function's last one.
pub fn find_instructions(
    bytecode: &[u8],
    function: u32,
    wanted: impl Fn(&Operator, bool) -> bool,
) -> HashSet<u32> {
    let bodies = Parser::new(0).parse_all(bytecode).flatten();
    let mut bodies = bodies.filter_map(|payload| match payload {
        Payload::CodeSectionEntry(body) => Some(body),
        _ => None,
    });
    let operators = bodies
        .nth(function as usize)
        .and_then(|body| body.get_operators_reader().ok());
    let mut operators = operators
        .into_iter()
        .flat_map(|reader| reader.into_iter_with_offsets().flatten())
        .peekable();
    let mut found = HashSet::new();
    while let Some((operator, offset)) = operators.next() {
        if wanted(&operator, operators.peek().is_none()) {
            found.insert(offset as u32);
        }
    }
    found
}
