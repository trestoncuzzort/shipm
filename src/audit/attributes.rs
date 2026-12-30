//! Which attributes a comparison can stand beside.
//!
//! An attribute can change what a function does without a word of its body
//! changing: `constructor` runs it before `main`, `naked` takes its entry and
//! return away, `assume` lets gcc drop the check behind it. CBMC reads past
//! nearly all of them. So, as with a build's flags ([`crate::flags`]), every
//! attribute is one of these:
//!
//! - **harmless:** the model checker may read past it and be right
//!   ([`HARMLESS`]);
//! - **layout:** both tools read it, in the spelling `__attribute__`
//!   ([`LAYOUT`]);
//! - **with a rule of its own:** here ([`Rule`]) or elsewhere in the audit
//!   ([`ELSEWHERE`]);
//! - **refused:** everything else, whether shipm knows what it does or has
//!   never heard of it. The function it stands on is `unknown`, and so is
//!   each one that reaches it.
//!
//! An attribute both versions have is judged like one that only the new
//! version has: a `naked` function is not what the model checker runs in
//! either.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use super::shown;
use super::source::{Attribute, Token, Tokens};
use crate::definitions::Definition;
use crate::endings::{tokens, ENDINGS};
use crate::floats::reads_mode;
use crate::parsed::ParsedUnit;
use crate::uses::{parts, type_names, Part};

/// Attributes the model checker may read past.
const HARMLESS: &[&str] = &[
    // Warnings and errors at compile time.
    "deprecated",
    "designated_init",
    "error",
    "fallthrough",
    "format",
    "format_arg",
    "maybe_unused",
    "nodiscard",
    "nonstring",
    "sentinel",
    "unavailable",
    "unused",
    "warn_unused_result",
    "warning",
    // Whether a call is inlined, copied or placed for speed.
    "always_inline",
    "artificial",
    "cold",
    "flatten",
    "hot",
    "no_icf",
    "noclone",
    "noinline",
    "noipa",
    // What the object file keeps and who can see it, not what it does.
    "externally_visible",
    "used",
    "visibility",
    // No exception passes through it, which none does in C.
    "nothrow",
    // It does not come back into this file. Neither does a stand-in, and gcc
    // takes no notice where the function is defined here.
    "leaf",
    // Fewer assumptions about what a pointer reaches; CBMC makes none.
    "may_alias",
    // Read for warnings and by the builtins of `ASKS`.
    "access",
    "alloc_size",
    // Less instrumentation. What the replay then does not see is a finding
    // that is not confirmed, never a `same`.
    "no_instrument_function",
    "no_sanitize",
    "no_sanitize_address",
    "no_sanitize_thread",
    "no_sanitize_undefined",
    "no_stack_protector",
];

/// Attributes that lay a type or a variable out, which CBMC does as gcc does.
/// It does not read them between `[[` and `]]`.
const LAYOUT: &[&str] = &["aligned", "packed", "transparent_union", "vector_size"];

/// Attributes that other rules are about: [`super::source`] for most,
/// [`crate::endings`] for `cleanup`.
const ELSEWHERE: &[&str] =
    &["alias", "cleanup", "ifunc", "ms_struct", "optimize", "scalar_storage_order", "target", "target_clones"];

/// Attributes with which gcc may leave a call out. [`super::objection`] looks
/// at the functions that say so.
const CHANGES_NOTHING: &[&str] = &["const", "pure", "reproducible", "unsequenced"];

/// Attributes that change what a program does, for the reason's words only:
/// one that is missing here is refused as unknown.
const MEANING: &[&str] = &[
    "common",
    CONSTRUCTOR,
    "copy",
    "destructor",
    "fastcall",
    GNU_INLINE,
    "interrupt",
    "ms_abi",
    "naked",
    "noinit",
    "persistent",
    "regparm",
    "returns_twice",
    "section",
    "simd",
    "stdcall",
    "symver",
    "sysv_abi",
    "weak",
    "weakref",
];

const CONSTRUCTOR: &str = "constructor";

const GNU_INLINE: &str = "gnu_inline";

