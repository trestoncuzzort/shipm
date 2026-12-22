//! `shipm check` end to end, on two-commit repositories built from
//! `tests/e2e/cases/<case>/{old.c,new.c}`. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const SHIPM: &str = env!("CARGO_BIN_EXE_shipm");

fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e")
}

/// A fresh repository for `case`, inside a folder that also holds `out/`.
fn fixture_repo(case: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new("sh")
        .arg(cases_dir().join("make_fixture_repo.sh"))
        .arg(cases_dir().join("cases").join(case))
        .arg(dir.path().join("repo"))
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn shipm_check(dir: &Path, extra: &[&str]) -> Output {
    let repo = dir.join("repo");
    let out = dir.join("out");
    Command::new(SHIPM)
        .args(["check", "HEAD~1..HEAD", "--repo"])
        .arg(&repo)
        .arg("--out")
        .arg(&out)
        .args(extra)
        .output()
        .unwrap()
}

fn receipt(dir: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join("out/receipt.json")).unwrap()).unwrap()
}

fn run_case(case: &str) {
    let dir = fixture_repo(case);
    let extra: Vec<String> = if case == "no_build_info" {
        let db = dir.path().join("compile_commands.json");
        fs::write(&db, "[]").unwrap();
        vec!["--compile-commands".into(), db.display().to_string()]
    } else {
        vec!["--cflags".into(), "-std=c11".into()]
    };
    let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
    let out = shipm_check(dir.path(), &extra);
    assert_eq!(out.status.code(), Some(0), "{case}: {}", String::from_utf8_lossy(&out.stderr));

    let expect: Value =
        serde_json::from_str(&fs::read_to_string(cases_dir().join("cases").join(case).join("expect.json")).unwrap())
            .unwrap();
    let receipt = receipt(dir.path());
    let functions = receipt["functions"].as_array().unwrap();
    let f = functions
        .iter()
        .find(|f| f["name"] == expect["function"])
        .unwrap_or_else(|| panic!("{case}: no {} in {receipt:#}", expect["function"]));
    assert_eq!(f["path"], "src/case.c");
    let outcome = &f["outcome"];
    for (key, want) in expect.as_object().unwrap() {
        match key.as_str() {
            "function" => {}
            "reason_starts_with" => {
                let reason = outcome["reason"].as_str().unwrap_or_default();
                assert!(reason.starts_with(want.as_str().unwrap()), "{case}: {outcome:#}");
            }
            _ => assert_eq!(&outcome[key], want, "{case}: {key} in {outcome:#}"),
        }
    }
    let report = fs::read_to_string(dir.path().join("out/report.md")).unwrap();
    assert!(report.starts_with("**shipm**"), "{case}: {report}");
}

#[test]
fn refactor_same() {
    run_case("refactor_same");
}

/// The lines the receipt of `case` names as unreached, and its report.
fn unreached(case: &str) -> (Value, String) {
    let dir = fixture_repo(case);
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(only_outcome(dir.path(), &out)["outcome"], "same", "{case}");
    let lines = receipt(dir.path())["functions"][0]["unreached_lines"].clone();
    (lines, fs::read_to_string(dir.path().join("out/report.md")).unwrap())
}

#[test]
fn length_past_the_bound() {
    // The change is behind a length of 100, and a length is at most 8.
    let (lines, report) = unreached("length_past_the_bound");
    assert_eq!(lines, serde_json::json!([5]));
    assert!(report.contains("the bounds never reach code on line 5, so what it does was not compared"), "{report}");
}

#[test]
fn change_cut_short_by_a_loop() {
    // An input runs line 4, but then a loop of 100 rounds: what line 4 does
    // is never compared, though other inputs are.
    let (lines, report) = unreached("change_cut_short_by_a_loop");
    assert_eq!(lines, serde_json::json!([4]));
    assert!(report.contains("never reach code on line 4,"), "{report}");
}

