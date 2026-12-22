//! Expressions whose result depends on an order that C leaves open.
//!
//! In `left - take()`, where `take` changes `left`, C does not say which part
//! comes first. gcc picks one order and CBMC another, so what the model says
//! of such an expression need not hold for the program. [`Order::objection`]
//! finds them: two parts of an expression that the language does not order,
//! of which one can write what the other reads or writes.
//!
//! The linked program does not show this, since there CBMC has chosen an
//! order already. Its symbol table still holds each function as it was
//! written, with every name resolved and every conversion spelled out:
//! [`Order::read`] works from `cbmc --show-symbol-table --json-ui` of a
//! version's own preprocessed unit.
//!
//! What a call changes is everything the called function can write, at any
//! depth. A function of another file counts as writing every variable this
//! file shares and whatever is behind a pointer it is given. Two pointers may
//! lead to the same place, unless they are one pointer and the members or the
//! elements differ.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{bail, Context, Result};

use super::{shown, walk, Event, Step, CHANGE_NOTHING};

/// A name of the unit: a function, a variable or a member of a structure.
type Name = u32;

/// What one version's unit holds, as far as the order of evaluation goes.
#[derive(Debug, Default)]
pub struct Order {
    names: Names,
    symbols: Vec<Symbol>,
    /// The functions with a body, by name.
    bodies: BTreeMap<String, Body>,
    /// Functions used as a value anywhere: what a call through a pointer can
    /// reach.
    taken: BTreeSet<Name>,
    /// The address of `errno` is taken somewhere.
    errno_escapes: bool,
    /// What a call of each function does, at any depth, and under `None`
    /// what a call through a pointer does.
    calls: HashMap<Option<Name>, Total>,
}

/// What outlives a call, of what it reads and writes.
#[derive(Debug, Default, Clone)]
struct Total {
    reads: BTreeSet<Place>,
    writes: BTreeSet<Place>,
}

#[derive(Debug, Default)]
struct Names {
    ids: HashMap<String, Name>,
    texts: Vec<String>,
}

impl Names {
    fn id(&mut self, text: &str) -> Name {
        if let Some(id) = self.ids.get(text) {
            return *id;
        }
        let id = self.texts.len() as Name;
        self.texts.push(text.to_string());
        self.ids.insert(text.to_string(), id);
        id
    }

    fn text(&self, name: Name) -> &str {
        &self.texts[name as usize]
    }
}

#[derive(Debug, Default, Clone)]
struct Symbol {
    /// It keeps its value between calls: a global or a static local.
    lasting: bool,
    /// Code in another file can name it.
    shared: bool,
    /// Its address is taken somewhere in the unit.
    escaped: bool,
    has_body: bool,
    is_constructor: bool,
    gives_float: bool,
    /// For each parameter, whether it points to numbers that are `const`.
    reads_only: Vec<bool>,
}

#[derive(Debug)]
struct Body {
    name: Name,
    nodes: Vec<Node>,
    does: Effect,
}

/// One expression or statement. A node stands before its children.
#[derive(Debug, Default)]
struct Node {
    parent: usize,
    kind: String,
    /// Which statement, or which side effect.
    statement: String,
    /// The symbol, or the member.
    name: Option<Name>,
    value: String,
    of: Type,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Type {
    #[default]
    Other,
    Pointer,
    FunctionPointer,
    Array,
    Union,
    Structure,
    Function,
}

/// Where something is stored.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    root: Root,
    /// The way to a part of it.
    path: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Variable(Name),
    /// What this pointer variable points to.
    Behind(Name),
    /// What some pointer points to.
    Memory,
    Errno,
    /// Every variable that other files can name.
    Shared,
    /// What other files hold, and the order in which they are called.
    Outside,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Member(Name),
    /// An element, by its number when that is a constant.
    Element(Option<String>),
    /// A member of a union: all of them are in one place.
    Union,
}

impl From<Root> for Place {
    fn from(root: Root) -> Place {
        Place { root, path: Vec::new() }
    }
}

/// The places, each with the function whose call touches it; `None` where
/// the expression does so itself.
type Places = BTreeMap<Place, Option<Name>>;

/// What evaluating an expression does.
#[derive(Debug, Default)]
struct Effect {
    reads: Places,
    writes: Places,
    /// Writes that C does not order before the value is used: `i++`.
    pending: Vec<Place>,
    /// Where the value is, when it is an object that was not read yet.
    place: Option<Place>,
    /// The functions of this unit it calls.
    calls: BTreeSet<Name>,
    /// It calls through a pointer, or hands a function to other code.
    calls_any: bool,
    /// Functions it uses as a value.
    takes: BTreeSet<Name>,
    /// Variables it takes the address of.
    escapes: BTreeSet<Name>,
    takes_errno: bool,
}

