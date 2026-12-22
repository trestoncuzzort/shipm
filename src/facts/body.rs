//! What a function's body asks of a type, and where that can be asked again.
//!
//! `sizeof buf` means something only where `buf` is in scope, so the question
//! has to stand in the body itself: in front of the statement that asks it,
//! or behind it when the statement declares what it asks about.

use std::collections::HashSet;
use std::ops::Range;

use super::read::{declaration, record_at, spelled, Index, Kind, Shape, Token, RECORDS, TYPEOF};

/// Something in a body to be measured.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Question {
    /// The value of a constant expression about types: `sizeof x`.
    Value { shown: String, expression: String },
    /// A type, as a declaration writes it: `__typeof__(x)`.
    Type { shown: String, name: String },
}

/// Where in a function's text a question can stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    /// Between two statements.
    Between(usize),
    /// In front of the body of a `for` that declares a variable.
    InFor(usize),
}

#[derive(Debug, Default)]
pub(super) struct Asked {
    pub questions: Vec<(Spot, Question)>,
    /// The types written inside the body, in order: a whole `typedef`, or a
    /// structure, union or enum alone, wherever it stands.
    pub types: Vec<Range<usize>>,
    /// The declarations that were read, those of the parameters among them.
    pub measured: Vec<Range<usize>>,
}

const SIZES: &[&str] = &["sizeof", "_Alignof", "__alignof__", "__alignof", "alignof"];
/// Calls that take a type, or whose value is one of its facts.
const ABOUT_TYPES: &[&str] =
    &["__builtin_offsetof", "__builtin_types_compatible_p", "__builtin_classify_type", "__builtin_has_attribute"];
/// Calls that give nothing back, or are no calls.
#[rustfmt::skip]
const GIVE_NOTHING: &[&str] = &[
    "__builtin_va_start", "__builtin_va_end", "__builtin_va_copy", "__builtin_va_arg", "__builtin_va_list",
    "__builtin_unreachable", "__builtin_trap", "__builtin_prefetch", "__builtin_abort", "__builtin_exit",
    "__builtin__exit", "__builtin_free", "__builtin_choose_expr", "__builtin_constant_p", "__builtin_expect",
    "__builtin_bzero", "__builtin___clear_cache", "__builtin_longjmp", "__builtin_return", "__builtin_stack_restore",
    "__atomic_store_n", "__atomic_store", "__atomic_load", "__atomic_exchange", "__atomic_clear",
    "__atomic_thread_fence", "__atomic_signal_fence", "__sync_synchronize", "__sync_lock_release",
];

/// The question that begins at token `i`, if one does, and the token behind
/// it.
pub(super) fn question(all: &[Token], mates: &[usize], i: usize, index: &Index) -> Option<(Question, usize)> {
    let t = all[i];
    if t.kind != Kind::Word {
        return None;
    }
    let group = all.get(i + 1).filter(|n| n.is(b'(')).map(|_| mates[i + 1] + 1);
    let text = |end: usize| write(all, i..end);
    if SIZES.contains(&t.text) {
        let end = operand(all, mates, i + 1);
        return Some((Question::Value { shown: text(end), expression: text(end) }, end));
    }
    let end = group?;
    if t.text == "_Generic" {
        return Some((Question::Value { shown: text(end), expression: which(all, mates, i + 1..end) }, end));
    }
    if ABOUT_TYPES.contains(&t.text) {
        return Some((Question::Value { shown: text(end), expression: text(end) }, end));
    }
    if TYPEOF.contains(&t.text) {
        return Some((Question::Type { shown: text(end), name: text(end) }, end));
    }
    let builtin = ["__builtin_", "__atomic_", "__sync_"].iter().any(|p| t.text.starts_with(p));
    if builtin && !GIVE_NOTHING.contains(&t.text) && index.named(t.text).is_empty() {
        return Some((Question::Type { shown: text(end), name: format!("__typeof__({})", text(end)) }, end));
    }
    None
}

