//! Reading the program CBMC will check, and refusing one that holds what the
//! code under check should not have put there.
//!
//! The check links both versions of the code with the harness. Text rules
//! alone cannot tell what comes out: an assembler label gives a function
//! another name, an alias sends the harness's own call elsewhere, and a
//! string escape hides both. So after linking, `goto-instrument
//! --show-goto-functions --json-ui` lists the program as CBMC sees it,
//! [`read`] takes from it what the rules need, and [`objection`] says what is
//! wrong with it. [`Source`] and [`link_objection`] hold the rules about the
//! code's text, for what leaves no trace in the linked program.
//!
//! An objection makes the function's outcome `unknown`. Nothing here can turn
//! a result into `same`.

mod attributes;
mod expressions;
mod order;
mod passed;
mod readings;
mod source;
mod unseen;
mod written;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, bail, Context, Result};

use crate::behind::ASSUMING;
use crate::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};

pub use attributes::{attribute_objection, constructor_with_parameters, inline_definitions};
pub use expressions::{Half, Held, Misread};
pub use order::Order;
pub use passed::{Cast, Leads, Passed};
pub use readings::Readings;
pub use source::{link_objection, Names, Source};
pub use unseen::{undeclared_arguments, unseen, written, Variables};
pub use written::{unmodelled_writes, Written};

/// One function of the linked program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub has_body: bool,
    /// The statements the rules are about, in the order they stand.
    pub statements: Vec<Statement>,
    /// Functions it calls by name.
    pub calls: BTreeSet<String>,
    /// The ones of these it hands at least one argument.
    pub gives: BTreeSet<String>,
    /// Functions it names as a value: a callback, an entry of a table.
    pub takes: BTreeSet<String>,
    /// Variables outside every function that it names.
    pub mentions: BTreeSet<String>,
    /// Variables it assigns to, its own among them.
    pub sets: BTreeSet<String>,
    /// The ones of these it gives any value at all. That is how CBMC starts
    /// a variable the program declares and does not define.
    pub sets_to_anything: BTreeSet<String>,
    /// Variables whose address it takes, a part's among them.
    pub addresses: BTreeSet<String>,
    /// It writes through a pointer.
    pub stores: bool,
    /// What it does that gcc's program does otherwise.
    pub misreads: BTreeSet<Misread>,
    /// What together with another part of the program does.
    pub halves: BTreeSet<Half>,
    /// What it hands more arguments than the callee's declaration names:
    /// those after `...`, and all of them where the declaration is `f()`.
    /// `None` is a call through a pointer. Each with these arguments alone.
    pub hands_more_to: BTreeSet<(Option<String>, Vec<Handed>)>,
    /// What it hands to any function that can lead to memory.
    pub passes: BTreeSet<Passed>,
    /// Pointers it makes something else of.
    pub casts: BTreeSet<Cast>,
    /// The structures and unions in it, by CBMC's names for their types.
    pub records: BTreeSet<String>,
}

impl Function {
    pub fn hands_an_enum(&self) -> bool {
        self.hands_more_to.iter().flat_map(|(_, arguments)| arguments).any(|a| matches!(a, Handed::Enum(_)))
    }
}

/// An argument that the callee's declaration says no type of, as CBMC sees
/// it. It is as the call has it: CBMC promotes nothing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Handed {
    Integer {
        bits: usize,
        signed: bool,
    },
    /// An enum, by CBMC's name for it.
    Enum(String),
    Float {
        bits: usize,
    },
    /// A pointer to `char`.
    Text,
    /// An array of `char`, or a pointer to its start made a `void *`.
    Array,
    Other,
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
    /// Outside functions the check generated stand-ins for, and library
    /// functions it has definitions of. These keep their own names.
    pub stand_ins: BTreeSet<String>,
    /// Library functions the harness and the stand-ins call.
    pub harness_calls: BTreeSet<String>,
    /// Functions of either version whose address the stand-ins compare with
    /// what they are handed. They never call one.
    pub harness_names: BTreeSet<String>,
    /// The old version's own checks are assumptions, which the check made of
    /// them (see [`crate::behind`]). Only for a program whose old version is
    /// one that an audit without this has passed: an assumption its code
    /// holds would not be told apart.
    pub old_assumes: bool,
    /// The names each version declares `const` or `pure` (see
    /// [`Source::pure`]).
    pub old_pure: BTreeSet<String>,
    pub new_pure: BTreeSet<String>,
    /// The tags of the structures and unions that hold no pointer.
    pub without_pointers: BTreeSet<String>,
}

