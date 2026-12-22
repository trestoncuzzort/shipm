//! Code that asks whether shipm is looking.
//!
//! A check gives `__LINE__`, `__DATE__`, `__TIME__` and `__TIMESTAMP__` fixed
//! values, names files by their path in the repository and turns glibc's
//! ctype macros into calls. A pull request can test for that and behave well
//! only while it is checked. So each unit is preprocessed a second time with
//! every one of these values changed ([`Values::Other`]), and the two texts
//! are compared token by token:
//!
//! - Where the tokens themselves differ, the preprocessor chose other code.
//!   Whatever holds that code, or uses what it declares, is `unknown`.
//! - Where only a value differs, the value may be handed to code outside the
//!   unit (a log call, `assert`), directly or through a variable or a
//!   function of the unit that does nothing else with it. Any other use is
//!   `unknown`: the result would hold for shipm's value only.
//!
//! What is not recognised counts as a use, so a gap here costs an answer and
//! never gives a wrong `same`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use anyhow::Result;
use tree_sitter::{Node, Tree};

#[cfg(doc)]
use crate::build::Values;
use crate::build::TIME_MACROS;
use crate::cfuncs::{function_name, parse};
use crate::ctypes::Kind;
use crate::model::CFunction;
use crate::parsed::ParsedUnit;
use crate::stubs;

/// How many steps the comparison of one unit may take, and how deep it may
/// follow a value from function to function. Real units need a small part of
/// either; past them every value counts as used.
const MAX_STEPS: usize = 50_000_000;
const MAX_DEPTH: usize = 32;

/// Library functions that may stand between a value and the call it is handed
/// to: `strrchr(__FILE__, '/') + 1` is how a logging macro cuts off folders.
const TEXT_FUNCTIONS: &[&str] = &["strrchr", "strchr", "strlen"];

const STATIC_ASSERTS: &[&str] = &["_Static_assert", "static_assert"];

/// Stands for the macros of `ctype.h` where a value is named by its macro.
const CTYPE: &str = "ctype.h";

/// What the comparison of one unit's two texts found.
#[derive(Debug, Clone, Default)]
pub struct Probe {
    /// Why no function of the unit can be compared.
    everything: Option<String>,
    /// The functions that depend on a value of the check, each with the reason.
    depends: BTreeMap<String, String>,
    /// The code the check does not see: by the names an item declares, what it
    /// says with other values or in the build, where that is not what the
    /// check reads. Under the empty name is what acts on everything.
    hidden: BTreeMap<String, BTreeSet<String>>,
    /// For each function, the arguments in it that are such a value and that
    /// the check compares (numbers): callee and position.
    handed: BTreeMap<String, BTreeMap<(String, usize), Handed>>,
    /// Where the unit's text holds such a value, in order, and the macro it
    /// comes from.
    values: Vec<(usize, &'static str)>,
}

#[derive(Debug, Clone, Default)]
struct Handed {
    values: BTreeSet<String>,
    /// Where the calls are, as byte offsets.
    calls: BTreeSet<usize>,
}

/// Why `name` cannot be compared, when it depends on a value of the check in
/// either version.
pub fn depends(name: &str, old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
    let known = |unit: &ParsedUnit| unit.probe.reason(name).cloned();
    known(new).or_else(|| known(old)).or_else(|| mixed(name, old, new))
}

/// A number handed to outside code is compared between the versions, and in a
/// check `set_limit(0)` and `set_limit(__LINE__)` look the same. So a call
/// that gets such a value must get the same one everywhere in both versions.
fn mixed(name: &str, old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
    if old.probe.handed.is_empty() && new.probe.handed.is_empty() {
        return None;
    }
    // For each version, how often the function and what it reaches name each
    // function, and how many of those calls hand it a value.
    type Given<'u> = (BTreeSet<&'u String>, [usize; 2]);
    let mut values: BTreeMap<&(String, usize), Given> = BTreeMap::new();
    let mut named = Vec::new();
    for (version, unit) in [old, new].into_iter().enumerate() {
        let functions = unit.unit.reachable(name).functions;
        for (key, handed) in functions.iter().filter_map(|f| unit.probe.handed.get(f)).flatten() {
            let (given, calls) = values.entry(key).or_default();
            given.extend(&handed.values);
            calls[version] += handed.calls.len();
        }
        named.push(unit.unit.mentions(&functions));
    }
    for (key, (given, calls)) in &values {
        let everywhere = (0..2).all(|v| named[v].get(key.0.as_str()).copied().unwrap_or(0) == calls[v]);
        if given.len() > 1 || !everywhere {
            let value = given.first().and_then(|v| v.split(' ').next()).unwrap_or_default();
            return Some(format!(
                "{} gets {value} in one call and something else in another, and a check cannot tell the two apart: \
                 {value} has another value in a real build",
                key.0
            ));
        }
    }
    None
}

impl Probe {
    /// Why the function `name` of this unit cannot be compared.
    pub(crate) fn reason(&self, name: &str) -> Option<&String> {
        self.everything.as_ref().or_else(|| self.depends.get(name))
    }

    /// The names whose code outside the check is not what it is in `other`.
    pub(crate) fn hides_other_code<'a>(&'a self, other: &'a Probe) -> BTreeSet<&'a str> {
        let names = self.hidden.keys().chain(other.hidden.keys());
        names.filter(|name| self.hidden.get(*name) != other.hidden.get(*name)).map(String::as_str).collect()
    }

    /// Takes the folder of the checkout out of the hidden code, where
    /// `__FILE__` put it: it is another one for each revision.
    pub(crate) fn forget(&mut self, folder: &str) {
        for codes in self.hidden.values_mut() {
            *codes = codes.iter().map(|code| code.replace(folder, "")).collect();
        }
    }

    fn hide(&mut self, names: Option<&BTreeSet<String>>, code: &str) {
        let everything = BTreeSet::from([String::new()]);
        for name in names.unwrap_or(&everything) {
            self.hidden.entry(name.clone()).or_default().insert(code.to_string());
        }
    }

