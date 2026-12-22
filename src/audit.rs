//! Reading the program CBMC will check, and refusing one that holds what the
//! code under check should not have put there.
//!
//! The check links both versions of the code with the harness. Text rules
//! alone cannot tell what comes out: an assembler label gives a function
//! another name, an alias sends the harness's own call elsewhere, and a
//! string escape hides both. So after linking, `goto-instrument
//! --show-goto-functions --json-ui` lists the program as CBMC sees it,
//! [`read`] takes from it what the rules need, and [`objection`] says what is
//! wrong with it. [`source_objection`] and [`weak_objection`] hold the rules
//! about the code's text, for what leaves no trace in the linked program.
//!
//! An objection makes the function's outcome `unknown`. Nothing here can turn
//! a result into `same`.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, bail, Context, Result};

use crate::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};

/// One function of the linked program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub has_body: bool,
    /// The statements the rules are about, in the order they stand.
    pub statements: Vec<Statement>,
    /// Functions it calls by name.
    pub calls: BTreeSet<String>,
    /// Functions it names as a value: a callback, an entry of a table.
    pub takes: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Statement {
    /// CBMC drops every path on which the condition is false.
    Assume,
    /// CBMC leaves assembly out. A `barrier` is an empty template without
    /// outputs: it only stops the compiler from reordering, so leaving it
    /// out changes nothing.
    Assembly { barrier: bool },
    /// A call through a pointer: it can reach any function used as a value.
    PointerCall,
}

/// What the check itself put into the program.
#[derive(Debug, Clone)]
pub struct Known {
    /// The tag in the names of the harness and of both versions.
    pub tag: Tag,
    /// The compared function, by its name in the source.
    pub target: String,
    /// Outside functions the check generated stand-ins for. These keep their
    /// own names.
    pub stand_ins: BTreeSet<String>,
    /// Library functions the harness and the stand-ins call.
    pub harness_calls: BTreeSet<String>,
}

/// The two functions with a body that goto-cc writes itself.
const GENERATED: &[&str] = &["__CPROVER__start", "__CPROVER_initialize"];

/// Where CBMC starts, by its untagged name.
const ENTRY: &str = "shipm_harness";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Version {
    Old,
    New,
}

impl Version {
    fn word(self) -> &'static str {
        match self {
            Version::Old => "old",
            Version::New => "new",
        }
    }

    fn other(self) -> Version {
        match self {
            Version::Old => Version::New,
            Version::New => Version::Old,
        }
    }
}

/// How the check named things, with its tag applied.
struct Names {
    old: String,
    new: String,
    harness: String,
}

impl Names {
    fn suffix(&self, version: Version) -> &str {
        match version {
            Version::Old => &self.old,
            Version::New => &self.new,
        }
    }

    /// The version a function belongs to and its name in the source.
    fn version<'a>(&self, name: &'a str) -> Option<(Version, &'a str)> {
        [Version::Old, Version::New].into_iter().find_map(|v| Some((v, name.strip_suffix(self.suffix(v))?)))
    }

    /// A function's name as the source has it.
    fn source<'a>(&self, name: &'a str) -> &'a str {
        self.version(name).map_or(name, |(_, source)| source)
    }
}

/// Why the outcome of checking this program would mean nothing, or `None`.
pub fn objection(program: &[Function], known: &Known) -> Option<String> {
    let names = Names {
        old: known.tag.apply(OLD_SUFFIX),
        new: known.tag.apply(NEW_SUFFIX),
        harness: known.tag.apply("shipm_"),
    };
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    let entry = known.tag.apply(ENTRY);
    if !by_name.contains_key(entry.as_str()) {
        return Some("the linked program does not hold the harness".into());
    }

    for f in by_name.values() {
        let ours = f.name.starts_with(&names.harness) || known.stand_ins.contains(&f.name);
        if ours {
            // The harness compares with `memcmp`. An alias or a label on a
            // declaration of it binds that call to another function.
            if let Some(callee) = f.calls.iter().chain(&f.takes).find(|c| !harness_may_call(c, known, &names)) {
                return Some(format!(
                    "the code redirects a call the harness makes to {}, so the comparison cannot be trusted",
                    shown(names.source(callee))
                ));
            }
        } else if let Some((version, source)) = names.version(&f.name) {
            if f.statements.contains(&Statement::Assume) {
                return Some(format!(
                    "{} contains an assumption in the {} version, which hides paths from the model checker",
                    shown(source),
                    version.word()
                ));
            }
        } else if !GENERATED.contains(&f.name.as_str()) {
            return Some(format!(
                "the code defines a function that links as {}, a name shipm did not give it, so calls meant for \
                 other code could reach it",
                shown(&f.name)
            ));
        }
    }

    let reached = reached(&by_name, &entry);
    for f in reached.iter().filter_map(|name| by_name.get(name)) {
        let Some((version, source)) = names.version(&f.name) else { continue };
        if f.statements.contains(&Statement::Assembly { barrier: false }) {
            return Some(format!(
                "{} contains inline assembly in the {} version, which the model checker leaves out",
                shown(source),
                version.word()
            ));
        }
        let other = version.other();
        let moved = |name: &&String| by_name.contains_key(format!("{name}{}", names.suffix(other)).as_str());
        if let Some(callee) = f.calls.iter().chain(&f.takes).find(moved) {
            return Some(format!(
                "{} is defined in this file in the {} version only, and the {} version uses one from outside it",
                shown(callee),
                other.word(),
                version.word()
            ));
        }
    }
    None
}

