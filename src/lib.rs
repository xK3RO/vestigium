//! Vestigium: a Wasmtime debugger plugin that lists every change to a value.

mod globals;
mod lines;
mod locals;
mod names;
mod report;
mod source_locals;
mod suggest;
mod variables;
mod watch;

wit_bindgen::generate!({
    world: "bytecodealliance:wasmtime/debug-main",
    path: "wit",
    generate_all,
});

use bytecodealliance::wasmtime::debuggee::Debuggee;
use locals::Wanted;
use report::{Format, Output, Style};

struct Vestigium;
export!(Vestigium);

/// What to watch, from the command line.
struct Args {
    target: Target,
    /// How many bytes. If it is missing, the variable's own size is used, or 4.
    len: Option<u64>,
    /// How to read the bytes. If it is missing, the variable's type decides.
    format: Option<Format>,
    output: Output,
}

impl Args {
    /// A format from the command line wins over what the variable's type says.
    fn style(&self, found: impl Into<Style>) -> Style {
        self.format.map_or_else(|| found.into(), Style::from)
    }
}

enum Target {
    Address(u64),
    /// A name or a path, like `BANK.accounts[2]`.
    Variable(String),
    /// A WebAssembly global, by name or number.
    Global(String),
    /// A local of one function, or a variable in its source code.
    Local(Wanted),
}

impl exports::bytecodealliance::wasmtime::debugger::Guest for Vestigium {
    fn debug(debuggee: &Debuggee, args: Vec<String>) {
        let result = parse_args(&args).and_then(|args| match &args.target {
            Target::Global(which) => globals::run(debuggee, which, &args),
            Target::Local(wanted) => locals::run(debuggee, wanted, &args),
            _ => watch::run(debuggee, &args),
        });
        if let Err(message) = result {
            print_debugger_info(&message);
        }
    }
}

/// Reads `ADDRESS|NAME|global:NAME|local:FUNCTION:NAME [LENGTH] [signed|float|unsigned] [json|summary]`.
/// `args[0]` is the plugin's own name.
fn parse_args(args: &[String]) -> Result<Args, String> {
    let target = args
        .get(1)
        .ok_or("give an address or a variable, like -D arg=1024")?;
    let target = if target.starts_with(|c: char| c.is_ascii_digit()) {
        Target::Address(parse_number(target)?)
    } else if let Some(global) = target.strip_prefix("global:") {
        Target::Global(global.into())
    } else if let Some(local) = target.strip_prefix("local:") {
        // Rust names have colons too, so the local comes after the last one.
        let (function, local) = local
            .rsplit_once(':')
            .ok_or("write a local as local:FUNCTION:NAME, or with its number")?;
        Target::Local(Wanted {
            function: function.into(),
            local: local.into(),
        })
    } else {
        Target::Variable(target.clone())
    };
    let mut parsed = Args {
        target,
        len: None,
        format: None,
        output: Output::History,
    };
    for option in &args[2..] {
        match option.as_str() {
            "json" => parsed.output = Output::Json,
            "summary" => parsed.output = Output::Summary,
            "signed" => parsed.format = Some(Format::Signed),
            "unsigned" => parsed.format = Some(Format::Unsigned),
            "float" => parsed.format = Some(Format::Float),
            len => parsed.len = Some(parse_number(len)?),
        }
    }
    if parsed.len == Some(0) {
        return Err("the length must be at least 1".into());
    }
    Ok(parsed)
}

/// Accepts decimal, or hex starting with 0x.
fn parse_number(text: &str) -> Result<u64, String> {
    let parsed = match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("'{text}' is not a number"))
}
