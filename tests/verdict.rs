use std::cell::{Cell, RefCell};

use anyhow::{anyhow, Result};
use shipm::cbmc::{CbmcResult, Property, Status};
use shipm::model::{Difference, InputValue, Outcome};
use shipm::replay::{Call, End, ReplayRun, Side, HANG_AFTER};
use shipm::verdict::{decide, deepen, past_the_bounds, unwind_schedule};

/// A property, and for a failed one an input that names it: the property's
/// id as hex, so that a canned replay can tell which input it was given.
fn prop(id: &str, description: &str, function: &str, status: Status) -> Property {
    let inputs = if status == Status::Failure {
        vec![InputValue { name: "shipm_in_0".into(), bytes_hex: hex::encode(id) }]
    } else {
        Vec::new()
    };
    Property {
        id: id.into(),
        description: description.into(),
        function: function.into(),
        status,
        inputs,
        wrote: Vec::new(),
    }
}

fn check(n: u32, description: &str, status: Status) -> Property {
    prop(&format!("shipm_harness.assertion.{n}"), description, "shipm_harness", status)
}

fn overflow() -> Property {
    prop("f.overflow.3", "arithmetic overflow on signed + in g + a", "f", Status::Failure)
}

fn result(properties: Vec<Property>) -> CbmcResult {
    CbmcResult { properties, timed_out: false }
}

fn run(end: End) -> ReplayRun {
    ReplayRun { end, values: Vec::new(), calls: Vec::new(), problems: Vec::new() }
}

/// A run that returned `hex`.
fn returned(hex: &str) -> ReplayRun {
    ReplayRun { values: vec![("return".into(), hex.into())], ..run(End::Returned) }
}

fn crashed(sanitizer: &str) -> ReplayRun {
    run(End::Crashed(sanitizer.into()))
}

fn stopped(why: &str) -> ReplayRun {
    run(End::Stopped(why.into()))
}

/// `run`, on a stand-in's answer.
fn on_an_answer(run: ReplayRun) -> ReplayRun {
    ReplayRun { calls: vec![Call { name: "ext".into(), args: vec![] }], ..run }
}

/// Decides with canned replays: `answer` gets the id of the property whose
/// input it is given, and the side.
fn decide_with(cbmc: &CbmcResult, answer: impl Fn(&str, Side) -> Result<ReplayRun>) -> (Outcome, Vec<(String, Side)>) {
    let calls = RefCell::new(Vec::new());
    let replay = |inputs: &[InputValue], side: Side| {
        let id = property_of(inputs);
        calls.borrow_mut().push((id.clone(), side));
        answer(&id, side)
    };
    let outcome = decide(cbmc, &[&replay], None);
    (outcome, calls.into_inner())
}

fn property_of(inputs: &[InputValue]) -> String {
    String::from_utf8(hex::decode(&inputs[0].bytes_hex).unwrap()).unwrap()
}

/// What `decide` says when every input makes the two versions do this.
fn decide_pair(cbmc: &CbmcResult, old: ReplayRun, new: ReplayRun) -> Outcome {
    decide_with(cbmc, |_, side| Ok(if side == Side::Old { old.clone() } else { new.clone() })).0
}

/// Decides with two replays: first `library` (the real C library in place
/// of stand-ins), then `stand_ins`.
fn decide_with_two(
    cbmc: &CbmcResult,
    library: impl Fn(Side) -> Result<ReplayRun>,
    stand_ins: impl Fn(Side) -> Result<ReplayRun>,
) -> Outcome {
    decide(cbmc, &[&|_, side| library(side), &|_, side| stand_ins(side)], None)
}

fn no_replay(_: &str, _: Side) -> Result<ReplayRun> {
    panic!("nothing to replay")
}

fn is_not_reproduced(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Unknown { reason } if reason.starts_with("not reproduced: shipm_in_0 = "))
}

/// One property of each kind CBMC reports: a check of the harness, an end of
/// one copy's run, and a safety check in either copy.
fn every_kind() -> Vec<Property> {
    vec![
        check(1, "shipm.return", Status::Failure),
        prop("shipm_assert_fail.assertion.1", "shipm.assert.new", "shipm_assert_fail", Status::Failure),
        prop("shipm_assert_fail.assertion.2", "shipm.assert.old", "shipm_assert_fail", Status::Failure),
        overflow(),
        prop("f__shipm_old.overflow.1", "arithmetic overflow on signed +", "f__shipm_old", Status::Failure),
    ]
}

fn differs(check: &str, old: &str, new: &str) -> Difference {
    Difference { check: check.into(), old: old.into(), new: new.into(), part: None }
}

const OVERFLOW: &str = "UndefinedBehaviorSanitizer: signed integer overflow (new.c:7)";

