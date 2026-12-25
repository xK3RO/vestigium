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

    /// Names a function by its position among the module's own functions,
    /// which is how the debugger counts them.
    pub fn get(&self, defined_index: u32) -> String {
        let index = self.imported + defined_index;
        match self.names.get(&index) {
            // Rust names are stored in an encoded form. Others stay the same.
            Some(name) => format!("{:#}", demangle(name)),
            None => format!("function {index}"),
        }
    }
}
