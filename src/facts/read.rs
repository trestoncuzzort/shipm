//! Reading declarations out of preprocessed C, token by token.
//!
//! The syntax tree the rest of shipm works from does not know much of GNU C:
//! `__typeof__(x) y` reads as a call, and an attribute in front of a `=` as an
//! error. Code written to hide a type would stand in such a place. This reader
//! knows only what a declaration looks like, and what it takes down wrongly
//! does not compile afterwards, or compiles and is measured (see
//! [`super`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::probe::{tokens, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Word,
    Number,
    /// A string or a character constant.
    Text,
    /// A line that begins with `#`, whole.
    Directive,
    /// Any other byte, a bracket or brace written as `<:` or `<%` included.
    Mark(u8),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Token<'a> {
    pub start: usize,
    pub text: &'a str,
    pub kind: Kind,
}

impl Token<'_> {
    pub fn end(&self) -> usize {
        self.start + self.text.len()
    }

    pub fn is(&self, mark: u8) -> bool {
        self.kind == Kind::Mark(mark)
    }

    pub fn is_word(&self, words: &[&str]) -> bool {
        self.kind == Kind::Word && words.contains(&self.text)
    }
}

pub(super) fn lex(src: &str) -> Vec<Token<'_>> {
    let bytes = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    let mut from = 0;
    while from < src.len() {
        let mut next = src.len();
        let mut all = tokens(&src[from..]).peekable();
        while let Some(t) = all.next() {
            let start = from + t.start;
            let digraph = |second: &str| src[start + t.text.len()..].starts_with(second);
            let kind = match t.kind {
                TokenKind::Word => Kind::Word,
                TokenKind::Number => Kind::Number,
                TokenKind::Text => Kind::Text,
                TokenKind::Other => match t.text.as_bytes()[0] {
                    b'<' if digraph(":") => Kind::Mark(b'['),
                    b':' if digraph(">") => Kind::Mark(b']'),
                    b'<' if digraph("%") => Kind::Mark(b'{'),
                    b'%' if digraph(">") => Kind::Mark(b'}'),
                    b'%' if digraph(":") => Kind::Mark(b'#'),
                    mark => Kind::Mark(mark),
                },
            };
            if kind == Kind::Mark(b'#') && starts_line(bytes, start) {
                // The rest of the line is not C.
                let end = src[start..].find('\n').map_or(src.len(), |n| start + n);
                out.push(Token { start, text: &src[start..end], kind: Kind::Directive });
                next = end;
                break;
            }
            let long = matches!(kind, Kind::Mark(b'[' | b']' | b'{' | b'}')) && matches!(t.text, "<" | ":" | "%");
            if long {
                all.next();
            }
            let end = start + t.text.len() + usize::from(long);
            // gcc prints a letter outside ASCII as `\U000000e9`: it is part of
            // the name around it.
            let mut start = start;
            if kind == Kind::Word && out.last().is_some_and(|last| last.is(b'\\') && last.end() == start) {
                while let Some(part) = out.pop_if(|p| p.end() == start && (p.kind == Kind::Word || p.is(b'\\'))) {
                    start = part.start;
                }
            }
            out.push(Token { start, text: &src[start..end], kind });
        }
        from = next;
    }
    out
}

fn starts_line(bytes: &[u8], at: usize) -> bool {
    bytes[..at].iter().rev().take_while(|b| **b != b'\n').all(u8::is_ascii_whitespace)
}

/// For each token that opens a parenthesis, a bracket or a brace the one that
/// closes it, and the other way round. A token without a partner has itself.
pub(super) fn mates(all: &[Token]) -> Vec<usize> {
    let mut mates: Vec<usize> = (0..all.len()).collect();
    let mut open = Vec::new();
    for (i, t) in all.iter().enumerate() {
        match t.kind {
            Kind::Mark(b'(' | b'[' | b'{') => open.push(i),
            Kind::Mark(b')' | b']' | b'}') => {
                if let Some(o) = open.pop() {
                    (mates[o], mates[i]) = (i, o);
                }
            }
            _ => {}
        }
    }
    mates
}

