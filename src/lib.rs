//! Vestigium: a Wasmtime debugger plugin that lists every change to a value.

mod lines;
mod names;
mod report;
mod watch;

wit_bindgen::generate!({
    world: "bytecodealliance:wasmtime/debug-main",
    path: "wit",
    generate_all,
});

use bytecodealliance::wasmtime::debuggee::Debuggee;

struct Vestigium;
export!(Vestigium);

impl exports::bytecodealliance::wasmtime::debugger::Guest for Vestigium {
    fn debug(debuggee: &Debuggee, args: Vec<String>) {
        let result =
            parse_args(&args).and_then(|(addr, len, json)| watch::run(debuggee, addr, len, json));
        if let Err(message) = result {
            print_debugger_info(&message);
        }
    }
}

/// Reads `ADDRESS [LENGTH] [json]`. `args[0]` is the plugin's own name.
fn parse_args(args: &[String]) -> Result<(u64, u64, bool), String> {
    let addr = args.get(1).ok_or("give an address, like -D arg=1024")?;
    let json = args.last().is_some_and(|last| last == "json");
    let len = args.get(2).filter(|&len| len != "json");
    let len = len.map_or("4", String::as_str);
    let (addr, len) = (parse_number(addr)?, parse_number(len)?);
    if len == 0 {
        return Err("the length must be at least 1".into());
    }
    Ok((addr, len, json))
}

/// Accepts decimal, or hex starting with 0x.
fn parse_number(text: &str) -> Result<u64, String> {
    let parsed = match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("'{text}' is not a number"))
}
