//! Telling the model checker what gcc takes an enum for.
//!
//! To gcc an enum without a negative constant is an `unsigned int`; to CBMC
//! every enum is an `int`, so `level < 0` can hold in the model and never in
//! the real program. Enums are everywhere in C, and calling each function
//! that has one `unknown` would leave little. So in the model's text, and
//! only there, the type is written as the integer type it is: `enum level l`
//! becomes `unsigned int l`, and the constants stay with a definition of
//! their own.
//!
//! Where one constant of an enum does not fit an `int`, gcc gives all of them
//! the enum's type, and CBMC leaves each the type of its value, or of one in
//! front of it that needs more room. So two constants of shipm's go in front
//! of all others there, as small and as large as that type takes.
//!
//! Everything is told where an enum is defined, and a use only gets the name
//! of a type: a parameter, a member or a constant of an inner scope can have
//! the name of any constant, and only a compiler knows which one is meant.
//! For the same reason nothing here depends on what stands elsewhere in the
//! text, except through [`Enums`], or on how long it is. A text that gets too
//! long is an error and never a text that is not told.
//!
//! A machine mode is told too: CBMC knows `mode(__QI__)` and takes no notice
//! of `mode(QI)`, which to gcc is the same.
//!
//! The type written is what gcc's rule gives for the constants as they are
//! spelled. Whether it is what gcc really takes is measured afterwards like
//! any other type, in the same text (see [`super`]), so a wrong guess here
//! costs an answer and never makes one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use anyhow::{bail, Result};

use super::read::{enumerators, lex, mates, record_at, Kind, Token, ATTRIBUTE};
use crate::names::Tag;

/// The enums of one unit whose type can be written another way.
#[derive(Debug, Clone)]
pub struct Enums {
    /// By tag; `None` for a tag with several meanings, and for one that is
    /// left as it is.
    types: BTreeMap<String, Option<Told>>,
    bounds: Bounds,
    /// Goes into the names that are added.
    tag: Tag,
}

/// A number each constant is surely not above. `None` for one that may be
/// negative, and for a name with several meanings.
type Bounds = HashMap<String, Option<u64>>;

/// How the type of an enum is written where it is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// No constant is negative, and all fit an `int`.
    Unsigned,
    /// By a name that is declared right behind the enum's own declaration,
    /// where every constant still means what it does there.
    ByName,
}

impl Enums {
    pub fn of(unit: &str, tag: &Tag) -> Enums {
        let mut out = Enums { types: BTreeMap::new(), bounds: Bounds::new(), tag: tag.clone() };
        if !unit.contains("enum") {
            return out;
        }
        let all = lex(unit);
        let mates = mates(&all);
        let enums = enums(&all, &mates);
        for found in &enums {
            for (name, bound) in bounded(&all, &mates, &found.body, &out.bounds) {
                out.bounds.entry(name.to_string()).and_modify(|known| *known = None).or_insert(bound);
            }
        }
        for Enum { tag, body, end } in &enums {
            let Some(tag) = tag else { continue };
            let told = match told(&all, &mates, body, &out.bounds, &|name| name.to_string()) {
                Some(told) if told == UNSIGNED => Some(Told::Unsigned),
                Some(_) => end.map(|_| Told::ByName),
                None => None,
            };
            out.types.entry(tag.to_string()).and_modify(|known| *known = None).or_insert(told);
        }
        out
    }

