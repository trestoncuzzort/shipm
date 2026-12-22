//! Variables a version changes and the comparison does not look at.
//!
//! The harness compares the file-scope variables both versions have and whose
//! type it can start from any value. What else lasts after a call it leaves
//! out: a structure of another file, a variable only one version has, a
//! static local one, one declared `extern` inside a function. A change in what
//! a version writes there would read as `same`, and so would one that shows
//! only when the variable holds something else than it starts with. The linked
//! program lists every such variable, however the source spells it.

use std::collections::{BTreeMap, BTreeSet};

use tree_sitter::Node;

use super::{reached_from, shown, Function, Given, Known, Version, CHANGE_NOTHING, ENTRY};
use crate::cfuncs::{function_name, next_node, parse};
use crate::ctypes::{global_kind, GlobalKind, Typedefs};
use crate::model::CFunction;
use crate::rename::Unit;
use crate::stubs::ERRNO;

/// What one version's source says of its variables, which the linked program
/// does not show.
#[derive(Debug, Default)]
pub struct Variables {
    /// The constants the file defines, and the static local ones of the
    /// functions it reaches as `function::name`. Writing to one is a crash.
    pub(super) constant: BTreeSet<String>,
    /// Those it only declares, which another file defines.
    pub(super) foreign_constant: BTreeSet<String>,
    /// The variables no other file can name.
    private: BTreeSet<String>,
    /// The file-scope variables the compared function reaches.
    reached: BTreeSet<String>,
}

impl Variables {
    pub fn read(unit: &Unit, types: &Typedefs, function: &str) -> Variables {
        let defined = unit.defined_variables();
        let mut v = Variables { reached: unit.reachable(function).globals, ..Variables::default() };
        for (name, decl) in unit.file_scope_variables() {
            if global_kind(&decl, types) == GlobalKind::Constant {
                let is_here = defined.contains(&name);
                if is_here { &mut v.constant } else { &mut v.foreign_constant }.insert(name.clone());
            }
            // The word can also stand in an attribute's text.
            if !decl.contains('"') && decl.split_whitespace().any(|w| w == "static") {
                v.private.insert(name);
            }
        }
        for body in unit.bodies(function) {
            v.constant.extend(static_constants(body, types).unwrap_or_default());
        }
        v
    }
}

/// The static local constants of the function `definition`, as
/// `function::name`. A name that is also a variable in the same function is
/// left out: which of the two an instruction means is not told apart.
fn static_constants(definition: &str, types: &Typedefs) -> Option<BTreeSet<String>> {
    let tree = parse(definition).ok()?;
    let src = definition.as_bytes();
    let text = |n: Node| n.utf8_text(src).unwrap_or_default();
    let mut function = None;
    let (mut constant, mut other) = (BTreeSet::new(), BTreeSet::new());
    let mut cursor = tree.walk();
    while next_node(&mut cursor, false) {
        let node = cursor.node();
        match node.kind() {
            "function_definition" if function.is_none() => function = function_name(node, src),
            "declaration" => {
                let mut c = node.walk();
                let declarators: Vec<Node> = node.children_by_field_name("declarator", &mut c).collect();
                let Some(first) = declarators.first() else { continue };
                let words = &definition[node.start_byte()..first.start_byte()];
                for d in &declarators {
                    let d = d.child_by_field_name("declarator").filter(|_| d.kind() == "init_declarator").unwrap_or(*d);
                    let Some(name) = first_identifier(d) else { continue };
                    let is_constant = words.split_whitespace().any(|w| w == "static")
                        && global_kind(&format!("{words}{};", text(d)), types) == GlobalKind::Constant;
                    if is_constant { &mut constant } else { &mut other }.insert(text(name));
                }
            }
            _ => {}
        }
    }
    let function = function?;
    Some(constant.difference(&other).map(|name| format!("{function}::{name}")).collect())
}

fn first_identifier(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    loop {
        if cursor.node().kind() == "identifier" {
            return Some(cursor.node());
        }
        if !next_node(&mut cursor, false) {
            return None;
        }
    }
}

/// Functions without a body here that write to no variable of the program.
fn writes_nothing(name: &str) -> bool {
    CHANGE_NOTHING.contains(&name)
        || ["malloc", "calloc", "free", ERRNO].contains(&name)
        || name.starts_with("__CPROVER_")
}

/// Why the calls to one of `outside` cannot be compared: a version hands it
/// arguments and declares it without a parameter list (`void log_it();`), so
/// its stand-in is not told what it was given.
pub fn undeclared_arguments(program: &[Function], outside: &[String], declared: [&[CFunction]; 2]) -> Option<String> {
    let without_parameters =
        |name: &str| declared.iter().any(|d| d.iter().find(|p| p.name == name).is_some_and(|p| p.params.is_empty()));
    let name = outside.iter().find(|n| program.iter().any(|f| f.gives.contains(*n)) && without_parameters(n))?;
    Some(format!("outside function {name} is declared without its parameters, so what it is given is not compared"))
}

/// What outside code could find changed when a version calls it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// The file-scope variables, as the source names them, that a version may
    /// assign to or write through a pointer.
    pub variables: BTreeSet<String>,
    /// A version may write through a pointer, which is also how it sets errno.
    pub stores: bool,
}

