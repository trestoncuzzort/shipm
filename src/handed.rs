//! What a call hands to outside code through a pointer, or in a structure.
//!
//! An argument that is no number is told apart by what can be said of it
//! without its address, which is never the same in two programs: whether it is
//! null, which object of the source it points to and how far into it, whether
//! it leads into something an earlier call was given to write to, and the
//! bytes there. A pointer among those bytes is told apart the same way, one
//! step deep.
//!
//! The model checker picks one call, one byte of what it is handed and one
//! earlier argument, any of each, and only those are kept. That costs less
//! than keeping every byte, and nothing is cut off.
//!
//! The model is wider than the replay: where it says that something may differ
//! and the two programs do not show it, the answer is `unknown`, with the
//! argument named.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::Result;
use tree_sitter::Node;

use crate::cfuncs::{function_name, next_node, parse};
use crate::ctypes::{global_kind, GlobalKind, Kind, Typedefs};
use crate::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};
use crate::rename::Unit;
use crate::replay::Side;

/// How the check of an argument starts; the argument's name follows.
pub const ARGUMENT: &str = "shipm.argument.";

/// The argument at `position` of a call to `function`, as a reason names it.
pub fn argument(position: usize, function: &str) -> String {
    format!("argument {} of {function}", position + 1)
}

/// Something a pointer can lead to that has a name in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// What each version calls it in the texts that are checked; `None` where
    /// a version has none.
    old: Option<String>,
    new: Option<String>,
    /// The text that declares the old version's for the other unit.
    declared: String,
}

impl Named {
    /// What it is called in the texts of either version.
    pub fn in_both(&self) -> impl Iterator<Item = &str> {
        self.old.iter().chain(&self.new).map(String::as_str)
    }
}

/// A buffer of the harness, by the parameter it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buffer {
    pub parameter: usize,
    pub label: String,
    /// The parameter is a cursor into it.
    pub cursor: bool,
}

/// Everything a pointer is told apart by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub objects: Vec<Named>,
    pub buffers: Vec<Buffer>,
}

/// The file-scope variables and functions that `function` can hand over, by
/// what the source calls them. A constant has no name here: what it holds is
/// all it is. `outside` keeps its name in both versions.
pub fn objects(
    function: &str,
    old: (&Unit, &Typedefs),
    new: (&Unit, &Typedefs),
    outside: &[String],
    tracked: &[&str],
) -> Vec<Named> {
    let mut found = Vec::new();
    let variables = [old.0, new.0].map(|unit| unit.file_scope_variables());
    let defined = [old.0, new.0].map(|unit| unit.defined_variables());
    let mut reached = old.0.reachable(function).globals;
    reached.extend(new.0.reachable(function).globals);
    for name in reached {
        let decls = [variables[0].get(&name), variables[1].get(&name)];
        let is_plain = |decl: &&String, types| {
            let thread = decl.split_whitespace().any(|w| matches!(w, "__thread" | "_Thread_local" | "thread_local"));
            global_kind(decl, types) != GlobalKind::Constant && !thread
        };
        let is_new = decls[1].filter(|decl| is_plain(decl, new.1)).is_some();
        let is_old = decls[0].filter(|decl| is_plain(decl, old.1)).is_some();
        let is_tracked = tracked.contains(&name.as_str());
        let suffixed = is_tracked || defined[0].contains(&name);
        // The old one is declared by the new one's type.
        let alike = decls[0].is_some() && decls[0].map(|d| without_storage(d)) == decls[1].map(|d| without_storage(d));
        let own = format!("{name}{OLD_SUFFIX}");
        let declared = match suffixed && !is_tracked {
            true => format!("extern __typeof__({name}) {own};\n"),
            false => String::new(),
        };
        let old = (is_old && (is_tracked || alike)).then(|| if suffixed { own } else { name.clone() });
        if is_new || old.is_some() {
            let declared = if old.is_some() { declared } else { String::new() };
            found.push(Named { new: is_new.then(|| name.clone()), old, declared, name });
        }
    }
    let values = [old.0, new.0].map(|unit| unit.functions_as_values(function));
    let own = [old.0, new.0].map(|unit| unit.defined_functions());
    let all: BTreeSet<&String> = values.iter().flatten().collect();
    for name in all {
        let of = |side: usize, suffix: &str| match own[side].contains(name) {
            true => values[side].contains(name).then(|| format!("{name}{suffix}")),
            false => outside.contains(name).then(|| name.clone()),
        };
        let (mut old, new) = (of(0, OLD_SUFFIX), of(1, NEW_SUFFIX));
        let mut declared = String::new();
        if own[0].contains(name) {
            // Declared by the new version's type, as a variable is.
            old = old.filter(|_| own[1].contains(name));
            if old.is_some() {
                declared = format!("extern __typeof__({name}{NEW_SUFFIX}) {name}{OLD_SUFFIX};\n");
            }
        }
        if old.is_some() || new.is_some() {
            found.push(Named { name: name.clone(), old, new, declared });
        }
    }
    found
}