/// Whether two ways from one place can lead to the same bytes.
fn meet(a: &[Part], b: &[Part]) -> bool {
    for parts in a.iter().zip(b) {
        match parts {
            (Part::Member(a), Part::Member(b)) if a != b => return false,
            (Part::Element(Some(a)), Part::Element(Some(b))) if a != b => return false,
            (Part::Member(_), Part::Member(_)) | (Part::Element(_), Part::Element(_)) => {}
            _ => return true,
        }
    }
    true
}

fn union(into: &mut Places, mut from: Places) {
    if into.len() < from.len() {
        std::mem::swap(into, &mut from);
    }
    for (place, by) in from {
        // Which call it was matters only for the reason: the lowest, so
        // that the order of merging does not.
        into.entry(place).and_modify(|known| *known = (*known).min(by)).or_insert(by);
    }
}

impl Effect {
    fn add(&mut self, other: Effect) {
        union(&mut self.reads, other.reads);
        union(&mut self.writes, other.writes);
        self.pending.extend(other.pending);
        self.calls.extend(other.calls);
        self.calls_any |= other.calls_any;
        self.takes.extend(other.takes);
        self.escapes.extend(other.escapes);
        self.takes_errno |= other.takes_errno;
    }

    /// The object it is, read.
    fn value(mut self) -> Effect {
        if let Some(place) = self.place.take() {
            self.reads.entry(place).or_insert(None);
        }
        self
    }
}

/// Functions of the C library that write where their arguments point and
/// change nothing else that lasts.
const WRITE_THROUGH_ARGUMENTS: &[&str] = &[
    "bcopy",
    "bzero",
    "free",
    "frexp",
    "memccpy",
    "memcpy",
    "memmove",
    "mempcpy",
    "memset",
    "modf",
    "realloc",
    "snprintf",
    "sprintf",
    "sscanf",
    "stpcpy",
    "stpncpy",
    "strcat",
    "strcpy",
    "strlcat",
    "strlcpy",
    "strncat",
    "strncpy",
    "strtod",
    "strtol",
    "strtoll",
    "strtoul",
    "strtoull",
    "vsnprintf",
    "vsprintf",
];

/// More library functions that change nothing: [`CHANGE_NOTHING`] is about
/// what a `const` function of the code may call, and this about any
/// expression. New memory is nothing that was there before.
const READ_ONLY: &[&str] = &[
    "__ctype_b_loc",
    "__ctype_tolower_loc",
    "__ctype_toupper_loc",
    "__errno_location",
    "atoi",
    "atol",
    "atoll",
    "calloc",
    "malloc",
    "strcspn",
    "strdup",
    "strndup",
    "strpbrk",
    "strspn",
];

/// The same for the compiler's own, behind `__builtin_`: a project can have a
/// function `expect` of its own.
const BUILTIN: &[&str] = &[
    "bswap16",
    "bswap32",
    "bswap64",
    "clz",
    "clzl",
    "clzll",
    "constant_p",
    "ctz",
    "ctzl",
    "ctzll",
    "expect",
    "ffs",
    "ffsl",
    "ffsll",
    "huge_val",
    "huge_valf",
    "inf",
    "inff",
    "isfinite",
    "isinf",
    "isnan",
    "nan",
    "nanf",
    "object_size",
    "parity",
    "popcount",
    "popcountl",
    "popcountll",
    "signbit",
];

/// The same for functions of numbers, `float` and `long double` ones too. Only
/// what is declared to give such a number is one: a project's `log` seldom is.
const OF_NUMBERS: &[&str] = &[
    "acos", "asin", "atan", "atan2", "cbrt", "ceil", "cos", "cosh", "exp", "fabs", "floor", "fmax", "fmin", "fmod",
    "hypot", "log", "log10", "log2", "pow", "round", "sin", "sinh", "sqrt", "tan", "tanh", "trunc",
];

/// A library function's plain name: `__builtin___memcpy_chk` is `memcpy`.
fn plain(name: &str) -> &str {
    let name = name.strip_prefix("__builtin_").unwrap_or(name);
    name.strip_prefix("__").and_then(|n| n.strip_suffix("_chk")).unwrap_or(name)
}