/// Promises gcc builds on whether they hold or not.
const PROMISES: &[&str] = &["alloc_align", "assume", "assume_aligned"];

/// Library functions whose result really is memory nothing else points to.
const FRESH: &[&str] = &[
    "aligned_alloc",
    "calloc",
    "canonicalize_file_name",
    "fdopen",
    "fdopendir",
    "fmemopen",
    "fopen",
    "fopen64",
    "fopencookie",
    "malloc",
    "memalign",
    "open_memstream",
    "opendir",
    "popen",
    "pvalloc",
    "reallocarray",
    "strdup",
    "strndup",
    "tempnam",
    "tmpfile",
    "tmpfile64",
    "valloc",
];

/// The attributes C itself has, written without `gnu::`. gcc ignores any
/// other word there.
const STANDARD: &[&str] = &["deprecated", "fallthrough", "maybe_unused", "nodiscard", "noreturn"];

/// Builtins whose value tells which attributes something has. gcc 13 answers
/// them from the attributes, CBMC does not.
pub const ASKS: &[&str] = &["__builtin_dynamic_object_size", "__builtin_has_attribute", "__builtin_object_size"];

/// What has to hold for an attribute that is neither let through nor refused
/// by its name alone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
    /// One of [`ELSEWHERE`]: kept to see where the two versions differ in it.
    Elsewhere,
    /// One of [`CHANGES_NOTHING`]: only on a function. What a type or a
    /// pointer promises holds for calls that the rule about them, which goes
    /// by the function's name, does not find.
    Function,
    Refused(Why),
    /// `nonnull` and `returns_nonnull`: gcc drops a test for null. Not on a
    /// helper of this file, whose tests the model still runs, and with the
    /// same words in both versions.
    NonNull,
    /// `malloc`: only on one of [`FRESH`] that is not defined here.
    Fresh,
    /// `noreturn`: only on a function, and on one of this file only when it
    /// cannot come back.
    NoReturn,
    /// `gnu_inline` beside `always_inline`: calls in this file get this body,
    /// other files and pointers another one.
    InlineHere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Meaning,
    Promise,
    Unknown,
    /// One of [`ASKS`].
    Asks,
}

/// An attribute that is not harmless by its name.
#[derive(Debug, Clone)]
pub struct Placed {
    /// Its declaration, in bytes of the unit.
    span: RangeInclusive<usize>,
    /// As the reason names it.
    name: String,
    /// What stands in its parentheses.
    arguments: String,
    rule: Rule,
    on_function: bool,
    /// The names the declaration may declare, and those of the ones around
    /// it: the function whose body it stands in.
    pub names: Arc<BTreeSet<String>>,
}

/// Where an attribute stands, as far as the rules ask.
pub struct Place {
    /// The declaration, in bytes of the unit.
    pub span: RangeInclusive<usize>,
    /// The declaration is a function's.
    pub on_function: bool,
    pub names: Arc<BTreeSet<String>>,
    /// The same declaration says `always_inline`.
    pub is_inlined: bool,
    pub is_static: bool,
    pub is_typedef: bool,
    /// Outside every body, structure and initializer.
    pub at_file_scope: bool,
}

impl Placed {
    /// `None` for an attribute that is let through.
    pub fn read(attribute: &Attribute, place: &Place) -> Option<Placed> {
        Some(Placed {
            span: place.span.clone(),
            on_function: place.on_function,
            rule: rule(attribute, place)?,
            name: attribute.shown(),
            arguments: attribute.arguments.clone(),
            names: place.names.clone(),
        })
    }

