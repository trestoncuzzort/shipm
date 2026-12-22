//! The evaluation: its case files, how an outcome is judged, the results
//! file and its shards, and the tables made from it.
use std::fs;
use std::path::{Path, PathBuf};

use shipm::eval::{
    self, full_report, headline, load_cases, merge, overview, packages, with_results, Case, CaseResult, CommitCase,
    Evaluation, Expect, NamedCase, PairCase, Shard, Verdict,
};
use shipm::harness::Bounds;
use shipm::model::Outcome;
use shipm::receipt::Tools;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// The case files.

#[test]
fn every_case_in_the_repository_can_be_run() {
    let cases = load_cases(&root().join("evals/cases"), &[]).unwrap_or_else(|e| panic!("{e:#}"));
    let names = |set: &str| -> Vec<&str> { cases.iter().filter(|c| c.set == set).map(|c| c.name.as_str()).collect() };
    // These two sets are closed; the others grow.
    assert_eq!(names("fixes-dev"), ["json-c", "libuv", "msgpack-c"]);
    assert_eq!(
        names("refactors"),
        [
            "c-ares-dns-flags-arevalid",
            "c-ares-log2",
            "libuv-inet-pton6",
            "zlib-ng-adler32-combine",
            "zlib-ng-crc32-braid"
        ]
    );
    for c in &cases {
        assert!(c.case.file().ends_with(".c"), "{}: {}", c.id(), c.case.file());
        if let Case::Commit(commit) = &c.case {
            assert!(!commit.build.is_empty(), "{}", c.id());
        }
        if c.set == "refactors" {
            assert_eq!(c.case.expect(), Expect::Same, "{}", c.id());
        }
    }
}

const REPO: &str = "https://github.com/o/r";

/// A commit case with `line` in place of the line for the same field.
fn commit_case(line: &str) -> String {
    let field = line.split(" = ").next().unwrap();
    let mut text = format!("{line}\n");
    for (name, value) in [
        ("repo", format!("'{REPO}'")),
        ("pull_request", format!("'{REPO}/pull/7'")),
        ("base", format!("'{}'", "a".repeat(40))),
        ("head", format!("'{}'", "b".repeat(40))),
        ("file", "'src/f.c'".into()),
        ("function", "'f'".into()),
        ("build", "['true']".into()),
        ("expect", "'changed'".into()),
    ] {
        if name != field && !(field == "commit" && name == "pull_request") {
            text.push_str(&format!("{name} = {value}\n"));
        }
    }
    text
}

#[test]
fn a_commit_case_may_name_packages_and_a_commit() {
    let case = CommitCase::parse(&commit_case("apt = ['meson', 'libglib2.0-dev', 'g++-13']")).unwrap();
    assert_eq!(case.apt, ["meson", "libglib2.0-dev", "g++-13"]);
    assert_eq!(case.compile_commands, "build/compile_commands.json");
    let link = format!("{REPO}/commit/{}", "b".repeat(40));
    let case = CommitCase::parse(&commit_case(&format!("commit = '{link}'"))).unwrap();
    assert_eq!((case.commit.as_deref(), case.pull_request), (Some(link.as_str()), None));
}

