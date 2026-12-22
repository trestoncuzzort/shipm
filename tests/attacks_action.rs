//! Attacks from the review before v0.2.0 on the half of the Action that
//! comments. The comment above each test says what the attacker does. `gh` is
//! a fake, first on `PATH`; no test touches the network.
#![cfg(unix)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::script;
use serde_json::{json, Value};
use shipm::harness::Bounds;
use shipm::receipt::{Receipt, Tools, LIMITS, SCHEMA};

/// The tip of `main`, the pull request's target.
const MAIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
/// What the author pushes while the result for `HEAD` is being posted.
const LATER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The tip of `develop`, a branch of the project that is ahead of `main`.
const DEVELOP: &str = "dddddddddddddddddddddddddddddddddddddddd";
/// `HEAD` merged into `develop`, and into `main`.
const INTO_DEVELOP: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const INTO_MAIN: &str = "ffffffffffffffffffffffffffffffffffffffff";
/// The artifact for pull request 7 to `main`, and what a mark calls `main`.
const RECEIPT: &str = "shipm-receipt-7-0d6e4079e36703eb.json";
const TARGET: &str = "0d6e4079e36703eb";
/// What a comment with the result of [`receipt`] says.
const RESULT: &str = "`src/ring.h`";

fn receipt(base: &str, head: &str) -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: base.into(),
        head: head.into(),
        tools: Tools { shipm: env!("CARGO_PKG_VERSION").into(), cbmc: "6.11.0".into(), cc: "gcc 13.3.0".into() },
        bounds: Bounds::default(),
        limits: LIMITS.iter().map(|l| l.to_string()).collect(),
        functions: vec![],
        added: vec![],
        removed: vec![],
        unchecked_headers: vec!["src/ring.h".into()],
        unchecked_files: vec![],
    }
}

/// Answers from the files beside it. Once a list of comments was read, the
/// files in `then/` take the place of those of the same name.
const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in
*"--method POST"*|*"--method PATCH"*)
  for last; do :; done
  sed 's/^{/{"id":90,"user":{"login":"github-actions[bot]","type":"Bot"},/' "$last" > "$here/one"
  { printf '['; cat "$here/one"; printf ']'; } > "$here/comments"
  cat "$here/one" ;;
*/comments*)
  cat "$here/comments"
  if [ -d "$here/then" ]; then mv "$here/then"/* "$here/"; rmdir "$here/then"; fi ;;
*/actions/runs/500) jq .workflow_run "$here/event" ;;
*/pulls/7*) cat "$here/pull" ;;
*/compare/*)
  range=${*##*/compare/} range=${range%%\?*}
  # The branch by its name is its newest commit.
  case "$range" in *...refs/heads/main) range=${range%refs/heads/main}$(cat "$here/tip") ;; esac
  cat "$here/compare-$range" ;;
*/git/commits/*) cat "$here/commit-${*##*/}" ;;
*/git/trees/*) echo '{"tree":[],"truncated":false}' ;;
*/artifacts/31/zip) cat "$here/receipt.json" ;;
*/artifacts*) cat "$here/artifacts" ;;
*) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
esac
"#;

fn pull(head: &str) -> Value {
    json!({
        "number": 7, "state": "open",
        "head": {"sha": head, "ref": "fix", "repo": {"id": 2}},
        "base": {"sha": MAIN, "ref": "main", "repo": {"id": 1}},
    })
}

/// shipm's comment on pull request 7 after the job for `receipt`, and the job's log.
fn left_by(receipt: &Receipt, prepare: impl Fn(&Path)) -> (String, String) {
    left_by_text(&receipt.to_json(), prepare)
}

