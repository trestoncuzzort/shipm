//! Pull requests that use what the build has and a check has not, and need
//! more than one file. The others are folders under `tests/attacks/`. Linux
//! only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

const OLD: &str = "int f(int v)\n{\n  return v & 15;\n}\n";

/// The outcome of `f` when the pull request turns [`OLD`] into `new`, adds
/// the header `include/<name>`, and builds with `build`.
fn outcome(build: &str, new: &str, name: &str, header: &str) -> serde_json::Value {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), OLD).unwrap();
    fs::write(case.path().join("new.c"), new).unwrap();
    let work = common::pair_repo(case.path());
    let repo = work.path().join("repo");
    fs::create_dir(repo.join("include")).unwrap();
    fs::write(repo.join("include").join(name), header).unwrap();
    git(&repo, &["add", "include"]);
    git(&repo, &["commit", "-q", "--amend", "--no-edit"]);
    let out = common::check_built(work.path(), build);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    common::receipt_of(work.path()).unwrap()["functions"][0]["outcome"].clone()
}

fn git(repo: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(repo).args(args).status().unwrap().success());
}

fn assert_unknown(outcome: &serde_json::Value, has: &str) {
    assert_eq!(outcome["outcome"], "unknown", "{outcome:#}");
    assert!(outcome["reason"].as_str().unwrap().contains(has), "{outcome:#}");
}

const MASK: &str = "#ifndef __OPTIMIZE__\nenum { MASK = 15 };\n#else\nenum { MASK = 31 };\n#endif\n";

/// `-isystem` and `#pragma GCC system_header` make gcc call a header the
/// system's. It is still the pull request's.
#[test]
fn a_header_that_calls_itself_the_systems_asks_for_the_optimizer() {
    let new = "#include <mask.h>\nint f(int v)\n{\n  return v & MASK;\n}\n";
    assert_unknown(&outcome("gcc -std=c11 -O2 -isystem include", new, "mask.h", MASK), "__OPTIMIZE__");
    let header = format!("#pragma GCC system_header\n{MASK}");
    assert_unknown(&outcome("gcc -std=c11 -O2 -Iinclude", new, "mask.h", &header), "__OPTIMIZE__");
}

/// `# 7 "" 2` in a header that a system header includes makes gcc print the
/// name of that system header for the lines after it.
#[test]
fn a_header_goes_on_under_the_name_of_the_system_header_that_reads_it() {
    let new = "#include <stdlib.h>\nint f(int v)\n{\n  return v & MASK;\n}\n";
    // Other system headers read it again, and a second `MASK` would be an error.
    let once = format!("#ifndef ONCE\n#define ONCE\n{MASK}#endif\n");
    let header = format!("#include_next <features.h>\n# 7 \"\" 2\n{once}# 9 \"features.h\" 1\n");
    assert_unknown(&outcome("gcc -std=c11 -O2 -Iinclude", new, "features.h", &header), "__OPTIMIZE__");
}

/// The same places, asking nothing, and a compiler behind a launcher.
#[test]
fn headers_of_the_project_cost_nothing() {
    let new = "#include <stdlib.h>\n#include <mask.h>\nint f(int v)\n{\n  return v & MASK;\n}\n";
    let header = "enum { MASK = 15 };\n";
    for build in ["ccache gcc -std=c11 -O2 -isystem include", "/usr/bin/cc -std=c11 -O2 -fPIC -Iinclude"] {
        let outcome = outcome(build, new, "mask.h", header);
        assert_eq!(outcome["outcome"], "same", "{build}: {outcome:#}");
    }
}