#[test]
fn a_commit_case_that_could_reach_outside_its_project_is_refused() {
    // The runner clones `repo`, installs `apt` and checks out `base` with
    // the network, so no field may name another host, a path or an option.
    assert!(CommitCase::parse(&commit_case("function = 'f'")).is_ok());
    let sha = "b".repeat(40);
    for (line, why) in [
        ("repo = 'file:///etc'".to_string(), "repo"),
        ("repo = '--upload-pack=touch x'".into(), "repo"),
        ("repo = 'https://github.com/o/r/../x'".into(), "repo"),
        ("repo = 'https://evil.example/o/r'".into(), "repo"),
        ("pull_request = 'https://github.com/x/y/pull/1'".into(), "pull_request"),
        (format!("pull_request = '{REPO}/pull/1x'"), "pull_request"),
        ("base = '--orphan'".into(), "base"),
        ("head = 'main'".into(), "head"),
        (format!("commit = 'https://github.com/x/y/commit/{sha}'"), "commit"),
        (format!("commit = '{REPO}/commit/{}'", "c".repeat(40)), "commit"),
        ("apt = ['--allow-downgrades']".into(), "apt"),
        ("apt = ['meson ninja']".into(), "apt"),
        ("apt = ['./local.deb']".into(), "apt"),
        // apt reads a final `-` as "remove this package".
        ("apt = ['bubblewrap-']".into(), "apt"),
        ("function = 'f(void)'".into(), "function"),
        ("file = '/etc/passwd'".into(), "file"),
        ("compile_commands = '../compile_commands.json'".into(), "compile_commands"),
        ("expect = 'differs'".into(), "expect"),
        ("expected = 'changed'".into(), "expected"),
    ] {
        let err = CommitCase::parse(&commit_case(&line)).expect_err(&line);
        assert!(format!("{err:#}").contains(why), "{line}: {err:#}");
    }
    let both = format!("{}commit = '{REPO}/commit/{sha}'\n", commit_case("function = 'f'"));
    assert!(CommitCase::parse(&both).is_err(), "one link, so that it is clear which one the case is about");
}

#[test]
fn a_pair_case_is_checked_too() {
    let case = |line: &str| {
        let field = line.split(" = ").next().unwrap();
        let rest = [("function", "'f'"), ("expect", "'changed'"), ("source", "'https://example.org/f'")];
        let rest = rest.iter().filter(|(name, _)| *name != field).map(|(name, value)| format!("{name} = {value}\n"));
        PairCase::parse(&format!("{line}\n{}", rest.collect::<String>()))
    };
    let pair = case("function = 'f'").unwrap();
    assert_eq!((pair.expect, pair.cflags.as_str()), (Expect::Differs, "-std=c11"));
    assert_eq!(case("expect = 'same'").unwrap().expect, Expect::Same);
    for line in [
        "expect = 'changed_old_crashes'",
        "source = 'file:///x'",
        "source = 'https://x/) <img>'",
        "cflags = '@/etc/passwd'",
        "cflags = '-DX=\"$(id)\"'",
        "function = 'f g'",
        "build = ['true']",
    ] {
        assert!(case(line).is_err(), "{line}");
    }
}

/// A folder of cases: each file's path in it, and its text.
fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

const PAIR: &str = "function = 'f'\nexpect = 'same'\nsource = 'https://example.org/f'\n";

fn ids(cases: &[NamedCase]) -> Vec<String> {
    cases.iter().map(NamedCase::id).collect()
}

#[test]
fn a_folder_of_sets_or_one_set_can_be_run() {
    let commit = commit_case("function = 'f'");
    let dir = folder(&[
        ("README.md", "not a set"),
        ("two/b.toml", &commit),
        ("two/a/case.toml", PAIR),
        ("two/a/old.c", ""),
        ("two/a/new.c", ""),
        ("two/left-out.md", "not a case"),
        ("one/c.toml", &commit),
    ]);
    assert_eq!(ids(&load_cases(dir.path(), &[]).unwrap()), ["one/c", "two/a", "two/b"]);
    assert_eq!(ids(&load_cases(dir.path(), &["two".into()]).unwrap()), ["two/a", "two/b"]);
    assert_eq!(ids(&load_cases(&dir.path().join("one"), &[]).unwrap()), ["one/c"]);
    assert!(load_cases(dir.path(), &["three".into()]).is_err());
}

#[test]
fn a_case_is_never_left_out_silently() {
    let commit = commit_case("function = 'f'");
    for files in [
        vec![("s/a.toml", commit.as_str()), ("s/b/old.c", ""), ("s/b/new.c", "")],
        vec![("s/b/case.toml", PAIR), ("s/b/old.c", "")],
        vec![("s/Big.toml", commit.as_str())],
        vec![("s/a.toml", commit.as_str()), ("s/a/case.toml", PAIR), ("s/a/old.c", ""), ("s/a/new.c", "")],
        vec![("s/a.toml", commit.as_str()), ("empty/notes.md", "")],
    ] {
        assert!(load_cases(folder(&files).path(), &[]).is_err(), "{files:?}");
    }
}