    /// `text`, this unit's own or what shipm adds to it, with each such type
    /// written as the integer type it is. No line is added or taken away.
    pub fn tell(&self, text: &str) -> Result<String> {
        if !text.contains("enum") && !text.contains("mode") {
            return Ok(text.to_string());
        }
        let all = lex(text);
        let mates = mates(&all);
        let mut edits: Vec<(Range<usize>, String)> = modes(&all, &mates);
        let mut length = text.len();
        let mut edit = |at: Range<usize>, new: String| {
            length += new.len();
            edits.push((at, new));
            if length > LONGEST_TOLD {
                bail!("the enums of the file are too many to write out for the model checker");
            }
            Ok(())
        };
        // Where the name for a tag's type is declared first: a question brings
        // its own copy of what a body defines.
        let mut named: HashMap<&str, usize> = HashMap::new();
        for Enum { tag, body, end } in enums(&all, &mates) {
            let bounds = &self.bounds;
            let Some(told) = told(&all, &mates, &body, bounds, &|name| name.to_string()) else { continue };
            if let Some((in_front, first)) = self.widened(&all, &mates, &body) {
                edit(all[body.start].end()..all[body.start].end(), in_front)?;
                if let Some(at) = first {
                    edit(at..at, " = 0".into())?;
                }
            }
            let by_name = tag.filter(|tag| self.types.get(*tag) == Some(&Some(Told::ByName)));
            if let Some((tag, end)) = by_name.zip(end) {
                let at = all[end].end();
                edit(at..at, format!(" typedef {told} {};", self.name("enum", tag)))?;
                named.entry(tag).or_insert(end);
            }
            // A definition that nothing is declared with stays as it is.
            if all.get(body.end).is_none_or(|t| t.is(b';')) {
                continue;
            }
            let close = all[body.end - 1].end();
            let start = all[start_of(&all, &mates, body.start)].start;
            edit(start..start, "__typeof__((".into())?;
            edit(close..close, format!(")0, ({told})0)"))?;
        }
        for (i, word) in all.iter().enumerate().filter(|(_, t)| t.is_word(&["enum"])) {
            let Some(tag) = all.get(i + 1).filter(|t| t.kind == Kind::Word) else { continue };
            // `enum level;` declares the tag and nothing else.
            if all.get(i + 2).is_none_or(|t| t.is(b'{') || t.is(b';')) {
                continue;
            }
            match self.types.get(tag.text) {
                Some(Some(Told::Unsigned)) => edit(word.start..tag.end(), UNSIGNED.into())?,
                Some(Some(Told::ByName)) if named.get(tag.text).is_some_and(|at| *at < i) => {
                    edit(word.start..tag.end(), self.name("enum", tag.text))?;
                }
                _ => {}
            }
        }
        edits.sort_by_key(|(at, _)| (at.start, at.end));
        let mut out = String::with_capacity(length);
        let mut last = 0;
        for (at, new) in edits {
            if at.start < last {
                continue;
            }
            out.push_str(&text[last..at.start]);
            out.push_str(&new);
            last = at.end;
        }
        out.push_str(&text[last..]);
        Ok(out)
    }

    /// A name that the code under check cannot have.
    fn name(&self, what: &str, of: &str) -> String {
        format!("{}{of}", self.tag.apply(&format!("shipm_{what}_")))
    }

    /// The two constants to put in front of those between the braces `body`
    /// where one of these may not fit an `int`, and where the first of these
    /// needs a value then.
    fn widened(&self, all: &[Token], mates: &[usize], body: &Range<usize>) -> Option<(String, Option<usize>)> {
        // What the two are is worked out from a copy, since they come first.
        let copy = |name: &str| self.name("copy", name);
        let is_wide = wide(all, mates, body, &self.bounds, &copy)?;
        let told = told(all, mates, body, &self.bounds, &copy)?;
        let constants = enumerators(all, mates, body);
        let mut known: HashSet<&str> = HashSet::new();
        let mut copied = String::new();
        for (name, value) in &constants {
            copied.push_str(&copy(name));
            let mut end = None;
            for t in all[value.clone()].iter().filter(|t| t.kind != Kind::Directive) {
                copied.push_str(match end {
                    None => " = ",
                    Some(end) if end < t.start => " ",
                    _ => "",
                });
                end = Some(t.end());
                match t.kind == Kind::Word && known.contains(t.text) {
                    true => copied.push_str(&copy(t.text)),
                    false => copied.push_str(t.text),
                }
            }
            copied.push_str(", ");
            known.insert(name);
        }
        let (first, value) = constants.first()?;
        let [least, most] = ["least", "most"].map(|what| self.name(what, first));
        let in_front = format!(
            " {least} = sizeof(enum {{ {copied}}}) && (({told})-1 < 0) && ({is_wide}) ? -1 : 0, \
             {most} = !({is_wide}) ? 0 : sizeof({told}) == 4 ? 0x80000000ul : \
             (({told})-1 < 0) ? 0x100000000ul : 0x8000000000000000ul,"
        );
        let end = all[body.start + 1..].iter().find(|t| t.text == *first)?.end();
        Some((in_front, value.is_empty().then_some(end)))
    }
}

const UNSIGNED: &str = "unsigned int";