#[test]
fn no_failures_is_same_unbounded() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Success), check(2, "shipm.calls", Status::Success)]);
    assert_eq!(decide_with(&cbmc, no_replay).0, Outcome::Same { bounded: false, reason: None });
}

#[test]
fn only_bound_failures_is_same_bounded() {
    let cbmc = result(vec![
        check(1, "shipm.return", Status::Success),
        prop("f.unwind.0", "unwinding assertion loop 0", "f", Status::Failure),
        prop("ext.assertion.1", "shipm.bound.calls", "ext", Status::Failure),
    ]);
    assert_eq!(decide_with(&cbmc, no_replay).0, Outcome::Same { bounded: true, reason: None });
}

#[test]
fn both_return_and_differ_is_changed_whatever_the_property() {
    for p in every_kind() {
        let inputs = p.inputs.clone();
        let outcome = decide_pair(&result(vec![p]), returned("0f000000"), returned("10000000"));
        assert_eq!(
            outcome,
            Outcome::Changed {
                checks: vec!["shipm.return".into()],
                inputs,
                old_return_hex: Some("0f000000".into()),
                new_return_hex: Some("10000000".into()),
                old_crashes: false,
                differences: vec![differs("shipm.return", "0f000000", "10000000")],
            }
        );
    }
}

#[test]
fn old_returns_and_new_crashes_is_new_crash_whatever_the_property() {
    for p in every_kind() {
        let inputs = p.inputs.clone();
        let outcome = decide_pair(&result(vec![p]), returned("00"), crashed(OVERFLOW));
        let differences = vec![differs("shipm.end", "returned", OVERFLOW), differs("shipm.return", "00", "")];
        assert_eq!(outcome, Outcome::NewCrash { inputs, sanitizer: OVERFLOW.into(), differences });
    }
}

#[test]
fn neither_differs_is_not_reproduced_and_names_the_input() {
    for p in every_kind() {
        let want = format!("not reproduced: shipm_in_0 = {}", &p.inputs[0].bytes_hex[..24]);
        let Outcome::Unknown { reason } = decide_pair(&result(vec![p]), returned("00"), returned("00")) else {
            panic!("a proposal that does not replay is unknown")
        };
        assert!(reason.starts_with(&want), "{reason}");
    }
}

#[test]
fn a_reason_names_long_inputs_by_their_start() {
    let input = |name: &str, bytes: usize| InputValue { name: name.into(), bytes_hex: "ab".repeat(bytes) };
    let mut p = check(1, "shipm.return", Status::Failure);
    p.inputs = vec![input("shipm_in_0", 4), input("shipm_init_table", 400)];
    let same = |_: &[InputValue], _: Side| Ok(returned("00"));
    let reason = |p: Property| match decide(&result(vec![p]), &[&same], None) {
        Outcome::Unknown { reason } => reason,
        other => panic!("{other:?}"),
    };
    let start = "ab".repeat(16);
    assert_eq!(reason(p.clone()), format!("not reproduced: shipm_in_0 = abababab, shipm_init_table = {start}..."));
    p.inputs = (0..8).map(|k| input(&format!("shipm_in_{k}"), 1)).collect();
    assert!(reason(p.clone()).ends_with(", shipm_in_5 = ab, 2 more"), "{}", reason(p.clone()));
    p.inputs = Vec::new();
    assert_eq!(reason(p), "not reproduced: the function takes no input");
}

#[test]
fn the_old_version_runs_again_before_a_finding_counts() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let (_, calls) = decide_with(&cbmc, |_, side| Ok(returned(if side == Side::Old { "00" } else { "01" })));
    let sides: Vec<Side> = calls.into_iter().map(|(_, side)| side).collect();
    assert_eq!(sides, [Side::Old, Side::New, Side::Old]);
}

#[test]
fn an_input_is_tried_once() {
    let mut second = check(2, "shipm.calls", Status::Failure);
    let first = check(1, "shipm.return", Status::Failure);
    second.inputs = first.inputs.clone();
    let (outcome, calls) = decide_with(&result(vec![first, second]), |_, _| Ok(returned("00")));
    assert!(is_not_reproduced(&outcome), "{outcome:?}");
    assert_eq!(calls.len(), 2, "one run of each version: {calls:?}");
}

#[test]
fn a_finding_that_is_not_used_costs_no_third_run() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure), check(2, "shipm.calls", Status::Failure)]);
    let (_, calls) = decide_with(&cbmc, |_, side| Ok(returned(if side == Side::Old { "00" } else { "01" })));
    assert_eq!(calls.len(), 5, "three runs for the first, two for one no more serious: {calls:?}");
}

#[test]
fn a_version_that_differs_from_itself_shows_nothing() {
    // Code that reads the clock: every run gives another value.
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let clock = Cell::new(0u8);
    let (outcome, _) = decide_with(&cbmc, |_, _| {
        clock.set(clock.get() + 1);
        Ok(returned(&format!("{:02x}", clock.get())))
    });
    assert!(is_not_reproduced(&outcome), "{outcome:?}");
}

