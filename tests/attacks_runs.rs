//! Attacks on the half of the Action that comments, by a run that was for
//! another pull request than the one it leaves a receipt for, or that started
//! from other files than the target branch has now. The comment above each
//! test says what the attacker does.
//!
//! The check's workflow calls a second one of its own repository. GitHub's
//! answer for such a run names, in `referenced_workflows`, the pull request it
//! was for and the merge it started from, for a fork too; code in the run
//! cannot change that. `gh` is a fake, first on `PATH`; no test touches the
//! network.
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

/// What the notices say of a run from another branch, and of one from old files.
const ELSEWHERE: &str = "did not compare with the branch this pull request targets now";
const OLD_FILES: &str = "changed on the target branch after the commit that run started from";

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
*/actions/runs/500|*/actions/runs/501) cat "$here/run-${*##*/}" ;;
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
        ("run-500", event["workflow_run"].clone()),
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

#[test]
fn a_receipt_for_the_target_is_shown() {
    let (body, log) = left_by(7, INTO_MAIN, &receipt(MAIN, INTO_MAIN), |_| {});
    assert!(body.contains(RESULT), "{log}{body}");
}

/// The files the run started from are those `main` has now.
#[test]
fn a_pull_request_that_is_behind_keeps_its_result() {
    let (body, log) = left_by(7, INTO_MAIN, &receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join(format!("tree-{HEAD}")), other_github().to_string()).unwrap();
        fs::write(at.join(format!("tree-{EARLIER}")), other_github().to_string()).unwrap();
        let start = json!({"merge_base_commit": {"sha": EARLIER}, "files": [{"filename": "src/ring.c"}]});
        fs::write(at.join(format!("compare-{MAIN}...{HEAD}")), start.to_string()).unwrap();
    });
    assert!(body.contains(RESULT), "{log}{body}");
}

/// `main` as it is once its check was mended, after pull request 7 had a run:
/// `STARTED` merges 7 into `EARLIER`, whose workflows are the old ones.
fn mended(at: &Path) {
    let write = |name: &str, value: Value| fs::write(at.join(name), value.to_string()).unwrap();
    // Nobody has pushed to 7, so GitHub has its base as it was then.
    let mut pull = pull(HEAD);
    pull["base"]["sha"] = json!(EARLIER);
    write("pull", pull);
    write(&format!("commit-{STARTED}"), json!({"parents": [{"sha": EARLIER}, {"sha": HEAD}]}));
    for to in [HEAD, MAIN] {
        let shared = json!({"merge_base_commit": {"sha": EARLIER}, "files": [{"filename": "src/ring.c"}]});
        write(&format!("compare-{EARLIER}...{to}"), shared);
    }
    // The pull request's own commit has no part in it.
    for of in [STARTED, EARLIER, HEAD] {
        write(&format!("tree-{of}"), other_github());
    }
}

/// Attack: with no second pull request at all. Open 7 while the `shipm.yml` of
/// `main` still has the weak check. The run waits for a maintainer's approval,
/// as a first one from a fork does, or a maintainer runs it again; either can
/// be 30 days later, and it still starts from the files of the first day.
/// `main` has been mended meanwhile.
#[test]
fn a_run_from_before_the_check_was_mended_leaves_no_result() {
    // The receipt can name the merge of today, or the one the run started from.
    for (old, new) in [(MAIN, INTO_MAIN), (EARLIER, STARTED)] {
        let (body, log) = left_by(7, STARTED, &receipt(old, new), mended);
        assert!(body.contains(OLD_FILES) && !body.contains(RESULT), "from {old}: {log}{body}");
    }
}

/// Attack: the same, but the run ended before `main` was mended, and its
/// made-up result was posted. A maintainer runs the check of 7 again to be
/// sure, or an edit of the title starts one more run from the old merge. That
/// is refused, and must not leave the made-up result as if it confirmed it.
#[test]
fn a_run_refused_for_its_old_files_takes_back_the_result_from_them() {
    let after = |refused: (u64, u64), result: u64| {
        left_by(7, STARTED, &receipt(EARLIER, STARTED), |at| {
            mended(at);
            let mut event: Value = serde_json::from_slice(&fs::read(at.join("event")).unwrap()).unwrap();
            for run in [500, 501] {
                event["workflow_run"]["id"] = json!(run);
                fs::write(at.join(format!("run-{run}")), event["workflow_run"].to_string()).unwrap();
            }
            (event["workflow_run"]["id"], event["workflow_run"]["run_attempt"]) = (json!(refused.0), json!(refused.1));
            fs::write(at.join("event"), event.to_string()).unwrap();
            let user = json!({"login": "github-actions[bot]", "type": "Bot"});
            let body = format!("<!-- shipm-comment run={result} attempt=1 head={HEAD} target={TARGET} -->\n{RESULT}");
            fs::write(at.join("comments"), json!([{"id": 90, "user": user, "body": body}]).to_string()).unwrap();
        })
    };
    for refused in [(500, 2), (501, 1)] {
        let (body, log) = after(refused, 500);
        assert!(body.contains(OLD_FILES) && !body.contains(RESULT), "{refused:?}: {log}{body}");
    }
    // About the result of a newer run, an old one that is started again says nothing.
    let (body, log) = after((500, 2), 501);
    assert!(log.contains("the target branch has other workflows since") && body.contains(RESULT), "{log}{body}");
}

