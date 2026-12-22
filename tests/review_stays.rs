//! Proofs from the fourth review: what a run leaves on the pull request when
//! shipm refuses it because the target branch has other workflow files since.
//! The first run gave its result while the check still had the hole; `main` is
//! mended after that. `gh` is a fake, first on `PATH`; no test touches the
//! network. The fixture is that of `attacks_runs.rs`.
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
/// An older commit of `main`.
const EARLIER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The tip of `release/1`, an old branch of the project.
const RELEASE: &str = "dddddddddddddddddddddddddddddddddddddddd";
/// `HEAD` merged into `main`.
const INTO_MAIN: &str = "ffffffffffffffffffffffffffffffffffffffff";
/// `HEAD` merged into `release/1`.
const INTO_RELEASE: &str = "2222222222222222222222222222222222222222";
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

/// The merge the run started from, where that is not the one of today.
const STARTED: &str = "1111111111111111111111111111111111111111";

/// Answers from the files beside it. `tree-X` is the folder of X, a commit or
/// a branch: the empty one if there is no such file. What is said on pull
/// request 8 goes to `on-8`.
const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in
*"--method POST"*/issues/8/*)
  for last; do :; done
  sed 's/^{/{"id":80,"user":{"login":"github-actions[bot]","type":"Bot"},/' "$last" | tee "$here/on-8" ;;
*/issues/8/comments*) if [ -f "$here/on-8" ]; then jq -s . "$here/on-8"; else echo '[]'; fi ;;
*"--method POST"*|*"--method PATCH"*)
  for last; do :; done
  sed 's/^{/{"id":90,"user":{"login":"github-actions[bot]","type":"Bot"},/' "$last" > "$here/one"
  jq -s '[.[0]] + [.[1][] | select(.id != 90)]' "$here/one" "$here/comments" > "$here/new"
  mv "$here/new" "$here/comments"
  cat "$here/one" ;;
*/comments*) cat "$here/comments" ;;
*/pulls/8*) cat "$here/pull-of-8" ;;
*/pulls/7*)
  # `pull-N` from the Nth look on.
  echo x >> "$here/looks"; n=$(wc -l < "$here/looks")
  if [ -f "$here/pull-$n" ]; then mv "$here/pull-$n" "$here/pull"; fi
  if [ -f "$here/comments-$n" ]; then mv "$here/comments-$n" "$here/comments"; fi
  cat "$here/pull" ;;
*/actions/runs/500) jq .workflow_run "$here/event" ;;
*/actions/runs/501) cat "$here/run-501" ;;
*/compare/*)
  range=${*##*/compare/} range=${range%%\?*}
  # The branch by its name is its newest commit.
  case "$range" in
  *...refs/heads/main) range=${range%refs/heads/main}$(cat "$here/tip") ;;
  *...refs/heads/release/1) echo "{\"merge_base_commit\":{\"sha\":\"${range%%...*}\"},\"files\":[]}"; exit ;;
  esac
  cat "$here/compare-$range" ;;
*/git/commits/*) cat "$here/commit-${*##*/}" ;;
*/git/trees/*)
  tree="$here/tree-$(printf %s "${*##*/git/trees/}" | tr / _)"
  if [ -f "$tree" ]; then cat "$tree"; else echo '{"tree":[],"truncated":false}'; fi ;;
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

/// A commit's top folder with other workflows than `main` has, and its `.github`.
fn other_github() -> Value {
    json!({"tree": [{"path": ".github", "type": "tree", "sha": "9".repeat(40)}], "truncated": false})
}

fn other_workflows() -> Value {
    json!({"tree": [{"path": "workflows", "type": "tree", "sha": "8".repeat(40)}], "truncated": false})
}

/// Pull request 8, from the same branch to `release/1`.
fn second() -> Value {
    json!({
        "number": 8, "state": "open",
        "head": {"sha": HEAD, "ref": "fix", "repo": {"id": 2}},
        "base": {"sha": RELEASE, "ref": "release/1", "repo": {"id": 1}},
    })
}