impl Known {
    fn pure(&self, version: Version) -> &BTreeSet<String> {
        match version {
            Version::Old => &self.old_pure,
            Version::New => &self.new_pure,
        }
    }
}

/// Library functions that change nothing, for a function that says the same
/// of itself.
const CHANGE_NOTHING: &[&str] = &[
    "abs",
    "isalnum",
    "isalpha",
    "isblank",
    "iscntrl",
    "isdigit",
    "isgraph",
    "islower",
    "isprint",
    "ispunct",
    "isspace",
    "isupper",
    "isxdigit",
    "labs",
    "llabs",
    "memchr",
    "memcmp",
    "strcasecmp",
    "strchr",
    "strcmp",
    "strlen",
    "strncasecmp",
    "strncmp",
    "strnlen",
    "strrchr",
    "strstr",
    "tolower",
    "toupper",
];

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
struct Given {
    old: String,
    new: String,
    harness: String,
    /// The start of a library function's stand-in that assumes what the
    /// function needs and then calls it.
    assuming: String,
}

impl Given {
    fn of(known: &Known) -> Given {
        Given {
            old: known.tag.apply(OLD_SUFFIX),
            new: known.tag.apply(NEW_SUFFIX),
            harness: known.tag.apply("shipm_"),
            assuming: known.tag.apply(ASSUMING),
        }
    }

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
    let names = Given::of(known);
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
            let named = f.takes.iter().filter(|c| !known.harness_names.contains(*c));
            if let Some(callee) = f.calls.iter().chain(named).find(|c| !harness_may_call(c, known, &names)) {
                return Some(format!(
                    "the code redirects a call the harness makes to {}, so the comparison cannot be trusted",
                    shown(names.source(callee))
                ));
            }
        } else if let Some((version, source)) = names.version(&f.name) {
            let is_the_checks = known.old_assumes && version == Version::Old;
            if f.statements.contains(&Statement::Assume) && !is_the_checks {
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

    // Every variable starts with a value there; one that any value will do for
    // is defined in neither file.
    let initialize = by_name.get("__CPROVER_initialize");
    let defined_here =
        |v: &&String| initialize.is_some_and(|i| i.sets.contains(*v) && !i.sets_to_anything.contains(*v));
    let calls = |version: Version, callee: &String| {
        by_name.values().any(|f| f.name.ends_with(names.suffix(version)) && f.calls.contains(callee))
    };
    if let Some(why) = initialize.and_then(|f| misread(f, known)) {
        return Some(format!("the initial value of a variable {why}"));
    }
    let reached = reached(&by_name, &entry);
    for version in [Version::Old, Version::New] {
        let of_version = |f: &&&Function| names.version(&f.name).is_some_and(|(v, _)| v == version);
        let all: Vec<&Function> =
            reached.iter().filter_map(|name| by_name.get(name)).filter(of_version).copied().collect();
        let initial = initialize.into_iter().copied();
        if let Some(f) = reads_a_pointer_as_number(&all, initial.chain(all.iter().copied()), &by_name, known) {
            return Some(format!("{} {POINTER_BYTES}", shown(names.source(&f.name))));
        }
    }
    for f in reached.iter().filter_map(|name| by_name.get(name)) {
        let Some((version, source)) = names.version(&f.name) else { continue };
        if f.statements.contains(&Statement::Assembly { barrier: false }) {
            return Some(format!(
                "{} contains inline assembly in the {} version, which the model checker leaves out",
                shown(source),
                version.word()
            ));
        }
        if let Some(why) = misread(f, known) {
            return Some(format!("{} {why}", shown(source)));
        }
        let other = version.other();
        let moved = |name: &&String| by_name.contains_key(format!("{name}{}", names.suffix(other)).as_str());
        // Every variable the old version's file defines carries its suffix.
        let borrowed = |v: &&String| {
            version == Version::Old
                && defined_here(v)
                && !(v.ends_with(&names.old) || v.starts_with(&names.harness) || v.starts_with("__CPROVER_"))
        };
        let callee = f.calls.iter().chain(&f.takes).find(moved);
        if let Some(name) = callee.or_else(|| f.mentions.iter().find(borrowed)) {
            return Some(format!(
                "{} is defined in this file in the {} version only, and the {} version uses one from outside it",
                shown(name),
                other.word(),
                version.word()
            ));
        }
        for callee in &f.calls {
            let source = names.source(callee);
            if !known.pure(version).contains(source) {
                continue;
            }
            // The compiler may leave out a call to a function that says it
            // changes nothing. For CBMC the word means nothing.
            if names.version(callee).is_some() {
                if changes_something(&by_name, callee, known, &names) {
                    return Some(format!(
                        "{} is declared const or pure in the {} version and may change something, so the compiler may \
                         leave out calls to it that the model checker makes",
                        shown(source),
                        version.word()
                    ));
                }
            } else if !known.pure(other).contains(source) && !CHANGE_NOTHING.contains(&source) && calls(other, callee) {
                return Some(format!(
                    "{} is declared const or pure in the {} version only, so the compiler may leave out calls to it \
                     that the model checker makes",
                    shown(source),
                    version.word()
                ));
            }
        }
    }
    None
}

const POINTER_BYTES: &str =
    "reads the bytes of a pointer, which depend on where the machine puts things and not on the inputs alone";

/// The first of `readers` that may read a pointer as a number, by a union or
/// a `void *`, after one of `writers` put it there or lent it.
fn reads_a_pointer_as_number<'a>(
    readers: &[&'a Function],
    writers: impl Iterator<Item = &'a Function>,
    by_name: &BTreeMap<&str, &Function>,
    known: &Known,
) -> Option<&'a Function> {
    let is_pointer = |held: &Held| match held {
        Held::Pointer => true,
        Held::Number => false,
        Held::In(tag) => holds_pointer(tag, known),
    };
    let (mut unions, mut lent) = (BTreeSet::new(), false);
    for half in writers.flat_map(|f| &f.halves) {
        match half {
            Half::Puts(tag, held) if is_pointer(held) => {
                unions.insert(tag);
            }
            // What a function outside does with it is not in the model.
            Half::Lends(held, to) if to.as_ref().is_none_or(|to| by_name.contains_key(to.as_str())) => {
                lent |= is_pointer(held);
            }
            _ => {}
        }
    }
    readers.iter().copied().find(|f| {
        f.halves.iter().any(|half| match half {
            Half::Reads(tag, held) => unions.contains(tag) && !is_pointer(held),
            Half::Views => lent,
            _ => false,
        })
    })
}

