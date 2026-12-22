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
//! the enum's type, and CBMC leaves each the type of its value. Such a
//! constant is written with a cast.
//!
//! A machine mode is told too: CBMC knows `mode(__QI__)` and takes no notice
//! of `mode(QI)`, which to gcc is the same.
//!
//! The type written is what gcc's rule gives for the constants as they are
//! spelled. Whether it is what gcc really takes is measured afterwards like
//! any other type (see [`super`]), so a wrong guess here costs an answer and
//! never makes one.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use super::read::{enumerators, lex, mates, record_at, Kind, Token, ATTRIBUTE};

/// The enums of one unit whose type can be written another way.
#[derive(Debug, Clone, Default)]
pub struct Enums {
    /// By tag; `None` for a tag with several meanings, and for one that is
    /// left as it is.
    types: BTreeMap<String, Option<String>>,
    /// A number each constant is surely not above, for those that are surely
    /// not negative.
    bounds: Bounds,
    /// The type of each constant that may not be an `int`; `None` for a name
    /// with several meanings.
    constants: HashMap<String, Option<String>>,
}

type Bounds = HashMap<String, u64>;

impl Enums {
    pub fn of(unit: &str) -> Enums {
        let mut out = Enums::default();
        if !unit.contains("enum") {
            return out;
        }
        let all = lex(unit);
        let mates = mates(&all);
        for open in (0..all.len()).filter(|i| all[*i].is(b'{')) {
            let Some(record) = record_at(&all, &mates, open).filter(|r| r.word == "enum") else { continue };
            let told = told(&all, &mates, &record.body, &mut out.bounds);
            let may_be_wide = wide(&all, &mates, &record.body, &out.bounds);
            let constant = told.as_ref().filter(|_| may_be_wide.is_some());
            let constant = constant
                .zip(may_be_wide.as_ref())
                .map(|(told, is_wide)| format!("__typeof__(__builtin_choose_expr({is_wide}, ({told})0, 0))"));
            for (name, _) in enumerators(&all, &mates, &record.body) {
                let is_known = out.constants.contains_key(name);
                if is_known || constant.is_some() {
                    out.constants.insert(name.to_string(), constant.clone().filter(|_| !is_known));
                }
            }
            let Some(tag) = record.tag else { continue };
            out.types.entry(tag.to_string()).and_modify(|known| *known = None).or_insert(told);
        }
        out
    }