/// shipm's comment on pull request 7 after the job for `receipt`, and the job's log.
/// The run was for pull request `number`, and started from `merge`.
fn left_by(number: u64, merge: &str, receipt: &Receipt, prepare: impl Fn(&Path)) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let called = json!([{
        "path": format!("o/r/.github/workflows/check.yml@{merge}"), "sha": merge,
        "ref": format!("refs/pull/{number}/merge"),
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
        ("pull-of-8", second()),
        ("artifacts", json!({ "artifacts": [artifact] })),
        ("comments", json!([])),
        // The workflows of `release/1` are not those of `main`.
        ("tree-refs_heads_release_1", other_github()),
        (&format!("tree-{INTO_RELEASE}"), other_github()),
        ("tree-9999999999999999999999999999999999999999", other_workflows()),
        (&format!("compare-{MAIN}...{HEAD}"), base(MAIN)),
        (&format!("compare-{MAIN}...{MAIN}"), base(MAIN)),
        (&format!("compare-{MAIN}...{RELEASE}"), base(EARLIER)),
        (&format!("compare-{RELEASE}...{HEAD}"), base(EARLIER)),
        (&format!("commit-{INTO_MAIN}"), made_on(MAIN, HEAD)),
        (&format!("commit-{INTO_RELEASE}"), made_on(RELEASE, HEAD)),
    ] {
        fs::write(at(name), value.to_string()).unwrap();
    }
    fs::write(at("receipt.json"), receipt.to_json()).unwrap();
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

/// Everything as it is once `main` was mended after pull request 7 had its
/// check: `STARTED` merges it into `EARLIER`, whose workflows are the old ones.
fn mended(at: &Path, run: u64, attempt: u64, comment: String) {
    let write = |name: &str, value: Value| fs::write(at.join(name), value.to_string()).unwrap();
    let mut pull = pull(HEAD);
    pull["base"]["sha"] = json!(EARLIER);
    write("pull", pull);
    write(&format!("commit-{STARTED}"), json!({"parents": [{"sha": EARLIER}, {"sha": HEAD}]}));
    for to in [HEAD, MAIN] {
        let shared = json!({"merge_base_commit": {"sha": EARLIER}, "files": [{"filename": "src/ring.c"}]});
        write(&format!("compare-{EARLIER}...{to}"), shared);
    }
    for of in [STARTED, EARLIER, HEAD] {
        write(&format!("tree-{of}"), other_github());
    }
    let mut event: Value = serde_json::from_slice(&fs::read(at.join("event")).unwrap()).unwrap();
    // The fake answers for run 500 from the event, and for 501 from a file.
    write("run-501", event["workflow_run"].clone());
    event["workflow_run"]["id"] = json!(run);
    event["workflow_run"]["run_attempt"] = json!(attempt);
    write("event", event.clone());
    if run == 501 {
        write("run-501", event["workflow_run"].clone());
        // The run before it, which the comment names, is the same but for its number.
        let gh = fs::read_to_string(at.join("gh")).unwrap();
        fs::write(
            at.join("gh"),
            gh.replace("jq .workflow_run \"$here/event\"", "jq '.workflow_run|.id=500|.run_attempt=1' \"$here/event\""),
        )
        .unwrap();
    }
    write("comments", json!([{"id": 90, "user": {"login": "github-actions[bot]", "type": "Bot"}, "body": comment}]));
}

fn result_of(run: u64) -> String {
    format!("<!-- shipm-comment run={run} attempt=1 head={HEAD} target={TARGET} -->\n{RESULT}")
}

/// Attack: open 7 while the `shipm.yml` of `main` still has the weak check, and
/// have its code leave a made-up receipt. The result is posted. `main` is
/// mended, and a maintainer runs the check of 7 again to be sure. shipm refuses
/// the run for its old files, and leaves the result of that very run.
#[test]
fn a_run_refused_for_its_old_files_takes_its_own_result_back() {
    let (body, log) = left_by(7, STARTED, &receipt(EARLIER, STARTED), |at| mended(at, 500, 2, result_of(500)));
    assert!(log.contains("the target branch has other workflows since"), "the run is refused: {log}");
    assert!(!body.contains(RESULT), "the refused run's first result is still there: {log}{body}");
}

/// The same when a new run (the title was edited) starts from the old merge.
#[test]
fn a_later_run_refused_for_its_old_files_takes_the_result_before_it_back() {
    let (body, log) = left_by(7, STARTED, &receipt(EARLIER, STARTED), |at| mended(at, 501, 1, result_of(500)));
    assert!(log.contains("the target branch has other workflows since"), "the run is refused: {log}");
    assert!(!body.contains(RESULT), "a result from the same old files is still there: {log}{body}");
}

/// What has to stay so: an old run that is started again after a newer one gave
/// its result says nothing about that one.
#[test]
fn an_older_run_refused_for_its_old_files_takes_no_newer_result() {
    let (body, log) = left_by(7, STARTED, &receipt(EARLIER, STARTED), |at| mended(at, 500, 2, result_of(501)));
    assert!(log.contains("the target branch has other workflows since"), "the run is refused: {log}");
    assert!(body.contains(RESULT), "{log}{body}");
}