/// Whether a function of another file, called `name`, changes nothing.
fn is_harmless(name: &str, gives_float: bool) -> bool {
    let plain = plain(name);
    let of_numbers = |n: &str| OF_NUMBERS.contains(&n);
    CHANGE_NOTHING.contains(&plain)
        || READ_ONLY.contains(&plain)
        || name.strip_prefix("__builtin_").is_some_and(|n| BUILTIN.contains(&n))
        || gives_float && (of_numbers(plain) || plain.strip_suffix(['f', 'l']).is_some_and(of_numbers))
}

impl Order {
    /// Reads what `cbmc --show-symbol-table --json-ui` prints for a unit.
    /// Anything it cannot read is an error, never an expression left out.
    pub fn read(json: &str) -> Result<Order> {
        let mut reader = Reader::default();
        walk(json, &mut |path, event| reader.take(path, event))
            .context("cbmc's output is not the JSON it should be")?;
        reader.end_symbol();
        if !reader.errors.is_empty() {
            bail!("cbmc failed: {}", reader.errors.join("; "));
        }
        if !reader.listed {
            bail!("cbmc listed no symbols");
        }
        let Reader { mut order, values, .. } = reader;
        order.symbols.resize_with(order.names.texts.len(), Symbol::default);
        // What each function does by itself, and which variables a pointer
        // can lead to. The values that variables start with say that too.
        for (name, nodes) in values {
            let mut does = order.evaluate(&nodes, None);
            for escaped in std::mem::take(&mut does.escapes) {
                order.symbols[escaped as usize].escaped = true;
            }
            order.errno_escapes |= does.takes_errno;
            order.taken.extend(&does.takes);
            if order.symbols[name as usize].has_body {
                order.bodies.insert(order.names.text(name).to_string(), Body { name, nodes, does });
            }
        }
        order.follow_calls();
        Ok(order)
    }

    /// Why what the model says of `function` need not hold for the program,
    /// or `None`: an expression in it, or in code it reaches, whose result
    /// depends on an order that C leaves open.
    pub fn objection(&self, function: &str) -> Result<Option<String>> {
        let Some(root) = self.bodies.get(function) else { bail!("cbmc does not list {}", shown(function)) };
        let mut queue = vec![root.name];
        // These run first, in both versions.
        queue.extend(self.bodies.values().map(|b| b.name).filter(|n| self.symbols[*n as usize].is_constructor));
        let mut reached = BTreeSet::new();
        while let Some(name) = queue.pop() {
            let Some(body) = self.bodies.get(self.names.text(name)) else { continue };
            if !reached.insert(self.names.text(name)) {
                continue;
            }
            queue.extend(body.does.calls.iter().chain(&body.does.takes));
            if body.does.calls_any {
                queue.extend(&self.taken);
            }
        }
        // The function's own code first, then the others by name, so that
        // two runs give the same reason.
        reached.remove(function);
        let bodies = std::iter::once(function).chain(reached).filter_map(|name| self.bodies.get(name));
        Ok(bodies.into_iter().find_map(|body| {
            let mut found = Found { function: body.name, why: None };
            self.evaluate(&body.nodes, Some(&mut found));
            found.why
        }))
    }

    /// Fills `calls`: each function's own effect and those of what it calls,
    /// until nothing is added any more.
    fn follow_calls(&mut self) {
        let mut edges: HashMap<Option<Name>, Vec<Option<Name>>> = HashMap::new();
        edges.insert(
            None,
            self.taken.iter().filter(|n| self.symbols[**n as usize].has_body).map(|n| Some(*n)).collect(),
        );
        let mut calls: HashMap<Option<Name>, Total> = HashMap::from([(None, Total::default())]);
        for body in self.bodies.values() {
            let mut to: Vec<Option<Name>> = body.does.calls.iter().map(|n| Some(*n)).collect();
            to.extend(body.does.calls_any.then_some(None));
            edges.insert(Some(body.name), to);
            let outlives = |places: &Places| places.keys().filter_map(|p| self.outlives(p)).collect();
            let own = Total { reads: outlives(&body.does.reads), writes: outlives(&body.does.writes) };
            calls.insert(Some(body.name), own);
        }
        // Callees first: then one round is enough, but for recursion.
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        let mut starts: Vec<Option<Name>> = edges.keys().copied().collect();
        starts.sort();
        for start in starts {
            let mut stack = vec![(start, false)];
            while let Some((at, done)) = stack.pop() {
                if done {
                    order.push(at);
                } else if seen.insert(at) {
                    stack.push((at, true));
                    stack.extend(edges[&at].iter().map(|to| (*to, false)));
                }
            }
        }
        let mut grew = true;
        while grew {
            grew = false;
            for from in &order {
                let mut total = calls.remove(from).unwrap_or_default();
                let before = total.reads.len() + total.writes.len();
                for to in edges[from].iter().filter_map(|to| calls.get(to)) {
                    total.reads.extend(to.reads.iter().cloned());
                    total.writes.extend(to.writes.iter().cloned());
                }
                grew |= total.reads.len() + total.writes.len() > before;
                calls.insert(*from, total);
            }
        }
        self.calls = calls;
    }

