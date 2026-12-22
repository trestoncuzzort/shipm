//! What the linked program computes that depends on where the machine puts
//! things, or that goto-cc turned into something else than gcc does.
//!
//! In CBMC an address is a number the model made up: the object in its upper
//! bits, the offset in its lower ones. As long as a pointer is followed,
//! moved or compared that is as good as a real one. Read as a number it is
//! not, and a function that does so computes something other than a function
//! of its inputs.
//!
//! The listing of a program can hold hundreds of megabytes, so an expression
//! is read as it goes by: a [`Reader`] keeps the way down to the part being
//! read, and of each finished part only what its parent has to know.

use std::collections::BTreeSet;

use super::{Event, Step};

/// Something a function does that the model does not do as gcc does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Misread {
    /// A pointer turned into a number that is more than compared for
    /// equality or with null.
    Address,
    /// The bytes of a pointer read as something else.
    Bytes,
    /// The same, if the structure or union with this tag holds a pointer.
    BytesOf(String),
    /// Arithmetic on a pointer to a function: gcc takes steps of one byte.
    FunctionStep,
    /// A vector cast to a type of another shape. gcc keeps the bits, goto-cc
    /// converts each element.
    Vector,
}

/// Half of a way to read a pointer as a number. No single expression shows
/// it, so both halves are looked for in all that a function reaches.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Half {
    /// Something is put into a member of the union with this tag.
    Puts(String, Held),
    /// A member of it is read.
    Reads(String, Held),
    /// The address of something is handed on as a `void *`, to this function
    /// when it is an argument.
    Lends(Held, Option<String>),
    /// What a `void *` points to is read as numbers.
    Views,
}

/// What an object holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    Pointer,
    Number,
    /// What the structure or union with this tag holds.
    In(String),
}

/// A type, as far as the rules ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Type {
    id: String,
    width: Option<u32>,
    /// The tag of a structure, a union or an enum.
    tag: String,
    /// What a pointer points to, or a vector is made of.
    of: Option<Box<Type>>,
}

impl Type {
    fn is_pointer(&self) -> bool {
        self.id == "pointer"
    }

    fn points_to(&self, id: &str) -> bool {
        self.is_pointer() && self.of.as_ref().is_some_and(|of| of.id == id)
    }

    fn is_truth(&self) -> bool {
        matches!(self.id.as_str(), "bool" | "c_bool")
    }

    /// An integer, a floating-point number or an enum.
    fn is_number(&self) -> bool {
        matches!(
            self.id.as_str(),
            "signedbv" | "unsignedbv" | "floatbv" | "c_enum_tag" | "c_enum" | "c_bit_field" | "c_bool" | "bv"
        )
    }

    fn is_wide(&self) -> bool {
        matches!(self.id.as_str(), "signedbv" | "unsignedbv") && self.width.is_some_and(|w| w >= 64)
    }

    /// An array counts as its elements.
    fn element(&self) -> &Type {
        match &self.of {
            Some(of) if self.id == "array" => of.element(),
            _ => self,
        }
    }

    fn holds(&self) -> Option<Held> {
        let element = self.element();
        match element.id.as_str() {
            "pointer" => Some(Held::Pointer),
            "struct_tag" | "union_tag" => Some(Held::In(element.tag.clone())),
            _ => element.is_number().then_some(Held::Number),
        }
    }

    /// Read through a pointer to `self`, are the bytes of `held` numbers?
    fn exposes(&self, held: &Type) -> Option<Misread> {
        if !self.element().is_number() {
            return None;
        }
        match held.holds()? {
            Held::Pointer => Some(Misread::Bytes),
            Held::In(tag) => Some(Misread::BytesOf(tag)),
            Held::Number => None,
        }
    }
}

/// A part of an expression while it is read, and, once it is finished, what
/// is left of it for its parent.
#[derive(Debug, Clone, Default)]
struct Part {
    id: String,
    type_: Type,
    value: String,
    /// The function a symbol names, or the kind of a statement.
    name: String,
    /// It is a member of the union with this tag, or a part of one.
    union: Option<String>,
    /// What a pointer pointed to before it was cast to `void *`.
    was: Option<Type>,
    /// It is a pointer's value as a number, whole.
    address: bool,
    /// Nothing but constants: `&((struct s *)0)->b`.
    constant: bool,
    /// The number zero or the null pointer.
    zero: bool,
    parts: Vec<Part>,
}

