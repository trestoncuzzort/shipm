//! From CBMC's properties and their replays to one outcome per function.
//!
//! CBMC only proposes inputs. For each property it says can fail, the old
//! and the new version run as two real programs on that property's input, and
//! what the two programs do is the finding, whichever property it was: both
//! return and a result differs, only one crashes, ends the program or never
//! ends, or both crash. A finding that needs a stand-in's answer is
//! `conditional`. When several apply, the most serious wins: a new crash,
//! then a change, then both misbehaving, then a conditional one.

use anyhow::Result;

use crate::cbmc::{CbmcResult, Property, Status};
use crate::handed::ARGUMENT;
use crate::model::{InputValue, Outcome};
use crate::rename::OLD_SUFFIX;
use crate::replay::{differences, ended, own_names, End, ReplayRun, Side, LAYOUTS};
use crate::writes;

/// A way to run one version on an input. It is given the input and nothing
/// else CBMC said.
pub type Replay<'a> = &'a dyn Fn(&[InputValue], Side) -> Result<ReplayRun>;

/// The outcome for one function. For each failed property the `replays`
/// are tried in order, and the first whose two programs show a finding
/// decides it: the replay with the real C library in place of stand-ins comes
/// first, so a difference that holds with the real library is not
/// `conditional`.
///
/// `crash_doubt`, when given, says why no crash is a finding for this
/// function (an input holds pointers that point nowhere real): if nothing
/// but crashes is found the outcome is `unknown` for that reason, never
/// `same`.
pub fn decide(cbmc: &CbmcResult, replays: &[Replay], crash_doubt: Option<&str>) -> Outcome {
    if cbmc.timed_out {
        return Outcome::Unknown { reason: "time cap".into() };
    }
    let mut props: Vec<&Property> = cbmc.properties.iter().collect();
    props.sort_by(|a, b| a.id.cmp(&b.id));

    let mut best: Option<(u8, Outcome)> = None;
    let mut not_reproduced: Option<&Property> = None;
    let mut replay_error = None;
    let mut doubted = false;

    // What the model says of itself is no input to try.
    let refused = |p: &Property| writes::refused(&p.description).filter(|_| p.status != Status::Success);
    let proposal = |p: &&Property| p.failed() && !p.is_bound() && refused(p).is_none();
    let mut proposals: Vec<&Property> = props.iter().copied().filter(proposal).collect();
    if crash_doubt.is_some() {
        // The safety checks mostly propose crashes, which would not count:
        // they come last, and only while nothing is found.
        proposals.sort_by_key(|p| !is_check(p));
    }
    let mut tried: Vec<&[InputValue]> = Vec::new();
    for p in proposals {
        // The same input again shows the same again.
        if tried.contains(&p.inputs.as_slice()) || (crash_doubt.is_some() && !is_check(p) && best.is_some()) {
            continue;
        }
        tried.push(&p.inputs);
        let (mut found, mut ran, mut error) = (None, false, None);
        let best_rank = best.as_ref().map(|(rank, _)| *rank);
        for replay in replays {
            match compare(&p.inputs, *replay, crash_doubt.is_some(), best_rank, None) {
                Ok(Shown::Finding(rank, outcome)) => {
                    found = Some((rank, outcome));
                    break;
                }
                Ok(Shown::Doubtful) => (doubted, ran) = (true, true),
                Ok(Shown::Nothing | Shown::Cut(_)) => ran = true,
                // The last replay's error: the one every other falls back to.
                Err(e) => error = Some(e.to_string()),
            }
        }
        match found {
            Some((rank, outcome)) => {
                if best_rank.is_none_or(|best| rank < best) {
                    best = Some((rank, outcome));
                }
                // Nothing is more serious.
                if rank == 0 {
                    break;
                }
            }
            None if ran => not_reproduced = not_reproduced.or(Some(p)),
            None => replay_error = replay_error.or(error),
        }
    }

    if let Some((_, outcome)) = best {
        return outcome;
    }
    if let (true, Some(why)) = (doubted, crash_doubt) {
        return Outcome::Unknown { reason: why.to_string() };
    }
    // What the model can see and not compare: the two programs show nothing.
    let unseen = |p: &&Property| p.failed() && p.description.starts_with(UNSEEN);
    if let Some(p) = props.iter().copied().find(unseen) {
        let name = &p.description[UNSEEN.len()..];
        return Outcome::Unknown {
            reason: format!("both versions can point {name} at something outside every buffer, which is not compared"),
        };
    }
    let handed = |p: &&Property| p.failed() && p.description.starts_with(ARGUMENT);
    if let Some(p) = props.iter().copied().find(handed) {
        let name = &p.description[ARGUMENT.len()..];
        return Outcome::Unknown {
            reason: format!(
                "{name} may lead to something else in the new version, and no replay shows whether it does"
            ),
        };
    }
    if let Some(p) = not_reproduced.filter(|p| !p.wrote.is_empty()) {
        return Outcome::Unknown { reason: writes::needed(&p.wrote) };
    }
    if let Some(p) = not_reproduced {
        return Outcome::Unknown { reason: format!("not reproduced: {}", named(&p.inputs)) };
    }
    if let Some(e) = replay_error {
        return Outcome::Unknown { reason: format!("replay failed: {e}") };
    }
    if let Some(why) = props.iter().find_map(|p| refused(p)) {
        return Outcome::Unknown { reason: format!("no difference found, but {why}") };
    }
    if let Some(p) = props.iter().find(|p| is_check(p) && p.status == Status::Unknown) {
        return Outcome::Unknown { reason: format!("cbmc left {} undecided", p.description) };
    }
    let bounded = props.iter().any(|p| p.is_bound() && p.status != Status::Success);
    Outcome::Same { bounded, reason: None }
}

