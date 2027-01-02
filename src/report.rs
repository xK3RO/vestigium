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

/// What the history is about.
pub enum Watched {
    Address(u64),
    Global(u32),
    Local(u32),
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

/// How to read the bytes of a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Format {
    #[default]
    Unsigned,
    Signed,
    Float,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Format::Unsigned => "unsigned",
            Format::Signed => "signed",
            Format::Float => "float",
        }
    }

    /// Shows values that are the size of a number as one, and others as hex bytes.
    fn show(self, bytes: &[u8]) -> String {
        match (self, bytes) {
            (Format::Float, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]).to_string(),
            (Format::Float, &[a, b, c, d, e, f, g, h]) => {
                f64::from_le_bytes([a, b, c, d, e, f, g, h]).to_string()
            }
            (Format::Unsigned | Format::Signed, _) if matches!(bytes.len(), 1 | 2 | 4 | 8) => {
                self.show_whole(bytes)
            }
            _ => {
                let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
                hex.join(" ")
            }
        }
    }

    fn show_whole(self, bytes: &[u8]) -> String {
        let number = whole_number(bytes).unwrap_or_default();
        if self == Format::Unsigned {
            return number.to_string();
        }
        // Move the sign to the top bit and back, which copies it downwards.
        let unused = 64 - 8 * bytes.len();
        (((number << unused) as i64) >> unused).to_string()
    }
}

/// How to show a value, with the names that an enum gives its numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Style {
    pub format: Format,
    pub names: Vec<(u64, String)>,
}

impl From<Format> for Style {
    fn from(format: Format) -> Self {
        let names = Vec::new();
        Self { format, names }
    }
}

impl Style {
    fn show(&self, bytes: &[u8]) -> String {
        let number = self.format.show(bytes);
        match self.name_of(bytes) {
            Some(name) => format!("{name} ({number})"),
            None => number,
        }
    }

    fn name_of(&self, bytes: &[u8]) -> Option<&str> {
        let number = Some(whole_number(bytes)?);
        // A negative number has more bytes here than in memory.
        let named = self
            .names
            .iter()
            .find(|(named, _)| whole_number(&named.to_le_bytes()[..bytes.len()]) == number);
        named.map(|(_, name)| name.as_str())
    }

