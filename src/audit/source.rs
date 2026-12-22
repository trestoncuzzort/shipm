//! What a version's preprocessed text says that the linked program does not
//! show.
//!
//! The replay is built by gcc, and gcc acts on things CBMC reads past: a
//! pragma that sends a call to another symbol, a section that runs a function
//! before `main`, assembly that defines one. The model then describes another
//! program than the real one, and "same" is said of the wrong code. Each such
//! construct is refused here, by a rule about the text.
//!
//! [`Source::read`] goes over a unit once. What concerns the whole unit is a
//! refusal at once; what concerns single names is kept, and
//! [`link_objection`] asks about the names the compared function uses.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::take;

use super::shown;

/// What one unit's text says about how it is compiled and linked.
#[derive(Debug, Clone, Default)]
pub struct Source {
    refused: Option<String>,
    links: Vec<Link>,
}

/// A declaration, or a line, that changes what a name stands for.
#[derive(Debug, Clone)]
struct Link {
    kind: Kind,
    /// The names it is about, and maybe a type or two: telling those apart is
    /// where a hostile declaration would hide.
    names: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// May be missing, and its address is then null.
    Weak,
    /// Another name for a function or variable of this file.
    Alias,
    /// `#pragma redefine_extname`.
    Redefined,
    /// `.symver`, in assembly.
    Versioned,
    /// `asm("name")` behind a declaration.
    Label(String),
    /// `const` or `pure`: gcc may leave a call out.
    Pure,
}

/// One version for [`link_objection`].
pub struct Names<'a> {
    pub source: &'a Source,
    /// Every name written in the functions the compared one reaches.
    pub used: &'a BTreeSet<String>,
    /// The functions and variables the unit defines.
    pub defined: &'a BTreeSet<String>,
}

impl Source {
    pub fn read(unit: &str) -> Source {
        let mut reader = Reader::default();
        for token in Tokens::of(unit) {
            reader.take(token);
            if reader.out.refused.is_some() {
                break;
            }
        }
        reader.end();
        reader.out
    }

    /// Why no function of this unit can be checked, or `None`.
    pub fn objection(&self) -> Option<String> {
        self.refused.clone()
    }

    /// The names in declarations that say `const` or `pure`.
    pub fn pure(&self) -> BTreeSet<String> {
        self.names_of(&Kind::Pure).cloned().collect()
    }

    fn names_of<'a>(&'a self, kind: &'a Kind) -> impl Iterator<Item = &'a String> {
        self.links.iter().filter(move |l| l.kind == *kind).flat_map(|l| &l.names)
    }

    /// Each labelled name with its labels. A declaration's labels count for
    /// every name in front of them.
    fn labels(&self) -> BTreeMap<&str, BTreeSet<&str>> {
        let mut labels: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for link in &self.links {
            let Kind::Label(text) = &link.kind else { continue };
            for name in &link.names {
                labels.entry(name).or_default().insert(text);
            }
        }
        labels
    }
}

/// Why the compared function cannot be checked, or `None`: a name it uses
/// stands for one thing in the real program and for another in the model.
pub fn link_objection(old: &Names, new: &Names) -> Option<String> {
    let used: BTreeSet<&String> = old.used.union(new.used).collect();
    for version in [old, new] {
        let source = version.source;
        let find = |kind: &'static Kind, here_too: bool| {
            source.names_of(kind).find(|n| used.contains(n) && (here_too || !version.defined.contains(*n)))
        };
        // The address of a weak symbol nobody defines is null in the real
        // program and never null for CBMC, so `if (&symbol)` tells the two
        // apart, whatever the symbol is called.
        if let Some(name) = find(&Kind::Weak, false) {
            return Some(format!(
                "{} is declared weak and not defined in this file, and the model checker cannot see that it may be \
                 missing",
                shown(name)
            ));
        }
        if let Some(name) = find(&Kind::Alias, true) {
            return Some(format!(
                "{} is an alias of something else in this file, and shipm does not follow what that uses",
                shown(name)
            ));
        }
        if let Some(name) = find(&Kind::Redefined, true) {
            return Some(format!(
                "#pragma redefine_extname gives {} another name when the program is linked, which the model checker \
                 does not read",
                shown(name)
            ));
        }
        if let Some(name) = find(&Kind::Versioned, false) {
            return Some(format!(
                "a .symver line in assembly picks the version of {} the program links to, which the model checker \
                 does not read",
                shown(name)
            ));
        }
    }
    // Both tools follow a label, but one that only one version has sends the
    // two versions' uses of one name to different places.
    let (was, is) = (old.source.labels(), new.source.labels());
    let moved = old.used.intersection(new.used).find(|n| was.get(n.as_str()) != is.get(n.as_str()))?;
    Some(format!("the two versions link {} by different names (an assembler label)", shown(moved)))
}

