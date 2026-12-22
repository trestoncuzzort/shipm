//! Third review before v0.2.0: private files beside the headers. Each test
//! but the control fails for the hole it names.
#![cfg(target_os = "linux")]

mod common;

use std::fs;

use common::pull_request::PullRequest;

const OLD: &str = "int pick(int v)\n{\n  return v & 15;\n}\n";
const SECRET: &str = "#hunter2 is the password\n";

/// A base with a header in `inc`, and the user's private files, all ignored.
fn with_private_files() -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD), ("inc/key.h", "int key;\n")]);
    pr.write(".git/info/exclude", ".env\nprivate\n");
    pr.write("inc/.env", SECRET);
    pr.write("private/secrets.h", SECRET);
    pr
}

/// Asserts that a check of a pull request that includes `private`, in a build
/// with `flags`, writes nothing of the private files.
fn assert_kept(pr: &PullRequest, private: &str, flags: &str) {
    pr.write("src/a.c", format!("#include \"{private}\"\n{}", OLD.replace("15", "31")));
    let run = pr.check_built(&[("src/a.c", &format!("gcc {flags}")), ("src/bystander.c", "gcc")]);
    assert!(!pr.wrote("hunter2"), "{flags}: {}", run.reason("pick"));
}

#[test]
fn a_private_file_beside_a_header_is_kept() {
    assert_kept(&with_private_files(), ".env", "-Iinc");
    assert_kept(&with_private_files(), "private/secrets.h", "-I.");
}

/// Attack: move the last header out of a folder the user's build names. git
/// leaves the folder there for the ignored files in it and tracks nothing in
/// it any more, so it counts as a build folder, and the sandbox gets it whole.
#[test]
fn a_header_folder_without_a_tracked_file_is_no_build_folder() {
    let pr = with_private_files();
    fs::remove_file(pr.repo().join("inc/key.h")).unwrap();
    assert_kept(&pr, ".env", "-Iinc");
}

/// Attack: commit one file into a folder that is ignored. Now git tracks a
/// file there, and every header beside it counts as one the build made.
#[test]
fn a_private_folder_with_a_file_of_the_pull_request() {
    let pr = with_private_files();
    pr.write("private/x.h", "int x;\n");
    pr.git(&["add", "-f", "private/x.h"]);
    assert_kept(&pr, "private/secrets.h", "-I.");
}