fn without_storage(decl: &str) -> String {
    decl.split_whitespace().filter(|w| !matches!(*w, "static" | "extern")).collect::<Vec<_>>().join(" ")
}

/// How an argument that is no number, and no `const char *`, is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memory {
    /// A structure or union that is handed over itself.
    pub by_value: bool,
    /// The type one element has, where its size is known.
    pub element: Option<String>,
    /// That type can hold a pointer.
    pub pointers: bool,
    /// It has padding that can be told: a structure without an open end.
    pub padded: bool,
    /// Its elements are characters, which a zero may end.
    pub characters: bool,
    /// The number of parameters after it that say together how many elements
    /// there are.
    pub lengths: usize,
}

impl Memory {
    /// How an argument of type `type_text` is read, or `None` where nothing
    /// can be said of it.
    pub fn of(type_text: &str, lengths: usize, types: &Typedefs) -> Option<Memory> {
        let kind = types.classify(type_text);
        if let Kind::Record { c_type } = kind {
            let pointers = types.holds_pointer(&c_type);
            let padded = !types.is_open_ended(&c_type);
            let element = Some(c_type);
            return Some(Memory { by_value: true, element, pointers, padded, characters: false, lengths: 0 });
        }
        if !types.is_pointer(type_text) {
            return None;
        }
        let pointee = types.pointee(type_text);
        let known = pointee.as_ref().filter(|p| types.has_size(p));
        let number = known.is_some_and(|p| matches!(types.classify(p), Kind::Int { .. } | Kind::Float { .. }));
        let characters = known.is_some_and(|p| {
            let base = types.base_type(p).unwrap_or_else(|| p.clone());
            matches!(base.as_str(), "char" | "signed char" | "unsigned char")
        });
        Some(Memory {
            by_value: false,
            pointers: !number && known.is_none_or(|p| types.holds_pointer(p)),
            padded: !number && known.is_some_and(|p| !types.is_open_ended(p)),
            element: known.cloned(),
            characters,
            lengths,
        })
    }

    /// The most bytes outside code is told of, as an expression over the
    /// parameters `shipm_a<j>`.
    fn most(&self, position: usize) -> Option<String> {
        if self.by_value {
            return Some(format!("sizeof shipm_a{position}"));
        }
        let numbers = (1..=self.lengths).map(|k| format!("(unsigned long)shipm_a{}", position + k));
        let numbers: Vec<String> = numbers.collect();
        let size = self.element.as_ref().filter(|_| !self.characters).map(|t| format!("sizeof({t})"));
        (!numbers.is_empty()).then(|| numbers.into_iter().chain(size).collect::<Vec<_>>().join(" * "))
    }

    fn pointer(&self, position: usize) -> String {
        let and = if self.by_value { "&" } else { "" };
        format!("(const void *){and}shipm_a{position}")
    }

    /// The model's reading of it.
    pub fn model(&self, position: usize) -> String {
        let most = self.most(position).unwrap_or("-1ul".into());
        format!("shipm_see({}, {most}, {})", self.pointer(position), self.pointers as u8)
    }

    /// The replay's report of it. `into`: the function that takes it, with
    /// what stands in front. What lies past the one element a pointer is
    /// declared to lead to is not shown: another member of the same structure
    /// is none of the outside code's.
    pub fn replay(&self, position: usize, into: &str) -> String {
        let one = self.element.as_ref().filter(|_| !self.characters).map(|t| format!("sizeof({t})"));
        let most = self.most(position).or(one).unwrap_or("-1ul".into());
        let ends = (self.characters && self.lengths == 0) as u8;
        let Some(element) = self.element.as_ref().filter(|_| self.padded) else {
            return format!("  {into}{}, {most}, {ends}, 0, 0);\n", self.pointer(position));
        };
        format!(
            "  {{\n    static {element} shipm_bits;\n    memset(&shipm_bits, 255, sizeof shipm_bits);\n    \
             __builtin_clear_padding(&shipm_bits);\n    \
             {into}{}, {most}, {ends}, (const unsigned char *)&shipm_bits, sizeof shipm_bits);\n  }}\n",
            self.pointer(position)
        )
    }
}