/// The start of a check that fails where both versions leave a result the
/// check cannot compare.
const UNSEEN: &str = "shipm.unseen.";

/// What one model checker run shows: [`decide`], and at the `last` unwind
/// bound [`past_the_bounds`] too when that is no finding.
pub fn settle(cbmc: &CbmcResult, replays: &[Replay], crash_doubt: Option<&str>, last: bool) -> Outcome {
    let outcome = decide(cbmc, replays, crash_doubt);
    if !last || !matches!(outcome, Outcome::Same { .. } | Outcome::Unknown { .. }) {
        return outcome;
    }
    match past_the_bounds(cbmc, replays, crash_doubt) {
        Some(Outcome::Unknown { .. }) if matches!(outcome, Outcome::Unknown { .. }) => outcome,
        Some(past) => past,
        None => outcome,
    }
}

/// What the two versions do past the bounds, asked when nothing within them
/// is a finding: CBMC drops a path that passes a bound, so a loop that never
/// ends looks like one that is only long. Each bound CBMC says can be passed
/// comes with an input that passes it, and that input is replayed.
///
/// `None`: on each of those inputs both versions ended and did the same, or
/// the version run first did not end in time, so there is nothing to
/// compare. `unknown`: whether the new version ends could not be seen, which
/// may be what it was written for.
pub fn past_the_bounds(cbmc: &CbmcResult, replays: &[Replay], crash_doubt: Option<&str>) -> Option<Outcome> {
    let is_old = |p: &Property| p.function.ends_with(OLD_SUFFIX);
    let mut passed: Vec<&Property> = cbmc.properties.iter().filter(|p| p.failed() && p.is_bound()).collect();
    passed.sort_by(|a, b| (is_old(a), &a.id).cmp(&(is_old(b), &b.id)));

    let mut best: Option<(u8, Outcome)> = None;
    let mut unseen = None;
    let mut tried: Vec<&[InputValue]> = Vec::new();
    for p in passed {
        if tried.contains(&p.inputs.as_slice()) {
            continue;
        }
        tried.push(&p.inputs);
        // The version whose loop this is runs second, and only if the other
        // one ended: when neither does there is nothing to find, and each
        // takes the whole time.
        let first = if is_old(p) { Side::New } else { Side::Old };
        let (mut seen, mut why_not) = (false, None);
        for replay in replays {
            let best_rank = best.as_ref().map(|(rank, _)| *rank);
            match compare(&p.inputs, *replay, crash_doubt.is_some(), best_rank, Some(first)) {
                Ok(Shown::Finding(rank, outcome)) => {
                    if best_rank.is_none_or(|best| rank < best) {
                        best = Some((rank, outcome));
                    }
                    seen = true;
                    break;
                }
                Ok(Shown::Nothing) => seen = true,
                Ok(Shown::Doubtful) => why_not = crash_doubt.map(str::to_string),
                Ok(Shown::Cut(why)) => why_not = Some(format!("{PAST_A_BOUND}, and its replay was cut short: {why}")),
                Err(e) => why_not = Some(format!("{PAST_A_BOUND}, and its replay failed: {e}")),
            }
        }
        if best.as_ref().is_some_and(|(rank, _)| *rank == 0) {
            break;
        }
        if !seen && !is_old(p) {
            unseen = unseen.or(why_not);
        }
    }
    best.map(|(_, outcome)| outcome).or(unseen.map(|reason| Outcome::Unknown { reason }))
}

