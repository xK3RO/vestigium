//! Prints the history of a value, as text or as one line of JSON.

use std::fmt;

/// Where in the program something happened.
#[derive(Clone)]
pub struct Place {
    pub function: String,
    /// Like `/home/me/bank.rs:12`. Only known if the module has debug info.
    pub line: Option<String>,
    pub offset: u32,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.function)?;
        if let Some(line) = &self.line {
            write!(f, " at {line}")?;
        }
        write!(f, " (offset {:#x})", self.offset)
    }
}

pub enum Writer {
    Host,
    Program(Place),
    Unknown,
}

impl fmt::Display for Writer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Writer::Host => write!(f, "the host"),
            Writer::Program(place) => write!(f, "{place}"),
            Writer::Unknown => write!(f, "an unknown place"),
        }
    }
}

pub struct Report {
    json: bool,
    count: usize,
    /// The start of the JSON line. It is printed at the end, so that the
    /// program's own output can't land in the middle of it.
    line: String,
}

impl Report {
    pub fn start(json: bool, addr: u64, value: &[u8]) -> Self {
        let mut line = String::new();
        if json {
            line = format!(r#"{{"vestigium":1,"address":{addr},"start":{value:?},"events":["#);
        } else {
            println!("address {addr}, {} bytes", value.len());
            println!("  start  {}", show(value));
        }
        let count = 0;
        Self { json, count, line }
    }

    pub fn change(&mut self, from: &[u8], to: &[u8], writer: &Writer) {
        self.count += 1;
        if self.json {
            self.add_event(&format!(r#""value":{to:?},{}"#, writer_json(writer)));
        } else {
            let (count, from, to) = (self.count, show(from), show(to));
            println!("  #{count}  {from} -> {to}  by {writer}");
        }
    }

    pub fn trap(&mut self, writer: &Writer) {
        if self.json {
            self.add_event(&format!(r#""trap":true,{}"#, writer_json(writer)));
        } else {
            println!("  the program trapped in {writer}");
        }
    }

    pub fn end(self, value: &[u8]) {
        if self.json {
            println!("{}]}}", self.line);
        } else {
            println!("  end    {}", show(value));
            println!("writes: {}", self.count);
        }
    }

    fn add_event(&mut self, fields: &str) {
        if self.line.ends_with('}') {
            self.line.push(',');
        }
        self.line.push_str(&format!("{{{fields}}}"));
    }
}

fn writer_json(writer: &Writer) -> String {
    match writer {
        Writer::Host => r#""by":"host""#.into(),
        Writer::Unknown => r#""by":"unknown""#.into(),
        Writer::Program(place) => {
            let line = place.line.as_deref().map_or("null".into(), quote);
            let (function, offset) = (quote(&place.function), place.offset);
            format!(r#""by":"program","function":{function},"line":{line},"offset":{offset}"#)
        }
    }
}

/// Turns text into a JSON string.
fn quote(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => quoted.extend(['\\', c]),
            c if c < ' ' => quoted.push_str(&format!("\\u{:04x}", c as u32)),
            c => quoted.push(c),
        }
    }
    quoted + "\""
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