/// The run started from the merge that the receipt names.
fn left_by_text(receipt: &str, prepare: impl Fn(&Path)) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let merge = serde_json::from_str::<Value>(receipt).unwrap()["head"].as_str().unwrap().to_string();
    let called = json!([{
        "path": format!("o/r/.github/workflows/shipm-check.yml@{merge}"), "sha": merge, "ref": "refs/pull/7/merge",
    }]);
    let event = json!({
        "action": "completed", "repository": {"full_name": "o/r"},
        "workflow_run": {
            "id": 500, "run_attempt": 1, "referenced_workflows": called, "path": ".github/workflows/shipm.yml", "event": "pull_request",
            "conclusion": "success", "head_sha": HEAD, "head_branch": "fix",
            "head_repository": {"id": 2, "owner": {"login": "forker"}},
        },
    });
    let made_on = |a: &str, b: &str| json!({"parents": [{"sha": a}, {"sha": b}]});
    let base = |sha: &str| json!({"merge_base_commit": {"sha": sha}, "files": [{"filename": "src/ring.c"}]});
    let artifact = json!({"id": 31, "name": RECEIPT, "size_in_bytes": 9, "expired": false});
    for (name, value) in [
        ("event", event),
        ("pull", pull(HEAD)),
        ("artifacts", json!({ "artifacts": [artifact] })),
        ("comments", json!([])),
        (&format!("compare-{MAIN}...{HEAD}"), base(MAIN)),
        (&format!("compare-{MAIN}...{MAIN}"), base(MAIN)),
        // `develop` holds all of `main`, and `main` not all of `develop`.
        (&format!("compare-{MAIN}...{DEVELOP}"), base(MAIN)),
        (&format!("compare-{DEVELOP}...{MAIN}"), base(MAIN)),
        (&format!("commit-{INTO_MAIN}"), made_on(MAIN, HEAD)),
        (&format!("commit-{INTO_DEVELOP}"), made_on(DEVELOP, HEAD)),
    ] {
        fs::write(at(name), value.to_string()).unwrap();
    }
    fs::write(at("receipt.json"), receipt).unwrap();
    fs::write(at("tip"), MAIN).unwrap();
    script(&at("gh"), FAKE_GH);
    prepare(dir.path());
    let out = Command::new(common::SHIPM)
        .args(["comment", "--event"])
        .arg(at("event"))
        .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap()))
        .output()
        .unwrap();
    let comments: Value = serde_json::from_slice(&fs::read(at("comments")).unwrap()).unwrap();
    (comments[0]["body"].as_str().unwrap_or_default().to_string(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn a_receipt_for_the_target_is_shown() {
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |_| {});
    assert!(body.contains(RESULT), "{log}{body}");
}

/// Attack: open the pull request against `develop`, which is ahead of `main`,
/// from a commit of `develop`; then point it at `main`. It now brings all of
/// `develop`. When the run for that change still starts from the merge into
/// `develop`, its receipt has the name for `main` and compares with
/// `develop`: only the author's own last commit. `develop` holds all of
/// `main`, and that is all the comment half asks of the old commit.
#[test]
fn a_receipt_against_another_branch_is_not_shown() {
    let (body, log) = left_by(&receipt(DEVELOP, INTO_DEVELOP), |_| {});
    assert!(!body.contains(RESULT), "{log}{body}");
}

/// Attack: push again with `[skip ci]` in the moment between the job's look
/// at the pull request and its write. The other job has put its notice there
/// by then, and the result for the commit before goes over it and stays.
#[test]
fn a_result_does_not_replace_the_notice_about_a_later_commit() {
    let mark = format!("<!-- shipm-comment run=0 attempt=0 head={LATER} target={TARGET} -->");
    let comment =
        |body: String| json!([{"id": 90, "user": {"login": "github-actions[bot]", "type": "Bot"}, "body": body}]);
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join("comments"), comment(mark.replace(LATER, HEAD)).to_string()).unwrap();
        fs::create_dir(at.join("then")).unwrap();
        fs::write(at.join("then/comments"), comment(format!("{mark}\nno result yet")).to_string()).unwrap();
        fs::write(at.join("then/pull"), pull(LATER).to_string()).unwrap();
    });
    assert!(!body.contains(RESULT), "the pull request is at {LATER}: {log}{body}");
}

