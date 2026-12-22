//! What a call hands over that can lead outside code to memory, and which
//! pointers the code makes something else of: read from the listing of the
//! linked program, where every type is spelled out.

use std::collections::BTreeSet;

use super::{Event, Step, CHANGE_NOTHING};

/// Something an argument leads to: the object behind a pointer, everything
/// that object is a part of, or a structure handed over itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Leads {
    /// A pointer.
    Pointer,
    /// A structure or union, by CBMC's name for its type (`tag-stat`).
    Record(String),
}

/// An argument of a call that can lead to memory.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Passed {
    /// `None` for a call through a pointer.
    pub callee: Option<String>,
    pub position: usize,
    pub leads: BTreeSet<Leads>,
    /// The variable whose value it is, when it is nothing but that.
    pub value_of: Option<String>,
}

/// A pointer made something else.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cast {
    /// What it led to by its type.
    pub from: BTreeSet<Leads>,
    /// The same of what it became; `None` for a number.
    pub to: Option<BTreeSet<Leads>>,
}

/// Library functions that neither keep nor copy what they are handed.
pub(super) fn keeps_nothing(name: &str) -> bool {
    CHANGE_NOTHING.contains(&name) || ["memset", "free"].contains(&name)
}

/// The longest way into a type that is followed, some sixty pointers deep.
const DEEPEST_TYPE: usize = 128;

/// The operands around the part of an expression being read, outermost first,
/// each with the length of the way to it and what is known of it. Events come
/// in the order of the text, and one for each object as it begins, so nothing
/// goes down the whole way again, which can be 200,000 steps long.
struct Open<T>(Vec<(usize, T)>);

impl<T> Default for Open<T> {
    fn default() -> Open<T> {
        Open(Vec::new())
    }
}

impl<T> Open<T> {
    /// Leaves the operands that `path` is not in, and gives the rest of the
    /// way from the innermost one that is left.
    fn leave<'a, 'b>(&mut self, path: &'a [Step<'b>]) -> &'a [Step<'b>] {
        while self.0.last().is_some_and(|(long, _)| *long >= path.len()) {
            self.0.pop();
        }
        &path[self.0.last().map_or(0, |(long, _)| *long)..]
    }
}

/// A type while its JSON is read: its own kind, and what is under it.
#[derive(Debug, Default, Clone)]
struct Type {
    id: String,
    itself: BTreeSet<Leads>,
    under: BTreeSet<Leads>,
    /// It leads to a function, which nobody writes to.
    is_code: bool,
    /// How many steps down the last enum is, whose tag names no structure.
    number: Option<usize>,
}

impl Type {
    /// Takes a part of the type's JSON.
    fn take(&mut self, path: &[Step], event: &Event) {
        let Event::Text(text) = event else { return };
        // Going down such a type for each of its parts takes too long, so it
        // counts as one that leads to a pointer: that refuses, and never
        // passes.
        if path.len() > DEEPEST_TYPE {
            self.itself.insert(Leads::Pointer);
            self.under.insert(Leads::Pointer);
            return;
        }
        // `char *[4]` and `struct s *` have what they are made of below.
        let deep = path.chunks(2).take_while(|step| *step == [Step::Key("sub"), Step::Index(0)]).count();
        let leads = match &path[2 * deep..] {
            [Step::Key("id")] => {
                if deep == 0 {
                    self.id.clone_from(text);
                }
                self.is_code |= deep == 1 && text == "code";
                self.number = text.starts_with("c_enum").then_some(deep);
                (text == "pointer").then_some(Leads::Pointer)
            }
            [Step::Key("namedSub"), Step::Key("identifier"), Step::Key("id")] => {
                (text.starts_with("tag-") && self.number != Some(deep)).then(|| Leads::Record(text.clone()))
            }
            _ => None,
        };
        // An array is not a step away from what it holds.
        let is_below = deep > 0 && self.id == "pointer";
        if let Some(leads) = leads {
            if is_below { &mut self.under } else { &mut self.itself }.insert(leads);
        }
    }

    /// To an object.
    fn is_pointer(&self) -> bool {
        self.id == "pointer" && !self.is_code
    }
}

/// How a part of an argument matters.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// It is the argument's value.
    Value,
    /// The argument is its address, or that of a part of it.
    Object,
}

impl Part {
    /// What operand `k` of such a part, of this kind, is to the argument;
    /// `None` for nothing: an index, a condition, the pointer a value was
    /// loaded through.
    fn of_operand(self, kind: &str, k: usize) -> Option<Part> {
        match (self, kind, k) {
            (_, "typecast", _) | (_, "if", 1..) => Some(self),
            (Part::Value, "+" | "-", _) => Some(Part::Value),
            (Part::Value, "address_of", _) => Some(Part::Object),
            (Part::Object, "member" | "index", 0) => Some(Part::Object),
            _ => None,
        }
    }
}