/// Where the words of `src` begin that `__builtin_offsetof` reads as members:
/// the first behind its comma, and each behind a `.` or `->` after that. What
/// stands in brackets there is an expression.
pub fn members_named_by_offsetof(src: &str) -> HashSet<usize> {
    const OFFSETOF: &str = "__builtin_offsetof";
    let mut out = HashSet::new();
    if !src.contains(OFFSETOF) {
        return out;
    }
    let all = lex(src);
    // For each open bracket, whether it is one of those and past its comma.
    let mut open: Vec<Option<bool>> = Vec::new();
    for (i, t) in all.iter().enumerate() {
        let before = i.checked_sub(1).map(|b| all[b]);
        match t.kind {
            Kind::Mark(b'(' | b'[' | b'{') => {
                open.push((t.is(b'(') && before.is_some_and(|b| b.is_word(&[OFFSETOF]))).then_some(false));
            }
            Kind::Mark(b')' | b']' | b'}') => _ = open.pop(),
            Kind::Mark(b',') => {
                if let Some(Some(past)) = open.last_mut() {
                    *past = true;
                }
            }
            Kind::Word if open.last() == Some(&Some(true)) && before.is_some_and(|b| !b.is(b']')) => {
                out.insert(t.start);
            }
            _ => {}
        }
    }
    out
}

pub(super) const RECORDS: &[&str] = &["struct", "union", "enum"];
pub(super) const TYPEOF: &[&str] = &["typeof", "__typeof", "__typeof__", "typeof_unqual", "__typeof_unqual__"];
pub(super) const ATTRIBUTE: &[&str] = &["__attribute__", "__attribute"];
pub(super) const ASM: &[&str] = &["asm", "__asm", "__asm__"];
pub(super) const ALIGNAS: &[&str] = &["_Alignas", "alignas"];

/// Words in front of a declared name that are no type.
#[rustfmt::skip]
const QUALIFIERS: &[&str] = &[
    "auto", "const", "__const", "__const__", "extern", "inline", "__inline", "__inline__", "_Noreturn", "register",
    "restrict", "__restrict", "__restrict__", "static", "__thread", "_Thread_local", "thread_local", "typedef",
    "volatile", "__volatile", "__volatile__", "__extension__", "_Atomic",
];

/// The words of the built-in types every compiler reads alike, beside
/// [`super::ODD_TYPES`].
#[rustfmt::skip]
const PLAIN_TYPES: &[&str] = &[
    "void", "char", "short", "int", "long", "float", "double", "signed", "__signed", "__signed__", "unsigned", "_Bool",
    "bool", "__auto_type", "_Complex", "__complex__", "__complex",
];

/// Whether a declaration can begin with this word.
pub(super) fn is_type_word(word: &str) -> bool {
    [QUALIFIERS, PLAIN_TYPES, ATTRIBUTE, ALIGNAS, super::ODD_TYPES].iter().any(|words| words.contains(&word))
}

/// One part of a declaration at its outermost level.
#[derive(Debug, Clone, Copy)]
enum Part<'a> {
    Word(&'a str),
    /// From an opening token to the one that closes it.
    Group(u8, usize, usize),
    Typeof,
    Mark(u8),
}

/// What stands directly around a declared name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Function,
    Pointer,
    /// The type in front of it, or an array of that.
    Value,
}

#[derive(Debug, Clone)]
pub(super) struct Declared<'a> {
    pub name: &'a str,
    /// How many dimensions it has as an array.
    pub arrays: usize,
    /// The first dimension is left out: `char data[]`.
    pub open_ended: bool,
    pub shape: Shape,
    pub is_bits: bool,
    /// An attribute stands on it, or on the type in front.
    pub has_attribute: bool,
}

/// A structure, union or enum written out in a declaration.
#[derive(Debug, Clone)]
pub(super) struct Record<'a> {
    pub word: &'a str,
    pub tag: Option<&'a str>,
    /// Its braces, as tokens.
    pub body: Range<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Declaration<'a> {
    pub is_typedef: bool,
    pub record: Option<Record<'a>>,
    /// The type in front, when it is one word and no built-in type: a
    /// typedef's name; or the tag behind `struct`.
    pub base: Option<(bool, &'a str)>,
    pub is_void: bool,
    pub is_auto: bool,
    pub declared: Vec<Declared<'a>>,
    /// Some declarator could not be read.
    pub is_unread: bool,
}