/// What `f` does that gcc's program does otherwise, or `None`.
fn misread(f: &Function, known: &Known) -> Option<&'static str> {
    f.misreads.iter().find_map(|m| match m {
        Misread::Address => Some(
            "uses a pointer as a number, which depends on where the machine puts things and not on the inputs alone",
        ),
        Misread::BytesOf(tag) if !holds_pointer(tag, known) => None,
        Misread::Bytes | Misread::BytesOf(_) => Some(POINTER_BYTES),
        Misread::FunctionStep => {
            Some("computes with a pointer to a function, which the compiler and the model checker do differently")
        }
        Misread::Vector => {
            Some("casts a vector to a type of another shape, which the compiler and the model checker do differently")
        }
    })
}

/// Whether a value of the structure or union with this tag holds a pointer.
/// goto-cc spells out one that has no tag in the source: `#anon#ST[*{S32}'p']`.
/// It numbers a second type of one name (`s$link1`).
fn holds_pointer(tag: &str, known: &Known) -> bool {
    let tag = tag.strip_prefix("tag-").unwrap_or(tag);
    match tag.starts_with("#anon") {
        true => tag.contains("*{"),
        false => !known.without_pointers.contains(tag.split("$link").next().unwrap_or(tag)),
    }
}

/// Whether a call to `start` can change anything but its own variables, or
/// reaches code that cannot be read here.
fn changes_something(by_name: &BTreeMap<&str, &Function>, start: &str, known: &Known, names: &Given) -> bool {
    let lasting = by_name.get("__CPROVER_initialize").map(|f| &f.sets);
    let mut queue = vec![start];
    let mut seen = BTreeSet::new();
    while let Some(name) = queue.pop() {
        let name = name.strip_prefix(&names.assuming).unwrap_or(name);
        if !seen.insert(name) {
            continue;
        }
        // The check's own definition of a library function.
        if known.stand_ins.contains(name) && CHANGE_NOTHING.contains(&name) {
            continue;
        }
        let Some(f) = by_name.get(name) else {
            let harmless =
                CHANGE_NOTHING.contains(&name) || ["__builtin_", "__CPROVER_"].iter().any(|p| name.starts_with(p));
            if harmless {
                continue;
            }
            return true;
        };
        let version = names.version(name).map(|(version, _)| version);
        let foreign = version.is_none();
        let acts = |s: &Statement| match s {
            Statement::Assembly { barrier } => !barrier,
            Statement::Assume => !(known.old_assumes && version == Some(Version::Old)),
            Statement::PointerCall => true,
        };
        // The marks of `reach` are the check's own.
        let theirs = |v: &&String| !v.starts_with(&names.harness);
        let keeps = f.sets.iter().filter(theirs).any(|v| lasting.is_none_or(|l| l.contains(v)));
        if foreign || f.stores || keeps || f.statements.iter().any(acts) {
            return true;
        }
        queue.extend(f.calls.iter().map(String::as_str));
    }
    false
}

