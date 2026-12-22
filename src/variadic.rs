//! Arguments that no parameter of an outside function names.
//!
//! A stand-in is written from a declaration, which says nothing about what
//! comes after `...`: from `int printf(const char *, ...)` nobody can tell
//! that `printf("%u\n", x)` hands over an `unsigned`. The call can, and the
//! model checker's own listing of the linked program says what it made of it.
//! So each call after which something may follow gets a name of its own for
//! the first link ([`Calls::marked`]), the listing gives the types of what it
//! hands over ([`Calls::read`]), and from then on it calls a stand-in that has
//! a parameter for each ([`Calls::typed`]):
//!
//! ```c
//! int shipm_with_0_printf(const char *shipm_a0, unsigned int shipm_a1);
//! ```
//!
//! That is a stand-in like any other, and what it is given is compared like
//! any other argument. All of a function's stand-ins count their calls
//! together and give the same answers.
//!
//! What is left is not compared: a pointer to anything but `char`, a
//! structure, a `long double`, whatever a call that is not written as
//! `name(...)` hands over, and a `va_list`. [`uncompared`] says so.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use anyhow::Result;
use tree_sitter::Node;

use crate::audit::{self, Function, Handed, Known, Passed};
use crate::behind::{NOTHING_ELSE, UNSETTLED};
use crate::cfuncs::{next_node, parse};
use crate::ctypes::Typedefs;
use crate::model::{CFunction, CParam, Outcome};
use crate::names::Tag;
use crate::probe::{tokens, TokenKind};
use crate::stubs;

/// The types a call hands over after `...`, for one stand-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct With {
    /// The outside function.
    pub function: String,
    /// The stand-in's name.
    pub name: String,
    /// As C writes them, after the default promotions.
    pub types: Vec<&'static str>,
}

impl With {
    /// The declaration of the stand-in, from that of its function.
    pub fn prototype(&self, function: &CFunction) -> CFunction {
        let mut own = CFunction { name: self.name.clone(), ..function.clone() };
        own.params.retain(|p| p.type_text != "...");
        own.params.extend(self.types.iter().map(|t| CParam { name: String::new(), type_text: t.to_string() }));
        own
    }
}

/// A call written as `name(...)`.
#[derive(Debug)]
struct Call {
    function: String,
    /// Where the name stands.
    name: Range<usize>,
    /// Where the definition it is in starts.
    definition: usize,
    /// For each argument, whether it is written as something that can be an
    /// array, and not as a cast.
    may_be_array: Vec<bool>,
}

/// What a call is made to call, and the declaration of that.
struct Callee {
    name: String,
    declared: String,
}

/// The calls of both versions that may hand something over after `...`.
#[derive(Debug)]
pub struct Calls {
    /// In the old and in the new version's text, in order.
    calls: [Vec<Call>; 2],
    /// Which of `with` each one calls. `None` keeps the function's own name.
    calls_with: [Vec<Option<usize>>; 2],
    with: Vec<With>,
}

/// The outside functions that take more than they name, among `used`. One
/// that ends the run is left out: what a call hands over that does not return
/// is not compared.
pub fn open_ended(
    used: &BTreeSet<String>,
    defined: &BTreeSet<String>,
    no_return: &BTreeSet<String>,
    declared: [&[CFunction]; 2],
) -> BTreeSet<String> {
    let is_open = |name: &&String| {
        let mut all = declared.iter().flat_map(|prototypes| prototypes.iter()).filter(|p| p.name == **name).peekable();
        all.peek().is_some() && all.all(|p| p.params.last().is_some_and(|last| last.type_text == "..."))
    };
    let is_library = |name: &&String| !["__builtin_", "__CPROVER", "shipm_"].iter().any(|p| name.starts_with(p));
    let names = used.iter().filter(|n| !defined.contains(*n) && !no_return.contains(*n));
    names.filter(is_library).filter(is_open).cloned().collect()
}