/// An attribute with the text of its string arguments.
#[derive(Debug, Default)]
struct Attribute {
    /// Without the underscores around it.
    name: String,
    text: Vec<u8>,
}

/// The declaration or statement being read.
#[derive(Default)]
struct Declaration {
    /// The names it may declare: every word outside a list of parameters,
    /// its types too.
    words: Vec<String>,
    attributes: Vec<Attribute>,
    parens: usize,
    /// A type is named already, so the next name is a declarator's.
    typed: bool,
    /// The next word is a structure's tag.
    tag: bool,
    /// Past the first comma: what stands here is a declarator alone.
    listed: bool,
    /// The words so far that can be this declarator's name, or a typedef's.
    candidates: usize,
    /// In a list of parameters (or in an array's length).
    parameters: bool,
    /// An `=` stood outside parentheses: braces hold a value.
    assigned: bool,
    /// How many words stood before the last `:`, behind which a statement
    /// begins (`case 1:`, `again:`).
    labelled: usize,
    /// The braces that are open hold a type or a value, not a body.
    continues: bool,
}

/// Words that say something about a declaration without naming its type.
const QUALIFIERS: &[&str] = &[
    "alignas",
    "auto",
    "const",
    "constexpr",
    "extern",
    "inline",
    "register",
    "restrict",
    "static",
    "thread_local",
    "typedef",
    "typeof",
    "typeof_unqual",
    "volatile",
];

const TYPES: &[&str] = &["bool", "char", "double", "float", "int", "long", "short", "signed", "unsigned", "void"];

const RECORDS: &[&str] = &["struct", "union", "enum"];

impl Declaration {
    fn word(&mut self, word: String) {
        if self.parens == 0 {
            let reserved = word.starts_with("__") || word.starts_with('_') && word[1..].starts_with(char::is_uppercase);
            if RECORDS.contains(&word.as_str()) {
                (self.typed, self.tag) = (true, true);
            } else if TYPES.contains(&word.as_str()) {
                self.typed = true;
            } else if self.tag {
                self.tag = false;
            } else if !reserved && !QUALIFIERS.contains(&word.as_str()) {
                self.candidates += 1;
            }
        }
        if !self.parameters {
            self.words.push(word);
        }
    }

    /// A parenthesis opens. Behind a declarator's name it holds parameters;
    /// anywhere else it can hold the name, as in `int (hook)`. In doubt, as
    /// behind one word that may be a typedef's, it counts as the latter.
    fn open(&mut self) {
        if self.parens == 0 {
            let needed = if self.listed || self.typed { 1 } else { 2 };
            self.parameters = self.candidates >= needed;
        }
        self.parens += 1;
    }

    fn close(&mut self) {
        self.parens = self.parens.saturating_sub(1);
        if self.parens == 0 {
            self.parameters = false;
        }
    }

    fn holds_type(&self) -> bool {
        self.words.iter().rev().take(2).any(|w| RECORDS.contains(&w.as_str()))
    }
}