#[test]
fn shards_hold_every_case_once() {
    let cases: Vec<u32> = (0..17).collect();
    let shards: Vec<Vec<u32>> = (1..=5).map(|index| Shard { index, count: 5 }.take(cases.clone())).collect();
    assert_eq!(shards[1], [1, 6, 11, 16]);
    let mut all: Vec<u32> = shards.concat();
    all.sort();
    assert_eq!(all, cases);
    assert_eq!("2/5".parse(), Ok(Shard { index: 2, count: 5 }));
    for wrong in ["0/5", "6/5", "5", "a/b", "1/0"] {
        assert!(wrong.parse::<Shard>().is_err(), "{wrong}");
    }
}

#[test]
fn a_shards_packages_are_listed_once_each() {
    let (one, two) = (commit_case("apt = ['meson', 'libz-dev']"), commit_case("apt = ['meson']"));
    let dir = folder(&[("s/a.toml", &one), ("s/b.toml", &two)]);
    let cases = load_cases(dir.path(), &[]).unwrap();
    assert_eq!(packages(&cases).into_iter().collect::<Vec<_>>(), ["libz-dev", "meson"]);
}

// What counts as right.

fn changed(old_crashes: bool) -> Outcome {
    Outcome::Changed {
        checks: vec![],
        inputs: vec![],
        old_return_hex: None,
        new_return_hex: None,
        old_crashes,
        differences: vec![],
    }
}

#[test]
fn each_expectation_says_which_outcomes_are_right_and_which_are_false_alarms() {
    let outcomes = [
        ("same", Outcome::Same { bounded: false, reason: None }),
        (
            "both_misbehave",
            Outcome::BothMisbehave { inputs: vec![], sanitizer: "x".into(), differences: vec![], reason: None },
        ),
        ("changed", changed(false)),
        ("changed, old crashes", changed(true)),
        ("new_crash", Outcome::NewCrash { inputs: vec![], sanitizer: "x".into(), differences: vec![] }),
        ("conditional", Outcome::Conditional { checks: vec![], inputs: vec![], differences: vec![] }),
        ("unknown", Outcome::Unknown { reason: "time cap".into() }),
    ];
    for (expect, right, false_alarms) in [
        // A fix can have inputs that crash the old version and inputs that
        // only get another result; either one shows it.
        (Expect::Changed, vec!["changed", "changed, old crashes"], vec![]),
        (Expect::ChangedOldCrashes, vec!["changed", "changed, old crashes"], vec![]),
        (Expect::Differs, vec!["changed", "changed, old crashes", "new_crash"], vec![]),
        (
            Expect::Same,
            vec!["same", "both_misbehave"],
            vec!["changed", "changed, old crashes", "new_crash", "conditional"],
        ),
    ] {
        for (name, outcome) in &outcomes {
            assert_eq!(expect.matches(outcome), right.contains(name), "{expect:?} {name}");
            assert_eq!(expect.false_alarm(outcome), false_alarms.contains(name), "{expect:?} {name}");
        }
    }
}

// Results.

fn result(id: &str, expect: Expect, outcome: &str, verdict: Verdict) -> CaseResult {
    let (set, case) = id.split_once('/').unwrap();
    CaseResult {
        set: set.into(),
        case: case.into(),
        link: format!("https://github.com/o/{case}/pull/1"),
        file: "a.c".into(),
        function: "f".into(),
        expect,
        outcome: outcome.into(),
        bounded: false,
        reason: None,
        finding: None,
        old_crashed: None,
        verdict,
        repeated: None,
        second_answer: None,
        seconds: 3,
    }
}

