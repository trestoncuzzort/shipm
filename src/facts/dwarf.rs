//! gcc's debugging information, as far as it says what a type is: read from
//! the comments that `-dA` writes beside it, and compared between two versions.
//!
//! A type is followed through every typedef, pointer and member. Two are the
//! same when code that was compiled with the one can use the other: a name
//! for a type means nothing, that of a member does, since other files go by it.

use std::collections::{HashMap, HashSet};

use super::outside::{Difference, Part};

/// One entry: a type, a member, a variable.
#[derive(Debug, Default)]
struct Entry {
    /// Without its `DW_TAG_`.
    tag: String,
    name: Option<String>,
    /// The other attributes that say something here, without their `DW_AT_`.
    says: HashMap<String, String>,
    /// The place of its type; none is `void`.
    of: Option<u64>,
    children: Vec<usize>,
}

/// The attributes [`Entry::says`] holds.
const SAID: &[&str] = &[
    "bit_offset",
    "bit_size",
    "byte_size",
    "const_value",
    "count",
    "data_bit_offset",
    "data_member_location",
    "declaration",
    "encoding",
    "GNU_vector",
    "prototyped",
    "upper_bound",
];

#[derive(Debug, Default)]
pub(super) struct Types {
    entries: Vec<Entry>,
    /// By the place gcc gives each.
    at: HashMap<u64, usize>,
    variables: HashMap<String, usize>,
}

impl Types {
    pub fn read(section: &str) -> Types {
        let mut types = Types::default();
        // Entries whose parent has not ended yet, each with its place.
        let mut open: Vec<(u64, usize)> = Vec::new();
        for line in section.lines() {
            let Some((value, said)) = line.split_once("\t# ") else { continue };
            if let Some((place, tag)) = said.strip_prefix("(DIE (").and_then(|s| s.split_once(") DW_TAG_")) {
                let Some(place) = number(place) else { continue };
                let id = types.entries.len();
                types.entries.push(Entry { tag: tag.trim_end_matches(')').to_string(), ..Entry::default() });
                types.at.insert(place, id);
                open.push((place, id));
            } else if let Some(parent) = said.strip_prefix("end of children of DIE ").and_then(number) {
                let Some(first) = open.iter().rposition(|(place, _)| *place == parent) else { continue };
                let children = open.split_off(first + 1).into_iter().map(|(_, id)| id).collect();
                types.entries[open[first].1].children = children;
            } else if let (Some(said), Some(entry)) = (said.strip_prefix("DW_AT_"), types.entries.last_mut()) {
                entry.take(value, said);
            }
        }
        for (id, entry) in types.entries.iter().enumerate() {
            if let Some(name) = entry.name.clone().filter(|_| entry.tag == "variable") {
                types.variables.entry(name).or_insert(id);
            }
        }
        types
    }

    /// The type the variable `name` of shipm's points to.
    fn asked(&self, name: &str) -> Option<Option<u64>> {
        let pointer = self.entries.get(*self.variables.get(name)?)?.of?;
        Some(self.entries[*self.at.get(&pointer)?].of)
    }