/// An argument while its JSON is read. Every part gives its kind first, then
/// its type, then its own parts.
#[derive(Default)]
pub(super) struct Expression {
    /// The kind of each open operand, and what it is to the argument: `None`
    /// for nothing.
    open: Open<(String, Option<Part>)>,
    leads: BTreeSet<Leads>,
    value: Type,
    may_lead: bool,
    variable: Option<String>,
    /// Something other than a cast stands on the way to a value.
    is_made: bool,
    /// Parts that are the value and no constant.
    unknown: usize,
}

impl Expression {
    /// `path` starts below the argument.
    pub(super) fn take(&mut self, path: &[Step], event: &Event) {
        if path.is_empty() {
            self.open.0 = vec![(0, (String::new(), Some(Part::Value)))];
            return;
        }
        let rest = self.open.leave(path);
        let Some((_, (kind, part))) = self.open.0.last_mut() else { return };
        if let (Event::Opened, [Step::Key("sub"), Step::Index(k)]) = (event, rest) {
            let part = part.and_then(|part| part.of_operand(kind, *k));
            self.open.0.push((path.len(), (String::new(), part)));
            return;
        }
        let (Event::Text(text), Some(part)) = (event, *part) else { return };
        match rest {
            [Step::Key("id")] => {
                kind.clone_from(text);
                self.value = Type::default();
                if part == Part::Value {
                    self.is_made |= !matches!(text.as_str(), "typecast" | "symbol");
                    self.unknown += usize::from(!matches!(text.as_str(), "typecast" | "constant" | "if"));
                }
            }
            [Step::Key("namedSub"), Step::Key("type"), of_type @ ..] => {
                self.value.take(of_type, event);
                // A pointer to a function leads to nothing that is written.
                let is_target = matches!(of_type, [Step::Key("sub"), Step::Index(0), Step::Key("id")]);
                self.may_lead |= part == Part::Value && is_target && self.value.is_pointer();
                let leads = match part {
                    Part::Value if self.value.id == "pointer" => &self.value.under,
                    Part::Value | Part::Object => &self.value.itself,
                };
                self.may_lead |= !leads.is_empty();
                self.leads.extend(leads.iter().cloned());
            }
            [Step::Key("namedSub"), Step::Key("identifier"), Step::Key("id")]
                if part == Part::Value && kind == "symbol" =>
            {
                self.variable = Some(text.clone());
            }
            _ => {}
        }
    }

    /// `None` for what leads nowhere: a number, a null pointer.
    pub(super) fn finish(self, callee: Option<&str>, position: usize) -> Option<Passed> {
        (self.may_lead && self.unknown > 0).then(|| Passed {
            callee: callee.map(str::to_string),
            position,
            leads: self.leads,
            value_of: self.variable.filter(|_| !self.is_made),
        })
    }
}

/// The casts of one instruction while its JSON is read.
#[derive(Default)]
pub(super) struct Casts {
    /// Where each open operand that is a cast stands in `all`.
    open: Open<Option<usize>>,
    /// What is cast, what it becomes, and whether that is in an argument.
    all: Vec<(Type, Type, bool)>,
}

impl Casts {
    /// `path` starts below the instruction.
    pub(super) fn take(&mut self, path: &[Step], event: &Event) {
        let rest = self.open.leave(path);
        let open = &mut self.open.0;
        match (event, rest) {
            (Event::Opened, [Step::Key("code" | "guard")]) if open.is_empty() => open.push((path.len(), None)),
            (Event::Opened, [Step::Key("sub"), Step::Index(_)]) if !open.is_empty() => open.push((path.len(), None)),
            (Event::Text(text), [Step::Key("id")]) if text == "typecast" => {
                if let Some((_, cast)) = open.last_mut() {
                    *cast = Some(self.all.len());
                    let is_argument = matches!(path, [Step::Key("code"), Step::Key("sub"), Step::Index(2), ..]);
                    self.all.push((Type::default(), Type::default(), is_argument));
                }
            }
            (Event::Text(_), [Step::Key("namedSub"), Step::Key("type"), of_type @ ..]) => {
                if let [.., (_, Some(cast)), _] = open.as_slice() {
                    self.all[*cast].0.take(of_type, event);
                }
                if let Some((_, Some(cast))) = open.last() {
                    self.all[*cast].1.take(of_type, event);
                }
            }
            _ => {}
        }
    }

    /// The pointers among them that became something that leads elsewhere by
    /// its type. Those in the call's arguments are left out for one that keeps
    /// nothing.
    pub(super) fn finish(self, without_arguments: bool) -> impl Iterator<Item = Cast> {
        let of_interest = move |(from, to, is_argument): (Type, Type, bool)| {
            let is_number = !to.is_pointer();
            let is_truth = matches!(to.id.as_str(), "bool" | "c_bool" | "empty");
            let elsewhere = is_number || from.under != to.under;
            let counts = from.is_pointer() && !is_truth && elsewhere && !(is_argument && without_arguments);
            counts.then(|| Cast { from: from.under, to: (!is_number).then_some(to.under) })
        };
        self.all.into_iter().filter_map(of_interest)
    }
}