    /// The place as a caller sees it; `None` for a variable that is gone.
    fn outlives(&self, place: &Place) -> Option<Place> {
        match place.root {
            Root::Variable(name) => self.symbols[name as usize].lasting.then(|| place.clone()),
            Root::Behind(_) => Some(Root::Memory.into()),
            _ => Some(place.clone()),
        }
    }

    /// Whether writing one can change the other.
    fn overlap(&self, a: &Place, b: &Place) -> bool {
        use Root::{Behind, Errno, Memory, Outside, Shared, Variable};
        match (a.root, b.root) {
            (Variable(x), Variable(y)) => x == y && meet(&a.path, &b.path),
            (Behind(x), Behind(y)) if x == y => meet(&a.path, &b.path),
            (Behind(_) | Memory, Behind(_) | Memory) => true,
            (Behind(_) | Memory, Variable(v)) | (Variable(v), Behind(_) | Memory) => self.symbols[v as usize].escaped,
            (Behind(_) | Memory, Errno) | (Errno, Behind(_) | Memory) => self.errno_escapes,
            (Shared, Variable(v)) | (Variable(v), Shared) => self.symbols[v as usize].shared,
            (Errno, Errno) | (Shared, Shared) | (Outside, Outside) => true,
            _ => false,
        }
    }

    /// What a function's body, or a variable's first value, does. With
    /// `found`, calls count with all they do, and the parts of each
    /// expression are held against each other.
    fn evaluate(&self, nodes: &[Node], mut found: Option<&mut Found>) -> Effect {
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (i, node) in nodes.iter().enumerate().skip(1) {
            children[node.parent].push(i);
        }
        let mut effects: Vec<Effect> = Vec::new();
        effects.resize_with(nodes.len(), Effect::default);
        // Backwards: each node stands before its children, however deep the
        // expression is.
        for i in (0..nodes.len()).rev() {
            let parts: Vec<Effect> = children[i].iter().map(|c| std::mem::take(&mut effects[*c])).collect();
            effects[i] = self.node(nodes, i, &children, parts, &mut found);
        }
        effects.swap_remove(0).value()
    }