/// The functions that run before the harness: the constructors of either file
/// and everything they reach, with a body or without. Empty when neither file
/// has a constructor.
pub fn before_harness(program: &[Function]) -> BTreeSet<String> {
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    let Some(initialize) = by_name.get("__CPROVER_initialize") else { return BTreeSet::new() };
    let started: BTreeSet<&String> = initialize.calls.iter().collect();
    let on_the_way = reached(&by_name, "").into_iter().filter_map(|name| by_name.get(name));
    let named = on_the_way.flat_map(|f| f.calls.iter().chain(&f.takes));
    started.into_iter().chain(named).cloned().collect()
}

/// The functions without a body: code outside both files, the C library, and
/// CBMC's own.
pub fn undefined(program: &[Function]) -> BTreeSet<String> {
    program.iter().filter(|f| !f.has_body).map(|f| f.name.clone()).collect()
}

/// The functions outside both files that either version can hand more
/// arguments than their declaration names. A call through a pointer can reach
/// every outside function used as a value.
pub fn handed_more(program: &[Function], known: &Known) -> BTreeSet<String> {
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    let entry = known.tag.apply(ENTRY);
    let reached = reached(&by_name, &entry);
    let running = || reached.iter().chain(&["__CPROVER_initialize"]).filter_map(|name| by_name.get(name));
    let mut handed = BTreeSet::new();
    for (callee, _) in running().flat_map(|f| &f.hands_more_to) {
        match callee {
            Some(name) => handed.extend([name]),
            None => handed.extend(running().flat_map(|f| &f.takes)),
        }
    }
    let is_outside = |name: &&&String| !by_name.contains_key(name.as_str()) && !name.starts_with("__CPROVER_");
    handed.iter().filter(is_outside).map(|name| name.to_string()).collect()
}