    /// What the parts it stands in declare.
    fn among<'a>(&self, parts: &'a Parts) -> Vec<&'a String> {
        let around = parts.within(*self.span.start(), *self.span.end());
        // What the parser could not read may declare every word in it.
        let mut names: Vec<&String> = around.flat_map(|part| &part.names).collect();
        if names.iter().any(|n| self.names.contains(*n)) {
            names.retain(|n| self.names.contains(*n));
        }
        names
    }

    /// The attribute and its arguments.
    pub fn written(&self) -> (&str, &str) {
        (&self.name, &self.arguments)
    }

    /// One of [`ASKS`], in a declaration or a body.
    pub fn asks(builtin: &str, at: usize, names: Arc<BTreeSet<String>>) -> Placed {
        let rule = Rule::Refused(Why::Asks);
        Placed { span: at..=at, name: builtin.to_string(), arguments: String::new(), rule, on_function: false, names }
    }

    /// `#pragma weak`, which is the attribute in another place.
    pub fn weak(at: usize, names: Arc<BTreeSet<String>>) -> Placed {
        let rule = Rule::Refused(Why::Meaning);
        Placed { span: at..=at, name: "weak".to_string(), arguments: String::new(), rule, on_function: false, names }
    }
}

impl Attribute {
    /// Written plain or as `__name__`, the two spellings gcc knows.
    pub fn is_exact(&self) -> bool {
        self.written == self.name || self.written == format!("__{}__", self.name)
    }

    /// As a reason names it.
    fn shown(&self) -> String {
        let name = shown(if self.is_exact() { &self.name } else { &self.written });
        match self.scope.as_deref() {
            Some(scope) if scope != "gnu" => format!("{}::{name}", shown(scope)),
            _ => name,
        }
    }
}

fn rule(attribute: &Attribute, place: &Place) -> Option<Rule> {
    let name = attribute.name.as_str();
    let is = |list: &[&str]| list.contains(&name);
    // `__naked` is no spelling of `naked`, and only `gnu::` has a meaning in
    // front of one.
    let known = attribute.is_exact()
        && match (attribute.in_brackets, attribute.scope.as_deref()) {
            (false, _) | (true, Some("gnu")) => true,
            (true, None) => is(STANDARD),
            (true, Some(_)) => false,
        };
    if !known {
        return Some(Rule::Refused(Why::Unknown));
    }
    if is(HARMLESS) {
        return None;
    }
    if is(CHANGES_NOTHING) {
        return Some(if place.is_typedef { Rule::Refused(Why::Promise) } else { Rule::Function });
    }
    if is(ELSEWHERE) {
        return Some(Rule::Elsewhere);
    }
    if is(LAYOUT) {
        // CBMC aligns to 8 bytes where gcc means the machine's most, 16.
        let read_alike = !attribute.in_brackets && !(name == "aligned" && attribute.arguments.is_empty());
        return (!read_alike).then_some(Rule::Refused(Why::Meaning));
    }
    if name == "mode" {
        // goto-cc reads a mode in gcc's own spelling, `__QI__`, which is what
        // it is given for `QI` too. Between `[[` and `]]` it reads none.
        let read_alike = !attribute.in_brackets && reads_mode(attribute.arguments.trim());
        return (!read_alike).then_some(Rule::Refused(Why::Meaning));
    }
    match name {
        "nonnull" | "returns_nonnull" if place.at_file_scope && !place.is_typedef => Some(Rule::NonNull),
        "malloc" if place.at_file_scope => Some(Rule::Fresh),
        "nonnull" | "returns_nonnull" | "malloc" => Some(Rule::Refused(Why::Promise)),
        "noreturn" => Some(Rule::NoReturn),
        // No other file sees a static function, so its body is the one.
        "gnu_inline" if place.is_static => None,
        "gnu_inline" if !attribute.in_parentheses && place.is_inlined => Some(Rule::InlineHere),
        _ if is(PROMISES) => Some(Rule::Refused(Why::Promise)),
        _ if is(MEANING) => Some(Rule::Refused(Why::Meaning)),
        _ => Some(Rule::Refused(Why::Unknown)),
    }
}

/// What a declaration at file scope says about a function's linkage.
#[derive(Debug, Clone)]
pub struct Declared {
    /// The names it may declare, those of its types too.
    pub names: BTreeSet<String>,
    pub is_inline: bool,
    pub is_extern: bool,
    pub is_static: bool,
    pub is_function: bool,
}

