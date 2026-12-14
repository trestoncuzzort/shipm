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

/// A way to run a property's counterexample on the given side.
pub type Replay<'a> = &'a dyn Fn(&Property, Side) -> Result<ReplayRun>;

/// The outcome for one function. For each failed property the `replays`
/// are tried in order, and the first whose runs show a finding decides it:
/// the replay with the real C library in place of stand-ins comes first, so
/// a difference that holds with the real library is not `conditional`.
///
/// `crash_doubt`, when given, says why no crash is a finding for this
/// function (an input holds pointers that point nowhere real): crash
/// candidates are then not replayed, and if nothing else is found the
/// outcome is `unknown` for that reason, never `same`.
pub fn decide(cbmc: &CbmcResult, replays: &[Replay], crash_doubt: Option<&str>) -> Outcome {
    if cbmc.timed_out {
        return Outcome::Unknown { reason: "time cap".into() };
    }
    let mut props: Vec<&Property> = cbmc.properties.iter().collect();
    props.sort_by(|a, b| a.id.cmp(&b.id));

    let mut best: Option<(u8, Outcome)> = None;
    let mut not_reproduced = false;
    let mut replay_error = None;
    let mut doubted = false;

    for p in props.iter().filter(|p| p.failed() && !p.is_bound()) {
        if crash_doubt.is_some() && !is_check(p) {
            doubted = true;
            continue;
        }
        let (mut found, mut ran, mut error) = (None, false, None);
        for replay in replays {
            match classify(p, *replay) {
                Ok(Some(outcome)) => {
                    found = Some(outcome);
                    break;
                }
                Ok(None) => ran = true,
                // The last replay's error: the one every other falls back to.
                Err(e) => error = Some(e.to_string()),
            }
        }
        match found {
            Some(outcome) => {
                let rank = rank(&outcome);
                if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                    best = Some((rank, outcome));
                }
            }
            None if ran => not_reproduced = true,
            None => replay_error = replay_error.or(error),
        }
    }

    if let Some((_, outcome)) = best {
        return outcome;
    }
    if let (true, Some(why)) = (doubted, crash_doubt) {
        return Outcome::Unknown { reason: why.to_string() };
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

/// The unwind bounds to try, smallest first: the powers of two up to half
/// of `full`, then `full` itself, so each bound at least doubles the last.
pub fn unwind_schedule(full: u32) -> Vec<u32> {
    let mut bounds: Vec<u32> =
        std::iter::successors(Some(1u32), |b| b.checked_mul(2)).take_while(|b| b.saturating_mul(2) <= full).collect();
    bounds.push(full);
    bounds
}

/// Runs `run` (model checking plus replay at one unwind bound) at each
/// bound of `schedule` until one settles the function. A finding at any
/// bound is real, since the replay confirmed it, so it ends the search; so
/// does `same` at a bound no loop reached. Otherwise `same` needs the last
/// bound. A run that fails or reaches the time cap ends the search as
/// `unknown`, naming the largest bound that found nothing.
pub fn deepen(schedule: &[u32], mut run: impl FnMut(u32) -> Result<Outcome>) -> Outcome {
    let mut nothing_up_to: Option<u32> = None;
    let note = |reason: String, up_to: Option<u32>| match up_to {
        Some(b) => Outcome::Unknown { reason: format!("{reason}; no difference up to unwind {b}") },
        None => Outcome::Unknown { reason },
    };
    for (i, &bound) in schedule.iter().enumerate() {
        let last = i + 1 == schedule.len();
        match run(bound) {
            Err(e) => return note(format!("{e:#}"), nothing_up_to),
            Ok(Outcome::Same { bounded: true, .. }) if !last => nothing_up_to = Some(bound),
            Ok(Outcome::Unknown { reason }) if reason == "time cap" || last => return note(reason, nothing_up_to),
            // A difference the replay did not confirm: a deeper run may find
            // one it does.
            Ok(Outcome::Unknown { .. }) => {}
            Ok(outcome) => return outcome,
        }
    }
    Outcome::Unknown { reason: "no unwind bound to run".into() }
}

/// What one replay's runs show for `p`: a finding, or `None` when they do
/// not reproduce it. A failed harness check runs both copies; a failed
/// safety property runs each copy alone, to tell which one crashes.
fn classify(p: &Property, replay: Replay) -> Result<Option<Outcome>> {
    if let Some(copy) = p.description.strip_prefix("shipm.assert.") {
        return classify_assert(p, replay, copy == "new");
    }
    if is_check(p) {
        let run = replay(p, Side::Both)?;
        if !clean(&run) || !run.failed_checks.contains(&p.description) {
            return Ok(None);
        }
        return Ok(Some(if run.stub_used {
            Outcome::Conditional { checks: run.failed_checks, inputs: p.inputs.clone() }
        } else {
            Outcome::Changed {
                checks: run.failed_checks,
                inputs: p.inputs.clone(),
                old_return_hex: run.old_return_hex,
                new_return_hex: run.new_return_hex,
                old_crashes: false,
            }
        }));
    }
    let old = replay(p, Side::Old)?;
    let new = replay(p, Side::New)?;
    // Each copy either finished or a sanitizer stopped it: a copy that hung
    // or stopped short says nothing about what it would have done.
    if !settled(&old) || !settled(&new) {
        return Ok(None);
    }
    // A crash on a stand-in's answer holds only if the outside code can
    // give that answer.
    let needs_stand_in = |run: &ReplayRun| run.stub_used && crash(run).is_some();
    if needs_stand_in(&old) || needs_stand_in(&new) {
        let sanitizer = crash(&new).or_else(|| crash(&old)).unwrap_or_default();
        return Ok(Some(Outcome::Conditional { checks: vec![sanitizer], inputs: p.inputs.clone() }));
    }
    Ok(match (crash(&old), crash(&new)) {
        (None, Some(sanitizer)) => Some(Outcome::NewCrash { inputs: p.inputs.clone(), sanitizer }),
        (Some(_), Some(sanitizer)) => Some(Outcome::BothMisbehave { inputs: p.inputs.clone(), sanitizer }),
        (Some(_), None) => Some(Outcome::Changed {
            checks: vec![p.description.replace(OLD_SUFFIX, "")],
            inputs: p.inputs.clone(),
            old_return_hex: None,
            new_return_hex: new.new_return_hex,
            old_crashes: true,
        }),
        (None, None) => None,
    })
}

/// What one replay's runs show for an assert that only one copy fails (the
/// new one when `new_fails`), on an input the other returns from: each copy
/// runs alone, and the assert must end the one run while the other finishes.
/// The new copy failing it is a new crash, the old one a fix; either is
/// `conditional` when the failing run used a stand-in's answer.
fn classify_assert(p: &Property, replay: Replay, new_fails: bool) -> Result<Option<Outcome>> {
    let old = replay(p, Side::Old)?;
    let new = replay(p, Side::New)?;
    let (failing, returning) = if new_fails { (&new, &old) } else { (&old, &new) };
    let Some(assertion) = failing.assert_failed.clone().filter(|_| failing.problems.is_empty()) else {
        return Ok(None);
    };
    if !clean(returning) {
        return Ok(None);
    }
    if failing.stub_used {
        return Ok(Some(Outcome::Conditional { checks: vec![assertion], inputs: p.inputs.clone() }));
    }
    Ok(Some(if new_fails {
        Outcome::NewCrash { inputs: p.inputs.clone(), sanitizer: assertion }
    } else {
        Outcome::Changed {
            checks: vec![assertion],
            inputs: p.inputs.clone(),
            old_return_hex: None,
            new_return_hex: new.new_return_hex.clone(),
            old_crashes: true,
        }
    }))
}

/// A check the harness makes (not a bound).
fn is_check(p: &Property) -> bool {
    p.description.starts_with("shipm.") && !p.is_bound()
}

/// The replay ran to its end on exactly the inputs given.
fn clean(run: &ReplayRun) -> bool {
    run.finished && run.sanitizer_error.is_none() && run.problems.is_empty()
}

/// The run finished, or a sanitizer or a failed assert stopped it, on
/// exactly the inputs given.
fn settled(run: &ReplayRun) -> bool {
    clean(run) || crash(run).is_some() || (run.assert_failed.is_some() && run.problems.is_empty())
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
