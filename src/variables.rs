//! Finds global variables by name in a module's debug info.

use crate::lines::{Reader, load_dwarf};
use crate::report::Format;
use gimli::constants::{
    DW_AT_byte_size, DW_AT_count, DW_AT_data_member_location, DW_AT_encoding, DW_AT_location,
    DW_AT_name, DW_AT_type, DW_AT_upper_bound, DW_ATE_float, DW_ATE_signed, DW_ATE_signed_char,
    DW_TAG_array_type, DW_TAG_const_type, DW_TAG_enumeration_type, DW_TAG_member, DW_TAG_typedef,
    DW_TAG_variable, DW_TAG_volatile_type,
};
use gimli::{AttributeValue, DebuggingInformationEntry, Dwarf, Operation, Unit, UnitOffset};

/// Where a value is, and what its type says about it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Variable {
    pub addr: u64,
    pub size: Option<u64>,
    pub format: Format,
}

impl Variable {
    pub fn at(addr: u64) -> Self {
        Self {
            addr,
            size: None,
            format: Format::default(),
        }
    }
}

/// Finds what `path` names, like `BANK.accounts[2]`.
pub fn find(bytecode: &[u8], path: &str) -> Result<Variable, String> {
    let (name, steps) = parse_path(path)?;
    let (_, dwarf) = load_dwarf(bytecode);
    let mut found = dwarf
        .and_then(|dwarf| find_all(&dwarf, name, &steps))
        .map_err(|e| format!("can't read the debug info: {e}"))??;
    found.sort();
    found.dedup();
    match found[..] {
        [variable] => Ok(variable),
        [] => Err(format!(
            "no global variable is called '{name}'. Was the program compiled with -g?"
        )),
        _ => {
            let places: Vec<String> = found.iter().map(|v| v.addr.to_string()).collect();
            let places = places.join(", ");
            Err(format!(
                "several variables are called '{name}', at {places}. Give one of these addresses"
            ))
        }
    }
}

/// One move into a variable.
#[derive(Debug, PartialEq)]
enum Step {
    Field(String),
    Index(u64),
}

/// Splits `BANK.accounts[2]` into `BANK` and the steps `accounts` and 2.
fn parse_path(path: &str) -> Result<(&str, Vec<Step>), String> {
    let wrong = || format!("can't read '{path}'. Write it like NAME.field[2]");
    let end = path.find(['.', '[']).unwrap_or(path.len());
    let (name, mut rest) = path.split_at(end);
    let mut steps = Vec::new();
    while !rest.is_empty() {
        if let Some(text) = rest.strip_prefix('[') {
            let (index, after) = text.split_once(']').ok_or_else(wrong)?;
            steps.push(Step::Index(index.parse().map_err(|_| wrong())?));
            rest = after;
        } else {
            let text = rest.strip_prefix('.').ok_or_else(wrong)?;
            let (field, after) = text.split_at(text.find(['.', '[']).unwrap_or(text.len()));
            if field.is_empty() {
                return Err(wrong());
            }
            steps.push(Step::Field(field.into()));
            rest = after;
        }
    }
    Ok((name, steps))
}

/// The outer error is broken debug info, the inner one is a step that doesn't exist.
fn find_all(
    dwarf: &Dwarf<Reader>,
    name: &str,
    steps: &[Step],
) -> gimli::Result<Result<Vec<Variable>, String>> {
    let mut found = Vec::new();
    let mut headers = dwarf.units();
    while let Some(header) = headers.next()? {
        let unit = dwarf.unit(header)?;
        let mut entries = unit.entries();
        while let Some(entry) = entries.next_dfs()? {
            if entry.tag() == DW_TAG_variable
                && name_of(dwarf, &unit, entry).as_deref() == Some(name)
                && let Some(addr) = address(&unit, entry)
            {
                let spot = Spot::new(&unit, addr, type_of(entry));
                match steps
                    .iter()
                    .try_fold(spot, |spot, step| spot.take(dwarf, step))
                {
                    Ok(spot) => found.push(spot.variable()),
                    Err(message) => return Ok(Err(message)),
                }
            }
        }
    }
    Ok(Ok(found))
}

