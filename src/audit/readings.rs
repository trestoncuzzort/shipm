//! Expressions that gcc and the model checker read differently.
//!
//! CBMC has a C front end of its own, and for some of what GNU C allows it
//! computes another value than gcc: `{ [0 ... 3] = 6 }` sets one element,
//! `'\e'` is the letter e, `sizeof(0, array)` is the array's size. A `same`
//! about such code is about another program. [`Readings`] finds these places
//! in a unit's text, by its tokens, so that nothing depends on how a parser
//! reads the code around them. What needs the type of an expression is left to
//! gcc ([`Readings::ask`]) or to the linked program (`expressions`).
//!
//! Each place counts for the functions that reach it and for no others: a
//! header may hold any of this in a macro or a function nobody calls.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::time::Duration;

use anyhow::{bail, Result};

use super::source::{Token, Tokens};
use crate::sandbox::{self, Folder, Job, COMPILER_MEMORY_CAP_BYTES};
use crate::tools::{self, Finished, Toolchain};

const RANGE: &str = "the code sets a range of elements at once ([0 ... 3] = 6), and the model checker sets the first \
                     one only";
const ESCAPE: &str = "a string or character holds an escape that is not ISO C, or an octal one with a digit behind \
                      it, which the model checker reads as other characters";
const WIDE: &str = "the code holds a wide or Unicode string or character that the model checker reads as other \
                    characters or gives another type";
const NUMBER: &str = "a number in the code has a suffix or a digit separator that the model checker does not read";
const GENERIC: &str = "the code chooses by a type with _Generic, and the compiler and the model checker give some \
                       expressions different types";
const TYPE_OF: &str = "the code takes the size or the type of an expression that holds a ?:, a comma or a side \
                       effect, which the compiler and the model checker read differently";
const COMPATIBLE: &str = "the code compares the types of functions or of computed values \
                          (__builtin_types_compatible_p), which the compiler and the model checker do differently";
const CONSTANT: &str = "the code asks the compiler what is a constant (__builtin_constant_p), which the model \
                        checker answers differently";
const COMPLEX: &str = "the code computes with complex numbers, which the model checker does differently";
const PARAMETER: &str = "the length of an array parameter has a side effect, which the model checker leaves out";
const FUNCTION: &str = "the code takes the size or the alignment of a function, 1 to the compiler and 8 to the model \
                        checker";

const NESTED: &str = "the code nests sizeof, typeof and the like deeper than shipm reads";

/// How many tokens are looked at a second time, inside an operand, before a
/// unit is refused: an operand in an operand in an operand is read once for
/// each.
const LOOKS: usize = 5_000_000;

/// What keeps a unit's text from being read as gcc reads it.
#[derive(Debug, Clone, Default)]
pub struct Readings {
    /// Why this holds for all of it.
    refused: Option<String>,
    /// The places, in order.
    places: Vec<(usize, &'static str)>,
    /// The uses of `__builtin_constant_p` among them, each as far as its
    /// parenthesis goes. gcc can take one off the list.
    constants: Vec<Range<usize>>,
}

impl Readings {
    pub fn read(unit: &str) -> Readings {
        let pieces = pieces(unit);
        let closings = closings(&pieces);
        let (found, constants, looks) = (Vec::new(), Vec::new(), Cell::new(LOOKS));
        let mut scan = Scan { unit, pieces: &pieces, closings, found, constants, looks };
        scan.all();
        let refused = (scan.looks.get() == 0).then(|| NESTED.to_string());
        Readings { refused, places: scan.found, constants: scan.constants }
    }

    /// Holds `why` against every function, unless something did before.
    pub fn refuse(&mut self, why: String) {
        self.refused.get_or_insert(why);
    }