    /// The macro whose value the token at byte `at` of the unit is.
    pub(crate) fn value_at(&self, at: usize) -> Option<&'static str> {
        self.values.binary_search_by_key(&at, |(start, _)| *start).ok().map(|i| self.values[i].1)
    }
}

/// Whether two texts of one unit hold the same code, values aside.
pub fn same_code(checked: &str, other: &str) -> bool {
    pair_up(checked, 0, other, &mut Vec::new())
}

impl Probe {
    /// Compares `unit`, whose parse is `tree`, with `other`, its text under [`Values::Other`].
    /// `tested` names the macro when the preprocessor chose other code; it is
    /// asked only then.
    pub fn read(
        unit: &ParsedUnit,
        tree: &Tree,
        other: &str,
        tested: &mut dyn FnMut() -> Result<&'static str>,
    ) -> Result<Probe> {
        let src = unit.unit.text();
        let mut values = Vec::new();
        let same = pair_up(src, 0, other, &mut values);
        if same && values.is_empty() {
            return Ok(Probe::default());
        }
        let root = tree.root_node();
        let items: Vec<Node> = root.children(&mut root.walk()).collect();
        let mut reader = Reader::new(unit, src, items);
        if !same {
            let name = tested()?;
            values = reader.other_code(other, name)?;
        }
        reader.values(&values, other);
        let mut probe = reader.finish();
        probe.values = values.iter().map(|v| (v.start, v.name)).collect();
        probe.values.sort_unstable();
        Ok(probe)
    }

    /// Adds what the build's own flags change (see [`crate::asbuilt`]): each
    /// name in `marks` has another meaning in the build, for the reason beside
    /// it, and so has every function that uses it.
    pub(crate) fn mark(&mut self, unit: &ParsedUnit, tree: &Tree, marks: Vec<Mark>) {
        if marks.is_empty() {
            return;
        }
        let root = tree.root_node();
        let items: Vec<Node> = root.children(&mut root.walk()).collect();
        let mut reader = Reader::new(unit, unit.unit.text(), items);
        for Mark { names, how, value, code } in marks {
            if let Some(code) = code {
                self.hide(names.as_ref(), &code);
            }
            match names {
                Some(names) => reader.flawed.extend(names.into_iter().map(|n| (n, how, Cow::Owned(value.clone())))),
                None => reader.out.everything = Some(reason(how, &value, None)),
            }
        }
        let found = reader.finish();
        self.everything = self.everything.take().or(found.everything);
        for (name, why) in found.depends {
            self.depends.entry(name).or_insert(why);
        }
    }
}

/// Something in a unit that is not the same in the build.
#[derive(Debug, Clone)]
pub(crate) struct Mark {
    /// The names it gives a meaning to; `None` when it acts on everything.
    pub names: Option<BTreeSet<String>>,
    pub how: How,
    /// What it depends on, with the flag that decides it.
    pub value: String,
    /// The code itself, where the check does not read it.
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Word,
    Number,
    /// A string or a character constant, its prefix included.
    Text,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Token<'a> {
    pub start: usize,
    pub text: &'a str,
    pub kind: TokenKind,
}

/// The tokens of C text, white space left out. Every other byte is in some
/// token, so two texts with equal tokens are equal text. With `marks`, an `@`
/// is what [`Values::Other`] put there: `@1` is a token, a bare one is none.
pub(crate) struct Tokens<'a> {
    src: &'a str,
    pub at: usize,
    marks: bool,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        let bytes = self.src.as_bytes();
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
        let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
        while let Some(b) = bytes.get(self.at) {
            if !(b.is_ascii_whitespace() || self.marks && *b == b'@' && !digit(self.at + 1)) {
                break;
            }
            self.at += 1;
        }
        let start = self.at;
        let first = *bytes.get(start)?;
        let mut end = start + 1;
        let mut kind = TokenKind::Other;
        if first.is_ascii_digit() || first == b'.' && digit(end) {
            kind = TokenKind::Number;
            while end < bytes.len()
                && (word(bytes[end])
                    || bytes[end] == b'.'
                    // C23's digit separator: `1'000`.
                    || bytes[end] == b'\'' && bytes.get(end + 1).is_some_and(|b| word(*b))
                    || matches!(bytes[end], b'+' | b'-') && matches!(bytes[end - 1], b'e' | b'E' | b'p' | b'P'))
            {
                end += 1;
            }
        } else if word(first) {
            kind = TokenKind::Word;
            while end < bytes.len() && word(bytes[end]) {
                end += 1;
            }
        } else if self.marks && first == b'@' {
            end += 1;
        }
        let quote = if kind == TokenKind::Word { end } else { start };
        let prefix = matches!(&self.src[start..quote], "" | "L" | "u" | "U" | "u8" | "R" | "LR" | "uR" | "UR" | "u8R");
        if let Some(q @ (b'"' | b'\'')) = bytes.get(quote).copied().filter(|_| prefix) {
            kind = TokenKind::Text;
            end = quote + 1;
            let raw = self.src[start..quote].ends_with('R').then(|| raw_string_end(self.src, end)).flatten();
            while raw.is_none() && end < bytes.len() && bytes[end] != q {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            end = raw.unwrap_or(end + 1).min(bytes.len());
        }
        self.at = end;
        Some(Token { start, text: &self.src[start..end], kind })
    }
}

pub(crate) fn tokens(src: &str) -> Tokens<'_> {
    Tokens { src, at: 0, marks: false }
}

/// Where the raw string whose text starts at `at` ends: `R"x(a "b" c)x"`.
fn raw_string_end(src: &str, at: usize) -> Option<usize> {
    let (delimiter, rest) = src.get(at..)?.split_once('(')?;
    // The longest one C++ allows, which gcc keeps to.
    if delimiter.len() > 16 {
        return None;
    }
    let close = format!("){delimiter}\"");
    rest.find(&close).map(|found| at + delimiter.len() + 1 + found + close.len())
}

/// The tokens of a text with marks in it, which are left out.
pub(crate) fn tokens_with_marks(src: &str) -> Tokens<'_> {
    Tokens { src, at: 0, marks: true }
}

