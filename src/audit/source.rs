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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem::take;
use std::sync::Arc;

use super::attributes::{Declared, Place, Placed, ASKS};
use super::shown;
use crate::flags::machine_objection;

/// What one unit's text says about how it is compiled and linked.
#[derive(Debug, Clone, Default)]
pub struct Source {
    refused: Option<String>,
    links: Vec<Link>,
    attributes: Vec<Placed>,
    switches: bool,
    declared: Vec<Declared>,
}

/// A declaration, or a line, that changes what a name stands for.
#[derive(Debug, Clone)]
struct Link {
    kind: Kind,
    /// The names it is about, and maybe a type or two: telling those apart is
    /// where a hostile declaration would hide.
    names: Arc<BTreeSet<String>>,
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
    /// Compiled with a machine option the model does not read, and why that
    /// matters.
    Machine(String),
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
        let mut tokens = Tokens::of(unit);
        while let Some(token) = tokens.next() {
            reader.at = tokens.at.saturating_sub(1);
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

    /// The attributes that can change what the code does.
    pub fn attributes(&self) -> &[Placed] {
        &self.attributes
    }

    /// The functions declared at file scope, and all that says `inline`.
    pub(super) fn declared(&self) -> &[Declared] {
        &self.declared
    }

    /// The attributes by the names in `wanted` they may stand on, each with its
    /// arguments.
    pub fn marks(&self, wanted: &HashSet<&str>) -> HashMap<&str, BTreeSet<(&str, &str)>> {
        let mut marks: HashMap<&str, BTreeSet<(&str, &str)>> = HashMap::new();
        for placed in &self.attributes {
            for name in placed.names.iter().filter(|n| wanted.contains(n.as_str())) {
                marks.entry(name).or_default().insert(placed.written());
            }
        }
        marks
    }

    /// Whether a pragma sets compiler options. gcc then changes its macros
    /// too (`__AVX2__`), but not when it only preprocesses.
    pub fn switches_options(&self) -> bool {
        self.switches
    }

    /// Refuses every function of the unit, for something its text alone does
    /// not show.
    pub fn refuse(&mut self, why: &str) {
        self.refused.get_or_insert_with(|| why.to_string());
    }

    /// The names in declarations that say `const` or `pure`.
    pub fn pure(&self) -> BTreeSet<String> {
        self.names_of(&Kind::Pure).cloned().collect()
    }

    fn names_of<'a>(&'a self, kind: &'a Kind) -> impl Iterator<Item = &'a String> {
        self.links.iter().filter(move |l| l.kind == *kind).flat_map(|l| l.names.iter())
    }

    /// Each labelled name with its labels. A declaration's labels count for
    /// every name in front of them.
    fn labels(&self) -> BTreeMap<&str, BTreeSet<&str>> {
        let mut labels: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for link in &self.links {
            let Kind::Label(text) = &link.kind else { continue };
            for name in link.names.iter() {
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
        let machine = source.links.iter().find_map(|l| match &l.kind {
            Kind::Machine(why) if l.names.iter().any(|n| used.contains(n)) => Some(why),
            _ => None,
        });
        if let Some(why) = machine {
            return Some(why.clone());
        }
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

/// An attribute as the code writes it.
#[derive(Debug, Default)]
pub struct Attribute {
    /// Without the underscores around it.
    pub name: String,
    /// With them.
    pub written: String,
    /// Between `[[` and `]]`, and there behind this name: `gnu::`.
    pub in_brackets: bool,
    pub scope: Option<String>,
    /// Inside the declaration's parentheses, so on a parameter and not on the
    /// function.
    pub in_parentheses: bool,
    /// The text of its string arguments.
    pub text: Vec<u8>,
    /// Its arguments, token by token, without the parentheses around them.
    pub arguments: String,
}

/// A list of attributes that is open. One can stand inside another's
/// arguments, and so can braces: `aligned(sizeof(struct { int a[(2)]; }))`.
struct List {
    /// How many declarations were around the one it began in, and how deep in
    /// parentheses that was.
    around: usize,
    parens: usize,
    in_brackets: bool,
    /// The place of the attribute being read among its declaration's.
    current: Option<usize>,
}

/// The declaration or statement being read.
#[derive(Default)]
struct Declaration {
    /// Where its first token ends.
    start: Option<usize>,
    /// Parameters stand behind a name of its own, so it declares a function.
    is_function: bool,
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
    /// A part of it has been read.
    begun: bool,
    /// What is wrong with a machine option that a pragma had in force at any
    /// point of it.
    machine: Option<String>,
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
    fn open(&mut self, mark: u8) {
        if self.parens == 0 {
            let needed = if self.listed || self.typed { 1 } else { 2 };
            self.parameters = self.candidates >= needed;
            self.is_function |= self.parameters && mark == b'(';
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
    /// The attribute lists that are open, the innermost last.
    lists: Vec<List>,
    /// Where the token being read ends.
    at: usize,
    assembly: Option<Assembly>,
    after_bracket: bool,
    /// What is wrong with a machine option that a pragma has in force.
    machine: Option<String>,
    /// The same, as each `push_options` found it.
    pushed: Vec<Option<String>>,
    /// No pragma ends an option any more: one of them has a form that gcc
    /// ignores.
    stays: bool,
    /// How many names the links and attributes hold, each counted wherever it
    /// is held.
    held: usize,
}

/// The most [`Reader::held`] may be. A label counts for every name in front of
/// it, so one line can make it the square of its length; a unit that holds
/// every system header stays far below.
const HELD: usize = 2 << 20;

impl Reader {
    fn refuse(&mut self, why: impl Into<String>) {
        self.out.refused.get_or_insert(why.into());
    }

    fn take(&mut self, token: Token) {
        let after_bracket = take(&mut self.after_bracket);
        if !matches!(token, Token::Directive(_)) {
            self.now.start.get_or_insert(self.at);
            self.now.begun = true;
        }
        match token {
            Token::Text(text) => self.text(&text),
            Token::Word(word) => {
                if self.now.machine.is_none() {
                    self.now.machine.clone_from(&self.machine);
                }
                self.word(word);
            }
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
        } else if let Some(attribute) = self.attribute() {
            attribute.text.extend(text);
            attribute.arguments.push_str(&format!("{:?} ", String::from_utf8_lossy(text)));
        }
    }

    /// The attribute whose arguments are being read.
    fn attribute(&mut self) -> Option<&mut Attribute> {
        let list = self.lists.last()?;
        let declaration = match self.around.get_mut(list.around) {
            Some(declaration) => declaration,
            None => &mut self.now,
        };
        declaration.attributes.get_mut(list.current?)
    }

    /// Whether the innermost list is open right here, and not around the
    /// arguments of one of its attributes.
    fn in_list(&self) -> bool {
        self.lists.last().is_some_and(|l| l.around == self.around.len() && l.parens + 2 == self.now.parens)
    }

    fn open_list(&mut self, parens: usize, in_brackets: bool) {
        self.lists.push(List { around: self.around.len(), parens, in_brackets, current: None });
    }

    fn close_lists(&mut self) {
        let (around, parens) = (self.around.len(), self.now.parens);
        while self.lists.last().is_some_and(|l| around < l.around || around == l.around && parens <= l.parens) {
            self.lists.pop();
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
        // The operands of an `asm` are expressions, which can hold attributes.
        let is_list = matches!(word.as_str(), "__attribute__" | "__attribute");
        if self.assembly.as_ref().is_some_and(|a| !a.operands || self.lists.is_empty() && !is_list) {
            return;
        }
        if ASKS.contains(&word.as_str()) {
            let names = Arc::new(self.names(&self.now));
            self.hold(names.len());
            self.out.attributes.push(Placed::asks(&word, self.at, names));
        }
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
            _ if is_list => self.open_list(self.now.parens, false),
            _ if self.in_list() => self.named(&word),
            _ if !self.lists.is_empty() => {
                if let Some(attribute) = self.attribute() {
                    attribute.arguments.push_str(&word);
                    attribute.arguments.push(' ');
                }
            }
            _ => {
                if word == "_Noreturn" {
                    let name = "noreturn".to_string();
                    self.now.attributes.push(Attribute { written: name.clone(), name, ..Attribute::default() });
                }
                self.now.word(word);
            }
        }
    }

    /// An attribute's name, or the second half of one: `gnu::packed`.
    fn named(&mut self, word: &str) {
        let Some(list) = self.lists.last_mut() else { return };
        let name = word.trim_start_matches("__").trim_end_matches("__").to_string();
        let written = word.to_string();
        let half = list.current.and_then(|k| self.now.attributes.get_mut(k)).filter(|a| a.scope.is_some());
        if let Some(attribute) = half.filter(|a| a.name.is_empty()) {
            (attribute.name, attribute.written) = (name, written);
            return;
        }
        list.current = Some(self.now.attributes.len());
        let (in_brackets, in_parentheses) = (list.in_brackets, list.parens > 0);
        let attribute = Attribute { name, written, in_brackets, in_parentheses, ..Attribute::default() };
        self.now.attributes.push(attribute);
    }

    /// A mark in an open list: the end of an attribute, the `::` behind its
    /// scope, or a part of its arguments.
    fn mark_in_list(&mut self, mark: u8) {
        let in_list = self.in_list();
        let Some(list) = self.lists.last_mut() else { return };
        let (in_brackets, closes) = (list.in_brackets, self.now.parens <= list.parens + 3);
        if in_list && mark == b',' {
            list.current = None;
        }
        let Some(attribute) = self.attribute() else { return };
        match mark {
            b':' if in_list && in_brackets && attribute.scope.is_none() => {
                attribute.scope = Some(take(&mut attribute.name));
            }
            // The parentheses around the arguments.
            _ if in_list => {}
            b')' if closes => {}
            _ => {
                attribute.arguments.push(mark as char);
                if mark == b',' {
                    attribute.text.push(b',');
                }
            }
        }
    }

    /// Every name an attribute of `declaration` may stand on: the ones it
    /// declares, and what it stands in. A word of C itself is no name.
    fn names(&self, declaration: &Declaration) -> BTreeSet<String> {
        let is_name = |w: &&String| ![QUALIFIERS, TYPES, RECORDS].iter().any(|words| words.contains(&w.as_str()));
        self.around.iter().chain([declaration]).flat_map(|d| &d.words).filter(is_name).cloned().collect()
    }

    fn mark(&mut self, mark: u8, after_bracket: bool) {
        self.mark_in_list(mark);
        match mark {
            b'\\' => self.refuse(STRAY_BACKSLASH),
            b'(' | b'[' => {
                if mark == b'[' && after_bracket {
                    self.open_list(self.now.parens - 1, true);
                }
                self.after_bracket = mark == b'[';
                self.now.open(mark);
                if let Some(assembly) = &mut self.assembly {
                    assembly.open.get_or_insert(self.now.parens);
                }
            }
            b')' | b']' => {
                self.now.close();
                self.close_lists();
                if self.assembly.as_ref().and_then(|a| a.open).is_some_and(|open| self.now.parens < open) {
                    self.assembly();
                }
            }
            b':' => match &mut self.assembly {
                Some(assembly) => assembly.operands = true,
                None => self.now.labelled = self.now.words.len(),
            },
            b',' if !self.lists.is_empty() => {}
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
                self.close_lists();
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
        // Read once and not for each attribute: one line can hold thousands.
        let mut words: Option<Arc<BTreeSet<String>>> = None;
        let done = take(&mut self.now);
        self.placed(&done);
        self.declares(&done);
        for attribute in &done.attributes {
            if let Some(why) = attribute_objection(attribute) {
                return self.refuse(why);
            }
            let kind = match attribute.name.as_str() {
                "weak" | "weakref" if !body => Kind::Weak,
                "alias" => Kind::Alias,
                "const" | "pure" | "unsequenced" | "reproducible" => Kind::Pure,
                "target" | "target_clones" => match target_objection(&attribute.text) {
                    Some(why) => Kind::Machine(why),
                    None => continue,
                },
                _ => continue,
            };
            let names = words.get_or_insert_with(|| Arc::new(done.words.iter().cloned().collect())).clone();
            self.link(kind, names);
        }
        // A pragma reaches a function through any declaration of it, one
        // inside another function too.
        if let Some(why) = done.machine {
            let names = words.unwrap_or_else(|| Arc::new(done.words.into_iter().collect()));
            self.link(Kind::Machine(why), names);
        }
    }

    fn link(&mut self, kind: Kind, names: Arc<BTreeSet<String>>) {
        self.hold(names.len());
        self.out.links.push(Link { kind, names });
    }

    /// Counts what one more attribute, label or pragma says of `names` names.
    fn hold(&mut self, names: usize) {
        self.held += names;
        if self.held > HELD {
            self.refuse(
                "the code puts so many attributes, labels or pragmas on so many names that shipm does not read them all",
            );
        }
    }

    /// Keeps the attributes of a declaration that need a look at what the
    /// compared function uses.
    fn placed(&mut self, done: &Declaration) {
        if done.attributes.is_empty() {
            return;
        }
        let place = Place {
            span: done.start.unwrap_or(self.at)..=self.at,
            on_function: done.is_function,
            names: Arc::new(self.names(done)),
            is_inlined: done.attributes.iter().any(|a| a.name == "always_inline" && a.is_exact() && !a.in_parentheses),
            is_static: done.words.iter().any(|w| w == "static"),
            is_typedef: done.words.iter().any(|w| w == "typedef"),
            at_file_scope: self.around.is_empty(),
        };
        for attribute in &done.attributes {
            if let Some(placed) = Placed::read(attribute, &place) {
                self.hold(place.names.len());
                if self.out.refused.is_some() {
                    return;
                }
                self.out.attributes.push(placed);
            }
        }
    }

    /// Keeps what a declaration at file scope says about how its function is
    /// linked.
    fn declares(&mut self, done: &Declaration) {
        let says = |spellings: &[&str]| done.words.iter().any(|w| spellings.contains(&w.as_str()));
        let is_inline = says(&["inline", "__inline", "__inline__"]);
        if self.around.is_empty() && (is_inline || done.is_function) {
            self.out.declared.push(Declared {
                names: self.names(done),
                is_inline,
                is_extern: says(&["extern"]),
                is_static: says(&["static"]),
                is_function: done.is_function,
            });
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
                        self.link(Kind::Versioned, Arc::new(names));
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
            self.link(kind, Arc::new(self.now.words.iter().cloned().collect()));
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
        let mut plain = true;
        for token in Tokens::of(line) {
            plain &= matches!(token, Token::Word(_));
            match token {
                Token::Word(word) => words.push(word),
                Token::Text(part) => text.extend(part),
                Token::Mark(b',') => text.push(b','),
                _ => {}
            }
        }
        let names = |from: usize| words.iter().skip(from).cloned().collect();
        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["weak", ..] => {
                self.out.attributes.push(Placed::weak(self.at, Arc::new(names(1))));
                self.link(Kind::Weak, Arc::new(names(1)));
            }
            ["redefine_extname", ..] => self.link(Kind::Redefined, Arc::new(names(1))),
            ["scalar_storage_order", order, ..] if order != "default" => self.refuse(BYTE_ORDER),
            ["STDC", "FLOAT_CONST_DECIMAL64", ..] => {
                self.refuse("#pragma STDC FLOAT_CONST_DECIMAL64 is in the code, which the model checker does not read");
            }
            ["GCC", "target", ..] => {
                self.out.switches = true;
                if let Some(why) = target_objection(&text) {
                    let open = self.around.iter_mut().chain([&mut self.now]).filter(|d| d.begun);
                    for declaration in open {
                        declaration.machine.get_or_insert_with(|| why.clone());
                    }
                    self.machine.get_or_insert(why);
                }
            }
            // gcc ignores these with anything behind them.
            ["GCC", "push_options" | "pop_options" | "reset_options", ref rest @ ..] if !plain || !rest.is_empty() => {
                self.stays = true;
            }
            ["GCC", "push_options"] => self.pushed.push(self.machine.clone()),
            ["GCC", "pop_options"] if !self.stays => {
                if let Some(before) = self.pushed.pop() {
                    self.machine = before;
                }
            }
            ["GCC", "reset_options"] if !self.stays => self.machine = None,
            ["GCC", "optimize", ..] => {
                self.out.switches = true;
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

/// What is wrong with the options of a `target` or `target_clones`. gcc takes
/// no spaces around them.
fn target_objection(options: &[u8]) -> Option<String> {
    let options = String::from_utf8_lossy(options);
    // `default` is the clone with the build's own options.
    let mut named = options.split(',').filter(|o| !o.is_empty() && *o != "default");
    named.find_map(|option| {
        let why = machine_objection(option)?;
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '=' | '.' | '_' | '+');
        let name: String = option.chars().map(|c| if allowed(c) { c } else { '?' }).take(40).collect();
        Some(format!("the code sets the machine option {name}, {why}"))
    })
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

pub(super) enum Token<'a> {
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
pub(super) struct Tokens<'a> {
    bytes: &'a [u8],
    /// Where the last token began.
    pub start: usize,
    /// Behind it.
    pub at: usize,
    line_start: bool,
}

impl<'a> Tokens<'a> {
    pub fn of(unit: &'a str) -> Tokens<'a> {
        Tokens { bytes: unit.as_bytes(), start: 0, at: 0, line_start: true }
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
                self.start = self.at;
                self.at += line_len(rest);
                return Some(Token::Directive(&rest[..line_len(rest)]));
            } else {
                break;
            }
        }
        self.line_start = false;
        self.start = self.at;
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