    fn node(
        &self,
        nodes: &[Node],
        i: usize,
        children: &[Vec<usize>],
        mut parts: Vec<Effect>,
        found: &mut Option<&mut Found>,
    ) -> Effect {
        let node = &nodes[i];
        let kids = &children[i];
        match (node.kind.as_str(), node.statement.as_str()) {
            ("symbol", _) => {
                let mut effect = Effect::default();
                match node.name {
                    Some(name) if node.of == Type::Function => drop(effect.takes.insert(name)),
                    Some(name) => effect.place = Some(Root::Variable(name).into()),
                    None => {}
                }
                effect
            }
            ("member", _) if parts.len() == 1 => {
                let mut effect = parts.remove(0);
                if let Some(place) = &mut effect.place {
                    let of_union = nodes[kids[0]].of == Type::Union;
                    place.path.push(node.name.filter(|_| !of_union).map_or(Part::Union, Part::Member));
                }
                effect
            }
            ("index", _) if parts.len() == 2 => {
                let mut place = parts[0].place.take();
                if let Some(place) = &mut place {
                    place.path.push(Part::Element(constant(nodes, children, kids[1])));
                }
                Effect { place, ..self.unordered(parts, found) }
            }
            ("dereference", _) if parts.len() == 1 => {
                let pointer = kids[0];
                if node.of != Type::Function && self.is_errno(nodes, children, pointer) {
                    return Effect { place: Some(Root::Errno.into()), ..Effect::default() };
                }
                let place = (node.of != Type::Function).then(|| behind(nodes, children, pointer));
                Effect { place, ..parts.remove(0).value() }
            }
            ("address_of", _) if parts.len() == 1 => {
                let mut effect = parts.remove(0);
                match effect.place.take().map(|p| p.root) {
                    Some(Root::Variable(name)) => drop(effect.escapes.insert(name)),
                    Some(Root::Errno) => effect.takes_errno = true,
                    _ => {}
                }
                effect
            }
            ("side_effect", "function_call") if parts.len() == 2 => self.call(nodes, children, kids, parts, found),
            ("side_effect", "preincrement" | "predecrement" | "postincrement" | "postdecrement")
                if parts.len() == 1 =>
            {
                let place = parts[0].place.clone().unwrap_or_else(|| Root::Memory.into());
                let mut effect = parts.remove(0).value();
                self.store(&mut effect, place, None, found);
                effect
            }
            ("side_effect", assign) if assign.starts_with("assign") && parts.len() == 2 => {
                let place = parts[0].place.clone().unwrap_or_else(|| Root::Memory.into());
                if assign == "assign" {
                    parts[0].place = None;
                }
                // In `a = b = 0` both get one value, so if they are one
                // object it does not matter which is written last.
                let right = &nodes[kids[1]];
                let same_value = (right.kind == "side_effect" && right.statement == "assign")
                    .then(|| parts[1].pending.last().cloned())
                    .flatten();
                let mut effect = self.unordered(parts, found);
                self.store(&mut effect, place, same_value, found);
                effect
            }
            ("side_effect", "statement_expression") => ordered(parts, true),
            ("side_effect", "gcc_conditional_expression") | ("if" | "and" | "or" | "=>" | "comma", _) => {
                ordered(parts, false)
            }
            ("side_effect", what) => {
                let mut effect = self.unordered(parts, found);
                let mut places = vec![Place::from(Root::Memory)];
                if !what.starts_with("overflow") {
                    places.push(Root::Outside.into());
                }
                for place in places {
                    effect.reads.insert(place.clone(), None);
                    effect.writes.insert(place, None);
                }
                effect
            }
            // The lengths of an array with more than one are such parts too.
            ("code", "decl_block") => {
                let is_length = |k: &usize| {
                    let to = children[*k].first().and_then(|to| nodes[*to].name);
                    nodes[*k].statement == "assign" && to.is_some_and(|n| self.names.text(n).contains("$array_size"))
                };
                let (lengths, others): (Vec<_>, Vec<_>) = kids.iter().zip(parts).partition(|(k, _)| is_length(k));
                let lengths = self.unordered(lengths.into_iter().map(|(_, e)| e).collect(), found);
                ordered(std::iter::once(lengths).chain(others.into_iter().map(|(_, e)| e)).collect(), true)
            }
            ("code", _) => ordered(parts, true),
            _ => self.unordered(parts, found),
        }
    }

    /// Parts that C does not order, held against each other.
    fn unordered(&self, parts: Vec<Effect>, found: &mut Option<&mut Found>) -> Effect {
        let mut all = Effect::default();
        for part in parts {
            let part = part.value();
            if let Some(found) = found {
                for (writer, other) in [(&all, &part), (&part, &all)] {
                    for write in &writer.writes {
                        // Two writes are met once, from the first part's side.
                        let writes = other.writes.iter().filter(|_| std::ptr::eq(writer, &all));
                        for touch in other.reads.iter().chain(writes).filter(|touch| self.overlap(write.0, touch.0)) {
                            found.add(self.sentence(found.function, write, touch));
                        }
                    }
                }
            }
            all.add(part);
        }
        all
    }

    /// Writes `place` once the parts of `effect` have their values, which is
    /// not to say that what they left pending is done: `i = i++`. Only one
    /// that is surely the same object counts. Through two pointers it only
    /// may be, as in `s->buf[s->n++] = c`, and there gcc, at any level, and
    /// CBMC both finish the `++` first.
    fn store(&self, effect: &mut Effect, place: Place, harmless: Option<Place>, found: &mut Option<&mut Found>) {
        if let Some(found) = found {
            let is_same = |p: &&Place| match (p.root, place.root) {
                (Root::Variable(_), Root::Variable(_)) => self.overlap(p, &place),
                (Root::Behind(a), Root::Behind(b)) => a == b && self.overlap(p, &place),
                _ => false,
            };
            let mut pending = effect.pending.iter().filter(|p| Some(*p) != harmless.as_ref());
            if let Some(other) = pending.find(is_same) {
                found.add(self.sentence(found.function, (&place, &None), (other, &None)));
            }
        }
        effect.writes.insert(place.clone(), None);
        effect.pending.push(place);
    }