fn name_of(
    dwarf: &Dwarf<Reader>,
    unit: &Unit<Reader>,
    entry: &DebuggingInformationEntry<Reader>,
) -> Option<String> {
    let text = dwarf
        .attr_string(unit, entry.attr_value(DW_AT_name)?)
        .ok()?;
    Some(String::from_utf8_lossy(text.bytes()).into_owned())
}

fn type_of(entry: &DebuggingInformationEntry<Reader>) -> Option<UnitOffset> {
    match entry.attr_value(DW_AT_type)? {
        AttributeValue::UnitRef(offset) => Some(offset),
        _ => None,
    }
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

/// A place in memory and what the debug info says is there.
struct Spot<'a> {
    unit: &'a Unit<Reader>,
    addr: u64,
    /// The type, or the type of the items if `lengths` isn't empty.
    kind: Option<UnitOffset>,
    /// The lengths of an array's dimensions, outermost first.
    lengths: Vec<u64>,
}

impl<'a> Spot<'a> {
    fn new(unit: &'a Unit<Reader>, addr: u64, kind: Option<UnitOffset>) -> Self {
        let kind = kind.and_then(|kind| real_type(unit, kind));
        let array = kind.and_then(|kind| array_parts(unit, kind));
        let (kind, lengths) = match array {
            Some((item, lengths)) => (Some(item), lengths),
            None => (kind, Vec::new()),
        };
        Self {
            unit,
            addr,
            kind,
            lengths,
        }
    }

    fn take(self, dwarf: &Dwarf<Reader>, step: &Step) -> Result<Self, String> {
        match step {
            Step::Field(name) => self.field(dwarf, name),
            Step::Index(index) => self.item(*index),
        }
    }

    fn field(self, dwarf: &Dwarf<Reader>, name: &str) -> Result<Self, String> {
        let fields = match self.kind {
            Some(kind) if self.lengths.is_empty() => fields(dwarf, self.unit, kind),
            _ => Vec::new(),
        };
        if let Some((_, start, kind)) = fields.iter().find(|(field, ..)| field == name) {
            return Ok(Self::new(self.unit, self.addr + start, *kind));
        }
        let known: Vec<&str> = fields.iter().map(|(field, ..)| field.as_str()).collect();
        Err(match known[..] {
            [] => format!("there is no field '{name}', because that isn't a struct"),
            _ => format!(
                "there is no field '{name}'. The fields are: {}",
                known.join(", ")
            ),
        })
    }

    fn item(mut self, index: u64) -> Result<Self, String> {
        if self.lengths.is_empty() {
            return Err(format!("can't use [{index}], because that isn't an array"));
        }
        let length = self.lengths.remove(0);
        if index >= length {
            return Err(format!(
                "can't use [{index}], because the array has {length} items"
            ));
        }
        // What is left after removing one dimension is the size of one item.
        self.addr += index
            * self
                .size()
                .ok_or("the debug info has no size for the items")?;
        if self.lengths.is_empty() {
            return Ok(Self::new(self.unit, self.addr, self.kind));
        }
        Ok(self)
    }

    fn variable(&self) -> Variable {
        let base = self.kind.filter(|_| self.lengths.is_empty());
        let format = base.and_then(|kind| format_of(self.unit, kind));
        Variable {
            addr: self.addr,
            size: self.size(),
            format: format.unwrap_or_default(),
        }
    }

    fn size(&self) -> Option<u64> {
        let mut size = type_size(self.unit, self.kind?)?;
        for length in &self.lengths {
            size = size.checked_mul(*length)?;
        }
        Some(size)
    }
}