#[test]
fn difference_that_needs_a_stand_in_is_conditional() {
    let failed = check(1, "shipm.return", Status::Failure);
    let want = Outcome::Conditional {
        checks: vec!["shipm.return".into()],
        inputs: failed.inputs.clone(),
        differences: vec![differs("shipm.return", "00", "01")],
    };
    let cbmc = result(vec![failed]);
    assert_eq!(decide_pair(&cbmc, on_an_answer(returned("00")), on_an_answer(returned("01"))), want);
    // A call only one version makes is an answer the difference may rest on.
    let Outcome::Conditional { checks, .. } = decide_pair(&cbmc, returned("00"), on_an_answer(returned("01"))) else {
        panic!("the new version used an answer")
    };
    assert_eq!(checks, ["shipm.return", "shipm.calls"]);
}

#[test]
fn a_doubtful_run_shows_nothing() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let doubtful = ReplayRun { problems: vec!["input shipm_in_0 missing".into()], ..returned("01") };
    let outcome = decide_pair(&cbmc, returned("00"), doubtful);
    assert!(is_not_reproduced(&outcome), "{outcome:?}");
}

#[test]
fn replay_error_is_unknown_with_its_reason() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let (outcome, _) = decide_with(&cbmc, |_, _| Err(anyhow!("gcc is missing")));
    assert_eq!(outcome, Outcome::Unknown { reason: "replay failed: gcc is missing".into() });
}

#[test]
fn crash_in_both_copies_is_both_misbehave() {
    for p in every_kind() {
        let inputs = p.inputs.clone();
        let outcome = decide_pair(&result(vec![p]), crashed("UBSan: old"), crashed(OVERFLOW));
        let differences = vec![differs("shipm.end", "UBSan: old", OVERFLOW)];
        assert_eq!(outcome, Outcome::BothMisbehave { inputs, sanitizer: OVERFLOW.into(), differences, reason: None });
    }
}

#[test]
fn crash_only_in_the_old_copy_is_a_change_that_fixes_it() {
    // The words are the old program's own, whatever CBMC called the
    // property, and without the suffix its functions carry.
    for p in every_kind() {
        let inputs = p.inputs.clone();
        let old = crashed("AddressSanitizer: stack-buffer-overflow in f__shipm_old (old.c:9)");
        assert_eq!(
            decide_pair(&result(vec![p]), old, returned("10000000")),
            Outcome::Changed {
                checks: vec!["AddressSanitizer: stack-buffer-overflow in f (old.c:9)".into()],
                inputs,
                old_return_hex: None,
                new_return_hex: Some("10000000".into()),
                old_crashes: true,
                differences: vec![
                    differs("shipm.end", "AddressSanitizer: stack-buffer-overflow in f (old.c:9)", "returned"),
                    differs("shipm.return", "", "10000000"),
                ],
            }
        );
    }
}

#[test]
fn an_assert_only_one_version_fails() {
    let failed = check(1, "shipm.assert.new", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed]);
    assert_eq!(
        decide_pair(&cbmc, returned("00"), stopped("assert(n > 0)")),
        Outcome::NewCrash {
            inputs: inputs.clone(),
            sanitizer: "assert(n > 0)".into(),
            differences: vec![differs("shipm.end", "returned", "assert(n > 0)"), differs("shipm.return", "00", "")],
        }
    );
    assert_eq!(
        decide_pair(&cbmc, stopped("assert(n > 0)"), returned("00")),
        Outcome::Changed {
            checks: vec!["assert(n > 0)".into()],
            inputs: inputs.clone(),
            old_return_hex: None,
            new_return_hex: Some("00".into()),
            old_crashes: true,
            differences: vec![differs("shipm.end", "assert(n > 0)", "returned"), differs("shipm.return", "", "00")],
        }
    );
    // Both end their run: they end alike.
    let both = decide_pair(&cbmc, stopped("assert(n > 0)"), stopped("assert(n >= 0)"));
    assert!(is_not_reproduced(&both), "{both:?}");
    // An assert is no memory error: a sanitizer's report still counts.
    let worse = decide_pair(&cbmc, stopped("assert(n > 0)"), crashed(OVERFLOW));
    let differences = vec![differs("shipm.end", "assert(n > 0)", OVERFLOW)];
    assert_eq!(worse, Outcome::NewCrash { inputs, sanitizer: OVERFLOW.into(), differences });
    let conditional = decide_pair(&cbmc, returned("00"), on_an_answer(stopped("die()")));
    assert!(matches!(conditional, Outcome::Conditional { .. }), "{conditional:?}");
}

