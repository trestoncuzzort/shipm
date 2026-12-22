//! What a C type is, as far as a differential harness needs to know.
//!
//! Type text comes from the parser (`const unsigned char *`, `u32`). Names a
//! project defines with `typedef` are resolved through a table read from
//! the same preprocessed unit, so `u8` or `gboolean` classify like the
//! types they stand for, while the harness keeps writing them by their own
//! names (an anonymous `enum` can only be named through its typedef).

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use tree_sitter::{Node, Tree};

use crate::cfuncs::{file_scope_items, next_node, parse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Integer types, `bool`, `char` and enums; `c_type` is the type as
    /// written, without qualifiers.
    Int {
        c_type: String,
    },
    /// `float` and `double` (not `long double`).
    Float {
        c_type: String,
    },
    /// A pointer to an `Int`, `Float` or `void` type: a buffer.
    Ptr {
        elem: String,
    },
    /// A pointer to a pointer to an `Int`, `Float` or `void` type: a cursor
    /// the function moves along a buffer (`const char **p`).
    Cursor {
        elem: String,
    },
    /// A structure or union passed by value; `c_type` as written, without
    /// qualifiers. Its bytes are an input like any other.
    Record {
        c_type: String,
    },
    Void,
    Unsupported(String),
}

/// How a file-scope variable the function reaches is handled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalKind {
    /// Starts from the same value in both copies and is compared after.
    Tracked,
    /// Read-only: each copy keeps its own initializer, nothing to compare.
    Constant,
    Unsupported(String),
}

/// What a pointer leads to, by its type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointed {
    /// The type says `const`. A typedef that hides one does not count.
    pub constant: bool,
    /// There are pointers in it, or what is in it is not known.
    pub holds_pointer: bool,
    pub is_bool: bool,
}

/// Qualifiers that do not change what a value is for comparison.
const QUALIFIERS: &[&str] = &[
    "const",
    "volatile",
    "restrict",
    "__restrict",
    "__restrict__",
    "__const",
    "__const__",
    "__volatile",
    "__volatile__",
    "_Atomic",
    "__extension__",
];

/// Words that make up the built-in integer types.
const INT_WORDS: &[&str] =
    &["signed", "unsigned", "char", "short", "int", "long", "_Bool", "bool", "__signed", "__signed__", "__int128"];

/// Common integer typedefs, for text read without the unit's typedefs.
const KNOWN_INT_NAMES: &[&str] = &[
    "size_t",
    "ssize_t",
    "ptrdiff_t",
    "intptr_t",
    "uintptr_t",
    "intmax_t",
    "uintmax_t",
    "wchar_t",
    "wint_t",
    "char16_t",
    "char32_t",
    "off_t",
    "time_t",
    "pid_t",
    "__int128_t",
    "__uint128_t",
];

