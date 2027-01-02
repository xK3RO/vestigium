//! Finds variables by name in a module's debug info.

use crate::lines::{Reader, load_dwarf};
use crate::report::{Format, Style};
use crate::suggest::did_you_mean;
use gimli::constants::{
    DW_AT_byte_size, DW_AT_const_value, DW_AT_count, DW_AT_data_member_location, DW_AT_decl_line,
    DW_AT_discr_value, DW_AT_encoding, DW_AT_frame_base, DW_AT_location, DW_AT_name, DW_AT_type,
    DW_AT_upper_bound, DW_ATE_float, DW_ATE_signed, DW_ATE_signed_char, DW_TAG_array_type,
    DW_TAG_const_type, DW_TAG_enumeration_type, DW_TAG_enumerator, DW_TAG_formal_parameter,
    DW_TAG_member, DW_TAG_subprogram, DW_TAG_typedef, DW_TAG_variable, DW_TAG_variant,
    DW_TAG_variant_part, DW_TAG_volatile_type,
};
use gimli::{
    AttributeValue, DebuggingInformationEntry, Dwarf, EntriesTreeNode, Operation, Unit, UnitOffset,
};

/// Where a value is, and what its type says about it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Variable {
    pub addr: u64,
    pub size: Option<u64>,
    pub style: Style,
}

impl Variable {
    pub fn at(addr: u64) -> Self {
        Self {
            addr,
            size: None,
            style: Style::default(),
        }
    }
}

