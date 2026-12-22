//! Third review before v0.2.0: the three ways the fix for a second pull
//! request calls still open. Each test but the control fails for its way.
//!
//! In all of them the workflow calls a reusable one of its own repository.
//! GitHub's answer for such a run names, in `referenced_workflows`, the pull
//! request it was for and the merge it started from, for a fork too; code in
//! the run cannot change that. The fake `gh` answers so. It is first on
//! `PATH`; no test touches the network.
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
const LATER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The tip of `release/1`, an old branch of the project.
const RELEASE: &str = "dddddddddddddddddddddddddddddddddddddddd";
/// `HEAD` merged into `main`.
const INTO_MAIN: &str = "ffffffffffffffffffffffffffffffffffffffff";
/// The artifact for pull request 7 to `main`.
const RECEIPT: &str = "shipm-receipt-7-0d6e4079e36703eb.json";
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

/// When the run was created.
const CREATED: &str = "2026-03-01T00:04:00Z";
/// The merge the run started from, where that is not the one of today.
const STARTED: &str = "1111111111111111111111111111111111111111";

/// Answers from the files beside it. `changes` holds each pull request's
/// changes of target, and `tree-X` the folder of X, a commit or a branch: the
/// empty one if there is no such file, and an error if that is empty. Once a list of comments was read, the
/// files in `then/` take the place of those of the same name.
const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in
*"--method POST"*|*"--method PATCH"*)
  for last; do :; done
  sed 's/^{/{"id":90,"user":{"login":"github-actions[bot]","type":"Bot"},/' "$last" > "$here/one"
  jq -s '[.[0]] + [.[1][] | select(.id != 90)]' "$here/one" "$here/comments" > "$here/new"
  mv "$here/new" "$here/comments"
  cat "$here/one" ;;
*/comments*)
  cat "$here/comments"
  if [ -d "$here/then" ]; then mv "$here/then"/* "$here/"; rmdir "$here/then"; fi ;;
*"-f state=all"*) cat "$here/pulls" ;;
*graphql*)
  printf %s "$*" | grep -o 'number:[0-9]*' | cut -d: -f2 | jq -n --slurpfile all "$here/changes" '[inputs |
    {key: "p\(.)", value: {timelineItems: ({pageInfo: {hasPreviousPage: false}, nodes: []} + $all[0]["\(.)"])}}
    ] | {data: {repository: from_entries}}' ;;
*/pulls/7*)
  # `pull-N` from the Nth look on.
  echo x >> "$here/looks"; n=$(wc -l < "$here/looks")
  if [ -f "$here/pull-$n" ]; then mv "$here/pull-$n" "$here/pull"; fi
  if [ -f "$here/comments-$n" ]; then mv "$here/comments-$n" "$here/comments"; fi
  cat "$here/pull" ;;
*/actions/runs/500) jq .workflow_run "$here/event" ;;
*/compare/*)
  range=${*##*/compare/} range=${range%%\?*}
  # The branch by its name is its newest commit.
  case "$range" in *...refs/heads/main) range=${range%refs/heads/main}$(cat "$here/tip") ;; esac
  cat "$here/compare-$range" ;;
*/git/commits/*) cat "$here/commit-${*##*/}" ;;
*/git/trees/*)
  tree="$here/tree-$(printf %s "${*##*/git/trees/}" | tr / _)"
  if [ ! -f "$tree" ]; then echo '{"tree":[],"truncated":false}'
  elif [ -s "$tree" ]; then cat "$tree"
  else echo "gh: Not Found (HTTP 404)" >&2; exit 1; fi ;;
*/artifacts/31/zip) cat "$here/receipt.json" ;;
*/artifacts*) cat "$here/artifacts" ;;
*) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
esac
"#;