fn harness_may_call(callee: &str, known: &Known, names: &Given) -> bool {
    callee.starts_with(&names.harness)
        || callee.starts_with("__CPROVER_")
        || known.harness_calls.contains(callee)
        || names.version(callee).is_some_and(|(_, source)| source == known.target)
}

/// Every function with a body that can run once CBMC starts at `entry`:
/// those named on the way as a call or a value, and the constructors, which
/// run before it.
fn reached<'a>(by_name: &BTreeMap<&'a str, &'a Function>, entry: &'a str) -> BTreeSet<&'a str> {
    let constructors = by_name.get("__CPROVER_initialize").into_iter().flat_map(|f| &f.calls);
    reached_from(by_name, constructors.map(String::as_str).chain([entry]).collect())
}

/// The same from the functions in `queue`, without the constructors.
fn reached_from<'a>(by_name: &BTreeMap<&'a str, &'a Function>, mut queue: Vec<&'a str>) -> BTreeSet<&'a str> {
    let initialize = by_name.get("__CPROVER_initialize");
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
        let (takes, others) = std::mem::take(&mut f.takes).into_iter().partition(|name| names.contains(name));
        f.takes = takes;
        // `f::1::x` is a variable of a function, and `tag-s` a structure.
        f.mentions = others;
        f.records = f.mentions.iter().filter(|name| name.contains("tag-")).cloned().collect();
        f.mentions.retain(|name| !name.contains("::") && !name.starts_with("tag-"));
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
    expressions: expressions::Reader,
    addresses: BTreeSet<String>,
}

/// The parts of an instruction the rules need.
#[derive(Default)]
struct Instruction {
    id: Option<String>,
    statement: Option<String>,
    /// The symbol that is the code's second operand: the callee, in a call
    /// by name.
    second: Option<String>,
    /// A call hands over an argument.
    has_arguments: bool,
    /// The template of an assembly statement.
    template: Option<String>,
    /// Whether the second operand has parts of its own: in an assembly
    /// statement, its outputs.
    has_outputs: bool,
    /// The variable the first operand is, or is a part of: what an
    /// assignment changes.
    target: Option<String>,
    /// The first operand is reached through a pointer.
    through_pointer: bool,
    /// Behind that pointer stands something else than a variable, a part of
    /// one or its address, so which variable it leads to is not known.
    unclear: bool,
    /// How long the way is to the `&` whose operand is being read.
    address_at: Option<usize>,
    /// Any value will do somewhere in it.
    anything: bool,
    /// In a call: how many parameters the callee's declaration names, and
    /// what it is given.
    named: usize,
    given: Vec<Argument>,
    passes: Vec<passed::Expression>,
    casts: passed::Casts,
}

/// An argument of a call while its JSON is read: the kinds of its type and of
/// what that points to or is made of, with their sizes.
#[derive(Default)]
struct Argument {
    type_id: String,
    type_tag: String,
    bits: usize,
    inner_id: String,
    inner_bits: usize,
    /// For a cast, the same of what is cast.
    is_cast: bool,
    cast_id: String,
    cast_inner_id: String,
    cast_inner_bits: usize,
}

impl Argument {
    /// Takes a part of the argument's JSON.
    fn take(&mut self, path: &[Step], event: &Event) {
        use Step::{Index, Key};
        let Event::Text(text) = event else { return };
        let bits = || text.parse().unwrap_or(0);
        match path {
            [Key("id")] => self.is_cast = text == "typecast",
            [Key("sub"), Index(0), Key("id")] => self.cast_id.clone_from(text),
            [Key("namedSub"), Key("type"), kind @ ..] => match kind {
                [Key("id")] => self.type_id.clone_from(text),
                [Key("namedSub"), Key("width"), Key("id")] => self.bits = bits(),
                [Key("namedSub"), Key("identifier"), Key("id")] => self.type_tag.clone_from(text),
                [Key("sub"), Index(0), Key("id")] => self.inner_id.clone_from(text),
                [Key("sub"), Index(0), Key("namedSub"), Key("width"), Key("id")] => self.inner_bits = bits(),
                _ => {}
            },
            [Key("sub"), Index(0), Key("namedSub"), Key("type"), Key("sub"), Index(0), kind @ ..] => match kind {
                [Key("id")] => self.cast_inner_id.clone_from(text),
                [Key("namedSub"), Key("width"), Key("id")] => self.cast_inner_bits = bits(),
                _ => {}
            },
            _ => {}
        }
    }