impl Part {
    /// What a pointer points to, casts to `void *` looked through.
    fn target(&self) -> Option<&Type> {
        match &self.was {
            Some(was) => Some(was),
            None => self.type_.of.as_deref().filter(|_| self.type_.is_pointer()),
        }
    }
}

/// Where a part of an instruction's expression stands.
#[derive(Debug, Clone, Copy)]
pub(super) struct Place {
    /// How long the way to it is.
    pub len: usize,
    /// How long the way is to the outermost part that leads to it by first
    /// operands only: `a` in `a.b[i]`.
    pub first_from: usize,
}

#[derive(Debug, Default)]
pub(super) struct Reader {
    /// The open parts, outermost first, each with its place.
    open: Vec<(Place, Part)>,
    found: BTreeSet<Misread>,
    halves: BTreeSet<Half>,
}

impl Reader {
    /// Takes one event of an instruction; `path` starts below it. Events
    /// come in the order of the text, and one for each object as it begins.
    /// So a part is finished once something stands as high as it does, and
    /// nothing has to go down the whole way again, which can be 200,000 steps
    /// long. Gives the place of the innermost part it is in.
    pub(super) fn take(&mut self, path: &[Step], event: &Event) -> Option<Place> {
        while self.open.last().is_some_and(|(place, _)| place.len >= path.len()) {
            self.close();
        }
        let place = self.open.last().map(|(place, _)| *place);
        let rest = path.get(place.map_or(0, |place| place.len)..)?;
        if matches!(event, Event::Opened) {
            let first_from = match (rest, place) {
                ([Step::Key("code" | "guard")], None) => path.len(),
                ([Step::Key("sub"), Step::Index(0)], Some(above)) => above.first_from,
                ([Step::Key("sub"), Step::Index(_)], Some(_)) => path.len(),
                _ => return place,
            };
            let begun = Place { len: path.len(), first_from };
            self.open.push((begun, Part::default()));
            return Some(begun);
        }
        let (_, part) = self.open.last_mut()?;
        let text = match event {
            Event::Text(text) => text.as_str(),
            Event::Word(word) => word,
            Event::Opened => return place,
        };
        match rest {
            [Step::Key("id")] => part.id = text.to_string(),
            [Step::Key("namedSub"), Step::Key("value"), Step::Key("id")] => part.value = text.to_string(),
            [Step::Key("namedSub"), Step::Key("identifier" | "statement"), Step::Key("id")] => {
                part.name = text.to_string();
            }
            [Step::Key("namedSub"), Step::Key("type"), rest @ ..] => read_type(&mut part.type_, rest, text),
            _ => {}
        }
        place
    }

    pub(super) fn finish(mut self) -> (BTreeSet<Misread>, BTreeSet<Half>) {
        while !self.open.is_empty() {
            self.close();
        }
        (self.found, self.halves)
    }

    /// Finishes the innermost open part.
    fn close(&mut self) {
        let Some((_, mut part)) = self.open.pop() else { return };
        self.finished(&mut part);
        // Arguments are looked at by the call they belong to.
        if part.id != "arguments" {
            part.parts.clear();
        }
        if let Some((_, parent)) = self.open.last_mut() {
            parent.parts.push(part);
        }
    }

    fn finished(&mut self, part: &mut Part) {
        let parts = std::mem::take(&mut part.parts);
        part.constant = part.id == "constant" || !parts.is_empty() && parts.iter().all(|p| p.constant);
        part.zero = part.id == "constant" && matches!(part.value.as_str(), "0" | "NULL");
        self.unions(part, &parts);
        match (part.id.as_str(), parts.as_slice()) {
            ("typecast", [from]) => self.cast(part, from),
            ("=" | "notequal", [a, b]) if (a.address || a.zero) && (b.address || b.zero) => {}
            ("+" | "-", sides) if sides.iter().any(|s| s.type_.points_to("code")) => {
                self.found.insert(Misread::FunctionStep);
            }
            (_, parts) => {
                if parts.iter().chain(parts.iter().flat_map(|p| &p.parts)).any(|p| p.address) {
                    self.found.insert(Misread::Address);
                }
                match parts {
                    [_, callee, arguments] if part.name == "function_call" => self.call(callee, &arguments.parts),
                    _ if part.id == "code" => self.lends(parts, None),
                    _ => {}
                }
            }
        }
        part.parts = parts;
    }

