//! From CBMC's properties and their replays to one outcome per function.
//!
//! CBMC finds candidates; only a replay on real compiled code turns one into
//! a finding. A check of the harness (`shipm.return`, `shipm.calls`...) that
//! fails is replayed with both copies; a safety property (overflow, bounds,
//! division) that fails is replayed with each copy alone, to tell which copy
//! the sanitizers stop. A difference or a crash that needs a stand-in's
//! answer is `conditional`. When several findings apply, the most serious
//! wins: a new crash, then a change, then both misbehaving, then a
//! conditional one.

use anyhow::Result;

use crate::cbmc::{CbmcResult, Property, Status};
use crate::model::Outcome;
use crate::rename::OLD_SUFFIX;
use crate::replay::{ReplayRun, Side};

/// The outcome for one function. `replay` runs a property's counterexample
/// on the given side.
pub fn decide(cbmc: &CbmcResult, replay: &dyn Fn(&Property, Side) -> Result<ReplayRun>) -> Outcome {
    if cbmc.timed_out {
        return Outcome::Unknown { reason: "time cap".into() };
    }
    let mut props: Vec<&Property> = cbmc.properties.iter().collect();
    props.sort_by(|a, b| a.id.cmp(&b.id));

    let mut best: Option<(u8, Outcome)> = None;
    let mut consider = |outcome: Outcome| {
        let rank = rank(&outcome);
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, outcome));
        }
    };
    let mut not_reproduced = false;
    let mut replay_error = None;

    for p in props.iter().filter(|p| p.failed() && !p.is_bound()) {
        if is_check(p) {
            match replay(p, Side::Both) {
                Ok(run) if clean(&run) && run.failed_checks.contains(&p.description) => {
                    consider(if run.stub_used {
                        Outcome::Conditional { checks: run.failed_checks, inputs: p.inputs.clone() }
                    } else {
                        Outcome::Changed {
                            checks: run.failed_checks,
                            inputs: p.inputs.clone(),
                            old_return_hex: run.old_return_hex,
                            new_return_hex: run.new_return_hex,
                            old_crashes: false,
                        }
                    });
                }
                Ok(_) => not_reproduced = true,
                Err(e) => replay_error = replay_error.or(Some(e.to_string())),
            }
            continue;
        }
        let (old, new) = match (replay(p, Side::Old), replay(p, Side::New)) {
            (Ok(old), Ok(new)) => (old, new),
            (Err(e), _) | (_, Err(e)) => {
                replay_error = replay_error.or(Some(e.to_string()));
                continue;
            }
        };
        // A crash on a stand-in's answer holds only if the outside code can
        // give that answer.
        let needs_stand_in = |run: &ReplayRun| run.stub_used && crash(run).is_some();
        if needs_stand_in(&old) || needs_stand_in(&new) {
            let sanitizer = crash(&new).or_else(|| crash(&old)).unwrap_or_default();
            consider(Outcome::Conditional { checks: vec![sanitizer], inputs: p.inputs.clone() });
            continue;
        }
        match (crash(&old), crash(&new)) {
            (None, Some(sanitizer)) => consider(Outcome::NewCrash { inputs: p.inputs.clone(), sanitizer }),
            (Some(_), Some(sanitizer)) => consider(Outcome::BothMisbehave { inputs: p.inputs.clone(), sanitizer }),
            (Some(_), None) => consider(Outcome::Changed {
                checks: vec![p.description.replace(OLD_SUFFIX, "")],
                inputs: p.inputs.clone(),
                old_return_hex: None,
                new_return_hex: new.new_return_hex,
                old_crashes: true,
            }),
            (None, None) => not_reproduced = true,
        }
    }

    if let Some((_, outcome)) = best {
        return outcome;
    }
    if not_reproduced {
        return Outcome::Unknown { reason: "not reproduced".into() };
    }
    if let Some(e) = replay_error {
        return Outcome::Unknown { reason: format!("replay failed: {e}") };
    }
    if let Some(p) = props.iter().find(|p| is_check(p) && p.status == Status::Unknown) {
        return Outcome::Unknown { reason: format!("cbmc left {} undecided", p.description) };
    }
    let bounded = props.iter().any(|p| p.is_bound() && p.status != Status::Success);
    Outcome::Same { bounded, reason: None }
}

/// A check the harness makes (not a bound).
fn is_check(p: &Property) -> bool {
    p.description.starts_with("shipm.") && !p.is_bound()
}

/// The replay ran to its end on exactly the inputs given.
fn clean(run: &ReplayRun) -> bool {
    run.finished && run.sanitizer_error.is_none() && run.problems.is_empty()
}

/// The sanitizer report of a run that a sanitizer stopped, on exactly the
/// inputs given.
fn crash(run: &ReplayRun) -> Option<String> {
    if run.problems.is_empty() {
        run.sanitizer_error.clone()
    } else {
        None
    }
}

/// Lower is more serious.
fn rank(outcome: &Outcome) -> u8 {
    match outcome {
        Outcome::NewCrash { .. } => 0,
        Outcome::Changed { .. } => 1,
        Outcome::BothMisbehave { .. } => 2,
        Outcome::Conditional { .. } => 3,
        Outcome::Same { .. } => 4,
        Outcome::Unknown { .. } => 5,
    }
}
