use std::cell::RefCell;

use anyhow::{anyhow, Result};
use shipm::cbmc::{CbmcResult, Property, Status};
use shipm::model::{InputValue, Outcome};
use shipm::replay::{ReplayRun, Side};
use shipm::verdict::{decide, deepen, unwind_schedule};

fn prop(id: &str, description: &str, function: &str, status: Status) -> Property {
    let inputs = if status == Status::Failure {
        vec![InputValue { name: "shipm_in_0".into(), bytes_hex: format!("{:08x}", id.len()) }]
    } else {
        Vec::new()
    };
    Property { id: id.into(), description: description.into(), function: function.into(), status, inputs }
}

fn check(n: u32, description: &str, status: Status) -> Property {
    prop(&format!("shipm_harness.assertion.{n}"), description, "shipm_harness", status)
}

fn result(properties: Vec<Property>) -> CbmcResult {
    CbmcResult { properties, timed_out: false }
}

fn clean(failed: &[&str]) -> ReplayRun {
    ReplayRun {
        failed_checks: failed.iter().map(|s| s.to_string()).collect(),
        finished: true,
        old_return_hex: Some("0f000000".into()),
        new_return_hex: Some("10000000".into()),
        ..ReplayRun::default()
    }
}

fn crashed(sanitizer: &str) -> ReplayRun {
    ReplayRun { sanitizer_error: Some(sanitizer.into()), ..ReplayRun::default() }
}

/// Decides with canned replays: `answer` gets the property's id and the side.
fn decide_with(cbmc: &CbmcResult, answer: impl Fn(&str, Side) -> Result<ReplayRun>) -> (Outcome, Vec<(String, Side)>) {
    let calls = RefCell::new(Vec::new());
    let replay = |p: &Property, side: Side| {
        calls.borrow_mut().push((p.id.clone(), side));
        answer(&p.id, side)
    };
    let outcome = decide(cbmc, &[&replay], None);
    (outcome, calls.into_inner())
}

/// Decides with two replays: first `library` (the real C library in place
/// of stand-ins), then `stand_ins`.
fn decide_with_two(
    cbmc: &CbmcResult,
    library: impl Fn(&str, Side) -> Result<ReplayRun>,
    stand_ins: impl Fn(&str, Side) -> Result<ReplayRun>,
) -> Outcome {
    let first = |p: &Property, side: Side| library(&p.id, side);
    let second = |p: &Property, side: Side| stand_ins(&p.id, side);
    decide(cbmc, &[&first, &second], None)
}

fn no_replay(_: &str, _: Side) -> Result<ReplayRun> {
    panic!("nothing to replay")
}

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
fn reproduced_difference_is_changed() {
    let failed = check(1, "shipm.return", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed, check(2, "shipm.calls", Status::Success)]);
    let (outcome, calls) = decide_with(&cbmc, |_, _| Ok(clean(&["shipm.return"])));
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
    assert_eq!(calls, vec![("shipm_harness.assertion.1".to_string(), Side::Both)]);
}

#[test]
fn difference_that_needs_a_stand_in_is_conditional() {
    let failed = check(1, "shipm.return", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed]);
    let (outcome, _) = decide_with(&cbmc, |_, _| Ok(ReplayRun { stub_used: true, ..clean(&["shipm.return"]) }));
    assert_eq!(outcome, Outcome::Conditional { checks: vec!["shipm.return".into()], inputs });
}

#[test]
fn unreproduced_difference_is_unknown() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    assert_eq!(decide_with(&cbmc, |_, _| Ok(clean(&[]))).0, Outcome::Unknown { reason: "not reproduced".into() });
    // A replay that reports the check but had to guess an input proves nothing.
    let doubtful =
        |_: &str, _| Ok(ReplayRun { problems: vec!["input shipm_in_0 missing".into()], ..clean(&["shipm.return"]) });
    assert_eq!(decide_with(&cbmc, doubtful).0, Outcome::Unknown { reason: "not reproduced".into() });
}

#[test]
fn replay_error_is_unknown_with_its_reason() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let (outcome, _) = decide_with(&cbmc, |_, _| Err(anyhow!("gcc is missing")));
    assert_eq!(outcome, Outcome::Unknown { reason: "replay failed: gcc is missing".into() });
}

const OVERFLOW: &str = "UndefinedBehaviorSanitizer: signed integer overflow (new.c:7)";

#[test]
fn crash_only_in_the_new_copy_is_new_crash() {
    let failed =
        prop("f.pointer_dereference.5", "dereference failure: pointer outside object bounds", "f", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed]);
    let (outcome, calls) = decide_with(&cbmc, |_, side| {
        Ok(if side == Side::New {
            crashed("AddressSanitizer: stack-buffer-overflow in f (new.c:9)")
        } else {
            clean(&[])
        })
    });
    assert_eq!(
        outcome,
        Outcome::NewCrash { inputs, sanitizer: "AddressSanitizer: stack-buffer-overflow in f (new.c:9)".into() }
    );
    let sides: Vec<Side> = calls.into_iter().map(|(_, side)| side).collect();
    assert_eq!(sides, vec![Side::Old, Side::New]);
}