impl Calls {
    /// The calls to `functions` in the old and the new version's text. A
    /// function whose name is written inside a definition as anything but
    /// `name(...)` is left out: a variable there may have the same name. So is
    /// one that links under another name than its own.
    pub fn find(texts: [&str; 2], functions: &BTreeSet<String>) -> Result<Calls> {
        let mut calls = [Vec::new(), Vec::new()];
        let mut other_uses = BTreeSet::new();
        for (calls, text) in calls.iter_mut().zip(texts).filter(|_| !functions.is_empty()) {
            read_calls(text, functions, calls, &mut other_uses)?;
        }
        for calls in &mut calls {
            calls.retain(|call| !other_uses.contains(&call.function));
        }
        let calls_with = calls.each_ref().map(|calls| vec![None; calls.len()]);
        Ok(Calls { calls, calls_with, with: Vec::new() })
    }

    pub fn is_empty(&self) -> bool {
        self.calls.iter().all(Vec::is_empty)
    }

    /// Each version's text with a name of its own for every call.
    pub fn marked(&self, texts: [&str; 2], tag: &Tag) -> [String; 2] {
        [0, 1].map(|side| {
            let callee = |k: usize, call: &Call| {
                let name = tag.apply(&mark(side, k));
                let declared = format!("__typeof__({}) {name}; ", call.function);
                Some(Callee { name, declared })
            };
            rewrite(texts[side], &self.calls[side], &callee)
        })
    }

    /// Reads what each call hands over from the `program` linked from the
    /// texts of [`Calls::marked`], and gives the program back as if every call
    /// had kept its function's name; a call whose arguments can all be
    /// compared then hands over nothing more. `enums` are the sizes of the
    /// program's enums in bits, with whether they are signed.
    pub fn read(
        &mut self,
        mut program: Vec<Function>,
        tag: &Tag,
        enums: &BTreeMap<String, (usize, bool)>,
    ) -> Vec<Function> {
        let mut marks: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (side, calls) in self.calls.iter().enumerate() {
            marks.extend((0..calls.len()).map(|k| (tag.apply(&mark(side, k)), (side, k))));
        }
        let mut handed: BTreeMap<&String, BTreeSet<&Vec<Handed>>> = BTreeMap::new();
        for (callee, arguments) in program.iter().flat_map(|f| &f.hands_more_to) {
            if let Some(callee) = callee {
                handed.entry(callee).or_default().insert(arguments);
            }
        }
        let mut compared = BTreeSet::new();
        for (name, arguments) in handed {
            // One call can stand at two places of the program, each with types
            // of its own.
            let (Some(&(side, k)), Some(arguments), 1) = (marks.get(name), arguments.first(), arguments.len()) else {
                continue;
            };
            let call = &self.calls[side][k];
            let named = call.may_be_array.len().checked_sub(arguments.len());
            let types = named.and_then(|named| {
                let each = arguments.iter().zip(&call.may_be_array[named..]);
                each.map(|(handed, may_be_array)| c_type(handed, *may_be_array, enums)).collect::<Option<Vec<_>>>()
            });
            let Some(types) = types else { continue };
            let known = self.with.iter().position(|w| w.function == call.function && same_sizes(&w.types, &types));
            let at = known.unwrap_or_else(|| {
                let name = format!("shipm_with_{}_{}", self.with.len(), call.function);
                self.with.push(With { function: call.function.clone(), name, types: types.clone() });
                self.with.len() - 1
            });
            // `int` where any call hands over a signed one: a negative number
            // is then shown as one.
            for (seen, t) in self.with[at].types.iter_mut().zip(types) {
                if !t.starts_with("unsigned") {
                    *seen = t;
                }
            }
            self.calls_with[side][k] = Some(at);
            compared.insert(name.clone());
        }

        let function = |name: &String| match marks.get(name) {
            Some(&(side, k)) => self.calls[side][k].function.clone(),
            None => name.clone(),
        };
        for f in &mut program {
            f.name = function(&f.name);
            f.calls = f.calls.iter().map(function).collect();
            f.takes = f.takes.iter().map(function).collect();
            let own = |p: Passed| Passed { callee: p.callee.as_ref().map(function), ..p };
            f.gives = f.gives.iter().map(function).collect();
            f.passes = std::mem::take(&mut f.passes).into_iter().map(own).collect();
            let more = std::mem::take(&mut f.hands_more_to).into_iter();
            let more = more.filter(|(callee, _)| callee.as_ref().is_none_or(|c| !compared.contains(c)));
            f.hands_more_to = more.map(|(callee, arguments)| (callee.as_ref().map(function), arguments)).collect();
        }
        program
    }