/// Skips over typedefs, const and volatile.
fn real_type(unit: &Unit<Reader>, kind: UnitOffset) -> Option<UnitOffset> {
    let entry = unit.entry(kind).ok()?;
    if [DW_TAG_typedef, DW_TAG_const_type, DW_TAG_volatile_type].contains(&entry.tag()) {
        return real_type(unit, type_of(&entry)?);
    }
    Some(kind)
}

fn format_of(unit: &Unit<Reader>, kind: UnitOffset) -> Option<Format> {
    let entry = unit.entry(kind).ok()?;
    if entry.tag() == DW_TAG_enumeration_type {
        // An enum is stored as a whole number.
        return format_of(unit, real_type(unit, type_of(&entry)?)?);
    }
    let encoding = entry.attr_value(DW_AT_encoding)?;
    let AttributeValue::Encoding(encoding) = encoding else {
        return None;
    };
    if [DW_ATE_signed, DW_ATE_signed_char].contains(&encoding) {
        return Some(Format::Signed);
    }
    (encoding == DW_ATE_float).then_some(Format::Float)
}

fn type_size(unit: &Unit<Reader>, kind: UnitOffset) -> Option<u64> {
    if let Some((item, lengths)) = array_parts(unit, kind) {
        let kind = Some(item);
        return Spot {
            unit,
            addr: 0,
            kind,
            lengths,
        }
        .size();
    }
    unit.entry(kind)
        .ok()?
        .attr_value(DW_AT_byte_size)?
        .udata_value()
}

/// Gives the type of an array's items, and the length of each dimension.
fn array_parts(unit: &Unit<Reader>, array: UnitOffset) -> Option<(UnitOffset, Vec<u64>)> {
    let entry = unit.entry(array).ok()?;
    if entry.tag() != DW_TAG_array_type {
        return None;
    }
    let item = real_type(unit, type_of(&entry)?)?;
    let mut tree = unit.entries_tree(Some(array)).ok()?;
    let mut dimensions = tree.root().ok()?.children();
    let mut lengths = Vec::new();
    while let Some(dimension) = dimensions.next().ok()? {
        let entry = dimension.entry();
        lengths.push(match entry.attr_value(DW_AT_count) {
            Some(count) => count.udata_value()?,
            None => entry.attr_value(DW_AT_upper_bound)?.udata_value()? + 1,
        });
    }
    Some((item, lengths))
}

/// The name, start and type of each field of a struct or union.
fn fields(
    dwarf: &Dwarf<Reader>,
    unit: &Unit<Reader>,
    kind: UnitOffset,
) -> Vec<(String, u64, Option<UnitOffset>)> {
    let mut found = Vec::new();
    let Ok(mut tree) = unit.entries_tree(Some(kind)) else {
        return found;
    };
    let Ok(root) = tree.root() else {
        return found;
    };
    let mut members = root.children();
    while let Ok(Some(member)) = members.next() {
        let entry = member.entry();
        if entry.tag() == DW_TAG_member
            && let Some(name) = name_of(dwarf, unit, entry)
        {
            // A union's fields have no start, because they are all at 0.
            let start = entry.attr_value(DW_AT_data_member_location);
            let start = start.and_then(|start| start.udata_value()).unwrap_or(0);
            found.push((name, start, type_of(entry)));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_into_steps() {
        let field = |name: &str| Step::Field(name.into());
        assert_eq!(parse_path("SCORE"), Ok(("SCORE", vec![])));
        assert_eq!(
            parse_path("BANK.accounts[2].total"),
            Ok((
                "BANK",
                vec![field("accounts"), Step::Index(2), field("total")]
            ))
        );
        assert_eq!(
            parse_path("G[1][0]"),
            Ok(("G", vec![Step::Index(1), Step::Index(0)]))
        );
    }

    #[test]
    fn broken_paths_are_refused() {
        for path in ["A.", "A..b", "A[", "A[x]", "A[1]b", "A[-1]"] {
            assert!(parse_path(path).is_err(), "{path}");
        }
    }
}
