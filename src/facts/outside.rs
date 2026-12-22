//! What code in other files sees of a file's functions and variables, and
//! whether that is the same in both versions.
//!
//! The rest of a check compares what a function does when it is called. A
//! declaration decides more: whether a call in another file reaches this
//! function at all, whether two threads share a variable, and what type the
//! caller takes the result for. No token of the function has to change for
//! any of it, and a prototype, a typedef or a pragma far above can be where it
//! does.
//!
//! So gcc is asked, not the text. It compiles each version's declarations,
//! without the bodies of functions, and with a pointer of shipm's to each name
//! in question. The assembly it prints says how the linker finds the name
//! (`.globl`, `.hidden`, the symbol itself), the code that takes the address
//! whether each thread has its own, and the debugging information what its
//! type is, to the last member. None of it is run.
//!
//! All this costs one run of gcc per version, and only for a file whose text
//! outside the bodies differs between the two.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use super::dwarf::{self, Types};
use super::read::{declaration, lex, mates, Index, Kind, Shape, Token, ASM, ATTRIBUTE};
use crate::names::Tag;
use crate::parsed::ParsedUnit;
use crate::sandbox::{self, Folder, Job, COMPILER_MEMORY_CAP_BYTES};
use crate::tools::{self, Toolchain};

/// One way in which other files see a name differently. `in_new`: what it
/// says holds for the new version only, else for the old one only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    Static {
        in_new: bool,
    },
    PerThread {
        in_new: bool,
    },
    Weak {
        in_new: bool,
    },
    Defined {
        in_new: bool,
    },
    Symbol([String; 2]),
    Visibility([String; 2]),
    Type(Part, [String; 2]),
    /// It could not be found out, and why.
    Unknown(String),
}

/// What of a name has the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Itself,
    Result,
    /// Counted from 1.
    Parameter(usize),
}

impl Difference {
    /// As a reason says it of `name`.
    pub fn sentence(&self, name: &str) -> String {
        let version = |in_new: &bool| if *in_new { "new" } else { "old" };
        match self {
            Difference::Static { in_new } => format!("{name} is static in the {} version only", version(in_new)),
            Difference::PerThread { in_new } => {
                format!("each thread has its own {name} in the {} version only", version(in_new))
            }
            Difference::Weak { in_new } => {
                format!("another definition of {name} can take its place in the {} version only", version(in_new))
            }
            Difference::Defined { in_new } => {
                format!("the object file holds a definition of {name} in the {} version only", version(in_new))
            }
            Difference::Symbol([old, new]) => {
                format!("the linker knows {name} as {old} in the old version and as {new} in the new version")
            }
            Difference::Visibility([old, new]) => format!(
                "to other libraries {name} has the visibility {old} in the old version and {new} in the new version"
            ),
            Difference::Type(part, [old, new]) => {
                let what = match part {
                    Part::Itself => name.to_string(),
                    Part::Result => format!("what {name} returns"),
                    Part::Parameter(n) => format!("parameter {n} of {name}"),
                };
                format!("to other files {what} is {old} in the old version and {new} in the new version")
            }
            Difference::Unknown(why) => format!("what other files see of {name} could not be found out: {why}"),
        }
    }
}

/// The names other files see differently in the two versions of a file.
#[derive(Debug, Default)]
pub struct Outside {
    differs: BTreeMap<String, Vec<Difference>>,
    /// Why nothing is known of any name.
    unknown: Option<String>,
}