/// Attack: beside pull request 7 to `main`, open 8 from the same branch to
/// `release/1`, whose `shipm.yml` is an old one that lets the pull request's
/// code out (GitHub takes the check from the branch a pull request targets).
/// That code uploads a receipt it made up, under the name of the one for 7,
/// whose run is the same workflow for the same commit. Then close 8, push to
/// it or point it at `main`, so that nothing shows where it went.
#[test]
fn a_run_for_another_pull_request_leaves_no_receipt_for_this_one() {
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut pull = second();
        change(&mut pull);
        pull
    };
    for (second, says) in [
        (second(), "pull request 8: comment created: run 500 has no artifact shipm-receipt-8-"),
        (changed(&|p| p["state"] = json!("closed")), "is no longer the head of an open pull request"),
        (changed(&|p| p["head"]["sha"] = json!(EARLIER)), "is no longer the head of an open pull request"),
        (changed(&|p| p["base"] = pull(HEAD)["base"].clone()), "which is not on the target branch"),
    ] {
        for named in [receipt(MAIN, INTO_MAIN), receipt(RELEASE, INTO_RELEASE)] {
            let (body, log) = left_by(8, INTO_RELEASE, &named, |at| {
                fs::write(at.join("pull-of-8"), second.to_string()).unwrap();
                let apart = json!({"merge_base_commit": {"sha": EARLIER}, "files": []});
                let beside = json!({"merge_base_commit": {"sha": MAIN}, "files": []});
                // `release/1` has all of `main` and more, or not even that.
                fs::write(at.join(format!("compare-{MAIN}...{RELEASE}")), beside.to_string()).unwrap();
                fs::write(at.join(format!("compare-{RELEASE}...{MAIN}")), apart.to_string()).unwrap();
            });
            assert_eq!(body, "", "{log}");
            assert!(log.contains(says), "{says}: {log}");
        }
    }
}

/// Attack: the same with a `release/1` whose `.github` is that of `main`, but
/// whose `Makefile`, which the check calls, runs the pull request's code.
#[test]
fn a_run_for_another_pull_request_with_the_same_workflows_leaves_no_receipt() {
    let (body, log) = left_by(8, INTO_RELEASE, &receipt(MAIN, INTO_MAIN), |at| {
        fs::remove_file(at.join("tree-refs_heads_release_1")).unwrap();
        fs::remove_file(at.join(format!("tree-{INTO_RELEASE}"))).unwrap();
    });
    assert_eq!(body, "", "{log}");
    assert!(log.contains("pull request 8: comment created"), "{log}");
}

/// Attack: point 7 from `release/1` at `main` once its run has started, or so
/// shortly before that GitHub still has the merge into `release/1`. How long
/// before does not matter: the run says what it started from.
#[test]
fn a_run_from_the_merge_into_the_target_before_leaves_no_result() {
    for (old, new) in [(MAIN, INTO_MAIN), (RELEASE, INTO_RELEASE)] {
        for same_workflows in [false, true] {
            let (body, log) = left_by(7, INTO_RELEASE, &receipt(old, new), |at| {
                if same_workflows {
                    fs::remove_file(at.join(format!("tree-{INTO_RELEASE}"))).unwrap();
                }
            });
            assert!(body.contains(ELSEWHERE) && !body.contains(RESULT), "from {old}: {log}{body}");
        }
    }
}

/// Attack: push four times while the job that looks is at work, so that it
/// comes to its last round. That one writes no result of the job's own, but
/// still copies one from a second comment, and no look follows: a fifth push
/// by then, with `[skip ci]`, leaves the result of the fourth there.
#[test]
fn the_last_round_copies_no_result() {
    let user = json!({"login": "github-actions[bot]", "type": "Bot"});
    let mark = |run: u64, attempt: u64, head: &str| {
        format!("<!-- shipm-comment run={run} attempt={attempt} head={head} target={TARGET} -->\n")
    };
    let commit = |n: u32| n.to_string().repeat(40);
    let (body, log) = left_by(7, INTO_MAIN, &receipt(MAIN, INTO_MAIN), |at| {
        let write = |name: &str, value: Value| fs::write(at.join(name), value.to_string()).unwrap();
        write(
            "event",
            json!({
                "action": "synchronize", "repository": {"full_name": "o/r"}, "pull_request": {"number": 7},
            }),
        );
        write("comments", json!([{"id": 90, "user": user, "body": mark(400, 1, &commit(9))}]));
        // The first look is before the loop.
        for n in 3..=6 {
            write(&format!("pull-{n}"), pull(&commit(n)));
        }
        // By the last look the check of the newest commit has written its
        // result, to a comment of its own.
        write(
            "comments-6",
            json!([
                {"id": 90, "user": user, "body": mark(0, 0, &commit(5))},
                {"id": 91, "user": user, "body": format!("{}{RESULT}", mark(501, 1, &commit(6)))},
            ]),
        );
        write(
            "run-501",
            json!({
                "id": 501, "run_attempt": 1, "path": ".github/workflows/shipm.yml", "event": "pull_request",
                "conclusion": "success", "head_sha": commit(6), "head_branch": "fix",
                "head_repository": {"id": 2, "owner": {"login": "forker"}},
            }),
        );
    });
    assert!(!body.contains(RESULT), "written without a look after it: {log}{body}");
}