#[test]
fn a_finding_needs_both_versions_to_settle() {
    // A version stopped before it had its full time, or cut short, says
    // nothing about what it would have done.
    let cbmc = result(vec![overflow()]);
    for unsettled in
        [run(End::TimedOut(HANG_AFTER / 2)), run(End::Cut("stopped before the end (exit status: 1)".into()))]
    {
        for other in [crashed(OVERFLOW), on_an_answer(crashed(OVERFLOW)), returned("00"), stopped("die()")] {
            for (old, new) in [(&unsettled, &other), (&other, &unsettled)] {
                let outcome = decide_pair(&cbmc, old.clone(), new.clone());
                assert!(is_not_reproduced(&outcome), "{old:?} {new:?}: {outcome:?}");
            }
        }
    }
}

const HANG: &str = "still running after 10 s";

fn hung() -> ReplayRun {
    run(End::TimedOut(HANG_AFTER))
}

#[test]
fn a_version_that_never_ends_is_a_finding() {
    let cbmc = result(vec![overflow()]);
    let inputs = cbmc.properties[0].inputs.clone();
    let new_crash = |old: &str, returned: &[Difference]| {
        let differences = [&[differs("shipm.end", old, HANG)], returned].concat();
        Outcome::NewCrash { inputs: inputs.clone(), sanitizer: HANG.into(), differences }
    };
    let value = [differs("shipm.return", "00", "")];
    assert_eq!(decide_pair(&cbmc, returned("00"), hung()), new_crash("returned", &value));
    assert_eq!(decide_pair(&cbmc, stopped("exit(1)"), hung()), new_crash("exit(1)", &[]));
    for ended in [returned("00"), stopped("exit(1)")] {
        let fixed = decide_pair(&cbmc, hung(), ended);
        let Outcome::Changed { checks, old_crashes: true, .. } = &fixed else { panic!("{fixed:?}") };
        assert_eq!(checks, &[HANG]);
    }
    // Both may only be slow.
    assert!(is_not_reproduced(&decide_pair(&cbmc, hung(), hung())));
    // Each version's own words, since they are not the same.
    let both = decide_pair(&cbmc, crashed(OVERFLOW), hung());
    let Outcome::BothMisbehave { sanitizer, differences, .. } = both else { panic!() };
    assert_eq!(differences, [differs("shipm.end", OVERFLOW, HANG)]);
    assert_eq!(sanitizer, format!("{OVERFLOW} (old version), {HANG} (new version)"));
    let conditional = decide_pair(&cbmc, returned("00"), on_an_answer(hung()));
    assert!(matches!(conditional, Outcome::Conditional { .. }), "{conditional:?}");
}

/// A bound that `function` passes.
fn passed_bound(function: &str) -> CbmcResult {
    result(vec![prop(&format!("{function}.unwind.0"), "unwinding assertion loop 0", function, Status::Failure)])
}

/// [`past_the_bounds`] with one canned replay, and which sides it ran.
fn past(cbmc: &CbmcResult, old: ReplayRun, new: ReplayRun) -> (Option<Outcome>, Vec<Side>) {
    let ran = RefCell::new(Vec::new());
    let replay = |_: &[InputValue], side: Side| {
        ran.borrow_mut().push(side);
        Ok(if side == Side::Old { old.clone() } else { new.clone() })
    };
    let outcome = past_the_bounds(cbmc, &[&replay], None);
    (outcome, ran.into_inner())
}

#[test]
fn an_input_that_passes_a_bound_is_replayed() {
    let cbmc = passed_bound("f");
    let (hang, _) = past(&cbmc, returned("00"), hung());
    assert!(matches!(&hang, Some(Outcome::NewCrash { sanitizer, .. }) if sanitizer == HANG), "{hang:?}");
    let ends = [differs("shipm.end", "returned", HANG), differs("shipm.return", "00", "")];
    assert_eq!(hang.unwrap().differences(), ends);
    let (changed, _) = past(&cbmc, returned("00"), returned("01"));
    assert!(matches!(changed, Some(Outcome::Changed { old_crashes: false, .. })), "{changed:?}");
    assert_eq!(changed.unwrap().differences(), [differs("shipm.return", "00", "01")]);
    assert_eq!(past(&cbmc, returned("00"), returned("00")).0, None);
    assert_eq!(past(&result(vec![overflow()]), returned("00"), hung()).0, None, "no bound was passed");
}

#[test]
fn a_loop_neither_version_ends_is_waited_for_once() {
    assert_eq!(past(&passed_bound("f"), hung(), hung()), (None, vec![Side::Old]));
    assert_eq!(past(&passed_bound("f__shipm_old"), hung(), hung()), (None, vec![Side::New]));
    // The old version's hang is not run again to see whether it repeats.
    let (fixed, ran) = past(&passed_bound("f__shipm_old"), hung(), returned("00"));
    assert!(matches!(fixed, Some(Outcome::Changed { old_crashes: true, .. })), "{fixed:?}");
    assert_eq!(ran, [Side::New, Side::Old]);
}

