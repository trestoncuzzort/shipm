//! A last try of the search, the one in which outside code writes, that gets
//! no answer: the run fails, or the time cap comes. The tries before it found
//! nothing, and that alone must not become `same`. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// A `PATH` whose `cbmc` is the real one for every run but the search in which
/// outside code writes: there it does `instead`. Only that program holds the
/// model checker's functions for shared content, and the run that asks what
/// was reached, which has them too, is the only one given
/// `--no-unwinding-assertions`.
fn path_with(dir: &Path, instead: &str) -> OsString {
    let path = env::var_os("PATH").unwrap();
    let real = env::split_paths(&path).map(|dir| dir.join("cbmc")).find(|tool| tool.is_file()).unwrap();
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *' --version '*|*' --no-unwinding-assertions '*) ;;\n  \
         *) if grep -q __CPROVER_uninterpreted_ harness.goto; then {instead}; fi ;;\nesac\nexec {} \"$@\"\n",
        real.display()
    );
    let tool = dir.join("cbmc");
    fs::write(&tool, script).unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    env::join_paths([dir.to_path_buf()].into_iter().chain(env::split_paths(&path))).unwrap()
}

/// The outcome and the reason of the honest pair in `tests/attacks/<case>`,
/// where `cbmc` does `instead` in place of the last try.
fn with_last_try(case: &str, instead: &str, cap: &str) -> (String, String) {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks").join(case);
    let work = common::pair_repo(&case);
    // Outside /tmp, which the sandbox covers with a folder of its own.
    let tools = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let out = Command::new(common::SHIPM)
        .args(["check", "HEAD~1..HEAD", "--cflags=-std=gnu11", "--time-cap", cap, "--repo"])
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

/// The control for the tests below: the stand-in tool changes nothing else.
#[test]
fn the_pair_is_same_when_the_last_try_answers() {
    assert_eq!(with_last_try("guard_limits_a_length", ":", "300").0, "same");
}

#[test]
fn a_last_try_that_fails_leaves_no_same() {
    let (outcome, reason) = with_last_try("guard_limits_a_length", "echo out of memory >&2; exit 6", "300");
    assert_eq!(outcome, "unknown", "{reason}");
    assert!(reason.contains("out of memory"), "{reason}");
}

/// The same where text is compared before it, and once more after it.
#[test]
fn a_last_try_that_fails_after_text_leaves_no_same() {
    let (outcome, reason) = with_last_try("guard_reports_to_a_stream", "exit 6", "300");
    assert_eq!(outcome, "unknown", "{reason}");
}

/// On a machine too slow for the tries before it the reason is the same.
#[test]
fn a_last_try_the_cap_ends_leaves_no_same() {
    let (outcome, reason) = with_last_try("guard_limits_a_length", "exec sleep 600", "20");
    assert_eq!(outcome, "unknown");
    assert!(reason.starts_with("time cap"), "{reason}");
}

/// An entry of a table too large to be given content. Its first try alone
/// can take minutes, so the cap may come first: neither may end in `same`.
/// `a_table_is_written_to_its_last_byte_or_the_model_says_so` in
/// `tests/writes.rs` has the rule itself.
#[test]
fn a_table_too_large_to_be_written_is_never_same() {
    let work = common::pair_repo(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/large_table"));
    let out = common::check_pair(work.path(), &["--cflags=-std=c11", "--time-cap", "20"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let outcome = common::receipt_of(work.path()).unwrap()["functions"][0]["outcome"].clone();
    assert_eq!(outcome["outcome"], "unknown", "{outcome}");
    let reason = outcome["reason"].as_str().unwrap();
    assert!(reason.starts_with("time cap") || reason.contains("table has more than the 1024 bytes"), "{reason}");
}