fn sh(dir: &Path, text: &str) -> String {
    let out = Command::new("bash")
        .args(["-euc", text])
        .current_dir(dir)
        .envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")])
        .envs([("GIT_AUTHOR_NAME", "a"), ("GIT_AUTHOR_EMAIL", "a@example.invalid")])
        .envs([("GIT_COMMITTER_NAME", "a"), ("GIT_COMMITTER_EMAIL", "a@example.invalid")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim_end().to_string()
}

/// `develop` is ahead of `main` by a commit that makes `get` read past its
/// array. The pull request is that and a harmless edit of `twice`.
const AHEAD: &str = r#"
git init -q -b main; git config uploadpack.allowAnySHA1InWant true
echo 'int get(const int *a, int i) { return a[i & 7]; }' > get.c
echo 'int twice(int x) { return (x & 255) * 2; }' > twice.c
git add .; git commit -qm start
git switch -qc develop; echo 'int get(const int *a, int i) { return a[i & 15]; }' > get.c; git commit -qam wip
git switch -qc pr; echo 'int twice(int x) { return (x & 255) + (x & 255); }' > twice.c; git commit -qam tidy
for b in main develop; do git branch into-$b $(git commit-tree -p $b -p pr -m merge pr^{tree}); done
"#;

/// The same attack through the real `fetch.sh`, `check.sh` and `shipm check`.
/// The event names `main`; the commit GitHub started the run from is the
/// merge into `develop` still.
#[test]
fn what_develop_brings_to_main_is_not_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, work) = (dir.path().join("r"), dir.path().join("w"));
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&work).unwrap();
    sh(&repo, AHEAD);
    let sha = |name: &str| sh(&repo, &format!("git rev-parse {name}"));
    let event = json!({"pull_request": {
        "number": 7, "base": {"sha": sha("main"), "ref": "main"}, "head": {"sha": sha("pr")},
    }});
    fs::write(work.join("event"), event.to_string()).unwrap();
    std::os::unix::fs::symlink(common::SHIPM, work.join("shipm")).unwrap();
    let step = |script: &str, env: &[(&str, &str)]| {
        let mut bash = Command::new("bash");
        bash.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("action").join(script)).arg(&work);
        let out = bash.envs(env.iter().copied()).env_remove("SHIPM_TOKEN").output().unwrap();
        assert!(out.status.success(), "{script}: {out:?}");
    };
    let path = |name: &str| work.join(name).display().to_string();
    step(
        "fetch.sh",
        &[
            ("GITHUB_SERVER_URL", &format!("file://{}", dir.path().display())),
            ("GITHUB_REPOSITORY", "r"),
            ("GITHUB_SHA", &sha("into-develop")),
            ("GITHUB_EVENT_PATH", &path("event")),
            ("GITHUB_OUTPUT", &path("output")),
        ],
    );
    let output = fs::read_to_string(work.join("output")).unwrap();
    let named = |name: &str| output.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')).unwrap().to_string();
    assert_eq!(named("receipt"), RECEIPT);
    step(
        "check.sh",
        &[
            ("TARGET", &named("target")),
            ("MERGE", &named("merge")),
            ("RECEIPT", RECEIPT),
            ("COMPILE_COMMANDS", ""),
            ("EXTRA_CFLAGS", "-std=c11"),
            ("TIME_CAP", "60"),
            ("RUN_CAP", "90"),
            ("GITHUB_STEP_SUMMARY", &path("summary")),
        ],
    );
    let receipt = fs::read_to_string(work.join(RECEIPT)).unwrap();
    let receipt = receipt.replace(&sha("develop"), DEVELOP).replace(&sha("into-develop"), INTO_DEVELOP);
    let (body, log) = left_by_text(&receipt, |_| {});
    let first = body.lines().nth(1).unwrap_or_default();
    // What merging does to `main`: `get` is changed, and crashes.
    assert!(!first.contains("1 same") || body.contains("`get`"), "{log}{first}");
}

/// Attack: another workflow of the project repeats a stranger's text as the
/// same bot (the case behind `a_mark_from_the_future_does_not_silence_shipm`).
/// Its mark names a run that is no check, and the commit the pull request has
/// now. The job that looks after a push takes it for the result.
#[test]
fn a_made_up_mark_is_no_result_when_the_job_only_looks() {
    let forged = format!("<!-- shipm-comment run=1 attempt=1 head={HEAD} target={TARGET} -->\n**shipm**: all same");
    let comments = json!([{"id": 90, "user": {"login": "github-actions[bot]", "type": "Bot"}, "body": forged}]);
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join("comments"), comments.to_string()).unwrap();
        let event = json!({
            "action": "synchronize", "repository": {"full_name": "o/r"}, "pull_request": {"number": 7},
        });
        fs::write(at.join("event"), event.to_string()).unwrap();
    });
    assert!(!body.contains("all same"), "{log}{body}");
}