/// The functions of which `names`, which may hold those of types, can be a
/// declaration and one of nothing else.
fn declares<'a>(names: &'a BTreeSet<String>, types: &BTreeSet<&str>) -> Vec<&'a str> {
    const TYPES: &[&str] =
        &["_Bool", "__builtin_va_list", "__const", "__extension__", "__inline", "__inline__", "__int128", "__signed__"];
    let all = names.iter().map(String::as_str);
    let others: Vec<&str> = all.clone().filter(|n| !types.contains(n) && !TYPES.contains(n)).collect();
    match others.len() {
        0 => all.collect(),
        1 => others,
        _ => Vec::new(),
    }
}

/// The functions the unit defines for itself alone while other files have
/// their own: C calls it an inline definition. The object file holds none,
/// and which of the two a call here runs is the compiler's choice.
///
/// In C a function is one when each of its declarations at file scope says
/// `inline` and none says `extern`. Before C99 gcc had it the other way
/// round: when one says `extern inline` and none `inline` alone. The headers
/// of gcc are full of those, and [`Rule::InlineHere`] looks at them.
pub fn inline_definitions(unit: &ParsedUnit) -> BTreeSet<String> {
    let all = unit.source.declared();
    let leaves_none = |d: &&Declared| d.is_inline && d.is_extern == unit.gnu89_inline && !d.is_static;
    let mut found: BTreeSet<String> = all.iter().filter(leaves_none).flat_map(|d| &d.names).cloned().collect();
    if found.is_empty() {
        return found;
    }
    let functions = unit.unit.defined_functions();
    found.retain(|name| functions.contains(name));
    let types = type_names(unit);
    let defines = |d: &&Declared| {
        let kept = if unit.gnu89_inline { d.is_inline && !d.is_extern } else { !d.is_inline || d.is_extern };
        d.is_function && (kept || d.is_static)
    };
    let defined: HashSet<&str> = all.iter().filter(defines).flat_map(|d| declares(&d.names, &types)).collect();
    let inlined = if unit.gnu89_inline { only_inlined(unit) } else { HashSet::new() };
    found.retain(|name| !defined.contains(name.as_str()) && !inlined.contains(name.as_str()));
    found
}

/// The functions with a definition that has the attributes of
/// [`Rule::InlineHere`].
fn only_inlined(unit: &ParsedUnit) -> HashSet<&str> {
    let marks = unit.source.attributes().iter().filter(|p| p.rule == Rule::InlineHere);
    let mut marks: Vec<usize> = marks.map(|p| *p.span.start()).collect();
    marks.sort_unstable();
    let is_marked = |d: &&Definition| {
        let next = marks.partition_point(|at| *at < d.span.start);
        marks.get(next).is_some_and(|at| *at < d.span.end)
    };
    unit.definitions.iter().flatten().filter(is_marked).map(|d| d.name.as_str()).collect()
}

/// Why `target` cannot be compared, or `None`: an attribute on it, or on
/// something it reaches, makes the real program another one than the model.
pub fn attribute_objection(target: &str, old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
    let versions = [Version::new(target, old), Version::new(target, new)];
    if let Some(why) = versions.iter().find_map(Version::objection) {
        return Some(why);
    }
    if let Some(why) = versions.iter().find_map(Version::inline_objection) {
        return Some(why);
    }
    let [was, is] = &versions;
    let moved = was.used.intersection(&is.used).find_map(|name| {
        let none = BTreeSet::new();
        let [old, new] = [was, is].map(|version| version.promises.get(name.as_str()).unwrap_or(&none));
        old.symmetric_difference(new).next().map(|(attribute, _)| Why::Promise.sentence(name, attribute))
    });
    moved
}

/// A constructor of either version that takes parameters, and what that
/// means. The C library hands it what it hands `main`, which in a replay is
/// the inputs: it can tell them apart and end the program on the one that
/// shows a difference. An honest one is `(void)`.
pub fn constructor_with_parameters(old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
    let name = [old, new].into_iter().find_map(|unit| {
        let takes_some = |name: &&str| unit.unit.definitions(name).any(|text| !takes_nothing(name, text));
        constructors(unit, &unit.unit.defined_functions()).into_iter().filter(takes_some).min().map(shown)
    })?;
    Some(format!("{name} runs before main and takes parameters, so it is handed the replay's inputs"))
}