/// Tokens as text, one blank between each two that need it.
pub(super) fn write(all: &[Token], range: Range<usize>) -> String {
    let mut out = String::new();
    let mut end = None;
    for t in all[range].iter().filter(|t| t.kind != Kind::Directive) {
        if end.is_some_and(|end| end < t.start) {
            out.push(' ');
        }
        out.push_str(t.text);
        end = Some(t.end());
    }
    out
}

/// The token behind the operand of a `sizeof` that begins at `i`. A
/// parenthesis with something behind it is only the operand's beginning:
/// `sizeof (p)->name`.
fn operand(all: &[Token], mates: &[usize], mut i: usize) -> usize {
    let mut prefixed = false;
    while all.get(i).is_some_and(|t| {
        matches!(t.kind, Kind::Mark(b'*' | b'&' | b'!' | b'~' | b'-' | b'+'))
            || t.is_word(SIZES)
            || t.text == "__extension__"
    }) {
        prefixed = true;
        i += 1;
    }
    loop {
        let Some(t) = all.get(i) else { return i };
        let grouped = t.is(b'(');
        i = mates[i].max(i) + 1;
        // Behind a prefix a parenthesis can be a cast.
        let casts = grouped
            && prefixed
            && all.get(i).is_some_and(|n| matches!(n.kind, Kind::Word | Kind::Number | Kind::Text) || n.is(b'('));
        if !casts {
            break;
        }
    }
    while let Some(t) = all.get(i) {
        i = match t.kind {
            Kind::Mark(b'[' | b'(' | b'{') => mates[i].max(i) + 1,
            Kind::Mark(b'.') => i + 2,
            Kind::Mark(b'-') if all.get(i + 1).is_some_and(|n| n.is(b'>') && n.start == t.end()) => i + 3,
            Kind::Text => i + 1,
            _ => break,
        };
    }
    i.min(all.len())
}

/// A `_Generic` that gives the number of the branch it takes. `group` are its
/// parentheses.
fn which(all: &[Token], mates: &[usize], group: Range<usize>) -> String {
    let mut out = String::from("_Generic(");
    let mut start = group.start + 1;
    let mut branch = 0;
    let mut i = start;
    while i < group.end {
        if !(all[i].is(b',') || i + 1 == group.end) {
            i = mates[i].max(i) + 1;
            continue;
        }
        let part = start..i;
        match part.clone().find(|k| all[*k].is(b':')).filter(|_| branch > 0) {
            Some(colon) => out.push_str(&format!(", {}: {branch}", write(all, part.start..colon))),
            None => out.push_str(&write(all, part)),
        }
        branch += 1;
        start = i + 1;
        i += 1;
    }
    out.push(')');
    out
}

/// A pair of braces, or of parentheses, that is open.
enum Frame<'a> {
    Block(Block<'a>),
    Other,
}

struct Block<'a> {
    /// The first token of the statement that is being read.
    start: usize,
    /// It has a part of its own that could be left without a block: `if`.
    controls: bool,
    /// How many `do` wait for their `while`.
    dos: usize,
    /// The `for`s in it that declare something: the token behind their
    /// parenthesis, and the words of the declaration.
    fors: Vec<(usize, HashSet<&'a str>)>,
    /// What to ask once the statement has ended.
    waiting: Vec<Question>,
}

impl Block<'_> {
    fn at(start: usize) -> Block<'static> {
        Block { start, controls: false, dos: 0, fors: Vec::new(), waiting: Vec::new() }
    }
}

const CONTROLS: &[&str] = &["if", "for", "while", "do", "switch", "else"];