/// A place in the checked text whose value a real build does not share.
#[derive(Debug, Clone)]
struct Value<'a> {
    start: usize,
    end: usize,
    /// The macro it comes from.
    name: &'static str,
    kind: TokenKind,
    /// The same token in the other text.
    other: &'a str,
}

/// Walks both texts together and collects the values that differ. False when
/// anything else does. `at` is where `checked` starts in the unit.
fn pair_up<'a>(checked: &str, at: usize, other: &'a str, values: &mut Vec<Value<'a>>) -> bool {
    let mut others = Tokens { src: other, at: 0, marks: true };
    for a in tokens(checked) {
        let Some(b) = others.next() else { return false };
        if a.text == b.text {
            continue;
        }
        let Some(name) = value_name(a, b) else { return false };
        let start = at + a.start;
        values.push(Value { start, end: start + a.text.len(), name, kind: a.kind, other: b.text });
    }
    others.next().is_none()
}

/// The macro that gives `a` in a check and `b` with the other values.
fn value_name(a: Token, b: Token) -> Option<&'static str> {
    const LINE: &str = "__LINE__";
    if b.text.starts_with('@') {
        return TIME_MACROS.iter().find(|(_, checked, other)| a.text == *checked && b.text == *other).map(|m| m.0);
    }
    if a.kind != b.kind {
        return None;
    }
    match a.kind {
        TokenKind::Number => is_line(a.text, b.text).then_some(LINE),
        // A name made from the line: `tmp_0` and `tmp_12`.
        TokenKind::Word => {
            let shared = a.text.bytes().zip(b.text.bytes()).take_while(|(x, y)| x == y).count();
            let (a, b) = (a.text.get(shared..)?, b.text.get(shared..)?);
            is_line(a, b).then_some(LINE)
        }
        TokenKind::Text if a.text.ends_with('"') => {
            let made = |checked: &str, other: &str| a.text.contains(checked) && b.text.contains(other);
            if let Some(m) = TIME_MACROS.iter().find(|(_, checked, other)| made(checked.trim_matches('"'), other)) {
                return Some(m.0);
            }
            if b.text.contains("@(") && !a.text.contains("@(") {
                return Some(CTYPE);
            }
            let letters = |s: &str| s.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
            Some(if letters(a.text) == letters(b.text) { LINE } else { "__FILE__" })
        }
        _ => None,
    }
}

/// Whether `a` starts with the line number of a check and `b` with another,
/// the rest being the same (`0L` and `12L`).
fn is_line(a: &str, b: &str) -> bool {
    let rest = b.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.len() < b.len() && a.strip_prefix('0') == Some(rest)
}

/// How a function comes to depend on a value.
#[derive(Debug, Clone, Copy)]
pub(crate) enum How {
    Tested,
    Used,
}

fn reason(how: How, name: &str, through: Option<&str>) -> String {
    let what = match how {
        How::Tested => "which code is compiled",
        How::Used => "the behaviour",
    };
    let value = if name == CTYPE { "the text of a ctype.h macro" } else { name };
    let through = through.filter(|t| !value.contains(t)).map(|t| format!(" (through {t})")).unwrap_or_default();
    format!("{what} depends on {value}{through}, which is not the same in a check as in a real build")
}

/// A value on its way through the code.
#[derive(Debug, Clone)]
struct Carry {
    /// The variable or parameter that holds it; empty for the value itself.
    own: String,
    /// A string, or a pointer into one; a number otherwise.
    text: bool,
    /// A string from its start, so a pointer that is never null.
    whole: bool,
    /// It sits in a structure or an array, `own` or a compound literal.
    boxed: bool,
    /// The macro, and for a length what was measured.
    form: String,
}