    /// Why a function would not be compared as gcc compiles it, or `None`.
    /// `reached` gives the stretches of the text it uses, asked only when
    /// that matters.
    pub fn objection(&self, reached: impl FnOnce() -> Vec<Range<usize>>) -> Option<String> {
        if self.refused.is_some() || self.places.is_empty() {
            return self.refused.clone();
        }
        let mut spans = reached();
        spans.sort_unstable_by_key(|span| span.start);
        // How far the text of each and of those before it goes: a place is in
        // one of them when the ones that start in front of it go past it.
        let so_far = |end: &mut usize, span: &Range<usize>| {
            *end = (*end).max(span.end);
            Some(*end)
        };
        let ends: Vec<usize> = spans.iter().scan(0, so_far).collect();
        let is_reached = |at: usize| match spans.partition_point(|span| span.start <= at) {
            0 => false,
            before => at < ends[before - 1],
        };
        let found = self.places.iter().find(|(at, _)| is_reached(*at));
        found.map(|(_, why)| why.to_string())
    }

    /// Adds what only gcc can tell: where `unit` takes the size or the
    /// alignment of a function. Takes off the list what it knows better: an
    /// integer constant expression, as ISO C defines it, is a constant to both
    /// (`__builtin_constant_p(CURLOPT_URL)`). `flags` are the build's.
    pub fn ask(&mut self, tc: &Toolchain, unit: &str, flags: &[String], timeout: Duration) {
        match functions_measured(tc, unit, flags, timeout) {
            Ok(places) => self.places.extend(places.into_iter().map(|at| (at, FUNCTION))),
            Err(why) => self.refuse(format!("{why:#}")),
        }
        if self.refused.is_none() && !self.constants.is_empty() {
            // Without an answer they stay on it.
            let plain = integer_constants(tc, unit, flags, timeout, &self.constants).unwrap_or_default();
            self.places.retain(|(at, why)| *why != CONSTANT || !plain.contains(at));
        }
        self.places.sort_unstable();
    }
}

/// What gcc says about `unit`, warnings for GNU C and for the arithmetic of
/// functions among it.
fn remarks(tc: &Toolchain, unit: &str, flags: &[String], timeout: Duration) -> Result<Finished> {
    let folder = tools::folder(tempfile::Builder::new().prefix("shipm-ask-"))?;
    std::fs::write(folder.path().join("unit.i"), unit)?;
    let mut argv = vec![tc.cc.to_string_lossy().into_owned()];
    argv.extend(
        [
            "-fsyntax-only",
            "-Wpointer-arith",
            "-Wpedantic",
            "-Wsystem-headers",
            "-fno-diagnostics-show-caret",
            "-fdiagnostics-column-unit=byte",
            "-ftabstop=1",
        ]
        .map(String::from),
    );
    // Every later stage reads the code in gcc's dialect, where `asm` is a
    // keyword.
    argv.extend(flags.iter().filter_map(|f| f.strip_prefix("-std=c")).map(|year| format!("-std=gnu{year}")));
    argv.extend(flags.iter().filter(|f| f.starts_with("-std=gnu")).cloned());
    argv.extend(["-x", "cpp-output", "unit.i"].map(String::from));
    let done = sandbox::run(
        tc,
        &Job {
            argv: &argv,
            folder: Folder::ReadOnly(folder.path()),
            timeout,
            memory_bytes: Some(COMPILER_MEMORY_CAP_BYTES),
            output_bytes: 64 << 20,
            ..Job::default()
        },
    )?;
    if done.timed_out {
        bail!("the compiler took longer than {} s to read the code", timeout.as_secs());
    }
    Ok(done)
}

/// Where `unit` takes the size or the alignment of a function, as gcc warns.
fn functions_measured(tc: &Toolchain, unit: &str, flags: &[String], timeout: Duration) -> Result<Vec<usize>> {
    let done = remarks(tc, &without_silencers(unit), flags, timeout)?;
    let said = String::from_utf8_lossy(&done.output.stderr);
    if !done.output.status.success() {
        let error = said.lines().find_map(|l| l.split_once("error: ")).map_or("it gave no reason", |(_, why)| why);
        bail!("the compiler does not accept the preprocessed code: {error}");
    }
    if done.truncated {
        bail!("the compiler has more to say about the code than shipm reads");
    }
    let starts: Vec<usize> = std::iter::once(0).chain(unit.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let mut places = Vec::new();
    for line in said.lines().filter(|l| l.contains(" to a function type [-W")) {
        let mut at = line.strip_prefix("unit.i:").unwrap_or_default().split(':').map(str::parse::<usize>);
        let (Some(Ok(row)), Some(Ok(column))) = (at.next(), at.next()) else {
            bail!("the compiler names a place in the code that shipm cannot find");
        };
        let start = row.checked_sub(1).and_then(|row| starts.get(row));
        places.push(start.map_or(0, |start| start + column.saturating_sub(1)));
    }
    Ok(places)
}

/// The starts of those of `asked`, uses of `__builtin_constant_p`, whose
/// argument is an integer constant expression. Each is made the width of a
/// bit-field, and gcc names every bit-field whose width is none.
fn integer_constants(
    tc: &Toolchain,
    unit: &str,
    flags: &[String],
    timeout: Duration,
    asked: &[Range<usize>],
) -> Result<BTreeSet<usize>> {
    const FIELD: &str = "shipm_width_";
    let unit = without_silencers(unit);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (k, asked) in asked.iter().enumerate() {
        let word = asked.start..asked.start + "__builtin_constant_p".len();
        edits.push((word, format!("sizeof(struct {{ int {FIELD}{k}_:")));
        edits.push((asked.end..asked.end, " ? 1 : 1; })".to_string()));
    }
    edits.sort_by_key(|(at, _)| at.start);
    let (mut text, mut from) = (String::with_capacity(unit.len() + 64 * edits.len()), 0);
    for (at, new) in edits {
        text.push_str(&unit[from..at.start]);
        text.push_str(&new);
        from = at.end;
    }
    text.push_str(&unit[from..]);
    let done = remarks(tc, &text, flags, timeout)?;
    if done.truncated {
        bail!("the compiler has more to say about the code than shipm reads");
    }
    let said = String::from_utf8_lossy(&done.output.stderr);
    let mut plain: BTreeSet<usize> = (0..asked.len()).collect();
    let mut errors = 0;
    for line in said.lines() {
        let named = line.split_once(FIELD).filter(|_| line.contains("width not an integer constant"));
        let named = named.and_then(|(_, rest)| rest.split_once('_')).and_then(|(k, _)| k.parse().ok());
        match named {
            Some(k) => {
                plain.remove(&k);
                errors += usize::from(line.contains(" error: "));
            }
            // After another error gcc may leave out what it has to say.
            None if line.contains("error: ") => bail!("the compiler does not accept the question"),
            None => {}
        }
    }
    if errors == 0 && !done.output.status.success() {
        bail!("the compiler gave no answer");
    }
    Ok(plain.into_iter().map(|k| asked[k].start).collect())
}

/// `unit` without what keeps gcc from warning: `__extension__`, a pragma
/// about diagnostics, and a line marker, which can call the code a system
/// header or move it. Every byte left stands where it stood.
fn without_silencers(unit: &str) -> String {
    let mut out = unit.as_bytes().to_vec();
    let mut tokens = Tokens::of(unit);
    while let Some(token) = tokens.next() {
        let silences = match token {
            Token::Word(word) => word == "__extension__",
            Token::Directive(line) => {
                let line = String::from_utf8_lossy(line);
                let mut words = line.trim_start_matches(['#', '%', ':']).split_whitespace();
                match words.next() {
                    Some("pragma") => {
                        words.next() == Some("GCC") && matches!(words.next(), Some("diagnostic" | "system_header"))
                    }
                    Some(word) => word.starts_with(|c: char| c.is_ascii_digit()) || word == "line",
                    None => false,
                }
            }
            _ => false,
        };
        if silences {
            out[tokens.start..tokens.at].fill(b' ');
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Number,
    Text,
    Char,
    Mark(u8),
}

/// A token and where it stands.
#[derive(Debug, Clone, Copy)]
struct Piece {
    kind: Kind,
    start: usize,
    end: usize,
}

fn pieces(unit: &str) -> Vec<Piece> {
    let bytes = unit.as_bytes();
    let mut out = Vec::new();
    let mut tokens = Tokens::of(unit);
    while let Some(token) = tokens.next() {
        let start = tokens.start;
        let is_digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
        let kind = match token {
            Token::Directive(_) => continue,
            Token::Word(_) | Token::Mark(b'.') if is_digit(start) || bytes[start] == b'.' && is_digit(start + 1) => {
                tokens.at = start + number_len(&bytes[start..]);
                Kind::Number
            }
            Token::Word(_) => Kind::Word,
            Token::Text(_) => Kind::Text,
            Token::Char => Kind::Char,
            Token::Mark(mark) => Kind::Mark(mark),
        };
        out.push(Piece { kind, start, end: tokens.at });
    }
    out
}

/// For each bracket that opens, the place behind the one that closes it; the
/// end when none does.
fn closings(pieces: &[Piece]) -> Vec<u32> {
    let mut out = vec![pieces.len() as u32; pieces.len()];
    let mut open = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        match piece.kind {
            Kind::Mark(b'(' | b'[' | b'{') => open.push(i),
            Kind::Mark(b')' | b']' | b'}') => {
                if let Some(start) = open.pop() {
                    out[start] = i as u32 + 1;
                }
            }
            _ => {}
        }
    }
    out
}

/// The length of the preprocessing number at the start of `rest`, a digit
/// separator in it included.
fn number_len(rest: &[u8]) -> usize {
    let mut at = 1;
    while let Some(&b) = rest.get(at) {
        let signed = matches!(b, b'+' | b'-') && matches!(rest[at - 1], b'e' | b'E' | b'p' | b'P');
        let separates = b == b'\'' && rest.get(at + 1).is_some_and(u8::is_ascii_alphanumeric);
        if !(b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_') || signed || separates) {
            break;
        }
        at += 1;
    }
    at
}

/// Whether goto-cc gives a number the value and the size gcc does.
fn reads_number(number: &str) -> bool {
    let number = number.to_ascii_lowercase();
    let hex = number.strip_prefix("0x");
    let digits = |text: &str, hex: bool| {
        text.find(|c: char| !(c == '.' || c.is_ascii_digit() || hex && c.is_ascii_hexdigit())).unwrap_or(text.len())
    };
    let body = hex.or_else(|| number.strip_prefix("0b")).unwrap_or(&number);
    let mut rest = &body[digits(body, hex.is_some())..];
    let mut floats = body[..body.len() - rest.len()].contains('.');
    if let Some(exponent) = rest.strip_prefix(if hex.is_some() { 'p' } else { 'e' }) {
        let exponent = exponent.trim_start_matches(['+', '-']);
        rest = &exponent[digits(exponent, false)..];
        floats = true;
    }
    match floats {
        true => matches!(rest, "" | "f" | "l" | "d" | "f32" | "f64" | "f128" | "q"),
        false => matches!(rest, "" | "u" | "l" | "ul" | "lu" | "ll" | "ull" | "llu"),
    }
}

/// Whether goto-cc reads the characters of a literal as gcc does. `raw` is
/// without its quotes.
fn reads_escapes(raw: &[u8]) -> bool {
    let mut at = 0;
    while at < raw.len() {
        if raw[at] != b'\\' {
            at += 1;
            continue;
        }
        match raw.get(at + 1) {
            Some(b'e' | b'E' | b'o' | b'N') => return false,
            // `\x{41}`, `\u{41}`.
            Some(b'x' | b'u') if raw.get(at + 2) == Some(&b'{') => return false,
            Some(b'0'..=b'7') => {
                let digits = raw[at + 1..].iter().take(3).take_while(|b| (b'0'..=b'7').contains(*b)).count();
                at += 1 + digits;
                // goto-cc takes every digit there is.
                if raw.get(at).is_some_and(u8::is_ascii_digit) {
                    return false;
                }
                continue;
            }
            _ => {}
        }
        at += 2;
    }
    true
}

/// How many characters a character constant holds.
fn characters(raw: &str) -> usize {
    let mut count = 0;
    let mut rest = raw;
    while let Some(first) = rest.chars().next() {
        let len = match rest.as_bytes() {
            [b'\\', b'u', ..] => 6,
            [b'\\', b'U', ..] => 10,
            [b'\\', b'x', digits @ ..] => 2 + digits.iter().take_while(|b| b.is_ascii_hexdigit()).count(),
            [b'\\', digits @ ..] => 1 + digits.iter().take(3).take_while(|b| (b'0'..=b'7').contains(*b)).count().max(1),
            _ => first.len_utf8(),
        };
        count += 1;
        rest = rest.get(len..).unwrap_or_default();
    }
    count
}

/// Operators and the like that take a type or an expression they do not
/// evaluate.
const SIZE_OF: &[&str] = &["sizeof", "_Alignof", "alignof", "__alignof", "__alignof__"];
const TYPE_NAMES: &[&str] =
    &["typeof", "__typeof", "__typeof__", "typeof_unqual", "__typeof_unqual", "__typeof_unqual__"];
const COMPLEX_WORDS: &[&str] =
    &["_Complex", "__complex", "__complex__", "__builtin_complex", "__real", "__real__", "__imag", "__imag__"];

/// What an open bracket holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// An expression in parentheses, whose type is the type of it all.
    Group,
    /// The arguments of a builtin, which can hand on the type of one.
    Builtin,
    /// The arguments of a function, or a type's parameters.
    Arguments,
    /// An index or an array's length.
    Index,
    Braces,
}

struct Scan<'a> {
    unit: &'a str,
    pieces: &'a [Piece],
    closings: Vec<u32>,
    found: Vec<(usize, &'static str)>,
    /// The uses of `__builtin_constant_p` among them.
    constants: Vec<Range<usize>>,
    /// What is left of [`LOOKS`].
    looks: Cell<usize>,
}

impl<'a> Scan<'a> {
    fn word(&self, i: usize) -> &'a str {
        match self.pieces.get(i) {
            Some(p) if p.kind == Kind::Word => &self.unit[p.start..p.end],
            _ => "",
        }
    }

    fn is(&self, i: usize, mark: u8) -> bool {
        self.pieces.get(i).is_some_and(|p| p.kind == Kind::Mark(mark))
    }

    /// Whether the marks of an operator start at `i`, with nothing between.
    fn operator(&self, i: usize, marks: &str) -> bool {
        self.pieces.get(i).is_some_and(|p| {
            matches!(p.kind, Kind::Mark(_)) && self.unit.as_bytes()[p.start..].starts_with(marks.as_bytes())
        })
    }

    fn add(&mut self, i: usize, why: &'static str) {
        if let Some(piece) = self.pieces.get(i) {
            self.found.push((piece.start, why));
        }
    }

    fn all(&mut self) {
        let mut open: Vec<u8> = Vec::new();
        let mut braces = 0usize;
        // The strings that stand side by side are one: whether a piece of it
        // is wide, and whether one is not ASCII.
        let (mut wide, mut foreign) = (false, false);
        for i in 0..self.pieces.len() {
            // The unit is refused, whatever else it holds.
            if self.looks.get() == 0 {
                return;
            }
            let piece = self.pieces[i];
            let raw = &self.unit[piece.start..piece.end];
            let joins = piece.kind == Kind::Text || ["L", "u", "U", "u8"].contains(&raw);
            if !joins {
                (wide, foreign) = (false, false);
            }
            match piece.kind {
                Kind::Text | Kind::Char => {
                    let prefix = i.checked_sub(1).filter(|b| self.pieces[*b].end == piece.start);
                    let prefix = prefix.map_or("", |before| self.word(before));
                    let prefix = if ["L", "u", "U", "u8"].contains(&prefix) { prefix } else { "" };
                    let inner = raw.get(1..raw.len().saturating_sub(1)).unwrap_or_default();
                    if !reads_escapes(inner.as_bytes()) {
                        self.add(i, ESCAPE);
                    }
                    let odd = !inner.is_ascii() || prefix == "u" && inner.contains("\\U");
                    let misread = if piece.kind == Kind::Char {
                        matches!(prefix, "u" | "U") || prefix == "L" && (odd || characters(inner) > 1)
                    } else {
                        wide |= !prefix.is_empty();
                        foreign |= odd;
                        wide && foreign
                    };
                    if misread {
                        self.add(i, WIDE);
                    }
                }
                Kind::Number if !reads_number(raw) => {
                    let imaginary = !raw.starts_with("0x") && raw.contains(['i', 'j', 'I', 'J']);
                    self.add(i, if imaginary { COMPLEX } else { NUMBER });
                }
                Kind::Word => self.at_word(i),
                Kind::Mark(mark @ (b'(' | b'[' | b'{')) => {
                    if mark == b'[' && braces == 0 && self.has_side_effect(i..self.closing(i)) {
                        self.add(i, PARAMETER);
                    }
                    braces += usize::from(mark == b'{');
                    open.push(mark);
                }
                Kind::Mark(b')' | b']' | b'}') => {
                    braces -= usize::from(open.pop() == Some(b'{'));
                }
                Kind::Mark(b'.') if open.last() == Some(&b'[') && self.operator(i, "...") => self.add(i, RANGE),
                _ => {}
            }
        }
    }

    fn at_word(&mut self, i: usize) {
        let word = self.word(i);
        if SIZE_OF.contains(&word) {
            let operand = i + 1..self.operand_end(i + 1);
            // Nothing in it is evaluated either.
            if self.closing(i + 1) == operand.end && self.chooses_a_number(i + 1) {
                return;
            }
            if self.changes_type(operand.clone()) || self.has_side_effect(operand) {
                self.add(i, TYPE_OF);
            }
        } else if TYPE_NAMES.contains(&word) && self.is(i + 1, b'(') {
            let operand = i + 1..self.closing(i + 1);
            let looked = self.changes_type(operand.clone());
            let indexes: Vec<usize> = if looked { Vec::new() } else { operand.filter(|k| self.is(*k, b'[')).collect() };
            if looked || indexes.into_iter().any(|k| self.has_side_effect(k..self.closing(k))) {
                self.add(i, TYPE_OF);
            }
        } else if word == "__auto_type" || word == "auto" && !self.word(i + 1).is_empty() && self.is(i + 2, b'=') {
            let mut end = i + 1;
            while end < self.pieces.len() && !self.is(end, b';') {
                end = if self.opens(end) { self.closing(end) } else { end + 1 };
            }
            if self.changes_type(i + 1..end) {
                self.add(i, TYPE_OF);
            }
        } else if COMPLEX_WORDS.contains(&word) {
            self.add(i, COMPLEX);
        } else {
            match word {
                "_Generic" => self.add(i, GENERIC),
                "__builtin_types_compatible_p" if self.compares_computed(i + 1..self.closing(i + 1)) => {
                    self.add(i, COMPATIBLE);
                }
                "__builtin_constant_p" => {
                    let plain = |p: &Piece| !matches!(p.kind, Kind::Word | Kind::Text);
                    let asked = i + 1..self.closing(i + 1);
                    if !self.may_look(&asked) || !self.pieces[asked.clone()].iter().all(plain) {
                        self.add(i, CONSTANT);
                        if self.is(i + 1, b'(') {
                            self.constants.push(self.pieces[i].start..self.pieces[asked.end - 1].end);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn opens(&self, i: usize) -> bool {
        b"([{".iter().any(|mark| self.is(i, *mark))
    }

    /// Behind the bracket that closes the one at `i`; the next piece when
    /// there is none at `i`.
    fn closing(&self, i: usize) -> usize {
        if self.opens(i) {
            return self.closings[i] as usize;
        }
        (i + 1).min(self.pieces.len())
    }

    /// Whether `range` may be gone over once more.
    fn may_look(&self, range: &Range<usize>) -> bool {
        self.looks.set(self.looks.get().saturating_sub(range.len()));
        self.looks.get() > 0
    }

    /// Behind the operand of a `sizeof` that starts at `i`: a type or an
    /// expression in parentheses, or a unary expression, with what follows it.
    fn operand_end(&self, mut i: usize) -> usize {
        while b"*&!~-+".iter().any(|mark| self.is(i, *mark))
            || SIZE_OF.contains(&self.word(i))
            || self.word(i) == "__extension__"
        {
            i += 1;
        }
        i = if self.opens(i) { self.closing(i) } else { i + 1 };
        loop {
            i = match () {
                _ if self.opens(i) => self.closing(i),
                _ if self.is(i, b'.') => i + 2,
                _ if self.operator(i, "->") => i + 3,
                _ if self.operator(i, "++") || self.operator(i, "--") => i + 2,
                // Strings side by side.
                _ if self.pieces.get(i).is_some_and(|p| p.kind == Kind::Text) => i + 1,
                _ => return i.min(self.pieces.len()),
            };
        }
    }

    /// What the bracket at `i` holds.
    fn holds(&self, i: usize) -> Holds {
        if self.is(i, b'{') {
            return Holds::Braces;
        }
        if self.is(i, b'[') {
            return Holds::Index;
        }
        let Some(before) = i.checked_sub(1) else { return Holds::Group };
        let word = self.word(before);
        let takes_expression = SIZE_OF.contains(&word) || TYPE_NAMES.contains(&word);
        if takes_expression || ["__extension__", "return"].contains(&word) {
            Holds::Group
        } else if word.starts_with("__builtin_") {
            Holds::Builtin
        } else if !word.is_empty() || self.is(before, b')') || self.is(before, b']') {
            Holds::Arguments
        } else {
            Holds::Group
        }
    }

    /// Whether the type of what stands in `range` may be that of a `?:` or a
    /// comma expression. goto-cc promotes no operand of the first, takes a
    /// null pointer in it for one where gcc does not, and leaves an array
    /// behind the second an array.
    fn changes_type(&self, range: Range<usize>) -> bool {
        if !self.may_look(&range) {
            return true;
        }
        let mut open = Vec::new();
        // How many of the open brackets hold what has no say in the type.
        let mut apart = 0usize;
        for i in range {
            match self.pieces[i].kind {
                Kind::Mark(b'?') if apart == 0 => return true,
                Kind::Mark(b',') if apart == 0 && matches!(open.last(), Some((Holds::Group, _))) => return true,
                Kind::Mark(b'(' | b'[' | b'{') => {
                    let holds = self.holds(i);
                    // `!` gives an int, whatever stands behind it.
                    let is_apart = matches!(holds, Holds::Arguments | Holds::Index)
                        || holds == Holds::Group && (self.is(i - 1, b'!') || self.chooses_a_number(i));
                    apart += usize::from(is_apart);
                    open.push((holds, is_apart));
                }
                Kind::Mark(b')' | b']' | b'}') => {
                    apart -= usize::from(open.pop().is_some_and(|(_, is_apart)| is_apart));
                }
                _ => {}
            }
        }
        false
    }

    /// Whether the bracket at `i` holds a `?:` between two whole numbers that
    /// are written with the same suffix, and nothing else: `(n > 0 ? 1 : 0)`,
    /// as `assert` has it. Both tools give it the type of the two, whatever
    /// the condition is.
    fn chooses_a_number(&self, i: usize) -> bool {
        let end = self.closing(i);
        if !self.is(i, b'(') || end < i + 7 || !self.is(end - 1, b')') || !self.is(end - 3, b':') {
            return false;
        }
        let suffix = |k: usize| {
            let digits = self.pieces.get(k).filter(|p| p.kind == Kind::Number).map(|p| &self.unit[p.start..p.end])?;
            let suffix = digits.trim_start_matches(|c: char| c.is_ascii_digit());
            // One that fits an int, and is decimal.
            let small =
                digits.len() - suffix.len() < 10 && (!digits.starts_with('0') || digits.len() == suffix.len() + 1);
            (small && ["", "u", "U", "l", "L", "ul", "UL"].contains(&suffix)).then_some(suffix)
        };
        let question = end - 5;
        let same = suffix(end - 4).is_some_and(|yes| suffix(end - 2) == Some(yes));
        if !same || !self.is(question, b'?') || !self.may_look(&(i..end)) {
            return false;
        }
        let mut k = i + 1;
        while k < question {
            if b",?:;".iter().any(|mark| self.is(k, *mark)) {
                return false;
            }
            k = self.closing(k);
        }
        k == question
    }

    /// Whether what stands in `range` may change something: gcc evaluates
    /// the operand of `sizeof` where its size is not fixed, and the lengths of
    /// array parameters. Outside an index a call does not count: only its type
    /// is asked for.
    fn has_side_effect(&self, range: Range<usize>) -> bool {
        if !self.may_look(&range) {
            return true;
        }
        let bytes = self.unit.as_bytes();
        let mut open = Vec::new();
        let (mut braces, mut indexes) = (0usize, 0usize);
        for i in range.clone() {
            let start = self.pieces[i].start;
            match self.pieces[i].kind {
                Kind::Mark(b'+' | b'-') if self.operator(i, "++") || self.operator(i, "--") => return true,
                Kind::Mark(b'=') if braces == 0 => {
                    let before = |n: usize| start.checked_sub(n).map_or(0, |at| bytes[at]);
                    let compares = match before(1) {
                        b'=' | b'!' => true,
                        side @ (b'<' | b'>') => before(2) != side,
                        _ => bytes.get(start + 1) == Some(&b'='),
                    };
                    if !compares {
                        return true;
                    }
                }
                Kind::Mark(b'(' | b'[' | b'{') => {
                    let holds = self.holds(i);
                    let statement = holds == Holds::Braces && i > range.start && self.is(i - 1, b'(');
                    if statement || holds == Holds::Arguments && indexes > 0 {
                        return true;
                    }
                    braces += usize::from(holds == Holds::Braces);
                    indexes += usize::from(holds == Holds::Index);
                    open.push(holds);
                }
                Kind::Mark(b')' | b']' | b'}') => {
                    let closed = open.pop();
                    braces -= usize::from(closed == Some(Holds::Braces));
                    indexes -= usize::from(closed == Some(Holds::Index));
                }
                _ => {}
            }
        }
        false
    }

    /// Whether the arguments of `__builtin_types_compatible_p` in `range`
    /// hold more than objects and plain types.
    fn compares_computed(&self, range: Range<usize>) -> bool {
        !self.may_look(&range)
            || range.clone().skip(1).any(|i| match self.pieces[i].kind {
                Kind::Mark(b'(') => self.holds(i) == Holds::Arguments,
                Kind::Mark(b'-') => !self.operator(i, "->"),
                // The end of `->`.
                Kind::Mark(b'>') => !self.is(i - 1, b'-'),
                Kind::Mark(b'+' | b'/' | b'%' | b'?' | b'=' | b'<' | b'|' | b'^' | b'!' | b'~') => true,
                _ => false,
            })
    }
}