const PAST_A_BOUND: &str = "the new version passes a bound of the check";

/// The ways to run both versions on one input: as every finding is replayed;
/// `again`, the same code where whatever a program does not set itself holds
/// something else and everything stands at other addresses, in a layout of
/// its own for each number below [`LAYOUTS`]; and `built` with the project's
/// own flags and no sanitizer.
pub struct Twice<'a> {
    pub run: Replay<'a>,
    pub again: Again<'a>,
    pub built: Replay<'a>,
}

/// A [`Replay`] in one of the [`LAYOUTS`].
pub type Again<'a> = &'a dyn Fn(usize, &[InputValue], Side) -> Result<ReplayRun>;

/// What real runs say about a function in which the model checker found no
/// difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    /// Both versions ran on all of this many inputs and differed on none; on
    /// one at least they came to the end and did the same. How fast the
    /// machine is does not show in it.
    Same(u32),
    /// The model is wrong about this code: a finding, or `unknown`.
    Not(Outcome),
}

/// The model checker found no difference in its model of the code. Whether
/// the model is right about the code is a question of its own, so the real
/// programs run on `inputs`, which go through the code: a difference between
/// them counts as one anywhere else does.
///
/// The model speaks against such a difference, so it has to hold in more runs
/// than a proposed one does: for each of the [`LAYOUTS`], each version does
/// the same again, in its own program and in that of [`Twice::again`]. What
/// depends on an address, on memory that nothing set, on the clock or on
/// chance does not, and then no run of this pair of programs is a finding or
/// stands behind a `same`, on any input: by chance they also agree. An input
/// on which both versions fail a check says nothing, and so does one on which
/// both runs were cut short. When none is left there is no `same`. Nor is
/// there one when the run of only one version was cut: code can cut its own
/// run on the input that tells, and on no other.
///
/// Where the two agree, so must they as the project builds them. A difference
/// that is there only then is no finding, since the code has no one meaning
/// (it breaks a promise the optimizer relies on, or asks what stands behind
/// an array), and it leaves no `same`.
///
/// Nor is there one when time ran out before every input had run: a slow
/// machine, or code that makes itself slow, would leave out the input that
/// tells, and the receipt would name another number each time.
pub fn try_out(inputs: &[Vec<InputValue>], pairs: &[Twice], crash_doubt: Option<&str>) -> Tried {
    let (mut agreed, mut all_ran) = (false, true);
    let mut best: Option<(u8, Outcome)> = None;
    let mut open: Option<String> = None;
    let mut why_not: Option<String> = None;
    for pair in pairs {
        // What this pair adds: whether both versions agree on an input, and
        // how many runs there were none of.
        let (mut agrees, mut late, mut failed) = (false, false, 0);
        let before = best.clone();
        for input in inputs {
            let best_rank = best.as_ref().map(|(rank, _)| *rank);
            match try_one(input, pair, best_rank, crash_doubt) {
                Ok(One::Agrees) => agrees = true,
                Ok(One::Finding(rank, outcome)) => best = Some((rank, outcome)),
                Ok(One::Open(why)) => open = open.or(Some(why)),
                Ok(One::Nothing(why)) => why_not = why_not.or(Some(why)),
                Ok(One::Late) => late = true,
                Err(e) => {
                    failed += 1;
                    why_not = why_not.or(Some(format!("{e:#}")));
                }
                Ok(One::Unsteady) => {
                    why_not = why_not.or(Some(NOT_STEADY.into()));
                    // A difference on another input held each time, so what
                    // another pair of programs does makes it no `same`.
                    if best != before {
                        open = open.or(Some(NOT_STEADY.into()));
                        best = before;
                    }
                    (agrees, late, failed) = (false, false, 0);
                    break;
                }
            }
            if best.as_ref().is_some_and(|(rank, _)| *rank == 0) {
                break;
            }
        }
        agreed |= agrees;
        // Where every run failed there are no such programs: the C library
        // has not all the outside code. The other pair stands alone then.
        all_ran &= !late && (failed == 0 || failed == inputs.len());
    }
    let unknown = |reason: String| Tried::Not(Outcome::Unknown { reason });
    match (best, open) {
        (Some((_, outcome)), _) => Tried::Not(outcome),
        (None, Some(why)) => unknown(why),
        (None, None) if !all_ran => unknown(NOT_ALL_RAN.into()),
        (None, None) if agreed => Tried::Same(inputs.len() as u32),
        (None, None) => unknown(match why_not {
            Some(why) => format!("{NO_REAL_RUN}: {why}"),
            None => NO_REAL_RUN.into(),
        }),
    }
}

