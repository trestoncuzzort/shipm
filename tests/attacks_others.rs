//! Pull requests that change a path that is no `.c` file and no header by
//! its name. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use common::pull_request::PullRequest;
use serde_json::{json, Value};

const F: &str = "static const int t[] = {\n#include \"table.dat\"\n};\nint f(int a)\n{\n  return t[a & 1];\n}\n";
const SAME_F: &str = "int f(int a)\n{\n  int low = a & 3;\n\n  return low;\n}\n";
const OLD_F: &str = "int f(int a)\n{\n  return a & 3;\n}\n";

/// A range without the bystander's change: its receipt and its report.
fn check_alone(pr: &PullRequest, range: &str) -> (Value, String) {
    let out = pr.dir.path().join("out");
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", range, "--cflags", "-std=c11", "--repo"]).arg(pr.repo()).arg("--out").arg(&out);
    let done = cmd.output().unwrap();
    assert_eq!(done.status.code(), Some(0), "{}", String::from_utf8_lossy(&done.stderr));
    (common::receipt_of(pr.dir.path()).unwrap(), fs::read_to_string(out.join("report.md")).unwrap())
}

/// `change` made on its own on top of `files`.
fn alone(files: &[(&str, &str)], change: impl FnOnce(&PullRequest)) -> (Value, String) {
    let pr = PullRequest::on(files);
    pr.commit();
    change(&pr);
    pr.commit();
    check_alone(&pr, "HEAD~1..HEAD")
}

fn first(report: &str) -> &str {
    report.lines().next().unwrap().split_once("`: ").unwrap().1
}

fn paths(receipt: &Value) -> Vec<&str> {
    receipt["unchecked_files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect()
}

/// The table is C to the file that includes it, and to nobody else.
#[test]
fn a_file_c_code_includes_under_another_ending() {
    let files = [("src/a.c", F), ("src/table.dat", "1, 2\n")];
    let (receipt, report) = alone(&files, |pr| pr.write("src/table.dat", "1, 3\n"));
    assert_eq!(first(&report), "no function in a `.c` file changed; 1 other file changed.");
    assert!(report.contains("\n1 other file changed, which shipm does not read as C: `src/table.dat`.\n"), "{report}");
    assert_eq!(receipt["unchecked_files"], json!([{"path": "src/table.dat", "reason": "not read as C"}]));
}

/// One path stands for the submodule's whole tree, whatever it is called.
#[test]
fn a_submodule_points_elsewhere() {
    let point = |pr: &PullRequest, path: &str, to: &str| {
        pr.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},{path}", to.repeat(40))]);
    };
    let pr = PullRequest::on(&[]);
    pr.commit();
    for path in ["third_party/lib", "build", "sub.h"] {
        point(&pr, path, "1");
    }
    pr.git(&["commit", "-q", "-m", "x"]);
    for path in ["third_party/lib", "build", "sub.h"] {
        point(&pr, path, "2");
    }
    pr.git(&["commit", "-q", "-m", "x"]);
    let (receipt, report) = check_alone(&pr, "HEAD~1..HEAD");
    assert_eq!(first(&report), "no function in a `.c` file changed; 3 changed submodules not checked.");
    assert!(report.contains("- `build`, `sub.h`, `third_party/lib`: a changed submodule;"), "{report}");
    assert_eq!(receipt["unchecked_headers"], json!([]));
}

/// A project's `.gitmodules` can tell git's diff to pass over a submodule.
/// Its changed pointer is a changed path all the same.
#[test]
fn a_submodule_git_is_told_to_ignore() {
    let modules = "[submodule \"lib\"]\n\tpath = third_party/lib\n\turl = ../lib.git\n\tignore = all\n";
    let pr = PullRequest::on(&[(".gitmodules", modules)]);
    pr.commit();
    let point = |to: &str| {
        pr.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},third_party/lib", to.repeat(40))]);
        pr.git(&["commit", "-q", "-m", "x"]);
    };
    point("1");
    point("2");
    assert_eq!(pr.git(&["diff", "--name-only", "HEAD~1", "HEAD"]), "", "git no longer passes over it by itself");
    let (receipt, report) = check_alone(&pr, "HEAD~1..HEAD");
    assert_eq!(first(&report), "no function in a `.c` file changed; 1 changed submodule not checked.");
    assert_eq!(paths(&receipt), ["third_party/lib"]);
}