/// The functions of `unit` that run before `main` by their own attribute.
fn constructors<'a>(unit: &'a ParsedUnit, functions: &BTreeSet<String>) -> HashSet<&'a str> {
    let marks = unit.source.attributes().iter().filter(|p| p.name == CONSTRUCTOR);
    marks.flat_map(|p| p.names.iter()).filter(|n| functions.contains(*n)).map(String::as_str).collect()
}

/// Whether `definition`, one of `name`, declares no parameters: `name()` or
/// `name(void)`. A shape that is not read here counts as taking some.
fn takes_nothing(name: &str, definition: &str) -> bool {
    let words = tokens(definition);
    let after = |at: usize| words[at + 1..].iter().copied().skip_while(|word| *word == ")");
    let named = words.iter().enumerate().filter(|(_, word)| **word == name);
    let mut lists = named.map(|(at, _)| after(at)).filter_map(|mut rest| (rest.next() == Some("(")).then_some(rest));
    lists.next().is_some_and(|mut list| match list.next() {
        Some(")") => true,
        Some("void") => list.next() == Some(")"),
        _ => false,
    })
}

/// One version, as the rules see it.
struct Version<'a> {
    target: &'a str,
    unit: &'a ParsedUnit,
    /// Every name written in the functions the target reaches, but those of
    /// types: a declaration that only returns a type says nothing about it.
    used: BTreeSet<String>,
    /// What the target is and uses, the types too.
    parts: Parts,
    /// The same for the constructors of its file, which run before it and
    /// leave it the variables they set.
    before: Parts,
    /// The functions its file defines.
    functions: BTreeSet<String>,
    /// The functions its file declares without a body.
    prototypes: HashSet<&'a str>,
    /// What the declarations of a name promise about null pointers.
    promises: HashMap<&'a str, BTreeSet<(&'a str, &'a str)>>,
    /// Every word in its parts that does not stand in front of a parenthesis.
    values: OnceCell<HashSet<String>>,
}

/// Parts in the order of the text, to find the ones at a place.
struct Parts {
    parts: Vec<Part>,
    /// How far the text of each part and of those before it goes.
    ends: Vec<usize>,
}

impl Parts {
    fn of(unit: &ParsedUnit, names: &HashSet<&str>) -> Parts {
        let parts = parts(unit, names);
        let so_far = |end: &mut usize, part: &Part| {
            *end = (*end).max(part.span.end);
            Some(*end)
        };
        let ends = parts.iter().scan(0, so_far).collect();
        Parts { parts, ends }
    }

    /// Those with a byte from `start` to `end`.
    fn within(&self, start: usize, end: usize) -> impl Iterator<Item = &Part> {
        let from = self.ends.partition_point(|e| *e <= start);
        let to = self.parts.partition_point(|part| part.span.start <= end).max(from);
        self.parts[from..to].iter().filter(move |part| start < part.span.end)
    }
}