    /// The type at `place` without its other names, and what qualifies it.
    fn peel(&self, mut place: Option<u64>) -> Shape<'_> {
        let mut shape = Shape::default();
        for _ in 0..=self.entries.len() {
            let Some(at) = place else { return shape };
            let Some(entry) = self.at.get(&at).map(|id| &self.entries[*id]) else { break };
            match entry.tag.as_str() {
                "typedef" | "const_type" | "restrict_type" => {}
                "volatile_type" => shape.is_volatile = true,
                "atomic_type" => shape.is_atomic = true,
                _ => return Shape { entry: Some(entry), ..shape },
            }
            place = entry.of;
        }
        Shape { is_unread: true, ..shape }
    }

    fn children<'a>(&'a self, entry: &'a Entry, tag: &'a str) -> impl Iterator<Item = &'a Entry> {
        entry.children.iter().map(|id| &self.entries[*id]).filter(move |child| child.tag == tag)
    }

    /// The number type that an enumeration or a built-in type is.
    fn number(&self, shape: Shape) -> Option<Number> {
        let mut entry = shape.entry?;
        if entry.tag == "enumeration_type" {
            entry = self.peel(entry.of).entry.unwrap_or(entry);
        }
        if !["base_type", "enumeration_type"].contains(&entry.tag.as_str()) {
            return None;
        }
        // DWARF has a code of its own for each type of one byte.
        let encoding = match entry.says.get("encoding").map_or("", String::as_str) {
            "6" => "5",
            "8" | "16" => "7",
            other => other,
        };
        // Two floating-point types can have one size and other numbers.
        let is_integer = ["2", "5", "7"].contains(&encoding);
        let name = if is_integer { None } else { entry.name.clone() };
        Some(Number { encoding: encoding.to_string(), bytes: entry.says.get("byte_size").cloned(), name })
    }

    /// The type as a reason names it.
    fn shown(&self, shape: Shape) -> String {
        let mut out = String::new();
        out.push_str(if shape.is_volatile { "volatile " } else { "" });
        out.push_str(if shape.is_atomic { "_Atomic " } else { "" });
        let Some(entry) = shape.entry else {
            return out + if shape.is_unread { "a type that could not be read" } else { "void" };
        };
        let name = entry.name.as_deref();
        let tagged = |word: &str| name.map_or(word.to_string(), |name| format!("{word} {name}"));
        out + &match entry.tag.as_str() {
            "enumeration_type" => match self.peel(entry.of).entry.and_then(|e| e.name.as_deref()) {
                Some(number) => format!("{number} ({})", tagged("enum")),
                None => tagged("enum"),
            },
            "structure_type" => tagged("struct"),
            "union_type" => tagged("union"),
            "pointer_type" => "a pointer".to_string(),
            "array_type" if entry.is("GNU_vector") => "a vector".to_string(),
            "array_type" => "an array".to_string(),
            "subroutine_type" => "a function".to_string(),
            other => name.unwrap_or(other).to_string(),
        }
    }
}

impl Entry {
    /// Takes down one attribute: `.byte 0x4` and `byte_size`, or, where every
    /// such entry has the same, nothing and `byte_size (0x4)`.
    fn take(&mut self, value: &str, said: &str) {
        let end = said.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(said.len());
        let (attribute, rest) = said.split_at(end);
        if attribute == "name" {
            let quoted = if rest.is_empty() { value } else { rest };
            let inner = quoted.split_once('"').and_then(|(_, q)| q.rsplit_once('"')).map(|(inner, _)| inner);
            self.name = inner.map(|name| name.trim_end_matches("\\0").to_string());
            return;
        }
        let given = value.split_whitespace().nth(1).or_else(|| rest.trim().strip_prefix('(')?.strip_suffix(')'));
        if attribute == "type" {
            self.of = given.and_then(number);
        } else if SAID.contains(&attribute) {
            let given = given.unwrap_or("yes");
            let plain = number(given).map_or_else(|| given.to_string(), |n| n.to_string());
            self.says.insert(attribute.to_string(), plain);
        }
    }

    fn is(&self, flag: &str) -> bool {
        self.says.contains_key(flag)
    }