fn pull(head: &str) -> Value {
    json!({
        "number": 7, "state": "open", "mergeable": true, "merge_commit_sha": INTO_MAIN,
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
        "number": 8, "state": "open", "mergeable": true, "merge_commit_sha": LATER,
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
            "id": 500, "run_attempt": 1, "created_at": CREATED, "referenced_workflows": called, "path": ".github/workflows/shipm.yml", "event": "pull_request",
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
        ("pulls", json!([pull(HEAD)])),
        ("artifacts", json!({ "artifacts": [artifact] })),
        ("comments", json!([])),
        ("changes", json!({})),
        // The workflows of `release/1` are not those of `main`.
        ("tree-refs_heads_release_1", other_github()),
        (&format!("tree-{RELEASE}"), other_github()),
        ("tree-9999999999999999999999999999999999999999", other_workflows()),
        (&format!("compare-{MAIN}...{HEAD}"), base(MAIN)),
        (&format!("compare-{MAIN}...{MAIN}"), base(MAIN)),
        (&format!("commit-{INTO_MAIN}"), made_on(MAIN, HEAD)),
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

#[test]
fn a_receipt_for_the_target_is_shown() {
    let (body, log) = left_by(7, INTO_MAIN, &receipt(MAIN, INTO_MAIN), |_| {});
    assert!(body.contains(RESULT), "{log}{body}");
}

/// Attack: with no second pull request at all. Open 7 while the `shipm.yml` of
/// `main` still has the weak check. The run waits for a maintainer's approval,
/// as a first one from a fork does, or a maintainer runs it again; either can
/// be 30 days later, and it still starts from the files of the first day.
/// `main` has been mended meanwhile, and that is all the comment job looks at.
#[test]
fn a_run_from_before_the_check_was_mended_leaves_no_result() {
    // The receipt can name the merge of today, or the one the run started
    // from: nobody has pushed to 7, so GitHub has its base as it was then.
    for (old, new) in [(MAIN, INTO_MAIN), (LATER, STARTED)] {
        let (body, log) = left_by(7, STARTED, &receipt(old, new), |at| {
            let write = |name: &str, value: Value| fs::write(at.join(name), value.to_string()).unwrap();
            let mut pull = pull(HEAD);
            pull["base"]["sha"] = json!(LATER);
            write("pull", pull.clone());
            write("pulls", json!([pull]));
            write(&format!("commit-{STARTED}"), json!({"parents": [{"sha": LATER}, {"sha": HEAD}]}));
            for to in [HEAD, MAIN] {
                let shared = json!({"merge_base_commit": {"sha": LATER}, "files": [{"filename": "src/ring.c"}]});
                write(&format!("compare-{LATER}...{to}"), shared);
            }
            // The pull request's own commit has no part in it.
            write(&format!("tree-{STARTED}"), other_github());
            write(&format!("tree-{LATER}"), other_github());
            write(&format!("tree-{HEAD}"), other_github());
        });
        assert!(!body.contains(RESULT), "from {old}: {log}{body}");
    }
}

/// Attack: 8 goes to `release/1`, whose `.github` is that of `main`, but whose
/// `Makefile`, which the check calls, runs the pull request's code.
#[test]
fn a_run_for_another_pull_request_with_the_same_workflows_leaves_no_receipt() {
    let (body, log) = left_by(8, STARTED, &receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join("pulls"), json!([pull(HEAD), second()]).to_string()).unwrap();
        fs::remove_file(at.join("tree-refs_heads_release_1")).unwrap();
        fs::remove_file(at.join(format!("tree-{RELEASE}"))).unwrap();
        let onto = json!({"parents": [{"sha": RELEASE}, {"sha": HEAD}]});
        fs::write(at.join(format!("commit-{STARTED}")), onto.to_string()).unwrap();
    });
    assert!(!body.contains(RESULT), "{log}{body}");
}

/// Attack: point 7 from `release/1` at `main`, and start the check more than
/// ten minutes later, while GitHub still has the merge into `release/1`.
#[test]
fn a_run_from_a_merge_that_is_late_leaves_no_result() {
    let (body, log) = left_by(7, STARTED, &receipt(MAIN, INTO_MAIN), |at| {
        let changes = json!({"7": {"nodes": [{"at": "2026-02-28T23:53:00Z", "from": "release/1"}]}});
        fs::write(at.join("changes"), changes.to_string()).unwrap();
        fs::write(at.join(format!("tree-{STARTED}")), other_github().to_string()).unwrap();
        let onto = json!({"parents": [{"sha": RELEASE}, {"sha": HEAD}]});
        fs::write(at.join(format!("commit-{STARTED}")), onto.to_string()).unwrap();
    });
    assert!(!body.contains(RESULT), "{log}{body}");
}