fn evaluation(results: Vec<CaseResult>) -> Evaluation {
    Evaluation {
        schema: eval::SCHEMA.into(),
        commit: Some("c".repeat(40)),
        run_url: Some("https://github.com/o/shipm/actions/runs/42".into()),
        tools: vec![Tools { shipm: "0.1.0".into(), cbmc: "6.11.0".into(), cc: "gcc 13".into() }],
        bounds: Bounds::default(),
        time_cap: 600,
        run_cap: 1800,
        cases: results.len(),
        cases_sha256: "d".repeat(64),
        shards: 1,
        shard: None,
        results,
    }
}

#[test]
fn the_overview_counts_each_kind_of_answer_apart() {
    use Expect::{Changed, Differs, Same};
    let mut miss = result("pairs/a", Differs, "unknown", Verdict::Miss);
    miss.reason = Some("unsupported type: parameter p: struct s *\nmore".into());
    let mut broken = result("fixes/b", Changed, "not_run", Verdict::NotRun);
    broken.reason = Some("`meson setup build` failed; its output ends:\nchecking\nno | such `tool`".into());
    let mut alarm = result("pairs/d", Same, "changed", Verdict::FalseAlarm);
    alarm.finding = Some("the return value differs for `x = 1 | 2`.".into());
    let mut bounded = result("pairs/e", Same, "same", Verdict::Match);
    bounded.bounded = true;
    let eval = evaluation(vec![
        result("fixes/a", Changed, "changed", Verdict::Match),
        broken,
        result("fixes-dev/x", Changed, "changed", Verdict::Match),
        miss,
        result("pairs/b", Differs, "same", Verdict::Miss),
        result("pairs/c", Differs, "conditional", Verdict::Miss),
        alarm,
        bounded,
    ]);
    let text = overview(&eval);
    // The development set is in no total, and a case that did not run is
    // neither found nor missed.
    assert_eq!(
        headline(&eval),
        "Of 4 changes that alter what a function does, shipm found 1. \
         Of 2 changes that keep what a function does, shipm judged 1 the same and raised 1 false alarm."
    );
    // `both_misbehave` is right where nothing changed, and is not counted as `same`.
    let alike = evaluation(vec![
        result("pairs/e", Same, "same", Verdict::Match),
        result("pairs/f", Same, "both_misbehave", Verdict::Match),
        result("pairs/g", Same, "unknown", Verdict::Miss),
    ]);
    assert_eq!(
        headline(&alike),
        "Of 3 changes that keep what a function does, shipm judged 1 the same, found both versions failing alike in 1 \
         and raised 0 false alarms."
    );
    for line in [
        "| `fixes` | a difference | 2 | 1 | 1 | - | - | 0 | 0 | 0 |",
        "| `fixes-dev` | a difference | 1 | 0 | 1 | - | - | 0 | 0 | 0 |",
        "| `pairs` | a difference | 3 | 0 | 0 | - | - | 1 | 1 | 1 |",
        "| `pairs` | no difference | 2 | 0 | 1 | - | 1 | 0 | - | 0 |",
        "| **all but `-dev`** | a difference | 5 | 1 | 1 | - | - | 1 | 1 | 1 |",
        "| **all but `-dev`** | no difference | 2 | 0 | 1 | - | 1 | 0 | - | 0 |",
        "Reasons for `unknown`, over all sets: `unsupported type` 1.",
        "- [pairs/d](https://github.com/o/d/pull/1), `f`: changed: the return value differs for `x = 1 \\| 2`.",
        "- [pairs/b](https://github.com/o/b/pull/1), `f`: same",
        "- [fixes/b](https://github.com/o/b/pull/1), `f`: not run: `'meson setup build' failed; its output ends:` `checking / no \\| such 'tool'`",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}\n\n{text}");
    }
    let every = full_report(&eval);
    for line in [
        "| [a](https://github.com/o/a/pull/1) | `f` | changed or new_crash | unknown: `unsupported type: parameter p: struct s *` | no | 3 |",
        "| [d](https://github.com/o/d/pull/1) | `f` | same | changed: the return value differs for `x = 1 \\| 2`. | no: false alarm | 3 |",
        "| [e](https://github.com/o/e/pull/1) | `f` | same | same (bounded) | yes | 3 |",
    ] {
        assert!(every.lines().any(|l| l == line), "{line}\n\n{every}");
    }
}

