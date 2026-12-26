//! Finds global variables by name in a module's debug info.

use crate::lines::{Reader, load_dwarf};
use gimli::constants::{
    DW_AT_byte_size, DW_AT_count, DW_AT_location, DW_AT_name, DW_AT_type, DW_AT_upper_bound,
    DW_TAG_array_type, DW_TAG_variable,
};
use gimli::{AttributeValue, DebuggingInformationEntry, Dwarf, Operation, Unit, UnitOffset};

/// Gives the address of a variable, and its size if the debug info says.
pub fn find(bytecode: &[u8], name: &str) -> Result<(u64, Option<u64>), String> {
    let (_, dwarf) = load_dwarf(bytecode);
    let mut found = dwarf
        .and_then(|dwarf| find_all(&dwarf, name))
        .map_err(|e| format!("can't read the debug info: {e}"))?;
    found.sort();
    found.dedup();
    match found[..] {
        [variable] => Ok(variable),
        [] => Err(format!(
            "no global variable is called '{name}'. Was the program compiled with -g?"
        )),
        _ => {
            let places: Vec<String> = found.iter().map(|(addr, _)| addr.to_string()).collect();
            let places = places.join(", ");
            Err(format!(
                "several variables are called '{name}', at {places}. Give one of these addresses"
            ))
        }
    }
}

fn find_all(dwarf: &Dwarf<Reader>, name: &str) -> gimli::Result<Vec<(u64, Option<u64>)>> {
    let mut found = Vec::new();
    let mut headers = dwarf.units();
    while let Some(header) = headers.next()? {
        let unit = dwarf.unit(header)?;
        let mut entries = unit.entries();
        while let Some(entry) = entries.next_dfs()? {
            if entry.tag() == DW_TAG_variable
                && has_name(dwarf, &unit, entry, name)
                && let Some(addr) = address(&unit, entry)
            {
                found.push((addr, size(&unit, entry)));
            }
        }
    }
    Ok(found)
}

fn has_name(
    dwarf: &Dwarf<Reader>,
    unit: &Unit<Reader>,
    entry: &DebuggingInformationEntry<Reader>,
    name: &str,
) -> bool {
    let text = entry
        .attr_value(DW_AT_name)
        .and_then(|value| dwarf.attr_string(unit, value).ok());
    text.is_some_and(|text| text.bytes() == name.as_bytes())
}

/// Locals move around, so only variables with a fixed address count.
fn address(unit: &Unit<Reader>, entry: &DebuggingInformationEntry<Reader>) -> Option<u64> {
    let expression = entry.attr_value(DW_AT_location)?.exprloc_value()?;
    let mut operations = expression.operations(unit.encoding());
    match (operations.next().ok()??, operations.next().ok()?) {
        (Operation::Address { address }, None) => Some(address),
        _ => None,
    }
}

/// Follows the type until something has a size, since a typedef has none.
fn size(unit: &Unit<Reader>, entry: &DebuggingInformationEntry<Reader>) -> Option<u64> {
    let AttributeValue::UnitRef(offset) = entry.attr_value(DW_AT_type)? else {
        return None;
    };
    let kind = unit.entry(offset).ok()?;
    if let Some(size) = kind.attr_value(DW_AT_byte_size) {
        return size.udata_value();
    }
    let size = size(unit, &kind)?;
    match kind.tag() {
        DW_TAG_array_type => size.checked_mul(array_length(unit, offset)?),
        _ => Some(size),
    }
}

/// Multiplies the lengths of an array's dimensions.
fn array_length(unit: &Unit<Reader>, array: UnitOffset) -> Option<u64> {
    let mut tree = unit.entries_tree(Some(array)).ok()?;
    let mut dimensions = tree.root().ok()?.children();
    let mut length: u64 = 1;
    while let Some(dimension) = dimensions.next().ok()? {
        let entry = dimension.entry();
        let count = match entry.attr_value(DW_AT_count) {
            Some(count) => count.udata_value()?,
            None => entry.attr_value(DW_AT_upper_bound)?.udata_value()? + 1,
        };
        length = length.checked_mul(count)?;
    }
    Some(length)
}
