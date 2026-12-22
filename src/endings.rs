//! The ways C code ends a run without returning, and what the check does
//! about each.
//!
//! CBMC ends a path at `exit` or `abort` without a word, and steps over
//! `__builtin_unreachable`: a version that ends there would drop out of the
//! comparison, and a hostile change would end as `same`. So each call that
//! ends a run is renamed to a stand-in that says so, in the model and in the
//! replay programs alike, as a failed `assert` is.
//!
//! On an input where the first version ends its run, the model has nothing to
//! return to. How both end is compared by a harness of its own, in which the
//! old version's end runs the new version (see
//! [`Plan::ends`](crate::harness::Plan::ends)); [`can_end`] says when.
//!
//! One thing is left that the model cannot see: [`unseen`] names it, and it
//! turns a `same` into `unknown`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::Result;

use crate::names::Tag;
use crate::rename::Unit;
use crate::stubs;

/// A function that ends the program, whatever a unit declares about it.
#[derive(Debug, PartialEq, Eq)]
pub struct Ending {
    pub name: &'static str,
    /// What the check renames it to. The real name stays free: the replay
    /// runtime and the C library call `_exit` and `abort` themselves.
    pub stand_in: &'static str,
    /// It takes an exit status.
    pub status: bool,
    /// The replay keeps the real one, because a sanitizer reports it with
    /// its line.
    pub sanitized: bool,
}

impl Ending {
    /// What it does, which a few go by two names for.
    pub fn kind(&self) -> &'static str {
        let name = self.name.strip_prefix("__builtin_").unwrap_or(self.name);
        if name == "_Exit" {
            "_exit"
        } else {
            name
        }
    }

    /// Functions registered to run at the end still run, and can read every
    /// global variable.
    pub fn runs_handlers(&self) -> bool {
        matches!(self.kind(), "exit" | "quick_exit")
    }
}

/// Whether two runs that ended themselves, as a replay writes it
/// (`exit(1)`, `die()`, `assert(n > 0)`), ended alike: by the same function
/// with the same status. What an assert checks is no part of that.
pub fn is_same_end(was: &str, is: &str) -> bool {
    let plain = |end: &str| -> String {
        let (name, rest) = end.split_once('(').unwrap_or((end, ""));
        match ENDINGS.iter().find(|e| e.name == name) {
            _ if name == "assert" => name.into(),
            Some(e) => format!("{}({rest}", e.kind()),
            None => end.into(),
        }
    };
    plain(was) == plain(is)
}

const fn ending(name: &'static str, stand_in: &'static str, status: bool) -> Ending {
    Ending { name, stand_in, status, sanitized: false }
}

pub const ENDINGS: &[Ending] = &[
    ending("exit", "shipm_exit", true),
    ending("_exit", "shipm__exit", true),
    ending("_Exit", "shipm__Exit", true),
    ending("quick_exit", "shipm_quick_exit", true),
    ending("abort", "shipm_abort", false),
    ending("__builtin_exit", "shipm_builtin_exit", true),
    ending("__builtin__exit", "shipm_builtin__exit", true),
    ending("__builtin__Exit", "shipm_builtin__Exit", true),
    ending("__builtin_abort", "shipm_builtin_abort", false),
    ending("__builtin_trap", "shipm_builtin_trap", false),
    Ending { sanitized: true, ..ending("__builtin_unreachable", "shipm_builtin_unreachable", false) },
];

/// The endings `function` can reach in its unit, by the names written
/// there. One the unit defines itself is a function like any other.
pub fn reached(unit: &Unit, function: &str) -> Vec<&'static Ending> {
    among(unit, &unit.reachable(function).functions)
}

/// The endings any function of the unit calls.
pub fn anywhere(unit: &Unit) -> Vec<&'static Ending> {
    among(unit, &unit.defined_functions())
}

fn among(unit: &Unit, functions: &BTreeSet<String>) -> Vec<&'static Ending> {
    let (mentions, defined) = (unit.mentions(functions), unit.defined_functions());
    ENDINGS.iter().filter(|e| mentions.contains_key(e.name) && !defined.contains(e.name)).collect()
}

/// An ending the linked units still use by its real name. The model has
/// every call renamed, so this one hides: behind a label
/// (`void bye(int) __asm__("exit")`) or in a table of functions. CBMC would
/// end the path silently.
pub fn hidden(undefined: &BTreeSet<String>) -> Option<&'static str> {
    ENDINGS.iter().map(|e| e.name).find(|name| undefined.contains(*name))
}