#[test]
fn a_crash_fix_found_without_its_crash_is_found_and_counted_apart() {
    let fix = |id: &str, expect, old_crashed| CaseResult {
        old_crashed: Some(old_crashed),
        ..result(id, expect, "changed", Verdict::Match)
    };
    let eval = evaluation(vec![
        fix("fixes/a", Expect::ChangedOldCrashes, true),
        fix("fixes/b", Expect::ChangedOldCrashes, false),
        // Not labelled as removing a crash, so not in the count.
        fix("fixes/c", Expect::Changed, true),
        result("fixes/d", Expect::ChangedOldCrashes, "unknown", Verdict::Miss),
    ]);
    let text = overview(&eval);
    let row = "| `fixes` | a difference | 4 | 0 | 3 | 1 of 2 | - | 1 | 0 | 0 |";
    assert!(text.lines().any(|l| l == row), "{text}");

    let json = eval.to_json().unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["crash_fixes"], serde_json::json!({"found": 2, "old_crash_shown": 1}));
    let dir = folder(&[
        ("results.json", &json),
        ("edited.json", &json.replace("\"old_crash_shown\": 1", "\"old_crash_shown\": 2")),
    ]);
    assert_eq!(Evaluation::load(&dir.path().join("results.json")).unwrap(), eval);
    assert!(Evaluation::load(&dir.path().join("edited.json")).is_err());
}

#[test]
fn the_overview_says_how_often_a_second_check_agreed() {
    let mut eval = evaluation(vec![
        result("s/a", Expect::Same, "same", Verdict::Match),
        result("s/b", Expect::Same, "unknown", Verdict::Miss),
    ]);
    assert!(overview(&eval).contains("Each case was checked once."));
    eval.results[0].repeated = Some(true);
    eval.results[1].repeated = Some(false);
    eval.results[1].reason = Some("time cap; no difference up to unwind 2".into());
    eval.results[1].second_answer = Some("unknown: time cap; no difference up to unwind 4".into());
    let text = overview(&eval);
    assert!(text.contains("1 of 2 receipts came out the same, byte for byte."), "{text}");
    assert!(text.contains("Receipts that differed between the two checks:\n\n- [s/b]"), "{text}");
    assert!(text.contains("the second time `unknown: time cap; no difference up to unwind 4`\n"), "{text}");
    assert!(
        text.contains("over all sets: `time cap` 1."),
        "how far a capped check got is no reason of its own: {text}"
    );
}

/// `whole` as `count` shards would have written it.
fn split(whole: &Evaluation, count: u32) -> Vec<Evaluation> {
    let part = |index| Evaluation {
        shards: count,
        shard: Some(index),
        results: Shard { index, count }.take(whole.results.clone()),
        ..whole.clone()
    };
    (1..=count).map(part).collect()
}

#[test]
fn merged_shards_are_the_whole_run_or_nothing() {
    let case = |name: &str| result(&format!("s/{name}"), Expect::Same, "same", Verdict::Match);
    let whole = evaluation(["a", "b", "c", "d", "e"].map(case).to_vec());
    let mut shards = split(&whole, 3);
    shards.reverse();
    assert_eq!(merge(shards).unwrap(), Evaluation { shards: 3, ..whole.clone() });

    let refused = |change: &dyn Fn(&mut Vec<Evaluation>), why: &str| {
        let mut shards = split(&whole, 3);
        change(&mut shards);
        let err = format!("{:#}", merge(shards).unwrap_err());
        assert!(err.contains(why), "{why}: {err}");
    };
    refused(&|s| drop(s.remove(1)), "missing: 2");
    refused(&|s| s.push(s[0].clone()), "4 results files");
    refused(&|s| drop(s[2].results.pop()), "shard 3 stopped early: it has 0 of its 1 results");
    refused(&|s| s[1].time_cap = 60, "shard 2 is from another run");
    refused(&|s| s[1].cases_sha256 = "e".repeat(64), "shard 2 is from another run");
    refused(&|s| s[1].results[0] = s[0].results[0].clone(), "two shards ran s/a");
    // Runner images are renewed one machine at a time: another gcc is named,
    // not refused.
    let mut shards = split(&whole, 3);
    shards[2].tools[0].cc = "gcc 14".into();
    assert_eq!(merge(shards).unwrap().tools.len(), 2);
}