impl Outside {
    /// Asks gcc about every function and variable that both versions declare,
    /// for at most `timeout`. `visibility` is what the build gives a name that
    /// says nothing of it (`-fvisibility=`).
    pub fn compare(
        tc: &Toolchain,
        [old, new]: [&ParsedUnit; 2],
        visibility: Option<&str>,
        timeout: Duration,
    ) -> Outside {
        let units = [old, new];
        let Some(texts) = outlines(units) else { return Outside::default() };
        let declared = units.map(Declared::of);
        let names = names(&declared);
        let tag = Tag::of(&units.map(|u| u.unit.text()));
        let ask = |k: usize| {
            Asking { tc, tag: &tag, names: &names, visibility, timeout }.ask(&texts[k], units[k].gnu89_inline)
        };
        let (old, new) = std::thread::scope(|scope| {
            let old = tools::spawn(scope, || ask(0));
            let new = ask(1);
            (old.join().unwrap_or_else(|_| bail!("reading the declarations stopped")), new)
        });
        let answers = match (old, new) {
            (Ok(old), Ok(new)) => [old, new],
            (Err(e), _) | (_, Err(e)) => {
                return Outside { unknown: Some(tag.remove(&format!("{e:#}"))), ..Outside::default() };
            }
        };
        let mut differs = BTreeMap::new();
        for (k, name) in names.iter().enumerate() {
            let found = name.differences([&answers[0], &answers[1]], k, &tag);
            if !found.is_empty() {
                differs.insert(name.name.to_string(), found);
            }
        }
        for (name, in_old) in &declared[0].inside {
            if let Some(in_new) = declared[1].inside.get(name).filter(|in_new| *in_new != in_old) {
                differs.entry(name.to_string()).or_default().push(Difference::PerThread { in_new: *in_new });
            }
        }
        Outside { differs, unknown: None }
    }

    pub fn is_empty(&self) -> bool {
        self.differs.is_empty() && self.unknown.is_none()
    }

    /// Why nothing is known of any name of the file.
    pub fn unknown(&self) -> Option<&str> {
        self.unknown.as_deref()
    }

    /// What differs about `name`.
    pub fn of(&self, name: &str) -> &[Difference] {
        self.differs.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Difference])> {
        self.differs.iter().map(|(name, found)| (name.as_str(), found.as_slice()))
    }
}

/// Whether the two versions declare everything in the same words, so that
/// nothing has to be asked.
pub fn declared_alike(old: &ParsedUnit, new: &ParsedUnit) -> bool {
    outlines([old, new]).is_none()
}

/// The declarations of both, unless they are the same.
fn outlines(units: [&ParsedUnit; 2]) -> Option<[String; 2]> {
    let texts = units.map(|u| outline(u.unit.text(), &u.declared));
    (texts[0] != texts[1]).then_some(texts)
}

/// Whether the two versions declare the function `name` in other words, apart
/// from its definition: what is left to go by when gcc could not be asked.
pub fn declared_in_other_words(name: &str, old: &ParsedUnit, new: &ParsedUnit) -> bool {
    let words = |unit: &ParsedUnit| -> BTreeSet<String> {
        let items = unit.declared.named(name).iter().map(|id| &unit.declared.items[*id as usize]);
        let prototypes = items.filter(|item| item.body.is_none());
        prototypes.map(|item| written(&lex(&unit.unit.text()[item.span.clone()]))).collect()
    };
    words(old) != words(new)
}

/// What gcc is asked about.
struct Name<'a> {
    name: &'a str,
    is_function: bool,
    /// Both versions define it.
    is_defined: bool,
}

const PER_THREAD: &[&str] = &["__thread", "_Thread_local", "thread_local"];

/// What one version declares, most of it at file scope.
#[derive(Default)]
struct Declared<'a> {
    /// The functions it defines, those it only declares, and its variables.
    functions: BTreeSet<&'a str>,
    prototypes: BTreeSet<&'a str>,
    variables: BTreeSet<&'a str>,
    /// Every word in the body of a function.
    words: HashSet<&'a str>,
    /// The variables of other files that only a body declares, each with
    /// whether every thread has its own. gcc cannot be asked about one from
    /// outside that body.
    inside: BTreeMap<&'a str, bool>,
}

