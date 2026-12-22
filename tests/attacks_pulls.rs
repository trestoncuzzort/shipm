//! Attacks on the half of the Action that comments, by a run that was not for
//! the pull request it leaves a receipt for: a second pull request from the
//! same branch, or a change of target. The comment above each test says what
//! the attacker does. `gh` is a fake, first on `PATH`; no test touches the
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
/// Another commit.
const LATER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The tip of `release/1`, an old branch of the project.
const RELEASE: &str = "dddddddddddddddddddddddddddddddddddddddd";
/// `HEAD` merged into `main`.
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

/// When the run was created.
const CREATED: &str = "2026-03-01T00:04:00Z";
/// What the notice says of each reason there is no result.
const OTHER_FILES: &str = "a pull request from the same branch to another target branch";
const RETARGETED: &str = "The target branch of a pull request from this branch was changed";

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
*/actions/runs/501) cat "$here/run-501" ;;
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
fn left_by(receipt: &Receipt, prepare: impl Fn(&Path)) -> (String, String) {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let event = json!({
        "action": "completed", "repository": {"full_name": "o/r"},
        "workflow_run": {
            "id": 500, "run_attempt": 1, "created_at": CREATED, "path": ".github/workflows/shipm.yml", "event": "pull_request",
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
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |_| {});
    assert!(body.contains(RESULT), "{log}{body}");
}

/// Attack: beside pull request 7 to `main`, open 8 from the same branch to
/// `release/1`, whose `shipm.yml` is an old one that lets the pull request's
/// code out (GitHub takes the check from the branch a pull request targets).
/// That code uploads a receipt it made up, under the name of the one for 7.
/// The run is the same workflow, for the same commit, and newer than the
/// honest one: 7 gets the made-up result, and no other check has to follow.
#[test]
fn a_run_for_another_pull_request_leaves_no_receipt_for_this_one() {
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join("pulls"), json!([pull(HEAD), second()]).to_string()).unwrap();
    });
    assert!(!body.contains(RESULT), "{log}{body}");
    assert!(body.contains(OTHER_FILES) && log.contains("may be of pull request 8, to release/1"), "{log}{body}");
    // The branch's name is a stranger's text, and only for the log.
    assert!(!body.contains("release/1"), "{body}");
}

/// The comment on 7 after a run whose receipt has its name, with 8 there.
fn beside(second: &Value, prepare: impl Fn(&Path)) -> (String, String) {
    left_by(&receipt(MAIN, INTO_MAIN), |at| {
        fs::write(at.join("pulls"), json!([pull(HEAD), second]).to_string()).unwrap();
        prepare(at);
    })
}

/// Attack: close 8 once its run has started, and push something else before
/// that, so that its last commit is not the run's.
#[test]
fn a_closed_pull_request_counts() {
    let mut closed = second();
    closed["state"] = json!("closed");
    for head in [HEAD, LATER] {
        closed["head"]["sha"] = json!(head);
        let (body, log) = beside(&closed, |_| {});
        assert!(body.contains(OTHER_FILES), "{log}{body}");
    }
}

/// A second pull request is no attack in itself: where the other branch has
/// the same workflows, either run is the same check, and the result stands.
#[test]
fn a_pull_request_to_a_branch_with_the_same_workflows_costs_no_result() {
    let alike = |at: &Path| fs::remove_file(at.join("tree-refs_heads_release_1")).unwrap();
    let (body, log) = beside(&second(), alike);
    assert!(body.contains(RESULT), "{log}{body}");

    // Nor does an earlier one to the same branch, or one from a fork that is
    // gone and had the same name.
    let mut earlier = second();
    (earlier["state"], earlier["base"]) = (json!("closed"), pull(HEAD)["base"].clone());
    let mut gone = second();
    gone["head"]["repo"] = Value::Null;
    let mut other_fork = second();
    other_fork["head"]["repo"]["id"] = json!(3);
    for harmless in [earlier, gone, other_fork] {
        let (body, log) = beside(&harmless, |_| {});
        assert!(body.contains(RESULT), "{harmless}: {log}{body}");
    }
}

/// Attack: start 7 from an old commit of `main`, whose workflows were weak.
/// `main` has new ones since, and the merge into it keeps those. `release/1`
/// has the new ones too, but got them by a commit of its own, so a merge into
/// it can bring some of the old ones back.
#[test]
fn old_workflows_in_the_pull_request_count_beside_a_second_one() {
    let from_old = |at: &Path| {
        fs::remove_file(at.join("tree-refs_heads_release_1")).unwrap();
        for sha in [HEAD, LATER] {
            fs::write(at.join(format!("tree-{sha}")), other_github().to_string()).unwrap();
        }
        let start = json!({"merge_base_commit": {"sha": LATER}, "files": [{"filename": "src/ring.c"}]});
        fs::write(at.join(format!("compare-{MAIN}...{HEAD}")), start.to_string()).unwrap();
    };
    let (body, log) = beside(&second(), from_old);
    assert!(body.contains(OTHER_FILES), "{log}{body}");
    // Alone it is an honest pull request that is behind.
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), from_old);
    assert!(body.contains(RESULT), "{log}{body}");
}