    fn call(
        &self,
        nodes: &[Node],
        children: &[Vec<usize>],
        kids: &[usize],
        mut parts: Vec<Effect>,
        found: &mut Option<&mut Found>,
    ) -> Effect {
        let arguments = &children[kids[1]];
        // `take`, `(*take)` and `(&take)` are one call.
        let mut at = kids[0];
        while ["dereference", "address_of", "typecast"].contains(&nodes[at].kind.as_str()) && children[at].len() == 1 {
            at = children[at][0];
        }
        let by_name = nodes[at].name.filter(|_| nodes[at].kind == "symbol" && nodes[at].of == Type::Function);
        if by_name.is_some() {
            parts[0] = Effect::default();
        }
        // The arguments, and which function it is, have no order; the call
        // comes after all of them.
        let mut effect = self.unordered(parts, found);
        effect.pending.clear();
        // For a reason, a call through a pointer goes by the pointer's name.
        let by = by_name.or_else(|| nodes[kids[0]..kids[1]].iter().find_map(|n| n.name));
        let mut any = by_name.is_none();
        let touch = |effect: &mut Effect, root: Root, writes: bool| {
            effect.reads.entry(root.into()).or_insert(by);
            if writes {
                effect.writes.entry(root.into()).or_insert(by);
            }
        };
        match by_name {
            Some(name) if self.symbols[name as usize].has_body => {
                effect.calls.insert(name);
                if found.is_some() {
                    self.add_call(&mut effect, Some(name), by);
                }
            }
            Some(name) if self.names.text(name).contains("builtin_va_") => {
                let list = arguments.first().and_then(|a| nodes[*a].name.filter(|_| nodes[*a].kind == "symbol"));
                touch(&mut effect, list.map_or(Root::Memory, Root::Variable), true);
            }
            _ => {
                let symbol = by_name.map(|name| &self.symbols[name as usize]);
                let given = |a: &usize| ![Type::Other, Type::Function].contains(&nodes[*a].of);
                let kept = |i: usize| symbol.is_some_and(|s| s.reads_only.get(i) == Some(&true));
                let reads = arguments.iter().any(given);
                let writes = arguments.iter().enumerate().any(|(i, a)| given(a) && !kept(i));
                let library = by_name.map_or("", |name| plain(self.names.text(name)));
                let harmless =
                    by_name.is_some_and(|n| is_harmless(self.names.text(n), symbol.is_some_and(|s| s.gives_float)));
                if reads {
                    touch(&mut effect, Root::Memory, writes && !harmless);
                }
                if !harmless && !WRITE_THROUGH_ARGUMENTS.contains(&library) {
                    touch(&mut effect, Root::Outside, true);
                    touch(&mut effect, Root::Shared, true);
                    // It may call a function that it is handed.
                    any |= arguments.iter().any(|a| nodes[*a].of == Type::FunctionPointer);
                }
            }
        }
        if any {
            effect.calls_any = true;
            if found.is_some() {
                self.add_call(&mut effect, None, by);
            }
        }
        effect
    }

    fn add_call(&self, effect: &mut Effect, callee: Option<Name>, by: Option<Name>) {
        let Some(total) = self.calls.get(&callee) else { return };
        for (from, into) in [(&total.reads, &mut effect.reads), (&total.writes, &mut effect.writes)] {
            for place in from {
                into.entry(place.clone()).or_insert(by);
            }
        }
    }

    fn is_errno(&self, nodes: &[Node], children: &[Vec<usize>], at: usize) -> bool {
        let callee = children[at].first().and_then(|c| nodes[*c].name);
        nodes[at].statement == "function_call" && callee.is_some_and(|n| self.names.text(n) == "__errno_location")
    }

    /// The reason: `write` is what one part writes and `touch` what the
    /// other reads or writes, each with the function that part calls for it.
    fn sentence(&self, function: Name, write: Touch, touch: Touch) -> String {
        // `f::1::x` is a variable of `f`.
        let name = |n: Name| shown(self.names.text(n).rsplit("::").next().unwrap_or_default());
        let variable = [write.0, touch.0].into_iter().find_map(|place| match place.root {
            Root::Variable(v) => Some(name(v)),
            Root::Errno => Some("errno".to_string()),
            _ => None,
        });
        let function = name(function);
        let open = "and C leaves open which comes first";
        match (variable, *write.1, *touch.1) {
            (Some(v), Some(callee), None) => {
                format!("{function} uses {v} beside a call of {}, which can change it, {open}", name(callee))
            }
            (Some(v), None, Some(callee)) => {
                format!("{function} changes {v} beside a call of {}, which can use it, {open}", name(callee))
            }
            (Some(v), None, None) => format!("{function} changes {v} and uses it again in one expression, {open}"),
            (None, Some(callee), None) => format!(
                "{function} uses what a pointer leads to beside a call of {}, which can change it, {open}",
                name(callee)
            ),
            (None, None, Some(callee)) => format!(
                "{function} changes what a pointer leads to beside a call of {}, which can use it, {open}",
                name(callee)
            ),
            (None, None, None) => format!(
                "{function} changes what a pointer leads to and uses what may be the same place in one expression, \
                 {open}"
            ),
            (v, Some(a), Some(b)) => {
                let what = v.unwrap_or_else(|| "what the other uses".into());
                match a == b {
                    true => {
                        format!("{function} calls {} twice in one expression, each can change {what}, {open}", name(a))
                    }
                    false => {
                        let (a, b) = (name(a).min(name(b)), name(a).max(name(b)));
                        format!("{function} calls {a} and {b} in one expression, one can change {what}, {open}")
                    }
                }
            }
        }
    }
}