fn harness_may_call(callee: &str, known: &Known, names: &Names) -> bool {
    callee.starts_with(&names.harness)
        || callee.starts_with("__CPROVER_")
        || known.harness_calls.contains(callee)
        || names.version(callee).is_some_and(|(_, source)| source == known.target)
}

/// Every function with a body that can run once CBMC starts at `entry`:
/// those named on the way as a call or a value, and the constructors, which
/// run before it.
fn reached<'a>(by_name: &BTreeMap<&'a str, &'a Function>, entry: &str) -> BTreeSet<&'a str> {
    let initialize = by_name.get("__CPROVER_initialize");
    let mut queue: Vec<&str> = by_name.get(entry).map(|f| f.name.as_str()).into_iter().collect();
    queue.extend(initialize.iter().flat_map(|f| &f.calls).map(String::as_str));
    let mut reached = BTreeSet::new();
    let mut through_pointers = false;
    while let Some(name) = queue.pop() {
        let Some((name, f)) = by_name.get_key_value(name) else { continue };
        if !reached.insert(*name) {
            continue;
        }
        queue.extend(f.calls.iter().chain(&f.takes).map(String::as_str));
        if f.statements.contains(&Statement::PointerCall) && !through_pointers {
            through_pointers = true;
            match initialize {
                // Tables of functions are filled in __CPROVER_initialize.
                Some(_) => queue.extend(by_name.values().flat_map(|f| &f.takes).map(String::as_str)),
                // Without it (goto-cc writes it only for a program with an
                // entry point) a table's contents are not listed.
                None => queue.extend(by_name.keys()),
            }
        }
    }
    reached
}

/// A name out of the program as a reason may show it. A label can hold any
/// text; a function's name in C cannot.
fn shown(name: &str) -> String {
    const LONGEST: usize = 80;
    let plain = |c: char| if c.is_alphanumeric() || c == '_' || c == '$' { c } else { '?' };
    let mut out: String = name.chars().take(LONGEST).map(plain).collect();
    if name.chars().nth(LONGEST).is_some() {
        out.push_str("...");
    }
    out
}

/// Reads what `goto-instrument --show-goto-functions --json-ui` prints.
/// Anything it cannot read is an error, never a function left out.
pub fn read(json: &str) -> Result<Vec<Function>> {
    let mut drafts: Option<Vec<Draft>> = None;
    let mut message = String::new();
    let mut errors: Vec<String> = Vec::new();
    walk(json, &mut |path, event| match (path, event) {
        ([Step::Index(_), Step::Key("messageText")], Event::Text(text)) => message = text,
        ([Step::Index(_), Step::Key("messageType")], Event::Text(kind)) if kind == "ERROR" => {
            errors.push(std::mem::take(&mut message));
        }
        ([Step::Index(_), Step::Key("functions")], Event::Opened) => drafts = Some(Vec::new()),
        ([Step::Index(_), Step::Key("functions"), Step::Index(f), rest @ ..], event) => {
            let drafts = drafts.get_or_insert_default();
            if drafts.len() <= *f {
                drafts.resize_with(f + 1, Draft::default);
            }
            drafts[*f].take(rest, event);
        }
        _ => {}
    })
    .context("goto-instrument's output is not the JSON it should be")?;
    if !errors.is_empty() {
        bail!("goto-instrument failed: {}", errors.join("; "));
    }
    let drafts = drafts.context("goto-instrument listed no functions")?;
    let mut functions = drafts.into_iter().map(Draft::finish).collect::<Result<Vec<_>>>()?;
    // A value is any symbol an instruction names, variables among them.
    let names: BTreeSet<String> = functions.iter().map(|f| f.name.clone()).collect();
    for f in &mut functions {
        f.takes.retain(|name| names.contains(name));
    }
    Ok(functions)
}