impl<'a> Version<'a> {
    fn new(target: &'a str, unit: &'a ParsedUnit) -> Version<'a> {
        let types = type_names(unit);
        let mut used = unit.unit.names_used(target);
        used.retain(|name| !types.contains(name.as_str()));
        let functions = unit.unit.defined_functions();
        let constructors = constructors(unit, &functions);
        let mut promises: HashMap<&str, BTreeSet<(&str, &str)>> = HashMap::new();
        for placed in unit.source.attributes().iter().filter(|p| p.rule == Rule::NonNull) {
            for name in placed.names.iter() {
                promises.entry(name).or_default().insert(placed.written());
            }
        }
        Version {
            target,
            unit,
            used,
            parts: Parts::of(unit, &HashSet::from([target])),
            before: Parts::of(unit, &constructors),
            functions,
            prototypes: unit.prototypes.iter().map(|p| p.name.as_str()).collect(),
            promises,
            values: OnceCell::new(),
        }
    }

    fn objection(&self) -> Option<String> {
        self.unit.source.attributes().iter().find_map(|placed| {
            // By name wherever a declaration of it stands, in the body of
            // another function too, and by place for what has no name there.
            let named: Vec<&String> = placed.names.iter().filter(|n| self.used.contains(*n)).collect();
            let refusal = self.refusal(placed, &named).or_else(|| self.refusal(placed, &placed.among(&self.parts)));
            // The model checker does run a constructor before the target.
            let before = || self.refusal(placed, &placed.among(&self.before)).filter(|_| placed.name != CONSTRUCTOR);
            let (name, why) = refusal.or_else(before)?;
            Some(why.sentence(name, &placed.name))
        })
    }

    /// A function that leaves no definition in the object file, when the
    /// target is one or reaches one.
    fn inline_objection(&self) -> Option<String> {
        let parts = self.parts.parts.iter().chain(&self.before.parts).flat_map(|part| &part.names);
        let reached: BTreeSet<&String> = self.used.iter().chain(parts).collect();
        let found = inline_definitions(self.unit);
        let name = found.get(self.target).or_else(|| found.iter().find(|name| reached.contains(name)))?;
        Some(format!(
            "{} is declared inline in a way that leaves no definition of it in the object file, so another file's \
             definition may be the one that runs",
            shown(name)
        ))
    }

    /// Whether something the target reaches names a function other than to
    /// call it: a pointer to it leads to the definition other files see.
    fn is_a_value(&self, name: &str) -> bool {
        // Read once and not for each name.
        let values = self.values.get_or_init(|| {
            let mut values = HashSet::new();
            for part in self.parts.parts.iter().chain(&self.before.parts) {
                let mut tokens = Tokens::of(&self.unit.unit.text()[part.span.clone()]).peekable();
                while let Some(token) = tokens.next() {
                    match (token, tokens.peek()) {
                        (_, Some(Token::Mark(b'('))) => {}
                        (Token::Word(word), _) => {
                            values.insert(word);
                        }
                        _ => {}
                    }
                }
            }
            values
        });
        values.contains(name)
    }

    /// The name an attribute that keeps the target from being compared
    /// stands on, and why it does. `used` are its names the target uses.
    fn refusal<'b>(&self, placed: &Placed, used: &[&'b String]) -> Option<(&'b str, Why)> {
        let first = |wrong: &dyn Fn(&str) -> bool| used.iter().map(|n| n.as_str()).find(|n| wrong(n));
        let is_target = |n: &str| n == self.target;
        let is_function = |n: &str| placed.on_function || self.functions.contains(n) || self.is_prototype(n);
        let promise = |name| (name, Why::Promise);
        match placed.rule {
            Rule::Elsewhere => None,
            Rule::Function => first(&|n| !is_function(n)).map(promise),
            // Of several names, a function's says most.
            Rule::Refused(why) => first(&is_target)
                .or_else(|| first(&|n| self.functions.contains(n)))
                .or_else(|| first(&|_| true))
                .map(|name| (name, why)),
            Rule::NonNull => first(&|n| match self.functions.contains(n) {
                true => !is_target(n),
                false => !is_function(n),
            })
            .map(promise),
            Rule::Fresh => first(&|n| self.functions.contains(n) || !FRESH.contains(&n)).map(promise),
            Rule::NoReturn => first(&|n| match self.functions.contains(n) {
                true => self.may_return(n),
                false => !(self.unit.no_return.contains(n) && self.is_prototype(n)),
            })
            .map(promise),
            Rule::InlineHere => first(&|n| is_target(n) || self.functions.contains(n) && self.is_a_value(n))
                .map(|name| (name, Why::Meaning)),
        }
    }

    fn is_prototype(&self, name: &str) -> bool {
        self.prototypes.contains(name)
    }

    /// Whether a function of this file may come back to its caller, as far as
    /// its text shows. It cannot when its last statement calls one that does
    /// not come back, and nothing jumps past that call. A loop, because the
    /// chain of such calls can be as long as the file.
    fn may_return(&self, name: &str) -> bool {
        let mut seen = HashSet::new();
        let mut open = vec![name.to_string()];
        while let Some(name) = open.pop() {
            // One that is met twice may go round for ever, or come back.
            if !seen.insert(name.clone()) {
                return true;
            }
            let mut definitions = self.unit.unit.definitions(&name).peekable();
            if definitions.peek().is_none() {
                return true;
            }
            for text in definitions {
                let Some(callee) = last_call(text) else { return true };
                if self.functions.contains(&callee) {
                    open.push(callee);
                } else if !(ENDINGS.iter().any(|e| e.name == callee)
                    || self.unit.no_return.contains(&callee) && self.is_prototype(&callee))
                {
                    return true;
                }
            }
        }
        false
    }
}