/// No real run stands behind what the model checker says.
pub const NO_REAL_RUN: &str = "no difference was found, but no run of the two real programs confirms it";
/// Some of the runs are missing.
pub const NOT_ALL_RAN: &str = "no difference was found, but the two real programs did not get to run on every input";
/// The run of one version says nothing, and that of the other does.
const ONE_CUT: &str = "no difference was found, but on one input only one of the two real programs' runs was cut short";
/// Why an input on which both versions fail says nothing.
const BOTH_FAIL: &str = "both versions fail a check on an input that the model checker finds no fault with";
/// What a run says of an allocation in [`NO_ROOM`].
const TOO_LARGE: &str = "the sanitizer has no room for an allocation as large as the input asks for";
/// The same where neither run came to an end.
const NEITHER_ENDED: &str = "neither version ended";
/// The programs that the project's own flags give are not alike.
pub const NOT_AS_BUILT: &str =
    "built with the project's own flags and without a sanitizer, the two real programs differ on one input";
/// There are none.
pub const NO_BUILD: &str = "the two versions could not be built with the project's own flags";
/// They say nothing.
const BUILT_ENDS: &str = "built with the project's own flags, neither program came to its end";
/// Why one says nothing on which a run was another one the next time.
const NOT_STEADY: &str = "what the programs do is not the same from run to run";
/// A difference that was there and could not be looked at again.
const NOT_CONFIRMED: &str = "the two real programs differ on one input, and running them again failed";

/// What the real programs show on one input.
enum One {
    /// Both ran to the end, and did the same.
    Agrees,
    /// A finding and its [`rank`].
    Finding(u8, Outcome),
    /// They differ, in a way that is no finding: no `same` either.
    Open(String),
    /// Nothing, for this reason.
    Nothing(String),
    /// Time ran out before both had run.
    Late,
    /// They differ, and one of them is not the same from run to run.
    Unsteady,
}

