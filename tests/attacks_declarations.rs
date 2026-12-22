//! A function or a variable that becomes `static`, or stops being so. Only
//! another file can then get another definition, so what is said depends on
//! the rest of the repository, which `tests/attacks.rs` has none of.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::{check_built, check_pair, receipt_of};

/// `allowed` and `mode` as the review of 2026-12-22 wrote them: old, new, and
/// the function that is looked at.
const FUNCTION: [&str; 3] = [
    "int allowed(int user)\n{\n  return user == 0;\n}\n\nint may_enter(int user)\n{\n  return allowed(user);\n}\n",
    "static int allowed(int user)\n{\n  return user == 0;\n}\n\nint may_enter(int user)\n{\n  return allowed(user);\n}\n",
    "allowed",
];
const PROTOTYPE: [&str; 3] = [
    "int allowed(int user);\n\nint allowed(int user)\n{\n  return user == 0;\n}\n\nint may_enter(int user)\n{\n  return \
     allowed(user);\n}\n",
    "static int allowed(int user);\n\nint allowed(int user)\n{\n  return user == 0;\n}\n\nint may_enter(int user)\n{\n  \
     return allowed(user);\n}\n",
    "allowed",
];
const VARIABLE: [&str; 3] = [
    "int mode;\n\nvoid enter(int next)\n{\n  mode = next;\n}\n",
    "static int mode;\n\nvoid enter(int next)\n{\n  mode = next;\n}\n",
    "enter",
];

/// What the check says of `function`, and of the file it is in. `beside` is
/// another file of the repository, by its path and what each commit holds.
fn said([old, new, function]: [&str; 3], beside: Option<(&str, [Option<&str>; 2])>) -> (String, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    let git = |args: &[&str]| {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let done = Command::new("git").arg("-C").arg(&repo).args(identity).args(args).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    };
    git(&["init", "-q"]);
    for (k, text) in [old, new].into_iter().enumerate() {
        fs::write(repo.join("src/case.c"), text).unwrap();
        if let Some((path, texts)) = beside {
            let path = repo.join(path);
            match texts[k] {
                Some(text) => fs::write(path, text).unwrap(),
                None if path.exists() => fs::remove_file(path).unwrap(),
                None => {}
            }
        }
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a version"]);
    }
    read(dir.path(), function)
}

fn read(dir: &Path, function: &str) -> (String, String, String) {
    let out = check_pair(dir, &["--cflags", "-std=gnu11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = receipt_of(dir).unwrap();
    let functions = receipt["functions"].as_array().unwrap();
    let f = functions.iter().find(|f| f["name"] == function).unwrap_or_else(|| panic!("{function}: {receipt:#}"));
    let files = receipt["unchecked_files"].as_array().unwrap();
    let of_file = files.iter().filter(|f| f["path"] == "src/case.c").map(|f| f["reason"].as_str().unwrap());
    let report = fs::read_to_string(dir.join("out/report.md")).unwrap();
    // A line of shipm's is not shown as a quotation from end to end.
    for reason in of_file.clone() {
        assert!(!report.contains(&format!("`{reason}`")), "{report}");
    }
    let text = |key: &str| f["outcome"][key].as_str().unwrap_or_default().to_string();
    (text("outcome"), text("reason"), of_file.collect::<Vec<_>>().join("\n"))
}

#[test]
fn static_is_unknown_when_another_file_names_it() {
    let uses = "int allowed(int);\nextern int mode;\nint other(void) { return allowed(mode); }\n";
    std::thread::scope(|scope| {
        for case @ [old, new, function] in [FUNCTION, PROTOTYPE, VARIABLE] {
            for case in [case, [new, old, function]] {
                scope.spawn(move || {
                    // In both commits, in the old one alone and in the new one alone.
                    let texts = match case[0] == old {
                        true => [Some(uses), None],
                        false => [None, Some(uses)],
                    };
                    let (outcome, reason, _) = said(case, Some(("src/other.c", texts)));
                    assert_eq!(outcome, "unknown", "{case:?}: {reason}");
                    assert!(reason.contains("version only, and src/other.c names it"), "{case:?}: {reason}");
                });
            }
        }
    });
}

#[test]
fn static_is_a_line_when_no_other_file_names_it() {
    // Neither a longer word nor the file itself names it.
    let others = "int allowed_twice;\nint a_mode, mode2, disallowed;\n";
    std::thread::scope(|scope| {
        for [old, new, function] in [FUNCTION, PROTOTYPE, VARIABLE] {
            for case in [[old, new, function], [new, old, function]] {
                scope.spawn(move || {
                    let (outcome, reason, line) = said(case, Some(("src/other.c", [Some(others); 2])));
                    assert_eq!(outcome, "same", "{case:?}: {reason}");
                    let name = if function == "enter" { "mode" } else { "allowed" };
                    let wanted =
                        format!("{name} became static or stopped being so, and no other file that git tracks names it");
                    assert!(line.contains(&wanted), "{case:?}: {line}");
                });
            }
        }
    });
}

#[test]
fn a_function_the_build_hides_is_unknown_when_it_no_longer_says_default() {
    let body = "int allowed(int user)\n{\n  return user == 0;\n}\n";
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), format!("__attribute__((visibility(\"default\"))) {body}")).unwrap();
    fs::write(case.path().join("new.c"), body).unwrap();
    for (build, wanted) in [("gcc -std=gnu11 -fvisibility=hidden", "unknown"), ("gcc -std=gnu11", "same")] {
        let dir = common::pair_repo(case.path());
        assert_eq!(check_built(dir.path(), build).status.code(), Some(0));
        let receipt = receipt_of(dir.path()).unwrap();
        let outcome = &receipt["functions"][0]["outcome"];
        assert_eq!(outcome["outcome"], wanted, "{build}: {outcome:#}");
        let said = "allowed has the visibility default in the old version and hidden in the new version";
        assert_eq!(outcome["reason"].as_str().unwrap_or_default().contains(said), wanted == "unknown", "{outcome:#}");
    }
}