struct Reader<'a, 't> {
    unit: &'a ParsedUnit,
    src: &'a str,
    /// Everything at file scope, in order.
    items: Vec<Node<'t>>,
    /// The item that defines each function.
    defined: HashMap<String, usize>,
    functions: HashMap<&'a str, &'a CFunction>,
    prototypes: HashMap<&'a str, &'a CFunction>,
    /// Answers already found, by function and name.
    carried: HashMap<(usize, String, [bool; 3]), bool>,
    only_called: HashMap<(usize, String), bool>,
    /// For each variadic function of the unit, whether it or one it reaches
    /// reads its own arguments.
    reads_variadic: HashMap<String, bool>,
    /// Names in declarations that [`Reader::is_relabelled`] distrusts.
    relabelled: Option<HashSet<String>>,
    steps: usize,
    depth: usize,
    /// File-scope variables that hold a value: the item, and the value.
    globals: Vec<(usize, Carry, &'static str)>,
    /// Items already marked for a value in them.
    marked: HashSet<usize>,
    /// Names whose meaning depends on a value, still to be followed.
    flawed: Vec<(String, How, Cow<'static, str>)>,
    out: Probe,
}

impl<'a, 't> Reader<'a, 't> {
    fn new(unit: &'a ParsedUnit, src: &'a str, items: Vec<Node<'t>>) -> Self {
        let mut defined = HashMap::new();
        for (i, item) in items.iter().enumerate().filter(|(_, n)| n.kind() == "function_definition") {
            if let Some(name) = function_name(*item, src.as_bytes()) {
                defined.insert(name, i);
            }
        }
        let by_name = |list: &'a [CFunction]| list.iter().map(|f| (f.name.as_str(), f)).collect();
        let (functions, prototypes) = (by_name(&unit.functions), by_name(&unit.prototypes));
        Reader {
            unit,
            src,
            items,
            defined,
            functions,
            prototypes,
            carried: HashMap::new(),
            only_called: HashMap::new(),
            reads_variadic: HashMap::new(),
            relabelled: None,
            steps: 0,
            depth: 0,
            globals: Vec::new(),
            marked: HashSet::new(),
            flawed: Vec::new(),
            out: Probe::default(),
        }
    }

    fn text(&self, node: Node) -> &'a str {
        &self.src[node.byte_range()]
    }

    /// Counts work; false once there has been too much of it.
    fn step(&mut self, n: u32) -> bool {
        self.steps = self.steps.saturating_add(n as usize);
        self.steps < MAX_STEPS
    }

    /// Pairs up the items of both texts where the texts as a whole do not
    /// pair up, marks the ones without a partner, and returns the values in
    /// the others.
    fn other_code<'o>(&mut self, other: &'o str, name: &'static str) -> Result<Vec<Value<'o>>> {
        // The parser reads the other text without its marks.
        let mut plain = String::with_capacity(other.len());
        for t in (Tokens { src: other, at: 0, marks: true }) {
            while plain.len() < t.start {
                let gap = other.as_bytes()[plain.len()];
                plain.push(if gap == b'\n' { '\n' } else { ' ' });
            }
            plain.push_str(if t.text.starts_with('@') { "\"\"" } else { t.text });
        }
        let tree = parse(&plain)?;
        let root = tree.root_node();
        let theirs: Vec<Node> = root.children(&mut root.walk()).collect();
        let text = |n: &Node| &other[n.byte_range()];

        let mut values = Vec::new();
        let pair = |ours: Node, theirs: &Node, values: &mut Vec<Value<'o>>| {
            let before = values.len();
            let same = pair_up(&self.src[ours.byte_range()], ours.start_byte(), text(theirs), values);
            if !same {
                values.truncate(before);
            }
            same
        };
        let (mut from, mut to) = (0, self.items.len());
        let mut their_to = theirs.len();
        while from < to.min(their_to) && pair(self.items[from], &theirs[from], &mut values) {
            from += 1;
        }
        while to > from && their_to > from && pair(self.items[to - 1], &theirs[their_to - 1], &mut values) {
            to -= 1;
            their_to -= 1;
        }
        let squeezed = |s: &str| tokens(s).map(|t| t.text).collect::<Vec<_>>().join(" ");
        let mut functions: BTreeMap<String, usize> = BTreeMap::new();
        let mut rest: BTreeMap<String, usize> = BTreeMap::new();
        for (i, item) in theirs.iter().enumerate().take(their_to).skip(from) {
            match function_name(*item, plain.as_bytes()).filter(|_| item.kind() == "function_definition") {
                Some(name) => functions.insert(name, i),
                None => rest.insert(squeezed(text(item)), i),
            };
        }
        let mut alone = Vec::new();
        for i in from..to {
            let item = self.items[i];
            let partner =
                match function_name(item, self.src.as_bytes()).filter(|_| item.kind() == "function_definition") {
                    Some(name) => functions.remove(&name).filter(|k| {
                        let same = pair(item, &theirs[*k], &mut values);
                        if !same {
                            self.out.hide(Some(&BTreeSet::from([name])), &squeezed(text(&theirs[*k])));
                        }
                        same
                    }),
                    None => rest.remove(&squeezed(self.text(item))),
                };
            if partner.is_none() {
                alone.push(item);
            }
        }
        for item in alone {
            self.flaw(item, self.src, How::Tested, name);
            self.out.hide(declared(item, self.src).as_ref(), &squeezed(self.text(item)));
        }
        for i in functions.into_values().chain(rest.into_values()) {
            self.flaw(theirs[i], &plain, How::Tested, name);
            self.out.hide(declared(theirs[i], &plain).as_ref(), &squeezed(text(&theirs[i])));
        }
        Ok(values)
    }

    /// Marks what `item` (of the text `src`) declares.
    fn flaw(&mut self, item: Node, src: &str, how: How, name: &'static str) {
        // A pragma inside a function can act on what follows it too.
        let directive = matches!(how, How::Tested) && tokens(&src[item.byte_range()]).any(|t| t.text == "#");
        match declared(item, src).filter(|_| !directive) {
            Some(names) => self.flawed.extend(names.into_iter().map(|n| (n, how, name.into()))),
            None => self.out.everything = Some(reason(how, name, None)),
        }
    }

    /// Follows each value to where it goes.
    fn values(&mut self, values: &[Value], other: &str) {
        let mut made: BTreeMap<usize, Vec<&Value>> = BTreeMap::new();
        for v in values {
            let i = self.items.partition_point(|n| n.end_byte() <= v.start);
            let Some(item) = self.items.get(i).copied().filter(|n| n.start_byte() <= v.start) else {
                self.out.everything = Some(reason(How::Used, v.name, None));
                continue;
            };
            if self.marked.contains(&i) {
                continue;
            }
            if v.kind == TokenKind::Word {
                made.entry(i).or_default().push(v);
                continue;
            }
            if tokens(self.text(item)).next().is_some_and(|t| STATIC_ASSERTS.contains(&t.text)) {
                continue;
            }
            let text = v.kind == TokenKind::Text || v.name != "__LINE__";
            let carry = Carry { own: String::new(), text, whole: text, boxed: false, form: v.name.to_string() };
            if !self.passes(i, v.start, v.end, &carry, v.name) {
                self.marked.insert(i);
                let in_directive = |path: Vec<Node>| path.iter().any(|n| n.kind().starts_with("preproc"));
                if self.path(i, v.start, v.end).is_some_and(in_directive) {
                    self.out.everything = Some(reason(How::Used, v.name, None));
                }
                self.flaw(item, self.src, How::Used, v.name);
            }
        }
        if made.is_empty() {
            return;
        }
        // Names written out in the other text that a made name now equals.
        let mut written: HashMap<&str, usize> = made.values().flatten().map(|v| (v.other, 0)).collect();
        for t in tokens(other) {
            if let Some(n) = written.get_mut(t.text) {
                *n += 1;
            }
        }
        for v in made.values().flatten() {
            *written.entry(v.other).or_default() -= 1;
        }
        for (i, made) in made {
            if made.iter().any(|v| written[v.other] != 0) || !self.only_renames(i, &made) {
                self.flaw(self.items[i], self.src, How::Used, "__LINE__");
                let names: BTreeSet<&str> = made.iter().map(|v| &self.src[v.start..v.end]).collect();
                self.flawed.extend(names.into_iter().map(|n| (n.to_string(), How::Used, "__LINE__".into())));
            }
        }
    }