/// An enum written out.
struct Enum<'a> {
    tag: Option<&'a str>,
    /// Its braces, as tokens.
    body: Range<usize>,
    /// The semicolon that ends the declaration it is in. `None` where a
    /// declaration behind it would not be in the same scope.
    end: Option<usize>,
}

fn enums<'a>(all: &[Token<'a>], mates: &[usize]) -> Vec<Enum<'a>> {
    let mut out = Vec::new();
    let mut around = Vec::new();
    for (i, t) in all.iter().enumerate() {
        match t.kind {
            Kind::Mark(b'(' | b'[' | b'{') => {
                if let Some(r) = record_at(all, mates, i).filter(|r| t.is(b'{') && r.word == "enum") {
                    out.push(Enum { tag: r.tag, body: r.body, end: end_of(all, mates, &around, i) });
                }
                around.push(i);
            }
            Kind::Mark(b')' | b']' | b'}') => _ = around.pop(),
            _ => {}
        }
    }
    out
}

/// See [`Enum::end`]. `around` are the open brackets around the brace `open`.
fn end_of(all: &[Token], mates: &[usize], around: &[usize], open: usize) -> Option<usize> {
    // How many structures around it, and how many tokens behind it, are
    // looked at.
    const DEEPEST: usize = 64;
    const LONGEST: usize = 1 << 12;
    let is_record = |brace: usize| record_at(all, mates, brace).is_some();
    let members = around.iter().rev().take_while(|at| all[**at].is(b'{') && is_record(**at)).take(DEEPEST).count();
    let outside = around.len() - members;
    if members == DEEPEST || outside > 0 && !all[around[outside - 1]].is(b'{') {
        return None;
    }
    let mut i = mates[around.get(outside).copied().unwrap_or(open)] + 1;
    let mut is_assigned = false;
    for _ in 0..LONGEST {
        match all.get(i)?.kind {
            Kind::Mark(b';') => return Some(i),
            Kind::Mark(b')' | b']' | b'}') => return None,
            // The body of a function.
            Kind::Mark(b'{') if !is_assigned && !is_record(i) => return None,
            Kind::Mark(b'=') => is_assigned = true,
            _ => {}
        }
        i = mates[i].max(i) + 1;
    }
    None
}

/// The `enum` of the braces that open at `open`.
fn start_of(all: &[Token], mates: &[usize], open: usize) -> usize {
    let mut i = open;
    while !all[i].is_word(&["enum"]) {
        i = mates[i - 1].min(i - 1);
    }
    i
}

/// The names of machine modes in the attributes of `all`, to be written with
/// the underscores that CBMC looks for.
fn modes(all: &[Token], mates: &[usize]) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut end = 0;
    for i in 0..all.len().saturating_sub(3) {
        if all[i].is_word(ATTRIBUTE) && all[i + 1].is(b'(') {
            end = end.max(mates[i + 1]);
        }
        let name = &all[i + 2];
        let is_mode = i < end && all[i].is_word(&["mode", "__mode__"]) && all[i + 1].is(b'(') && all[i + 3].is(b')');
        if is_mode && name.kind == Kind::Word && !name.text.starts_with('_') {
            out.push((name.start..name.end(), format!("__{}__", name.text)));
        }
    }
    out
}

/// How long telling may make a text.
const LONGEST_TOLD: usize = 1 << 25;

/// The constants of the enum with the braces `body`, each with a number it is
/// surely not above, by how it is spelled; `None` for one that may be
/// negative or no `int`. The model checker is asked about those.
fn bounded<'a>(
    all: &[Token<'a>],
    mates: &[usize],
    body: &Range<usize>,
    bounds: &Bounds,
) -> Vec<(&'a str, Option<u64>)> {
    let mut last = Some(0);
    let constants = enumerators(all, mates, body).into_iter().enumerate();
    let constants = constants.map(|(k, (name, value))| {
        // One without a value is one more than the one before it.
        let bound = match value.is_empty() {
            true => last.map(|n: u64| n + u64::from(k > 0)),
            false => bound(&all[value], bounds),
        };
        last = bound.filter(|n| *n <= i32::MAX as u64);
        (name, last)
    });
    constants.collect()
}

