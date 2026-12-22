//! One line that would keep shipm reading for hours. No tool runs while shipm
//! reads a file, and no cap ends it, so its own processor time is what these
//! tests measure: `prlimit` ends the run when that is used up, however busy
//! the machine is. The tools it starts have the same limit each.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::process::Command;
use std::time::Duration;

use common::pull_request::PullRequest;
use shipm::tools::run_with_timeout;

/// Many times what these runs take, and a fraction of what they took when a
/// name cost a walk over all of them.
const PROCESSOR_SECONDS: u32 = 20;
/// Only so that a run which waits for something ends too.
const WALL: Duration = Duration::from_secs(400);

#[track_caller]
fn read_in_time(line: &str) {
    assert_eq!(check(line), ("changed".to_string(), String::new()));
}

/// Checks a pull request that puts `line` in front of a changed function, and
/// gives that function's outcome and the reason, which must be one the report
/// knows as shipm's own.
#[track_caller]
fn check(line: &str) -> (String, String) {
    let f = |sign: &str| format!("int f(int x)\n{{\n  return x {sign} 1;\n}}\n");
    let pr = PullRequest::on(&[("src/a.c", &f("&"))]);
    pr.write("src/a.c", format!("{line}\n{}", f("|")));
    pr.commit();
    let mut cmd = Command::new("prlimit");
    cmd.arg(format!("--cpu={PROCESSOR_SECONDS}")).arg(common::SHIPM).args(["check", "HEAD~1..HEAD", "--repo"]);
    cmd.arg(pr.repo()).args(["--cflags", "-std=c11", "--out"]).arg(pr.dir.path().join("out"));
    cmd.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]);
    let done = run_with_timeout(&mut cmd, WALL, 1 << 20).unwrap();
    let stderr = String::from_utf8_lossy(&done.output.stderr);
    // prlimit becomes shipm: a run that used its time up ends by a signal.
    assert_eq!(done.output.status.code(), Some(0), "{}: {stderr}", done.output.status);
    let receipt = common::receipt_of(pr.dir.path()).expect("a receipt");
    let functions = receipt["functions"].as_array().unwrap();
    let f = functions.iter().find(|f| f["name"] == "f").expect("f is listed");
    let text = |key: &str| f["outcome"][key].as_str().unwrap_or_default().to_string();
    let report = fs::read_to_string(pr.dir.path().join("out/report.md")).unwrap();
    assert!(text("reason").is_empty() || !report.contains(&format!("`{}`", text("reason"))), "{report}");
    (text("outcome"), text("reason"))
}

fn names(n: usize, name: impl Fn(usize) -> String) -> String {
    (0..n).map(name).collect::<Vec<_>>().join(", ")
}

/// What `long double` marks spreads to every name beside it.
#[test]
fn a_mark_on_thousands_of_names() {
    read_in_time(&format!("long double {};", names(6_000, |i| format!("v{i}"))));
}

#[test]
fn thousands_of_variables_in_one_declaration() {
    read_in_time(&format!("static int {};", names(6_000, |i| format!("v{i} = {i}"))));
}

#[test]
fn thousands_of_functions_in_one_declaration() {
    read_in_time(&format!("extern int {};", names(6_000, |i| format!("v{i}(int)"))));
}

/// Here the work and the memory are the square of the names by what the code
/// says: a label counts for every name in front of it.
#[test]
fn thousands_of_labels_on_thousands_of_names() {
    let line = names(6_000, |i| format!("v{i} __asm__(\"w{i}\")"));
    let (outcome, reason) = check(&format!("extern int {line};"));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many attributes, labels or pragmas"), "{reason}");
}

#[test]
fn an_attribute_on_each_of_thousands_of_names() {
    let line = names(6_000, |i| format!("v{i} __attribute__((weak))"));
    let (outcome, reason) = check(&format!("int {line};"));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many attributes, labels or pragmas"), "{reason}");
}

/// Each name would have its own copy of the structure.
#[test]
fn a_long_structure_in_front_of_thousands_of_names() {
    let members: String = (0..6_000).map(|i| format!("int m{i}; ")).collect();
    let (outcome, reason) = check(&format!("struct s {{ {members} }} {};", names(6_000, |i| format!("v{i}"))));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many names one long type"), "{reason}");
}
