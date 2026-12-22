//! Pull requests that change how the project is built, and files the build
//! compiles more than once. Linux only.
#![cfg(target_os = "linux")]

mod common;

use common::pull_request::{PullRequest, Run};
use shipm::buildfiles::is_build_file;

const OLD_F: &str = "int f(int a)\n{\n  return a & 3;\n}\n";
const SAME_F: &str = "int f(int a)\n{\n  int low = a & 3;\n\n  return low;\n}\n";
/// The old result, unless the build says `-DFAST`.
const FAST_F: &str = "int f(int a)\n{\n#ifndef FAST\n  return a & 3;\n#else\n  return a | 3;\n#endif\n}\n";

/// What a check with these compile commands for `src/a.c` says of `f`,
/// turned from [`OLD_F`] into `new`.
fn built(new: &str, builds: &[&str]) -> Run {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write("src/a.c", new);
    let mut all = vec![("src/bystander.c", "gcc -std=c11")];
    all.extend(builds.iter().map(|b| ("src/a.c", *b)));
    pr.check_built(&all)
}

/// The function is compared as before, and the report says what is open.
#[test]
fn a_build_file_and_a_c_file() {
    let pr = PullRequest::on(&[("src/a.c", OLD_F), ("CMakeLists.txt", "add_library(a src/a.c)\n")]);
    pr.write("src/a.c", FAST_F);
    pr.write("CMakeLists.txt", "add_compile_definitions(FAST)\nadd_library(a src/a.c)\n");
    let run = pr.check();
    assert_eq!(run.outcome("f"), "same", "{:#}", run.function("f"));
    let [(path, reason)] = run.all_unchecked()[..] else { panic!("{:#}", run.receipt) };
    assert_eq!(path, "CMakeLists.txt");
    assert!(reason.contains("what this change does to those was not checked"), "{reason}");
    assert!(run.report.lines().next().unwrap().ends_with("; 1 changed build file not checked."), "{}", run.report);
    assert!(run.report.contains("- `CMakeLists.txt`: a changed build file"), "{}", run.report);
}

/// Only the build changes: moved, removed and new files count.
#[test]
fn only_build_files() {
    let pr = PullRequest::on(&[("Makefile", "CFLAGS = -O2\n"), ("a.mk", "A = 1\n# padding\n# padding\n")]);
    pr.commit();
    pr.write("Makefile", "CFLAGS = -O2 -DFAST\n");
    pr.git(&["mv", "a.mk", "notes"]);
    pr.write("lib/meson.build", "x\n");
    pr.commit();
    let mut cmd = std::process::Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--cflags", "-std=c11", "--repo"]).arg(pr.repo());
    let out = cmd.arg("--out").arg(pr.dir.path().join("out")).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(pr.dir.path()).unwrap();
    let paths: Vec<&str> =
        receipt["unchecked_files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["Makefile", "a.mk", "lib/meson.build", "notes"]);
    let report = std::fs::read_to_string(pr.dir.path().join("out/report.md")).unwrap();
    let first = report.lines().next().unwrap();
    assert!(first
        .ends_with(": no function in a `.c` file changed; 3 changed build files not checked, 1 other file changed."));
}

#[test]
fn one_of_two_builds_has_other_code() {
    for builds in [["gcc -std=c11", "gcc -std=c11 -DFAST"], ["gcc -std=c11 -DSLOW", "gcc -DFAST -std=c11"]] {
        let run = built(FAST_F, &builds);
        assert_eq!(run.outcome("f"), "unknown", "{:#}", run.function("f"));
        let reason = run.reason("f");
        assert!(reason.contains("in 2 ways") && reason.contains("with -DFAST"), "{reason}");
    }
    // The other way round, the finding is the first build's, and stays.
    assert_eq!(built(FAST_F, &["gcc -std=c11 -DFAST", "gcc -std=c11"]).outcome("f"), "changed");
}

/// The text is the same in both, and in one of them `inline` leaves the
/// function to another file.
#[test]
fn one_of_two_builds_gives_inline_its_old_meaning() {
    let inline = format!("inline {SAME_F}");
    assert_eq!(built(&inline, &["gcc -std=gnu89", "gcc -std=gnu90 -O2"]).outcome("f"), "same");
    for old in ["gcc -std=gnu89", "gcc -std=gnu11 -fgnu89-inline"] {
        let run = built(&inline, &[old, "gcc -std=gnu11"]);
        assert_eq!(run.outcome("f"), "unknown", "{old}: {:#}", run.function("f"));
        let reason = run.reason("f");
        assert!(reason.contains("in 2 ways") && reason.contains("may be the one that runs"), "{old}: {reason}");
    }
}

/// Both builds have the same code, but one of them is no build a check knows.
#[test]
fn one_of_two_builds_cannot_be_checked() {
    for (other, has) in [
        ("gcc -std=c11 -funsigned-char", "-funsigned-char"),
        ("clang -std=c11", "clang"),
        ("gcc -std=c11 -include gone.h", "gone.h"),
    ] {
        let run = built(SAME_F, &["gcc -std=c11", other]);
        assert_eq!(run.outcome("f"), "unknown", "{other}: {:#}", run.function("f"));
        assert!(run.reason("f").contains(has), "{}", run.reason("f"));
    }
    let optimizer = FAST_F.replace("ifndef FAST", "ifndef __OPTIMIZE__");
    let run = built(&optimizer, &["gcc -std=c11", "gcc -std=c11 -O2"]);
    assert_eq!(run.outcome("f"), "unknown", "{:#}", run.function("f"));
    assert!(run.reason("f").contains("__OPTIMIZE__"), "{}", run.reason("f"));
}

/// CMake builds a library's files twice, for the shared and the static one.
#[test]
fn two_builds_of_the_same_code_cost_nothing() {
    let shared = "gcc -std=c11 -O2 -Dlib_EXPORTS -DSHARED=1 -fPIC";
    let run = built(SAME_F, &[shared, "cc -std=c11 -O2", "gcc -O2 -std=c11 -Isrc", shared]);
    assert_eq!(run.outcome("f"), "same", "{:#}", run.function("f"));

    // What a shared library exports is no difference; another attribute is.
    for (attribute, outcome) in [("visibility(\"default\")", "same"), ("aligned(64)", "unknown")] {
        let export = format!("#ifdef lib_EXPORTS\n__attribute__(({attribute}))\n#endif\nint f(int a);\n");
        let run = built(&format!("{export}{SAME_F}"), &[shared, "gcc -std=c11 -O2"]);
        assert_eq!(run.outcome("f"), outcome, "{attribute}: {:#}", run.function("f"));
    }
}

#[test]
fn names_of_build_files() {
    for path in [
        "CMakeLists.txt",
        "cmake/FindZ.cmake",
        "src/Makefile.am",
        "GNUmakefile",
        "makefile.unix",
        "config.mak.uname",
        "Kconfig",
        "arch/x86/configs/tiny_defconfig",
        "configure.ac",
        "Configure",
        "m4/ax_pthread.m4",
        "config.h.in",
        "BUILD.bazel",
        "meson.build",
        "SConstruct",
        "setup.py",
        "binding.gyp",
    ] {
        assert!(is_build_file(path), "{path}");
    }
    for path in ["src/makefile.c", "build/a.c", "Makefile.md", "makefiles", "a.h", "README", "man/a.1.in", "a.cmakes"] {
        assert!(!is_build_file(path), "{path}");
    }
}