/// Checks of CBMC's that asking about a stray pointer must not set off.
pub const UNCHECKED: &str = "#pragma CPROVER check push\n#pragma CPROVER check disable \"pointer-primitive\"\n\
    #pragma CPROVER check disable \"pointer\"\n#pragma CPROVER check disable \"bounds\"\n\
    #pragma CPROVER check disable \"pointer-overflow\"\n";

/// Pointers whose value the model checker is free to choose: it can make one
/// lead into the memory of one version, which a stream never does. So nothing
/// is told by whether two arguments lead to the same object where one of them
/// has such a value in either version. No difference is lost by that: the
/// model checker can choose another value as well.
const STREAMS: [&str; 3] = ["stdin", "stdout", "stderr"];

/// What the model reads and compares arguments with.
pub fn model(names: &Names) -> String {
    let mut s = String::from(
        "/* What an argument leads to, told without its address. The model checker picks the call, the\n   \
           byte and the earlier argument to look at. */\n\
         int shipm_picked, shipm_picked_first, shipm_picked_slot;\n\
         unsigned long shipm_picked_byte, shipm_picked_inner;\n\
         const void *shipm_first[2];\n\
         struct shipm_sight {\n  const void *p;\n  int name;\n  long offset;\n  unsigned long room;\n  \
         _Bool on;\n  unsigned char byte;\n  const void *word;\n  int word_name;\n  unsigned long word_room;\n  _Bool word_on;\n  \
         unsigned char word_byte;\n  _Bool stray;\n  _Bool from;\n  long from_offset;\n};\n",
    );
    for o in &names.objects {
        s.push_str(&o.declared);
    }
    s.push_str(UNCHECKED);
    s.push_str("int shipm_named(const void *p)\n{\n  if (p == 0)\n    return 0;\n");
    for (side, of) in [(0, true), (1, false)] {
        let _ = writeln!(s, "  if (shipm_side == {side}) {{");
        for (k, o) in names.objects.iter().enumerate() {
            if let Some(name) = if of { &o.old } else { &o.new } {
                let _ =
                    writeln!(s, "    if (__CPROVER_same_object(p, (const void *)&{name}))\n      return {};", k + 1);
            }
        }
        for k in 0..2 * names.buffers.len() {
            let id = names.objects.len() + k + 1;
            let _ = writeln!(s, "    if (shipm_places[{side}][{k}] != 0 && __CPROVER_same_object(p, shipm_places[{side}][{k}]))\n      return {id};");
        }
        s.push_str("  }\n");
    }
    s.push_str("  return 0;\n}\n_Bool shipm_is_stream(const void *p)\n{\n");
    for o in names.objects.iter().filter(|o| STREAMS.contains(&o.name.as_str())) {
        // One variable of the C library's for both versions.
        if [&o.old, &o.new].iter().any(|own| own.as_ref() == Some(&o.name)) {
            let _ = writeln!(s, "  if (p == (const void *){})\n    return 1;", o.name);
        }
    }
    s.push_str(
        "  return 0;\n}\n\
         unsigned long shipm_room(const void *p)\n{\n  \
         return p != 0 && __CPROVER_r_ok(p, 1) ? __CPROVER_OBJECT_SIZE(p) - __CPROVER_POINTER_OFFSET(p) : 0;\n}\n\
         struct shipm_sight shipm_see(const void *p, unsigned long most, int words)\n{\n  \
         struct shipm_sight s;\n  s.p = p;\n  s.name = shipm_named(p);\n  \
         s.offset = (long)__CPROVER_POINTER_OFFSET(p);\n  s.room = shipm_room(p);\n  \
         s.on = shipm_picked_byte < most && shipm_picked_byte < s.room;\n  \
         s.byte = s.on ? ((const unsigned char *)p)[shipm_picked_byte] : 0;\n  \
         unsigned long at = shipm_picked_byte & ~7ul;\n  \
         s.word = words && s.on && s.room >= 8 && at <= s.room - 8 ? *(const void *const *)((const char *)p + at) : 0;\n  \
         s.word_name = s.word ? shipm_named(s.word) : 0;\n  \
         s.word_room = shipm_room(s.word);\n  s.word_on = shipm_picked_inner < s.word_room;\n  \
         s.word_byte = s.word_on ? ((const unsigned char *)s.word)[shipm_picked_inner] : 0;\n  \
         const void *first = shipm_first[shipm_side];\n  \
         s.stray = shipm_is_stream(first);\n  s.from = p != 0 && first != 0 && __CPROVER_same_object(p, first);\n  \
         s.from_offset = s.from ? s.offset - (long)__CPROVER_POINTER_OFFSET(first) : 0;\n  return s;\n}\n\
         /* The same byte, or both a part of pointers that lead to the same. */\n\
         _Bool shipm_same_byte(struct shipm_sight a, struct shipm_sight b)\n{\n  \
         if (a.p == b.p || !a.on || !b.on || a.byte == b.byte)\n    return 1;\n  \
         if (a.word == 0 || b.word == 0 || a.word_name != b.word_name)\n    return 0;\n  \
         if (__CPROVER_POINTER_OFFSET(a.word) != __CPROVER_POINTER_OFFSET(b.word))\n    return 0;\n  \
         if (a.word_name)\n    return 1;\n  \
         return a.word_room != 0 && b.word_room != 0 && (!a.word_on || !b.word_on || a.word_byte == b.word_byte);\n}\n\
         _Bool shipm_same_from(struct shipm_sight a, struct shipm_sight b)\n{\n  \
         return a.stray || b.stray || (a.from == b.from && a.from_offset == b.from_offset);\n}\n\
         _Bool shipm_same_sight(struct shipm_sight a, struct shipm_sight b)\n{\n  \
         /* One place for both: a string, or something of another file that neither changes. What a\n     \
            pointer of another file leads to cannot be read, and would be something else each time. */\n  \
         if (a.p == b.p)\n    return 1;\n  if (a.p == 0 || b.p == 0)\n    return 0;\n  \
         if (a.name != b.name || a.offset != b.offset || (!a.name && !shipm_same_from(a, b)))\n    return 0;\n  \
         /* Nothing can be read there and it has no name: only the same place is the same, or the same\n     \
            end of an object. */\n  \
         if (!a.name && a.p != b.p && (a.room == 0 || b.room == 0) && (a.room != b.room || a.offset <= 0))\n    \
         return 0;\n  return shipm_same_byte(a, b);\n}\n",
    );
    s.push_str("#pragma CPROVER check pop\n");
    s
}