/// Whether some constant of the enum with the braces `body` does not fit an
/// `int`, as an expression for the model checker; `None` when all surely do.
/// `called` is the name each constant has there.
fn wide(
    all: &[Token],
    mates: &[usize],
    body: &Range<usize>,
    bounds: &Bounds,
    called: &dyn Fn(&str) -> String,
) -> Option<String> {
    let is_bounded = |name: &str| bounds.get(name).is_some_and(Option::is_some);
    // Small numbers with a sign in front are the usual reason not to be sure
    // of one: `MINUS = -1`.
    let is_small = |t: &Token| match t.kind {
        Kind::Number => t.text.parse().is_ok_and(|n: u32| n <= 1 << 30),
        Kind::Word => is_bounded(t.text),
        Kind::Mark(mark) => b"()-+~|&".contains(&mark),
        _ => false,
    };
    let mut asked = Vec::new();
    let mut follows = false;
    for ((_, value), (name, bound)) in enumerators(all, mates, body).into_iter().zip(bounded(all, mates, body, bounds))
    {
        follows = if value.is_empty() { follows } else { !all[value].iter().all(is_small) };
        if follows && bound.is_none() {
            let name = called(name);
            asked.push(format!("({name}) > 2147483647l || ({name}) < -2147483648l"));
        }
    }
    (!asked.is_empty() && asked.len() <= ASKED).then(|| asked.join(" || "))
}

/// How many constants of one enum the model checker is asked about at most.
const ASKED: usize = 40;

/// The type of the enum with the braces `body`, written without its name.
/// `None` leaves it as it is: an attribute behind it can make it smaller.
/// `called` is the name each constant has there.
fn told(
    all: &[Token],
    mates: &[usize],
    body: &Range<usize>,
    bounds: &Bounds,
    called: &dyn Fn(&str) -> String,
) -> Option<String> {
    if all.get(body.end).is_some_and(|t| t.is_word(ATTRIBUTE)) {
        return None;
    }
    let asked = bounded(all, mates, body, bounds).into_iter().filter(|(_, bound)| bound.is_none());
    let asked: Vec<String> = asked.map(|(name, _)| called(name)).collect();
    if asked.is_empty() {
        return Some(UNSIGNED.into());
    }
    let any = |is: &str| asked.iter().map(|name| format!("({name}) {is}")).collect::<Vec<_>>().join(" || ");
    // gcc takes the first of these that holds every constant: `unsigned int`,
    // `int`, `unsigned long`, `long`.
    let signed = format!("__builtin_choose_expr({} || {}, 0l, 0)", any("> 2147483647l"), any("< -2147483648l"));
    let unsigned = format!("__builtin_choose_expr({}, 0ul, 0u)", any("> 4294967295ul"));
    let told = || format!("__typeof__(__builtin_choose_expr({}, {signed}, {unsigned}))", any("< 0"));
    (asked.len() <= ASKED).then(told)
}

/// A number the constant spelled as `value` is surely not above, if it is
/// surely not negative either.
///
/// For numbers that are not negative, one more than `a + b`, `a * b`, `a | b`
/// or `a & b` is never more than `(a + 1) * (b + 1)`, so the product over all
/// numbers in `value` will do, in whatever order the operators apply. `<< n`
/// is one more factor, where `n` is a number of its own.
fn bound(value: &[Token], bounds: &Bounds) -> Option<u64> {
    let mut product: u64 = 1;
    for (i, t) in value.iter().enumerate() {
        let number = match t.kind {
            Kind::Number => match t.text.strip_prefix("0x").or_else(|| t.text.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok()?,
                None => t.text.parse().ok()?,
            },
            Kind::Word => (*bounds.get(t.text)?)?,
            // Two in a row shift, and what is shifted by follows at once.
            Kind::Mark(b'<') if value.get(i + 1).is_some_and(|t| t.is(b'(')) => return None,
            Kind::Mark(b'(' | b')' | b'|' | b'&' | b'<' | b'+' | b'*') => continue,
            _ => return None,
        };
        let factor = if i > 0 && value[i - 1].is(b'<') {
            if value.get(i + 1).is_some_and(|t| t.is(b'+') || t.is(b'*')) {
                return None;
            }
            1u64.checked_shl(u32::try_from(number).ok()?)?
        } else {
            number.checked_add(1)?
        };
        product = product.checked_mul(factor)?;
    }
    product.checked_sub(1)
}