#[test]
fn the_results_block_is_replaced_and_nothing_else() {
    let eval = evaluation(vec![result("s/a", Expect::Same, "same", Verdict::Match)]);
    let page = "# Title\n\n<!-- results -->\nold 99\n<!-- /results -->\nafter\n";
    let text = with_results(page, &eval, "results.md").unwrap();
    assert!(
        text.starts_with("# Title\n\n<!-- results -->\n") && text.ends_with("<!-- /results -->\nafter\n"),
        "{text}"
    );
    assert!(!text.contains("old 99") && text.contains(&overview(&eval)), "{text}");
    assert_eq!(with_results(&text, &eval, "results.md").unwrap(), text);
    for page in ["no marks", "<!-- results -->\nno end", "<!-- results -->\n<!-- /results -->\n<!-- results -->\n"] {
        assert!(with_results(page, &eval, "results.md").is_err(), "{page}");
    }
}

#[test]
fn the_published_results_are_what_the_results_file_says() {
    // After `evals/results.json` changes: `shipm eval readme`.
    let evals = root().join("evals");
    let eval = Evaluation::load(&evals.join("results.json")).unwrap_or_else(|e| panic!("{e:#}"));
    let read = |name: &str| fs::read_to_string(evals.join(name)).unwrap();
    let page = read("README.md");
    assert!(with_results(&page, &eval, "results.md").unwrap() == page, "evals/README.md: run `shipm eval readme`");
    assert!(eval::every_case(&eval) == read("results.md"), "evals/results.md: run `shipm eval readme`");
}

// The program, on real cases. The clones come from this machine: git is told
// to read https://github.com/o/ from a folder here.
#[cfg(target_os = "linux")]
mod program {
    use std::process::{Command, Output};

    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"];
        let out = Command::new("git").current_dir(dir).args(who).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// `projects/r`, a repository whose second commit changes `f`, and a
    /// commit case for it whose build runs `build`.
    fn project(projects: &Path, build: &str) -> String {
        let repo = projects.join("r");
        if !repo.exists() {
            fs::create_dir_all(&repo).unwrap();
            git(&repo, &["init", "-q", "-b", "main"]);
            for (body, message) in [("x > 7", "old"), ("x > 8", "new")] {
                fs::write(repo.join("f.c"), format!("int f(int x)\n{{\n  return {body};\n}}\n")).unwrap();
                git(&repo, &["add", "f.c"]);
                git(&repo, &["commit", "-q", "-m", message]);
            }
        }
        let (base, head) = (git(&repo, &["rev-parse", "HEAD~1"]), git(&repo, &["rev-parse", "HEAD"]));
        format!(
            "repo = '{REPO}'\npull_request = '{REPO}/pull/1'\nbase = '{base}'\nhead = '{head}'\nfile = 'f.c'\n\
             function = 'f'\ncompile_commands = 'cc.json'\nexpect = 'changed'\nbuild = ['''{build}''']\n"
        )
    }

    const WRITE_DATABASE: &str = r#"printf '[{"directory":"%s","file":"f.c","command":"cc -c f.c"}]' "$PWD" > cc.json"#;

    fn shipm(projects: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_shipm"))
            .arg("eval")
            .args(args)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", format!("url.{}/.insteadOf", projects.display()))
            .env("GIT_CONFIG_VALUE_0", "https://github.com/o/")
            .output()
            .unwrap()
    }

