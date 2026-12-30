//! What real runs do to a `same`, with programs that are told what to do.

use std::cell::Cell;
use std::time::Duration;

use anyhow::{anyhow, Result};
use shipm::model::{InputValue, Outcome};
use shipm::reach::INPUTS_RUN;
use shipm::receipt::LIMITS;
use shipm::replay::{Call, End, ReplayRun, Side, HANG_AFTER, LAYOUTS};
use shipm::verdict::{try_out, Tried, Twice, NOT_ALL_RAN, NOT_AS_BUILT, NO_BUILD, NO_REAL_RUN};

fn input(byte: u8) -> Vec<InputValue> {
    vec![InputValue { name: "shipm_in_0".into(), bytes_hex: format!("{byte:02x}") }]
}

fn returns(hex: &str) -> ReplayRun {
    ReplayRun { end: End::Returned, values: vec![("return".into(), hex.into())], calls: vec![], problems: vec![] }
}

fn ends(end: End) -> ReplayRun {
    ReplayRun { end, values: vec![], calls: vec![], problems: vec![] }
}

fn crash() -> ReplayRun {
    ends(End::Crashed("AddressSanitizer: heap-buffer-overflow in f (a.c:3)".into()))
}

type Program<'a> = &'a dyn Fn(&str, Side) -> Result<ReplayRun>;

/// [`try_out`] on the inputs 0 to `count` - 1, with pairs of programs that
/// do the same in the other memory.
fn tried(count: u8, pairs: &[Program], doubt: Option<&str>) -> Tried {
    let inputs: Vec<_> = (0..count).map(input).collect();
    let runs: Vec<_> =
        pairs.iter().map(|program| move |i: &[InputValue], side: Side| program(&i[0].bytes_hex, side)).collect();
    let agains: Vec<_> = runs.iter().map(|run| move |_: usize, i: &[InputValue], side: Side| run(i, side)).collect();
    let pairs: Vec<Twice> = runs.iter().zip(&agains).map(|(run, again)| Twice { run, again, built: run }).collect();
    try_out(&inputs, &pairs, doubt)
}