/// `text` with each of `renames` (from, to) applied and each of `endings`
/// declared, the names it writes with `tag` in them. The declarations share
/// the line they are put in front of, so every line keeps its number.
pub fn rewrite(text: String, renames: &[(&str, &str)], endings: &[&Ending], tag: &Tag) -> Result<String> {
    if renames.is_empty() && endings.is_empty() {
        return Ok(text);
    }
    let endings_too = endings.iter().map(|e| (e.name, e.stand_in));
    let renames: Vec<(&str, String)> =
        renames.iter().copied().chain(endings_too).map(|(from, to)| (from, tag.apply(to))).collect();
    let renames: Vec<(&str, &str)> = renames.iter().map(|(from, to)| (*from, to.as_str())).collect();
    let text = Unit::parse(text)?.rename_all(&renames);
    let mut declared = String::new();
    for e in endings {
        let _ = write!(declared, "{} __attribute__((__noreturn__)); ", tag.apply(&signature(e)));
    }
    let at = front(&text);
    Ok(format!("{}{declared}{}", &text[..at], &text[at..]))
}

/// Where [`rewrite`] puts its declarations: a line that starts with # (a
/// pragma) takes nothing in front of it.
pub fn front(text: &str) -> usize {
    text.split_inclusive('\n').take_while(|line| line.trim_start().starts_with('#')).map(str::len).sum()
}

/// The head of an ending's stand-in.
pub fn signature(e: &Ending) -> String {
    format!("void {}({})", e.stand_in, if e.status { "int shipm_status" } else { "void" })
}

/// One version: its unit, the endings it calls and the functions it declares
/// not to return.
pub struct Version<'a> {
    pub unit: &'a Unit,
    pub endings: &'a [&'static Ending],
    pub no_return: &'a BTreeSet<String>,
}

/// Why two versions of `function` that seem to do the same may not: a
/// `cleanup` attribute runs a function at the end of a scope, and CBMC
/// ignores it.
pub fn unseen(function: &str, old: &Unit, new: &Unit) -> Option<String> {
    [old, new]
        .iter()
        .any(|unit| unit.bodies(function).any(has_cleanup))
        .then(|| "a cleanup attribute, which the model checker ignores, runs code at the end of a scope".into())
}

/// Whether `function` can end its run without returning: by an ending, a
/// failed `assert`, or a call to an outside function that does not return.
pub fn can_end(function: &str, v: &Version) -> bool {
    let defined = v.unit.defined_functions();
    let ends = |name: &String| name == stubs::ASSERT_FAIL || (v.no_return.contains(name) && !defined.contains(name));
    !v.endings.is_empty() || v.unit.names_used(function).iter().any(ends)
}

/// Whether a declaration in `body` carries `__attribute__((cleanup(f)))` or
/// `[[gnu::cleanup(f)]]`.
fn has_cleanup(body: &str) -> bool {
    let tokens = tokens(body);
    let is_cleanup = |t: &&str| matches!(*t, "cleanup" | "__cleanup__");
    tokens.iter().enumerate().any(|(k, token)| match *token {
        "__attribute__" | "__attribute" => in_parentheses(&tokens[k + 1..]).iter().any(is_cleanup),
        ":" => tokens[..k].last() == Some(&":") && tokens.get(k + 1).is_some_and(is_cleanup),
        _ => false,
    })
}

/// The tokens of the parenthesis that `tokens` starts with, both ends
/// included; nothing when it starts with something else.
fn in_parentheses<'a, 'b>(tokens: &'b [&'a str]) -> &'b [&'a str] {
    let mut depth = 0usize;
    for (k, token) in tokens.iter().enumerate() {
        match *token {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return if k == 0 { &[] } else { &tokens[..=k] };
        }
    }
    tokens
}

/// Preprocessed C as words, literals and single characters.
pub fn tokens(text: &str) -> Vec<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut found = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let end = if is_word(first) {
            rest.find(|c| !is_word(c)).unwrap_or(rest.len())
        } else if first == '"' || first == '\'' {
            literal_end(rest, first)
        } else {
            first.len_utf8()
        };
        found.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    found
}

/// Where the literal that `text` starts with ends.
fn literal_end(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (k, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return k + c.len_utf8(),
            _ => {}
        }
    }
    text.len()
}