    /// Whether the names a macro made from `__LINE__` in one item are only
    /// that item's own names, so that in a real build each still means the
    /// same variable. In a check they all end in 0, so one name can stand for
    /// several: each then needs a stretch of the code to itself that starts
    /// with its declaration.
    fn only_renames(&mut self, item: usize, made: &[&Value]) -> bool {
        if self.items[item].kind() != "function_definition" {
            // At file scope nothing else may use the name.
            return self.items[item].kind() != "ERROR";
        }
        // By name in a check, then by name in a real build: where it is
        // written, and whether it is declared there.
        type Stretches<'v> = BTreeMap<&'v str, Vec<(usize, bool)>>;
        let mut groups: BTreeMap<&str, Stretches> = BTreeMap::new();
        for v in made {
            let Some(path) = self.path(item, v.start, v.end) else { return false };
            let parent = path[path.len().saturating_sub(2)];
            let outside = path.iter().any(|n| n.kind() == "declaration" && self.is_extern(*n))
                || matches!(parent.kind(), "function_declarator" | "call_expression" | "field_expression");
            if outside {
                return false;
            }
            let declares = self.declares(&path)
                || matches!(parent.kind(), "labeled_statement" | "struct_specifier" | "enumerator");
            let name = &self.src[v.start..v.end];
            groups.entry(name).or_default().entry(v.other).or_default().push((v.start, declares));
        }
        let mut count: HashMap<&str, usize> = HashMap::new();
        for t in tokens(self.text(self.items[item])).filter(|t| t.kind == TokenKind::Word) {
            *count.entry(t.text).or_default() += 1;
        }
        let mut seen = HashSet::new();
        groups.iter().all(|(name, by_other)| {
            let uses: usize = by_other.values().map(Vec::len).sum();
            let mut stretches: Vec<&Vec<(usize, bool)>> = by_other.values().collect();
            stretches.sort_by_key(|s| s[0].0);
            let apart = stretches.windows(2).all(|w| w[0][w[0].len() - 1].0 < w[1][0].0);
            let declared = match stretches.as_slice() {
                [one] => one.iter().any(|(_, declares)| *declares),
                many => many.iter().all(|s| s[0].1),
            };
            count.get(name) == Some(&uses) && apart && declared && by_other.keys().all(|o| seen.insert(*o))
        })
    }