/// An `asm`, from its keyword to the parenthesis that closes it.
struct Assembly {
    /// Outside every function, and not a label behind a declarator.
    at_file_scope: bool,
    /// Behind a declarator.
    label: bool,
    /// How deep its parenthesis is, once it is open.
    open: Option<usize>,
    /// The operands have begun: strings there are constraints.
    operands: bool,
    text: Vec<u8>,
}

#[derive(Default)]
struct Reader {
    out: Source,
    now: Declaration,
    /// The declarations around this one: a structure's members stand inside
    /// the declaration that uses it.
    around: Vec<Declaration>,
    /// The strings that stand side by side here: C reads them as one.
    joined: Vec<u8>,
    /// How deep the attribute list that is open began.
    attribute: Option<usize>,
    assembly: Option<Assembly>,
    after_bracket: bool,
}

impl Reader {
    fn refuse(&mut self, why: impl Into<String>) {
        self.out.refused.get_or_insert(why.into());
    }

    fn take(&mut self, token: Token) {
        let after_bracket = take(&mut self.after_bracket);
        match token {
            Token::Text(text) => self.text(&text),
            Token::Word(word) => self.word(word),
            Token::Directive(line) => self.directive(line),
            Token::Char => self.joined.clear(),
            Token::Mark(mark) => {
                self.joined.clear();
                self.mark(mark, after_bracket);
            }
        }
    }

    fn text(&mut self, text: &[u8]) {
        // Only what is new, and the few bytes a word could begin in: a table
        // of text can be thousands of strings long.
        let seen = self.joined.len().saturating_sub(b"CPROVER".len());
        self.joined.extend(text);
        if holds_cprover(&self.joined[seen..]) {
            return self.refuse(CPROVER);
        }
        if let Some(assembly) = self.assembly.as_mut().filter(|a| a.open.is_some() && !a.operands) {
            assembly.text.extend(text);
        } else if self.attribute.is_some() {
            if let Some(attribute) = self.now.attributes.last_mut() {
                attribute.text.extend(text);
            }
        }
    }

    fn word(&mut self, word: String) {
        if holds_cprover(word.as_bytes()) {
            return self.refuse(CPROVER);
        }
        if word.to_ascii_lowercase().contains("shipm_") {
            return self.refuse(format!(
                "the code uses the name {}, and names with shipm_ in them belong to the check",
                shown(&word)
            ));
        }
        if !["L", "u", "U", "u8"].contains(&word.as_str()) {
            self.joined.clear();
        }
        if self.assembly.is_some() {
            return;
        }
        let parens = self.now.parens;
        match word.as_str() {
            "asm" | "__asm" | "__asm__" => {
                const STATEMENTS: &[&str] = &["do", "else", "for", "if", "switch", "while"];
                let words = &self.now.words;
                let nothing = |words: &[String]| words.iter().all(|w| w == "__extension__");
                let statement = nothing(&words[self.now.labelled..])
                    || words.first().is_some_and(|w| STATEMENTS.contains(&w.as_str()));
                self.assembly = Some(Assembly {
                    at_file_scope: self.around.is_empty() && nothing(words),
                    label: !statement,
                    open: None,
                    operands: false,
                    text: Vec::new(),
                });
            }
            "__attribute__" | "__attribute" => self.attribute = Some(parens),
            _ if self.attribute.is_some_and(|began| parens == began + 2) => {
                let name = word.trim_start_matches("__").trim_end_matches("__").to_string();
                self.now.attributes.push(Attribute { name, text: Vec::new() });
            }
            _ if self.attribute.is_some() => {}
            _ => self.now.word(word),
        }
    }