    fn ok(out: Output) -> String {
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn two_shards_merge_into_what_one_run_gives() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let cases = dir.path().join("cases");
        for pair in ["clamp-off-by-one", "sum-reordered"] {
            let to = cases.join("pairs").join(pair);
            fs::create_dir_all(&to).unwrap();
            for file in ["case.toml", "old.c", "new.c"] {
                fs::copy(root().join("tests/fixtures/eval/pairs").join(pair).join(file), to.join(file)).unwrap();
            }
        }
        fs::create_dir_all(cases.join("fixes")).unwrap();
        for (name, build) in [
            ("found", WRITE_DATABASE),
            ("no-database", "true"),
            // As configure does it: errors that are none come first, and the
            // cause comes last, on either stream.
            (
                "no-tool",
                "echo 'checking for error.h... not found' >&2; seq -f 'checking %g' 20; \
                 echo 'error: no meson' >&2; echo 'Install it.'; echo; exit 3",
            ),
        ] {
            fs::write(cases.join("fixes").join(format!("{name}.toml")), project(&projects, build)).unwrap();
        }
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let (cases, whole, shards, merged) = (path("cases"), path("whole"), path("shards"), path("merged"));

        let said = ok(shipm(&projects, &[&cases, "--out", &whole, "--twice"]));
        assert_eq!(
            said,
            "Of 2 changes that alter what a function does, shipm found 2. \
             Of 1 change that keeps what a function does, shipm judged 1 the same and raised 0 false alarms.\n"
        );
        for k in ["1", "2"] {
            let (out, shard) = (format!("{shards}/{k}"), format!("{k}/2"));
            ok(shipm(&projects, &[&cases, "--out", &out, "--twice", "--shard", &shard]));
        }
        ok(shipm(&projects, &["merge", &shards, "--out", &merged]));

        let load = |out: &str| {
            let mut eval = Evaluation::load(&Path::new(out).join("results.json")).unwrap();
            eval.results.iter_mut().for_each(|r| r.seconds = 0);
            eval
        };
        let (one, two) = (load(&whole), load(&merged));
        assert_eq!(Evaluation { shards: 2, ..one.clone() }, two);

        let by_name = |id: &str| one.results.iter().find(|r| r.id() == id).unwrap_or_else(|| panic!("no {id}"));
        let clamp = by_name("pairs/clamp-off-by-one");
        assert_eq!((clamp.outcome.as_str(), clamp.verdict), ("changed", Verdict::Match));
        let finding = clamp.finding.as_deref().unwrap();
        assert!(finding.contains("`x = 101`"), "the finding shows the input: {finding}");
        assert_eq!(by_name("pairs/sum-reordered").outcome, "same");
        assert_eq!(by_name("fixes/found").verdict, Verdict::Match);
        for (id, why) in [
            ("fixes/no-tool", "\nchecking 20\nerror: no meson\nInstall it."),
            ("fixes/no-database", "wrote no cc.json"),
        ] {
            let r = by_name(id);
            assert_eq!((r.outcome.as_str(), r.verdict, r.repeated), ("not_run", Verdict::NotRun, None), "{id}");
            assert!(r.reason.as_deref().unwrap().contains(why), "{id}: {:?}", r.reason);
        }
        for r in one.results.iter().filter(|r| r.verdict != Verdict::NotRun) {
            assert_eq!(r.repeated, Some(true), "{}", r.id());
            let receipt = |out: &str| fs::read(Path::new(out).join(r.id()).join("receipt.json")).unwrap();
            assert_eq!(receipt(&whole), receipt(&merged), "{}", r.id());
        }

        let again = shipm(&projects, &[&cases, "--out", &whole]);
        assert_eq!(again.status.code(), Some(2), "a folder with results is not written over");
    }

    #[test]
    fn a_build_that_does_not_end_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let cases = dir.path().join("cases");
        fs::create_dir_all(&cases).unwrap();
        fs::write(cases.join("slow.toml"), project(&projects, "sleep 60")).unwrap();
        let out = dir.path().join("out");
        ok(shipm(&projects, &[cases.to_str().unwrap(), "--out", out.to_str().unwrap(), "--build-cap", "1"]));
        let eval = Evaluation::load(&out.join("results.json")).unwrap();
        assert_eq!(eval.results[0].verdict, Verdict::NotRun);
        assert_eq!(eval.results[0].reason.as_deref(), Some("`sleep 60` did not end in 1 seconds"));
    }
}