/// Classifies type text without typedef information.
pub fn classify(type_text: &str) -> Kind {
    Typedefs::default().classify(type_text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Int,
    Float,
    Void,
    Other,
}

/// The typedefs of one unit: name to (base words, pointer levels), or
/// `None` for array and function typedefs. Also what each structure, union
/// and typedef of the unit holds, to tell which ones hold pointers.
#[derive(Debug, Clone, Default)]
pub struct Typedefs {
    map: HashMap<String, Option<(Vec<String>, usize)>>,
    /// By `struct tag`, `union tag` or typedef name.
    holds: HashMap<String, Holds>,
}

/// What a value of a type holds, as far as pointers go: whether it holds
/// one itself, and the named types it holds by value.
#[derive(Debug, Clone, Default)]
struct Holds {
    pointer: bool,
    /// Its last member is an array without a size.
    open_ended: bool,
    inner: Vec<String>,
}

impl Typedefs {
    /// Reads every file-scope `typedef` of a unit, and every structure and
    /// union it defines.
    pub fn from_unit(src: &str) -> Result<Typedefs> {
        Ok(Typedefs::from_tree(&parse(src)?, src))
    }

    /// [`Typedefs::from_unit`], read from `tree`, the parse of `src`.
    pub fn from_tree(tree: &Tree, src: &str) -> Typedefs {
        let mut map = HashMap::new();
        collect_typedefs(tree, src.as_bytes(), &mut map);
        let mut holds = HashMap::new();
        collect_holds(tree, src.as_bytes(), &mut holds);
        Typedefs { map, holds }
    }

    /// Whether a value of type `c_type` (a structure or union, as the
    /// parser writes it) holds a pointer anywhere inside it: in a member, in
    /// a member's member, behind a typedef. A type the unit does not define
    /// counts as holding one, the safe answer for what this is used for.
    pub fn holds_pointer(&self, c_type: &str) -> bool {
        let mut seen: HashSet<String> = HashSet::new();
        let mut open = vec![unqualified(c_type)];
        while let Some(key) = open.pop() {
            if seen.contains(&key) {
                continue;
            }
            match self.holds.get(&key) {
                Some(held) if held.pointer => return true,
                Some(held) => open.extend(held.inner.iter().cloned()),
                None if !self.is_known_number(&key) => return true,
                None => {}
            }
            seen.insert(key);
        }
        false
    }

    /// Whether a structure or union ends in an array without a size, itself or
    /// in a member, or may: the unit does not define it.
    pub fn is_open_ended(&self, c_type: &str) -> bool {
        let mut seen: HashSet<String> = HashSet::new();
        let mut open = vec![unqualified(c_type)];
        while let Some(key) = open.pop() {
            match self.holds.get(&key) {
                _ if seen.contains(&key) => continue,
                Some(held) if held.open_ended => return true,
                Some(held) => open.extend(held.inner.iter().cloned()),
                None if !self.is_known_number(&key) => return true,
                None => {}
            }
            seen.insert(key);
        }
        false
    }

    /// Whether an argument of this type is a pointer: to anything, by whatever
    /// name, an array or a function that decays to one among them.
    pub fn is_pointer(&self, type_text: &str) -> bool {
        let Some((words, stars)) = split_type(type_text.trim()) else { return true };
        match self.resolve(&words, 0) {
            Some((_, added, _)) => stars + added > 0,
            // A typedef of an array or a function.
            None => true,
        }
    }

    /// What a pointer type leads to, as C writes it without qualifiers, where
    /// the text itself says so (`struct s *`, `char **`) or a typedef does.
    pub fn pointee(&self, type_text: &str) -> Option<String> {
        let (words, stars) = split_type(type_text.trim())?;
        let (_, added, under) = self.resolve(&words, 0)?;
        match stars {
            0 if added == 1 => Some(under.join(" ")),
            0 => None,
            _ => Some(format!("{}{}", words.join(" "), " *".repeat(stars - 1))),
        }
    }

    /// Whether the unit says what size the type `c_type` has.
    pub fn has_size(&self, c_type: &str) -> bool {
        let Some((words, stars)) = split_type(c_type) else { return false };
        let Some((base, added, under)) = self.resolve(&words, 0) else { return false };
        match base {
            _ if stars + added > 0 => true,
            Base::Int | Base::Float => under.first().is_none_or(|w| w != "enum"),
            Base::Void => false,
            Base::Other => self.holds.contains_key(&under.join(" ")),
        }
    }

    /// [`Typedefs::holds_pointer`] for the structure or union with this tag,
    /// whichever of the two it is.
    pub fn tagged_holds_pointer(&self, tag: &str) -> bool {
        let keys = [format!("struct {tag}"), format!("union {tag}")];
        let mut defined = keys.iter().filter(|key| self.holds.contains_key(*key)).peekable();
        defined.peek().is_none() || defined.any(|key| self.holds_pointer(key))
    }

    /// Whether the unit defines a union with this tag.
    pub fn is_union(&self, tag: &str) -> bool {
        self.holds.contains_key(&format!("union {tag}"))
    }

    /// The tag of each structure and union the unit defines, and whether a
    /// value of it holds a pointer, as [`Typedefs::holds_pointer`] has it.
    pub fn tags(&self) -> Vec<(&str, bool)> {
        let mut inside: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut holding: HashSet<&str> = HashSet::new();
        let mut open: Vec<&str> = Vec::new();
        for (key, held) in &self.holds {
            let known = |name: &String| self.holds.contains_key(name) || self.is_known_number(name);
            if held.pointer || !held.inner.iter().all(known) {
                open.push(key);
            }
            for name in &held.inner {
                inside.entry(name).or_default().push(key);
            }
        }
        while let Some(key) = open.pop() {
            if holding.insert(key) {
                open.extend(inside.get(key).into_iter().flatten());
            }
        }
        let tag = |key: &'_ str| key.split_once(' ').filter(|(word, _)| ["struct", "union"].contains(word)).is_some();
        let keys = self.holds.keys().map(String::as_str).filter(|key| tag(key));
        keys.map(|key| (&key[key.find(' ').map_or(0, |at| at + 1)..], holding.contains(key))).collect()
    }

    fn is_known_number(&self, name: &str) -> bool {
        KNOWN_INT_NAMES.contains(&name) || is_stdint(name)
    }

    pub fn classify(&self, type_text: &str) -> Kind {
        let original = type_text.trim();
        let unsupported = || Kind::Unsupported(original.to_string());
        let Some((words, stars)) = split_type(original) else { return unsupported() };
        let Some((base, added, under)) = self.resolve(&words, 0) else { return unsupported() };
        let own = words.join(" ");
        match (stars + added, base) {
            (0, Base::Int) => Kind::Int { c_type: own },
            (0, Base::Float) => Kind::Float { c_type: own },
            (0, Base::Void) => Kind::Void,
            (1, Base::Int | Base::Float | Base::Void) => {
                Kind::Ptr { elem: if stars == 1 { own } else { under.join(" ") } }
            }
            (2, Base::Int | Base::Float | Base::Void) => {
                Kind::Cursor { elem: if added == 0 { own } else { under.join(" ") } }
            }
            (0, Base::Other) if matches!(under.first().map(String::as_str), Some("struct" | "union")) => {
                Kind::Record { c_type: own }
            }
            _ => unsupported(),
        }
    }

    /// The built-in number type that type text written with a typedef name
    /// stands for (`u32` gives `unsigned int`, an enum gives `enum`). `None`
    /// when the text names a built-in type itself, or names no integer or
    /// floating-point type.
    pub fn base_type(&self, type_text: &str) -> Option<String> {
        let (words, stars) = split_type(type_text.trim())?;
        if stars != 0 {
            return None;
        }
        let (base, added, under) = self.resolve(&words, 0)?;
        (added == 0 && matches!(base, Base::Int | Base::Float) && under != words).then(|| under.join(" "))
    }

    /// The built-in number type that a value's bytes, or the elements behind
    /// a pointer or in an array, are read as, when the type text does not
    /// say so itself: [`Typedefs::base_type`] for a number, and for `u8 *`,
    /// `u8 []` or `bytes` (`typedef unsigned char *bytes`) `unsigned char`.
    pub fn number_type(&self, type_text: &str) -> Option<String> {
        let (Kind::Ptr { elem } | Kind::Cursor { elem }) = self.classify(type_text) else {
            return self.base_type(element_text(type_text));
        };
        let number = self.base_type(&elem).unwrap_or(elem);
        (number_text(type_text) != Some(number.clone())).then_some(number)
    }

    /// Whether type text says `const char *`, `char` by a typedef name
    /// (`const gchar *`) included. A typedef that hides the pointer or the
    /// `const` does not count.
    pub fn is_text(&self, type_text: &str) -> bool {
        let Some((pointee, _)) = type_text.split_once('*') else { return false };
        let is_const = pointee.split_whitespace().any(|w| matches!(w, "const" | "__const" | "__const__"));
        let Kind::Ptr { elem } = self.classify(type_text) else { return false };
        is_const && (elem == "char" || self.base_type(&elem).as_deref() == Some("char"))
    }

    /// What a value of this type leads to. `None` for one that is no pointer to
    /// an object: a number, a structure, a function.
    pub fn pointed(&self, type_text: &str) -> Option<Pointed> {
        let unknown = Some(Pointed { constant: false, holds_pointer: true, is_bool: false });
        if type_text.contains(")(") || type_text.contains(") (") {
            return None;
        }
        let Some((words, stars)) = split_type(type_text.trim()) else { return unknown };
        let Some((base, added, under)) = self.resolve(&words, 0) else { return unknown };
        if stars + added == 0 {
            return None;
        }
        let to = if stars == 1 { &words } else { &under };
        let holds_pointer = stars + added > 1
            || match base {
                Base::Int | Base::Float | Base::Void => false,
                Base::Other => to.join(" ") != "long double" && self.holds_pointer(&to.join(" ")),
            };
        let before = type_text.rsplit_once('*').map_or("", |(before, _)| before);
        let last = before.rsplit('*').next().unwrap_or_default();
        let constant = stars > 0 && last.split_whitespace().any(|w| matches!(w, "const" | "__const" | "__const__"));
        let is_bool = !holds_pointer && matches!(under.first().map(String::as_str), Some("_Bool" | "bool"));
        Some(Pointed { constant, holds_pointer, is_bool })
    }

    /// Whether type text says `va_list`, the arguments after some function's
    /// `...`, by whatever typedef name.
    pub fn is_argument_list(&self, type_text: &str) -> bool {
        let resolved = split_type(type_text.trim()).and_then(|(words, _)| self.resolve(&words, 0));
        resolved.is_some_and(|(_, _, under)| under == ["__builtin_va_list"])
    }

    /// Follows typedef names down to a base type. Gives its kind, the
    /// pointer levels the typedefs added, and the words right under the
    /// pointer a typedef added (the element type of `typedef u8 *bytes`).
    fn resolve(&self, words: &[String], hops: u32) -> Option<(Base, usize, Vec<String>)> {
        if hops > 64 {
            return None;
        }
        if let [name] = words {
            if let Some(entry) = self.map.get(name) {
                let (inner, inner_stars) = entry.as_ref()?;
                let (base, deeper, under) = self.resolve(inner, hops + 1)?;
                let under = if *inner_stars > 0 && deeper == 0 { inner.clone() } else { under };
                return Some((base, inner_stars + deeper, under));
            }
        }
        Some((base_kind(words), 0, words.to_vec()))
    }
}

/// The number type that type text names by itself, for a number or for the
/// elements behind a pointer or in an array (as [`global_type`] writes one):
/// `const int`, `int *` and `int []` give `int`.
pub fn number_text(type_text: &str) -> Option<String> {
    match classify(element_text(type_text)) {
        Kind::Int { c_type } | Kind::Float { c_type } => Some(c_type),
        Kind::Ptr { elem } | Kind::Cursor { elem } => Some(elem),
        Kind::Void | Kind::Record { .. } | Kind::Unsupported(_) => None,
    }
}

/// `int []` without its brackets.
fn element_text(type_text: &str) -> &str {
    type_text.trim_end_matches("[]").trim_end()
}

/// The size in bytes of a built-in number type on the machines shipm runs
/// on, where `long` has 8. `None` for a type whose size its name does not
/// give (an enum, a project's own name).
pub fn size_of(c_type: &str) -> Option<usize> {
    let words: Vec<String> = c_type.split_whitespace().map(String::from).collect();
    let has = |word: &str| words.iter().any(|w| w == word);
    match base_kind(&words) {
        _ if words.is_empty() => None,
        Base::Float if has("float") => Some(4),
        Base::Float => Some(8),
        Base::Int if has("enum") => None,
        Base::Int if has("char") || has("bool") || has("_Bool") => Some(1),
        Base::Int if has("short") => Some(2),
        Base::Int if has("__int128") || has("__int128_t") || has("__uint128_t") => Some(16),
        Base::Int if has("long") || has("size_t") || has("ssize_t") => Some(8),
        Base::Int
            if words
                .iter()
                .all(|w| matches!(w.as_str(), "int" | "signed" | "unsigned" | "__signed" | "__signed__")) =>
        {
            Some(4)
        }
        _ => None,
    }
}

/// A declaration of one file-scope variable, standing alone, taken apart.
struct Variable {
    /// The type its elements are made of, as written, without qualifiers.
    type_text: String,
    constant: bool,
    /// The declarators wrapped around the name, from the outside in, and
    /// whether each is constant itself.
    wrapped: Vec<(&'static str, bool)>,
}

/// `None` for a declaration that cannot be read.
fn variable(decl: &str) -> Option<Variable> {
    let tree = parse(decl).ok()?;
    let src = decl.as_bytes();
    let root = tree.root_node();
    let mut cursor = root.walk();
    let d = root.named_children(&mut cursor).find(|n| n.kind() == "declaration")?;
    let type_node = d.child_by_field_name("type")?;
    let mut node = d.child_by_field_name("declarator")?;
    if node.kind() == "init_declarator" {
        node = node.child_by_field_name("declarator")?;
    }
    let mut wrapped = Vec::new();
    while node.kind() != "identifier" {
        let what = match node.kind() {
            "pointer_declarator" => Some(("pointer", has_const(node, src))),
            "array_declarator" => Some(("array", false)),
            "function_declarator" => Some(("function", false)),
            "parenthesized_declarator" | "attributed_declarator" => None,
            _ => return None,
        };
        node = match what {
            Some(_) => node.child_by_field_name("declarator")?,
            None => first_declarator(node)?,
        };
        wrapped.extend(what);
    }
    Some(Variable {
        type_text: node_text(type_node, src).split_whitespace().collect::<Vec<_>>().join(" "),
        constant: has_const(d, src),
        wrapped,
    })
}

/// How a file-scope variable is handled, from a declaration of it standing
/// alone (as `rename::Unit::file_scope_variables` gives it).
pub fn global_kind(decl: &str, types: &Typedefs) -> GlobalKind {
    let Some(v) = variable(decl) else {
        return GlobalKind::Unsupported(format!("unreadable declaration {decl}"));
    };
    // The object itself is what the innermost wrapper other than an array
    // makes it: an array of X is constant when X is.
    match v.wrapped.iter().rev().find(|(kind, _)| *kind != "array") {
        Some(("pointer", true)) => return GlobalKind::Constant,
        Some(_) => return GlobalKind::Unsupported("pointer".into()),
        None => {}
    }
    if v.constant {
        return GlobalKind::Constant;
    }
    match types.classify(&v.type_text) {
        Kind::Int { .. } | Kind::Float { .. } => GlobalKind::Tracked,
        Kind::Ptr { .. } => GlobalKind::Unsupported("pointer".into()),
        _ => GlobalKind::Unsupported(v.type_text),
    }
}

/// The type of a tracked file-scope variable, from its declaration: `int`,
/// or `u8 []` for an array, with one `[]` for each dimension.
pub fn global_type(decl: &str) -> String {
    variable(decl).map_or(String::new(), |v| {
        let arrays = v.wrapped.iter().filter(|(kind, _)| *kind == "array").count();
        format!("{}{}{}", v.type_text, if arrays > 0 { " " } else { "" }, "[]".repeat(arrays))
    })
}

/// Whether an integer type is unsigned, from its name alone (`unsigned
/// long`, `uint32_t`, `size_t`, `bool`). Unknown names count as signed.
pub fn is_unsigned(c_type: &str) -> bool {
    c_type.split_whitespace().any(|w| w == "unsigned" || w == "_Bool" || w == "bool")
        || c_type.starts_with("uint")
        || c_type.starts_with("__uint")
        || c_type.starts_with("u_int")
        || matches!(c_type, "size_t" | "uintptr_t" | "uintmax_t" | "char16_t" | "char32_t" | "wint_t")
}

/// Type text without its qualifiers and with regular spacing: `const char*`
/// and `char *` both give `char *`. What a value is, for telling whether two
/// versions of a function take the same arguments.
pub fn unqualified(type_text: &str) -> String {
    let spaced = type_text.replace('*', " * ");
    spaced.split_whitespace().filter(|w| !QUALIFIERS.contains(w)).collect::<Vec<_>>().join(" ")
}

/// Whether a parameter's name says it holds a length or a count: `n`, or a
/// name ending in len, length, size, count, cap, capacity, bytes or sz.
pub fn is_length_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "n" || ["len", "length", "size", "count", "cap", "capacity", "bytes", "sz"].iter().any(|s| n.ends_with(s))
}

/// A declaration of `name` with the type `type_text` as the parser gives
/// it: `uint8_t *buf`, `int n`, or `void (*cb)(int)` for a function pointer.
pub fn declare(type_text: &str, name: &str) -> String {
    if let Some(open) = type_text.find("(*") {
        let stars = type_text[open + 1..].bytes().take_while(|b| *b == b'*').count();
        let at = open + 1 + stars;
        return format!("{}{name}{}", &type_text[..at], &type_text[at..]);
    }
    if type_text.ends_with('*') {
        format!("{type_text}{name}")
    } else {
        format!("{type_text} {name}")
    }
}

/// Splits type text into its base words and pointer levels, qualifiers
/// dropped. `None` for anything with parentheses or brackets (function
/// pointers, arrays) or with a name after a `*`.
fn split_type(text: &str) -> Option<(Vec<String>, usize)> {
    if text.contains(['(', ')', '[', ']']) {
        return None;
    }
    let spaced = text.replace('*', " * ");
    let mut base = Vec::new();
    let mut stars = 0;
    for token in spaced.split_whitespace() {
        if QUALIFIERS.contains(&token) {
            continue;
        }
        if token == "*" {
            stars += 1;
        } else if stars > 0 {
            return None;
        } else {
            base.push(token.to_string());
        }
    }
    (!base.is_empty()).then_some((base, stars))
}

fn base_kind(words: &[String]) -> Base {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    match w.as_slice() {
        ["void"] => Base::Void,
        ["float"] | ["double"] => Base::Float,
        ["enum", ..] => Base::Int,
        ["struct", ..] | ["union", ..] => Base::Other,
        [single] if KNOWN_INT_NAMES.contains(single) || is_stdint(single) => Base::Int,
        ws if ws.iter().all(|x| INT_WORDS.contains(x)) => Base::Int,
        _ => Base::Other,
    }
}

/// `int8_t` to `uint64_t`, their `_least`/`_fast` forms, the `__`-prefixed
/// spellings libc uses, and BSD's `u_int32_t`.
fn is_stdint(word: &str) -> bool {
    let w = word.trim_start_matches('_');
    let w = w.strip_prefix('u').map_or(w, |rest| rest.trim_start_matches('_'));
    let Some(rest) = w.strip_prefix("int") else { return false };
    let rest = rest.strip_prefix("_least").or_else(|| rest.strip_prefix("_fast")).unwrap_or(rest);
    matches!(rest, "8_t" | "16_t" | "32_t" | "64_t")
}

fn collect_typedefs(tree: &Tree, src: &[u8], map: &mut HashMap<String, Option<(Vec<String>, usize)>>) {
    for item in file_scope_items(tree).into_iter().filter(|n| n.kind() == "type_definition") {
        let Some(ty) = item.child_by_field_name("type") else { continue };
        let base = match ty.kind() {
            "enum_specifier" => Some(vec!["enum".to_string()]),
            "struct_specifier" | "union_specifier" => Some(vec!["struct".to_string()]),
            _ => split_type(node_text(ty, src)).filter(|(_, s)| *s == 0).map(|(w, _)| w),
        };
        let mut c = item.walk();
        for d in item.children_by_field_name("declarator", &mut c) {
            if let Some((name, stars)) = typedef_declarator(d, src) {
                // The parser reads the kernel's `typedef __signed__ char
                // __s8;` as one that names `char`. No typedef can.
                if INT_WORDS.contains(&name.as_str()) {
                    continue;
                }
                let value = match (&base, stars) {
                    (Some(words), Some(stars)) => Some((words.clone(), stars)),
                    _ => None,
                };
                map.entry(name).or_insert(value);
            }
        }
    }
}

/// Records what every named structure, union and typedef in `node` holds.
/// Function bodies are skipped: a type defined there is no parameter's.
fn collect_holds(tree: &Tree, src: &[u8], out: &mut HashMap<String, Holds>) {
    let mut cursor = tree.walk();
    let mut skip = false;
    while next_node(&mut cursor, skip) {
        let node = cursor.node();
        skip = node.kind() == "compound_statement";
        match node.kind() {
            "struct_specifier" | "union_specifier" => {
                if let (Some(name), Some(body)) = (node.child_by_field_name("name"), node.child_by_field_name("body")) {
                    let key = format!("{} {}", record_word(node), node_text(name, src));
                    out.entry(key).or_insert_with(|| body_holds(body, src));
                }
            }
            "type_definition" => {
                if let Some(ty) = node.child_by_field_name("type") {
                    let base = type_holds(ty, src);
                    let mut c = node.walk();
                    for d in node.children_by_field_name("declarator", &mut c) {
                        if let Some((name, _)) = typedef_declarator(d, src) {
                            let held = Holds { pointer: base.pointer || has_pointer(d), ..base.clone() };
                            out.entry(name).or_insert(held);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// `struct` or `union`, for a structure or union specifier.
fn record_word(node: Node) -> &'static str {
    if node.kind() == "union_specifier" {
        "union"
    } else {
        "struct"
    }
}

/// What the members listed in a structure or union body hold, those of a
/// structure or union written out in place among them.
fn body_holds(body: Node, src: &[u8]) -> Holds {
    let mut held = Holds::default();
    let mut open = vec![body];
    while let Some(body) = open.pop() {
        let mut cursor = body.walk();
        for field in body.named_children(&mut cursor).filter(|n| n.kind() == "field_declaration") {
            if let Some(ty) = field.child_by_field_name("type") {
                match written_out(ty) {
                    Some(inner) => open.push(inner),
                    None => held.inner.extend(named_type(ty, src)),
                }
            }
            let mut c = field.walk();
            for d in field.children_by_field_name("declarator", &mut c) {
                held.pointer |= has_pointer(d);
                held.open_ended |= d.kind() == "array_declarator"
                    && d.child_by_field_name("size").is_none_or(|size| node_text(size, src) == "0");
            }
        }
    }
    held
}

/// What a value of the type a type node names holds: a structure or union
/// written out in place is read on the spot, a named one is looked up later.
fn type_holds(ty: Node, src: &[u8]) -> Holds {
    match written_out(ty) {
        Some(body) => body_holds(body, src),
        None => Holds { inner: named_type(ty, src).into_iter().collect(), ..Holds::default() },
    }
}

/// The member list of a structure or union type written out in place.
fn written_out(ty: Node) -> Option<Node> {
    matches!(ty.kind(), "struct_specifier" | "union_specifier").then(|| ty.child_by_field_name("body")).flatten()
}

/// The name a type node looks a type up by; `None` for a built-in type.
fn named_type(ty: Node, src: &[u8]) -> Option<String> {
    match ty.kind() {
        "struct_specifier" | "union_specifier" => {
            let name = ty.child_by_field_name("name").map_or("", |n| node_text(n, src));
            Some(format!("{} {name}", record_word(ty)))
        }
        "type_identifier" => Some(node_text(ty, src).to_string()),
        _ => None,
    }
}

/// Whether a declarator makes a pointer anywhere: `*p`, `*names[4]`,
/// `(*fn)(int)`.
fn has_pointer(node: Node) -> bool {
    let mut cursor = node.walk();
    loop {
        if cursor.node().kind() == "pointer_declarator" {
            return true;
        }
        if !next_node(&mut cursor, false) {
            return false;
        }
    }
}

/// The name a typedef declarator defines, and its pointer levels (`None`
/// for an array or function typedef).
fn typedef_declarator(mut node: Node, src: &[u8]) -> Option<(String, Option<usize>)> {
    let mut stars = 0;
    let mut plain = true;
    loop {
        node = match node.kind() {
            "type_identifier" | "primitive_type" | "identifier" => {
                return Some((node_text(node, src).to_string(), plain.then_some(stars)));
            }
            "pointer_declarator" => {
                stars += 1;
                node.child_by_field_name("declarator")?
            }
            "array_declarator" | "function_declarator" => {
                plain = false;
                node.child_by_field_name("declarator")?
            }
            "parenthesized_declarator" | "attributed_declarator" => first_declarator(node)?,
            _ => return None,
        };
    }
}

fn first_declarator(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let found = node
        .named_children(&mut cursor)
        .find(|c| !matches!(c.kind(), "attribute_specifier" | "attribute_declaration" | "ms_call_modifier"));
    found
}

/// Whether `node` has a `const` qualifier among its own children.
fn has_const(node: Node, src: &[u8]) -> bool {
    let mut cursor = node.walk();
    let found = node
        .children(&mut cursor)
        .any(|c| c.kind() == "type_qualifier" && matches!(node_text(c, src), "const" | "__const"));
    found
}

fn node_text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("")
}
