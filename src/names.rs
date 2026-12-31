//! Finds function names in a module's exports and optional "name" section.

use rustc_demangle::demangle;
use std::collections::HashMap;
use wasmparser::{ExternalKind, KnownCustom, Name, Parser, Payload, TypeRef};

#[derive(Default)]
pub struct FunctionNames {
    /// Imported functions are numbered before the module's own.
    imported: u32,
    names: HashMap<u32, String>,
}

impl FunctionNames {
    pub fn parse(bytecode: &[u8]) -> Self {
        let mut result = Self::default();
        for payload in Parser::new(0).parse_all(bytecode).flatten() {
            match payload {
                Payload::ImportSection(imports) => {
                    let imports = imports.into_imports().flatten();
                    let functions = imports.filter(|i| matches!(i.ty, TypeRef::Func(_)));
                    result.imported = functions.count() as u32;
                }
                Payload::ExportSection(exports) => {
                    for export in exports.into_iter().flatten() {
                        if export.kind == ExternalKind::Func {
                            result.names.insert(export.index, export.name.to_string());
                        }
                    }
                }
                Payload::CustomSection(section) => {
                    if let KnownCustom::Name(subsections) = section.as_known() {
                        result.add_name_section(subsections);
                    }
                }
                _ => {}
            }
        }
        result
    }

    fn add_name_section(&mut self, subsections: wasmparser::NameSectionReader) {
        for subsection in subsections.into_iter().flatten() {
            if let Name::Function(functions) = subsection {
                for entry in functions.into_iter().flatten() {
                    self.names.insert(entry.index, entry.name.to_string());
                }
            }
        }
    }

    /// Finds one of the module's own functions by its name, or else by its number.
    pub fn find(&self, which: &str) -> Result<Option<u32>, String> {
        let mut found: Vec<u32> = self.names.keys().copied().collect();
        found.retain(|&index| index >= self.imported && self.name(index) == which);
        found.sort();
        match found[..] {
            [index] => Ok(Some(index - self.imported)),
            [] => {
                let index = which.parse::<u32>().ok();
                Ok(index.and_then(|index| index.checked_sub(self.imported)))
            }
            _ => Err(format!(
                "several functions are called '{which}'. Use one of these numbers: {found:?}"
            )),
        }
    }

    /// The module's own functions that have a name.
    pub fn all(&self) -> Vec<String> {
        let own = self.names.keys().filter(|&&index| index >= self.imported);
        own.map(|&index| self.name(index)).collect()
    }

    /// Turns the debugger's count into the module's own, which includes imports.
    pub fn index(&self, defined_index: u32) -> u32 {
        self.imported + defined_index
    }

    /// Names a function by its position among the module's own functions,
    /// which is how the debugger counts them.
    pub fn get(&self, defined_index: u32) -> String {
        self.name(self.index(defined_index))
    }

    fn name(&self, index: u32) -> String {
        match self.names.get(&index) {
            // Rust names are stored in an encoded form. Others stay the same.
            Some(name) => format!("{:#}", demangle(name)),
            None => format!("function {index}"),
        }
    }
}