#[test]
fn a_replay_past_a_bound_that_shows_nothing_is_no_same() {
    let cbmc = passed_bound("f");
    let unknown = |outcome: Option<Outcome>, words: &str| match outcome {
        Some(Outcome::Unknown { reason }) => assert!(reason.contains(words), "{reason}"),
        other => panic!("{other:?}"),
    };
    let cut = run(End::Cut("memory cap of 4096 MB reached".into()));
    unknown(past(&cbmc, returned("00"), cut.clone()).0, "memory cap");
    unknown(past(&cbmc, returned("00"), run(End::TimedOut(HANG_AFTER / 2))).0, "time cap");
    // CBMC named no input: it never got to the function.
    let missing = ReplayRun { problems: vec!["input shipm_in_0 missing".into()], ..returned("00") };
    unknown(past(&cbmc, missing, returned("00")).0, "input shipm_in_0 missing");
    unknown(past_the_bounds(&cbmc, &[&|_, _| Err(anyhow!("no link"))], None), "no link");
    // A stand-in out of answers is a bound the check states, and what the
    // old version's loops do is no claim about the new one.
    let answers = "bound reached: shipm.bound.calls".to_string();
    let out_of_answers = ReplayRun { problems: vec![answers], ..run(End::Cut("exit status: 3".into())) };
    assert_eq!(past(&cbmc, returned("00"), out_of_answers).0, None);
    assert_eq!(past(&passed_bound("f__shipm_old"), returned("00"), cut).0, None);
}

const DOUBT: &str = "structure s holds pointers, which shipm fills with arbitrary bytes, so a crash is not a finding";

#[test]
fn a_crash_is_not_a_finding_when_an_input_holds_arbitrary_pointers() {
    let doubted = |cbmc: &CbmcResult, answer: &dyn Fn(&str, Side) -> ReplayRun| {
        decide(cbmc, &[&|inputs, side| Ok(answer(&property_of(inputs), side))], Some(DOUBT))
    };
    for p in every_kind() {
        let cbmc = result(vec![p]);
        let one = |_: &str, side| if side == Side::New { crashed(OVERFLOW) } else { returned("00") };
        assert_eq!(doubted(&cbmc, &one), Outcome::Unknown { reason: DOUBT.into() });
        assert_eq!(doubted(&cbmc, &|_, _| crashed(OVERFLOW)), Outcome::Unknown { reason: DOUBT.into() });
    }

    // A difference when both return still counts.
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure), overflow()]);
    let outcome = doubted(&cbmc, &|id, side| match (id, side) {
        ("f.overflow.3", Side::New) => crashed(OVERFLOW),
        (_, Side::New) => returned("01"),
        _ => returned("00"),
    });
    assert!(matches!(outcome, Outcome::Changed { old_crashes: false, .. }), "{outcome:?}");
    // It is looked for first, and then no crash is replayed.
    let outcome = doubted(&cbmc, &|id, side| match (id, side) {
        ("f.overflow.3", _) => panic!("a crash candidate after a finding"),
        (_, Side::New) => returned("01"),
        _ => returned("00"),
    });
    assert!(matches!(outcome, Outcome::Changed { .. }), "{outcome:?}");
}

#[test]
fn timeout_is_unknown_time_cap() {
    let cbmc = CbmcResult { properties: Vec::new(), timed_out: true };
    assert_eq!(decide_with(&cbmc, no_replay).0, Outcome::Unknown { reason: "time cap".into() });
}

#[test]
fn undecided_check_is_never_same() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Unknown)]);
    assert_eq!(decide_with(&cbmc, no_replay).0, Outcome::Unknown { reason: "cbmc left shipm.return undecided".into() });
}

#[test]
fn precedence_new_crash_over_changed() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure), overflow()]);
    let (outcome, _) = decide_with(&cbmc, |id, side| {
        Ok(match (id, side) {
            (_, Side::Old) => returned("00"),
            ("f.overflow.3", _) => crashed(OVERFLOW),
            _ => returned("01"),
        })
    });
    assert!(matches!(outcome, Outcome::NewCrash { .. }), "{outcome:?}");
}

#[test]
fn precedence_changed_over_both_misbehave_over_conditional() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure), overflow()]);
    let with_both = |other: [ReplayRun; 2]| {
        let answer = |id: &str, side| {
            let [old, new] = &other;
            Ok(match (id, side) {
                ("f.overflow.3", _) => crashed(OVERFLOW),
                (_, Side::Old) => old.clone(),
                _ => new.clone(),
            })
        };
        decide_with(&cbmc, answer).0
    };
    assert!(matches!(with_both([returned("00"), returned("01")]), Outcome::Changed { .. }));
    let conditional = [on_an_answer(returned("00")), on_an_answer(returned("01"))];
    assert!(matches!(with_both(conditional), Outcome::BothMisbehave { .. }));
}