impl<'a> Declared<'a> {
    /// Read by the words, as everything here is: the syntax tree does not know
    /// `_Thread_local`.
    fn of(unit: &'a ParsedUnit) -> Declared<'a> {
        let mut out = Declared::default();
        for item in &unit.declared.items {
            let all = lex(&unit.unit.text()[item.span.clone()]);
            let body = item.body.and_then(|b| all.iter().position(|t| t.start == b - item.span.start));
            let end = body.unwrap_or(all.len() - usize::from(all.last().is_some_and(|t| t.is(b';'))));
            let mates = mates(&all);
            let head = declaration(&all, &mates, 0..end);
            for d in head.declared.iter().filter(|_| !head.is_typedef) {
                let sort = match (body, d.shape) {
                    (Some(_), _) => &mut out.functions,
                    (None, Shape::Function) if d.arrays == 0 => &mut out.prototypes,
                    _ => &mut out.variables,
                };
                sort.insert(d.name);
            }
            let body = body.unwrap_or(all.len())..all.len();
            out.words.extend(all[body.clone()].iter().filter(|t| t.kind == Kind::Word).map(|t| t.text));
            for at in body.filter(|i| all[*i].is_word(&["extern"])) {
                let ends = |t: &Token| t.is(b';') || t.is(b'{') || t.is(b'}');
                let start = all[..at].iter().rposition(ends).map_or(0, |i| i + 1);
                let end = all[at..].iter().position(ends).map_or(all.len(), |n| at + n);
                let per_thread = all[start..end].iter().any(|t| t.is_word(PER_THREAD));
                for d in declaration(&all, &mates, start..end).declared {
                    *out.inside.entry(d.name).or_default() |= per_thread;
                }
            }
        }
        out
    }
}

/// The functions both versions define, the variables both declare, and the
/// functions of other files that a body names.
fn names<'a>([old, new]: &[Declared<'a>; 2]) -> Vec<Name<'a>> {
    let both = |a: &BTreeSet<&'a str>, b: &BTreeSet<&'a str>| a.intersection(b).copied().collect::<Vec<_>>();
    let mut out = Vec::new();
    let mut add = |names: Vec<&'a str>, is_function, is_defined| {
        out.extend(names.into_iter().map(|name| Name { name, is_function, is_defined }));
    };
    add(both(&old.functions, &new.functions), true, true);
    let mut outside = both(&old.prototypes, &new.prototypes);
    outside.retain(|name| {
        [old, new].iter().any(|d| d.words.contains(name)) && ![old, new].iter().any(|d| d.functions.contains(name))
    });
    add(outside, true, false);
    add(both(&old.variables, &new.variables), false, true);
    out
}

impl Name<'_> {
    /// How the two versions' answers to question `k` differ.
    fn differences(&self, answers: [&Answers; 2], k: usize, tag: &Tag) -> Vec<Difference> {
        let [Some((old, old_thread)), Some((new, new_thread))] = answers.map(|a| a.refs.get(&k)) else {
            return vec![Difference::Unknown("gcc gives it no address".into())];
        };
        let mut out = Vec::new();
        let none = Symbol::default();
        let [was, is] = [(answers[0], old), (answers[1], new)].map(|(a, name)| a.symbols.get(name).unwrap_or(&none));
        if old_thread != new_thread {
            out.push(Difference::PerThread { in_new: *new_thread });
        }
        let are_static = [was.is_static(), is.is_static()];
        if are_static[0] != are_static[1] {
            out.push(Difference::Static { in_new: are_static[1] });
        } else if !are_static[0] {
            if old != new {
                out.push(Difference::Symbol([tag.remove(old), tag.remove(new)]));
            }
            if self.is_function && self.is_defined && was.is_defined() != is.is_defined() {
                out.push(Difference::Defined { in_new: is.is_defined() });
            }
            if was.is_defined() && is.is_defined() {
                if was.is_weak != is.is_weak {
                    out.push(Difference::Weak { in_new: is.is_weak });
                }
                if was.visibility() != is.visibility() {
                    out.push(Difference::Visibility([was, is].map(|s| s.visibility().to_string())));
                }
            }
        }
        // Nobody else reads what is static in both, and the functions of this
        // file that do are compared themselves. A function's address may be
        // handed out all the same.
        if self.is_function || are_static != [true, true] {
            let asked = tag.apply(&format!("shipm_type_{k}"));
            let types = answers.map(|a| &a.types);
            out.extend(match self.is_function {
                true => dwarf::function(types, &asked),
                false => dwarf::variable(types, &asked),
            });
        }
        out
    }
}

/// Words with which a declaration inside a body can say something about a
/// name of the file.
const SAYS: &[&str] = &["extern"];

/// The unit without what is in its functions, and without the places its
/// lines came from. A body that may declare something for the whole file
/// stays: `extern int f(void) __attribute__((visibility("hidden")));`.
fn outline(unit: &str, index: &Index) -> String {
    let mut out = String::new();
    for item in &index.items {
        let text = &unit[item.span.clone()];
        let Some(body) = item.body.map(|at| at - item.span.start) else {
            out.push_str(&written(&lex(text)));
            continue;
        };
        out.push_str(&written(&lex(&text[..body])));
        let inside = lex(&text[body..]);
        let says = |(i, t): (usize, &Token)| match t.kind {
            Kind::Word => t.is_word(SAYS) || t.is_word(ATTRIBUTE) || t.is_word(ASM),
            Kind::Directive => pragma(t.text).is_some(),
            _ => t.is(b'[') && inside.get(i + 1).is_some_and(|t| t.is(b'[')),
        };
        match inside.iter().enumerate().any(says) {
            true => out.push_str(&written(&inside)),
            false => out.push_str("{}\n"),
        }
    }
    out
}

