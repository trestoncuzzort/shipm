//! The ways C code ends a run without returning, and what the check does
//! about each.
//!
//! CBMC ends a path at `exit` or `abort` without a word, and steps over
//! `__builtin_unreachable`: a version that ends there would drop out of the
//! comparison, and a hostile change would end as `same`. So each call that
//! ends a run is renamed to a stand-in that says so, in the model and in the
//! replay programs alike, as a failed `assert` is.
//!
//! Two things are left that the model cannot see and no replay is asked
//! about; [`unseen`] names them, and they turn a `same` into `unknown`.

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
    // A line that starts with # (a pragma) takes nothing in front of it.
    let mut at = 0;
    for line in text.split_inclusive('\n').take_while(|line| line.trim_start().starts_with('#')) {
        at += line.len();
    }
    Ok(format!("{}{declared}{}", &text[..at], &text[at..]))
}

/// The head of an ending's stand-in.
pub fn signature(e: &Ending) -> String {
    format!("void {}({})", e.stand_in, if e.status { "int shipm_status" } else { "void" })
}

/// One version, for [`unseen`]: its unit, the endings it calls and the
/// functions it declares not to return.
pub struct Version<'a> {
    pub unit: &'a Unit,
    pub endings: &'a [&'static Ending],
    pub no_return: &'a BTreeSet<String>,
}

/// Why two versions of `function` that seem to do the same may not:
///
/// - A `cleanup` attribute runs a function at the end of a scope, and CBMC
///   ignores it.
/// - On an input where both versions end their run, the model stops at the
///   first ending and cannot compare it with the second. That is fine when
///   both are written alike; `exit(1)` against `exit(0)` is not.
pub fn unseen(function: &str, old: &Version, new: &Version) -> Option<String> {
    if [old, new].iter().any(|v| v.unit.bodies(function).any(has_cleanup)) {
        return Some("a cleanup attribute, which the model checker ignores, runs code at the end of a scope".into());
    }
    let (was, is) = (written(function, old), written(function, new));
    if was.is_empty() || is.is_empty() || was == is {
        return None;
    }
    Some(
        "each version can end the program, by calls that are not the same, and which of them an input reaches is not compared"
            .into(),
    )
}

/// How a version can end its run, as its code writes it: `exit(1)`, `die`,
/// `assert`. A message or a condition may change without a change in how the
/// run ends, an exit status may not.
fn written(function: &str, v: &Version) -> BTreeSet<String> {
    let mut ways = BTreeSet::new();
    let defined = v.unit.defined_functions();
    for body in v.unit.bodies(function) {
        let tokens = tokens(body);
        for (k, token) in tokens.iter().enumerate() {
            if v.endings.iter().any(|e| e.name == *token) {
                ways.insert(format!("{token}{}", in_parentheses(&tokens[k + 1..]).join(" ")));
            } else if *token == stubs::ASSERT_FAIL || (v.no_return.contains(*token) && !defined.contains(*token)) {
                ways.insert(token.to_string());
            }
        }
    }
    ways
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
fn tokens(text: &str) -> Vec<&str> {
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