#[test]
fn crash_that_needs_a_stand_in_is_conditional() {
    let cbmc = result(vec![overflow()]);
    let crash = "AddressSanitizer: heap-buffer-overflow in f (new.c:9)";
    let outcome = decide_pair(&cbmc, returned("00"), on_an_answer(crashed(crash)));
    let Outcome::Conditional { checks, .. } = &outcome else { panic!("{outcome:?}") };
    assert_eq!(checks, &[crash]);
    // An answer only the version that did not crash used changes nothing.
    let outcome = decide_pair(&cbmc, on_an_answer(returned("00")), crashed(crash));
    assert!(matches!(outcome, Outcome::NewCrash { .. }), "{outcome:?}");
}

/// `return ask() + 1;` written as two statements overflows on the same
/// answer as before. Nothing changed, so it is not "changed if the outside
/// code can answer so".
#[test]
fn crash_in_both_with_a_stand_in_is_no_change() {
    let cbmc = result(vec![overflow()]);
    let outcome = decide_pair(&cbmc, crashed("UBSan: overflow"), on_an_answer(crashed("UBSan: overflow")));
    assert!(matches!(outcome, Outcome::BothMisbehave { .. }), "{outcome:?}");
    let both = decide_pair(&cbmc, on_an_answer(crashed("UBSan: overflow")), on_an_answer(crashed("UBSan: overflow")));
    assert!(matches!(both, Outcome::BothMisbehave { .. }), "{both:?}");
}

/// A difference on a stand-in's answer says more than a failure both
/// versions have on one, whichever the model checker proposes first.
#[test]
fn a_difference_on_an_answer_comes_before_a_crash_in_both_on_one() {
    for crash_first in [true, false] {
        // Proposals are tried in the order of their ids.
        let (crash, differ) =
            if crash_first { ("a.overflow.1", "b.assertion.1") } else { ("b.overflow.1", "a.assertion.1") };
        let cbmc = result(vec![
            prop(crash, "arithmetic overflow on signed + in t + 1", "f", Status::Failure),
            prop(differ, "shipm.return", "shipm_harness", Status::Failure),
        ]);
        let (outcome, _) = decide_with(&cbmc, |id, side| {
            Ok(on_an_answer(match (id == crash, side) {
                (true, _) => crashed(OVERFLOW),
                (false, Side::Old) => returned("00"),
                (false, _) => returned("01"),
            }))
        });
        assert!(matches!(outcome, Outcome::Conditional { .. }), "crash first: {crash_first}: {outcome:?}");
    }
}

/// Old returns 0; new returns 1.
fn differ(side: Side) -> Result<ReplayRun> {
    Ok(returned(if side == Side::Old { "00" } else { "01" }))
}

fn differ_on_an_answer(side: Side) -> Result<ReplayRun> {
    differ(side).map(on_an_answer)
}

#[test]
fn a_difference_the_library_replay_shows_is_changed() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(&cbmc, differ, |_| panic!("the library replay already reproduced it"));
    assert!(matches!(outcome, Outcome::Changed { old_crashes: false, .. }), "{outcome:?}");
}

#[test]
fn a_difference_only_the_stand_ins_show_stays_conditional() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(&cbmc, |_| Ok(returned("00")), differ_on_an_answer);
    assert!(matches!(outcome, Outcome::Conditional { .. }), "{outcome:?}");
}

#[test]
fn one_pair_of_programs_decides_both_sides_of_a_crash() {
    let cbmc = result(vec![overflow()]);
    // The library's programs crash only in the new version; the stand-ins'
    // would crash in both. The library's pair of runs decides.
    let outcome = decide_with_two(
        &cbmc,
        |side| Ok(if side == Side::New { crashed("UBSan: overflow") } else { returned("00") }),
        |_| Ok(on_an_answer(crashed("UBSan: overflow"))),
    );
    assert!(matches!(outcome, Outcome::NewCrash { .. }), "{outcome:?}");
}

#[test]
fn a_library_replay_error_falls_back_to_the_stand_ins() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(&cbmc, |_| Err(anyhow!("timed out")), differ_on_an_answer);
    assert!(matches!(outcome, Outcome::Conditional { .. }), "{outcome:?}");
}

#[test]
fn schedule_doubles_up_to_the_full_bound() {
    assert_eq!(unwind_schedule(17), vec![1, 2, 4, 8, 17]);
    assert_eq!(unwind_schedule(8), vec![1, 2, 4, 8]);
    assert_eq!(unwind_schedule(1), vec![1]);
    assert_eq!(unwind_schedule(0), vec![0]);
}