/// The function that the last statement of a definition calls by name, when
/// every way through the body ends there.
fn last_call(definition: &str) -> Option<String> {
    /// Words that leave the way to the end, or could make a call's shape
    /// something else.
    const LEAVES: &[&str] =
        &["return", "goto", "asm", "__asm", "__asm__", "struct", "union", "enum", "typeof", "__typeof__", "__typeof"];
    enum Part {
        Word(String),
        Mark(u8),
        Other,
    }
    let parts: Vec<Part> = Tokens::of(definition)
        .map(|token| match token {
            Token::Word(word) => Part::Word(word),
            Token::Mark(mark) => Part::Mark(mark),
            _ => Part::Other,
        })
        .collect();
    let mark = |k: usize| match parts.get(k) {
        Some(Part::Mark(mark)) => Some(*mark),
        _ => None,
    };
    if parts.iter().any(|p| matches!(p, Part::Word(w) if LEAVES.contains(&w.as_str()))) {
        return None;
    }
    // From the end: `}`, `;`, `)`, what the call is given, `(`, the name.
    let end = parts.len().checked_sub(3)?;
    if [mark(end), mark(end + 1), mark(end + 2)] != [Some(b')'), Some(b';'), Some(b'}')] {
        return None;
    }
    let mut depth = 0;
    let open = (0..=end).rev().find(|k| {
        match mark(*k) {
            Some(b')') => depth += 1,
            Some(b'(') => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    let at = open.checked_sub(1)?;
    let Part::Word(callee) = &parts[at] else { return None };
    // A statement of its own, not the arm of an `if`.
    if !matches!(mark(at.checked_sub(1)?), Some(b';' | b'{' | b'}')) {
        return None;
    }
    // A parameter or a local variable can have the function's name.
    let body = (0..parts.len()).find(|k| mark(*k) == Some(b'{'))?;
    let is_callee = |k: &usize| matches!(&parts[*k], Part::Word(w) if w == callee);
    let shadowed = (0..parts.len()).filter(is_callee).any(|k| k < body || mark(k + 1) != Some(b'('));
    (!shadowed).then(|| callee.clone())
}

impl Why {
    fn sentence(self, name: &str, attribute: &str) -> String {
        let name = shown(name);
        match self {
            Why::Meaning => format!(
                "{name} carries the attribute {attribute}, which changes what the code means or does, and the model \
                 checker does not read it"
            ),
            Why::Promise => format!(
                "{name} carries the attribute {attribute}, a promise the compiler builds on and the model checker does \
                 not see"
            ),
            Why::Unknown => format!(
                "{name} carries the attribute {attribute}, which shipm does not know, so the real program may do \
                 something else than the model"
            ),
            Why::Asks => {
                format!("{name} uses {attribute}, whose value depends on attributes the model checker does not read")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::takes_nothing;

    #[test]
    fn a_definition_takes_nothing_only_when_it_says_so() {
        for text in ["void start(void) {}", "static void start() {}", "void (start)(void) {}"] {
            assert!(takes_nothing("start", text), "{text}");
        }
        for text in [
            "void start(int argc, char **argv) {}",
            "void (start)(int argc) {}",
            "void start(argc, argv) int argc; char **argv; {}",
            "void start(void *p) {}",
            "void start(...) {}",
            "started_elsewhere",
        ] {
            assert!(!takes_nothing("start", text), "{text}");
        }
    }
}