    fn mark(&mut self, mark: u8, after_bracket: bool) {
        match mark {
            b'\\' => self.refuse(STRAY_BACKSLASH),
            b'(' | b'[' => {
                if mark == b'[' && after_bracket && self.attribute.is_none() {
                    self.attribute = Some(self.now.parens - 1);
                }
                self.after_bracket = mark == b'[';
                self.now.open();
                if let Some(assembly) = &mut self.assembly {
                    assembly.open.get_or_insert(self.now.parens);
                }
            }
            b')' | b']' => {
                self.now.close();
                if self.attribute.is_some_and(|began| self.now.parens <= began) {
                    self.attribute = None;
                }
                if self.assembly.as_ref().and_then(|a| a.open).is_some_and(|open| self.now.parens < open) {
                    self.assembly();
                }
            }
            b':' => match &mut self.assembly {
                Some(assembly) => assembly.operands = true,
                None => self.now.labelled = self.now.words.len(),
            },
            b',' if self.attribute.is_some() => {
                if let Some(attribute) = self.now.attributes.last_mut() {
                    attribute.text.push(b',');
                }
            }
            b',' if self.now.parens == 0 => (self.now.listed, self.now.candidates) = (true, 0),
            b'=' if self.now.parens == 0 => self.now.assigned = true,
            b';' => {
                let parens = self.now.parens;
                self.declared(false);
                self.now.parens = parens;
            }
            b'{' => {
                let now = &mut self.now;
                now.continues = now.parens > 0 || now.assigned || now.holds_type();
                self.around.push(take(now));
            }
            b'}' => {
                self.declared(false);
                self.now = self.around.pop().unwrap_or_default();
                // A function's body ends its definition without a semicolon.
                if !self.now.continues {
                    self.declared(true);
                }
            }
            _ => {}
        }
    }

    /// The end of the unit: what no semicolon ended counts too.
    fn end(&mut self) {
        self.declared(false);
        while let Some(declaration) = self.around.pop() {
            self.now = declaration;
            self.declared(false);
        }
    }

    /// The end of a declaration, or of a function's `body`.
    fn declared(&mut self, body: bool) {
        let done = take(&mut self.now);
        for attribute in &done.attributes {
            if let Some(why) = attribute_objection(attribute) {
                return self.refuse(why);
            }
            let kind = match attribute.name.as_str() {
                "weak" | "weakref" if !body => Kind::Weak,
                "alias" => Kind::Alias,
                "const" | "pure" | "unsequenced" | "reproducible" => Kind::Pure,
                _ => continue,
            };
            self.out.links.push(Link { kind, names: done.words.iter().cloned().collect() });
        }
    }

    /// The end of an `asm(...)`.
    fn assembly(&mut self) {
        let Some(assembly) = self.assembly.take() else { return };
        if assembly.at_file_scope {
            // `.symver` ties a name of this file, or one outside it, to a
            // version of a shared library's symbol.
            for statement in statements(&assembly.text) {
                match statement.strip_prefix(".symver").and_then(|rest| rest.split_once(',')) {
                    Some((name, _)) => {
                        let names = BTreeSet::from([name.trim().to_string()]);
                        self.out.links.push(Link { kind: Kind::Versioned, names });
                    }
                    None => {
                        return self.refuse(
                            "the file holds assembly outside its functions, which the model checker leaves out",
                        );
                    }
                }
            }
        } else if statements(&assembly.text).iter().any(|s| reaches_past(s)) {
            self.refuse(
                "assembly in the code defines a symbol or changes the section, which acts even where it never runs, \
                 and the model checker leaves it out",
            );
        } else if assembly.label && !assembly.operands {
            let kind = Kind::Label(String::from_utf8_lossy(&assembly.text).into_owned());
            let names = self.now.words.iter().cloned().collect();
            self.out.links.push(Link { kind, names });
        }
    }