    /// The stand-ins the calls need, each once.
    pub fn with(&self) -> &[With] {
        &self.with
    }

    /// One version's text (`side` 0 is the old one) with each call that
    /// [`Calls::read`] knows the types of calling its stand-in, declared from
    /// the version's own prototypes. `text` holds the calls that the text
    /// given to [`Calls::find`] holds, in the same order.
    pub fn typed(&self, side: usize, text: &str, prototypes: &[CFunction], tag: &Tag) -> Result<String> {
        if self.with.is_empty() {
            return Ok(text.to_string());
        }
        let functions = self.calls[side].iter().map(|call| call.function.clone()).collect();
        let mut calls = Vec::new();
        read_calls(text, &functions, &mut calls, &mut BTreeSet::new())?;
        anyhow::ensure!(calls.len() == self.calls[side].len(), "the calls of a text changed with its names");
        let callee = |k: usize, call: &Call| {
            let with = &self.with[self.calls_with[side][k]?];
            let own = with.prototype(prototypes.iter().find(|p| p.name == call.function)?);
            Some(Callee { name: tag.apply(&with.name), declared: tag.apply(&format!("{}; ", stubs::head(&own))) })
        };
        Ok(rewrite(text, &calls, &callee))
    }
}

/// The name of call `k` of a version, for the first link.
fn mark(side: usize, k: usize) -> String {
    format!("shipm_call_{side}_{k}")
}

/// `text` with each call to what `callee` gives for it, which is declared
/// before the definition the call is in. No line moves.
fn rewrite(text: &str, calls: &[Call], callee: &dyn Fn(usize, &Call) -> Option<Callee>) -> String {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (k, call) in calls.iter().enumerate() {
        if let Some(Callee { name, declared }) = callee(k, call) {
            let before = (call.definition..call.definition, declared);
            if !edits.contains(&before) {
                edits.push(before);
            }
            edits.push((call.name.clone(), name));
        }
    }
    edits.sort_by_key(|(at, _)| at.start);
    let mut out = String::with_capacity(text.len() + 64 * edits.len());
    let mut last = 0;
    for (at, new) in edits {
        out.push_str(&text[last..at.start]);
        out.push_str(&new);
        last = at.end;
    }
    out + &text[last..]
}

/// Adds the calls to `functions` in the definitions of `text` to `calls`, and
/// each function a definition names in another way, or that is declared with
/// an assembler label, to `other_uses`.
fn read_calls(
    text: &str,
    functions: &BTreeSet<String>,
    calls: &mut Vec<Call>,
    other_uses: &mut BTreeSet<String>,
) -> Result<()> {
    let tree = parse(text)?;
    let mut definition = 0..0;
    let mut cursor = tree.walk();
    while next_node(&mut cursor, false) {
        let node = cursor.node();
        if node.kind() == "function_definition" && node.start_byte() >= definition.end {
            definition = node.byte_range();
        }
        if node.kind() != "identifier" {
            continue;
        }
        let Some(function) = functions.get(&text[node.byte_range()]) else { continue };
        if !definition.contains(&node.start_byte()) {
            // A label gives it another name for the linker, as glibc does to
            // `scanf`: a stand-in by its own name would answer to that one.
            let declared = text[node.end_byte()..].split(';').next().unwrap_or_default();
            if tokens(declared).any(|t| t.kind == TokenKind::Word && t.text.trim_matches('_') == "asm") {
                other_uses.insert(function.clone());
            }
            continue;
        }
        let call = node.parent().filter(|call| {
            call.kind() == "call_expression"
                && call.child_by_field_name("function").is_some_and(|f| f.id() == node.id())
        });
        match call.and_then(|call| call.child_by_field_name("arguments")) {
            Some(list) => {
                let mut inside = list.walk();
                let arguments = list.named_children(&mut inside).filter(|a| a.kind() != "comment");
                calls.push(Call {
                    function: function.clone(),
                    name: node.byte_range(),
                    definition: definition.start,
                    may_be_array: arguments.map(may_be_array).collect(),
                });
            }
            None => {
                other_uses.insert(function.clone());
            }
        }
    }
    Ok(())
}