#[test]
fn crash_in_both_copies_is_both_misbehave() {
    let failed = prop("f.overflow.3", "arithmetic overflow on signed + in g + a", "f", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed]);
    let (outcome, _) = decide_with(&cbmc, |_, _| Ok(crashed(OVERFLOW)));
    assert_eq!(outcome, Outcome::BothMisbehave { inputs, sanitizer: OVERFLOW.into() });
}

#[test]
fn crash_only_in_the_old_copy_is_a_change_that_fixes_it() {
    let failed = prop(
        "f__shipm_old.overflow.1",
        "arithmetic overflow on signed + in g__shipm_old + a",
        "f__shipm_old",
        Status::Failure,
    );
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed]);
    let (outcome, _) = decide_with(&cbmc, |_, side| Ok(if side == Side::Old { crashed(OVERFLOW) } else { clean(&[]) }));
    assert_eq!(
        outcome,
        Outcome::Changed {
            checks: vec!["arithmetic overflow on signed + in g + a".into()],
            inputs,
            old_return_hex: None,
            new_return_hex: Some("10000000".into()),
            old_crashes: true,
        }
    );
}

/// A replay stopped at its time cap: it never finished, and no sanitizer
/// stopped it.
fn hung() -> ReplayRun {
    ReplayRun { timed_out: true, ..ReplayRun::default() }
}

#[test]
fn a_new_crash_needs_the_old_copy_to_finish() {
    let cbmc = result(vec![prop("f.overflow.3", "arithmetic overflow", "f", Status::Failure)]);
    let not_reproduced = Outcome::Unknown { reason: "not reproduced".into() };
    let (outcome, _) = decide_with(&cbmc, |_, side| Ok(if side == Side::New { crashed(OVERFLOW) } else { hung() }));
    assert_eq!(outcome, not_reproduced);
    // An old copy that stopped short (abort, exit) did not finish either.
    let (outcome, _) =
        decide_with(&cbmc, |_, side| Ok(if side == Side::New { crashed(OVERFLOW) } else { ReplayRun::default() }));
    assert_eq!(outcome, not_reproduced);
    // The same holds when the crash needs a stand-in's answer.
    let (outcome, _) = decide_with(&cbmc, |_, side| {
        Ok(if side == Side::New { ReplayRun { stub_used: true, ..crashed(OVERFLOW) } } else { hung() })
    });
    assert_eq!(outcome, not_reproduced);
}

#[test]
fn a_fix_needs_the_new_copy_to_finish() {
    let cbmc = result(vec![prop("f__shipm_old.overflow.1", "arithmetic overflow", "f__shipm_old", Status::Failure)]);
    let (outcome, _) = decide_with(&cbmc, |_, side| Ok(if side == Side::Old { crashed(OVERFLOW) } else { hung() }));
    assert_eq!(outcome, Outcome::Unknown { reason: "not reproduced".into() });
}

const DOUBT: &str = "structure s holds pointers, which shipm fills with arbitrary bytes, so a crash is not a finding";

#[test]
fn a_crash_is_not_a_finding_when_an_input_holds_arbitrary_pointers() {
    let deref = || prop("f.pointer_dereference.1", "dereference failure: pointer invalid", "f", Status::Failure);
    let cbmc = result(vec![deref()]);
    let never = |_: &Property, _: Side| -> Result<ReplayRun> { panic!("a crash candidate is not replayed") };
    assert_eq!(decide(&cbmc, &[&never], Some(DOUBT)), Outcome::Unknown { reason: DOUBT.into() });

    // A difference both copies show on a clean run still counts.
    let failed = check(1, "shipm.return", Status::Failure);
    let inputs = failed.inputs.clone();
    let cbmc = result(vec![failed, deref()]);
    let clean_return = |_: &Property, _: Side| -> Result<ReplayRun> { Ok(clean(&["shipm.return"])) };
    assert_eq!(
        decide(&cbmc, &[&clean_return], Some(DOUBT)),
        Outcome::Changed {
            checks: vec!["shipm.return".into()],
            inputs,
            old_return_hex: Some("0f000000".into()),
            new_return_hex: Some("10000000".into()),
            old_crashes: false,
        }
    );
}

#[test]
fn crash_that_does_not_replay_is_dropped() {
    let cbmc = result(vec![prop("f.overflow.3", "arithmetic overflow", "f", Status::Failure)]);
    assert_eq!(decide_with(&cbmc, |_, _| Ok(clean(&[]))).0, Outcome::Unknown { reason: "not reproduced".into() });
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
    let cbmc = result(vec![
        check(1, "shipm.return", Status::Failure),
        prop("f.pointer_dereference.5", "dereference failure", "f", Status::Failure),
    ]);
    let (outcome, _) = decide_with(&cbmc, |id, side| {
        Ok(match (id, side) {
            ("shipm_harness.assertion.1", _) => clean(&["shipm.return"]),
            (_, Side::New) => crashed("AddressSanitizer: stack-buffer-overflow in f (new.c:9)"),
            _ => clean(&[]),
        })
    });
    assert!(matches!(outcome, Outcome::NewCrash { .. }), "{outcome:?}");
}

