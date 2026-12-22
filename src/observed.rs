//! What a function does that the comparison has no eyes for.
//!
//! Each read and write of a `volatile` object is part of what a program does:
//! a device sees two writes where a caller sees the last value. The same goes
//! for an atomic object, which another thread reads while the function runs.
//! The check compares values at calls and at the end, so a version that drops
//! one such write looks the same. And a few built-in functions of gcc have a
//! result that the model checker works out otherwise.
//!
//! [`unseen`] names the first of these a function reaches, and a `same` is
//! then `unknown`. A finding stands: the replay showed it.

use std::collections::BTreeSet;

use anyhow::Result;

use crate::cfuncs::{file_scope_items, next_node, parse};
use crate::endings::tokens;
use crate::rename::Unit;

/// The words that make an object one whose every access counts.
const QUALIFIERS: &[&str] = &["volatile", "__volatile", "__volatile__", "_Atomic"];

/// How the names of gcc's built-in atomic operations and fences start.
const ATOMIC: &[&str] = &["__atomic_", "__sync_", "__c11_atomic_"];

/// Fences of the processor, which only another thread or a device can tell
/// from nothing.
const FENCES: &[&str] = &[
    "__builtin_ia32_mfence",
    "__builtin_ia32_lfence",
    "__builtin_ia32_sfence",
    "__builtin_ia32_clflush",
    "_mm_mfence",
    "_mm_lfence",
    "_mm_sfence",
];

/// Built-in functions whose result CBMC settles otherwise than gcc: the sign
/// bit of a `float` is any nonzero number (gcc gives -2147483648, CBMC 1),
/// `__builtin_powi` is wrong in CBMC, and it does not follow the size of an
/// object.
const OTHERWISE: &[&str] = &[
    "__builtin_signbit",
    "__builtin_signbitf",
    "__builtin_signbitl",
    "__builtin_powi",
    "__builtin_powif",
    "__builtin_powil",
    "__builtin_object_size",
];

/// `__builtin___memcpy_chk` and its like end the program when the size they
/// are given is too small. CBMC does not read that size.
fn is_checked_copy(name: &str) -> bool {
    name.starts_with("__builtin___") && name.ends_with("_chk")
}

/// Why two versions of `function` that seem to do the same may not.
pub fn unseen(function: &str, old: &Unit, new: &Unit) -> Result<Option<String>> {
    for unit in [old, new] {
        let marked = Marked::read(unit.text())?;
        for body in unit.bodies(function) {
            if let Some(why) = marked.reason(&tokens(body)) {
                return Ok(Some(why));
            }
        }
    }
    Ok(None)
}

/// The names of a unit through which a volatile or an atomic object can be
/// reached: variables, functions that give one, types that hold one.
#[derive(Debug, Default)]
struct Marked {
    /// Variables, and functions that give a pointer to one.
    objects: BTreeSet<String>,
    /// Typedef names.
    types: BTreeSet<String>,
    /// Of structures and unions, which have names of their own.
    tags: BTreeSet<String>,
}

/// A declaration at file scope: its tokens and what it gives a name.
struct Item<'a> {
    tokens: Vec<&'a str>,
    objects: Vec<&'a str>,
    types: Vec<&'a str>,
    tags: Vec<&'a str>,
}