    /// The names for a value of this many bytes, by the number without its sign.
    fn names_json(&self, len: usize) -> String {
        if self.names.is_empty() || len > 8 {
            return String::new();
        }
        let names: Vec<String> = self
            .names
            .iter()
            .filter_map(|(number, name)| {
                let number = whole_number(&number.to_le_bytes()[..len])?;
                Some(format!(r#""{number}":{}"#, quote(name)))
            })
            .collect();
        format!(r#""names":{{{}}},"#, names.join(","))
    }
}

/// Reads up to 8 bytes as a number that is never negative.
fn whole_number(bytes: &[u8]) -> Option<u64> {
    let mut wide = [0; 8];
    wide.get_mut(..bytes.len())?.copy_from_slice(bytes);
    Some(u64::from_le_bytes(wide))
}

/// What to print.
#[derive(Clone, Copy, PartialEq)]
pub enum Output {
    History,
    Json,
    /// Only how often each place wrote the value.
    Summary,
}

pub struct Report {
    output: Output,
    style: Style,
    count: usize,
    /// The start of the JSON line. It is printed at the end, so that the
    /// program's own output can't land in the middle of it.
    line: String,
    writers: Writers,
}

impl Report {
    pub fn start(output: Output, style: Style, watched: Watched, value: &[u8]) -> Self {
        let (kind, place) = match watched {
            Watched::Address(addr) => ("address", addr),
            Watched::Global(index) => ("global", index.into()),
            Watched::Local(index) => ("local", index.into()),
        };
        let mut line = String::new();
        if output == Output::Json {
            line = format!(
                r#"{{"vestigium":1,"{kind}":{place},"type":"{}",{}"start":{value:?},"events":["#,
                style.format.name(),
                style.names_json(value.len())
            );
        } else {
            println!("{kind} {place}, {} bytes", value.len());
            println!("  start  {}", style.show(value));
        }
        let count = 0;
        Self {
            output,
            style,
            count,
            line,
            writers: Writers::default(),
        }
    }

    pub fn change(&mut self, from: &[u8], to: &[u8], writer: &Writer) {
        self.count += 1;
        match self.output {
            Output::Json => {
                self.add_event(&format!(r#""value":{to:?},{}"#, writer_json(writer)));
            }
            Output::History => {
                let (count, from, to) = (self.count, self.style.show(from), self.style.show(to));
                println!("  #{count}  {from} -> {to}  by {writer}");
            }
            Output::Summary => self.writers.add(writer.to_string(), self.count),
        }
    }

    /// A local's function was called, so it starts over.
    pub fn call(&mut self, value: &[u8]) {
        if self.output == Output::Json {
            self.add_event(&format!(r#""value":{value:?},"by":"call""#));
        } else if self.output == Output::History {
            println!("  a new call starts with {}", self.style.show(value));
        }
    }

    /// A call ended, and an earlier one that wasn't finished goes on.
    pub fn back(&mut self, value: &[u8]) {
        if self.output == Output::Json {
            self.add_event(&format!(r#""value":{value:?},"by":"return""#));
        } else if self.output == Output::History {
            println!("  back in an earlier call, at {}", self.style.show(value));
        }
    }

    pub fn trap(&mut self, writer: &Writer) {
        if self.output == Output::Json {
            self.add_event(&format!(r#""trap":true,{}"#, writer_json(writer)));
        } else {
            println!("  the program trapped in {writer}");
        }
    }

    pub fn end(self, value: &[u8]) {
        if self.output == Output::Json {
            println!("{}]}}", self.line);
        } else {
            println!("  end    {}", self.style.show(value));
            println!("writes: {}", self.count);
            print!("{}", self.writers);
        }
    }

    fn add_event(&mut self, fields: &str) {
        if self.line.ends_with('}') {
            self.line.push(',');
        }
        self.line.push_str(&format!("{{{fields}}}"));
    }
}

/// The places that wrote the value, in the order of their first write.
#[derive(Default)]
struct Writers(Vec<Count>);

struct Count {
    writer: String,
    writes: usize,
    first: usize,
    last: usize,
}

impl Writers {
    fn add(&mut self, writer: String, number: usize) {
        match self.0.iter_mut().find(|count| count.writer == writer) {
            Some(count) => {
                count.writes += 1;
                count.last = number;
            }
            None => self.0.push(Count {
                writer,
                writes: 1,
                first: number,
                last: number,
            }),
        }
    }
}

impl fmt::Display for Writers {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut counts: Vec<&Count> = self.0.iter().collect();
        counts.sort_by_key(|count| std::cmp::Reverse(count.writes));
        for count in counts {
            let (writes, writer, first) = (count.writes, &count.writer, count.first);
            write!(f, "  {writes} by {writer}, ")?;
            if writes == 1 {
                writeln!(f, "#{first}")?;
            } else {
                writeln!(f, "#{first} to #{}", count.last)?;
            }
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::Format::*;
    use super::{Style, Writers};

    #[test]
    fn enum_values_have_names() {
        let names = vec![(1, "Ready".into()), (-2i64 as u64, "Lost".into())];
        let style = Style {
            format: Signed,
            names,
        };
        assert_eq!(style.show(&1i32.to_le_bytes()), "Ready (1)");
        assert_eq!(style.show(&(-2i16).to_le_bytes()), "Lost (-2)");
        assert_eq!(style.show(&[7]), "7");
        assert_eq!(
            style.names_json(1),
            r#""names":{"1":"Ready","254":"Lost"},"#
        );
        assert_eq!(style.show(&[1; 9]), "01 01 01 01 01 01 01 01 01");
    }

    #[test]
    fn writers_are_counted_and_sorted() {
        let mut writers = Writers::default();
        for (number, name) in ["a", "b", "b", "c", "b"].into_iter().enumerate() {
            writers.add(name.into(), number + 1);
        }
        let expected = "  3 by b, #2 to #5\n  1 by a, #1\n  1 by c, #4\n";
        assert_eq!(writers.to_string(), expected);
    }

    #[test]
    fn numbers_keep_their_sign() {
        assert_eq!(Signed.show(&[0xff]), "-1");
        assert_eq!(Signed.show(&[0x7f]), "127");
        assert_eq!(Signed.show(&[0, 0x80]), "-32768");
        assert_eq!(Signed.show(&(-5i32).to_le_bytes()), "-5");
        assert_eq!(Signed.show(&i64::MIN.to_le_bytes()), i64::MIN.to_string());
        assert_eq!(Unsigned.show(&(-1i64).to_le_bytes()), u64::MAX.to_string());
    }

    #[test]
    fn decimals_and_other_sizes() {
        assert_eq!(Float.show(&0.1f32.to_le_bytes()), "0.1");
        assert_eq!(Float.show(&(-2.5f64).to_le_bytes()), "-2.5");
        assert_eq!(Float.show(&[1, 2]), "01 02");
        assert_eq!(Signed.show(&[1, 2, 255]), "01 02 ff");
    }
}