    fn finish(self) -> Handed {
        let is_char = |id: &str, bits: usize| id == "signedbv" && bits == 8;
        match self.type_id.as_str() {
            "signedbv" => Handed::Integer { bits: self.bits, signed: true },
            "unsignedbv" | "c_bool" => Handed::Integer { bits: self.bits, signed: false },
            // In a wider type than `int` it is not clear what gcc hands over.
            "c_bit_field" if self.inner_bits <= 32 && matches!(self.inner_id.as_str(), "signedbv" | "unsignedbv") => {
                Handed::Integer { bits: self.bits, signed: self.inner_id == "signedbv" }
            }
            "c_enum_tag" => Handed::Enum(self.type_tag),
            "floatbv" => Handed::Float { bits: self.bits },
            "pointer" if is_char(&self.inner_id, self.inner_bits) => Handed::Text,
            "pointer"
                if self.is_cast
                    && self.inner_id == "empty"
                    && self.cast_id == "address_of"
                    && is_char(&self.cast_inner_id, self.cast_inner_bits) =>
            {
                Handed::Array
            }
            _ => Handed::Other,
        }
    }
}

impl Draft {
    fn take(&mut self, path: &[Step], event: Event) {
        use Step::{Index, Key};
        match (path, event) {
            ([Key("name")], Event::Text(name)) => self.name = Some(name),
            ([Key("isBodyAvailable")], Event::Word(word)) => self.has_body = Some(word == "true"),
            ([Key("instructions"), Index(i), rest @ ..], event) => {
                let place = self.expressions.take(rest, &event);
                if self.instructions.len() <= *i {
                    self.instructions.resize_with(i + 1, Instruction::default);
                }
                let instruction = &mut self.instructions[*i];
                if matches!(rest, [Key("code"), Key("sub"), Index(1), Key("sub"), Index(_), ..]) {
                    instruction.has_outputs = true;
                }
                if matches!(rest, [Key("code"), Key("sub"), Index(2), Key("sub"), Index(_), ..]) {
                    instruction.has_arguments = true;
                }
                instruction.casts.take(rest, &event);
                match rest {
                    [Key("code"), Key("sub"), Index(1), Key("namedSub"), Key("type"), Key("namedSub"), Key("parameters"), Key("sub"), Index(k), ..] =>
                    {
                        instruction.named = instruction.named.max(k + 1);
                    }
                    [Key("code"), Key("sub"), Index(2), Key("sub"), Index(k), argument @ ..] => {
                        if instruction.given.len() <= *k {
                            instruction.given.resize_with(k + 1, Argument::default);
                        }
                        instruction.given[*k].take(argument, &event);
                        if instruction.passes.len() <= *k {
                            instruction.passes.resize_with(k + 1, Default::default);
                        }
                        instruction.passes[*k].take(argument, &event);
                    }
                    _ => {}
                }
                if let (Some(place), Event::Text(id)) = (place, &event) {
                    let own = &rest[place.len..];
                    // Down the first operands: `a.b[i]` is a part of `a`.
                    let leads_to_target = rest[0] == Key("code") && place.first_from == 1 && place.len > 1;
                    match own {
                        [Key("id")] if leads_to_target => match id.as_str() {
                            "dereference" => instruction.through_pointer = true,
                            // `*&a` is `a`, whatever the casts between.
                            "address_of" if !instruction.unclear => instruction.through_pointer = false,
                            "typecast" | "member" | "index" | "symbol" => {}
                            _ => instruction.unclear = true,
                        },
                        [Key("namedSub"), Key("identifier"), Key("id")] if leads_to_target => {
                            instruction.target = Some(id.clone());
                        }
                        _ => {}
                    }
                    // Every operand gives its kind before its own operands, so
                    // what follows an `&` is inside it until one does not.
                    let inside = |from: usize| (place.first_from..=place.len).contains(&from);
                    match own {
                        [Key("id")] if place.len > 1 => {
                            if id == "address_of" {
                                instruction.address_at = Some(place.len);
                            } else if instruction.address_at.is_some_and(|from| {
                                !inside(from) || !matches!(id.as_str(), "member" | "index" | "symbol")
                            }) {
                                instruction.address_at = None;
                            }
                        }
                        [Key("namedSub"), Key("identifier"), Key("id")]
                            if instruction.address_at.is_some_and(inside) =>
                        {
                            self.addresses.insert(id.clone());
                        }
                        _ => {}
                    }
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
                    ([.., Key("namedSub"), Key("statement"), Key("id")], Event::Text(id)) if id == "nondet" => {
                        instruction.anything = true;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn finish(self) -> Result<Function> {
        let name = self.name.ok_or_else(|| anyhow!("goto-instrument listed a function without a name"))?;
        let (misreads, halves) = self.expressions.finish();
        let mut f = Function {
            has_body: self.has_body.with_context(|| format!("no word on whether {name} has a body"))?,
            name,
            statements: Vec::new(),
            calls: BTreeSet::new(),
            gives: BTreeSet::new(),
            takes: self.symbols,
            mentions: BTreeSet::new(),
            sets: BTreeSet::new(),
            sets_to_anything: BTreeSet::new(),
            addresses: self.addresses,
            stores: false,
            misreads,
            halves,
            hands_more_to: BTreeSet::new(),
            passes: BTreeSet::new(),
            casts: BTreeSet::new(),
            records: BTreeSet::new(),
        };
        for i in self.instructions {
            let callee = i.second.as_deref().filter(|_| i.id.as_deref() == Some("FUNCTION_CALL"));
            f.casts.extend(i.casts.finish(callee.is_some_and(passed::keeps_nothing)));
            if i.id.as_deref() == Some("FUNCTION_CALL") {
                let all = i.passes.into_iter().enumerate();
                f.passes.extend(all.filter_map(|(position, e)| e.finish(callee, position)));
            }
            if i.id.as_deref() == Some("FUNCTION_CALL") && i.given.len() > i.named {
                let more = i.given.into_iter().skip(i.named).map(Argument::finish).collect();
                f.hands_more_to.insert((i.second.clone(), more));
            }
            if matches!(i.id.as_deref(), Some("ASSIGN" | "FUNCTION_CALL")) {
                f.stores |= i.through_pointer;
                if let Some(target) = i.target.filter(|_| !i.through_pointer) {
                    if i.anything {
                        f.sets_to_anything.insert(target.clone());
                    }
                    f.sets.insert(target);
                }
            }
            match (i.id.as_deref(), i.statement.as_deref()) {
                (None, _) => bail!("an instruction of {} has no kind", f.name),
                (Some("ASSUME"), _) => f.statements.push(Statement::Assume),
                (Some("FUNCTION_CALL"), _) => match i.second {
                    Some(callee) => {
                        if i.has_arguments {
                            f.gives.insert(callee.clone());
                        }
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
                visit(&path, Event::Text(decoded(raw)?));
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

/// The text a string stands for. goto-instrument escapes quotes, backslashes
/// and `\n`, but prints any other control character of a C string as it is
/// (`"\x1b[0m"`, a colour), which JSON does not allow.
fn decoded(raw: &str) -> Result<String> {
    if !raw.contains(|c: char| c < ' ') {
        return Ok(serde_json::from_str(raw)?);
    }
    let escape = |c: char| if c < ' ' { format!("\\u{:04x}", c as u32) } else { c.to_string() };
    Ok(serde_json::from_str(&raw.chars().map(escape).collect::<String>())?)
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