#[test]
fn precedence_changed_over_both_misbehave_over_conditional() {
    let cbmc = result(vec![
        check(1, "shipm.return", Status::Failure),
        prop("f.overflow.3", "arithmetic overflow", "f", Status::Failure),
    ]);
    let changed_and_both =
        |id: &str, _| Ok(if id == "f.overflow.3" { crashed(OVERFLOW) } else { clean(&["shipm.return"]) });
    assert!(matches!(decide_with(&cbmc, changed_and_both).0, Outcome::Changed { .. }));
    let conditional_and_both = |id: &str, _| {
        Ok(if id == "f.overflow.3" {
            crashed(OVERFLOW)
        } else {
            ReplayRun { stub_used: true, ..clean(&["shipm.return"]) }
        })
    };
    assert!(matches!(decide_with(&cbmc, conditional_and_both).0, Outcome::BothMisbehave { .. }));
}

#[test]
fn crash_that_needs_a_stand_in_is_conditional() {
    let cbmc = result(vec![prop("f.pointer_dereference.1", "dereference failure", "f", Status::Failure)]);
    let (outcome, _) = decide_with(&cbmc, |_, side| {
        Ok(match side {
            Side::New => {
                ReplayRun { stub_used: true, ..crashed("AddressSanitizer: heap-buffer-overflow in f (new.c:9)") }
            }
            _ => clean(&[]),
        })
    });
    let Outcome::Conditional { checks, .. } = &outcome else { panic!("{outcome:?}") };
    assert_eq!(checks, &vec!["AddressSanitizer: heap-buffer-overflow in f (new.c:9)".to_string()]);
}

#[test]
fn crash_in_both_with_a_stand_in_is_conditional() {
    let cbmc = result(vec![prop("f.overflow.1", "arithmetic overflow", "f", Status::Failure)]);
    let (outcome, _) = decide_with(&cbmc, |_, _| Ok(ReplayRun { stub_used: true, ..crashed("UBSan: overflow") }));
    assert!(matches!(outcome, Outcome::Conditional { .. }), "{outcome:?}");
}

#[test]
fn a_difference_the_library_replay_shows_is_changed() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(
        &cbmc,
        |_, _| Ok(clean(&["shipm.return"])),
        |_, _| panic!("the library replay already reproduced it"),
    );
    assert!(matches!(outcome, Outcome::Changed { old_crashes: false, .. }), "{outcome:?}");
}

#[test]
fn a_difference_only_the_stand_ins_show_stays_conditional() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(
        &cbmc,
        |_, _| Ok(clean(&[])),
        |_, _| Ok(ReplayRun { stub_used: true, ..clean(&["shipm.return"]) }),
    );
    assert!(matches!(outcome, Outcome::Conditional { .. }), "{outcome:?}");
}

#[test]
fn one_replay_decides_both_sides_of_a_crash() {
    let cbmc = result(vec![prop("f.overflow.1", "arithmetic overflow", "f", Status::Failure)]);
    // The library replay crashes only the new copy; the stand-ins would crash
    // both. The library's pair of runs decides.
    let outcome = decide_with_two(
        &cbmc,
        |_, side| Ok(if side == Side::New { crashed("UBSan: overflow") } else { clean(&[]) }),
        |_, _| Ok(ReplayRun { stub_used: true, ..crashed("UBSan: overflow") }),
    );
    assert!(matches!(outcome, Outcome::NewCrash { .. }), "{outcome:?}");
}

#[test]
fn a_library_replay_error_falls_back_to_the_stand_ins() {
    let cbmc = result(vec![check(1, "shipm.return", Status::Failure)]);
    let outcome = decide_with_two(
        &cbmc,
        |_, _| Err(anyhow!("timed out")),
        |_, _| Ok(ReplayRun { stub_used: true, ..clean(&["shipm.return"]) }),
    );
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

/// CBMC, the sanitizer replay and the rules together, on the spike's programs.
#[cfg(target_os = "linux")]
mod linux {
    use super::common;
    use std::time::Duration;

    use shipm::cbmc;
    use shipm::harness::Bounds;
    use shipm::model::Outcome;
    use shipm::replay;
    use shipm::tools::Toolchain;
    use shipm::verdict::decide;

    fn outcome(variant: u32) -> Outcome {
        let dir = common::spike_dir(variant);
        let tc = Toolchain::detect().unwrap();
        let files = common::spike_files();
        let found = cbmc::run(&tc, dir.path(), &files, &Bounds::default(), Duration::from_secs(300)).unwrap();
        let bin = replay::build(&tc, dir.path(), &files, Duration::from_secs(120)).unwrap();
        decide(&found, &[&|p, side| replay::run(&tc, &bin, &p.inputs, side, Duration::from_secs(60), 4096)], None)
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