/// What either version may write. Both start from the same values, and the
/// stand-ins write nothing: any other variable holds the same in both
/// throughout.
pub fn written(program: &[Function], known: &Known) -> Written {
    let names = Given::of(known);
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    let entry = known.tag.apply(ENTRY);
    let reached = reached_from(&by_name, vec![entry.as_str()]);
    let mut all = Written::default();
    for suffix in [Version::New, Version::Old].map(|version| names.suffix(version)) {
        let run = || by_name.values().filter(|f| f.name.ends_with(suffix) && reached.contains(f.name.as_str()));
        let stores = run().any(|f| may_store(f, &by_name, known, &names));
        let assigned = run().flat_map(|f| &f.sets);
        let pointed = run().chain(by_name.get("__CPROVER_initialize")).flat_map(|f| &f.addresses).filter(|_| stores);
        all.variables.extend(assigned.chain(pointed).filter(|v| !v.contains("::")).map(|v| source_name(v, suffix)));
        all.stores |= stores;
    }
    all
}

/// Whether `f` writes through a pointer, or hands one to code that may.
fn may_store(f: &Function, by_name: &BTreeMap<&str, &Function>, known: &Known, names: &Given) -> bool {
    let writes = |callee: &String| {
        !by_name.contains_key(callee.as_str())
            && !known.stand_ins.contains(callee)
            && !callee.starts_with(&names.harness)
            && !writes_nothing(callee)
    };
    f.stores || f.calls.iter().any(writes)
}

/// Why a program in which no difference was found may still hold one: a
/// variable that is not among the `compared` ones may be changed, or may hold
/// another value than the one it starts with.
///
/// What outside code does to one is for [`unmodelled_writes`] to say.
///
/// [`unmodelled_writes`]: super::unmodelled_writes
pub fn unseen(
    program: &[Function],
    known: &Known,
    compared: &BTreeSet<String>,
    old: &Variables,
    new: &Variables,
) -> Option<String> {
    let names = Given::of(known);
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    // It lists what lasts. A program linked for its harness always has it.
    let Some(initialize) = by_name.get("__CPROVER_initialize") else {
        return Some("the linked program does not hold the harness".into());
    };
    let entry = known.tag.apply(ENTRY);
    let reached = reached_from(&by_name, vec![entry.as_str()]);
    [(Version::New, new), (Version::Old, old)].into_iter().find_map(|(version, variables)| {
        let suffix = names.suffix(version);
        // The compared ones, the check's own and the model checker's aside.
        let left_out = |v: &&String| {
            initialize.sets.contains(*v)
                && !v.starts_with(&names.harness)
                && !v.starts_with("__CPROVER_")
                && !compared.contains(v.strip_suffix(suffix).unwrap_or(v))
        };
        let constant = |v: &str| variables.constant.contains(&source_name(v, suffix));
        let own: Vec<&Function> = by_name.values().copied().filter(|f| f.name.ends_with(suffix)).collect();
        let run: Vec<&Function> = own.iter().copied().filter(|f| reached.contains(f.name.as_str())).collect();
        let stores = |f: &&Function| may_store(f, &by_name, known, &names);
        // An address that a version takes anywhere may be what it writes
        // through; so may one that a pointer it reaches starts with.
        let handed = |f: &Function| -> Vec<String> {
            let addresses = f.addresses.iter().filter(left_out);
            addresses.filter(|v| !constant(v)).cloned().collect()
        };
        let mut changed: BTreeSet<String> = run.iter().flat_map(|f| &f.sets).filter(left_out).cloned().collect();
        if run.iter().any(stores) {
            changed.extend(run.iter().flat_map(|f| handed(f)));
            let of_values = handed(initialize);
            changed.extend(of_values.into_iter().filter(|v| variables.reached.contains(&source_name(v, suffix))));
        }
        if let Some(v) = changed.first() {
            return Some(format!(
                "{} may be changed by the {} version, and what is in it afterwards is not compared",
                shown(&last_name(v, suffix)),
                version.word()
            ));
        }
        // One that the other version lacks, or has as a constant, starts from
        // its initial value. That is any value where the file does not say.
        let elsewhere = |v: &&String| {
            !variables.private.contains(&source_name(v, suffix))
                || own.iter().any(|f| f.sets.contains(*v) || f.addresses.contains(*v))
        };
        let mut read = run.iter().flat_map(|f| &f.mentions).filter(left_out);
        let v = read.find(|v| !initialize.sets_to_anything.contains(*v) && !constant(v) && elsewhere(v))?;
        Some(format!(
            "{} can hold another value than its first one in the {} version, and only that one is tried",
            shown(&last_name(v, suffix)),
            version.word()
        ))
    })
}

/// A variable of the linked program as [`Variables`] names it: `x`, or
/// `f::x` for `f::1::2::x`.
pub(super) fn source_name(linked: &str, suffix: &str) -> String {
    match linked.split_once("::") {
        Some((function, _)) => {
            format!("{}::{}", function.strip_suffix(suffix).unwrap_or(function), last_name(linked, suffix))
        }
        None => last_name(linked, suffix),
    }
}

/// The name alone.
pub(super) fn last_name(linked: &str, suffix: &str) -> String {
    let name = linked.rsplit("::").next().unwrap_or(linked);
    name.strip_suffix(suffix).unwrap_or(name).to_string()
}