    /// Follows a member of a union to where it is used.
    fn unions(&mut self, part: &mut Part, parts: &[Part]) {
        if part.id == "union" {
            let held = parts.first().and_then(|value| value.type_.holds());
            self.halves.extend(held.map(|held| Half::Puts(part.type_.tag.clone(), held)));
        }
        for (i, used) in parts.iter().enumerate() {
            let is_part = i == 0 && matches!(part.id.as_str(), "member" | "index");
            if is_part && part.id == "member" && used.type_.id == "union_tag" {
                part.union = Some(used.type_.tag.clone());
            } else if is_part {
                part.union = used.union.clone();
            } else if let (Some(tag), Some(held)) = (&used.union, used.type_.holds()) {
                let set = i == 0 && matches!(part.name.as_str(), "assign" | "function_call");
                // Through its address it can be both.
                if set || part.id == "address_of" {
                    self.halves.insert(Half::Puts(tag.clone(), held.clone()));
                }
                if !set {
                    self.halves.insert(Half::Reads(tag.clone(), held));
                }
            }
        }
    }

    fn lends(&mut self, values: &[Part], to: Option<&str>) {
        let held = values.iter().filter_map(|value| value.was.as_ref()?.holds()).filter(|held| *held != Held::Number);
        self.halves.extend(held.map(|held| Half::Lends(held, to.map(String::from))));
    }

    fn cast(&mut self, to: &mut Part, from: &Part) {
        to.zero = from.zero;
        let (new, old) = (&to.type_, &from.type_);
        if old.is_pointer() && new.is_pointer() {
            let target = from.target();
            if new.points_to("empty") {
                to.was = target.cloned();
            } else if let (Some(seen), Some(held)) = (&new.of, target) {
                self.found.extend(seen.exposes(held));
                if held.id == "empty" && seen.element().is_number() {
                    self.halves.insert(Half::Views);
                }
            }
        } else if (old.is_pointer() && !from.constant || from.address) && !new.is_pointer() && !new.is_truth() {
            if new.is_wide() {
                to.address = true;
            } else {
                self.found.insert(Misread::Address);
            }
        }
        // One number for all elements is cast to a vector as well.
        let shape = |t: &Type| t.of.as_ref().map(|of| (of.id == "floatbv", of.width));
        let same = match (old.id.as_str(), new.id.as_str()) {
            ("vector", "vector") => shape(old) == shape(new),
            ("vector", _) => new.id == "empty",
            (_, "vector") => new.of.as_ref().is_some_and(|of| **of == *old) || from.constant,
            _ => true,
        };
        if !same {
            self.found.insert(Misread::Vector);
        }
    }

    /// `memcpy(&number, &pointer, 8)`.
    fn call(&mut self, callee: &Part, arguments: &[Part]) {
        const COPIES: &[&str] = &["memcpy", "memmove", "mempcpy", "bcopy"];
        let name = callee.name.trim_start_matches("__builtin_").trim_start_matches("__").trim_end_matches("_chk");
        if !COPIES.contains(&name) {
            return self.lends(arguments, Some(&callee.name));
        }
        let [first, second, ..] = arguments else { return };
        let (to, from) = if name == "bcopy" { (second, first) } else { (first, second) };
        if let (Some(to), Some(from)) = (to.target(), from.target()) {
            self.found.extend(to.exposes(from));
            if from.id == "empty" {
                self.halves.insert(Half::Views);
            }
        }
    }
}

fn read_type(type_: &mut Type, path: &[Step], text: &str) {
    match path {
        [Step::Key("id")] => type_.id = text.to_string(),
        [Step::Key("namedSub"), Step::Key("width"), Step::Key("id")] => type_.width = text.parse().ok(),
        [Step::Key("namedSub"), Step::Key("identifier"), Step::Key("id")] => type_.tag = text.to_string(),
        // Deeper than any rule asks, and a type can be nested without end.
        [Step::Key("sub"), Step::Index(0), rest @ ..] if rest.len() < 12 => {
            read_type(type_.of.get_or_insert_default(), rest, text);
        }
        _ => {}
    }
}