fn same(bounded: bool) -> Outcome {
    Outcome::Same { bounded, reason: None }
}

fn changed_outcome() -> Outcome {
    Outcome::Changed {
        checks: vec!["shipm.return".into()],
        inputs: vec![],
        old_return_hex: None,
        new_return_hex: None,
        old_crashes: false,
        differences: vec![],
    }
}

/// `deepen` over [1, 2, 4, 8, 17], answering from `answers` in order;
/// also gives the bounds it ran.
fn deepen_with(answers: Vec<Result<Outcome>>) -> (Outcome, Vec<u32>) {
    let mut answers = answers.into_iter();
    let mut ran = Vec::new();
    let outcome = deepen(&unwind_schedule(17), |b| {
        ran.push(b);
        answers.next().expect("deepen ran past the answers")
    });
    (outcome, ran)
}

#[test]
fn a_difference_at_a_small_bound_ends_the_search() {
    let (outcome, ran) = deepen_with(vec![Ok(same(true)), Ok(changed_outcome())]);
    assert_eq!(outcome, changed_outcome());
    assert_eq!(ran, vec![1, 2]);
}

#[test]
fn same_with_no_bound_reached_ends_the_search() {
    let (outcome, ran) = deepen_with(vec![Ok(same(false))]);
    assert_eq!(outcome, same(false));
    assert_eq!(ran, vec![1]);
}

#[test]
fn same_needs_the_full_bound() {
    let (outcome, ran) = deepen_with((0..5).map(|_| Ok(same(true))).collect());
    assert_eq!(outcome, same(true));
    assert_eq!(ran, vec![1, 2, 4, 8, 17]);
}

#[test]
fn a_failure_names_the_largest_bound_that_found_nothing() {
    let (outcome, ran) = deepen_with(vec![Ok(same(true)), Ok(same(true)), Err(anyhow!("cbmc ran out of memory"))]);
    assert_eq!(outcome, Outcome::Unknown { reason: "cbmc ran out of memory; no difference up to unwind 2".into() });
    assert_eq!(ran, vec![1, 2, 4]);
}

#[test]
fn the_time_cap_stops_the_search() {
    let (outcome, ran) = deepen_with(vec![Ok(Outcome::Unknown { reason: "time cap".into() })]);
    assert_eq!(outcome, Outcome::Unknown { reason: "time cap".into() });
    assert_eq!(ran, vec![1]);
}

#[test]
fn an_unconfirmed_difference_looks_deeper() {
    let not_reproduced = || Ok(Outcome::Unknown { reason: "not reproduced".into() });
    let (outcome, ran) = deepen_with(vec![not_reproduced(), Ok(changed_outcome())]);
    assert_eq!(outcome, changed_outcome());
    assert_eq!(ran, vec![1, 2]);
}

#[cfg(target_os = "linux")]
mod common;

/// CBMC, the two replay programs and the rules together, on the spike's
/// programs.
#[cfg(target_os = "linux")]
mod linux {
    use super::common;
    use std::time::Duration;

    use shipm::cbmc;
    use shipm::harness::Bounds;
    use shipm::model::{InputValue, Outcome};
    use shipm::replay::{self, Side};
    use shipm::tools::Toolchain;
    use shipm::verdict::decide;

    fn outcome(variant: u32) -> Outcome {
        let pair = common::spike(variant);
        let tc = Toolchain::detect().unwrap();
        let cap = Duration::from_secs(300);
        assert!(cbmc::link(&tc, &pair.model_dir(), &common::model_files(), &pair.tag, cap).unwrap().is_some());
        let found = cbmc::run(&tc, &pair.model_dir(), &pair.tag, &Bounds::default(), cap).unwrap();
        let programs = pair.programs(&tc);
        let run = |inputs: &[InputValue], side: Side| {
            let bin = programs.get(side, Duration::from_secs(120))?;
            replay::run(&tc, bin, inputs, &pair.tag, Duration::from_secs(60), 4096)
        };
        decide(&found, &[&run], None)
    }

    #[test]
    fn identical_copies_that_both_overflow_misbehave_together() {
        let got = outcome(0);
        let Outcome::BothMisbehave { sanitizer, .. } = &got else { panic!("{got:?}") };
        assert!(sanitizer.contains("signed integer overflow"), "{got:?}");
    }

    #[test]
    fn a_changed_return_is_changed() {
        let got = outcome(1);
        let Outcome::Changed { checks, old_crashes, old_return_hex, new_return_hex, .. } = &got else {
            panic!("{got:?}")
        };
        assert_eq!(checks, &vec!["shipm.return".to_string()]);
        assert!(!old_crashes);
        assert_eq!(old_return_hex.as_deref(), Some("0f000000"), "a == 5 is the only input that differs");
        assert_eq!(new_return_hex.as_deref(), Some("10000000"));
    }