/// The other branch was deleted: what counts is its commit that GitHub noted.
#[test]
fn a_target_branch_that_is_gone_counts() {
    let gone = |at: &Path| fs::write(at.join("tree-refs_heads_release_1"), "").unwrap();
    let (body, log) = beside(&second(), gone);
    assert!(body.contains(OTHER_FILES), "{log}{body}");
    let mut alike = second();
    alike["base"]["sha"] = json!(LATER);
    let (body, log) = beside(&alike, gone);
    assert!(body.contains(RESULT), "{log}{body}");
}

/// The comment on 7 when pull request `number` stopped targeting `from` at `at`.
fn retargeted(number: u64, at: &str, from: &str, prepare: impl Fn(&Path)) -> (String, String) {
    let mut to_main = second();
    to_main["base"] = pull(HEAD)["base"].clone();
    beside(&to_main, |dir| {
        let nodes = json!([{"at": "2025-01-01T00:00:00Z", "from": "release/1"}, {"at": at, "from": from}]);
        fs::write(dir.join("changes"), json!({number.to_string(): {"nodes": nodes}}).to_string()).unwrap();
        prepare(dir);
    })
}

/// Attack: once the run for the old branch has started, point its pull
/// request at `main` like the first, or do it all with 7 alone. No pull
/// request targets the old branch when the comment job looks.
#[test]
fn a_change_of_target_after_the_run_was_created_leaves_no_result() {
    for number in [7, 8] {
        // Whatever the branch has now: it can have had something else then.
        for from in ["release/1", "release/2"] {
            let (body, log) = retargeted(number, "2026-03-01T00:04:01Z", from, |_| {});
            assert!(body.contains(RETARGETED) && !body.contains(RESULT), "{number} {from}: {log}{body}");
            assert!(log.contains("had another target when run 500 was created"), "{log}");
        }
    }
}

/// Attack: change the target just before the run is created. GitHub can still
/// start it from the merge into the old branch.
#[test]
fn a_change_of_target_shortly_before_counts_where_the_workflows_differ() {
    let gone = |at: &Path| fs::write(at.join("tree-refs_heads_release_2"), "").unwrap();
    for number in [7, 8] {
        for at in [CREATED, "2026-03-01T00:03:56Z", "2026-02-28T23:54:00Z"] {
            let (body, log) = retargeted(number, at, "release/1", |_| {});
            assert!(body.contains(RETARGETED) && !body.contains(RESULT), "{number} {at}: {log}{body}");
            // `release/2` has the workflows of `main`, unless it is gone.
            let (body, log) = retargeted(number, at, "release/2", |_| {});
            assert!(body.contains(RESULT), "{number} {at}: {log}{body}");
            let (body, log) = retargeted(number, at, "release/2", gone);
            assert!(body.contains(RETARGETED), "{number} {at}: {log}{body}");
        }
        // By then GitHub has the new merge.
        let (body, log) = retargeted(number, "2026-02-28T23:53:59Z", "release/1", |_| {});
        assert!(body.contains(RESULT), "{number}: {log}{body}");
    }
}

/// What GitHub does not tell in full is no reason to believe the receipt.
#[test]
fn changes_of_target_that_cannot_be_read_leave_no_result() {
    for (answer, why) in [
        (json!({"7": {"pageInfo": {"hasPreviousPage": true}}}), "was changed more than 100 times"),
        (json!({"7": {"nodes": [{"at": "yesterday", "from": "main"}]}}), "is not a time as GitHub writes it"),
        (json!({"7": {"nodes": [null]}}), "reading the answer to gh api graphql"),
    ] {
        let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
            fs::write(at.join("changes"), answer.to_string()).unwrap();
        });
        assert!(body.contains("no result for commit") && log.contains(why), "{log}{body}");
    }
}

/// The two new notices are known as shipm's own: a job that looks leaves them.
#[test]
fn the_notices_stay_when_a_job_only_looks() {
    let user = json!({"login": "github-actions[bot]", "type": "Bot"});
    let retargeted = retargeted(8, "2026-03-01T00:04:01Z", "release/1", |_| {}).0;
    for notice in [beside(&second(), |_| {}).0, retargeted] {
        let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
            let event = json!({
                "action": "edited", "repository": {"full_name": "o/r"}, "pull_request": {"number": 7},
            });
            fs::write(at.join("event"), event.to_string()).unwrap();
            fs::write(at.join("comments"), json!([{"id": 90, "user": user, "body": notice}]).to_string()).unwrap();
        });
        assert_eq!(body, notice, "{log}");
        assert!(log.contains("the comment says already that there is no result"), "{log}");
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
    let (body, log) = left_by(&receipt(MAIN, INTO_MAIN), |at| {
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
                "id": 501, "run_attempt": 1, "created_at": CREATED, "path": ".github/workflows/shipm.yml", "event": "pull_request",
                "conclusion": "success", "head_sha": commit(6), "head_branch": "fix",
                "head_repository": {"id": 2, "owner": {"login": "forker"}},
            }),
        );
    });
    assert!(!body.contains(RESULT), "written without a look after it: {log}{body}");
}
