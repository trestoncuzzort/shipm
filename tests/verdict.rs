use std::cell::{Cell, RefCell};

use anyhow::{anyhow, Result};
use shipm::cbmc::{CbmcResult, Property, Status};
use shipm::model::{InputValue, Outcome};
use shipm::replay::{Call, End, ReplayRun, Side};
use shipm::verdict::{decide, deepen, unwind_schedule};

/// A property, and for a failed one an input that names it: the property's
/// id as hex, so that a canned replay can tell which input it was given.
fn prop(id: &str, description: &str, function: &str, status: Status) -> Property {
    let inputs = if status == Status::Failure {
        vec![InputValue { name: "shipm_in_0".into(), bytes_hex: hex::encode(id) }]
    } else {
        Vec::new()
    };
    Property { id: id.into(), description: description.into(), function: function.into(), status, inputs }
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
            }
        );
    }
}

#[test]
fn old_returns_and_new_crashes_is_new_crash_whatever_the_property() {
    for p in every_kind() {
        let inputs = p.inputs.clone();
        let outcome = decide_pair(&result(vec![p]), returned("00"), crashed(OVERFLOW));
        assert_eq!(outcome, Outcome::NewCrash { inputs, sanitizer: OVERFLOW.into() });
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
    let want = Outcome::Conditional { checks: vec!["shipm.return".into()], inputs: failed.inputs.clone() };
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
        assert_eq!(outcome, Outcome::BothMisbehave { inputs, sanitizer: OVERFLOW.into() });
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
        Outcome::NewCrash { inputs: inputs.clone(), sanitizer: "assert(n > 0)".into() }
    );
    assert_eq!(
        decide_pair(&cbmc, stopped("assert(n > 0)"), returned("00")),
        Outcome::Changed {
            checks: vec!["assert(n > 0)".into()],
            inputs: inputs.clone(),
            old_return_hex: None,
            new_return_hex: Some("00".into()),
            old_crashes: true,
        }
    );
    // Both end their run: they end alike.
    let both = decide_pair(&cbmc, stopped("assert(n > 0)"), stopped("assert(n >= 0)"));
    assert!(is_not_reproduced(&both), "{both:?}");
    // An assert is no memory error: a sanitizer's report still counts.
    let worse = decide_pair(&cbmc, stopped("assert(n > 0)"), crashed(OVERFLOW));
    assert_eq!(worse, Outcome::NewCrash { inputs, sanitizer: OVERFLOW.into() });
    let conditional = decide_pair(&cbmc, returned("00"), on_an_answer(stopped("die()")));
    assert!(matches!(conditional, Outcome::Conditional { .. }), "{conditional:?}");
}

#[test]
fn a_finding_needs_both_versions_to_settle() {
    // A version stopped at its time cap, or cut short (abort, exit), says
    // nothing about what it would have done.
    let cbmc = result(vec![overflow()]);
    for unsettled in [run(End::TimedOut), run(End::Cut("stopped before the end (exit status: 1)".into()))] {
        for other in [crashed(OVERFLOW), on_an_answer(crashed(OVERFLOW)), returned("00"), stopped("die()")] {
            for (old, new) in [(&unsettled, &other), (&other, &unsettled)] {
                let outcome = decide_pair(&cbmc, old.clone(), new.clone());
                assert!(is_not_reproduced(&outcome), "{old:?} {new:?}: {outcome:?}");
            }
        }
    }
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

#[test]
fn crash_in_both_with_a_stand_in_is_conditional() {
    let cbmc = result(vec![overflow()]);
    let outcome = decide_pair(&cbmc, crashed("UBSan: overflow"), on_an_answer(crashed("UBSan: overflow")));
    assert!(matches!(outcome, Outcome::Conditional { .. }), "{outcome:?}");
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
        let files = common::model_files();
        let found = cbmc::run(&tc, &pair.model_dir(), &files, &Bounds::default(), Duration::from_secs(300)).unwrap();
        let programs = pair.programs(&tc);
        let run = |inputs: &[InputValue], side: Side| {
            replay::run(&tc, programs.get(side, Duration::from_secs(120))?, inputs, Duration::from_secs(60), 4096)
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
fn outcome_serialises_tagged() {
    let json = serde_json::to_string(&Outcome::Same { bounded: true, reason: None }).unwrap();
    assert_eq!(json, r#"{"outcome":"same","bounded":true,"reason":null}"#);
    let json = serde_json::to_string(&Outcome::Unknown { reason: "time cap".into() }).unwrap();
    assert_eq!(json, r#"{"outcome":"unknown","reason":"time cap"}"#);
    let json = serde_json::to_string(&Outcome::NewCrash { inputs: vec![], sanitizer: "x".into() }).unwrap();
    assert!(json.starts_with(r#"{"outcome":"new_crash""#), "{json}");
}
