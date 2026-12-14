//! The evaluation's case files, and how an outcome is matched against a
//! case's expectation.
use std::fs;
use std::path::Path;

use shipm::eval::{summary, Case, CaseResult, Expect};
use shipm::model::Outcome;

fn cases() -> Vec<(String, Case)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/cases");
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "toml") {
            let case = Case::load(&path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            out.push((path.file_stem().unwrap().to_string_lossy().into_owned(), case));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn every_case_names_what_the_runner_needs() {
    let cases = cases();
    let names: Vec<&str> = cases.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "c-ares-dns-flags-arevalid",
            "c-ares-log2",
            "json-c",
            "libuv",
            "libuv-inet-pton6",
            "msgpack-c",
            "zlib-ng-adler32-combine",
            "zlib-ng-crc32-braid"
        ]
    );
    let refactors = cases.iter().filter(|(_, c)| c.expect == Expect::Same).count();
    assert_eq!(refactors, 5, "fixes and refactors are both measured");
    for (name, c) in &cases {
        assert!(c.repo.starts_with("https://github.com/"), "{name}: {}", c.repo);
        assert!(c.pull_request.starts_with(&format!("{}/pull/", c.repo)), "{name}: {}", c.pull_request);
        for sha in [&c.base, &c.head] {
            assert!(sha.len() == 40 && sha.chars().all(|ch| ch.is_ascii_hexdigit()), "{name}: {sha}");
        }
        assert!(c.file.ends_with(".c"), "{name}: {}", c.file);
        assert!(!c.function.is_empty() && !c.build.is_empty(), "{name}");
    }
}

#[test]
fn a_misspelt_field_is_refused() {
    let text = "repo = 'https://github.com/o/r'\npull_request = 'https://github.com/o/r/pull/1'\n\
                base = 'a'\nhead = 'b'\nfile = 'f.c'\nfunction = 'f'\nbuild = []\nexpect = 'changed'\nexpected = 'changed'\n";
    let err = Case::parse(text).unwrap_err();
    assert!(format!("{err:#}").contains("expected"), "{err:#}");
}

fn changed(old_crashes: bool) -> Outcome {
    Outcome::Changed { checks: vec![], inputs: vec![], old_return_hex: None, new_return_hex: None, old_crashes }
}

#[test]
fn the_summary_counts_matches_and_links_each_fix() {
    let result = |case: &str, outcome: &str, reason: Option<&str>, matched: bool| CaseResult {
        case: case.into(),
        pull_request: format!("https://github.com/o/{case}/pull/1"),
        file: "a.c".into(),
        function: "f".into(),
        expect: Expect::Changed,
        outcome: outcome.into(),
        reason: reason.map(str::to_string),
        matched,
        false_alarm: false,
        seconds: 3,
    };
    let text = summary(&[
        result("one", "changed", None, true),
        result("two", "unknown", Some("unsupported type: parameter p: struct s *\nmore"), false),
    ]);
    assert!(text.starts_with("**shipm eval**: 1 of 2 merged fixes found as expected.\n"), "{text}");
    assert!(
        text.contains("| [one](https://github.com/o/one/pull/1) | `f` | changed | changed (yes) | 3 |\n"),
        "{text}"
    );
    assert!(text.contains("| unknown: unsupported type: parameter p: struct s * (no) |"), "{text}");
}

#[test]
fn an_expectation_matches_only_its_own_outcome() {
    assert!(Expect::Changed.matches(&changed(false)));
    assert!(!Expect::Changed.matches(&changed(true)));
    assert!(Expect::ChangedOldCrashes.matches(&changed(true)));
    assert!(!Expect::Changed.matches(&Outcome::Conditional { checks: vec![], inputs: vec![] }));
    assert!(!Expect::Changed.matches(&Outcome::Unknown { reason: "time cap".into() }));
}