fn try_one(inputs: &[InputValue], pair: &Twice, best_rank: Option<u8>, crash_doubt: Option<&str>) -> Result<One> {
    let mut runs = Vec::new();
    for side in [Side::Old, Side::New] {
        let run = (pair.run)(inputs, side)?;
        if run.is_late() {
            return Ok(One::Late);
        }
        runs.push(run);
    }
    let (old, new) = (&runs[0], &runs[1]);
    match (why_cut(old), why_cut(new)) {
        (None, None) => {}
        (Some(why), Some(_)) => return Ok(One::Nothing(why)),
        (Some(why), None) | (None, Some(why)) => return Ok(One::Open(format!("{ONE_CUT}: {why}"))),
    }
    // Also when the two reports are not worded alike, and when it took an
    // answer of a stand-in.
    if gone_wrong(old).is_some() && gone_wrong(new).is_some() {
        let neither_ended = old.never_ended() && new.never_ended();
        return Ok(One::Nothing(if neither_ended { NEITHER_ENDED } else { BOTH_FAIL }.into()));
    }
    let Some(outcome) = finding(inputs, old, new) else {
        return Ok(try_built(inputs, pair));
    };
    let rank = rank(&outcome, old.used_stand_in() || new.used_stand_in());
    let found = match crash_doubt {
        Some(why) if [old, new].iter().any(|run| gone_wrong(run).is_some()) => One::Open(why.into()),
        _ if best_rank.is_some_and(|best| rank >= best) => return Ok(One::Nothing(String::new())),
        _ => One::Finding(rank, outcome),
    };
    // A version that tosses a coin does the same in all of these once in
    // 16,384 times.
    for layout in 0..LAYOUTS {
        for (side, first) in [(Side::Old, old), (Side::New, new)] {
            for again in [(pair.again)(layout, inputs, side), (pair.run)(inputs, side)] {
                match again {
                    Ok(run) if why_cut(&run).is_none() && run != *first => return Ok(One::Unsteady),
                    Ok(run) if why_cut(&run).is_none() => {}
                    _ => return Ok(One::Open(NOT_CONFIRMED.into())),
                }
            }
        }
    }
    Ok(found)
}

/// What the programs as the project builds them add, on an input where the
/// others agree.
fn try_built(inputs: &[InputValue], pair: &Twice) -> One {
    let both =
        || -> Result<[ReplayRun; 2]> { Ok([(pair.built)(inputs, Side::Old)?, (pair.built)(inputs, Side::New)?]) };
    let runs = match both() {
        Ok(runs) => runs,
        Err(e) => return One::Open(format!("{NO_BUILD}: {e:#}")),
    };
    let [old, new] = &runs;
    if old.is_late() || new.is_late() {
        return One::Late;
    }
    let ended = |run: &ReplayRun| why_cut(run).is_none() && gone_wrong(run).is_none();
    match (ended(old), ended(new)) {
        (false, false) => return One::Nothing(BUILT_ENDS.into()),
        (true, true) if finding(inputs, old, new).is_none() => return One::Agrees,
        _ => {}
    }
    // The clock, or chance, can tell them apart as well.
    for _ in 0..BUILT_AGAIN {
        match both() {
            Ok(again) if again.iter().any(ReplayRun::is_late) => return One::Late,
            Ok(again) if again == runs => {}
            Ok(_) => return One::Unsteady,
            Err(_) => return One::Late,
        }
    }
    One::Open(NOT_AS_BUILT.into())
}

/// How often two programs that differ only as the project builds them run
/// again. Whatever comes of it there is no `same`, but for one that another
/// pair of programs gives.
const BUILT_AGAIN: usize = 3;

/// How a report starts on an allocation that AddressSanitizer has no room for:
/// a size past its limit, no memory left ("out of memory"), and a count times
/// a size that no `size_t` holds. It ends the program there, where the C
/// library gives a null pointer.
const NO_ROOM: &[&str] = &["allocation-size-too-big", "out", "calloc", "reallocarray"];