#[test]
fn a_refactor_within_the_bounds_names_no_line() {
    let (lines, report) = unreached("refactor_same");
    assert_eq!(lines, serde_json::json!([]));
    assert!(!report.contains("the bounds never reach") && !report.contains("is not known"), "{report}");
}

#[test]
fn off_by_one() {
    run_case("off_by_one");
}

#[test]
fn removed_bounds_check() {
    run_case("removed_bounds_check");
}

#[test]
fn fixes_overflow() {
    run_case("fixes_overflow");
}

#[test]
fn outside_call() {
    run_case("outside_call");
}

#[test]
fn log_message_changed() {
    // Whether the text of a message matters is for the outside code to say.
    run_case("log_message_changed");
}

#[test]
fn format_changed() {
    run_case("format_changed");
}

#[test]
fn same_message() {
    // The same text at another address.
    run_case("same_message");
}

#[test]
fn unterminated_with_length() {
    // The characters past the length differ, and are not read.
    run_case("unterminated_with_length");
}

#[test]
fn errno_set() {
    run_case("errno_set");
}

#[test]
fn errno_same() {
    run_case("errno_same");
}

#[test]
fn static_helper() {
    run_case("static_helper");
}

/// Every file under `dir`, with its text.
fn texts_under(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() {
            found.extend(texts_under(&path));
        } else {
            found.push((path.clone(), fs::read_to_string(&path).unwrap()));
        }
    }
    found
}

#[test]
fn the_tag_in_generated_names_reaches_no_output() {
    // A difference, a crash with a sanitizer's report, and a replay that does
    // not link: what each tool prints holds tagged names. Then each further
    // text that is generated and linked: the questions about changed lines,
    // the reader of messages, and the stand-ins that end a run.
    let difference = fixture_repo("off_by_one");
    let crash = fixture_repo("removed_bounds_check");
    let (old, new) = ("return a ^ fee;", "return a ^ fee ^ 1;");
    let text = |body: &str| format!("extern const int fee;\nint total(int a)\n{{\n  {body}\n}}\n");
    let no_link = repo_with_files(&[("src/case.c", &text(old), &text(new))]);
    let lines_asked_about = fixture_repo("change_cut_short_by_a_loop");
    let message = fixture_repo("log_message_changed");
    let same_message = fixture_repo("same_message");
    let text = |ends: &str| {
        format!(
            "#include <stdlib.h>\nstatic int ready;\n__attribute__((constructor)) static void start(void)\n{{\n  \
             if (ready)\n    abort();\n  ready = 1;\n}}\nint total(int a)\n{{\n  {ends}return a;\n}}\n"
        )
    };
    let ending = repo_with_files(&[("src/case.c", &text(""), &text("if (a == 7) exit(3);\n  "))]);
    // The search behind a crash both versions share links programs of its own.
    let attack = |file: &str| {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks/crash_behind_a_string");
        fs::read_to_string(folder.join(file)).unwrap()
    };
    let behind = repo_with_files(&[("src/case.c", &attack("old.c"), &attack("new.c"))]);
    for dir in [&difference, &crash, &no_link, &lines_asked_about, &message, &same_message, &ending, &behind] {
        let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        let mut texts = texts_under(&dir.path().join("out"));
        texts.push(("stdout".into(), String::from_utf8(out.stdout).unwrap()));
        texts.push(("stderr".into(), String::from_utf8(out.stderr).unwrap()));
        for (path, text) in &texts {
            let tagged = text
                .split("shipm_")
                .skip(1)
                .find(|rest| rest.len() >= 32 && rest.bytes().take(32).all(|b| b.is_ascii_hexdigit()));
            assert!(tagged.is_none(), "{}: {text}", path.display());
        }
        let harness = texts.iter().find(|(path, _)| path.starts_with(dir.path().join("out/harness"))).unwrap();
        assert!(harness.1.contains("__shipm_new("), "the stored harness has the plain names: {}", harness.1);
        // A person reads the new version's functions by their own names.
        let outcome = receipt(dir.path())["functions"][0]["outcome"].to_string();
        assert!(!outcome.contains("__shipm_new"), "{outcome}");
    }
    // Each of the last five took the way it is here for.
    let function = |dir: &tempfile::TempDir| receipt(dir.path())["functions"][0].clone();
    let harness = |dir: &tempfile::TempDir| texts_under(&dir.path().join("out/harness")).remove(0).1;
    assert_eq!(function(&lines_asked_about)["unreached_lines"], serde_json::json!([4]));
    assert!(harness(&message).contains("shipm_read_text(") && harness(&same_message).contains("shipm_read_text("));
    assert_eq!(function(&message)["outcome"]["outcome"], "conditional");
    assert_eq!(function(&same_message)["unreached_lines"], serde_json::json!([]));
    assert_eq!(function(&ending)["outcome"]["sanitizer"], "exit(3)");
    assert_eq!(function(&behind)["outcome"]["outcome"], "new_crash");
    let text = harness(&ending);
    assert!(
        text.contains("shipm_exit(") && text.contains("shipm_abort(") && text.contains("\"shipm.started\""),
        "{text}"
    );
    let sanitizer = receipt(crash.path())["functions"][0]["outcome"]["sanitizer"].to_string();
    let name = receipt(crash.path())["functions"][0]["name"].as_str().unwrap().to_string();
    // By the new version's own name, at the project's own file.
    assert!(sanitizer.contains(&format!(" in {name} (src/case.c:")), "{sanitizer}");
    let reason = receipt(no_link.path())["functions"][0]["outcome"]["reason"].to_string();
    assert!(reason.contains("undefined reference to `fee'"), "{reason}");
}