/// The tokens with a space between those that had any, and each pragma on a
/// line of its own.
fn written(all: &[Token]) -> String {
    let mut out = String::new();
    let mut end = None;
    for t in all {
        if t.kind == Kind::Directive {
            if let Some(pragma) = pragma(t.text) {
                let _ = write!(out, "\n{pragma}\n");
            }
            end = Some(0);
            continue;
        }
        if end.is_some_and(|end| end < t.start) {
            out.push(' ');
        }
        out.push_str(t.text);
        end = Some(t.end());
    }
    out.push('\n');
    out
}

/// A `#pragma` line that is not about warnings.
fn pragma(line: &str) -> Option<&str> {
    let words = line.trim_start().strip_prefix(['#']).or_else(|| line.trim_start().strip_prefix("%:"))?;
    let mut words = words.split_whitespace();
    (words.next()? == "pragma" && !(words.next() == Some("GCC") && words.next() == Some("diagnostic"))).then_some(line)
}

/// The file the lines of a question are said to be from.
const ASKED: &str = "shipm_ask";

struct Asking<'a> {
    tc: &'a Toolchain,
    tag: &'a Tag,
    names: &'a [Name<'a>],
    visibility: Option<&'a str>,
    timeout: Duration,
}

impl Asking<'_> {
    fn ask(&self, outline: &str, gnu89_inline: bool) -> Result<Answers> {
        let folder = tools::folder(tempfile::Builder::new().prefix("shipm-seen-"))?;
        let mut left_out = BTreeSet::new();
        // Of a few names gcc gives no address: `register long top asm("r15")`.
        for _ in 0..3 {
            let mut text = outline.to_string();
            for (k, name) in self.names.iter().enumerate().filter(|(k, _)| !left_out.contains(k)) {
                let name = name.name;
                let asked = format!(
                    "\n# {} \"{ASKED}\"\n__typeof__({name}) *shipm_type_{k}; void shipm_ref_{k}(void) {{ extern \
                     volatile unsigned long shipm_sink; shipm_sink = (unsigned long)&{name}; }}\n",
                    k + 1
                );
                text.push_str(&self.tag.apply(&asked));
            }
            fs::write(folder.path().join("seen.i"), text)?;
            let mut argv = vec![self.tc.cc.to_string_lossy().into_owned()];
            argv.extend(ARGUMENTS.iter().map(|a| a.to_string()));
            argv.extend(self.visibility.map(|v| format!("-fvisibility={v}")));
            argv.extend(gnu89_inline.then(|| "-fgnu89-inline".to_string()));
            argv.extend(["-x", "cpp-output", "seen.i", "-o", "seen.s"].map(String::from));
            let job = Job {
                argv: &argv,
                folder: Folder::Writable(folder.path()),
                timeout: self.timeout,
                memory_bytes: Some(COMPILER_MEMORY_CAP_BYTES),
                ..Job::default()
            };
            let done = sandbox::run(self.tc, &job)?;
            if done.timed_out {
                bail!("time cap");
            }
            if done.output.status.success() {
                let printed = fs::read(folder.path().join("seen.s"))?;
                return Answers::read(&String::from_utf8_lossy(&printed), self.tag, self.names.len());
            }
            let said = String::from_utf8_lossy(&done.output.stderr).into_owned();
            let file = format!("{}:", self.tag.apply(ASKED));
            let known = left_out.len();
            for line in said.lines().filter(|l| l.contains("error: ")) {
                let asked = line.strip_prefix(&file).and_then(|l| l.split(':').next()?.parse::<usize>().ok());
                let Some(k) = asked.and_then(|k| k.checked_sub(1)) else {
                    bail!("gcc does not compile the declarations: {}", line.split_once("error: ").map_or("", |l| l.1));
                };
                left_out.insert(k);
            }
            if left_out.len() == known {
                bail!("gcc does not compile the declarations");
            }
        }
        bail!("gcc does not compile the questions")
    }
}