/// Why a run says nothing about what its version does.
fn why_cut(run: &ReplayRun) -> Option<String> {
    if let End::Crashed(report) = &run.end {
        let kind = report.strip_prefix("AddressSanitizer: ").and_then(|report| report.split(' ').next());
        if kind.is_some_and(|kind| NO_ROOM.contains(&kind)) {
            return Some(TOO_LARGE.into());
        }
    }
    if run.is_settled() {
        return None;
    }
    Some(match (run.problems.first(), &run.end) {
        (Some(problem), _) => problem.clone(),
        (None, End::Cut(why)) => why.clone(),
        _ => "the function's time cap".into(),
    })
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

/// What the two programs show on one input.
enum Shown {
    /// A finding and its [`rank`].
    Finding(u8, Outcome),
    /// A crash or a hang, for a function whose crashes are in doubt.
    Doubtful,
    Nothing,
    /// A run was cut short, by what the text says: that says nothing about
    /// what it would have done.
    Cut(String),
}

/// Runs the old and the new version on `inputs` and says what the pair
/// shows. `best_rank` is the rank of the best finding so far. `first`, when
/// given, runs first, and the other version only if that one ended.
fn compare(
    inputs: &[InputValue],
    replay: Replay,
    crashes_doubted: bool,
    best_rank: Option<u8>,
    first: Option<Side>,
) -> Result<Shown> {
    let start = first.unwrap_or(Side::Old);
    let one = replay(inputs, start)?;
    if let Some(shown) = cut_short(&one) {
        return Ok(shown);
    }
    if first.is_some() && one.never_ended() {
        return Ok(Shown::Nothing);
    }
    let other = replay(inputs, if start == Side::Old { Side::New } else { Side::Old })?;
    if let Some(shown) = cut_short(&other) {
        return Ok(shown);
    }
    let (old, new) = if start == Side::Old { (one, other) } else { (other, one) };
    let Some(outcome) = finding(inputs, &old, &new) else {
        return Ok(Shown::Nothing);
    };
    if crashes_doubted && [&old, &new].iter().any(|run| gone_wrong(run).is_some()) {
        return Ok(Shown::Doubtful);
    }
    // The two programs ran one after the other. Code that reads the clock,
    // or anything else that changes from run to run, would show a difference
    // that is not the change's: the old version must do the same again. A
    // finding that will not be used needs no second look, and neither does an
    // old version that took all its time.
    let rank = rank(&outcome, old.used_stand_in() || new.used_stand_in());
    let is_used = best_rank.is_none_or(|best| rank < best);
    if is_used && !old.never_ended() && replay(inputs, Side::Old)? != old {
        return Ok(Shown::Nothing);
    }
    Ok(Shown::Finding(rank, outcome))
}

/// What a run that is not settled shows; `None` for one that is.
fn cut_short(run: &ReplayRun) -> Option<Shown> {
    if run.is_settled() {
        return None;
    }
    // A stand-in out of answers is a bound the check states. Any other
    // problem (CBMC gave no value for an input, because it never got to the
    // function) leaves open what the version does.
    if let Some(problem) = run.problems.iter().find(|p| !p.starts_with("bound reached: ")) {
        return Some(Shown::Cut(problem.clone()));
    }
    Some(match &run.end {
        _ if !run.problems.is_empty() => Shown::Nothing,
        End::Cut(why) => Shown::Cut(why.clone()),
        _ => Shown::Cut("the function's time cap".into()),
    })
}

/// What went wrong in a run: a sanitizer's report, or that it did not end.
fn gone_wrong(run: &ReplayRun) -> Option<String> {
    matches!(run.end, End::Crashed(_) | End::TimedOut(_)).then(|| ended(&run.end))
}

/// The finding in two settled runs, if there is one.
fn finding(inputs: &[InputValue], old: &ReplayRun, new: &ReplayRun) -> Option<Outcome> {
    let inputs = inputs.to_vec();
    let differences = differences(old, new);
    let returned_hex = |run: &ReplayRun| run.value("return").map(str::to_string);
    // Two versions that both ended themselves (`exit(1)`, a failed assert) are
    // compared as two that returned are.
    let both_stopped = matches!((&old.end, &new.end), (End::Stopped(_), End::Stopped(_)));
    if both_stopped || (&old.end, &new.end) == (&End::Returned, &End::Returned) {
        let checks: Vec<String> = differences.iter().map(|d| d.check.clone()).collect();
        return match checks.is_empty() {
            true => None,
            false if old.used_stand_in() || new.used_stand_in() => {
                Some(Outcome::Conditional { checks, inputs, differences })
            }
            false => Some(Outcome::Changed {
                checks,
                inputs,
                old_return_hex: returned_hex(old),
                new_return_hex: returned_hex(new),
                old_crashes: false,
                differences,
            }),
        };
    }
    let fix = |why: &String| Outcome::Changed {
        checks: vec![own_names(why)],
        inputs: inputs.clone(),
        old_return_hex: None,
        new_return_hex: returned_hex(new),
        old_crashes: true,
        differences: differences.clone(),
    };
    let new_crash = |why: &String| Outcome::NewCrash {
        inputs: inputs.clone(),
        sanitizer: why.clone(),
        differences: differences.clone(),
    };
    let both = |why: &String| Outcome::BothMisbehave {
        inputs: inputs.clone(),
        sanitizer: why.clone(),
        differences: differences.clone(),
        reason: None,
    };
    // The outcome, what ended the run or runs it rests on, and those runs.
    let (outcome, why, rests_on): (Outcome, String, &[&ReplayRun]) = match (gone_wrong(old), gone_wrong(new)) {
        // Neither ended: they may only be slow.
        (Some(_), Some(_)) if old.never_ended() && new.never_ended() => return None,
        (Some(was), Some(is)) => {
            let why = match old.never_ended() || new.never_ended() {
                true => format!("{was} (old version), {is} (new version)"),
                false => is,
            };
            (both(&why), why, &[old, new])
        }
        (_, Some(why)) => (new_crash(&why), why, &[new]),
        (Some(why), _) => (fix(&why), why, &[old]),
        // A failed assert, or a call that ends the program, in one version
        // where the other returns.
        (None, None) => match (&old.end, &new.end) {
            (End::Returned, End::Stopped(why)) => (new_crash(why), why.clone(), &[new]),
            (End::Stopped(why), End::Returned) => (fix(why), why.clone(), &[old]),
            _ => return None,
        },
    };
    // A crash on a stand-in's answer holds only if the outside code can
    // give that answer. Where both versions fail on it nothing changed, with
    // that answer or without: that is no finding to make conditional.
    let one_sided = !matches!(outcome, Outcome::BothMisbehave { .. });
    if one_sided && rests_on.iter().any(|run| run.used_stand_in()) {
        return Some(Outcome::Conditional { checks: vec![why], inputs, differences });
    }
    Some(outcome)
}

/// A check the harness makes (not a bound).
fn is_check(p: &Property) -> bool {
    p.description.starts_with("shipm.") && !p.is_bound()
}

/// The most digits of one input's value, and the most inputs, that a reason
/// names.
const NAMED_DIGITS: usize = 32;
const NAMED_INPUTS: usize = 6;

/// `inputs` for a reason: `shipm_in_0 = 4d000000, shipm_buf_1 = 0000...`,
/// by the names and bytes the receipt lists inputs with.
fn named(inputs: &[InputValue]) -> String {
    if inputs.is_empty() {
        return "the function takes no input".into();
    }
    let mut words: Vec<String> = inputs
        .iter()
        .take(NAMED_INPUTS)
        .map(|i| match i.bytes_hex.get(..NAMED_DIGITS) {
            Some(start) if i.bytes_hex.len() > NAMED_DIGITS => format!("{} = {start}...", i.name),
            _ => format!("{} = {}", i.name, i.bytes_hex),
        })
        .collect();
    if inputs.len() > NAMED_INPUTS {
        words.push(format!("{} more", inputs.len() - NAMED_INPUTS));
    }
    words.join(", ")
}

/// Lower is more serious. `on_an_answer`: the runs had a stand-in's answer.
/// Where both versions fail on one, nothing changed, and even that holds
/// only if the outside code answers so: any difference says more.
fn rank(outcome: &Outcome, on_an_answer: bool) -> u8 {
    match outcome {
        Outcome::NewCrash { .. } => 0,
        Outcome::Changed { .. } => 1,
        Outcome::BothMisbehave { .. } if !on_an_answer => 2,
        Outcome::Conditional { .. } => 3,
        Outcome::BothMisbehave { .. } => 4,
        Outcome::Same { .. } => 5,
        Outcome::Unknown { .. } => 6,
    }
}