impl Marked {
    fn read(src: &str) -> Result<Marked> {
        let tree = parse(src)?;
        let mut items: Vec<Item> = Vec::new();
        for node in file_scope_items(&tree) {
            // A function's own text is read when it is reached.
            if node.kind() == "function_definition" {
                continue;
            }
            let mut item = Item {
                tokens: tokens(&src[node.byte_range()]),
                objects: Vec::new(),
                types: Vec::new(),
                tags: Vec::new(),
            };
            let mut cursor = node.walk();
            // The item itself first: `struct port { ... };` is one.
            loop {
                let part = cursor.node();
                match part.kind() {
                    "struct_specifier" | "union_specifier" if part.child_by_field_name("body").is_some() => {
                        item.tags.extend(part.child_by_field_name("name").map(|n| &src[n.byte_range()]));
                    }
                    // The parameters and the initializers of a declaration
                    // name things too. Taking them for names of its own marks
                    // more than there is, never less.
                    "identifier" => item.objects.push(&src[part.byte_range()]),
                    "type_identifier" if node.kind() == "type_definition" => {
                        let is_new = part.parent().is_some_and(|p| {
                            p.kind() != "struct_specifier"
                                && p.kind() != "union_specifier"
                                && p.kind() != "enum_specifier"
                        });
                        // The type a typedef starts from is an old name.
                        if is_new && node.child_by_field_name("type").map(|t| t.id()) != Some(part.id()) {
                            item.types.push(&src[part.byte_range()]);
                        }
                    }
                    _ => {}
                }
                if !next_node(&mut cursor, false) {
                    break;
                }
            }
            items.push(item);
        }
        // A type can hold one that is defined after it, through a pointer.
        let mut marked = Marked::default();
        let mut open = items;
        loop {
            let (found, rest): (Vec<Item>, Vec<Item>) =
                open.into_iter().partition(|item| marked.word(&item.tokens, false).is_some());
            if found.is_empty() {
                return Ok(marked);
            }
            for item in found {
                marked.objects.extend(item.objects.into_iter().map(String::from));
                marked.types.extend(item.types.into_iter().map(String::from));
                marked.tags.extend(item.tags.into_iter().map(String::from));
            }
            open = rest;
        }
    }

    /// The first token that means a volatile or an atomic object. Only a type
    /// passes that on to what is declared with it (`!in_code`): a member can
    /// have the name of a variable.
    fn word<'a>(&self, tokens: &[&'a str], in_code: bool) -> Option<&'a str> {
        let before = |k: usize| k.checked_sub(1).map_or("", |k| tokens[k]);
        tokens.iter().enumerate().find_map(|(k, token)| {
            let is_member = before(k) == "." || (before(k) == ">" && k > 1 && tokens[k - 2] == "-");
            let is_marked = match before(k) {
                "struct" | "union" => self.tags.contains(*token),
                _ if QUALIFIERS.contains(token) => !is_of_assembly(&tokens[..k]),
                _ if is_member => false,
                _ => self.types.contains(*token) || (in_code && self.objects.contains(*token)),
            };
            is_marked.then_some(*token)
        })
    }

    fn reason(&self, tokens: &[&str]) -> Option<String> {
        if holds_the_compiler(tokens) {
            return Some(
                "the code keeps the compiler from moving reads and writes across an asm with a memory clobber, and in \
                 which order another thread sees them is not compared"
                    .into(),
            );
        }
        let atomic = || {
            let is_atomic = |t: &&&str| ATOMIC.iter().any(|start| t.starts_with(start)) || FENCES.contains(t);
            tokens.iter().find(is_atomic).copied()
        };
        if let Some(word) = self.word(tokens, true).or_else(atomic) {
            return Some(format!(
                "the code uses {word}: each read and write of a volatile or an atomic object can be seen from outside, \
                 and those are not compared"
            ));
        }
        let name = tokens.iter().find(|t| OTHERWISE.contains(t) || is_checked_copy(t))?;
        Some(format!("the code calls {name}, whose result the model checker does not work out as gcc does"))
    }
}

/// Whether an `asm` among `tokens` says that it reads and writes memory: a
/// barrier for the compiler, as a fence is one for the processor. A word there
/// that is written with an escape counts as that one.
fn holds_the_compiler(tokens: &[&str]) -> bool {
    let is_asm = |t: &&str| matches!(*t, "asm" | "__asm" | "__asm__");
    let starts = tokens.iter().enumerate().filter(|(_, t)| is_asm(t)).map(|(k, _)| k);
    starts.into_iter().any(|k| {
        let mut depth = 0;
        let inside = tokens[k..].iter().skip_while(|t| **t != "(").take_while(|t| {
            depth += match **t {
                "(" => 1,
                ")" => -1,
                _ => 0,
            };
            depth > 0
        });
        // Strings side by side are one.
        let behind = inside.skip_while(|t| **t != ":").filter(|t| **t != "(");
        let said: String = behind.map(|t| t.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(t)).collect();
        said.contains("memory") || said.contains('\\')
    })
}

/// Whether the word behind `before` belongs to `asm volatile (...)`, which
/// the [`audit`](crate::audit) reads.
fn is_of_assembly(before: &[&str]) -> bool {
    let mut words = before.iter().rev().skip_while(|t| matches!(**t, "inline" | "__inline" | "__inline__" | "goto"));
    matches!(words.next(), Some(&("asm" | "__asm" | "__asm__")))
}
