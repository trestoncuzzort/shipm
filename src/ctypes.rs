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
                None if !(KNOWN_INT_NAMES.contains(&key.as_str()) || is_stdint(&key)) => return true,
                None => {}
            }
            seen.insert(key);
        }
        false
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

    /// Whether type text says `const char *`, `char` by a typedef name
    /// (`const gchar *`) included. A typedef that hides the pointer or the
    /// `const` does not count.
    pub fn is_text(&self, type_text: &str) -> bool {
        let Some((pointee, _)) = type_text.split_once('*') else { return false };
        let is_const = pointee.split_whitespace().any(|w| matches!(w, "const" | "__const" | "__const__"));
        let Kind::Ptr { elem } = self.classify(type_text) else { return false };
        is_const && (elem == "char" || self.base_type(&elem).as_deref() == Some("char"))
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

/// How a file-scope variable is handled, from a declaration of it standing
/// alone (as `rename::Unit::file_scope_variables` gives it).
pub fn global_kind(decl: &str, types: &Typedefs) -> GlobalKind {
    let unreadable = || GlobalKind::Unsupported(format!("unreadable declaration {decl}"));
    let Ok(tree) = parse(decl) else { return unreadable() };
    let src = decl.as_bytes();
    let root = tree.root_node();
    let mut cursor = root.walk();
    let Some(d) = root.named_children(&mut cursor).find(|n| n.kind() == "declaration") else {
        return unreadable();
    };
    let (Some(type_node), Some(mut node)) = (d.child_by_field_name("type"), d.child_by_field_name("declarator")) else {
        return unreadable();
    };
    if node.kind() == "init_declarator" {
        match node.child_by_field_name("declarator") {
            Some(inner) => node = inner,
            None => return unreadable(),
        }
    }

    // The declarators wrapped around the name, from the outside in.
    let mut chain: Vec<(&str, bool)> = Vec::new();
    loop {
        let next = match node.kind() {
            "identifier" => break,
            "pointer_declarator" => {
                chain.push(("pointer", has_const(node, src)));
                node.child_by_field_name("declarator")
            }
            "array_declarator" => {
                chain.push(("array", false));
                node.child_by_field_name("declarator")
            }
            "function_declarator" => {
                chain.push(("function", false));
                node.child_by_field_name("declarator")
            }
            "parenthesized_declarator" | "attributed_declarator" => first_declarator(node),
            _ => None,
        };
        match next {
            Some(n) => node = n,
            None => return unreadable(),
        }
    }

    // The object itself is what the innermost wrapper other than an array
    // makes it: an array of X is constant when X is.
    match chain.iter().rev().find(|(kind, _)| *kind != "array") {
        Some(("pointer", true)) => return GlobalKind::Constant,
        Some(_) => return GlobalKind::Unsupported("pointer".into()),
        None => {}
    }
    if has_const(d, src) {
        return GlobalKind::Constant;
    }
    let type_text = node_text(type_node, src);
    match types.classify(type_text) {
        Kind::Int { .. } | Kind::Float { .. } => GlobalKind::Tracked,
        Kind::Ptr { .. } => GlobalKind::Unsupported("pointer".into()),
        _ => GlobalKind::Unsupported(type_text.split_whitespace().collect::<Vec<_>>().join(" ")),
    }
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
                            let held = Holds { pointer: base.pointer || has_pointer(d), inner: base.inner.clone() };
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
        None => Holds { pointer: false, inner: named_type(ty, src).into_iter().collect() },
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
