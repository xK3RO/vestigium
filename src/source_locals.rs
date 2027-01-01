//! Watches a local variable by its name in the source code, through all of its
//! function's calls.
//!
//! Without optimization, compilers keep such a variable in memory. Every call
//! gets a new piece of memory, its frame, and a WebAssembly local says where
//! that starts. So the watchpoint has to move whenever a call starts or ends.

use crate::Args;
use crate::bytecodealliance::wasmtime::debuggee::{Debuggee, Event, Frame, Instance};
use crate::locals::{find_instructions, top_of_stack, writes_local};
use crate::report::{Report, Watched};
use crate::variables::FrameVariable;
use crate::watch::{Places, Watch, resume};
use std::collections::HashSet;
use wasmparser::Operator;

/// Where the program has to stop in the function.
struct Stops {
    /// The frame's place in memory gets known here.
    starts: HashSet<u32>,
    ends: HashSet<u32>,
}

impl Stops {
    fn find(bytecode: &[u8], function: u32, base_local: u32) -> Self {
        let starts = find_instructions(bytecode, function, |operator, _| {
            writes_local(operator, base_local)
        });
        let ends = find_instructions(bytecode, function, |operator, is_last| {
            is_last
                || matches!(
                    operator,
                    Operator::Return
                        | Operator::ReturnCall { .. }
                        | Operator::ReturnCallIndirect { .. }
                )
        });
        Self { starts, ends }
    }
}

pub fn run(
    debuggee: &Debuggee,
    instance: &Instance,
    function: u32,
    variable: FrameVariable,
    args: &Args,
) -> Result<(), String> {
    let module = instance.get_module(debuggee);
    let memory = instance
        .get_memory(debuggee, 0)
        .map_err(|e| format!("can't find the function's memory: {e:?}"))?;
    let stops = Stops::find(
        &module.bytecode().unwrap_or_default(),
        function,
        variable.base_local,
    );
    for &pc in stops.starts.iter().chain(&stops.ends) {
        module
            .add_breakpoint(debuggee, pc)
            .map_err(|e| format!("can't stop at offset {pc:#x}: {e:?}"))?;
    }
    let len = args.len.or(variable.at.size).unwrap_or(4);
    let format = args.format.unwrap_or(variable.at.format);

    // Another instance of the same module can stop here too, but doesn't count.
    let stopped_at = || -> Option<(Frame, u32)> {
        let frame = debuggee.exit_frames().into_iter().next()?;
        let running = frame.get_instance(debuggee).ok()?;
        let pc = frame.get_pc(debuggee).ok()?;
        (running.unique_id() == instance.unique_id()).then_some((frame, pc))
    };
    let mut places = Places::default();
    // The calls that haven't ended yet, the newest one last.
    let mut calls: Vec<Watch> = Vec::new();
    let mut history: Option<(Report, Vec<u8>)> = None;
    let mut event = resume(debuggee)?;
    while !matches!(event, Event::Complete) {
        if matches!(event, Event::Watchpoint(_) | Event::Breakpoint)
            && let (Some(call), Some((report, value))) = (calls.last(), &mut history)
        {
            call.check_host(value, report)?;
        }
        match event {
            Event::Watchpoint(hit) => {
                if let (Some(call), Some((report, value))) = (calls.last(), &mut history) {
                    event = call.write(&hit, value, report, &mut places)?;
                    continue;
                }
            }
            Event::Trap => {
                if let Some((report, _)) = &mut history {
                    report.trap(&places.current_place(debuggee));
                }
            }
            Event::Breakpoint => match stopped_at() {
                Some((frame, pc)) if stops.starts.contains(&pc) => {
                    if let Some(call) = calls.last() {
                        call.stop()?;
                    }
                    let base = to_address(&top_of_stack(debuggee, &frame)?)?;
                    let call = Watch::start(debuggee, &memory, base + variable.at.addr, len)?;
                    let now = call.read()?;
                    match &mut history {
                        Some((report, value)) => {
                            report.call(&now);
                            *value = now;
                        }
                        None => {
                            let watched = Watched::Address(call.addr);
                            let report = Report::start(args.output, format, watched, &now);
                            history = Some((report, now));
                        }
                    }
                    calls.push(call);
                }
                Some((_, pc)) if stops.ends.contains(&pc) => {
                    if let Some(call) = calls.pop() {
                        call.stop()?;
                    }
                    if let (Some(call), Some((report, value))) = (calls.last(), &mut history) {
                        call.watch()?;
                        *value = call.read()?;
                        report.back(value);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        event = resume(debuggee)?;
    }
    let (report, value) = history.ok_or("the program never called that function")?;
    report.end(&value);
    Ok(())
}

fn to_address(bytes: &[u8]) -> Result<u64, String> {
    match *bytes {
        [a, b, c, d] => Ok(u32::from_le_bytes([a, b, c, d]).into()),
        [a, b, c, d, e, f, g, h] => Ok(u64::from_le_bytes([a, b, c, d, e, f, g, h])),
        _ => Err("the function's frame has no address".into()),
    }
}
