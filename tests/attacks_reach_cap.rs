//! A check that gets no answer to the question what it reached: the time cap
//! comes during that run, or the run fails. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// A `PATH` whose `cbmc` is the real one for every run but the one that asks
/// what the search reached, the only run given `--no-unwinding-assertions`:
/// there it does `instead`.
fn path_with(dir: &Path, instead: &str) -> OsString {
    let path = env::var_os("PATH").unwrap();
    let real = env::split_paths(&path).map(|dir| dir.join("cbmc")).find(|tool| tool.is_file()).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = --no-unwinding-assertions ]; then {instead}; fi\ndone\n\
         exec {} \"$@\"\n",
        real.display()
    );
    let tool = dir.join("cbmc");
    fs::write(&tool, script).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    env::join_paths([dir.to_path_buf()].into_iter().chain(env::split_paths(&path))).unwrap()
}

/// The outcome and the reason of a pair that is the same, where `cbmc` does
/// `instead` in place of the reach run.
fn with_reach_run(instead: &str, cap: &str) -> (String, String) {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), "unsigned f(unsigned a)\n{\n  return a + a;\n}\n").unwrap();
    fs::write(case.path().join("new.c"), "unsigned f(unsigned a)\n{\n  return 2 * a;\n}\n").unwrap();
    let work = common::pair_repo(case.path());
    // Outside /tmp, which the sandbox covers with a folder of its own.
    let tools = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let out = Command::new(common::SHIPM)
        .args(["check", "HEAD~1..HEAD", "--cflags=-std=c11", "--time-cap", cap, "--repo"])
        .arg(work.path().join("repo"))
        .arg("--out")
        .arg(work.path().join("out"))
        .env("PATH", path_with(tools.path(), instead))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(work.path()).unwrap();
    let outcome = &receipt["functions"][0]["outcome"];
    let text = |key: &str| outcome[key].as_str().unwrap_or_default().to_string();
    (text("outcome"), text("reason"))
}

/// The control for the two tests below: with a reach run that answers, the
/// pair is `same`, so the stand-in tool changes nothing else.
#[test]
fn the_pair_is_same_when_the_reach_run_answers() {
    assert_eq!(with_reach_run(":", "300").0, "same");
}

/// The search finds no difference, and the run that asks whether any input
/// was compared fails. The search cannot tell "no difference" from "nothing
/// was compared", so its `same` must not stand.
#[test]
fn a_reach_run_that_fails_leaves_no_same() {
    let (outcome, reason) = with_reach_run("exit 1", "300");
    assert_eq!(outcome, "unknown");
    assert_eq!(reason, "no difference was found, but whether any input gets to the comparison was not settled");
}

/// The same where the reach run is still going when the time cap ends it.
/// On a machine too slow for the search itself the reason is the plain
/// `time cap`.
#[test]
fn a_reach_run_the_cap_ends_leaves_no_same() {
    let (outcome, reason) = with_reach_run("exec sleep 600", "15");
    assert_eq!(outcome, "unknown");
    assert!(reason.starts_with("time cap"), "{reason}");
}

/// No input gets past the loop within the bounds, so nothing is compared,
/// and only the run after the search says so. Where the time cap ends that
/// run, `same` must not stand: it is what the search alone found.
///
/// How long the search takes depends on the machine, so several caps are
/// tried, and none may give `same`.
#[test]
fn a_cap_during_the_reach_run_leaves_no_same() {
    let case = tempfile::tempdir().unwrap();
    let text = |found: u32| {
        format!(
            "unsigned f(unsigned a, unsigned b)\n{{\n  unsigned s = 0;\n  \
             if ((unsigned long)a * b == 0x3B9ACA0700000A5UL && a > 1 && b > 1)\n    s = {found};\n  \
             for (unsigned i = 0; i < 100; i++)\n    s += i;\n  return s;\n}}\n"
        )
    };
    fs::write(case.path().join("old.c"), text(1)).unwrap();
    fs::write(case.path().join("new.c"), text(2)).unwrap();
    let answer = |cap: u32| {
        let work = common::pair_repo(case.path());
        let out = common::check_pair(work.path(), &["--cflags=-std=c11", "--time-cap", &cap.to_string()]);
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        let receipt = common::receipt_of(work.path()).unwrap();
        receipt["functions"][0]["outcome"]["outcome"].as_str().unwrap().to_string()
    };
    let same: Vec<u32> = std::thread::scope(|scope| {
        let runs: Vec<_> = (1..=6)
            .map(|cap| {
                (
                    cap,
                    scope.spawn({
                        let answer = &answer;
                        move || answer(cap)
                    }),
                )
            })
            .collect();
        runs.into_iter().filter_map(|(cap, run)| (run.join().unwrap() == "same").then_some(cap)).collect()
    });
    assert!(same.is_empty(), "same, with nothing compared, at a time cap of {same:?} seconds");
}