    #[test]
    fn a_write_past_the_buffer_is_a_new_crash() {
        let got = outcome(2);
        let Outcome::NewCrash { sanitizer, .. } = &got else { panic!("{got:?}") };
        assert!(sanitizer.starts_with("AddressSanitizer: stack-buffer-overflow in f "), "{got:?}");
    }
}

#[test]
fn a_result_that_cannot_be_compared_is_named() {
    let unseen = result(vec![check(1, "shipm.unseen.out", Status::Failure)]);
    let (outcome, _) = decide_with(&unseen, |_, _| Ok(returned("00")));
    let reason = "both versions can point out at something outside every buffer, which is not compared";
    assert_eq!(outcome, Outcome::Unknown { reason: reason.into() });
    // A difference on that input, or on another one, is still a finding.
    let (outcome, _) = decide_with(&unseen, |_, side| Ok(returned(if side == Side::Old { "00" } else { "01" })));
    assert!(matches!(outcome, Outcome::Changed { .. }), "{outcome:?}");
}

#[test]
fn an_argument_that_no_replay_tells_apart_is_named() {
    let handed = result(vec![check(1, "shipm.argument.argument 2 of connect", Status::Failure)]);
    let (outcome, _) = decide_with(&handed, |_, _| Ok(returned("00")));
    let reason =
        "argument 2 of connect may lead to something else in the new version, and no replay shows whether it does";
    assert_eq!(outcome, Outcome::Unknown { reason: reason.into() });
    let (outcome, _) = decide_with(&handed, |_, side| Ok(returned(if side == Side::Old { "00" } else { "01" })));
    assert!(matches!(outcome, Outcome::Changed { .. }), "{outcome:?}");
}

#[test]
fn outcome_serialises_tagged() {
    let json = serde_json::to_string(&Outcome::Same { bounded: true, reason: None }).unwrap();
    assert_eq!(json, r#"{"outcome":"same","bounded":true,"reason":null}"#);
    let json = serde_json::to_string(&Outcome::Unknown { reason: "time cap".into() }).unwrap();
    assert_eq!(json, r#"{"outcome":"unknown","reason":"time cap"}"#);
    let json = serde_json::to_string(&Outcome::NewCrash { inputs: vec![], sanitizer: "x".into(), differences: vec![] })
        .unwrap();
    assert!(json.starts_with(r#"{"outcome":"new_crash""#), "{json}");
}

/// Two versions that both end the program are compared by how, and by what
/// outside code saw before.
#[test]
fn two_runs_that_both_ended_are_compared() {
    let cbmc = result(vec![prop("shipm_exit.assertion.1", "shipm.end", "shipm_exit", Status::Failure)]);
    let checks = |old: ReplayRun, new: ReplayRun| match decide_pair(&cbmc, old, new) {
        Outcome::Changed { checks, old_crashes: false, .. } => checks,
        other => panic!("{other:?}"),
    };
    assert_eq!(checks(stopped("exit(1)"), stopped("exit(0)")), ["shipm.end"]);
    let seen =
        |count: &str| ReplayRun { values: vec![("during.exit.count".into(), count.into())], ..stopped("exit(1)") };
    assert_eq!(checks(seen("01000000"), seen("00000000")), ["shipm.during.exit.count"]);
    for (old, new) in [("assert(n > 0)", "assert(n >= 0)"), ("exit(1)", "__builtin_exit(1)")] {
        let same = decide_pair(&cbmc, stopped(old), stopped(new));
        assert!(matches!(same, Outcome::Unknown { .. }), "{same:?}");
    }
    let dropped = decide_pair(&cbmc, on_an_answer(stopped("exit(1)")), stopped("exit(1)"));
    assert!(matches!(&dropped, Outcome::Conditional { checks, .. } if checks == &["shipm.calls"]), "{dropped:?}");
}

/// A global variable is compared call by call, and named the first time it
/// differs.
#[test]
fn what_a_call_could_see_is_a_difference() {
    let cbmc = result(vec![prop("shipm_harness.assertion.1", "shipm.calls", "shipm_harness", Status::Failure)]);
    let run = |seen: [&str; 2]| ReplayRun {
        values: seen.iter().map(|hex| ("during.ext.on".to_string(), hex.to_string())).collect(),
        ..on_an_answer(returned("00"))
    };
    match decide_pair(&cbmc, run(["01", "02"]), run(["01", "03"])) {
        Outcome::Conditional { checks, differences, .. } => {
            assert_eq!(checks, ["shipm.during.ext.on"]);
            assert_eq!((differences[0].old.as_str(), differences[0].new.as_str()), ("02", "03"));
        }
        other => panic!("{other:?}"),
    }
}
