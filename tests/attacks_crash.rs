//! Code that makes a tool crash. A tool's words about its own crash hold
//! addresses, new in each run, and a receipt is the same for the same
//! commits. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// What CBMC's tools print when a condition of their own fails (6.11.0, on a
/// call of `isgreater`), with addresses the shell makes up in each run.
const CBMC_REPORT: &str = r#"--- begin invariant violation report ---
Invariant check failed
File: ../src/util/namespace.h:49 function: lookup
Condition: !not_found
Reason: we are assuming that a name exists in the namespace when this function is called
Backtrace:
/usr/bin/cbmc(+0xb968a3) [0x5${r}8a3]
/usr/bin/cbmc(+0xb979c3) [0x5${r}9c3]
/usr/bin/cbmc(+0x18d362) [0x5${r}362]
/usr/bin/cbmc(+0x1a2bec) [0x5${r}bec]
/usr/bin/cbmc(+0x63a118) [0x5${r}118]
/usr/bin/cbmc(+0x66f58b) [0x5${r}58b]
/lib/x86_64-linux-gnu/libc.so.6(+0x2a1ca) [0x7${r}1ca]
/lib/x86_64-linux-gnu/libc.so.6(__libc_start_main+0x8b) [0x7${r}28b]
/usr/bin/cbmc(+0x18c845) [0x5${r}845]


--- end invariant violation report ---
"#;

/// What gcc 13 prints when it crashes.
const GCC_REPORT: &str = r#"src/case.c:1:1: internal compiler error: Segmentation fault
0x7${r}98a internal_error(char const*, ...)
	???:0
0x7${r}8e5 c_parse_file()
	???:0
Please submit a full bug report, with preprocessed source (by using -freport-bug).
"#;

/// A `PATH` whose `tool` is the real one, but for a run that has `on` among
/// its arguments: that one prints `report` and is stopped by SIGABRT.
fn path_with(dir: &Path, tool: &str, on: &str, report: &str) -> OsString {
    let path = env::var_os("PATH").unwrap();
    let real = env::split_paths(&path).map(|dir| dir.join(tool)).find(|tool| tool.is_file()).unwrap();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = {on} ]; then\n    r=$(od -An -N4 -tx4 /dev/urandom | tr -d ' ')\n    \
         cat >&2 <<END\n{report}END\n    kill -ABRT $$\n  fi\ndone\nexec {} \"$@\"\n",
        real.display()
    );
    let stand_in = dir.join(tool);
    fs::write(&stand_in, script).unwrap();
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).unwrap();
    env::join_paths([dir.to_path_buf()].into_iter().chain(env::split_paths(&path))).unwrap()
}

/// What the check says of a pair that is the same, where a run of `tool`
/// crashes.
#[track_caller]
fn reason_where(tool: &str, on: &str, report: &str) -> String {
    let pair = ["a + a", "2 * a"].map(|sum| format!("unsigned f(unsigned a)\n{{\n  return {sum};\n}}\n"));
    reason_for(&pair, tool, on, report)
}

/// Checks `pair` twice, where a run of `tool` crashes. Gives the one reason
/// there is, and fails when the two receipts differ.
#[track_caller]
fn reason_for([old, new]: &[String; 2], tool: &str, on: &str, report: &str) -> String {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), old).unwrap();
    fs::write(case.path().join("new.c"), new).unwrap();
    let work = common::pair_repo(case.path());
    // Outside /tmp, which the sandbox covers with a folder of its own.
    let tools = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = path_with(tools.path(), tool, on, report);
    let run = |out: &str| {
        let done = Command::new(common::SHIPM)
            .args(["check", "HEAD~1..HEAD", "--cflags=-std=c11", "--repo"])
            .arg(work.path().join("repo"))
            .arg("--out")
            .arg(work.path().join(out))
            .env("PATH", &path)
            .output()
            .unwrap();
        assert_eq!(done.status.code(), Some(0), "{}", String::from_utf8_lossy(&done.stderr));
        fs::read_to_string(work.path().join(out).join("receipt.json")).unwrap()
    };
    let (first, second) = (run("one"), run("two"));
    assert_eq!(first, second);
    let receipt: serde_json::Value = serde_json::from_str(&first).unwrap();
    let of_function = &receipt["functions"][0]["outcome"];
    let reason = if of_function.is_null() { &receipt["unchecked_files"][0]["reason"] } else { &of_function["reason"] };
    let reason = reason.as_str().unwrap_or_else(|| panic!("no reason in {first}")).to_string();
    assert!(!reason.contains("[0x") && !reason.contains("Backtrace"), "{reason}");
    reason
}

const WHAT_FAILED: &str = "File: ../src/util/namespace.h:49 function: lookup\nCondition: !not_found\nReason: ";

#[test]
fn a_crash_of_the_search_gives_one_receipt() {
    let reason = reason_where("cbmc", "--trace", CBMC_REPORT);
    assert!(reason.starts_with("cbmc exited with exit status: 134: Invariant check failed\n"), "{reason}");
    assert!(reason.contains(WHAT_FAILED), "{reason}");
}

/// Some reports go on with the expression at hand, line after line.
#[test]
fn a_long_report_keeps_what_failed() {
    let more = format!("\n\nDiagnostics: \n<< EXTRA DIAGNOSTICS >>\n{}", "  * type: pointer\n".repeat(30));
    let report = CBMC_REPORT.replace("\n\n\n--- end", &format!("{more}\n--- end"));
    let reason = reason_where("cbmc", "--trace", &report);
    assert!(reason.contains(": Invariant check failed\n") && reason.contains(WHAT_FAILED), "{reason}");
}

#[test]
fn a_crash_while_symbols_are_listed_gives_one_receipt() {
    let reason = reason_where("cbmc", "--show-symbol-table", CBMC_REPORT);
    assert!(reason.contains("cbmc failed: Invariant check failed\n") && reason.contains(WHAT_FAILED), "{reason}");
}

/// CBMC is asked where the bits of a bit-field are.
#[test]
fn a_crash_while_types_are_compared_gives_one_receipt() {
    let pair = ["a + a", "2 * a"].map(|sum| {
        format!(
            "struct s {{ unsigned low : 3, high : 5; }};\nunsigned f(unsigned a)\n{{\n  struct s s = {{ a & 7, 1 }};\n  \
             return {sum} + s.low;\n}}\n"
        )
    });
    let reason = reason_for(&pair, "cbmc", "types.goto", CBMC_REPORT);
    assert!(reason.contains("cbmc failed: Invariant check failed\n") && reason.contains(WHAT_FAILED), "{reason}");
}

#[test]
fn a_crash_of_the_linker_gives_one_receipt() {
    let reason = reason_where("goto-cc", "-o", CBMC_REPORT);
    assert!(reason.starts_with("goto-cc failed: Invariant check failed\n"), "{reason}");
    assert!(reason.contains(WHAT_FAILED), "{reason}");
}

#[test]
fn a_crash_without_a_word_says_how_it_ended() {
    assert_eq!(reason_where("goto-cc", "-o", ""), "goto-cc failed: exit status: 134");
}

#[test]
fn a_crash_of_the_compiler_gives_one_receipt() {
    let reason = reason_where("gcc", "-D__LINE__=0", GCC_REPORT);
    assert!(reason.contains("internal compiler error: Segmentation fault\nPlease submit"), "{reason}");
}