#[test]
fn comment_only() {
    run_case("comment_only");
}

#[test]
fn no_build_info() {
    run_case("no_build_info");
}

/// A reason names the macro and the flag, and nothing of the machine: the
/// system's headers are read under a random name, which must not show.
#[test]
fn what_the_build_changes_reads_the_same_in_every_run() {
    let case = tempfile::tempdir().unwrap();
    let head = "#include <stdlib.h>\n#include <missing.h>\n";
    for (missing, has) in [(false, "__OPTIMIZE__ (the build's -O2)"), (true, "missing.h: No such file")] {
        let head = if missing { head } else { "#include <stdlib.h>\n" };
        let old = format!("{head}int f(int v)\n{{\n  return v & 15;\n}}\n");
        let new = old.replace("  return v & 15;", "#ifdef __OPTIMIZE__\n  v++;\n#endif\n  return v & 15;");
        fs::write(case.path().join("old.c"), old).unwrap();
        fs::write(case.path().join("new.c"), new).unwrap();
        let dir = common::pair_repo(case.path());
        let receipts = [(); 2].map(|()| {
            let outcome = only_outcome(dir.path(), &common::check_built(dir.path(), "gcc -std=c11 -O2 -Wall"));
            assert_eq!(outcome["outcome"], "unknown", "{outcome:#}");
            let reason = outcome["reason"].as_str().unwrap();
            assert!(reason.contains(has) && !reason.contains("shipm-"), "{reason}");
            fs::read(dir.path().join("out/receipt.json")).unwrap()
        });
        assert_eq!(receipts[0], receipts[1]);
    }
}

#[test]
fn struct_param() {
    run_case("struct_param");
}

#[test]
fn utf8_truncated() {
    run_case("utf8_truncated");
}

#[test]
fn struct_by_value() {
    run_case("struct_by_value");
}

/// The receipt's one function and the report, after a check of `case`.
fn checked_case(case: &str) -> (Value, String) {
    let dir = fixture_repo(case);
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let report = fs::read_to_string(dir.path().join("out/report.md")).unwrap();
    (receipt(dir.path())["functions"][0].clone(), report)
}

