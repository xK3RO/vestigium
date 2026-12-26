//! Finds source lines in the debug info (DWARF) that compilers put in a module.

use addr2line::Context;
use gimli::{Dwarf, EndianRcSlice, LittleEndian};
use std::collections::HashMap;
use std::rc::Rc;
use wasmparser::{Parser, Payload};

pub type Reader = EndianRcSlice<LittleEndian>;

#[derive(Default)]
pub struct SourceLines {
    /// Debug info counts from here, but the debugger counts from the start of
    /// the module.
    code_start: u32,
    context: Option<Context<Reader>>,
}

impl SourceLines {
    pub fn parse(bytecode: &[u8]) -> Self {
        let (code_start, dwarf) = load_dwarf(bytecode);
        Self {
            code_start,
            context: dwarf.and_then(Context::from_dwarf).ok(),
        }
    }

    /// Gives the file and line for an offset, like `/home/me/bank.rs:12`.
    pub fn get(&self, pc: u32) -> Option<String> {
        let address = pc.checked_sub(self.code_start)?;
        let location = self
            .context
            .as_ref()?
            .find_location(address.into())
            .ok()??;
        // line 0 means the compiler made this code itself
        let line = location.line.filter(|&line| line > 0)?;
        Some(format!("{}:{line}", location.file?))
    }
}

/// Reads the debug info, and where the module's code starts.
pub fn load_dwarf(bytecode: &[u8]) -> (u32, gimli::Result<Dwarf<Reader>>) {
    let mut code_start = 0;
    let mut sections = HashMap::new();
    for payload in Parser::new(0).parse_all(bytecode).flatten() {
        match payload {
            Payload::CodeSectionStart {
                unchecked_range, ..
            } => code_start = unchecked_range.start as u32,
            Payload::CustomSection(section) => {
                sections.insert(section.name(), section.data());
            }
            _ => {}
        }
    }
    let dwarf = Dwarf::load(|id| {
        let data = sections.get(id.name()).copied().unwrap_or_default();
        Ok(Reader::new(Rc::from(data), LittleEndian))
    });
    (code_start, dwarf)
}