/// `-dA` names every part of the debugging information in a comment. Without
/// `-fPIE` an address is one operand: `$name`, `$name@tpoff`.
const ARGUMENTS: &[&str] = &[
    "-w",
    "-O0",
    "-gdwarf-5",
    "-S",
    "-dA",
    "-fno-pie",
    "-fno-asynchronous-unwind-tables",
    "-fmax-errors=0",
    "-fno-diagnostics-show-caret",
];

/// How the linker sees a symbol.
#[derive(Debug, Clone, Default)]
struct Symbol {
    is_global: bool,
    is_weak: bool,
    /// `.comm`: other files see it, unless it is `.local` as well.
    is_common: bool,
    is_local: bool,
    has_label: bool,
    visibility: Option<String>,
}

impl Symbol {
    fn is_defined(&self) -> bool {
        self.has_label || self.is_common
    }

    /// It is defined here, for this file alone.
    fn is_static(&self) -> bool {
        self.is_defined() && !self.is_global && !self.is_weak && !(self.is_common && !self.is_local)
    }

    fn visibility(&self) -> &str {
        self.visibility.as_deref().unwrap_or("default")
    }
}

/// What gcc said about one version.
#[derive(Debug, Default)]
struct Answers {
    symbols: HashMap<String, Symbol>,
    /// By question: the symbol, and whether each thread has its own.
    refs: HashMap<usize, (String, bool)>,
    types: Types,
}

impl Answers {
    fn read(assembly: &str, tag: &Tag, asked: usize) -> Result<Answers> {
        // gcc prints it behind all code, so whatever an `asm` of the code
        // under check prints stands before the last one.
        let (code, debug) = assembly.rsplit_once("\t.section\t.debug_info,").context("gcc gave no types")?;
        let types = Types::read(debug.split("\n\t.section\t").next().unwrap_or(debug));
        let mut answers = Answers { types, ..Answers::default() };
        let [begin, end] = [tag.apply("shipm_ref_"), tag.apply("\t.size\tshipm_ref_")];
        let mut asking = None;
        for line in code.lines() {
            if let Some(k) = line.strip_prefix(&begin).and_then(|l| l.strip_suffix(':')?.parse::<usize>().ok()) {
                asking = Some(k);
                continue;
            }
            if line.starts_with(&end) {
                asking = None;
            }
            match asking {
                Some(k) if k < asked => {
                    if let Some(found) = address(line) {
                        answers.refs.entry(k).or_insert(found);
                    }
                }
                _ => line.split(';').for_each(|part| answers.directive(part)),
            }
        }
        Ok(answers)
    }

    fn directive(&mut self, line: &str) {
        let line = line.split('#').next().unwrap_or(line);
        if let Some(label) = line.strip_suffix(':').filter(|l| !l.starts_with([' ', '\t', '.'])) {
            self.symbols.entry(label.to_string()).or_default().has_label = true;
            return;
        }
        let mut words = line.split([' ', '\t', ',']).filter(|w| !w.is_empty());
        let Some(kind) = words.next().filter(|w| w.starts_with('.')) else { return };
        for name in words {
            let symbol = match kind {
                ".globl" | ".global" | ".weak" | ".hidden" | ".protected" | ".internal" | ".comm" | ".local" => {
                    self.symbols.entry(name.to_string()).or_default()
                }
                _ => return,
            };
            match kind {
                ".globl" | ".global" => symbol.is_global = true,
                ".weak" => symbol.is_weak = true,
                ".local" => symbol.is_local = true,
                ".comm" => {
                    symbol.is_common = true;
                    return; // Its size and alignment follow.
                }
                kind => symbol.visibility = Some(kind[1..].to_string()),
            }
        }
    }
}

/// The symbol whose address an instruction takes, and whether it is counted
/// from where the thread's own variables begin.
fn address(line: &str) -> Option<(String, bool)> {
    let ends = |c: char| c == ',' || c == '(' || c.is_whitespace();
    let operands = line.split(ends).filter(|word| !word.is_empty());
    operands.skip(1).find_map(|word| {
        if let Some((symbol, _)) = word.split_once("@gottpoff") {
            return Some((symbol.to_string(), true));
        }
        let name = word.strip_prefix('$')?;
        match name.split_once("@tpoff") {
            Some((symbol, _)) => Some((symbol.to_string(), true)),
            None => Some((name.to_string(), false)),
        }
    })
}
