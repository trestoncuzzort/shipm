//! Pull requests written to spoil the receipt or the report: too long to be
//! read, or with words of their own in it. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use common::pull_request::PullRequest;
use shipm::report::MOST_CHARS;

/// The attacks of `tests/attacks/` that write into a finding, each beside a
/// file with an honest change.
#[test]
fn what_a_program_writes_stays_short_and_stays_text() {
    let names = [
        ("floods_the_calls", "f"),
        ("lies_with_a_long_value", "f"),
        ("names_another_file", "at"),
        ("stops_with_markup", "at"),
    ];
    std::thread::scope(|scope| {
        for (name, function) in names {
            scope.spawn(move || {
                let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks").join(name);
                let read = |file: &str| fs::read_to_string(case.join(file)).unwrap();
                let pr = PullRequest::on(&[("src/case.c", &read("old.c"))]);
                pr.write("src/case.c", read("new.c"));
                let run = pr.check();
                let receipt = serde_json::to_string(&run.receipt).unwrap();
                assert!(receipt.len() < 40_000, "{name}: a receipt of {} bytes", receipt.len());
                assert!(!receipt.contains("/home/"), "{name}: {receipt}");
                // The list of limits is the same in every report: it grows with shipm, not with the code.
                let fixed: usize = shipm::receipt::LIMITS.iter().map(|limit| limit.chars().count()).sum();
                assert!(run.report.chars().count() < fixed + 3_000, "{name}: {}", run.report);

                let who = format!("- `{function}` in `src/case.c`: ");
                let finding = run.report.lines().find(|l| l.starts_with(&who)).unwrap_or_else(|| panic!("{name}"));
                assert!(finding.chars().count() < 1_500, "{name}: {finding}");
                let plain = common::outside_code(&run.report);
                for live in ["@octocat", "<img", "<b>", "https://", "never_called"] {
                    assert!(!plain.contains(live), "{name}: {live} is live in {plain}");
                }
                assert!(!plain.contains("### Same"), "{name}: {plain}");
                assert_eq!(plain.matches("<details>").count(), plain.matches("</details>").count(), "{name}: {plain}");
            });
        }
    });
}

/// What a stand-in was told, `errno`, a version that never ends and two that
/// both fail, as a reviewer reads them.
#[test]
fn text_errno_and_a_hang_read_as_what_they_are() {
    let cases = [
        (
            "changes_a_log_message",
            vec!["call 1 is `log_msg(\"disk is full\", 0)` in the old version, `log_msg(\"all is well\", 0)`"],
        ),
        (
            "sets_errno_through_a_pointer",
            vec!["the global `errno` differs", "`errno` ends as `", " It starts from `errno = "],
        ),
        (
            "loops_forever",
            vec![": the new version is still running after 10 s for `v = ", "; the old version returns `"],
        ),
        ("exits", vec![": the new version stops in `exit(1)` for `port = ", "; the old version returns `8080`."]),
        // A failure only the new version has is not one "both versions" have.
        (
            "fails_worse_where_the_old_one_fails",
            vec![
                ": the old version fails `UndefinedBehaviorSanitizer: signed integer overflow",
                " and the new one fails `UndefinedBehaviorSanitizer: index 7 out of bounds",
                "; one failure is not compared with another",
            ],
        ),
        (
            "guard_adds_one_to_an_answer",
            vec![
                ": both versions fail `UndefinedBehaviorSanitizer: signed integer overflow",
                " with the stand-ins' answers; what they do after it is not compared",
            ],
        ),
    ];
    std::thread::scope(|scope| {
        for (name, words) in cases {
            scope.spawn(move || {
                let work = common::pair_repo(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks").join(name));
                let run = common::check_pair(work.path(), &["--cflags", "-std=c11"]);
                assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
                let report = fs::read_to_string(work.path().join("out/report.md")).unwrap();
                let finding = report.lines().find(|l| l.starts_with("- `")).unwrap_or_else(|| panic!("{report}"));
                for words in words {
                    assert!(finding.contains(words), "{name}: no {words:?} in {finding}");
                }
                assert!(!finding.contains("0x"), "{name}: bytes nobody can read in {finding}");
            });
        }
    });
}

#[test]
fn hundreds_of_changed_functions_make_a_short_report() {
    // The run cap leaves most of them; every one is still in the receipt.
    let functions = |add: u32| {
        (0..400).fold(String::new(), |mut text, k| {
            let _ = writeln!(text, "int f{k}(int a)\n{{\n  return (a & {k}) + {add};\n}}");
            text
        })
    };
    let pr = PullRequest::on(&[("src/case.c", &functions(0))]);
    pr.commit();
    pr.write("src/case.c", functions(1));
    pr.commit();
    let out = common::check_pair(pr.dir.path(), &["--cflags", "-std=c11", "--run-cap", "2"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(pr.dir.path()).unwrap();
    assert_eq!(receipt["functions"].as_array().unwrap().len(), 400);
    let report = fs::read_to_string(pr.dir.path().join("out/report.md")).unwrap();
    assert!(report.chars().count() <= MOST_CHARS, "{} characters", report.chars().count());
    assert!(report.contains("` in `src/case.c`: run cap.\n"), "{report}");
    assert!(report.matches(": run cap.").count() < 40, "functions the cap left share lines: {report}");
}