    /// A line that begins with `#`. gcc leaves `#pragma` and `#ident` in
    /// preprocessed text, and a macro can print a line marker, which only
    /// moves positions. gcc refuses any other, and goto-cc reads past it.
    fn directive(&mut self, line: &[u8]) {
        if holds_cprover(line) {
            return self.refuse(CPROVER);
        }
        if line.trim_ascii_end().ends_with(b"\\") {
            return self.refuse(STRAY_BACKSLASH);
        }
        let after = line.strip_prefix(b"#").or_else(|| line.strip_prefix(b"%:")).unwrap_or(line).trim_ascii_start();
        let word = &after[..after.iter().take_while(|b| is_word(**b)).count()];
        let known = matches!(word, b"pragma" | b"ident" | b"sccs") || word.iter().all(u8::is_ascii_digit);
        if !after.is_empty() && (!known || word.is_empty()) {
            return self.refuse(format!(
                "a macro in the code prints a #{} line, which the compiler and the model checker read differently",
                shown(&String::from_utf8_lossy(word))
            ));
        }
        // Its text goes into the assembly as it is, a quote and a line break
        // in it too.
        if matches!(word, b"ident" | b"sccs") && after.contains(&b'\\') {
            return self.refuse("a #ident line in the code holds an escape, which can write assembly");
        }
        if word == b"pragma" {
            self.pragma(&String::from_utf8_lossy(&after[word.len()..]));
        }
    }

    fn pragma(&mut self, line: &str) {
        let (mut words, mut text) = (Vec::new(), Vec::new());
        for token in Tokens::of(line) {
            match token {
                Token::Word(word) => words.push(word),
                Token::Text(part) => text.extend(part),
                Token::Mark(b',') => text.push(b','),
                _ => {}
            }
        }
        let names = |from: usize| words.iter().skip(from).cloned().collect();
        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["weak", ..] => self.out.links.push(Link { kind: Kind::Weak, names: names(1) }),
            ["redefine_extname", ..] => self.out.links.push(Link { kind: Kind::Redefined, names: names(1) }),
            ["scalar_storage_order", order, ..] if order != "default" => self.refuse(BYTE_ORDER),
            ["STDC", "FLOAT_CONST_DECIMAL64", ..] => {
                self.refuse("#pragma STDC FLOAT_CONST_DECIMAL64 is in the code, which the model checker does not read");
            }
            ["GCC", "optimize", ..] => {
                if let Some(why) = optimize_objection(&text) {
                    self.refuse(why);
                }
            }
            _ => {}
        }
    }
}

const CPROVER: &str = "the code holds the text CPROVER, written out or in escapes: with the model checker's own \
                       names it can hide paths and turn checks off";

const STRAY_BACKSLASH: &str = "the preprocessed code holds a backslash outside a string, which the compiler and the \
                               model checker read differently";

const BYTE_ORDER: &str = "the code sets a structure's byte order (scalar_storage_order), which the model checker does \
                          not read";

/// What is wrong with an attribute whatever it stands on.
fn attribute_objection(attribute: &Attribute) -> Option<String> {
    let text = String::from_utf8_lossy(&attribute.text);
    match attribute.name.as_str() {
        "ifunc" => Some(
            "the code picks a function when the program starts (ifunc), which the model checker does not do".into(),
        ),
        "scalar_storage_order" => Some(BYTE_ORDER.into()),
        "ms_struct" => Some(
            "the code lays a structure out as another compiler does (ms_struct), which the model checker does not read"
                .into(),
        ),
        "optimize" => optimize_objection(&attribute.text),
        // The text goes into the assembly as it is.
        "section" | "symver" if text.contains(['\n', ';']) => {
            Some(format!("the text of the attribute {} in the code can write assembly", attribute.name))
        }
        "section" => text
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '$')))
            .find(|part| {
                *part == ".init" || [".init_array", ".preinit_array", ".ctors"].iter().any(|s| part.starts_with(s))
            })
            .map(|part| {
                format!(
                    "the code puts something in the section {}, which runs before main, and the model checker does \
                     not run it",
                    part.trim_start_matches('.')
                )
            }),
        _ => None,
    }
}