/// What `shipm_stubs_begin` of the model does for it.
pub const MODEL_BEGIN: &str =
    "  int shipm_any_picked, shipm_any_first, shipm_any_slot;\n  unsigned long shipm_any_byte, shipm_any_inner;\n  \
     shipm_picked = shipm_any_picked;\n  shipm_picked_first = shipm_any_first;\n  shipm_picked_slot = shipm_any_slot;\n  \
     shipm_picked_byte = shipm_any_byte;\n  shipm_picked_inner = shipm_any_inner;\n";

/// What the replay of `side` does in `shipm_stubs_begin` to know the names.
pub fn replay_begin(names: &Names, side: Side) -> String {
    let mut s = String::new();
    for o in &names.objects {
        if let Some(own) = if side == Side::Old { &o.old } else { &o.new } {
            let _ = writeln!(s, "  shipm_name(\"{}\", (const void *)&{own});", o.name);
        }
    }
    s
}

/// What the replay's generated text calls in `replay_runtime.c` for it.
pub const RUNTIME_DECLARATIONS: &str = "\
void *memset(void *, int, __typeof__(sizeof 0));
void shipm_name(const char *name, const void *p);
void shipm_report_memory_arg(const void *p, unsigned long most, int ends, const unsigned char *bits, unsigned long size);
void shipm_report_memory(const char *what, const void *p, unsigned long most, int ends, const unsigned char *bits,
                         unsigned long size);
void shipm_report_text_of(const char *what, const char *text, int most);
";

/// What gcc's `-ftrivial-auto-var-init=pattern` fills a local variable with, as
/// the replay programs have it.
pub const FILL: &str = "\n/* A variable a version does not set holds what it holds in the replay. */\n\
    void shipm_fill(void *p, unsigned long size)\n{\n  if (size)\n    __CPROVER_array_set((char *)p, (char)254);\n}\n";