/// Attributes that say nothing about a type.
const NO_TYPE: &[&str] = &["unused", "maybe_unused", "used", "deprecated", "nonstring", "fallthrough", "section"];

/// Whether the attribute list `all` names something else than [`NO_TYPE`].
fn says_something(all: &[Token]) -> bool {
    let mut depth = 0;
    let mut words = all.iter().filter(|t| {
        match t.kind {
            Kind::Mark(b'(' | b'[') => depth += 1,
            Kind::Mark(b')' | b']') => depth -= 1,
            _ => {}
        }
        depth == 2 && t.kind == Kind::Word
    });
    words.any(|t| !NO_TYPE.contains(&t.text.trim_matches('_')))
}

/// An attribute that may set a type and stands where nothing measures it: in
/// a cast, or among the parameters of a prototype. `measured` are the
/// declarations in a function that were read.
pub(super) fn stray(all: &[Token], mates: &[usize], measured: &[Range<usize>]) -> Option<Range<usize>> {
    let mut open = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let next = all.get(i + 1);
        let is_attribute = all[i].is_word(ATTRIBUTE) && next.is_some_and(|t| t.is(b'('))
            || all[i].is(b'[') && next.is_some_and(|t| t.is(b'[')) && mates[i] == mates[i + 1] + 1;
        if is_attribute {
            let end = mates[if all[i].is(b'[') { i } else { i + 1 }] + 1;
            let is_read = |at: usize| {
                let read = |r: &Range<usize>| r.start > at && r.contains(&i);
                all[at].is(b'{') && record_at(all, mates, at).is_some() || measured.iter().any(read)
            };
            if says_something(&all[i..end]) && !open.last().is_none_or(|at| is_read(*at)) {
                return Some(i..end);
            }
            i = end.max(i + 1);
            continue;
        }
        match all[i].kind {
            Kind::Mark(b'(' | b'[' | b'{') => open.push(i),
            Kind::Mark(b')' | b']' | b'}') => _ = open.pop(),
            _ => {}
        }
        i += 1;
    }
    None
}