fn unknown(tried: Tried) -> String {
    match tried {
        Tried::Not(Outcome::Unknown { reason }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_input_is_counted_once() {
    let same: Program = &|hex, _| Ok(returns(hex));
    assert_eq!(tried(5, &[same], None), Tried::Same(5));
    assert_eq!(tried(5, &[same, same], None), Tried::Same(5));
}

/// The number is in the receipt, and two checks of the same commits give the
/// same receipt: on a slow machine there is that number or no `same`.
#[test]
fn the_number_does_not_depend_on_how_fast_the_machine_is() {
    let slow = |what: End| move |hex: &str, _: Side| Ok(if hex == "03" { ends(what.clone()) } else { returns(hex) });
    let fast: Program = &|hex, _| Ok(returns(hex));
    assert_eq!(tried(5, &[fast], None), Tried::Same(5));
    // It had its ten seconds, as every run has, and that says nothing.
    assert_eq!(tried(5, &[&slow(End::TimedOut(HANG_AFTER))], None), Tried::Same(5));
    // It had not, or did not get to the function.
    let not_called = End::Cut("the function was not called within 10s".into());
    for late in [End::TimedOut(Duration::ZERO), End::TimedOut(HANG_AFTER / 2), not_called] {
        let late = slow(late);
        assert_eq!(unknown(tried(5, &[&late], None)), NOT_ALL_RAN);
        assert_eq!(unknown(tried(5, &[&late, fast], None)), NOT_ALL_RAN, "another pair does not make up for it");
        assert_eq!(unknown(tried(5, &[fast, &late], None)), NOT_ALL_RAN);
    }
    // What the runs did show counts all the same.
    let differs: Program = &|hex, side| match (hex, side) {
        ("03", _) => Ok(ends(End::TimedOut(Duration::ZERO))),
        ("04", Side::New) => Ok(returns("ff")),
        _ => Ok(returns(hex)),
    };
    assert!(matches!(tried(5, &[differs], None), Tried::Not(Outcome::Changed { inputs, .. }) if inputs == input(4)));
}

/// A run that could not be started is one that is missing. A pair of programs
/// that could not be built is no pair.
#[test]
fn a_run_that_fails_leaves_no_same() {
    let steady: Program = &|hex, _| Ok(returns(hex));
    let some: Program = &|hex, _| if hex == "00" { Err(anyhow!("no luck")) } else { Ok(returns(hex)) };
    let none: Program = &|_, _| Err(anyhow!("building the replay failed: no luck"));
    assert_eq!(unknown(tried(3, &[some], None)), NOT_ALL_RAN);
    assert_eq!(tried(3, &[none, steady], None), Tried::Same(3));
}

#[test]
fn one_input_that_differs_is_a_finding() {
    let run: Program = &|hex, side| Ok(returns(if hex == "03" && side == Side::New { "ff" } else { hex }));
    let Tried::Not(Outcome::Changed { inputs, old_return_hex, new_return_hex, .. }) = tried(5, &[run], None) else {
        panic!("no finding");
    };
    assert_eq!(inputs, input(3));
    assert_eq!((old_return_hex.as_deref(), new_return_hex.as_deref()), (Some("03"), Some("ff")));
}

#[test]
fn the_most_serious_finding_wins() {
    let run: Program = &|hex, side| match (hex, side) {
        ("01", Side::New) => Ok(returns("ff")),
        ("02", Side::New) => Ok(crash()),
        _ => Ok(returns(hex)),
    };
    assert!(matches!(tried(4, &[run], None), Tried::Not(Outcome::NewCrash { inputs, .. }) if inputs == input(2)));
}

#[test]
fn what_needs_a_stand_ins_answer_is_conditional() {
    let run: Program = &|_, side| {
        let calls = vec![Call { name: "ext".into(), args: vec![] }];
        Ok(ReplayRun { calls, ..returns(if side == Side::Old { "00" } else { "01" }) })
    };
    assert!(matches!(tried(1, &[run], None), Tried::Not(Outcome::Conditional { .. })));
}

/// The new version does something else in every third run of its own.
#[test]
fn a_version_that_does_not_repeat_itself_says_nothing() {
    let runs = Cell::new(0u32);
    let shaky: Program = &|hex, side| {
        runs.set(runs.get() + u32::from(side == Side::New));
        Ok(returns(if side == Side::New && runs.get().is_multiple_of(3) { "ff" } else { hex }))
    };
    let why = "what the programs do is not the same from run to run";
    assert_eq!(unknown(tried(9, &[shaky], None)), format!("{NO_REAL_RUN}: {why}"));
    // Another pair that is steady still counts.
    let steady: Program = &|hex, _| Ok(returns(hex));
    assert_eq!(tried(9, &[shaky, steady], None), Tried::Same(9));
    let both_fail: Program = &|_, _| Ok(crash());
    assert_eq!(unknown(tried(9, &[shaky, both_fail], None)), format!("{NO_REAL_RUN}: {why}"));
}

/// On input 0 the two differ each time after a stand-in's answer. On input 1
/// they differ without one, which would be the more serious finding, but only
/// sometimes: then the first may be luck as well, so it is no finding, and it
/// leaves no `same` either.
#[test]
fn one_shaky_input_takes_back_what_the_pair_found() {
    let runs = Cell::new(0u32);
    let shaky: Program = &|hex, side| {
        runs.set(runs.get() + 1);
        let differs = side == Side::New && (hex == "00" || runs.get().is_multiple_of(3));
        let calls = if hex == "00" { vec![Call { name: "ext".into(), args: vec![] }] } else { vec![] };
        Ok(ReplayRun { calls, ..returns(if differs { "ff" } else { hex }) })
    };
    let steady: Program = &|hex, _| Ok(returns(hex));
    let why = "what the programs do is not the same from run to run";
    assert_eq!(unknown(tried(9, &[shaky], None)), why);
    assert_eq!(unknown(tried(9, &[shaky, steady], None)), why);
    // What a steady pair found before stays.
    let differs: Program = &|_, side| {
        let calls = vec![Call { name: "ext".into(), args: vec![] }];
        Ok(ReplayRun { calls, ..returns(if side == Side::Old { "00" } else { "01" }) })
    };
    assert!(matches!(tried(9, &[differs, shaky], None), Tried::Not(Outcome::Conditional { .. })));
}

/// The two differ in every run and in every layout but one: the difference is
/// one of where something stands.
#[test]
fn a_difference_that_one_other_layout_does_not_show_is_none() {
    let run = |_: &[InputValue], side: Side| Ok(returns(if side == Side::Old { "00" } else { "01" }));
    let again = |layout: usize, _: &[InputValue], side: Side| {
        Ok(returns(if side == Side::Old || layout == LAYOUTS - 1 { "00" } else { "01" }))
    };
    let tried = try_out(&[input(0)], &[Twice { run: &run, again: &again, built: &run }], None);
    assert!(unknown(tried).starts_with(NO_REAL_RUN));
}

#[test]
fn a_difference_that_cannot_be_looked_at_again_leaves_no_same() {
    let run = |i: &[InputValue], side: Side| Ok(returns(if i == input(1) && side == Side::New { "ff" } else { "00" }));
    let again = |_: usize, _: &[InputValue], _: Side| -> Result<ReplayRun> { Err(anyhow!("no luck")) };
    let tried = try_out(&[input(0), input(1)], &[Twice { run: &run, again: &again, built: &run }], None);
    assert_eq!(unknown(tried), "the two real programs differ on one input, and running them again failed");
}

#[test]
fn inputs_on_which_both_fail_or_a_run_is_cut_stand_behind_no_same() {
    let both: Program = &|hex, _| Ok(if hex == "00" { returns(hex) } else { crash() });
    assert_eq!(tried(4, &[both], None), Tried::Same(4));
    let both: Program = &|_, _| Ok(crash());
    let why = "both versions fail a check on an input that the model checker finds no fault with";
    assert_eq!(unknown(tried(4, &[both], None)), format!("{NO_REAL_RUN}: {why}"));
    // Not worded alike, and after an answer of a stand-in.
    let both: Program = &|_, side| {
        let calls = vec![Call { name: "ext".into(), args: vec![] }];
        let kind = if side == Side::Old { "'long int'" } else { "'time_t'" };
        let overflow = format!("UndefinedBehaviorSanitizer: signed integer overflow: 1 + 2 in type {kind} (a.c:3)");
        Ok(ReplayRun { calls, ..ends(End::Crashed(overflow)) })
    };
    assert_eq!(unknown(tried(4, &[both], None)), format!("{NO_REAL_RUN}: {why}"));
    let cut: Program = &|_, _| Ok(ends(End::Cut("memory cap of 4096 MB reached".into())));
    assert_eq!(unknown(tried(4, &[cut], None)), format!("{NO_REAL_RUN}: memory cap of 4096 MB reached"));
    let failed: Program = &|_, _| Err(anyhow!("building the replay failed: no luck"));
    assert_eq!(unknown(tried(4, &[failed], None)), format!("{NO_REAL_RUN}: building the replay failed: no luck"));
    assert_eq!(unknown(tried(0, &[failed], None)), NO_REAL_RUN);
}

/// A sanitizer ends the program where the C library gives a null pointer. Where
/// only one version's run ends so, nothing says what it does next.
#[test]
fn an_allocation_without_room_is_no_finding_and_no_same_on_one_side() {
    for kind in ["allocation-size-too-big in malloc", "out in malloc", "calloc in calloc"] {
        let ends_so = || ends(End::Crashed(format!("AddressSanitizer: {kind}, called from f (a.c:3)")));
        let one: Program = &|hex, side| Ok(if hex == "01" && side == Side::New { ends_so() } else { returns(hex) });
        assert!(unknown(tried(3, &[one], None)).contains("only one of the two real programs' runs"), "{kind}");
        let both: Program = &|hex, _| Ok(if hex == "01" { ends_so() } else { returns(hex) });
        assert_eq!(tried(3, &[both], None), Tried::Same(3), "{kind}");
    }
}

/// Code can cut its own run on the input that tells.
#[test]
fn a_run_cut_in_one_version_alone_leaves_no_same() {
    let gone = ends(End::Cut("stopped before the end (exit status: 0)".into()));
    for cut_side in [Side::Old, Side::New] {
        let run = |hex: &str, side: Side| Ok(if hex == "01" && side == cut_side { gone.clone() } else { returns(hex) });
        let why = unknown(tried(3, &[&run], None));
        assert!(why.ends_with("cut short: stopped before the end (exit status: 0)"), "{why}");
    }
}

#[test]
fn two_ends_are_compared_as_two_returns_are() {
    let stops = |old: &'static str, new: &'static str| {
        move |_: &str, side: Side| Ok(ends(End::Stopped(if side == Side::Old { old } else { new }.into())))
    };
    assert_eq!(tried(2, &[&stops("die()", "die()")], None), Tried::Same(2));
    // An assertion's text is not compared.
    assert_eq!(tried(2, &[&stops("assert(n > 0)", "assert(n >= 1)")], None), Tried::Same(2));
    let two = stops("exit(1)", "exit(0)");
    let Tried::Not(Outcome::Changed { differences, .. }) = tried(2, &[&two], None) else { panic!("no finding") };
    assert_eq!((differences[0].old.as_str(), differences[0].new.as_str()), ("exit(1)", "exit(0)"));
}

/// [`try_out`] on three inputs, where the programs agree on each and those
/// that the project's own flags give do what `built` says.
fn tried_built(built: Program) -> Tried {
    let run = |i: &[InputValue], _: Side| Ok(returns(&i[0].bytes_hex));
    let again = |_: usize, i: &[InputValue], side: Side| run(i, side);
    let built = |i: &[InputValue], side: Side| built(&i[0].bytes_hex, side);
    try_out(&[input(0), input(1), input(2)], &[Twice { run: &run, again: &again, built: &built }], None)
}

/// Code that has no one meaning: it is no finding, and no `same`.
#[test]
fn what_only_the_projects_flags_show_leaves_no_same() {
    let other = |what: ReplayRun| {
        move |hex: &str, side: Side| Ok(if hex == "01" && side == Side::New { what.clone() } else { returns(hex) })
    };
    assert_eq!(unknown(tried_built(&other(returns("ff")))), NOT_AS_BUILT);
    // Nothing reports a crash there: the program is gone.
    let gone = ends(End::Cut("stopped before the end (signal: 11 (SIGSEGV))".into()));
    assert_eq!(unknown(tried_built(&other(gone.clone()))), NOT_AS_BUILT);
    assert_eq!(unknown(tried_built(&other(ends(End::TimedOut(HANG_AFTER))))), NOT_AS_BUILT);
    assert_eq!(unknown(tried_built(&other(ends(End::TimedOut(Duration::ZERO))))), NOT_ALL_RAN);
    // Both versions may give another answer than they do without the flags.
    assert_eq!(tried_built(&|_, _| Ok(returns("ff"))), Tried::Same(3));
    assert_eq!(tried_built(&|hex, _| Ok(if hex == "01" { gone.clone() } else { returns(hex) })), Tried::Same(3));
    let none = unknown(tried_built(&|_, _| Ok(gone.clone())));
    assert!(none.starts_with(NO_REAL_RUN) && none.ends_with("neither program came to its end"), "{none}");
}

#[test]
fn programs_that_the_projects_flags_do_not_give_leave_no_same() {
    let why = unknown(tried_built(&|_, _| Err(anyhow!("building the replay failed: no luck"))));
    assert_eq!(why, format!("{NO_BUILD}: building the replay failed: no luck"));
}

/// The clock is another one in each run there, too.
#[test]
fn what_changes_from_run_to_run_there_says_nothing() {
    let runs = Cell::new(0u32);
    let shaky: Program = &|_, _| {
        runs.set(runs.get() + 1);
        Ok(returns(&format!("{:02x}", runs.get())))
    };
    let why = "what the programs do is not the same from run to run";
    assert_eq!(unknown(tried_built(shaky)), format!("{NO_REAL_RUN}: {why}"));
}

/// A crash through a pointer that shipm made up is no finding, and no `same`.
#[test]
fn a_doubted_crash_leaves_no_same() {
    let run: Program = &|hex, side| Ok(if hex == "01" && side == Side::New { crash() } else { returns(hex) });
    assert_eq!(unknown(tried(3, &[run], Some("made up"))), "made up");
}

#[test]
fn the_limits_name_the_most_inputs_that_run() {
    assert!(LIMITS.iter().any(|limit| limit.contains(&format!("on at most {INPUTS_RUN} inputs"))));
}