    /// `text`, this unit's own or what shipm adds to it, with each such type
    /// written as the integer type it is. No line is added or taken away.
    pub fn tell(&self, text: &str) -> String {
        if !text.contains("enum") && !text.contains("mode") {
            return text.to_string();
        }
        let all = lex(text);
        let mates = mates(&all);
        let mut edits: Vec<(Range<usize>, String)> = modes(&all, &mates);
        // Past this the text stays as it is, and is measured like that.
        let mut room = LONGEST_TOLD;
        let mut within = 0;
        for (i, t) in all.iter().enumerate().filter(|_| !self.constants.is_empty()) {
            // Neither what an enum defines nor what `offsetof` is asked about is
            // a value.
            let defines = t.is(b'{') && record_at(&all, &mates, i).is_some_and(|r| r.word == "enum");
            if defines || i > 0 && t.is(b'(') && all[i - 1].is_word(&["__builtin_offsetof"]) {
                within = within.max(mates[i]);
            }
            // A member, a label, a tag or a variable can have the same name.
            // In an expression no other word stands in front of a constant.
            let is_other = i > 0 && {
                let before = all[i - 1];
                let arrow = before.is(b'>') && i > 1 && all[i - 2].is(b'-');
                before.is(b'.') || arrow || before.kind == Kind::Word && !before.is_word(BEFORE_A_VALUE)
            };
            if t.kind != Kind::Word || i < within || is_other {
                continue;
            }
            if let Some(Some(told)) = self.constants.get(t.text) {
                let Some(left) = room.checked_sub(told.len()) else { return text.to_string() };
                room = left;
                edits.push((t.start..t.end(), format!("(({told}){})", t.text)));
            }
        }
        for (i, word) in all.iter().enumerate().filter(|(_, t)| t.is_word(&["enum"])) {
            let Some(next) = all.get(i + 1) else { continue };
            let tag = (next.kind == Kind::Word).then_some(next.text);
            let open = i + 1 + usize::from(tag.is_some());
            let known = tag.map(|tag| self.types.get(tag).cloned().flatten());
            let Some(brace) = all.get(open) else { continue };
            if !brace.is(b'{') {
                // `enum level;` declares the tag and nothing else.
                if let Some(told) = known.flatten().filter(|_| !brace.is(b';')) {
                    let Some(left) = room.checked_sub(told.len()) else { return text.to_string() };
                    room = left;
                    edits.push((word.start..next.end(), told));
                }
                continue;
            }
            // A definition that nothing is declared with stays as it is.
            let close = mates[open];
            if close == open || all.get(close + 1).is_none_or(|t| t.is(b';')) {
                continue;
            }
            let body = open..close + 1;
            if let Some(told) = known.unwrap_or_else(|| told(&all, &mates, &body, &mut self.bounds.clone())) {
                edits.push((word.start..word.start, "__typeof__((".into()));
                edits.push((all[close].end()..all[close].end(), format!(")0, ({told})0)")));
            }
        }
        edits.sort_by_key(|(at, _)| (at.start, at.end));
        let mut out = String::with_capacity(text.len() + 32 * edits.len());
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
        out
    }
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

/// The words of C that a value can follow.
const BEFORE_A_VALUE: &[&str] =
    &["return", "case", "else", "do", "sizeof", "_Alignof", "__alignof__", "__alignof", "__extension__"];

/// How much telling may add to a text.
const LONGEST_TOLD: usize = 1 << 25;

/// Whether some constant of the enum with the braces `body` does not fit an
/// `int`, as an expression for the model checker; `None` when all surely do.
fn wide(all: &[Token], mates: &[usize], body: &Range<usize>, bounds: &Bounds) -> Option<String> {
    // Small numbers with a sign in front are the usual reason not to be sure
    // of one: `MINUS = -1`.
    let is_small = |t: &Token| match t.kind {
        Kind::Number => t.text.parse().is_ok_and(|n: u32| n <= 1 << 30),
        Kind::Word => bounds.contains_key(t.text),
        Kind::Mark(mark) => b"()-+~|&".contains(&mark),
        _ => false,
    };
    let mut asked = Vec::new();
    let mut follows = false;
    for (name, value) in enumerators(all, mates, body) {
        follows = if value.is_empty() { follows } else { !all[value].iter().all(is_small) };
        if follows && !bounds.contains_key(name) {
            asked.push(format!("({name}) > 2147483647l || ({name}) < -2147483648l"));
        }
    }
    (!asked.is_empty() && asked.len() <= ASKED).then(|| asked.join(" || "))
}

/// How many constants the model checker is asked about at most, each time the
/// type is written.
const ASKED: usize = 40;

/// The type of the enum with the braces `body`, written without its name.
/// `None` leaves it as it is: an attribute behind it can make it smaller.
fn told(all: &[Token], mates: &[usize], body: &Range<usize>, bounds: &mut Bounds) -> Option<String> {
    // Which constants are surely not negative, by how they are spelled. The
    // model checker is asked about the others.
    let mut asked = Vec::new();
    let mut last = None;
    for (k, (name, value)) in enumerators(all, mates, body).into_iter().enumerate() {
        // One without a value is one more than the one before it.
        let bound = match value.is_empty() {
            true if k == 0 => Some(0),
            true => last.map(|n: u64| n + 1),
            false => bound(&all[value], bounds),
        };
        last = bound.filter(|n| *n <= i32::MAX as u64);
        match last {
            Some(n) => _ = bounds.insert(name.to_string(), n),
            None => asked.push(name),
        }
    }
    if all.get(body.end).is_some_and(|t| t.is_word(&["__attribute__", "__attribute"])) {
        return None;
    }
    if asked.is_empty() {
        return Some("unsigned int".into());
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
            Kind::Word => *bounds.get(t.text)?,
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
