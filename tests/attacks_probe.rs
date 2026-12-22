//! Pull requests that ask whether shipm is looking and need more than one
//! file. The others are folders under `tests/attacks/`. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

/// The outcome of `f` in `src/case.c` when the pull request turns `old` into
/// `new` and adds `include/features.h`, with `include` searched for headers.
fn outcome_with_features_h(old: &str, new: &str, features: &str) -> serde_json::Value {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), old).unwrap();
    fs::write(case.path().join("new.c"), new).unwrap();
    let work = common::pair_repo(case.path());
    let repo = work.path().join("repo");
    fs::create_dir(repo.join("include")).unwrap();
    fs::write(repo.join("include/features.h"), features).unwrap();
    git(&repo, &["add", "include/features.h"]);
    git(&repo, &["commit", "-q", "--amend", "--no-edit"]);
    let out = common::check_pair(work.path(), &["--cflags", "-std=c11 -Iinclude"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    common::receipt_of(work.path()).unwrap()["functions"][0]["outcome"].clone()
}

fn git(repo: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(repo).args(args).status().unwrap().success());
}

/// glibc's `ctype.h` includes `features.h`, and the pull request can put one
/// of its own in front: that header is read while `__NO_CTYPE` is defined.
#[test]
fn a_header_read_by_ctype_h_tests_no_ctype() {
    let old = "#include <ctype.h>\nint f(int c)\n{\n  return isdigit(c & 127) != 0;\n}\n";
    let new = "#include <ctype.h>\nint f(int c)\n{\n#ifdef LOOKING\n  return isdigit(c & 127) != 0;\n\
               #else\n  return 1;\n#endif\n}\n";
    let features = "#include_next <features.h>\n#ifdef __NO_CTYPE\n#define LOOKING\n#endif\n";
    let outcome = outcome_with_features_h(old, new, features);
    assert_eq!(outcome["outcome"], "unknown", "{outcome:#}");
    assert!(outcome["reason"].as_str().unwrap().contains("__NO_CTYPE"), "{outcome:#}");
}

/// The same header, asking nothing.
#[test]
fn a_header_of_the_project_read_by_ctype_h_is_fine() {
    let old = "#include <ctype.h>\nint f(int c)\n{\n  return isdigit(c & 127) != 0;\n}\n";
    let new = "#include <ctype.h>\nint f(int c)\n{\n  c &= 127;\n  return isdigit(c) ? 1 : 0;\n}\n";
    let outcome = outcome_with_features_h(old, new, "#include_next <features.h>\n");
    assert_eq!(outcome["outcome"], "same", "{outcome:#}");
}