#[test]
fn differences_show_both_values() {
    run_case("buffer_and_global");
    let (f, report) = checked_case("buffer_and_global");
    let differences = f["outcome"]["differences"].as_array().unwrap();
    let checks: Vec<&str> = differences.iter().map(|d| d["check"].as_str().unwrap()).collect();
    assert_eq!(checks, ["shipm.param.out", "shipm.global.head"], "{f:#}");
    for (d, digits) in differences.iter().zip([16, 4]) {
        assert_eq!((d["old"].as_str().unwrap().len(), d["new"].as_str().unwrap().len()), (digits, digits), "{d}");
        assert_ne!(d["old"], d["new"]);
    }
    let head = serde_json::json!([{ "name": "head", "c_type": "uint16_t", "base_type": "unsigned short int" }]);
    assert_eq!(f["globals"], head, "{f:#}");
    // The solver picks the values; the words around them are the report's.
    let line = report.lines().find(|l| l.starts_with("- `put` in ")).unwrap();
    assert!(line.contains(": `out[") && line.contains("; `head` ends as `"), "{line}");
    assert!(line.contains(" It starts from `head = ") && report.contains("- `head` at the start = `"), "{report}");

    // The calls a version made are results too.
    run_case("calls_outside");
    let (f, report) = checked_case("calls_outside");
    let calls = &f["outcome"]["differences"][0];
    assert!(calls["old"].as_str().unwrap().starts_with("send_byte("), "{f:#}");
    assert_eq!(f["stand_in_types"]["send_byte"]["arguments"], serde_json::json!(["int", "unsigned char"]));
    assert!(report.contains(": call 1 is `send_byte("), "{report}");
}

#[test]
fn positions_name_the_source_file() {
    // A crash inside memcpy is the project's call to it.
    run_case("crash_in_library");
    let (f, report) = checked_case("crash_in_library");
    let want = "AddressSanitizer: stack-buffer-overflow in memcpy, called from copy_name (src/case.c:10)";
    assert_eq!(f["outcome"]["sanitizer"], want, "{f:#}");
    let end = serde_json::json!({ "check": "shipm.end", "old": "returned", "new": want });
    assert_eq!(f["outcome"]["differences"][0], end, "{f:#}");
    assert!(report.contains(&format!("the new version fails `{want}` for `n = ")), "{report}");

    // A line of a header is that header's; the old version's place is its own.
    let source =
        |above: &str| format!("{above}#include \"../include/table.h\"\n\nint at(int i)\n{{\n  return get(i);\n}}\n");
    let header = "static int table[8];\n\nstatic int get(int i)\n{\n  return table[i];\n}\n";
    let dir = repo_with_files(&[
        ("src/a.c", &source(""), &source("").replace("get(i)", "get(i + 0)")),
        ("include/table.h", header, header),
        ("src/b.c", "int f(int a)\n{\n  return a + 1;\n}\n", "\n\nint f(int a)\n{\n  return 1 + a;\n}\n"),
    ]);
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let r = receipt(dir.path());
    let sanitizer = r["functions"][0]["outcome"]["sanitizer"].as_str().unwrap();
    assert!(sanitizer.ends_with("(include/table.h:5)"), "{r:#}");
    let end = &r["functions"][1]["outcome"]["differences"][0];
    let [old, new] = [&end["old"], &end["new"]].map(|end| end.as_str().unwrap_or_default());
    assert!(old.ends_with("(src/b.c:3)") && new.ends_with("(src/b.c:5)"), "{r:#}");
    let report = fs::read_to_string(dir.path().join("out/report.md")).unwrap();
    assert!(report.contains("- how the run ends: `UndefinedBehaviorSanitizer: signed integer overflow"), "{report}");
}

#[test]
fn print_empty_bin() {
    run_case("print_empty_bin");
}

#[test]
fn crash_needs_stand_in() {
    run_case("crash_needs_stand_in");
}