/// A place and the function whose call touches it.
type Touch<'a> = (&'a Place, &'a Option<Name>);

/// What was found in one function: of several reasons the first in the
/// alphabet, whatever order they were met in.
struct Found {
    function: Name,
    why: Option<String>,
}

impl Found {
    fn add(&mut self, why: String) {
        if self.why.as_ref().is_none_or(|known| why < *known) {
            self.why = Some(why);
        }
    }
}

/// Parts in an order that C fixes. At the end of the first, and of a
/// `statement`, everything it does is done.
fn ordered(parts: Vec<Effect>, statement: bool) -> Effect {
    let mut all = Effect::default();
    for (i, part) in parts.into_iter().enumerate() {
        let mut part = part.value();
        if statement || i == 0 {
            part.pending.clear();
        }
        all.add(part);
    }
    all
}

/// Where the pointer that stands at `at` leads.
fn behind(nodes: &[Node], children: &[Vec<usize>], at: usize) -> Place {
    let variable = |i: usize| nodes[i].name.filter(|_| nodes[i].kind == "symbol" && nodes[i].of == Type::Pointer);
    let element = |name, number| Place { root: Root::Behind(name), path: vec![Part::Element(number)] };
    if let Some(name) = variable(at) {
        return element(name, Some("0".into()));
    }
    if let ("+", [a, b]) = (nodes[at].kind.as_str(), children[at].as_slice()) {
        for (pointer, number) in [(*a, *b), (*b, *a)] {
            if let Some(name) = variable(pointer) {
                return element(name, constant(nodes, children, number));
            }
        }
    }
    Root::Memory.into()
}

/// The digits of a constant, through the conversions around it.
fn constant(nodes: &[Node], children: &[Vec<usize>], mut at: usize) -> Option<String> {
    while nodes[at].kind == "typecast" && children[at].len() == 1 {
        at = children[at][0];
    }
    (nodes[at].kind == "constant" && !nodes[at].value.is_empty()).then(|| nodes[at].value.clone())
}

/// Takes the symbols from the JSON while it is read.
#[derive(Default)]
struct Reader {
    order: Order,
    listed: bool,
    message: String,
    errors: Vec<String>,
    /// Each symbol's value.
    values: Vec<(Name, Vec<Node>)>,
    now: Option<Name>,
    symbol: Draft,
    nodes: Vec<Node>,
    /// The nodes around the place that is being read, and how long the way
    /// to each is.
    open: Vec<(usize, usize)>,
}

/// A symbol while it is read.
#[derive(Default)]
struct Draft {
    is_static: bool,
    is_local: bool,
    is_function: bool,
    is_constructor: bool,
    gives_float: bool,
    /// For each parameter: a pointer to numbers, or to anything (`void`), and
    /// that these are `const`.
    parameters: Vec<(bool, bool)>,
}

impl Reader {
    fn take(&mut self, path: &[Step], event: Event) {
        use Step::{Index, Key};
        match path {
            [Index(_), Key("messageText")] => {
                if let Event::Text(text) = event {
                    self.message = text;
                }
            }
            [Index(_), Key("messageType")] => {
                if matches!(event, Event::Text(kind) if kind == "ERROR") {
                    self.errors.push(std::mem::take(&mut self.message));
                }
            }
            [Index(_), Key("symbolTable")] => self.listed = true,
            [Index(_), Key("symbolTable"), Key(name)] => {
                self.end_symbol();
                self.now = Some(self.order.names.id(name));
            }
            [Index(_), Key("symbolTable"), Key(_), Key("value"), ..] => self.value(path, event),
            [Index(_), Key("symbolTable"), Key(_), rest @ ..] => self.symbol.take(rest, event),
            _ => {}
        }
    }