/// The parts of `range`, attributes and the like left out, and whether one of
/// those says something.
fn parts<'a>(all: &[Token<'a>], mates: &[usize], range: Range<usize>) -> (Vec<(usize, Part<'a>)>, bool) {
    let mut out = Vec::new();
    let mut attribute = false;
    let mut i = range.start;
    while i < range.end {
        let t = all[i];
        let group = |i: usize| (i < range.end && t.kind == Kind::Word && all[i].is(b'(')).then(|| mates[i]);
        if t.is_word(ATTRIBUTE) || t.is_word(ALIGNAS) {
            let end = group(i + 1).unwrap_or(i);
            attribute |= t.is_word(ALIGNAS) || says_something(&all[i..=end]);
            i = end + 1;
            continue;
        }
        if t.is_word(ASM) {
            i = group(i + 1).unwrap_or(i) + 1;
            continue;
        }
        if t.is_word(TYPEOF) {
            out.push((i, Part::Typeof));
            i = group(i + 1).unwrap_or(i) + 1;
            continue;
        }
        if t.is(b'[') && i + 1 < range.end && all[i + 1].is(b'[') && mates[i] == mates[i + 1] + 1 {
            attribute |= says_something(&all[i..=mates[i]]);
            i = mates[i] + 1;
            continue;
        }
        match t.kind {
            Kind::Word => out.push((i, Part::Word(t.text))),
            Kind::Mark(open @ (b'(' | b'[' | b'{')) => {
                out.push((i, Part::Group(open, i, mates[i])));
                i = mates[i].max(i);
            }
            Kind::Mark(mark) => out.push((i, Part::Mark(mark))),
            Kind::Number | Kind::Text => out.push((i, Part::Mark(b'0'))),
            Kind::Directive => {}
        }
        i += 1;
    }
    (out, attribute)
}

/// Reads one declaration, `range` of the tokens `all`, without the semicolon
/// or body that ends it.
pub(super) fn declaration<'a>(all: &[Token<'a>], mates: &[usize], range: Range<usize>) -> Declaration<'a> {
    let (parts, attribute) = parts(all, mates, range);
    let mut out = Declaration::default();
    let mut at = 0;
    let mut typed = false;
    while let Some((_, part)) = parts.get(at) {
        match *part {
            Part::Word(word) if RECORDS.contains(&word) => {
                typed = true;
                let tag = match parts.get(at + 1) {
                    Some((_, Part::Word(tag))) => Some(*tag),
                    _ => None,
                };
                at += usize::from(tag.is_some());
                if let Some((_, Part::Group(b'{', open, close))) = parts.get(at + 1) {
                    out.record = Some(Record { word, tag, body: *open..*close + 1 });
                    at += 1;
                }
                out.base = tag.map(|tag| (true, tag));
            }
            Part::Word("typedef") => out.is_typedef = true,
            // `_Atomic(int) x`
            Part::Word("_Atomic") if matches!(parts.get(at + 1), Some((_, Part::Group(b'(', ..)))) => {
                typed = true;
                at += 1;
            }
            Part::Word(word) if QUALIFIERS.contains(&word) => {}
            Part::Word(word) if PLAIN_TYPES.contains(&word) || super::ODD_TYPES.contains(&word) => {
                typed = true;
                out.is_void |= word == "void";
                out.is_auto |= word == "__auto_type";
            }
            Part::Typeof => typed = true,
            Part::Word(word) if !typed => {
                typed = true;
                out.base = Some((false, word));
            }
            _ => break,
        }
        at += 1;
    }
    for declarator in parts[at.min(parts.len())..].split(|(_, p)| matches!(p, Part::Mark(b','))) {
        let assigned = declarator.iter().position(|(_, p)| matches!(p, Part::Mark(b'='))).unwrap_or(declarator.len());
        let declarator = &declarator[..assigned];
        let bits = declarator.iter().position(|(_, p)| matches!(p, Part::Mark(b':')));
        let declarator = &declarator[..bits.unwrap_or(declarator.len())];
        if declarator.is_empty() {
            continue; // `struct s;`, or a bit-field without a name
        }
        match declared(all, mates, declarator) {
            Some(found) => {
                let has_attribute = attribute || found.has_attribute;
                out.declared.push(Declared { is_bits: bits.is_some(), has_attribute, ..found });
            }
            None => out.is_unread = true,
        }
    }
    out
}