#[test]
fn line_macro() {
    // A refactor moves a logging call: __LINE__ differs, the behaviour does not.
    run_case("line_macro");
}

#[test]
fn struct_holds_pointer() {
    // The new copy reads through s.p, which holds arbitrary bytes: its crash
    // says nothing about a real caller's pointer.
    run_case("struct_holds_pointer");
}

#[test]
fn param_added() {
    // The old copy cannot be called with the new parameter list.
    run_case("param_added");
}

#[test]
fn global_type_changed() {
    run_case("global_type_changed");
}

#[test]
fn struct_layout_changed() {
    // Same text in the signature, a different struct behind it.
    run_case("struct_layout_changed");
}

/// A fixture repository with files git does not track written into it.
fn fixture_repo_with(case: &str, untracked: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = fixture_repo(case);
    for (path, text) in untracked {
        let file = dir.path().join("repo").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    dir
}

/// The one function's outcome, after a check that finished.
fn only_outcome(dir: &Path, out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    receipt(dir)["functions"][0]["outcome"].clone()
}

#[test]
fn untracked_files_of_the_checkout_stay_out_of_the_sandbox() {
    // The head version includes a file the user's checkout holds and git
    // does not track; with -I. it was there to read, and the old sandbox let
    // it in (the function returned the file's 42).
    let dir = fixture_repo_with("reads_dotenv", &[(".env", "42\n")]);
    let outcome = only_outcome(dir.path(), &shipm_check(dir.path(), &["--cflags", "-std=c11 -I."]));
    assert_eq!(outcome["outcome"], "unknown", "{outcome:#}");
    assert!(outcome["reason"].as_str().unwrap().contains(".env: No such file"), "{outcome:#}");
}

#[test]
fn headers_the_build_generated_are_still_found() {
    // config.h beside the sources (an in-source configure) and version.h in
    // a build folder: neither is in a fresh worktree.
    let dir = fixture_repo_with(
        "generated_header",
        &[("config.h", "#define LIMIT 10\n"), ("build/gen/version.h", "#define VERSION 3\n")],
    );
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11 -I. -Ibuild/gen"]);
    let outcome = only_outcome(dir.path(), &out);
    assert_eq!(outcome["outcome"], "changed", "{outcome:#}");
}

#[test]
fn a_difference_only_at_negative_lengths_is_named_in_the_limits() {
    // The new version no longer refuses a negative len. The harness holds a
    // signed length at or above 0, so the check reads "same"; the receipt
    // must say that negative lengths were not tried.
    let dir = fixture_repo("negative_length");
    let outcome = only_outcome(dir.path(), &shipm_check(dir.path(), &["--cflags", "-std=c11"]));
    assert_eq!(outcome["outcome"], "same", "{outcome:#}");
    let limits = receipt(dir.path())["limits"].to_string();
    assert!(limits.contains("a negative length is not tried"), "{limits}");
}

#[test]
fn a_change_only_to_a_header_is_named() {
    let dir = fixture_repo("comment_only");
    let repo = dir.path().join("repo");
    let commit = |text: &str, message: &str| {
        fs::create_dir_all(repo.join("include")).unwrap();
        fs::write(repo.join("include/limits.h"), text).unwrap();
        for args in [vec!["add", "include/limits.h"], vec!["commit", "-q", "-m", message]] {
            assert!(Command::new("git").arg("-C").arg(&repo).args(&args).status().unwrap().success());
        }
    };
    commit("#define LIMIT 10\n", "header");
    commit("#define LIMIT 11\n", "header changed");
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let report = fs::read_to_string(dir.path().join("out/report.md")).unwrap();
    let first = report.lines().next().unwrap();
    assert!(first.ends_with(": no function in a `.c` file changed; 1 changed header not checked."), "{report}");
    assert!(report.contains("- `include/limits.h`: a changed header, not checked"), "{report}");
    assert_eq!(receipt(dir.path())["unchecked_headers"], serde_json::json!(["include/limits.h"]));
}

#[test]
fn only_compares_the_one_function_named() {
    let dir = fixture_repo("off_by_one");
    let opts = |name: &str| shipm::check::Options {
        repo: dir.path().join("repo"),
        range: "HEAD~1..HEAD".into(),
        compile_commands: None,
        cflags: Some("-std=c11".into()),
        cc: None,
        bounds: shipm::harness::Bounds::default(),
        time_cap: std::time::Duration::from_secs(120),
        run_cap: std::time::Duration::from_secs(600),
        only: Some(shipm::receipt::FunctionRef { path: "src/case.c".into(), name: name.into() }),
    };
    let checked = shipm::check::check(&opts("clamp_index"), &mut |_| {}).unwrap();
    assert_eq!(checked.receipt.functions.len(), 1);
    let checked = shipm::check::check(&opts("another"), &mut |_| {}).unwrap();
    assert!(checked.receipt.functions.is_empty());
}

#[test]
fn receipt_is_deterministic() {
    let dir = fixture_repo("off_by_one");
    let first = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(first.status.code(), Some(0));
    let bytes = fs::read(dir.path().join("out/receipt.json")).unwrap();
    let second = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(bytes, fs::read(dir.path().join("out/receipt.json")).unwrap());
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.ends_with("}\n"));
    assert!(!text.contains(dir.path().to_str().unwrap()), "no absolute paths in the receipt");
    assert!(!text.contains("/tmp/"), "no temporary folders in the receipt");
}