    /// The nodes from `item` down to the one that is exactly
    /// `start..end`.
    fn path(&mut self, item: usize, start: usize, end: usize) -> Option<Vec<Node<'t>>> {
        let mut cursor = self.items[item].walk();
        let mut path = vec![cursor.node()];
        while cursor.node().byte_range() != (start..end) {
            if !self.step(cursor.node().child_count() + 1) || cursor.goto_first_child_for_byte(start).is_none() {
                return None;
            }
            path.push(cursor.node());
        }
        Some(path)
    }

    fn is_extern(&self, declaration: Node) -> bool {
        let mut cursor = declaration.walk();
        let found = declaration
            .children(&mut cursor)
            .any(|c| c.kind() == "storage_class_specifier" && self.text(c) == "extern");
        found
    }

    /// Whether the name at the end of `path` is being declared there.
    fn declares(&self, path: &[Node]) -> bool {
        for pair in path.windows(2).rev() {
            let (parent, child) = (pair[0], pair[1]);
            match parent.kind() {
                "pointer_declarator"
                | "array_declarator"
                | "init_declarator"
                | "declaration"
                | "type_definition"
                | "parameter_declaration"
                    if is_field(parent, "declarator", child) =>
                {
                    if !parent.kind().ends_with("_declarator") || parent.kind() == "init_declarator" {
                        return true;
                    }
                }
                "parenthesized_declarator" => {}
                _ => return false,
            }
        }
        false
    }

    /// Whether everything in `parent` but `child` is a constant or `own`.
    fn constant_beside(&mut self, parent: Node<'t>, child: Node<'t>, own: &str) -> bool {
        let mut cursor = parent.walk();
        let mut stack: Vec<Node> = parent.named_children(&mut cursor).filter(|c| c.id() != child.id()).collect();
        if !self.step(parent.child_count()) {
            return false;
        }
        while let Some(n) = stack.pop() {
            if !self.step(n.child_count() + 1) {
                return false;
            }
            match n.kind() {
                "number_literal" | "char_literal" | "string_literal" | "type_descriptor" | "comment" | "null" => {
                    continue
                }
                "identifier" if !own.is_empty() && self.text(n) == own => continue,
                "binary_expression" if !self.plain_operator(n) => return false,
                "pointer_expression" if self.operator(n) != "&" => return false,
                "call_expression" => {
                    match self.text_function(n).then(|| n.child_by_field_name("arguments")).flatten() {
                        Some(arguments) => {
                            stack.push(arguments);
                            continue;
                        }
                        None => return false,
                    }
                }
                "parenthesized_expression"
                | "cast_expression"
                | "concatenated_string"
                | "conditional_expression"
                | "binary_expression"
                | "unary_expression"
                | "sizeof_expression"
                | "subscript_expression"
                | "pointer_expression"
                | "argument_list" => {}
                _ => return false,
            }
            let mut cursor = n.walk();
            stack.extend(n.named_children(&mut cursor));
        }
        true
    }

    fn operator(&self, node: Node) -> &'a str {
        node.child_by_field_name("operator").map_or("", |o| self.text(o))
    }

    /// An operator that cannot fail, whatever the value.
    fn plain_operator(&self, node: Node) -> bool {
        matches!(self.operator(node), "+" | "-" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||")
    }

    /// Whether `call` calls one of [`TEXT_FUNCTIONS`], and the C library's.
    fn text_function(&self, call: Node) -> bool {
        let callee = call.child_by_field_name("function").filter(|f| f.kind() == "identifier");
        callee.map(|f| self.text(f)).is_some_and(|f| {
            TEXT_FUNCTIONS.contains(&f.trim_start_matches("__builtin_")) && !self.defined.contains_key(f)
        })
    }

    /// Whether `parent` only asks if the pointer `child` is null.
    fn asks_for_null(&self, parent: Node, child: Node) -> bool {
        match parent.kind() {
            "if_statement" | "conditional_expression" => is_field(parent, "condition", child),
            "unary_expression" => self.operator(parent) == "!",
            "binary_expression" => match self.operator(parent) {
                "&&" | "||" => true,
                "==" | "!=" => {
                    let side = if is_field(parent, "left", child) { "right" } else { "left" };
                    parent.child_by_field_name(side).is_some_and(|other| {
                        let words: String = tokens(self.text(other)).map(|t| t.text).collect();
                        matches!(words.replace(['(', ')'], "").as_str(), "0" | "void*0")
                    })
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether `call` is a cast to a number type written `(type)(value)`, or
    /// several (`(type)(type)(value)`). A variable of the function with the
    /// type's name would make it a call.
    fn is_cast(&mut self, item: usize, call: Node<'t>) -> bool {
        let names = cast_names(call, self.src);
        self.items[item].kind() == "function_definition"
            && !names.is_empty()
            && names.into_iter().all(|name| {
                matches!(self.unit.types.classify(name), Kind::Int { .. } | Kind::Float { .. })
                    && self.is_only_called(item, name)
            })
    }

    /// Whether the value (or the name that carries it) at `start..end` is
    /// only handed on from there.
    fn passes(&mut self, item: usize, start: usize, end: usize, v: &Carry, name: &'static str) -> bool {
        let Some(path) = self.path(item, start, end) else { return false };
        let mut i = path.len() - 1;
        // A length was taken; a part or one of several was chosen.
        let (mut measured, mut picked) = (false, false);
        let text = v.text && !v.boxed;
        while i > 0
            && (matches!(path[i - 1].kind(), "parenthesized_expression" | "concatenated_string")
                || path[i - 1].kind() == "cast_expression" && is_field(path[i - 1], "value", path[i]))
        {
            i -= 1;
        }
        if i > 0 && v.whole && self.asks_for_null(path[i - 1], path[i]) {
            return true;
        }
        let start = i;
        while i > 0 {
            let (parent, child) = (path[i - 1], path[i]);
            let on = match parent.kind() {
                "parenthesized_expression" | "concatenated_string" => true,
                "cast_expression" => is_field(parent, "value", child),
                // The size of a number is the same for every number.
                "sizeof_expression" if !v.text => return true,
                "sizeof_expression" => {
                    measured = true;
                    !v.boxed
                }
                "pointer_expression" => v.text && self.operator(parent) == "&",
                "binary_expression" if text && self.plain_operator(parent) => {
                    picked |= !matches!(self.operator(parent), "+" | "-");
                    self.constant_beside(parent, child, &v.own)
                }
                // What the value does not choose between may be anything.
                "conditional_expression" if text => {
                    picked = true;
                    !is_field(parent, "condition", child) || self.constant_beside(parent, child, &v.own)
                }
                "subscript_expression" if text => {
                    picked = true;
                    is_field(parent, "argument", child) && self.constant_beside(parent, child, &v.own)
                }
                // `(line_t)(__LINE__)`: the parser takes the cast for a call.
                "argument_list" if i > 1 && self.is_cast(item, path[i - 2]) => {
                    i -= 1;
                    parent.named_child_count() == 1
                }
                "argument_list" if text && !measured && i > 1 && self.text_function(path[i - 2]) => {
                    let name = path[i - 2].child_by_field_name("function").map_or("", |f| self.text(f));
                    let on = self.is_only_called(item, name) && self.constant_beside(parent, child, &v.own);
                    if on {
                        measured = name.ends_with("strlen");
                        i -= 1;
                    }
                    on
                }
                _ => false,
            };
            if !on {
                break;
            }
            i -= 1;
        }
        let top = path[i];
        let whole = v.whole && i == start;
        let mut boxed = v.boxed;
        while i > 0
            && (path[i - 1].kind() == "initializer_list"
                || path[i - 1].kind() == "initializer_pair" && is_field(path[i - 1], "value", path[i]))
        {
            i -= 1;
            boxed = true;
        }
        if i > 0 && path[i - 1].kind() == "compound_literal_expression" {
            i -= 1;
            while i > 0 && matches!(path[i - 1].kind(), "pointer_expression" | "parenthesized_expression") {
                if path[i - 1].kind() == "pointer_expression" && self.operator(path[i - 1]) != "&" {
                    return false;
                }
                i -= 1;
            }
        }
        if i == 0 {
            return false;
        }
        // What the check compares must be the value itself, or a length.
        let number = !boxed && !picked && (!v.text || measured && v.own.is_empty());
        let form = if v.text && number {
            let words: Vec<&str> = tokens(self.text(top)).map(|t| t.text).collect();
            format!("{} {}", v.form, words.join(" "))
        } else {
            v.form.clone()
        };
        let parent = path[i - 1];
        match parent.kind() {
            "expression_statement" => true,
            "init_declarator" if i > 1 && is_field(parent, "value", path[i]) && !self.is_extern(path[i - 2]) => {
                let Some(declarator) = parent.child_by_field_name("declarator") else { return false };
                let pointer = matches!(declarator.kind(), "pointer_declarator" | "array_declarator");
                let Some(own) = declared_name(declarator, self.src) else { return false };
                if !boxed && !number && (!pointer || measured) {
                    return false;
                }
                let carry = Carry { own, text: boxed || pointer && v.text, whole: whole && !boxed, boxed, form };
                if path[0].kind() == "function_definition" {
                    return self.carries(item, &carry, name);
                }
                self.globals.push((item, carry, name));
                true
            }
            "argument_list" if i > 1 && path[i - 2].kind() == "call_expression" => {
                let mut cursor = parent.walk();
                if !self.step(parent.child_count()) {
                    return false;
                }
                let position = parent
                    .named_children(&mut cursor)
                    .filter(|c| c.kind() != "comment")
                    .position(|c| c.id() == path[i].id());
                let Some(position) = position else { return false };
                let carry = Carry {
                    own: String::new(),
                    text: boxed || v.text && !measured,
                    whole: whole && !boxed,
                    boxed,
                    form,
                };
                self.argument(item, path[i - 2], position, &carry, number, name)
            }
            _ => false,
        }
    }

    /// Whether argument `position` of `call` may be the value `v`; `number`
    /// says that it may be one the check compares.
    fn argument(
        &mut self,
        item: usize,
        call: Node<'t>,
        position: usize,
        v: &Carry,
        number: bool,
        name: &'static str,
    ) -> bool {
        let Some(callee) = call.child_by_field_name("function").filter(|f| f.kind() == "identifier") else {
            return false;
        };
        let callee = self.text(callee);
        if STATIC_ASSERTS.contains(&callee) || callee == stubs::ASSERT_FAIL {
            return true;
        }
        let Some(caller) = function_name(self.items[item], self.src.as_bytes()) else { return false };
        // A variable of the same name would be called instead.
        if !self.is_only_called(item, callee) {
            return false;
        }
        let inside = self.defined.get(callee).copied();
        let function = match inside {
            Some(_) => self.functions.get(callee).copied(),
            None => {
                let one = BTreeSet::from([callee.to_string()]);
                let outside = !stubs::outside_functions(&one, &one).is_empty() && !self.is_relabelled(callee);
                self.prototypes.get(callee).copied().filter(|_| outside)
            }
        };
        let Some(function) = function else { return false };
        let Some(param) = function.params.get(position).filter(|p| p.type_text != "...") else {
            // Behind `...` nothing is compared, and code of the unit reads it
            // only with va_arg.
            let variadic = function.params.last().is_some_and(|p| p.type_text == "...");
            if inside.is_none() || !variadic {
                return variadic;
            }
            let unit = &self.unit.unit;
            let reads = || unit.names_used(callee).contains("__builtin_va_arg");
            return !*self.reads_variadic.entry(callee.to_string()).or_insert_with(reads);
        };
        let compared = matches!(self.unit.types.classify(&param.type_text), Kind::Int { .. } | Kind::Float { .. });
        if compared {
            if !number {
                return false;
            }
            let handed = self.out.handed.entry(caller).or_default().entry((callee.to_string(), position)).or_default();
            handed.values.insert(v.form.clone());
            handed.calls.insert(call.start_byte());
        }
        match inside {
            None => true,
            Some(_) if v.boxed || !compared && !param.type_text.contains('*') => false,
            Some(_) if param.name.is_empty() => true,
            Some(inside) => {
                let carry = Carry { own: param.name.clone(), text: v.text && !compared, ..v.clone() };
                self.carries(inside, &carry, name)
            }
        }
    }

    /// Whether a declaration gives `callee` the linker name of a function of
    /// this unit (`void log_line(int) __asm__("look")`), or one written with
    /// escapes. The C library's headers do it with names of its own.
    fn is_relabelled(&mut self, callee: &str) -> bool {
        if self.relabelled.is_none() {
            let mut found = HashSet::new();
            for item in self.items.iter().filter(|n| n.kind() != "function_definition") {
                let text = &self.src[item.byte_range()];
                if !text.contains("asm") {
                    continue;
                }
                let label: String = tokens(text)
                    .skip_while(|t| !matches!(t.text, "asm" | "__asm" | "__asm__"))
                    .filter(|t| t.kind == TokenKind::Text)
                    .map(|t| t.text.trim_matches('"'))
                    .collect();
                if label.contains('\\') || self.defined.contains_key(&label) {
                    found.extend(words(*item, self.src));
                }
            }
            self.relabelled = Some(found);
        }
        self.relabelled.as_ref().is_some_and(|names| names.contains(callee))
    }

    /// Whether every use of the variable or parameter `v.own` in the function
    /// `item` only hands it on.
    fn carries(&mut self, item: usize, v: &Carry, name: &'static str) -> bool {
        let key = (item, v.own.clone(), [v.text, v.whole, v.boxed]);
        if let Some(known) = self.carried.get(&key) {
            return *known;
        }
        if self.depth >= MAX_DEPTH {
            return false;
        }
        self.depth += 1;
        // A function that hands it to itself adds no other use.
        self.carried.insert(key.clone(), true);
        let mut uses = Vec::new();
        let complete = self.walk(self.items[item], &mut |n| {
            if n.kind() == "identifier" {
                uses.push(n.byte_range());
            }
        });
        uses.retain(|r| self.src[r.clone()] == v.own);
        let ok = complete
            && uses.into_iter().all(|r| {
                self.path(item, r.start, r.end).is_some_and(|path| self.declares(&path))
                    || self.passes(item, r.start, r.end, v, name)
            });
        self.depth -= 1;
        self.carried.insert(key, ok);
        ok
    }

    /// Whether the function `item` does nothing with `callee` but call it.
    fn is_only_called(&mut self, item: usize, callee: &str) -> bool {
        let key = (item, callee.to_string());
        if let Some(known) = self.only_called.get(&key) {
            return *known;
        }
        let src = self.src;
        let (mut named, mut called) = (0usize, 0usize);
        let complete = self.walk(self.items[item], &mut |n| match n.kind() {
            "identifier" if &src[n.byte_range()] == callee => named += 1,
            "call_expression" => {
                let function = n.child_by_field_name("function").filter(|f| f.kind() == "identifier");
                let name = function.map(|f| &src[f.byte_range()]).or_else(|| cast_names(n, src).first().copied());
                called += usize::from(name == Some(callee));
            }
            _ => {}
        });
        // The definition of a function that calls itself names it once more.
        let own = function_name(self.items[item], src.as_bytes()).is_some_and(|f| f == callee);
        let ok = complete && named == called + usize::from(own);
        self.only_called.insert(key, ok);
        ok
    }

    /// Visits every node under `top`; false when that is too much work.
    fn walk(&mut self, top: Node<'t>, visit: &mut dyn FnMut(Node<'t>)) -> bool {
        each_node(top, &mut |n| {
            visit(n);
            self.steps = self.steps.saturating_add(1);
            self.steps < MAX_STEPS
        })
    }

    /// Follows what was marked to every function that uses it.
    fn finish(mut self) -> Probe {
        if self.flawed.is_empty() && self.globals.is_empty() {
            return self.out;
        }
        let mut users: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, item) in self.items.iter().enumerate() {
            let text = &self.src[item.byte_range()];
            for t in tokens(text).filter(|t| t.kind == TokenKind::Word) {
                let list = users.entry(t.text).or_default();
                if list.last() != Some(&i) {
                    list.push(i);
                }
            }
        }
        for (holder, carry, name) in std::mem::take(&mut self.globals) {
            for &i in users.get(carry.own.as_str()).into_iter().flatten().filter(|i| **i != holder) {
                let item = self.items[i];
                let ok = if item.kind() == "function_definition" {
                    self.carries(i, &carry, name)
                } else {
                    // Another declaration of the same variable.
                    declared(item, self.src).is_some_and(|names| names.iter().all(|n| *n == carry.own))
                };
                if !ok {
                    self.flaw(item, self.src, How::Used, name);
                }
            }
        }
        let mut seen: HashSet<String> = HashSet::new();
        // The items whose names are all in the queue: to read one again for
        // each of its names takes the square of their number.
        let mut spread: HashSet<usize> = HashSet::new();
        // (name, how, macro, the first name it was reached through)
        let mut queue: VecDeque<(String, How, Cow<'static, str>, Option<String>)> =
            self.flawed.iter().map(|(n, how, name)| (n.clone(), *how, name.clone(), None)).collect();
        while let Some((flawed, how, name, through)) = queue.pop_front() {
            if !seen.insert(flawed.clone()) {
                continue;
            }
            if self.defined.contains_key(&flawed) {
                self.out.depends.insert(flawed.clone(), reason(how, &name, through.as_deref()));
            }
            let through = through.unwrap_or_else(|| flawed.clone());
            for &i in users.get(flawed.as_str()).into_iter().flatten() {
                if spread.contains(&i) {
                    continue;
                }
                match declared(self.items[i], self.src) {
                    Some(names) => {
                        spread.insert(i);
                        queue.extend(names.into_iter().map(|n| (n, how, name.clone(), Some(through.clone()))));
                    }
                    None => self.out.everything = Some(reason(how, &name, Some(&through))),
                }
            }
        }
        self.out
    }
}

/// The names in front of the last parentheses of `(name)(...)`, or of
/// `(name)(name)(...)`, which the parser takes for a call of a call; the last
/// name first. Empty for any other call.
fn cast_names<'a>(mut call: Node, src: &'a str) -> Vec<&'a str> {
    let mut names = Vec::new();
    // Real code has two in a row at most.
    while names.len() < 8 {
        let Some(function) = call.child_by_field_name("function") else { break };
        let (holder, last) = match function.kind() {
            "parenthesized_expression" => (Some(function), true),
            "call_expression" => (function.child_by_field_name("arguments"), false),
            _ => break,
        };
        let Some(name) = holder.filter(|h| h.named_child_count() == 1).and_then(|h| h.named_child(0)) else { break };
        if name.kind() != "identifier" {
            break;
        }
        names.push(&src[name.byte_range()]);
        if last {
            return names;
        }
        call = function;
    }
    Vec::new()
}

fn is_field(parent: Node, field: &str, child: Node) -> bool {
    let mut cursor = parent.walk();
    let found = parent.children_by_field_name(field, &mut cursor).any(|c| c.id() == child.id());
    found
}

/// Visits `top` and every node under it, until `visit` says stop.
pub(crate) fn each_node<'t>(top: Node<'t>, visit: &mut dyn FnMut(Node<'t>) -> bool) -> bool {
    let mut cursor = top.walk();
    loop {
        if !visit(cursor.node()) {
            return false;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
        }
    }
}

/// The name in a declarator: the first one, its array sizes and parameters
/// coming after it.
fn declared_name(declarator: Node, src: &str) -> Option<String> {
    let mut name = None;
    each_node(declarator, &mut |n| {
        if matches!(n.kind(), "identifier" | "type_identifier") {
            name = Some(src[n.byte_range()].to_string());
        }
        name.is_none()
    });
    name
}

/// The names a file-scope item gives a meaning to, structure tags and
/// enumerators included. `None` for a directive, which can act on everything.
pub(crate) fn declared(item: Node, src: &str) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    match item.kind() {
        "function_definition" => match function_name(item, src.as_bytes()) {
            Some(name) => {
                return Some(BTreeSet::from([name]));
            }
            None => names.extend(words(item, src)),
        },
        "declaration" | "type_definition" | "struct_specifier" | "union_specifier" | "enum_specifier" => {
            let mut cursor = item.walk();
            for d in item.children_by_field_name("declarator", &mut cursor) {
                names.extend(declared_name(d, src));
            }
            names.extend(declarators(&src[item.byte_range()]));
            each_node(item, &mut |n| {
                let named = match n.kind() {
                    "struct_specifier" | "union_specifier" | "enum_specifier" => {
                        n.child_by_field_name("body").is_some()
                    }
                    kind => kind == "enumerator",
                };
                if let Some(name) = n.child_by_field_name("name").filter(|_| named) {
                    names.insert(src[name.byte_range()].to_string());
                }
                true
            });
        }
        kind if kind.starts_with("preproc") => return None,
        // Not understood: every name in it.
        _ => names.extend(words(item, src)),
    }
    Some(names)
}

/// The words outside every bracket that end a declarator. The parser takes the
/// `M` of `typedef __typeof__(((M *)0)->m) D;` for the name.
fn declarators(text: &str) -> BTreeSet<String> {
    const ASIDE: &[&str] = &["__attribute__", "__attribute", "__asm__", "__asm", "asm", "_Alignas", "_Atomic"];
    let mut names = BTreeSet::new();
    let (mut depth, mut before) = (0usize, None);
    for t in tokens(text) {
        if depth == 0 && (matches!(t.text, ";" | "," | "=" | "[" | "(") || ASIDE.contains(&t.text)) {
            names.extend(before.filter(|w: &&str| !w.contains("typeof") && !ASIDE.contains(w)).map(String::from));
        }
        match t.text {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
        before = (depth == 0 && t.kind == TokenKind::Word).then_some(t.text);
    }
    names
}

pub(crate) fn words(item: Node, src: &str) -> Vec<String> {
    let text = &src[item.byte_range()];
    tokens(text).filter(|t| t.kind == TokenKind::Word).map(|t| t.text.to_string()).collect()
}