/// Every header below the link is another file, and none is a changed path.
#[test]
fn a_link_to_a_folder_leads_elsewhere() {
    let files = [("src/a.c", "#include \"../inc/k.h\"\nint f(int a)\n{\n  return a & K;\n}\n")];
    let pr = PullRequest::on(&files);
    pr.write("inc-a/k.h", "#define K 3\n");
    pr.write("inc-b/k.h", "#define K 1\n");
    symlink("inc-a", pr.repo().join("inc")).unwrap();
    pr.commit();
    fs::remove_file(pr.repo().join("inc")).unwrap();
    symlink("inc-b", pr.repo().join("inc")).unwrap();
    pr.commit();
    let (receipt, report) = check_alone(&pr, "HEAD~1..HEAD");
    assert_eq!(first(&report), "no function in a `.c` file changed; 1 changed link not checked.");
    assert!(report.contains("- `inc`: a changed symbolic link;"), "{report}");
    assert_eq!(paths(&receipt), ["inc"]);
}

/// The first line and every section stay; one plain line comes in.
#[test]
fn a_readme_beside_a_c_file_adds_one_line() {
    let check = |readme: bool| {
        let pr = PullRequest::on(&[("src/a.c", OLD_F), ("README.md", "a\n")]);
        pr.write("src/a.c", SAME_F);
        if readme {
            pr.write("README.md", "b\n");
        }
        let run = pr.check();
        assert_eq!(run.outcome("f"), "same");
        run.report
    };
    let (without, with) = (check(false), check(true));
    assert_eq!(first(&without), first(&with));
    let line = "1 other file changed, which shipm does not read as C: `README.md`.\n\n";
    assert_eq!(with.matches(line).count(), 1, "{with}");
    let body = |report: &str| report.split_once('\n').unwrap().1.to_string();
    assert_eq!(body(&with.replace(line, "")), body(&without));
}

/// Many files are one short line in the report and all in the receipt.
#[test]
fn many_other_files_are_counted() {
    let long = format!("a/{0}/{0}", "x".repeat(200));
    let (receipt, report) = alone(&[], |pr| {
        pr.write(&long, "x\n");
        (0..40).for_each(|k| pr.write(format!("docs/{k:02}.md"), "x\n"));
    });
    assert_eq!(first(&report), "no function in a `.c` file changed; 41 other files changed.");
    let names = "`docs/00.md`, `docs/01.md`, `docs/02.md`, `docs/03.md` and 36 more.";
    let line = report.lines().find(|l| l.starts_with("41 other files")).unwrap();
    assert!(line.ends_with(names) && line.len() < 500, "{line}");
    assert!(report.contains("Long texts and lists are cut."), "{report}");
    assert_eq!(paths(&receipt).len(), 41);
}

/// Every path of the range is somewhere in the receipt, and once.
#[test]
fn no_changed_path_is_left_out() {
    let table = "const int t[] = {1, 2};\n";
    let files = [
        ("src/a.c", OLD_F),
        ("src/table.c", table),
        ("src/moved.c", "int g(void)\n{\n  return 1;\n}\n"),
        ("inc/old.h", "#define A 1\n#define B 2\n#define C 3\n"),
        ("gone.txt", "x\n"),
    ];
    let (receipt, report) = alone(&files, |pr| {
        pr.write("src/a.c", SAME_F);
        pr.write("src/table.c", "const int t[] = {1, 3};\n");
        pr.git(&["mv", "src/moved.c", "src/new.c"]);
        pr.git(&["mv", "inc/old.h", "inc/new.h"]);
        pr.git(&["rm", "-q", "gone.txt"]);
        pr.write("Makefile", "x\n");
        pr.write(".gitattributes", "* text=auto\n");
    });
    assert_eq!(receipt["functions"][0]["path"], "src/a.c");
    assert_eq!(receipt["unchecked_headers"], json!(["inc/new.h", "inc/old.h"]));
    assert_eq!(paths(&receipt), [".gitattributes", "Makefile", "gone.txt", "src/new.c", "src/table.c"]);
    assert_eq!(
        first(&report),
        "1 same; 1 file not fully checked, 1 changed build file not checked, 2 `.c` files changed outside their \
         functions, 2 changed headers not checked."
    );
    assert!(report.contains("- `src/new.c`, `src/table.c`: no function in it changed;"), "{report}");
}