const FILL_DECLARED: &str = "void shipm_fill(void *, unsigned long); ";

/// `text`, one version's for the model, with every local variable that
/// `functions` leave without a value filled as gcc fills it for the replay.
/// What such a variable holds is any value to the model checker, another one in
/// each version, so that `struct stat s; stat(path, &s)` would hand over
/// something else each time. No line moves. `None` when there is no such
/// variable.
///
/// Only for the runs that compare what is handed over: what a version does
/// with a value it never set is looked at in the runs before.
pub fn filled(
    text: &str,
    functions: &BTreeSet<String>,
    suffix: &str,
    types: &Typedefs,
    tag: &Tag,
) -> Result<Option<String>> {
    let tree = parse(text)?;
    let mut edits: Vec<(usize, String)> = Vec::new();
    let mut cursor = tree.walk();
    let mut skip = false;
    while next_node(&mut cursor, skip) {
        let node = cursor.node();
        skip = false;
        if node.kind() != "function_definition" {
            continue;
        }
        skip = true;
        let name = function_name(node, text.as_bytes()).unwrap_or_default();
        if name.strip_suffix(suffix).is_some_and(|own| functions.contains(own)) {
            fill_locals(node, text, types, &mut edits);
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort();
    let mut out = String::with_capacity(text.len() + 256);
    let mut at = 0;
    for line in text.split_inclusive('\n').take_while(|line| line.trim_start().starts_with('#')) {
        at += line.len();
    }
    out.push_str(&text[..at]);
    out.push_str(&tag.apply(FILL_DECLARED));
    for (end, new) in edits {
        out.push_str(&text[at..end]);
        out.push_str(&tag.apply(&new));
        at = end;
    }
    out.push_str(&text[at..]);
    Ok(Some(out))
}

fn fill_locals(definition: Node, text: &str, types: &Typedefs, edits: &mut Vec<(usize, String)>) {
    let mut cursor = definition.walk();
    let mut addressed: BTreeSet<&str> = BTreeSet::new();
    let mut locals: Vec<(usize, &str, bool)> = Vec::new();
    while next_node(&mut cursor, false) {
        let node = cursor.node();
        match node.kind() {
            "pointer_expression" if text[node.byte_range()].starts_with('&') => {
                // `&x`, and `&x.member` and `&x[1]`, whose x is filled anyway.
                if let Some(of) = node.child_by_field_name("argument").filter(|n| n.kind() == "identifier") {
                    addressed.insert(&text[of.byte_range()]);
                }
            }
            "declaration"
                if node.parent().is_some_and(|p| matches!(p.kind(), "compound_statement" | "case_statement")) =>
            {
                declared(node, text, types, &mut locals);
            }
            _ => {}
        }
        if cursor.node().end_byte() > definition.end_byte() {
            break;
        }
    }
    for (at, name, always) in locals {
        if always || addressed.contains(name) {
            edits.push((at, format!(" shipm_fill((void *)&{name}, sizeof {name});")));
        }
    }
}

/// The variables of one declaration without a value: where it ends, the name,
/// and whether it is an array or a structure.
fn declared<'a>(node: Node, text: &'a str, types: &Typedefs, out: &mut Vec<(usize, &'a str, bool)>) {
    let mut c = node.walk();
    let lasts = |n: Node| {
        n.kind() == "storage_class_specifier" && !matches!(&text[n.byte_range()], "auto")
            || matches!(&text[n.byte_range()], "__thread" | "_Thread_local")
    };
    if node.has_error() || node.children(&mut c).any(lasts) {
        return;
    }
    let Some(type_node) = node.child_by_field_name("type") else { return };
    let type_text = &text[type_node.byte_range()];
    let record = matches!(type_node.kind(), "struct_specifier" | "union_specifier")
        || !matches!(types.classify(type_text), Kind::Int { .. } | Kind::Float { .. });
    let mut c = node.walk();
    for mut d in node.children_by_field_name("declarator", &mut c) {
        let mut always = record;
        loop {
            match d.kind() {
                "identifier" => {
                    out.push((node.end_byte(), &text[d.byte_range()], always));
                    break;
                }
                "array_declarator" => always = true,
                "pointer_declarator" => always = false,
                "parenthesized_declarator" | "attributed_declarator" => {}
                // One with a value, or a function.
                _ => break,
            }
            let Some(inner) = d.child_by_field_name("declarator").or_else(|| d.named_child(0)) else { break };
            d = inner;
        }
    }
}

/// Why two versions of `function` that hand over the same text may not: a
/// string with a zero byte inside is read up to that, by the check as by most
/// code, and the two do not have the same ones. `None` when they do.
pub fn unseen(function: &str, old: &Unit, new: &Unit) -> Result<Option<String>> {
    let read = |unit: &Unit| -> Result<Vec<String>> {
        let mut all = Vec::new();
        for text in unit.bodies(function).chain(unit.initial_values(function)) {
            strings_with_more(text, &mut all)?;
        }
        all.sort();
        all.dedup();
        Ok(all)
    };
    Ok((read(old)? != read(new)?)
        .then(|| "what follows a zero byte inside a string changed, and is not compared".into()))
}

/// The strings of `text`, as they are written, that have more behind a zero
/// byte.
fn strings_with_more(text: &str, out: &mut Vec<String>) -> Result<()> {
    if !text.contains("\\0") && !text.contains("\\x0") && !text.contains("\\u0000") {
        return Ok(());
    }
    // An initial value alone is no unit; as one's it is.
    let text = format!("void shipm_text(void) {{ {} }}", text);
    let tree = parse(&text)?;
    let mut cursor = tree.walk();
    let mut skip = false;
    while next_node(&mut cursor, skip) {
        let node = cursor.node();
        skip = matches!(node.kind(), "concatenated_string" | "string_literal");
        if skip {
            let string = &text[node.byte_range()];
            if has_more(string) {
                out.push(string.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
    }
    Ok(())
}

/// Whether anything stands behind a zero byte in the string literals `text`,
/// one after the other.
fn has_more(text: &str) -> bool {
    let bytes = text.as_bytes();
    let (mut inside, mut ended, mut k) = (false, false, 0);
    while k < bytes.len() {
        let c = bytes[k];
        k += 1;
        if c == b'"' {
            inside = !inside;
            continue;
        }
        if !inside {
            continue;
        }
        if ended {
            return true;
        }
        if c != b'\\' {
            continue;
        }
        let (first, digits, most): (usize, fn(&u8) -> bool, usize) = match bytes.get(k) {
            Some(b'x') => (k + 1, u8::is_ascii_hexdigit, usize::MAX),
            Some(b'0'..=b'7') => (k, |c| (b'0'..=b'7').contains(c), 3),
            _ => {
                k += 1;
                continue;
            }
        };
        let count = bytes[first..].iter().take(most).take_while(|c| digits(c)).count();
        ended = count > 0 && bytes[first..first + count].iter().all(|c| *c == b'0');
        k = first + count;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_goes_on_behind_a_zero_byte() {
        for text in [r#""user\0admin=1""#, r#""a\000b""#, r#""a\x00" "b""#, r#""\0\0""#] {
            assert!(has_more(text), "{text}");
        }
        for text in [r#""user""#, r#""a\0""#, r#""a\\0b""#, r#""\012a""#, r#""\x0a b""#, r#""a" "b\0""#] {
            assert!(!has_more(text), "{text}");
        }
    }

    #[test]
    fn a_local_without_a_value_is_filled() {
        let unit = "struct s { int a; };\nvoid out(void *);\nvoid f_x(int n)\n{\n  struct s a, b = { 1 };\n  int c, d, *e;\n  \
                    static int g;\n  char h[4];\n  out(&c);\n  for (int i; n;) out(0);\n}\nvoid g_x(void) { int c; out(&c); }\n";
        let (types, tag) = (Typedefs::from_unit(unit).unwrap(), Tag::of(&[unit]));
        let text = filled(unit, &BTreeSet::from(["f".to_string()]), "_x", &types, &tag).unwrap().unwrap();
        let text = tag.remove(&text);
        assert_eq!(text.lines().count(), unit.lines().count());
        assert!(text.contains("struct s a, b = { 1 }; shipm_fill((void *)&a, sizeof a);\n"), "{text}");
        assert!(text.contains("int c, d, *e; shipm_fill((void *)&c, sizeof c);\n"), "{text}");
        assert!(text.contains("char h[4]; shipm_fill((void *)&h, sizeof h);\n"), "{text}");
        assert!(text.contains("static int g;\n"), "{text}");
        assert!(text.ends_with("void g_x(void) { int c; out(&c); }\n"), "{text}");
    }
}