    fn end_symbol(&mut self) {
        let symbol = std::mem::take(&mut self.symbol);
        let nodes = std::mem::take(&mut self.nodes);
        self.open.clear();
        let Some(name) = self.now.take() else { return };
        let has_body = symbol.is_function && nodes.first().is_some_and(|n| n.kind == "code");
        if symbol.is_function && !has_body && nodes.first().is_some_and(|n| !["nil", ""].contains(&n.kind.as_str())) {
            self.errors.push(format!("the text of {} is not listed", shown(self.order.names.text(name))));
        }
        let symbols = &mut self.order.symbols;
        if symbols.len() <= name as usize {
            symbols.resize_with(name as usize + 1, Symbol::default);
        }
        symbols[name as usize] = Symbol {
            lasting: symbol.is_static,
            shared: symbol.is_static && !symbol.is_local,
            escaped: false,
            has_body,
            is_constructor: symbol.is_constructor,
            gives_float: symbol.gives_float,
            reads_only: symbol.parameters.iter().map(|(plain, is_const)| *plain && *is_const).collect(),
        };
        if nodes.len() > 1 || has_body {
            self.values.push((name, nodes));
        }
    }

    fn value(&mut self, path: &[Step], event: Event) {
        use Step::{Index, Key};
        while self.open.last().is_some_and(|(_, way)| *way >= path.len()) {
            self.open.pop();
        }
        let Some((at, way)) = self.open.last().copied() else {
            self.nodes.push(Node::default());
            self.open.push((0, path.len()));
            return;
        };
        let node = &mut self.nodes[at];
        match (&path[way..], event) {
            ([Key("sub"), Index(_)], _) => {
                self.open.push((self.nodes.len(), path.len()));
                self.nodes.push(Node { parent: at, ..Node::default() });
            }
            ([Key("id")], Event::Text(id)) => node.kind = id,
            ([Key("namedSub"), Key("statement"), Key("id")], Event::Text(id)) => node.statement = id,
            ([Key("namedSub"), Key("identifier" | "component_name"), Key("id")], Event::Text(id)) => {
                node.name = Some(self.order.names.id(&id));
            }
            ([Key("namedSub"), Key("value"), Key("id")], Event::Text(id)) => node.value = id,
            // What a pointer points to can stand before the word `pointer`.
            ([Key("namedSub"), Key("type"), Key("id")], Event::Text(id)) => {
                node.of = match id.as_str() {
                    "pointer" if node.of == Type::FunctionPointer => Type::FunctionPointer,
                    "pointer" => Type::Pointer,
                    "array" => Type::Array,
                    "union" | "union_tag" => Type::Union,
                    "struct" | "struct_tag" => Type::Structure,
                    "code" => Type::Function,
                    _ => Type::Other,
                };
            }
            ([Key("namedSub"), Key("type"), Key("sub"), Index(0), Key("id")], Event::Text(id))
                if id == "code" && [Type::Other, Type::Pointer].contains(&node.of) =>
            {
                node.of = Type::FunctionPointer;
            }
            _ => {}
        }
    }
}

impl Draft {
    fn take(&mut self, path: &[Step], event: Event) {
        use Step::{Index, Key};
        match (path, event) {
            ([Key("isStaticLifetime")], Event::Word(word)) => self.is_static = word == "true",
            ([Key("isFileLocal")], Event::Word(word)) => self.is_local = word == "true",
            ([Key("type"), Key("id")], Event::Text(id)) => self.is_function = id == "code",
            ([Key("type"), Key("namedSub"), Key("return_type"), Key("id")], Event::Text(id)) => {
                self.is_constructor = id == "constructor";
                self.gives_float = id == "floatbv";
            }
            ([Key("type"), Key("namedSub"), Key("parameters"), Key("sub"), Index(i), rest @ ..], event) => {
                if self.parameters.len() <= *i {
                    self.parameters.resize(i + 1, (false, false));
                }
                let [Key("namedSub"), Key("type"), Key("sub"), Index(0), rest @ ..] = rest else { return };
                match (rest, event) {
                    ([Key("id")], Event::Text(id)) => {
                        let plain = ["empty", "signedbv", "unsignedbv", "floatbv", "c_bool"];
                        self.parameters[*i].0 = plain.contains(&id.as_str());
                    }
                    ([Key("namedSub"), Key("#constant"), Key("id")], Event::Text(id)) => {
                        self.parameters[*i].1 = id == "1";
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