#[test]
fn fail_on_change_exits_3() {
    let dir = fixture_repo("off_by_one");
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11", "--fail-on-change"]);
    assert_eq!(out.status.code(), Some(3), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(dir.path().join("out/receipt.json").exists());
}

#[test]
fn missing_tools_exit_2_without_receipt() {
    let dir = fixture_repo("off_by_one");
    let out = Command::new(SHIPM)
        .args(["check", "HEAD~1..HEAD", "--cflags", "-std=c11", "--repo"])
        .arg(dir.path().join("repo"))
        .arg("--out")
        .arg(dir.path().join("out"))
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(shipm::tools::PINNED_CBMC), "{stderr}");
    assert!(!dir.path().join("out/receipt.json").exists());
}

#[test]
fn a_sandbox_that_cannot_start_exits_2_without_receipt() {
    // What bubblewrap does where unprivileged user namespaces are off (a
    // stock Ubuntu 24.04 desktop, a container): each run fails at once.
    // That is a broken setup, not a receipt of "unknown" for every function.
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture_repo("off_by_one");
    let fake = dir.path().join("fake-bin");
    fs::create_dir_all(&fake).unwrap();
    let bwrap = fake.join("bwrap");
    fs::write(&bwrap, "#!/bin/sh\necho 'bwrap: setting up uid map: Permission denied' >&2\nexit 1\n").unwrap();
    fs::set_permissions(&bwrap, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap());
    let out = Command::new(SHIPM)
        .args(["check", "HEAD~1..HEAD", "--cflags", "-std=c11", "--repo"])
        .arg(dir.path().join("repo"))
        .arg("--out")
        .arg(dir.path().join("out"))
        .env("PATH", path)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("bubblewrap cannot create a sandbox"), "{stderr}");
    assert!(stderr.contains("setting up uid map: Permission denied"), "{stderr}");
    assert!(!dir.path().join("out/receipt.json").exists());
}

