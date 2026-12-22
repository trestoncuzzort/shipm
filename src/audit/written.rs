//! What outside code may write that the model does not say.
//!
//! In the last try the stand-ins write what they are handed, and the global
//! variables both versions have (see [`crate::writes`]). That is all there is
//! to a difference only while outside code can reach nothing else. The linked
//! program shows where it may: a pointer inside something it is handed, a
//! pointer kept as a number, a variable that is not among the compared ones.

use std::collections::{BTreeMap, BTreeSet};

use super::unseen::{last_name, source_name};
use super::{reached_from, shown, Function, Given, Known, Leads, Passed, Statement, Variables, Version, ENTRY};
use crate::ctypes::Typedefs;

/// What the check knows of the calls to outside code: the parameters of the
/// stand-ins, by function and position.
#[derive(Debug, Default)]
pub struct Written {
    /// Outside code: of the functions with a stand-in, not those of the C
    /// library that the model has a definition of, which write nothing.
    pub outside: BTreeSet<String>,
    /// The model writes what these lead to.
    pub modelled: BTreeSet<(String, usize)>,
    /// These lead to something `const`.
    pub constant: BTreeSet<(String, usize)>,
}

/// The variables that lead to the C library's own streams. A version that only
/// hands one on sees nothing of what is behind it.
const STREAMS: &[&str] = &["stdin", "stdout", "stderr"];

/// Why outside code may write something in this program that the model does
/// not, or `None`. `compared` are the global variables both versions have.
pub fn unmodelled_writes(
    program: &[Function],
    known: &Known,
    compared: &BTreeSet<String>,
    written: &Written,
    old: (&Variables, &Typedefs),
    new: (&Variables, &Typedefs),
) -> Option<String> {
    let names = Given::of(known);
    let by_name: BTreeMap<&str, &Function> =
        program.iter().filter(|f| f.has_body).map(|f| (f.name.as_str(), f)).collect();
    let Some(initialize) = by_name.get("__CPROVER_initialize") else {
        return Some("the linked program does not hold the harness".into());
    };
    let entry = known.tag.apply(ENTRY);
    let reached = reached_from(&by_name, vec![entry.as_str()]);
    let foreign = |v: &str| initialize.sets_to_anything.contains(v);
    let holds = |leads: &BTreeSet<Leads>| leads.iter().any(|l| holds_pointer(l, [old.1, new.1]));

    [(Version::New, new.0), (Version::Old, old.0)].into_iter().find_map(|(version, variables)| {
        let suffix = names.suffix(version);
        let of_version = by_name.values().copied().filter(|f| f.name.ends_with(suffix));
        let run: Vec<&Function> = of_version.filter(|f| reached.contains(f.name.as_str())).collect();
        let is_outside = |callee: &&String| written.outside.contains(*callee);
        let through_pointers = run.iter().any(|f| f.statements.contains(&Statement::PointerCall));
        let taken: Vec<&String> = match through_pointers {
            true => run.iter().chain([initialize]).flat_map(|f| f.takes.iter().filter(is_outside)).collect(),
            false => Vec::new(),
        };
        // Some function to name, for what any of them may do.
        let outside = run.iter().flat_map(|f| f.calls.iter().filter(is_outside)).chain(taken.iter().copied()).min()?;

        let open = |p: &&Passed| {
            // What is behind another file's variable is that file's.
            if p.value_of.as_deref().is_some_and(foreign) {
                return false;
            }
            match &p.callee {
                Some(callee) if is_outside(&callee) => {
                    let parameter = (callee.clone(), p.position);
                    let is_known = written.modelled.contains(&parameter) || written.constant.contains(&parameter);
                    !is_known || holds(&p.leads)
                }
                Some(_) => false,
                None => !taken.is_empty() && holds(&p.leads),
            }
        };
        if let Some(p) = run.iter().flat_map(|f| &f.passes).find(open) {
            return Some(format!(
                "no difference found, but {} may write through a pointer that its argument {} leads to, which is not \
                 looked at",
                shown(p.callee.as_ref().unwrap_or(outside)),
                p.position + 1
            ));
        }
        // An address outside code gets in a way its arguments do not show.
        let is_handed = !taken.is_empty() || run.iter().any(|f| f.gives.iter().any(|callee| is_outside(&callee)));
        let is_hidden = |f: &&Function| {
            f.casts.iter().any(|c| c.to.as_ref().is_none_or(&holds) || holds(&c.from))
                || f.records.iter().any(|tag| is_union(tag, [old.1, new.1]) && holds_pointer_in(tag, [old.1, new.1]))
        };
        if is_handed && run.iter().any(is_hidden) {
            return Some(format!(
                "no difference found, but {} may write through a pointer that the {} version turns into something \
                 else, which is not looked at",
                shown(outside),
                version.word()
            ));
        }
        let left_out = |v: &&String| {
            initialize.sets.contains(*v)
                && !v.starts_with(&names.harness)
                && !v.starts_with("__CPROVER_")
                && !compared.contains(v.strip_suffix(suffix).unwrap_or(v))
                && !variables.constant.contains(&source_name(v, suffix))
                && !variables.foreign_constant.contains(*v)
                && !(foreign(v) && STREAMS.contains(&v.as_str()))
        };
        // Its own ones are only written through an address it hands over;
        // those of another file by anybody.
        let addressed = run.iter().flat_map(|f| &f.addresses).filter(|_| is_handed);
        let read = run.iter().flat_map(|f| &f.mentions).filter(|v| foreign(v));
        let v = addressed.chain(read).find(left_out)?;
        Some(format!(
            "no difference found, but {} may write to {}, which is not looked at",
            shown(outside),
            shown(&last_name(v, suffix))
        ))
    })
}

fn holds_pointer(leads: &Leads, types: [&Typedefs; 2]) -> bool {
    match leads {
        Leads::Pointer => true,
        Leads::Record(tag) => holds_pointer_in(tag, types),
    }
}

/// Whether there is a pointer in a structure or union, by CBMC's name for it.
fn holds_pointer_in(tag: &str, types: [&Typedefs; 2]) -> bool {
    match tag.strip_prefix("tag-") {
        // One without a tag has its members in its name.
        Some(members) if members.starts_with("#anon#") => members.contains("*{") || members.contains("tag-"),
        Some(tag) => types.iter().any(|t| t.tagged_holds_pointer(tag)),
        // One defined inside a function.
        None => true,
    }
}

fn is_union(tag: &str, types: [&Typedefs; 2]) -> bool {
    match tag.strip_prefix("tag-") {
        Some(members) if members.starts_with("#anon#") => members.contains("UN["),
        Some(tag) => types.iter().any(|t| t.is_union(tag)),
        None => true,
    }
}