/// Finds what `path` names, like `BANK.accounts[2]`.
pub fn find(bytecode: &[u8], path: &str) -> Result<Variable, String> {
    let (name, steps) = parse_path(path)?;
    let (_, dwarf) = load_dwarf(bytecode);
    let (mut found, names) = dwarf
        .and_then(|dwarf| find_all(&dwarf, name, &steps))
        .map_err(|e| format!("can't read the debug info: {e}"))??;
    found.sort();
    found.dedup();
    match found[..] {
        [_] => Ok(found.remove(0)),
        [] if names.is_empty() => Err(format!(
            "no global variable is called '{name}'. Was the program compiled with -g?"
        )),
        [] => Err(format!(
            "no global variable is called '{name}'.{}",
            did_you_mean(names, name)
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

/// A variable that every call of its function has a new copy of.
pub struct FrameVariable {
    /// `addr` counts from the start of the call's frame.
    pub at: Variable,
    /// The WebAssembly local that holds the frame's address.
    pub base_local: u32,
}

/// Finds what `path` names in the function that has code at `pc`. Gives None if
/// there is no variable with that name, and the names of the function's variables.
pub fn find_in_function(
    bytecode: &[u8],
    pc: u32,
    path: &str,
) -> Result<(Option<FrameVariable>, Vec<String>), String> {
    let (name, steps) = parse_path(path)?;
    // `total@12` is the `total` from line 12
    let (name, line) = match name.split_once('@') {
        Some((name, line)) => {
            let line = line.parse::<u64>();
            (name, Some(line.map_err(|_| "write a line as NAME@12")?))
        }
        None => (name, None),
    };
    let (code_start, dwarf) = load_dwarf(bytecode);
    let pc = u64::from(pc.saturating_sub(code_start));
    let (base_local, mut found, names) = dwarf
        .and_then(|dwarf| find_locals(&dwarf, pc, name, &steps))
        .map_err(|e| format!("can't read the debug info: {e}"))??;
    found.retain(|(declared, _)| line.is_none_or(|line| line == *declared));
    match (&found[..], base_local) {
        ([], _) => Ok((None, names)),
        ([(_, Some(at))], Some(base_local)) => {
            let at = at.clone();
            Ok((Some(FrameVariable { at, base_local }), names))
        }
        ([_], _) => Err(format!(
            "'{name}' isn't kept in memory. Try compiling without optimization"
        )),
        _ => {
            let lines: Vec<String> = found.iter().map(|(line, _)| line.to_string()).collect();
            Err(format!(
                "the function has several variables called '{name}', on lines {}. Add the line, like {name}@{}",
                lines.join(", "),
                lines[0]
            ))
        }
    }
}

/// The function's frame local, for each variable with the right name its line and
/// its place in the frame, and the names of all variables.
type Locals = (Option<u32>, Vec<(u64, Option<Variable>)>, Vec<String>);

fn find_locals(
    dwarf: &Dwarf<Reader>,
    pc: u64,
    name: &str,
    steps: &[Step],
) -> gimli::Result<Result<Locals, String>> {
    let mut headers = dwarf.units();
    while let Some(header) = headers.next()? {
        let unit = dwarf.unit(header)?;
        let Some((function, base_local)) = find_function(dwarf, &unit, pc)? else {
            continue;
        };
        let mut found = Vec::new();
        let mut names = Vec::new();
        let mut entries = unit.entries_at_offset(function)?;
        entries.next_dfs()?;
        while let Some(entry) = entries.next_dfs()? {
            if entry.depth() <= 0 {
                break;
            }
            if ![DW_TAG_variable, DW_TAG_formal_parameter].contains(&entry.tag())
                || address(&unit, entry).is_some()
            {
                continue;
            }
            let Some(this_name) = name_of(dwarf, &unit, entry) else {
                continue;
            };
            let wanted = this_name == name;
            if !names.contains(&this_name) {
                names.push(this_name);
            }
            if !wanted {
                continue;
            }
            let line = entry.attr_value(DW_AT_decl_line);
            let line = line.and_then(|line| line.udata_value()).unwrap_or(0);
            let place = frame_offset(&unit, entry).map(|start| {
                let spot = Spot::new(&unit, start, type_of(entry));
                steps
                    .iter()
                    .try_fold(spot, |spot, step| spot.take(dwarf, step))
            });
            match place {
                Some(Ok(spot)) => found.push((line, Some(spot.variable(dwarf)))),
                Some(Err(message)) => return Ok(Err(message)),
                None => found.push((line, None)),
            }
        }
        return Ok(Ok((base_local, found, names)));
    }
    Ok(Ok((None, Vec::new(), Vec::new())))
}

/// Finds the function that has code at `pc`, and its frame local.
fn find_function(
    dwarf: &Dwarf<Reader>,
    unit: &Unit<Reader>,
    pc: u64,
) -> gimli::Result<Option<(UnitOffset, Option<u32>)>> {
    let mut entries = unit.entries();
    while let Some(entry) = entries.next_dfs()? {
        if entry.tag() != DW_TAG_subprogram {
            continue;
        }
        let mut ranges = dwarf.die_ranges(unit, entry)?;
        while let Some(range) = ranges.next()? {
            if (range.begin..range.end).contains(&pc) {
                return Ok(Some((entry.offset(), frame_local(unit, entry))));
            }
        }
    }
    Ok(None)
}

fn frame_local(unit: &Unit<Reader>, entry: &DebuggingInformationEntry<Reader>) -> Option<u32> {
    let expression = entry.attr_value(DW_AT_frame_base)?.exprloc_value()?;
    match expression.operations(unit.encoding()).next().ok()?? {
        Operation::WasmLocal { index } => Some(index),
        _ => None,
    }
}

fn frame_offset(unit: &Unit<Reader>, entry: &DebuggingInformationEntry<Reader>) -> Option<u64> {
    let expression = entry.attr_value(DW_AT_location)?.exprloc_value()?;
    let mut operations = expression.operations(unit.encoding());
    match (operations.next().ok()??, operations.next().ok()?) {
        (Operation::FrameOffset { offset }, None) => offset.try_into().ok(),
        _ => None,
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

/// Gives the variables with this name, and the names of all the global variables.
/// The outer error is broken debug info, the inner one is a step that doesn't exist.
fn find_all(
    dwarf: &Dwarf<Reader>,
    name: &str,
    steps: &[Step],
) -> gimli::Result<Result<(Vec<Variable>, Vec<String>), String>> {
    let mut found = Vec::new();
    let mut names = Vec::new();
    let mut headers = dwarf.units();
    while let Some(header) = headers.next()? {
        let unit = dwarf.unit(header)?;
        let mut entries = unit.entries();
        while let Some(entry) = entries.next_dfs()? {
            if entry.tag() == DW_TAG_variable
                && let Some(this_name) = name_of(dwarf, &unit, entry)
                && let Some(addr) = address(&unit, entry)
            {
                let wanted = this_name == name;
                names.push(this_name);
                if !wanted {
                    continue;
                }
                let spot = Spot::new(&unit, addr, type_of(entry));
                match steps
                    .iter()
                    .try_fold(spot, |spot, step| spot.take(dwarf, step))
                {
                    Ok(spot) => found.push(spot.variable(dwarf)),
                    Err(message) => return Ok(Err(message)),
                }
            }
        }
    }
    Ok(Ok((found, names)))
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
    /// What the numbers mean, for the one that says which variant an enum is.
    names: Vec<(u64, String)>,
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
            names: Vec::new(),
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
        // Rust calls the first field of a tuple __0, and the source says .0
        let is_wanted = |field: &str| field == name || field.strip_prefix("__") == Some(name);
        if let Some(field) = fields.iter().find(|field| is_wanted(&field.name)) {
            let mut spot = Self::new(self.unit, self.addr + field.start, field.kind);
            spot.names = field.values.clone();
            return Ok(spot);
        }
        let known: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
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

    fn variable(&self, dwarf: &Dwarf<Reader>) -> Variable {
        let base = self.kind.filter(|_| self.lengths.is_empty());
        let format = base.and_then(|kind| format_of(self.unit, kind));
        let mut names = self.names.clone();
        if let Some(kind) = base.filter(|_| names.is_empty()) {
            names = enumerators(dwarf, self.unit, kind);
        }
        Variable {
            addr: self.addr,
            size: self.size(),
            style: Style {
                format: format.unwrap_or_default(),
                names,
            },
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
            names: Vec::new(),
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

/// The numbers and names in a plain enum.
fn enumerators(dwarf: &Dwarf<Reader>, unit: &Unit<Reader>, kind: UnitOffset) -> Vec<(u64, String)> {
    let mut found = Vec::new();
    let Ok(mut tree) = unit.entries_tree(Some(kind)) else {
        return found;
    };
    let Ok(root) = tree.root() else {
        return found;
    };
    let mut children = root.children();
    while let Ok(Some(child)) = children.next() {
        let entry = child.entry();
        if entry.tag() == DW_TAG_enumerator
            && let Some(value) = number(entry.attr_value(DW_AT_const_value))
            && let Some(name) = name_of(dwarf, unit, entry)
        {
            found.push((value, name));
        }
    }
    found
}

/// Reads a whole number. A negative one becomes very large, as it is in memory.
fn number(value: Option<AttributeValue<Reader>>) -> Option<u64> {
    let value = value?;
    value
        .udata_value()
        .or_else(|| value.sdata_value().map(|value| value as u64))
}

/// A field of a struct, union or enum.
struct Field {
    name: String,
    start: u64,
    kind: Option<UnitOffset>,
    /// Only for an enum's tag: the variant that each number stands for.
    values: Vec<(u64, String)>,
}

/// The fields of a struct or union.
fn fields(dwarf: &Dwarf<Reader>, unit: &Unit<Reader>, kind: UnitOffset) -> Vec<Field> {
    let mut found = Vec::new();
    let Ok(mut tree) = unit.entries_tree(Some(kind)) else {
        return found;
    };
    let Ok(root) = tree.root() else {
        return found;
    };
    add_fields(dwarf, unit, root, &mut found);
    found
}

fn add_fields(
    dwarf: &Dwarf<Reader>,
    unit: &Unit<Reader>,
    parent: EntriesTreeNode<Reader>,
    found: &mut Vec<Field>,
) {
    let mut values = Vec::new();
    let in_enum = parent.entry().tag() == DW_TAG_variant_part;
    let mut members = parent.children();
    while let Ok(Some(member)) = members.next() {
        let entry = member.entry();
        // A Rust enum with fields has a part with its variants, and each of those
        // has one field with the variant's name.
        if [DW_TAG_variant_part, DW_TAG_variant].contains(&entry.tag()) {
            let value = number(entry.attr_value(DW_AT_discr_value));
            let first = found.len();
            add_fields(dwarf, unit, member, found);
            if let (Some(value), Some(variant)) = (value, found.get(first)) {
                let variant = variant.name.clone();
                values.push((value, variant));
            }
            continue;
        }
        if entry.tag() != DW_TAG_member {
            continue;
        }
        // The number that says which variant it is has no name.
        let tag = in_enum.then(|| "tag".to_string());
        if let Some(name) = name_of(dwarf, unit, entry).or(tag) {
            // A union's fields have no start, because they are all at 0.
            let start = entry.attr_value(DW_AT_data_member_location);
            let start = start.and_then(|start| start.udata_value()).unwrap_or(0);
            found.push(Field {
                name,
                start,
                kind: type_of(entry),
                values: Vec::new(),
            });
        }
    }
    // The tag comes before the variants that give its numbers a name.
    if in_enum && let Some(tag) = found.iter_mut().find(|field| field.name == "tag") {
        tag.values = values;
    }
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