/// One declarator: `*names[4]`, `(*hook)(int)`. Read from the outside in, and
/// not by calling itself: parentheses can nest thousands deep.
fn declared<'a>(all: &[Token<'a>], mates: &[usize], outer: &[(usize, Part<'a>)]) -> Option<Declared<'a>> {
    let is_star = |part: &Part| matches!(part, Part::Mark(b'*' | b'^'));
    let mut level = outer.to_vec();
    let mut levels = Vec::new();
    let mut has_attribute = false;
    let name = loop {
        let is_prefix = |part: &Part| is_star(part) || matches!(part, Part::Word(word) if QUALIFIERS.contains(word));
        let prefix = level.iter().take_while(|(_, part)| is_prefix(part)).count();
        let pointer = level[..prefix].iter().any(|(_, part)| is_star(part));
        let ((_, first), behind) = level[prefix..].split_first()?;
        let mut around = Vec::new();
        for (_, part) in behind {
            around.push(match part {
                Part::Group(b'[', open, close) => (Shape::Value, close - open == 1),
                Part::Group(b'(', ..) => (Shape::Function, false),
                _ => return None,
            });
        }
        around.extend(pointer.then_some((Shape::Pointer, false)));
        levels.push(around);
        match *first {
            Part::Word(name) => break name,
            Part::Group(b'(', open, close) => {
                let (inner, attribute) = parts(all, mates, open + 1..close);
                has_attribute |= attribute;
                level = inner;
            }
            _ => return None,
        }
    };
    // What is nearest to the name comes first: an array of pointers is an
    // array.
    let around: Vec<(Shape, bool)> = levels.into_iter().rev().flatten().collect();
    let arrays = around.iter().take_while(|(shape, _)| *shape == Shape::Value).count();
    let shape = around.get(arrays).map_or(Shape::Value, |(shape, _)| *shape);
    let open_ended = around.first().is_some_and(|(shape, open)| *shape == Shape::Value && *open);
    Some(Declared { name, arrays, open_ended, shape, is_bits: false, has_attribute })
}

/// The declarations between the braces `body`, each without its semicolon.
pub(super) fn members(all: &[Token], mates: &[usize], body: &Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = body.start + 1;
    let mut i = start;
    while i + 1 < body.end {
        if all[i].is(b';') {
            out.push(start..i);
            start = i + 1;
        }
        i = mates[i].max(i) + 1;
    }
    out.retain(|r| !r.is_empty());
    out
}

/// The names an enum's braces declare, each with the tokens of its value.
pub(super) fn enumerators<'a>(all: &[Token<'a>], mates: &[usize], body: &Range<usize>) -> Vec<(&'a str, Range<usize>)> {
    let mut out = Vec::new();
    let mut start = body.start + 1;
    let mut i = start;
    while i < body.end {
        // A line marker can stand in front of any of them.
        if i == start && all[i].kind == Kind::Directive {
            start += 1;
        }
        if all[i].is(b',') || i + 1 == body.end {
            if start < i && all[start].kind == Kind::Word {
                let set = (start..i).find(|k| all[*k].is(b'=')).map_or(i, |k| k + 1);
                out.push((all[start].text, set..i));
            }
            start = i + 1;
        }
        i = if all[i].is(b'}') { i } else { mates[i].max(i) } + 1;
    }
    out
}

/// Every structure, union and enum written out in `range`, those inside
/// others among them.
pub(super) fn records<'a>(all: &[Token<'a>], mates: &[usize], range: Range<usize>) -> Vec<Record<'a>> {
    let braces = range.filter(|i| all[*i].is(b'{'));
    braces.filter_map(|open| record_at(all, mates, open)).collect()
}

/// From the `struct` of `record` to the last attribute behind its braces.
pub(super) fn spelled(all: &[Token], mates: &[usize], record: &Record) -> Range<usize> {
    let mut start = record.body.start;
    while !all[start].is_word(RECORDS) {
        start = mates[start - 1].min(start - 1);
    }
    let mut end = record.body.end;
    while all.get(end).is_some_and(|t| t.is_word(ATTRIBUTE)) && all.get(end + 1).is_some_and(|t| t.is(b'(')) {
        end = mates[end + 1] + 1;
    }
    start..end
}

/// The structure, union or enum whose braces open at `open`, if it is one.
pub(super) fn record_at<'a>(all: &[Token<'a>], mates: &[usize], open: usize) -> Option<Record<'a>> {
    let mut i = before_attributes(all, mates, open)?;
    let body = open..mates[open] + 1;
    if all[i].is_word(RECORDS) {
        return Some(Record { word: all[i].text, tag: None, body });
    }
    let tag = all[i].text;
    if all[i].kind != Kind::Word {
        return None;
    }
    i = before_attributes(all, mates, i)?;
    all[i].is_word(RECORDS).then(|| Record { word: all[i].text, tag: Some(tag), body })
}

/// The last token before `i` that belongs to no attribute.
fn before_attributes(all: &[Token], mates: &[usize], i: usize) -> Option<usize> {
    let mut i = i.checked_sub(1)?;
    loop {
        let open = mates[i];
        i = match all[i].kind {
            Kind::Mark(b')') if open > 0 && all[open - 1].is_word(ATTRIBUTE) => open.checked_sub(2)?,
            Kind::Mark(b']') if all[open].is(b'[') && all[open + 1].is(b'[') => open.checked_sub(1)?,
            _ => return Some(i),
        };
    }
}