/// Reads the function whose tokens are `all`, with its body's brace at `body`.
/// `None` when its braces do not pair up, or it asks too much.
pub(super) fn read(all: &[Token], mates: &[usize], body: usize, index: &Index) -> Option<Asked> {
    let mut out = Asked::default();
    let mut local_types: HashSet<&str> = HashSet::new();
    let mut frames: Vec<Frame> = vec![Frame::Block(Block::at(body + 1))];
    let first = Spot::Between(all[body].end());
    for i in 0..body {
        if let Some((asked, _)) = question(all, mates, i, index) {
            out.questions.push((first, asked));
        }
    }
    for (range, asked) in parameters(all, mates, body) {
        out.measured.push(range);
        out.questions.push((first, asked));
    }

    let mut i = body + 1;
    let mut asking = 0;
    while i < mates[body] {
        let t = all[i];
        if let Some((asked, _)) = question(all, mates, i, index) {
            asking += length(&asked);
            if asking > super::LONGEST_PROBE {
                return None;
            }
            let words: HashSet<&str> = words_of(&asked);
            let block = innermost(&mut frames)?;
            let header = block.fors.iter().rev().find(|(_, declared)| !declared.is_disjoint(&words));
            match header {
                Some((behind, _)) => out.questions.push((Spot::InFor(all[*behind - 1].end()), asked)),
                None if declares(all, mates, block.start, index, &local_types) => block.waiting.push(asked),
                None => out.questions.push((Spot::Between(all[block.start].start), asked)),
            }
        }
        match t.kind {
            Kind::Mark(b'{') => {
                let in_block = matches!(frames.last(), Some(Frame::Block(_)));
                let before = all[i - 1];
                let controlled = before.is(b')') && {
                    let open = mates[i - 1];
                    open > 0 && all[open - 1].is_word(CONTROLS)
                };
                let opens = matches!(before.kind, Kind::Mark(b';' | b'{' | b'}' | b':') | Kind::Directive)
                    || before.is_word(&["else", "do"])
                    || controlled;
                if let Some(record) = record_at(all, mates, i) {
                    // The members of one inside another belong to that.
                    if out.types.last().is_none_or(|last| last.end <= i) {
                        out.types.push(spelled(all, mates, &record));
                    }
                    if record.word != "enum" || in_block {
                        local_types.extend(record.tag);
                    }
                    frames.push(Frame::Other);
                } else if before.is(b'(') || in_block && opens {
                    frames.push(Frame::Block(Block::at(i + 1)));
                } else {
                    frames.push(Frame::Other);
                }
            }
            Kind::Mark(b'(' | b'[') => frames.push(Frame::Other),
            Kind::Mark(b')' | b']' | b'}') => {
                let closed = frames.pop();
                if let (Some(Frame::Block(_)), Some(Frame::Block(block)), true) =
                    (closed, frames.last_mut(), t.is(b'}'))
                {
                    ended(all, block, i + 1, &mut out);
                }
            }
            Kind::Mark(b';') => {
                if let Some(Frame::Block(block)) = frames.last_mut() {
                    let statement = block.start..i;
                    if declares(all, mates, block.start, index, &local_types) && !block.controls {
                        out.measured.push(statement.clone());
                        objects(all, mates, statement, &mut block.waiting, &mut local_types, &mut out.types);
                    }
                    ended(all, block, i + 1, &mut out);
                }
            }
            Kind::Mark(b':') => {
                if let Some(Frame::Block(block)) = frames.last_mut() {
                    let label = all[block.start].is_word(&["case", "default"]) || block.start + 1 == i;
                    if label {
                        block.start = i + 1;
                    }
                }
            }
            Kind::Word if CONTROLS.contains(&t.text) => {
                if let Some(Frame::Block(block)) = frames.last_mut() {
                    block.controls = true;
                    block.dos += usize::from(t.text == "do");
                    if t.text == "for" && all[i + 1].is(b'(') && declares(all, mates, i + 2, index, &local_types) {
                        let close = mates[i + 1];
                        let clause = (i + 2..close).find(|k| all[*k].is(b';')).unwrap_or(close);
                        let words = all[i + 2..clause].iter().filter(|t| t.kind == Kind::Word).map(|t| t.text);
                        block.fors.push((close + 1, words.collect()));
                        let mut asked = Vec::new();
                        out.measured.push(i + 2..clause);
                        objects(all, mates, i + 2..clause, &mut asked, &mut local_types, &mut out.types);
                        let spot = Spot::InFor(all[close].end());
                        out.questions.extend(asked.into_iter().map(|q| (spot, q)));
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    (frames.len() == 1).then_some(out)
}

/// The statement read last ends in front of token `next`, unless that one
/// carries it on.
fn ended<'a>(all: &[Token<'a>], block: &mut Block<'a>, next: usize, out: &mut Asked) {
    if all[next].is_word(&["else"]) {
        return;
    }
    if block.dos > 0 && all[next].is_word(&["while"]) {
        block.dos -= 1;
        return;
    }
    let spot = Spot::Between(all[next - 1].end());
    out.questions.extend(std::mem::take(&mut block.waiting).into_iter().map(|q| (spot, q)));
    *block = Block::at(next);
}

fn innermost<'f, 'a>(frames: &'f mut [Frame<'a>]) -> Option<&'f mut Block<'a>> {
    frames.iter_mut().rev().find_map(|f| match f {
        Frame::Block(block) => Some(block),
        Frame::Other => None,
    })
}

/// How much text a question is, more or less. Those inside one another add up.
pub(super) fn length(asked: &Question) -> usize {
    let (Question::Value { expression: text, .. } | Question::Type { name: text, .. }) = asked;
    text.len()
}

fn words_of(asked: &Question) -> HashSet<&str> {
    let (Question::Value { expression: text, .. } | Question::Type { name: text, .. }) = asked;
    text.split(|c: char| !(c.is_alphanumeric() || "_$\\".contains(c))).filter(|w| !w.is_empty()).collect()
}

/// Whether the statement that begins at `start` declares something.
fn declares(all: &[Token], mates: &[usize], start: usize, index: &Index, local: &HashSet<&str>) -> bool {
    let start = (start..all.len()).find(|i| all[*i].text != "__extension__").unwrap_or(start);
    let mut start = start;
    while all.get(start).is_some_and(|t| t.is(b'[')) && all.get(start + 1).is_some_and(|t| t.is(b'[')) {
        start = mates[start].max(start) + 1;
    }
    let Some(t) = all.get(start).filter(|t| t.kind == Kind::Word) else { return false };
    if RECORDS.contains(&t.text) || TYPEOF.contains(&t.text) || super::read::is_type_word(t.text) {
        return true;
    }
    let named = index.is_typedef(t.text) || local.contains(t.text);
    named && all.get(start + 1).is_some_and(|n| n.kind == Kind::Word || n.is(b'*') || n.is(b'('))
}

/// What a declaration in a body adds: types of its own, and objects whose
/// type is not just the one written in front of them.
fn objects<'a>(
    all: &[Token<'a>],
    mates: &[usize],
    range: Range<usize>,
    waiting: &mut Vec<Question>,
    local_types: &mut HashSet<&'a str>,
    types: &mut Vec<Range<usize>>,
) {
    let read = declaration(all, mates, range.clone());
    if read.is_typedef {
        local_types.extend(read.declared.iter().map(|d| d.name));
        // It holds the structure it is written with.
        types.retain(|within| within.start < range.start);
        types.push(range);
        return;
    }
    for d in read.declared.iter().filter(|d| d.shape == Shape::Value && !d.open_ended) {
        if d.has_attribute || read.is_auto {
            waiting.push(object(d.name));
        }
    }
}

fn object(name: &str) -> Question {
    Question::Type { shown: name.to_string(), name: format!("__typeof__({name})") }
}

/// The parameters of the function whose body opens at `body` that carry an
/// attribute.
fn parameters(all: &[Token], mates: &[usize], body: usize) -> Vec<(Range<usize>, Question)> {
    let mut out = Vec::new();
    for open in (0..body).filter(|i| all[*i].is(b'(')) {
        let mut start = open + 1;
        let mut i = start;
        while i <= mates[open] {
            if all[i].is(b',') || i == mates[open] {
                let read = declaration(all, mates, start..i);
                let named = read.declared.iter().filter(|d| d.has_attribute && d.shape != Shape::Function);
                out.extend(named.map(|d| (start..i, object(d.name))));
                start = i + 1;
                i += 1;
            } else {
                i = mates[i].max(i) + 1;
            }
        }
        // The first list is the function's own; an attribute's comes behind.
        if !out.is_empty() {
            break;
        }
    }
    out
}