    /// Where a member lies.
    fn place(&self) -> String {
        let said = |name: &str| self.says.get(name).map(String::as_str);
        let mut out = match (said("data_member_location"), said("data_bit_offset")) {
            (_, Some(bit)) => format!("at bit {bit}"),
            (at, None) => format!("at byte {}", at.unwrap_or("0")),
        };
        if let Some(bits) = said("bit_size") {
            out.push_str(&format!(", {bits} bits"));
        }
        if let Some(bit) = said("bit_offset") {
            out.push_str(&format!(" from {bit}"));
        }
        out
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Shape<'a> {
    /// None is `void`, unless it `is_unread`.
    entry: Option<&'a Entry>,
    is_volatile: bool,
    is_atomic: bool,
    is_unread: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Number {
    encoding: String,
    bytes: Option<String>,
    name: Option<String>,
}

fn number(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// How long the way to a member may get in a reason.
const LONGEST_WAY: usize = 60;

/// How the type at one place of the old version and that at one of the new
/// differ, the nearest difference first, or `None`. The length of an array
/// that `is_variable` is not looked at: whoever uses it by its old length finds
/// what was there.
fn differ(types: [&Types; 2], places: [Option<u64>; 2], is_variable: bool) -> Option<[String; 2]> {
    let mut seen = HashSet::new();
    let mut queue = std::collections::VecDeque::from([(places, String::new())]);
    let mut is_outermost = is_variable;
    while let Some((places, way)) = queue.pop_front() {
        let is_outermost = std::mem::take(&mut is_outermost);
        if !seen.insert(places) {
            continue;
        }
        let shapes = [types[0].peel(places[0]), types[1].peel(places[1])];
        let at = |text: String| if way.is_empty() { text } else { format!("{text} at {way}") };
        let shown = || [0, 1].map(|k| at(types[k].shown(shapes[k])));
        let [old, new] = shapes;
        if old.is_unread || new.is_unread || (old.is_volatile, old.is_atomic) != (new.is_volatile, new.is_atomic) {
            return Some(shown());
        }
        let numbers = [types[0].number(old), types[1].number(new)];
        let (old, new) = match (old.entry, new.entry) {
            (None, None) => continue,
            (Some(old), Some(new)) if numbers == [None, None] && old.tag == new.tag => (old, new),
            _ if numbers[0].is_some() && numbers[0] == numbers[1] => {
                // Others go by the names of its constants, too. A new one is
                // no difference to them.
                let constants =
                    |k: usize| shapes[k].entry.into_iter().flat_map(move |e| types[k].children(e, "enumerator"));
                let after: HashMap<_, _> = constants(1).map(|c| (&c.name, c.says.get("const_value"))).collect();
                let moved = constants(0).find(|c| after.get(&c.name).is_some_and(|n| *n != c.says.get("const_value")));
                let Some(moved) = moved else { continue };
                let shown = |value: Option<&String>| {
                    at(format!("{} = {}", moved.name.as_deref().unwrap_or_default(), value.map_or("?", |n| n)))
                };
                return Some([shown(moved.says.get("const_value")), shown(after[&moved.name])]);
            }
            _ => return Some(shown()),
        };
        let further = |step: &str| match way.len() < LONGEST_WAY {
            true => format!("{way}{step}"),
            false => way.clone(),
        };
        match old.tag.as_str() {
            "pointer_type" => queue.push_back(([old.of, new.of], further("[0]"))),
            "array_type" => {
                let lengths = |k: usize, entry| {
                    let all = types[k].children(entry, "subrange_type");
                    let all = all.map(|d| d.says.get("upper_bound").or(d.says.get("count")).cloned());
                    all.collect::<Vec<_>>()
                };
                let skipped = usize::from(is_outermost && !old.is("GNU_vector"));
                let (a, b) = (lengths(0, old), lengths(1, new));
                if old.is("GNU_vector") != new.is("GNU_vector") || a.len() != b.len() || a[skipped..] != b[skipped..] {
                    let last = |all: Vec<Option<String>>| {
                        let last = all.into_iter().map(|n| n.unwrap_or("open".into()));
                        format!("an array up to [{}]", last.collect::<Vec<_>>().join("]["))
                    };
                    return Some([a, b].map(|all| at(last(all))));
                }
                queue.push_back(([old.of, new.of], further("[0]")));
            }
            "structure_type" | "union_type" => {
                // One that is only named here cannot be looked into here.
                if old.is("declaration") || new.is("declaration") {
                    continue;
                }
                let members = [types[0].children(old, "member"), types[1].children(new, "member")];
                let [mut before, after] = members;
                for b in after {
                    let a = before.next();
                    let is_same = a.is_some_and(|a| a.name == b.name && a.place() == b.place());
                    if !is_same {
                        return Some([a.map_or(at("no such member".into()), |a| at(member(a))), at(member(b))]);
                    }
                    let step = b.name.as_deref().map_or(String::new(), |name| format!(".{name}"));
                    queue.push_back(([a.and_then(|a| a.of), b.of], further(&step)));
                }
                if let Some(a) = before.next() {
                    return Some([at(member(a)), at("no such member".into())]);
                }
                let size = |entry: &Entry| at(format!("{} bytes", entry.says.get("byte_size").map_or("0", |n| n)));
                if size(old) != size(new) {
                    return Some([size(old), size(new)]);
                }
            }
            "subroutine_type" => {
                queue.push_back(([old.of, new.of], further("()")));
                let [a, b] = [(types[0], old), (types[1], new)].map(|(t, entry)| Parameters::of(t, entry));
                if a.places.len() != b.places.len() || a.rest != b.rest || a.is_known != b.is_known {
                    return Some([a, b].map(|p| at(p.shown())));
                }
                for (a, b) in a.places.into_iter().zip(b.places) {
                    queue.push_back(([a, b], further("()")));
                }
            }
            // A reference or a class: not C, and not known here.
            _ => return Some(shown()),
        }
    }
    None
}

fn member(entry: &Entry) -> String {
    format!("{} {}", entry.name.as_deref().unwrap_or("a nameless member"), entry.place())
}

/// What a function takes.
struct Parameters {
    places: Vec<Option<u64>>,
    /// More may follow: `...`, or `f()`.
    rest: bool,
    /// Not `f()`.
    is_known: bool,
}

impl Parameters {
    fn of(types: &Types, entry: &Entry) -> Parameters {
        Parameters {
            places: types.children(entry, "formal_parameter").map(|p| p.of).collect(),
            rest: types.children(entry, "unspecified_parameters").next().is_some(),
            is_known: entry.is("prototyped"),
        }
    }

    fn shown(&self) -> String {
        match (self.is_known, self.rest) {
            (false, _) => "a function of parameters it does not name".to_string(),
            (true, rest) => {
                format!("a function of {} parameters{}", self.places.len(), if rest { ", ..." } else { "" })
            }
        }
    }
}

fn unread() -> Vec<Difference> {
    vec![Difference::Unknown("gcc did not say what type it has".into())]
}

/// How a variable's types differ. `asked` is the pointer to it.
pub(super) fn variable(types: [&Types; 2], asked: &str) -> Vec<Difference> {
    let [Some(old), Some(new)] = types.map(|t| t.asked(asked)) else { return unread() };
    differ(types, [old, new], true).map(|both| Difference::Type(Part::Itself, both)).into_iter().collect()
}

/// How the types of what a function gives and takes differ. `asked` is the
/// pointer to it.
pub(super) fn function(types: [&Types; 2], asked: &str) -> Vec<Difference> {
    let asked = types.map(|t| t.asked(asked).and_then(|place| t.peel(place).entry));
    let [Some(old), Some(new)] = asked else { return unread() };
    let mut out = Vec::new();
    out.extend(differ(types, [old.of, new.of], false).map(|both| Difference::Type(Part::Result, both)));
    let [old, new] = [Parameters::of(types[0], old), Parameters::of(types[1], new)];
    let known = [old.is_known, new.is_known];
    if known == [true, true] {
        if old.places.len() != new.places.len() || old.rest != new.rest {
            out.push(Difference::Type(Part::Itself, [old.shown(), new.shown()]));
            return out;
        }
        for (n, (a, b)) in old.places.iter().zip(&new.places).enumerate() {
            let part = Part::Parameter(n + 1);
            out.extend(differ(types, [*a, *b], false).map(|both| Difference::Type(part, both)));
        }
    }
    // Without a prototype a caller passes a `float` as a `double`, and a
    // `char` as an `int`.
    if known[0] != known[1] {
        let (k, places) = if known[0] { (0, old.places) } else { (1, new.places) };
        for (n, place) in places.into_iter().enumerate() {
            let shape = types[k].peel(place);
            let small = types[k].number(shape).is_some_and(|number| {
                let bytes = number.bytes.and_then(|b| b.parse::<u32>().ok()).unwrap_or(0);
                bytes < 4 || number.name.is_some() && bytes == 4
            });
            if small {
                let plain = types[k].shown(shape);
                let mut both = [plain.clone(), plain];
                both[1 - k].push_str(", passed without a prototype");
                out.push(Difference::Type(Part::Parameter(n + 1), both));
            }
        }
    }
    out
}