/// One thing at file scope: a declaration, a definition or a directive.
#[derive(Debug)]
pub(super) struct Item {
    pub span: Range<usize>,
    /// Where a function's body begins.
    pub body: Option<usize>,
}

/// What a unit declares at file scope, and where.
#[derive(Debug, Default)]
pub struct Index {
    pub(super) items: Vec<Item>,
    /// By the names each item gives a meaning to: tags and enumerators, too.
    by_name: HashMap<String, Vec<u32>>,
    /// The typedefs among the names.
    typedefs: HashMap<String, u32>,
}

impl Index {
    pub fn read(unit: &str) -> Index {
        let all = lex(unit);
        let mates = mates(&all);
        let mut index = Index::default();
        let mut start = 0;
        let mut i = 0;
        while i < all.len() {
            let mut body = None;
            match all[i].kind {
                Kind::Directive if i == start => {}
                Kind::Mark(b';') => {}
                Kind::Mark(b'{') if is_body(&all, &mates, start, i) => {
                    body = Some(i);
                    i = mates[i];
                }
                _ => {
                    i = mates[i].max(i) + 1;
                    if i < all.len() {
                        continue;
                    }
                    i -= 1;
                }
            }
            index.add(&all, &mates, start..i.max(start) + 1, body);
            i = i.max(start) + 1;
            start = i;
        }
        index
    }

    fn add(&mut self, all: &[Token], mates: &[usize], range: Range<usize>, body: Option<usize>) {
        let (first, last) = (all[range.start], all[range.end - 1]);
        let id = self.items.len() as u32;
        self.items.push(Item { span: first.start..last.end(), body: body.map(|b| all[b].start) });
        if first.kind == Kind::Directive {
            return;
        }
        let end = body.unwrap_or(range.end - usize::from(last.is(b';')));
        let head = range.start..end;
        let mut names: Vec<&str> = Vec::new();
        for record in records(all, mates, head.clone()) {
            names.extend(record.tag);
            if record.word == "enum" {
                names.extend(enumerators(all, mates, &record.body).into_iter().map(|(name, _)| name));
            }
        }
        if is_assertion(all, mates, &range) {
            self.name(names, id);
            return;
        }
        let read = declaration(all, mates, head);
        if read.declared.is_empty() {
            names.extend(read.base.map(|(_, name)| name)); // `struct s;`
        }
        for declared in &read.declared {
            names.push(declared.name);
            if read.is_typedef {
                self.typedefs.entry(declared.name.to_string()).or_insert(id);
            }
        }
        self.name(names, id);
    }

    fn name(&mut self, names: Vec<&str>, id: u32) {
        for name in names {
            let ids = self.by_name.entry(name.to_string()).or_default();
            if ids.last() != Some(&id) {
                ids.push(id);
            }
        }
    }

    pub(super) fn named(&self, name: &str) -> &[u32] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    pub(super) fn is_typedef(&self, name: &str) -> bool {
        self.typedefs.contains_key(name)
    }
}

/// Whether `range` is `_Static_assert(...);` and nothing else. It gives no name
/// a meaning, but for the tags and enumerators written out inside it. The
/// short `static_assert` is a word like any other before C23.
fn is_assertion(all: &[Token], mates: &[usize], range: &Range<usize>) -> bool {
    let start = range.clone().find(|i| !all[*i].is_word(&["__extension__"])).unwrap_or(range.start);
    start + 3 < range.end
        && all[start].is_word(&["_Static_assert"])
        && all[start + 1].is(b'(')
        && mates[start + 1] + 2 == range.end
        && all[range.end - 1].is(b';')
}

/// Whether the brace at `open` begins the body of the function that the
/// tokens from `start` on declare.
fn is_body(all: &[Token], mates: &[usize], start: usize, open: usize) -> bool {
    let mut i = start;
    let mut has_parameters = false;
    while i < open {
        if all[i].is(b'=') {
            return false;
        }
        has_parameters |= all[i].is(b'(');
        i = mates[i].max(i) + 1;
    }
    has_parameters && record_at(all, mates, open).is_none()
}