/// Options that leave what a program does alone: levels, and names that only
/// say how to get there. `fast-math` and its like are not among them.
fn optimize_objection(options: &[u8]) -> Option<String> {
    const HARMLESS: &[&str] =
        &["tree-", "unroll-", "inline", "omit-frame-pointer", "align-", "strict-aliasing", "gcse", "ipa-"];
    let options = String::from_utf8_lossy(options);
    let changes = options.split(',').map(str::trim).filter(|o| !o.is_empty()).find(|option| {
        let level = option.trim_start_matches('-').trim_start_matches('O');
        let name = option.trim_start_matches("-f");
        let name = name.strip_prefix("no-").unwrap_or(name);
        !["", "0", "1", "2", "3", "s", "g", "z"].contains(&level) && !HARMLESS.iter().any(|h| name.starts_with(h))
    })?;
    Some(format!(
        "the code sets the compiler option {}, which can change what it computes, and the model checker does not read \
         it",
        changes
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '?' })
            .take(40)
            .collect::<String>()
    ))
}

/// The statements of an assembly text as the assembler splits them, without
/// comments. Each choice of `{att|intel}` counts as one.
fn statements(text: &[u8]) -> Vec<String> {
    let mut all = Vec::new();
    let mut now = Vec::new();
    let mut at = 0;
    while let Some(&b) = text.get(at) {
        let rest = &text[at..];
        if rest.starts_with(b"/*") {
            at += find(&rest[2..], b"*/").map_or(rest.len(), |end| end + 4);
            continue;
        }
        if b == b'#' {
            at += line_len(rest);
            continue;
        }
        if matches!(b, b'\n' | b';' | b'{' | b'|' | b'}') {
            all.push(take(&mut now));
        } else {
            now.push(b);
        }
        at += 1;
    }
    all.push(now);
    all.iter().map(|s| String::from_utf8_lossy(s).trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// Whether an assembly statement acts outside the place it stands in: it
/// defines or changes a symbol, or goes to another section. Data put in place
/// (`.byte 0x0f`) and labels of its own (`1:`, `.Lagain%=:`) do not.
fn reaches_past(statement: &str) -> bool {
    // A name in quotes can hold anything.
    if statement.contains('"') {
        return true;
    }
    const IN_PLACE: &[&str] = &["byte", "word", "value", "short", "long", "int", "quad", "p2align", "align", "balign"];
    let mut rest = statement;
    // Labels stand in front of the statement they name.
    while let Some((label, after)) = rest.split_once(':') {
        let label = label.trim();
        let own = label.starts_with(".L") || label.bytes().all(|b| b.is_ascii_digit());
        if label.is_empty() || label.contains(char::is_whitespace) || label.contains(['(', '%', '$', ',']) && !own {
            break; // a segment, as in %%fs:0
        }
        if !own {
            return true;
        }
        rest = after.trim_start();
    }
    let word = rest.split(|c: char| c.is_whitespace()).next().unwrap_or_default();
    match word.strip_prefix('.') {
        Some(name) => !(IN_PLACE.contains(&name) || name.starts_with("cfi_")),
        // `symbol = value`, or a word the operands write.
        None => word.contains('=') || rest[word.len()..].trim_start().starts_with('=') || word.starts_with('%'),
    }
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

/// The tokens of preprocessed C, as the compiler reads them.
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
        // The other spellings of brackets and braces.
        let digraph = match rest.get(..2) {
            Some(b"<:") => Some(b'['),
            Some(b":>") => Some(b']'),
            Some(b"<%") => Some(b'{'),
            Some(b"%>") => Some(b'}'),
            _ => None,
        };
        self.at += if digraph.is_some() { 2 } else { 1 };
        Some(Token::Mark(digraph.unwrap_or(b)))
    }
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
        Some(b) => {
            out.push(match b {
                b'a' => 0x07,
                b'b' => 0x08,
                b'e' | b'E' => 0x1b,
                b'f' => 0x0c,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'v' => 0x0b,
                other => *other,
            });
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
