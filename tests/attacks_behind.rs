//! What a crash both versions share would hide: the parts that the folders
//! `tests/attacks/*_behind_*` do not show. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use serde_json::Value;
use shipm::audit::{self, Known};
use shipm::behind::{self, Behind};
use shipm::cbmc::{self, Status};
use shipm::harness::{self, Bounds};
use shipm::model::{InputValue, Outcome};
use shipm::names::OLD_SUFFIX;
use shipm::numbers::Numbers;
use shipm::reach::Questions;
use shipm::replay::{self, Side};
use shipm::tools::Toolchain;

/// `shipm check --fail-on-change` on the attack folder `name`, and the
/// outcome of its one function.
fn check(name: &str) -> (Output, Value) {
    let work = common::pair_repo(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks").join(name));
    let out = common::check_pair(work.path(), &["--cflags", "-std=c11", "--fail-on-change"]);
    let outcome = common::receipt_of(work.path()).expect("a receipt")["functions"][0]["outcome"].clone();
    (out, outcome)
}

#[test]
fn a_change_behind_a_shared_overflow_fails_the_check_with_a_clean_input() {
    let (out, outcome) = check("change_behind_an_overflow");
    assert_eq!(out.status.code(), Some(3), "{outcome:#}");
    assert_eq!(outcome["outcome"], "changed");
    assert_eq!(outcome["old_crashes"], false);
    let gain = outcome["inputs"].as_array().unwrap().iter().find(|i| i["name"] == "shipm_in_0").unwrap();
    let bytes = hex::decode(gain["bytes_hex"].as_str().unwrap()).unwrap();
    let gain = i32::from_le_bytes(bytes.try_into().unwrap());
    assert!(gain.checked_mul(3).is_some(), "{gain} overflows in both versions");
}

#[test]
fn a_shared_overflow_alone_does_not_fail_the_check() {
    let (out, outcome) = check("guard_shared_overflow");
    assert_eq!(out.status.code(), Some(0), "{outcome:#}");
    assert_eq!(outcome["outcome"], "both_misbehave");
    assert_eq!(outcome["reason"], behind::NOTHING_ELSE);
}

/// What the audit of a pair with no outside code knows.
fn known(pair: &common::Pair) -> Known {
    Known {
        tag: pair.tag.clone(),
        target: "f".into(),
        stand_ins: BTreeSet::new(),
        harness_calls: harness::LIBRARY_CALLS.iter().map(|n| n.to_string()).collect(),
        harness_names: BTreeSet::new(),
        old_assumes: false,
        old_pure: BTreeSet::new(),
        new_pure: BTreeSet::new(),
        without_pointers: BTreeSet::new(),
    }
}

/// A loop that overflows for a large `a` in both versions, and returns
/// `result` in its third round.
fn looping(result: u32) -> String {
    format!(
        "int NAME(int a, int n)\n{{\n  int i, s = a * 3;\n  for (i = 0; i < n; i++)\n    if (i == 2)\n      \
         return {result};\n  return s;\n}}\n"
    )
}

/// What [`Behind`] makes of a pair that is `both_misbehave` so far.
fn look(pair: &common::Pair, known: &Known, old_model: &str, left: &dyn Fn() -> Duration) -> Outcome {
    let tc = Toolchain::detect().unwrap();
    let programs = pair.programs(&tc);
    let run = |inputs: &[InputValue], side: Side| {
        let bin = programs.get(side, Duration::from_secs(120))?;
        replay::run(&tc, bin, inputs, &pair.tag, replay::HANG_AFTER, 4096)
    };
    let behind = Behind {
        tc: &tc,
        dir: &pair.model_dir(),
        known,
        old_model,
        models: vec![std::fs::read_to_string(pair.model_dir().join("new.i")).unwrap()],
        ends: None,
        asks: (String::new(), &Questions::none("")),
        has_constructors: false,
        bounds: Bounds { unwind: 1, ..Bounds::default() },
        full_unwind: 17,
        replays: &[&run],
        numbers: &Numbers::default(),
        left,
    };
    let both = Outcome::BothMisbehave { inputs: vec![], sanitizer: "x".into(), differences: vec![], reason: None };
    behind.look(both).0
}

fn old_model(pair: &common::Pair) -> String {
    std::fs::read_to_string(pair.model_dir().join("old.i")).unwrap()
}

/// The reason of an outcome that stayed `both_misbehave`.
fn stands(outcome: Outcome) -> String {
    match outcome {
        Outcome::BothMisbehave { sanitizer, reason: Some(reason), .. } if sanitizer == "x" => reason,
        other => panic!("{other:?}"),
    }
}

const ENOUGH: &dyn Fn() -> Duration = &|| Duration::from_secs(120);

#[test]
fn out_of_time_leaves_the_first_answer_and_says_so() {
    let pair = common::pair_of(&looping(1), &looping(1), &[]);
    let stopped_after = |looks: u32| {
        let looked = Cell::new(0);
        let left = || {
            looked.set(looked.get() + 1);
            Duration::from_secs(if looked.get() > looks { 0 } else { 120 })
        };
        stands(look(&pair, &known(&pair), &old_model(&pair), &left))
    };
    assert_eq!(stopped_after(0), behind::OUT_OF_TIME);
    // One look for the old version's checks, one for the link, and two for
    // each bound.
    assert_eq!(stopped_after(6), format!("{}; no difference up to unwind 2", behind::OUT_OF_TIME));
}

#[test]
fn a_program_the_audit_refuses_is_asked_nothing() {
    let pair = common::pair_of(&looping(4), &looping(1), &[]);
    let passed = look(&pair, &known(&pair), &old_model(&pair), ENOUGH);
    assert!(matches!(passed, Outcome::Changed { .. }), "{passed:?}");
    // The same pair, where the audit takes the harness's call for a
    // redirected one.
    let known = Known { target: "g".into(), ..known(&pair) };
    let reason = stands(look(&pair, &known, &old_model(&pair), ENOUGH));
    let refusal = "the code redirects a call the harness makes to f, so the comparison cannot be trusted";
    assert_eq!(reason, format!("{}{refusal}", behind::UNSETTLED));
}

#[test]
fn a_tools_words_in_the_reason_hold_no_tag() {
    let pair = common::pair_of(&looping(1), &looping(1), &[]);
    let broken = old_model(&pair).replace("return s;", &pair.tag.apply("return shipm_missing;"));
    let reason = stands(look(&pair, &known(&pair), &broken, ENOUGH));
    assert!(reason.starts_with(&format!("{}goto-cc failed: ", behind::UNSETTLED)), "{reason}");
    assert!(reason.contains("shipm_missing"), "{reason}");
}

#[test]
fn the_old_version_keeps_no_check_of_its_own() {
    // One of each kind of check, and the library functions with checks.
    let source = "\
#include <stdlib.h>
#include <string.h>
int NAME(int x, int y, double d, char *p, const char *q)
{
  char a[4], b[4];
  int table[3] = {0};
  int s = 1 << x;
  s = s / y + s % y + table[x] + p[x] + (int)d;
  s = -s;
  memcpy(a, q, x & 7);
  memmove(b, q, x & 7);
  memset(a, 0, x & 7);
  strcpy(b, q);
  s ^= abs(y);
  return s + a[0] + b[0];
}
";
    let pair = common::pair_of(source, source, &[]);
    let dir = pair.model_dir();
    let old = std::fs::read_to_string(dir.join("old.i")).unwrap();
    let (assumed, library) = behind::assuming(&old, "f", &pair.tag).unwrap();
    std::fs::write(dir.join("assumed.i"), assumed).unwrap();
    std::fs::write(dir.join("library.i"), library).unwrap();
    let tc = Toolchain::detect().unwrap();
    let cap = Duration::from_secs(120);
    let bounds = Bounds { unwind: 2, ..Bounds::default() };
    let failing = |files: &[&str]| -> Vec<String> {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let program = cbmc::link(&tc, &dir, &files, &pair.tag, cap).unwrap().unwrap();
        let known = known(&pair);
        // The audit takes the old version's assumptions only where it is
        // told that the check made them.
        let refusal = audit::objection(&program, &known);
        if files.len() == 2 {
            assert_eq!(refusal, None);
        } else {
            assert!(refusal.is_some());
            assert_eq!(audit::objection(&program, &behind::with_assumptions(&known)), None);
        }
        let found = cbmc::run(&tc, &dir, &pair.tag, &bounds, cap).unwrap();
        assert!(!found.timed_out);
        let of_old = |p: &cbmc::Property| p.function.ends_with(OLD_SUFFIX) || p.function.starts_with(behind::ASSUMING);
        found.properties.into_iter().filter(|p| of_old(p) && p.status != Status::Success).map(|p| p.id).collect()
    };

    let plain = failing(&["new.i", "old.i"]);
    for kind in ["undefined-shift", "division-by-zero", "overflow", "array_bounds", "pointer", "precondition"] {
        assert!(plain.iter().any(|id| id.contains(kind)), "no {kind} among {plain:?}");
    }
    let (unit, out) = (Path::new("assumed.i"), Path::new("assumed.goto"));
    assert!(cbmc::assume_checks(&tc, &dir, unit, out, &pair.tag, cap).unwrap());
    assert_eq!(failing(&["new.i", "assumed.goto", "library.i"]), Vec::<String>::new());
}