#[test]
fn a_refactor_expects_same_and_any_finding_is_a_false_alarm() {
    // A refactor keeps what the function does: "same" (or both versions
    // failing alike) is right, a finding is a false alarm, and "unknown" is
    // neither.
    let same = Outcome::Same { bounded: false, reason: None };
    let both = Outcome::BothMisbehave { inputs: vec![], sanitizer: "x".into() };
    let crash = Outcome::NewCrash { inputs: vec![], sanitizer: "x".into() };
    let conditional = Outcome::Conditional { checks: vec![], inputs: vec![] };
    let unknown = Outcome::Unknown { reason: "time cap".into() };
    assert!(Expect::Same.matches(&same) && Expect::Same.matches(&both));
    for finding in [&changed(false), &changed(true), &crash, &conditional] {
        assert!(!Expect::Same.matches(finding));
        assert!(Expect::Same.false_alarm(finding));
    }
    assert!(!Expect::Same.matches(&unknown) && !Expect::Same.false_alarm(&unknown));
    assert!(!Expect::Changed.false_alarm(&changed(false)) && !Expect::Changed.false_alarm(&same));
    let text = "repo = 'https://github.com/o/r'\npull_request = 'https://github.com/o/r/pull/1'\n\
                base = '0000000000000000000000000000000000000000'\nhead = '1111111111111111111111111111111111111111'\n\
                file = 'f.c'\nfunction = 'f'\nbuild = []\nexpect = 'same'\n";
    assert_eq!(Case::parse(text).unwrap().expect, Expect::Same);
}

#[test]
fn the_summary_counts_false_alarms_on_refactors() {
    let result = |case: &str, expect: Expect, outcome: &str, matched: bool, false_alarm: bool| CaseResult {
        case: case.into(),
        pull_request: format!("https://github.com/o/{case}/pull/1"),
        file: "a.c".into(),
        function: "f".into(),
        expect,
        outcome: outcome.into(),
        reason: None,
        matched,
        false_alarm,
        seconds: 3,
    };
    let text = summary(&[
        result("fix", Expect::Changed, "changed", true, false),
        result("tidy", Expect::Same, "same", true, false),
        result("loop", Expect::Same, "changed", false, true),
    ]);
    assert!(
        text.starts_with(
            "**shipm eval**: 1 of 1 merged fixes found as expected. 1 of 2 refactors judged the same; 1 false alarm.\n"
        ),
        "{text}"
    );
    assert!(text.contains("| [tidy](https://github.com/o/tidy/pull/1) | `f` | same | same (yes) | 3 |\n"), "{text}");
    assert!(text.contains("| `f` | same | changed (no: false alarm) | 3 |\n"), "{text}");
}

#[test]
fn a_case_must_name_one_github_project_and_its_commits() {
    // The runner clones `repo` and checks out `base` with the network, so a
    // case names a GitHub project, its own pull request and two full SHAs.
    let case = |repo: &str, pr: &str, base: &str| {
        format!(
            "repo = '{repo}'\npull_request = '{pr}'\nbase = '{base}'\nhead = '{}'\nfile = 'src/f.c'\n\
             function = 'f'\nbuild = ['true']\nexpect = 'changed'\n",
            "b".repeat(40)
        )
    };
    let sha = "a".repeat(40);
    assert!(Case::parse(&case("https://github.com/o/r", "https://github.com/o/r/pull/7", &sha)).is_ok());
    for (repo, pr, base, why) in [
        ("file:///etc", "file:///etc/pull/1", sha.as_str(), "repo"),
        ("--upload-pack=touch x", "https://github.com/o/r/pull/1", sha.as_str(), "repo"),
        ("https://github.com/o/r/../x", "https://github.com/o/r/../x/pull/1", sha.as_str(), "repo"),
        ("https://evil.example/o/r", "https://evil.example/o/r/pull/1", sha.as_str(), "repo"),
        ("https://github.com/o/r", "https://github.com/x/y/pull/1", sha.as_str(), "pull_request"),
        ("https://github.com/o/r", "https://github.com/o/r/pull/1x", sha.as_str(), "pull_request"),
        ("https://github.com/o/r", "https://github.com/o/r/pull/1", "--orphan", "base"),
    ] {
        let err = Case::parse(&case(repo, pr, base)).expect_err(repo);
        assert!(format!("{err:#}").contains(why), "{repo} {pr} {base}: {err:#}");
    }
}