/// Whether an argument is written as something that can be an array. The
/// linked program shows an array after `...` as it shows `(void *)array`.
fn may_be_array(mut argument: Node) -> bool {
    while argument.kind() == "parenthesized_expression" && argument.named_child_count() == 1 {
        let Some(inner) = argument.named_child(0) else { break };
        argument = inner;
    }
    let kinds = ["string_literal", "concatenated_string", "identifier", "field_expression", "subscript_expression"];
    kinds.contains(&argument.kind())
}

/// The type a number or a text has once it is handed over: small integers
/// become `int`, and `float` becomes `double`. `None` for anything else.
fn c_type(handed: &Handed, may_be_array: bool, enums: &BTreeMap<String, (usize, bool)>) -> Option<&'static str> {
    let integer = |bits: usize, signed: bool| match (bits, signed) {
        (1..32, _) | (32, true) => Some("int"),
        (32, false) => Some("unsigned int"),
        (64, true) => Some("long"),
        (64, false) => Some("unsigned long"),
        (128, true) => Some("__int128"),
        (128, false) => Some("unsigned __int128"),
        _ => None,
    };
    match handed {
        Handed::Integer { bits, signed } => integer(*bits, *signed),
        Handed::Enum(tag) => enums.get(tag).and_then(|(bits, signed)| integer(*bits, *signed)),
        Handed::Float { bits: 32 | 64 } => Some("double"),
        Handed::Text => Some("const char *"),
        Handed::Array if may_be_array => Some("const char *"),
        Handed::Float { .. } | Handed::Array | Handed::Other => None,
    }
}

/// Whether two calls hand over the same but for the sign of a type.
fn same_sizes(a: &[&str], b: &[&str]) -> bool {
    let size = |t: &str| match t {
        "unsigned int" => "int".to_string(),
        t => t.strip_prefix("unsigned ").unwrap_or(t).to_string(),
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| size(a) == size(b))
}

/// Why finding no difference in the linked `program` says too little, or
/// `None`: it hands an outside function an argument that is not compared,
/// after `...` or in a `va_list`. `declared` are the prototypes of the old and
/// of the new version, with the types they are written in.
pub fn uncompared(
    program: &[Function],
    known: &Known,
    outside: &BTreeSet<String>,
    declared: [(&[CFunction], &Typedefs); 2],
) -> Option<String> {
    if let Some(name) = audit::handed_more(program, known).first() {
        return Some(format!(
            "no difference found, but a call to {name} has an argument after the named ones that is not compared"
        ));
    }
    let hands_a_list = |name: &&String| {
        declared.iter().any(|(prototypes, types)| {
            let of_it = prototypes.iter().filter(|p| p.name == **name);
            of_it.flat_map(|p| &p.params).any(|p| types.is_argument_list(&p.type_text))
        })
    };
    let name = outside.iter().find(hands_a_list)?;
    Some(format!("no difference found, but a call to {name} hands over a va_list, whose arguments are not compared"))
}

/// `outcome`, and where it says there is no difference, or no other one
/// behind a crash both versions share, that this is not known, and `why`.
pub fn hold_back(outcome: Outcome, why: String) -> Outcome {
    match outcome {
        Outcome::Same { .. } => Outcome::Unknown { reason: why },
        Outcome::BothMisbehave { inputs, sanitizer, differences, reason } => {
            let settled = reason.as_deref() == Some(NOTHING_ELSE);
            let reason = if settled { Some(format!("{UNSETTLED}{why}")) } else { reason };
            Outcome::BothMisbehave { inputs, sanitizer, differences, reason }
        }
        finding => finding,
    }
}