/// A function while its JSON is read.
#[derive(Default)]
struct Draft {
    name: Option<String>,
    has_body: Option<bool>,
    instructions: Vec<Instruction>,
    symbols: BTreeSet<String>,
}

/// The parts of an instruction the rules need.
#[derive(Default)]
struct Instruction {
    id: Option<String>,
    statement: Option<String>,
    /// The symbol that is the code's second operand: the callee, in a call
    /// by name.
    second: Option<String>,
    /// The template of an assembly statement.
    template: Option<String>,
    /// Whether the second operand has parts of its own: in an assembly
    /// statement, its outputs.
    has_outputs: bool,
}

impl Draft {
    fn take(&mut self, path: &[Step], event: Event) {
        use Step::{Index, Key};
        match (path, event) {
            ([Key("name")], Event::Text(name)) => self.name = Some(name),
            ([Key("isBodyAvailable")], Event::Word(word)) => self.has_body = Some(word == "true"),
            ([Key("instructions"), Index(i), rest @ ..], event) => {
                if self.instructions.len() <= *i {
                    self.instructions.resize_with(i + 1, Instruction::default);
                }
                let instruction = &mut self.instructions[*i];
                if matches!(rest, [Key("code"), Key("sub"), Index(1), Key("sub"), Index(_), ..]) {
                    instruction.has_outputs = true;
                }
                match (rest, event) {
                    ([Key("instructionId")], Event::Text(id)) => instruction.id = Some(id),
                    ([Key("code"), Key("namedSub"), Key("statement"), Key("id")], Event::Text(id)) => {
                        instruction.statement = Some(id);
                    }
                    (
                        [Key("code"), Key("sub"), Index(1), Key("namedSub"), Key("identifier"), Key("id")],
                        Event::Text(id),
                    ) => instruction.second = Some(id),
                    (
                        [Key("code"), Key("sub"), Index(0), Key("namedSub"), Key("value"), Key("id")],
                        Event::Text(value),
                    ) => instruction.template = Some(value),
                    ([.., Key("namedSub"), Key("identifier"), Key("id")], Event::Text(id)) => {
                        self.symbols.insert(id);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn finish(self) -> Result<Function> {
        let name = self.name.ok_or_else(|| anyhow!("goto-instrument listed a function without a name"))?;
        let mut f = Function {
            has_body: self.has_body.with_context(|| format!("no word on whether {name} has a body"))?,
            name,
            statements: Vec::new(),
            calls: BTreeSet::new(),
            takes: self.symbols,
        };
        for i in self.instructions {
            match (i.id.as_deref(), i.statement.as_deref()) {
                (None, _) => bail!("an instruction of {} has no kind", f.name),
                (Some("ASSUME"), _) => f.statements.push(Statement::Assume),
                (Some("FUNCTION_CALL"), _) => match i.second {
                    Some(callee) => {
                        f.calls.insert(callee);
                    }
                    None => f.statements.push(Statement::PointerCall),
                },
                (_, Some("asm")) => {
                    let barrier = i.template.as_deref() == Some("") && !i.has_outputs;
                    f.statements.push(Statement::Assembly { barrier });
                }
                _ => f.takes.extend(i.second),
            }
        }
        Ok(f)
    }
}

/// One step from a JSON value to a value inside it. Keys are as written,
/// escapes and all; the ones looked for here have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step<'a> {
    Key(&'a str),
    Index(usize),
}

enum Event<'a> {
    /// An object or a list begins.
    Opened,
    /// A string, its escapes decoded.
    Text(String),
    /// A number, `true`, `false` or `null`.
    Word(&'a str),
}

/// Calls `visit` for every value in `json` with the way to it. The nesting
/// is as deep as the expressions in the code under check, and serde_json
/// stops at 128 levels (some sixty `||` in one condition), so this keeps the
/// way in a list instead of on the stack.
fn walk<'a>(json: &'a str, visit: &mut dyn FnMut(&[Step<'a>], Event<'a>)) -> Result<()> {
    let mut at = Cursor { text: json, at: 0 };
    let mut path: Vec<Step> = Vec::new();
    loop {
        // At the start of a value.
        match at.next() {
            Some(open @ (b'{' | b'[')) => {
                visit(&path, Event::Opened);
                at.at += 1;
                if at.next() != Some(if open == b'{' { b'}' } else { b']' }) {
                    path.push(if open == b'{' { Step::Key(at.key()?) } else { Step::Index(0) });
                    continue;
                }
                at.at += 1;
            }
            Some(b'"') => {
                let raw = at.string()?;
                visit(&path, Event::Text(serde_json::from_str(raw)?));
            }
            _ => visit(&path, Event::Word(at.word()?)),
        }
        // Behind a value: on to the next one, out of every list that ends.
        loop {
            let next = at.next();
            let Some(step) = path.last_mut() else {
                return if next.is_none() { Ok(()) } else { Err(at.error("text after the end")) };
            };
            at.at += 1;
            match (step, next) {
                (Step::Index(i), Some(b',')) => *i += 1,
                (Step::Key(key), Some(b',')) => *key = at.key()?,
                (Step::Index(_), Some(b']')) | (Step::Key(_), Some(b'}')) => {
                    path.pop();
                    continue;
                }
                _ => return Err(at.error("neither a comma nor an end")),
            }
            break;
        }
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    /// The next byte that is not a blank, without taking it.
    fn next(&mut self) -> Option<u8> {
        let bytes = self.text.as_bytes();
        while matches!(bytes.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
        bytes.get(self.at).copied()
    }

    /// Takes a string and gives it as written, quotes included.
    fn string(&mut self) -> Result<&'a str> {
        let start = self.at;
        let bytes = self.text.as_bytes();
        let mut end = start + 1;
        loop {
            match bytes.get(end) {
                Some(b'"') => break,
                Some(b'\\') => end += 2,
                Some(_) => end += 1,
                None => return Err(self.error("a string without an end")),
            }
        }
        self.at = end + 1;
        Ok(&self.text[start..self.at])
    }

    /// Takes an object's key and the colon behind it.
    fn key(&mut self) -> Result<&'a str> {
        if self.next() != Some(b'"') {
            return Err(self.error("no key"));
        }
        let key = self.string()?;
        if self.next() != Some(b':') {
            return Err(self.error("no colon"));
        }
        self.at += 1;
        Ok(&key[1..key.len() - 1])
    }

    fn word(&mut self) -> Result<&'a str> {
        let rest = &self.text[self.at..];
        let len = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b)).count();
        if len == 0 {
            return Err(self.error("no value"));
        }
        self.at += len;
        Ok(&rest[..len])
    }

    fn error(&self, what: &str) -> anyhow::Error {
        anyhow!("{what} at byte {} of {}", self.at, self.text.len())
    }
}

/// Why the preprocessed text of a version cannot be checked, or `None`: what
/// the linked program does not show. `#pragma CPROVER check disable` takes
/// checks away before linking, and since goto-cc preprocesses the unit again
/// with the harness below it, a `#define` that a macro printed rewrites the
/// harness.
pub fn source_objection(unit: &str) -> Option<String> {
    // The strings that stand side by side here: C reads them as one.
    let mut joined: Vec<u8> = Vec::new();
    for token in Tokens::of(unit) {
        match token {
            Token::Text(text) => {
                // Only what is new, and the few bytes a word could begin in:
                // a table of text can be thousands of strings long.
                let seen = joined.len().saturating_sub(b"CPROVER".len());
                joined.extend(text);
                if holds_cprover(&joined[seen..]) {
                    return Some(CPROVER.into());
                }
            }
            Token::Word(word) => {
                if holds_cprover(word.as_bytes()) {
                    return Some(CPROVER.into());
                }
                if word.to_ascii_lowercase().contains("shipm_") {
                    return Some(format!(
                        "the code uses the name {}, and names with shipm_ in them belong to the check",
                        shown(&word)
                    ));
                }
                if !["L", "u", "U", "u8"].contains(&word.as_str()) {
                    joined.clear();
                }
            }
            Token::Directive(line) => {
                if let Some(why) = directive_objection(line) {
                    return Some(why);
                }
            }
            Token::Mark(b'\\') => return Some(STRAY_BACKSLASH.into()),
            Token::Mark(_) | Token::Char => joined.clear(),
        }
    }
    None
}

/// Why the preprocessed text of a version cannot be checked when the
/// compared function uses the names in `used` and the unit defines those in
/// `defined`, or `None`. The address of a weak symbol nobody defines is null
/// in the real program and never null for CBMC, so `if (&symbol)` tells the
/// two apart, whatever the symbol is called. Every name in a weak
/// declaration counts, its parameters' too: telling them apart is where a
/// hostile declaration would hide.
pub fn weak_objection(unit: &str, used: &BTreeSet<String>, defined: &BTreeSet<String>) -> Option<String> {
    let found = |words: &[String]| {
        words.iter().find(|w| used.contains(*w) && !defined.contains(*w)).map(|name| {
            format!(
                "{} is declared weak and not defined in this file, and the model checker cannot see that it may be \
                 missing",
                shown(name)
            )
        })
    };
    // The declaration being read, and those around it: a structure's members
    // stand inside the declaration that uses it.
    let mut words: Vec<String> = Vec::new();
    let mut around: Vec<(Vec<String>, usize)> = Vec::new();
    let mut parens = 0usize;
    for token in Tokens::of(unit) {
        match token {
            Token::Word(word) => words.push(word),
            Token::Directive(line) => {
                let line: Vec<String> = Tokens::of(&String::from_utf8_lossy(&line[1..]))
                    .filter_map(|t| if let Token::Word(word) = t { Some(word) } else { None })
                    .collect();
                if line.iter().any(|w| w == "weak") {
                    if let Some(why) = found(&line) {
                        return Some(why);
                    }
                }
            }
            Token::Mark(b'(' | b'[') => parens += 1,
            Token::Mark(b')' | b']') => parens = parens.saturating_sub(1),
            Token::Mark(b';') => {
                if is_weak(&words) {
                    if let Some(why) = found(&words) {
                        return Some(why);
                    }
                }
                words.clear();
            }
            Token::Mark(b'{') => around.push((std::mem::take(&mut words), std::mem::take(&mut parens))),
            Token::Mark(b'}') => {
                (words, parens) = around.pop().unwrap_or_default();
                // A function's body ends its definition without a semicolon.
                let holds_type = words.iter().any(|w| ["struct", "union", "enum"].contains(&w.as_str()));
                if parens == 0 && !holds_type {
                    words.clear();
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a declaration of these words gives something the attribute
/// `weak`, and does not only name something so.
fn is_weak(words: &[String]) -> bool {
    let any = |of: &[&str]| words.iter().any(|w| of.contains(&w.as_str()));
    any(&["weak", "__weak__", "weakref", "__weakref__"]) && any(&["__attribute__", "__attribute", "gnu", "__gnu__"])
}

enum Token<'a> {
    /// An identifier, a keyword or a number, `\u0043` decoded.
    Word(String),
    /// What a string literal stands for.
    Text(Vec<u8>),
    /// A character literal.
    Char,
    /// A line that begins with `#`, whole.
    Directive(&'a [u8]),
    /// Any other byte.
    Mark(u8),
}

/// The tokens of preprocessed C, as the compiler that reads it again sees
/// them.
struct Tokens<'a> {
    bytes: &'a [u8],
    at: usize,
    line_start: bool,
}

impl<'a> Tokens<'a> {
    fn of(unit: &'a str) -> Tokens<'a> {
        Tokens { bytes: unit.as_bytes(), at: 0, line_start: true }
    }

    fn word(&mut self) -> String {
        let mut word = Vec::new();
        while let Some(&b) = self.bytes.get(self.at) {
            if let Some((c, len)) = universal(&self.bytes[self.at..]) {
                push_char(&mut word, c);
                self.at += len;
            } else if is_word(b) {
                word.push(b);
                self.at += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(&word).into_owned()
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = &self.bytes[self.at..];
            let b = *rest.first()?;
            if b == b'\n' {
                self.line_start = true;
                self.at += 1;
            } else if b.is_ascii_whitespace() || b == 0x0b {
                self.at += 1;
            } else if rest.starts_with(b"/*") {
                self.at += find(&rest[2..], b"*/").map_or(rest.len(), |end| end + 4);
            } else if rest.starts_with(b"//") {
                self.at += line_len(rest);
            } else if self.line_start && (b == b'#' || rest.starts_with(b"%:")) {
                self.at += line_len(rest);
                return Some(Token::Directive(&rest[..line_len(rest)]));
            } else {
                break;
            }
        }
        self.line_start = false;
        let rest = &self.bytes[self.at..];
        let b = rest[0];
        if b == b'"' || b == b'\'' {
            let mut text = Vec::new();
            self.at += literal(rest, b, &mut text);
            return Some(if b == b'"' { Token::Text(text) } else { Token::Char });
        }
        if is_word(b) || universal(rest).is_some() {
            return Some(Token::Word(self.word()));
        }
        self.at += 1;
        Some(Token::Mark(b))
    }
}

const CPROVER: &str = "the code holds the text CPROVER, written out or in escapes: with the model checker's own \
                       names it can hide paths and turn checks off";

const STRAY_BACKSLASH: &str = "the preprocessed code holds a backslash outside a string, which can join two lines \
                               when it is preprocessed again";

/// What is wrong with a line that begins with `#`. gcc leaves `#pragma` and
/// `#ident` in preprocessed text; a macro can also print a line marker, which
/// only moves positions. Any other directive would run a second time.
fn directive_objection(line: &[u8]) -> Option<String> {
    if holds_cprover(line) {
        return Some(CPROVER.into());
    }
    if line.trim_ascii_end().ends_with(b"\\") {
        return Some(STRAY_BACKSLASH.into());
    }
    let after = line.strip_prefix(b"#").or_else(|| line.strip_prefix(b"%:")).unwrap_or(line).trim_ascii_start();
    let word = &after[..after.iter().take_while(|b| is_word(**b)).count()];
    let harmless = matches!(word, b"pragma" | b"ident" | b"sccs") || word.iter().all(u8::is_ascii_digit);
    let blank = after.is_empty();
    (!blank && (!harmless || word.is_empty())).then(|| {
        format!(
            "a macro in the code prints a #{} line, which would change the code below it when it is preprocessed again",
            shown(&String::from_utf8_lossy(word))
        )
    })
}

fn holds_cprover(text: &[u8]) -> bool {
    find(text, b"CPROVER").is_some()
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|w| w == what)
}

fn line_len(rest: &[u8]) -> usize {
    rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len())
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Adds the bytes that the literal at the start of `rest` stands for to
/// `out`, and gives its length in the source. A literal nobody closed ends
/// with its line, as the compiler has it.
fn literal(rest: &[u8], quote: u8, out: &mut Vec<u8>) -> usize {
    let mut at = 1;
    while let Some(&b) = rest.get(at) {
        match b {
            b'\n' => return at,
            b'\\' => {
                if let Some((c, len)) = universal(&rest[at..]) {
                    push_char(out, c);
                    at += len;
                } else {
                    at += escape(&rest[at..], out);
                }
            }
            _ => {
                at += 1;
                if b == quote {
                    return at;
                }
                out.push(b);
            }
        }
    }
    at
}

/// The byte that the escape at the start of `rest` stands for goes to `out`;
/// gives the escape's length. A value past one byte keeps its low byte, as
/// in gcc and goto-cc.
fn escape(rest: &[u8], out: &mut Vec<u8>) -> usize {
    let number = |digits: &[u8], base: u8| {
        digits.iter().fold(0u8, |n, d| n.wrapping_mul(base).wrapping_add((*d as char).to_digit(16).unwrap_or(0) as u8))
    };
    match rest.get(1) {
        Some(b'x') => {
            let len = rest[2..].iter().take_while(|b| b.is_ascii_hexdigit()).count();
            out.push(number(&rest[2..2 + len], 16));
            2 + len
        }
        Some(b'0'..=b'7') => {
            let len = rest[1..].iter().take(3).take_while(|b| (b'0'..=b'7').contains(*b)).count();
            out.push(number(&rest[1..1 + len], 8));
            1 + len
        }
        Some(b'\n') | None => 1,
        // Every other escape is a quote, a backslash or a control character:
        // what it stands for only has to break a word apart.
        Some(_) => {
            out.push(b'\\');
            2
        }
    }
}

/// The character of a `\u0043` or `\U00000043` at the start of `rest`, and
/// its length.
fn universal(rest: &[u8]) -> Option<(char, usize)> {
    let len = match rest {
        [b'\\', b'u', ..] => 6,
        [b'\\', b'U', ..] => 10,
        _ => return None,
    };
    let digits = std::str::from_utf8(rest.get(2..len)?).ok().filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((char::from_u32(u32::from_str_radix(digits, 16).ok()?)?, len))
}

fn push_char(out: &mut Vec<u8>, c: char) {
    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
}