#[test]
fn bad_range_exits_2() {
    let dir = fixture_repo("off_by_one");
    let out = Command::new(SHIPM)
        .args(["check", "no-such-rev..HEAD", "--cflags", "-std=c11", "--repo"])
        .arg(dir.path().join("repo"))
        .arg("--out")
        .arg(dir.path().join("out"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn typedef_values_read_as_their_type() {
    // u32 stands for unsigned int: the step below 0 is 4294967295, not -1.
    let dir = fixture_repo("typedef_unsigned");
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(only_outcome(dir.path(), &out)["outcome"], "changed");
    let r = receipt(dir.path());
    let f = &r["functions"][0];
    assert_eq!(f["return_base_type"], "unsigned int", "{r:#}");
    assert_eq!(f["parameters"][0]["base_type"], "unsigned int", "{r:#}");
    let report = fs::read_to_string(dir.path().join("out/report.md")).unwrap();
    assert!(report.contains("for `x = 0`: the old version returns `0`, the new one `4294967295`."), "{report}");
}

/// A two-commit repository whose second commit changes each of `files`
/// (path, old text, new text), inside a folder that also holds `out/`.
fn repo_with_files(files: &[(&str, &str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git").args(args).current_dir(&repo).status().unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "shipm-test"]);
    git(&["config", "user.email", "shipm-test@example.invalid"]);
    for (round, message) in ["old", "new"].iter().enumerate() {
        for (path, old, new) in files {
            let file = repo.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, if round == 0 { old } else { new }).unwrap();
        }
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", message]);
    }
    dir
}

#[test]
fn every_file_a_range_changes_is_checked() {
    // Two files, each with its own f: both are compared, each under its own
    // path, and each harness keeps its own file.
    let dir = repo_with_files(&[
        (
            "src/a.c",
            "static unsigned f(unsigned x) { return x; }\nunsigned use_a(unsigned x) { return f(x); }\n",
            "static unsigned f(unsigned x) { return x + 1u; }\nunsigned use_a(unsigned x) { return f(x); }\n",
        ),
        ("lib/a.c", "unsigned f(unsigned x) { return x * 2u; }\n", "unsigned f(unsigned x) { return x + x; }\n"),
    ]);
    let out = shipm_check(dir.path(), &["--cflags", "-std=c11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let r = receipt(dir.path());
    let seen: Vec<(String, String, String)> = r["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
            (s(&f["path"]), s(&f["name"]), s(&f["outcome"]["outcome"]))
        })
        .collect();
    let want = [("lib/a.c", "f", "same"), ("src/a.c", "f", "changed")]
        .map(|(p, n, o)| (p.to_string(), n.to_string(), o.to_string()))
        .to_vec();
    assert_eq!(seen, want, "{r:#}");
    for file in ["lib/a.c--f.c", "src/a.c--f.c"] {
        let text = fs::read_to_string(dir.path().join("out/harness").join(file)).unwrap();
        assert!(text.contains("differential harness for f"), "{file}: {text}");
    }
}

#[test]
fn asserts_precondition() {
    // Both versions assert the same precondition: the inputs that fail it
    // end both in the same abort, and the rest are compared.
    run_case("asserts_precondition");
}

#[test]
fn assert_added() {
    // An input the old version takes now fails an assert.
    run_case("assert_added");
}

#[test]
fn assert_removed() {
    // An input that failed the old version's assert now returns.
    run_case("assert_removed");
}

#[test]
fn noreturn_added() {
    // The new version calls a function that does not return where the old
    // one returned -1: its run ends there.
    run_case("noreturn_added");
}

#[test]
fn noreturn_shared() {
    // Both versions call fatal() for a bad index: nothing after it runs, so
    // the read past the table is never reached.
    run_case("noreturn_shared");
}

#[test]
fn exit_shared() {
    // Both versions refuse a negative number with the same exit(2).
    run_case("exit_shared");
}

#[test]
fn abort_never_reached() {
    // A default branch that cannot be taken: an ending no input reaches
    // costs nothing, and neither does the exit in another function.
    run_case("abort_never_reached");
}

#[test]
fn long_loop_shared() {
    // The loop passes every bound, and the input that does is replayed:
    // both versions end, and alike.
    run_case("long_loop_shared");
}

#[test]
fn fixes_endless_loop() {
    run_case("fixes_endless_loop");
}
