//! `shipm comment` against a fake `gh`, first on `PATH`. It records every
//! call, so a test can name each request made to GitHub, in order. It keeps
//! the pull request's comments as files, which two jobs can share, says that
//! the target branch has a commit unless a test says otherwise, and answers its
//! n-th other call with the n-th canned answer. No test touches the network.
#![cfg(unix)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::outside_code;
use serde_json::{json, Value};
use shipm::harness::Bounds;
use shipm::model::{Difference, InputValue, Outcome, Part};
use shipm::receipt::{
    from_untrusted, FunctionReceipt, FunctionRef, Parameter, Receipt, StandInTypes, Tools, UncheckedFile, LIMITS,
    SCHEMA,
};

const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OLDER: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const LATER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The base branch's tip, which is past where the pull request starts.
const TIP: &str = "dddddddddddddddddddddddddddddddddddddddd";
/// What a receipt and a mark call the base branch, `main`: its name's SHA-256, cut.
const MAIN: &str = "0d6e4079e36703eb";
const RECEIPT: &str = "shipm-receipt-7-0d6e4079e36703eb.json";
/// The commit GitHub made to test the merge.
const MERGE: &str = "ffffffffffffffffffffffffffffffffffffffff";

const PULLS: &str = "--method GET repos/o/r/pulls -f state=open -f head=forker:fix/ring -f per_page=100 -f page=1";
const TREE_BASE: &str = "repos/o/r/git/trees/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TREE_HEAD: &str = "repos/o/r/git/trees/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const COMMIT_MERGE: &str = "repos/o/r/git/commits/ffffffffffffffffffffffffffffffffffffffff";
/// The target branch by its name: its files as they are now.
const TREE_MAIN: &str = "repos/o/r/git/trees/refs/heads/main";
const TREE_MERGE: &str = "repos/o/r/git/trees/ffffffffffffffffffffffffffffffffffffffff";
const ARTIFACTS: &str = "repos/o/r/actions/runs/500/artifacts?name=shipm-receipt-7-0d6e4079e36703eb.json&per_page=100";
const ZIP: &str = "repos/o/r/actions/artifacts/31/zip";
const COMMENTS: &str = "repos/o/r/issues/7/comments?per_page=100&page=1";
const PULL: &str = "repos/o/r/pulls/7";
/// Which pull request the run was for.
const RUN: &str = "repos/o/r/actions/runs/500";
const CREATE: &str = "--method POST repos/o/r/issues/7/comments --input BODY";
/// The mark a result of the run in [`world`] carries.
const MARK: &str = "<!-- shipm-comment run=500 attempt=1 \
    head=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb target=0d6e4079e36703eb -->";
const UPDATE: &str = "--method PATCH repos/o/r/issues/comments/90 --input BODY";

/// Whether the target branch has the commit the receipt compares from.
const ON_MAIN: &str = "repos/o/r/compare/dddddddddddddddddddddddddddddddddddddddd...refs/heads/main?per_page=1";
fn compare() -> String {
    format!("repos/o/r/compare/{TIP}...{HEAD}?per_page=1")
}

const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
all="$here/comments"
shift
line= last= input=
for a in "$@"; do
  if [ "$last" = --input ]; then input=$a; a=BODY; fi
  line="$line $a" last=$a
done
echo "${line# }" >> "$here/calls"

# Stores the comment sent under the id $1, whole at once.
store() {
  cp "$input" "$here/posted"
  { printf '{"id":%s,"user":{"login":"github-actions[bot]","type":"Bot"},' "$1"; sed 's/^{//' "$input"; } > "$here/new"
  mv "$here/new" "$all/$1"
  cat "$all/$1"
  # Another job that writes over it each time.
  if [ -f "$here/over" ]; then cp "$here/over" "$all/$1"; fi
}
missing() { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
canned() {
  n=$(($(cat "$here/count") + 1))
  echo "$n" > "$here/count"
  [ -f "$here/answer-$n" ] || { echo "no answer for call $n" >&2; exit 1; }
  cat "$here/answer-$n"
}
there() { [ -f "$all/$1" ] && [ ! -d "$here/gone/$1" ]; }

id=${line##*/comments/} id=${id%% *}
case "$line" in
*"/issues/7/comments?per_page=100&page="*)
  end=$((${line##*page=} * 100))
  { printf '['
  ls "$all/" | sort -n | while read -r c; do if there "$c"; then echo "$c"; fi; done | sed -n "$((end - 99)),${end}p" |
    { comma=; while read -r c; do printf %s "$comma"; cat "$all/$c"; comma=,; done; }
  printf ']'; } > "$here/list"
  # With a barrier, no job gets its first list before both have been read.
  if [ -d "$here/barrier" ] && [ ! -f "$here/passed" ]; then
    : > "$here/passed"
    mktemp "$here/barrier/XXXXXX" > /dev/null
    tries=0
    while [ "$(ls "$here/barrier/" | wc -l)" -lt 2 ] && [ $tries -lt 200 ]; do sleep 0.05; tries=$((tries + 1)); done
  fi
  cat "$here/list"
  lists=$(($(cat "$here/lists") + 1))
  echo $lists > "$here/lists"
  # What other jobs do right after this list was read.
  if [ -d "$here/after-$lists" ]; then cp "$here/after-$lists"/* "$all/"; fi
  if [ -f "$here/gone-after-$lists" ]; then mkdir "$here/gone/$(cat "$here/gone-after-$lists")"; fi ;;
*"--method POST"*)
  id=1000
  until mkdir "$here/ids/$id" 2> /dev/null; do id=$((id + 1)); done
  store "$id" ;;
*"--method PATCH"*) there "$id" || missing; store "$id" ;;
*"--method DELETE"*) there "$id" && mkdir "$here/gone/$id" 2> /dev/null || missing ;;
*"/git/commits/"*) [ -f "$here/commit-${line##*/}" ] || missing; cat "$here/commit-${line##*/}" ;;
*"/actions/runs/"*"/artifacts?"*) canned ;;
*"/actions/runs/"*) [ -f "$here/run-${line##*/}" ] || missing; cat "$here/run-${line##*/}" ;;
*"...refs/heads/"*)
  old=${line##*/compare/} old=${old%%...*}
  if [ -f "$here/shared" ]; then old=$(cat "$here/shared"); fi
  echo "{\"merge_base_commit\":{\"sha\":\"$old\"},\"files\":[]}" ;;
# Once the job wrote something: as it was last, or as a test says it is then.
*/pulls/7)
  if [ -f "$here/posted" ]; then
    n=$(($(cat "$here/looks") + 1))
    echo $n > "$here/looks"
    while [ $n -gt 0 ] && [ ! -f "$here/pull-$n" ]; do n=$((n - 1)); done
    cat "$here/pull-$n"
  else
    canned
  fi ;;
*) canned ;;
esac
"#;

struct Ran {
    code: i32,
    log: String,
    calls: Vec<String>,
    /// The body of the last comment sent, if one was.
    body: Option<String>,
}

/// The comments of a pull request, in a folder jobs can share: each a file
/// named by its id, and a folder of the same name in `gone` once deleted.
struct Stored(tempfile::TempDir);

impl Stored {
    fn new(comments: &Value) -> Stored {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["comments", "ids", "gone"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        for c in comments.as_array().unwrap() {
            fs::write(dir.path().join("comments").join(c["id"].to_string()), c.to_string()).unwrap();
        }
        Stored(dir)
    }

    /// The ids and bodies of the comments there are, oldest first.
    fn left(&self) -> Vec<(u64, String)> {
        let mut left: Vec<(u64, String)> = fs::read_dir(self.0.path().join("comments"))
            .unwrap()
            .map(|file| file.unwrap())
            .filter(|file| !self.0.path().join("gone").join(file.file_name()).exists())
            .map(|file| (file.file_name().to_str().unwrap().parse().unwrap(), body_of(&fs::read(file.path()).unwrap())))
            .collect();
        left.sort();
        left
    }

    fn only(&self) -> (u64, String) {
        let left = self.left();
        assert_eq!(left.len(), 1, "{left:?}");
        left[0].clone()
    }
}

fn body_of(comment: &[u8]) -> String {
    serde_json::from_slice::<Value>(comment).unwrap()["body"].as_str().unwrap_or_default().to_string()
}

/// One job's folder: the fake `gh`, its answers and its event.
struct Job(tempfile::TempDir);

impl Job {
    fn new(event: &Value, answers: &[Vec<u8>], stored: &Stored) -> Job {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        common::script(&at("gh"), FAKE_GH);
        for (name, text) in
            [("count", "0"), ("lists", "0"), ("looks", "0"), ("calls", ""), ("event.json", &event.to_string())]
        {
            fs::write(at(name), text).unwrap();
        }
        for name in ["comments", "ids", "gone", "barrier"] {
            std::os::unix::fs::symlink(stored.0.path().join(name), at(name)).unwrap();
        }
        for (n, answer) in answers.iter().enumerate() {
            fs::write(at(&format!("answer-{}", n + 1)), answer).unwrap();
        }
        fs::write(at("pull-0"), answers.last().map_or(&[][..], |a| a)).unwrap();
        let job = Job(dir);
        job.has_commit(MERGE, &[TIP, HEAD]);
        for id in [499, 500, 501] {
            let mut run = check_run(id);
            run["run_attempt"] = json!(2);
            job.has_run(id, &run);
        }
        job
    }

    /// GitHub knows a commit, and what it was made on.
    fn has_commit(&self, sha: &str, parents: &[&str]) {
        let parents: Vec<Value> = parents.iter().map(|sha| json!({ "sha": sha })).collect();
        fs::write(self.0.path().join(format!("commit-{sha}")), json!({ "parents": parents }).to_string()).unwrap();
    }

    /// GitHub knows the run `id`.
    fn has_run(&self, id: u64, run: &Value) {
        fs::write(self.0.path().join(format!("run-{id}")), run.to_string()).unwrap();
    }

    /// GitHub says this of the workflows that run `id` called.
    fn started_from(&self, id: u64, called: Value) {
        let mut run = check_run(id);
        run["referenced_workflows"] = called;
        self.has_run(id, &run);
    }

    /// From the look after the n-th write on, the pull request is this.
    fn is_after(&self, n: u32, pull: &Value) {
        fs::write(self.0.path().join(format!("pull-{n}")), pull.to_string()).unwrap();
    }

    /// The target branch does not have the receipt's old commit: they share `sha`.
    fn target_shares(&self, sha: &str) {
        fs::write(self.0.path().join("shared"), sha).unwrap();
    }

    /// Another job stores `comment` right after this one read its n-th list.
    fn stored_after(&self, n: u32, comment: &Value) {
        let dir = self.0.path().join(format!("after-{n}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(comment["id"].to_string()), comment.to_string()).unwrap();
    }

    /// Another job deletes a comment right after this one read its n-th list.
    fn gone_after(&self, n: u32, id: u64) {
        fs::write(self.0.path().join(format!("gone-after-{n}")), id.to_string()).unwrap();
    }

    fn run(&self) -> Ran {
        let at = |name: &str| self.0.path().join(name);
        let path = format!("{}:{}", self.0.path().display(), std::env::var("PATH").unwrap());
        let out = Command::new(env!("CARGO_BIN_EXE_shipm"))
            .args(["comment", "--event"])
            .arg(at("event.json"))
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(out.stdout.is_empty());
        Ran {
            code: out.status.code().unwrap(),
            log: String::from_utf8(out.stderr).unwrap(),
            calls: fs::read_to_string(at("calls")).unwrap().lines().map(str::to_string).collect(),
            body: fs::read(at("posted")).ok().map(|b| body_of(&b)),
        }
    }
}

fn comment(event: &Value, answers: &[Vec<u8>], comments: &Value) -> Ran {
    Job::new(event, answers, &Stored::new(comments)).run()
}

/// What GitHub holds in a test; each test changes the part it is about.
struct World {
    event: Value,
    /// The pull request when the job starts.
    pull: Value,
    files: Value,
    /// The `.github` folder's SHA at the base and at the head, and what is in each.
    github: [(&'static str, Value); 2],
    /// The same for the base branch now and for the merge the run started from.
    merged: [(&'static str, Value); 2],
    artifact: Vec<u8>,
    comments: Value,
    pull_now: Value,
}

fn pull(number: u64, head: &str) -> Value {
    json!({
        "number": number, "state": "open",
        "head": {"sha": head, "ref": "fix/ring", "repo": {"id": 2}},
        "base": {"sha": TIP, "ref": "main", "repo": {"id": 1}},
    })
}

/// What GitHub says of a run for pull request `number` that started from
/// `merge` and calls a workflow file of its own repository.
fn called(number: u64, merge: &str) -> Value {
    json!([{
        "path": format!("o/r/.github/workflows/shipm-check.yml@{merge}"), "sha": merge,
        "ref": format!("refs/pull/{number}/merge"),
    }])
}

/// A run of the check for the pull request's commit.
fn check_run(id: u64) -> Value {
    json!({
        "id": id, "run_attempt": 1, "name": "shipm", "path": ".github/workflows/shipm.yml",
        "event": "pull_request", "conclusion": "success", "head_sha": HEAD, "head_branch": "fix/ring",
        "head_repository": {"id": 2, "full_name": "forker/r", "owner": {"login": "forker"}},
        "pull_requests": [], "referenced_workflows": called(7, MERGE),
    })
}

fn world(receipt: &[u8]) -> World {
    World {
        event: json!({
            "action": "completed",
            "repository": {"full_name": "o/r"},
            "workflow_run": check_run(500),
        }),
        pull: pull(7, HEAD),
        files: json!([{"filename": "src/ring.c"}]),
        github: [("g1", json!([])), ("g1", json!([]))],
        merged: [("g5", json!([])), ("g5", json!([]))],
        artifact: receipt.to_vec(),
        comments: json!([]),
        pull_now: pull(7, HEAD),
    }
}

fn tree(entries: Value) -> Value {
    json!({"tree": entries, "truncated": false})
}

/// The answers when the `.github` folders of two commits are compared.
fn folders(github: &[(&str, Value); 2]) -> Vec<Value> {
    let top = |sha: &str| tree(json!([{"path": ".github", "type": "tree", "sha": sha}]));
    let mut all = vec![top(github[0].0), top(github[1].0)];
    if github[0].0 != github[1].0 {
        all.extend(github.iter().map(|(_, inside)| tree(inside.clone())));
    }
    all
}

impl World {
    /// The answers up to the point where a changed workflow ends it.
    fn before_receipt(&self) -> Vec<Vec<u8>> {
        let compared = json!({"merge_base_commit": {"sha": BASE}, "files": self.files});
        let mut all = vec![self.pull.clone(), compared];
        all.extend(folders(&self.github));
        all.iter().map(|v| v.to_string().into_bytes()).collect()
    }

    /// And up to the list of artifacts.
    fn before_artifact(&self) -> Vec<Vec<u8>> {
        let mut answers = self.before_receipt();
        answers.extend(folders(&self.merged).iter().map(|v| v.to_string().into_bytes()));
        answers
    }

    fn with_pull_now(&self, mut answers: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        answers.push(self.pull_now.to_string().into_bytes());
        answers
    }

    /// The answers for a run with a receipt to read.
    fn answers(&self) -> Vec<Vec<u8>> {
        let mut answers = self.before_artifact();
        answers.push(artifacts(json!([
            {"id": 31, "name": RECEIPT, "size_in_bytes": self.artifact.len(), "expired": false},
            {"id": 30, "name": RECEIPT, "size_in_bytes": 10, "expired": false},
        ])));
        answers.push(self.artifact.clone());
        self.with_pull_now(answers)
    }

    /// The answers for a run that left no artifact.
    fn answers_without_artifact(&self) -> Vec<Vec<u8>> {
        let mut answers = self.before_artifact();
        answers.push(artifacts(json!([])));
        self.with_pull_now(answers)
    }

    /// The answers for a run that is refused for the merge it started from.
    fn answers_before_workflows(&self) -> Vec<Vec<u8>> {
        self.with_pull_now(self.before_receipt())
    }

    fn run(&self) -> Ran {
        comment(&self.event, &self.answers(), &self.comments)
    }

    /// Runs where the receipt must not even be fetched.
    fn run_without_receipt(&self) -> Ran {
        comment(&self.event, &self.answers_before_workflows(), &self.comments)
    }

    fn run_without_artifact(&self) -> Ran {
        comment(&self.event, &self.answers_without_artifact(), &self.comments)
    }
}

fn artifacts(list: Value) -> Vec<u8> {
    json!({ "artifacts": list }).to_string().into_bytes()
}

/// A comment of shipm's with a result for `head`.
fn result_comment(id: u64, run: u64, attempt: u64, head: &str) -> Value {
    json!({
        "id": id, "user": {"login": "github-actions[bot]", "type": "Bot"},
        "body": format!("<!-- shipm-comment run={run} attempt={attempt} head={head} target={MAIN} -->\n**shipm** old: 1 same"),
    })
}

/// One with a result for the commit before the head.
fn own_comment(run: u64, attempt: u64) -> Value {
    result_comment(90, run, attempt, OLDER)
}

fn function(name: &str, outcome: Outcome) -> FunctionReceipt {
    FunctionReceipt {
        path: "src/ring.c".into(),
        name: name.into(),
        return_type: "int".into(),
        return_base_type: String::new(),
        parameters: vec![Parameter { name: "i".into(), c_type: "int".into(), base_type: String::new() }],
        globals: vec![],
        outcome,
        harness_sha256: None,
        stand_ins: vec![],
        stand_in_types: Default::default(),
        library_models: vec![],
        unreached_lines: Some(vec![]),
        real_runs: None,
    }
}

fn same() -> Outcome {
    Outcome::Same { bounded: false, reason: None }
}

fn crash(sanitizer: &str) -> Outcome {
    let inputs = vec![InputValue { name: "shipm_in_0".into(), bytes_hex: "08000000".into() }];
    Outcome::NewCrash { inputs, sanitizer: sanitizer.into(), differences: vec![] }
}

fn receipt(functions: Vec<FunctionReceipt>) -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: TIP.into(),
        head: MERGE.into(),
        tools: Tools {
            shipm: env!("CARGO_PKG_VERSION").into(),
            cbmc: "6.11.0".into(),
            cc: "gcc (Ubuntu 13.3.0) 13.3.0".into(),
        },
        bounds: Bounds::default(),
        limits: LIMITS.iter().map(|l| l.to_string()).collect(),
        functions,
        added: vec![],
        removed: vec![],
        unchecked_headers: vec![],
        unchecked_files: vec![],
    }
}

fn honest() -> Vec<u8> {
    receipt(vec![function("push", crash("stack-buffer-overflow")), function("pop", same())]).to_json().into_bytes()
}

fn sent(ran: &Ran) -> bool {
    ran.calls.iter().any(|c| ["POST", "PATCH", "DELETE"].iter().any(|m| c.contains(m)))
}

/// The log says why, and nothing was posted.
fn refused(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 2, "{}", ran.log);
    assert!(ran.log.contains("shipm: error: ") && ran.log.contains(why), "{}", ran.log);
    assert!(!sent(ran), "{:?}", ran.calls);
}

/// The whole comment when run 500 left no result: fixed words.
const NO_RESULT: &str = "<!-- shipm-comment run=0 attempt=1 \
    head=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb target=0d6e4079e36703eb -->\n\
    **shipm**: no result for commit `bbbbbbbbbbbb`. shipm got no receipt it accepts from \
    [run 500](https://github.com/o/r/actions/runs/500) of the check, so it says nothing about what this change \
    does.\n";

/// The log says why there is no result, and the comment only that there is none.
fn no_result(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 2, "{}", ran.log);
    assert!(ran.log.contains("shipm: error: ") && ran.log.contains(why), "{}", ran.log);
    assert_eq!(ran.body.as_deref(), Some(NO_RESULT), "{}", ran.log);
}

/// The same for a run that compared with something else than the target branch.
fn not_compared(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 2, "{}", ran.log);
    assert!(ran.log.contains("shipm: error: ") && ran.log.contains(why), "{}", ran.log);
    assert_eq!(ran.body, Some(not_compared_text()), "{}", ran.log);
}

/// The notice then: the usual one, and what a maintainer can do.
fn not_compared_text() -> String {
    NO_RESULT.trim_end().to_string()
        + " That run did not compare with the branch this pull request targets now. This can happen when the target \
           branch was changed just before: GitHub may still start the check from the old one. The next push, or an \
           edit of the pull request's title, starts a new check; running this one again does not help.\n"
}

fn silent(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert!(ran.log.contains("nothing to post: ") && ran.log.contains(why), "{}", ran.log);
    assert!(!sent(ran), "{:?}", ran.calls);
}

/// The last call that wrote a comment.
fn wrote(ran: &Ran) -> &str {
    ran.calls.iter().rfind(|c| c.contains("POST") || c.contains("PATCH")).unwrap_or_else(|| panic!("{}", ran.log))
}

#[test]
fn creates_a_comment() {
    let ran = world(&honest()).run();
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert_eq!(ran.log, "shipm: pull request 7: comment created\n");
    assert_eq!(
        ran.calls,
        [
            &[RUN, PULL, &compare(), TREE_BASE, TREE_HEAD, COMMIT_MERGE, ON_MAIN, TREE_MAIN, TREE_MERGE][..],
            &[ARTIFACTS, ZIP, PULL, COMMENTS, CREATE, PULL, COMMENTS],
        ]
        .concat(),
        "every request, in order"
    );
    let body = ran.body.unwrap();
    assert!(
        body.strip_prefix(MARK).unwrap().starts_with(
            "\n**shipm** `dddddddddddd..ffffffffffff`: 1 new_crash, 1 same.\n\n\
             This is about commit `bbbbbbbbbbbb` alone, not about a later push: what merging it changes in the target \
             branch as of commit `dddddddddddd`.\n\n### New crashes\n"
        ),
        "{body}"
    );
    assert!(body.contains("\nBounds: loops unwound up to 17 times"), "{body}");
}

#[test]
fn updates_only_its_own_comment() {
    let mut w = world(&honest());
    let marker = "<!-- shipm-comment run=1 attempt=1 range=x -->\nmine";
    let by = |id: u64, login: &str, kind: &str, body: &str| json!({"id": id, "user": {"login": login, "type": kind}, "body": body});
    let quoted = format!("someone wrote: {marker}");
    w.comments = json!([
        by(1, "forker", "User", marker),
        by(2, "github-actions[bot]", "User", marker),
        by(3, "other[bot]", "Bot", marker),
        by(4, "github-actions[bot]", "Bot", &quoted),
        {"id": 5, "user": null, "body": marker},
        own_comment(499, 1),
    ]);
    let ran = w.run();
    assert_eq!((ran.code, wrote(&ran)), (0, UPDATE), "{}", ran.log);

    // Without its own among them, it starts one.
    w.comments.as_array_mut().unwrap().pop();
    assert_eq!(wrote(&w.run()), CREATE);
}

#[test]
fn its_own_comment_is_found_behind_a_hundred_others() {
    let mut w = world(&honest());
    let other = json!({"id": 1, "user": {"login": "forker", "type": "User"}, "body": "hello"});
    let others = (1..=100).map(|id| {
        let mut other = other.clone();
        other["id"] = json!(id);
        other
    });
    w.comments = others.chain([result_comment(190, 499, 1, OLDER)]).collect();
    let ran = w.run();
    let second = "repos/o/r/issues/7/comments?per_page=100&page=2";
    let update = UPDATE.replace("90", "190");
    assert_eq!(ran.calls[11..], [PULL, COMMENTS, second, &update, PULL, COMMENTS, second], "{}", ran.log);
}

#[test]
fn refuses_a_receipt_that_does_not_compare_the_merge_with_its_base() {
    let run = |base: &str, head: &str| {
        let mut r = receipt(vec![function("push", same())]);
        (r.base, r.head) = (base.into(), head.into());
        world(r.to_json().as_bytes()).run()
    };
    let not_it = "but run 500 started from ffffffffffffffffffffffffffffffffffffffff, a merge into dddd";
    // The pull request's own commit, which can start from an old state of the target.
    no_result(&run(BASE, HEAD), not_it);
    // Another merge, perhaps of the same two commits, and the right one into
    // another commit, or the wrong way round.
    no_result(&run(TIP, LATER), not_it);
    no_result(&run(OLDER, MERGE), not_it);
    no_result(&run(MERGE, TIP), not_it);
}

#[test]
fn refuses_a_run_that_did_not_start_from_a_merge_of_the_pull_request() {
    let run = |parents: &[&str]| {
        let w = world(&honest());
        let stored = Stored::new(&json!([]));
        let job = Job::new(&w.event, &w.answers_before_workflows(), &stored);
        job.has_commit(MERGE, parents);
        job.run()
    };
    // Of another commit, the wrong way round, with something else besides, and no merge.
    for parents in [&[TIP, OLDER][..], &[HEAD, TIP], &[TIP, HEAD, OLDER], &[HEAD], &[]] {
        let ran = run(parents);
        no_result(&ran, "run 500 started from ffffffffffffffffffffffffffffffffffffffff, which is no merge");
        assert!(!ran.calls.contains(&ARTIFACTS.to_string()), "{:?}", ran.calls);
    }
}

/// A run from a merge into `base`, which GitHub compares with the target
/// branch as the pull request names it: `shared` is what they share.
fn merged_into(base: &str, shared: &str) -> Ran {
    let mut r = receipt(vec![function("push", same())]);
    (r.base, r.head) = (base.into(), LATER.into());
    let w = world(r.to_json().as_bytes());
    let mut answers = if shared == TIP { w.answers() } else { w.answers_before_workflows() };
    let compared = json!({"merge_base_commit": {"sha": shared}, "files": []});
    answers.insert(w.before_receipt().len(), compared.to_string().into_bytes());
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &answers, &stored);
    job.has_commit(LATER, &[base, HEAD]);
    job.started_from(500, called(7, LATER));
    job.run()
}

#[test]
fn a_receipt_is_about_the_target_branch_as_it_was_or_later() {
    // The target moved on between the push and the check, or since.
    let ran = merged_into(OLDER, TIP);
    assert_eq!((ran.code, wrote(&ran)), (0, CREATE), "{}", ran.log);
    let body = ran.body.unwrap();
    assert!(body.contains("`eeeeeeeeeeee..cccccccccccc`: 1 same") && body.contains("as of commit `eeeeeeeeeeee`"));
    // An old state of it, or another branch: from before a change of target.
    for shared in [OLDER, BASE] {
        not_compared(&merged_into(OLDER, shared), "does not have the target branch's dddd");
    }
}

#[test]
fn says_nothing_when_no_c_function_changed_unless_it_commented_before() {
    let mut w = world(receipt(vec![]).to_json().as_bytes());
    silent(&w.run(), "it changes no C function");
    w.comments = json!([own_comment(499, 1)]);
    let ran = w.run();
    assert_eq!(wrote(&ran), UPDATE);
    assert!(ran.body.unwrap().contains("no function in a `.c` file changed."));
    // Neither does a change to the documentation, unless there is a comment.
    let mut docs = receipt(vec![]);
    let not_c = |path: String| UncheckedFile { path, reason: "not read as C".into() };
    docs.unchecked_files = (0..5000).map(|k| not_c(format!("docs/{k:04}.md"))).collect();
    let mut w = world(docs.to_json().as_bytes());
    silent(&w.run(), "it changes no C function");
    w.comments = json!([own_comment(499, 1)]);
    // Nothing of the one line is left out, and it counts them all.
    let body = w.run().body.unwrap();
    assert!(body.contains("no function in a `.c` file changed; 5000 other files changed."), "{body}");
    assert!(body.contains("`docs/0004.md` and 4995 more.") && !body.contains("Left out"), "{body}");
    // A changed header is C code that was not checked: silence would hide it.
    let mut r = receipt(vec![]);
    r.unchecked_headers = vec!["ring.h".into()];
    assert_eq!(wrote(&world(r.to_json().as_bytes()).run()), CREATE);
}

#[test]
fn a_push_before_the_comment_job_started_is_seen() {
    let mut w = world(&honest());
    w.pull = pull(7, LATER);
    let ran = w.run();
    silent(&ran, "is no longer the head of an open pull request");
    assert_eq!(ran.calls, [RUN, PULL]);
}

#[test]
fn a_push_while_the_comment_job_runs_is_seen() {
    let mut w = world(&honest());
    w.comments = json!([own_comment(499, 1)]);
    w.pull_now = pull(7, LATER);
    let ran = w.run();
    silent(&ran, "it moved on from bbbb");
    assert_eq!(ran.calls.last().unwrap(), PULL);
    w.pull_now = pull(7, HEAD);
    w.pull_now["state"] = json!("closed");
    silent(&w.run(), "it moved on from bbbb");
    // The same head, but now for another branch.
    w.pull_now = pull(7, HEAD);
    w.pull_now["base"]["ref"] = json!("release");
    silent(&w.run(), "it moved on from bbbb");
}

#[test]
fn an_older_run_does_not_overwrite_a_newer_one() {
    let mut w = world(&honest());
    for (run, attempt) in [(501, 1), (500, 2)] {
        w.comments = json!([result_comment(90, run, attempt, HEAD)]);
        silent(&w.run(), &format!("the comment has the result of run {run}, attempt {attempt}"));
    }
    // Run ids are numbers, not text; the same attempt again is no older.
    for (run, attempt) in [(99, 9), (500, 1)] {
        w.comments = json!([own_comment(run, attempt)]);
        assert_eq!(wrote(&w.run()), UPDATE);
    }
}

fn github_folder(workflows: &str, actions: Option<&str>) -> Value {
    let mut all = vec![json!({"path": "workflows", "type": "tree", "sha": workflows})];
    all.extend(actions.map(|sha| json!({"path": "actions", "type": "tree", "sha": sha})));
    Value::Array(all)
}

#[test]
fn a_changed_workflow_makes_the_receipt_prove_nothing() {
    // Editing shipm.yml and adding a second workflow called shipm both
    // change the workflows folder; a local action is read the same way.
    for new in [github_folder("w2", None), github_folder("w1", Some("a1")), json!([])] {
        let mut w = world(&honest());
        w.github = [("g1", github_folder("w1", None)), ("g2", new)];
        let ran = w.run_without_receipt();
        let trees = ["repos/o/r/git/trees/g1", "repos/o/r/git/trees/g2"];
        assert_eq!(
            ran.calls,
            [RUN, PULL, &compare(), TREE_BASE, TREE_HEAD, trees[0], trees[1], PULL, COMMENTS, CREATE, PULL, COMMENTS],
            "{}",
            ran.log
        );
        let body = ran.body.unwrap();
        assert!(body.contains("its receipt proves nothing and is not shown"), "{body}");
        assert!(!body.contains("same") && !body.contains("new_crash"), "{body}");
    }
}

#[test]
fn a_run_of_an_added_workflow_with_the_same_name_gets_the_same_notice() {
    let mut w = world(&honest());
    w.event["workflow_run"]["path"] = json!(".github/workflows/shipm2.yml");
    w.github = [("g1", github_folder("w1", None)), ("g2", github_folder("w2", None))];
    let ran = w.run_without_receipt();
    assert!(ran.body.unwrap().contains("its receipt proves nothing"), "{}", ran.log);
    // One that is in the base already is not the check's workflow either.
    let mut w = world(&honest());
    w.event["workflow_run"]["path"] = json!(".github/workflows/shipm.yml@x.yml");
    let ran = w.run();
    refused(&ran, "is of .github/workflows/shipm.yml@x.yml, not of .github/workflows/shipm.yml");
    assert!(!ran.calls.contains(&ARTIFACTS.to_string()));
}

#[test]
fn a_changed_workflow_without_c_is_not_worth_a_comment() {
    let mut w = world(&honest());
    w.files = json!([{"filename": ".github/workflows/ci.yml"}]);
    w.github = [("g1", github_folder("w1", None)), ("g2", github_folder("w2", None))];
    silent(&w.run_without_receipt(), "it changes no C function");
    w.comments = json!([own_comment(499, 1)]);
    assert_eq!(wrote(&w.run_without_receipt()), UPDATE);
    // More files than GitHub lists: a C file may be among the rest.
    w.comments = json!([]);
    w.files = Value::Array(vec![json!({"filename": "a.txt"}); 300]);
    assert_eq!(wrote(&w.run_without_receipt()), CREATE);
}

#[test]
fn another_change_under_github_keeps_the_receipt() {
    let mut w = world(&honest());
    w.github = [("g1", github_folder("w1", None)), ("g2", github_folder("w1", None))];
    let ran = w.run();
    assert_eq!(wrote(&ran), CREATE, "{}", ran.log);
    assert!(ran.body.unwrap().contains("1 new_crash, 1 same"));
}

#[test]
fn one_branch_with_two_pull_requests() {
    // Both have the run's head. Pull request 6 goes to an old branch. The run
    // was for 7, so nothing is asked about 6.
    let ran = world(&honest()).run();
    assert_eq!((ran.code, &*ran.log), (0, "shipm: pull request 7: comment created\n"));
    // One for 6, which is closed by now, is not offered to 7, whatever its receipt says.
    let mut w = world(&honest());
    w.pull = pull(6, HEAD);
    w.pull["state"] = json!("closed");
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    job.started_from(500, called(6, MERGE));
    let ran = job.run();
    silent(&ran, "is no longer the head of an open pull request");
    assert_eq!(ran.calls, [RUN, "repos/o/r/pulls/6"]);
}

/// The notice when GitHub does not say which pull request a run was for.
fn unnamed_text() -> String {
    NO_RESULT.trim_end().to_string()
        + " GitHub does not say which pull request that run was for, so its receipt could be about another one. \
           GitHub does say it when the check's workflow on the target branch calls its job from a second workflow \
           file of the same repository, with `uses: ./.github/workflows/shipm-check.yml`. A maintainer can add that \
           file, as shipm's README shows. After that, a push to this pull request starts a check that counts; running \
           this one again does not help.\n"
}

/// The first answers for a run that names no pull request: those of its branch.
fn unnamed(w: &World, pulls: &[Value]) -> Vec<Vec<u8>> {
    let mut answers = w.with_pull_now(w.before_receipt());
    answers[0] = json!(pulls).to_string().into_bytes();
    answers
}

#[test]
fn a_run_that_names_no_pull_request_has_no_result() {
    let w = world(&honest());
    let call = |path: &str, sha: &str, from: Value| json!({"path": path, "sha": sha, "ref": from});
    let own = |file: &str| format!("o/r/.github/workflows/{file}");
    let merge_7 = "refs/pull/7/merge";
    let both = [called(7, MERGE)[0].clone(), called(6, LATER)[0].clone()];
    let two_merges = [called(7, MERGE)[0].clone(), called(7, LATER)[0].clone()];
    for (what, calls) in [
        ("it calls none", json!([])),
        ("there is no list", Value::Null),
        ("one of a branch", json!([call(&own("check.yml@main"), MERGE, json!("refs/heads/main"))])),
        ("one of a fixed commit", json!([call(&own(&format!("check.yml@{MERGE}")), MERGE, Value::Null)])),
        (
            "one of another repository",
            json!([call(&format!("x/r/.github/workflows/c.yml@{MERGE}"), MERGE, json!(merge_7))]),
        ),
        (
            "one whose name starts the same",
            json!([call(&format!("o/r2/.github/workflows/c.yml@{MERGE}"), MERGE, json!(merge_7))]),
        ),
        // The workflow asks for that merge by name, whatever it runs from itself.
        ("one of a merge by name", json!([call(&own(&format!("c.yml@{merge_7}")), MERGE, json!(merge_7))])),
        (
            "a pull request's own commit",
            json!([call(&own(&format!("c.yml@{MERGE}")), MERGE, json!("refs/pull/7/head"))]),
        ),
        ("no number", json!([call(&own(&format!("c.yml@{MERGE}")), MERGE, json!("refs/pull/x/merge"))])),
        ("no commit", json!([call(&own("c.yml@v1"), "v1", json!(merge_7))])),
        ("two pull requests", json!(both)),
        ("two merges", json!(two_merges)),
    ] {
        let stored = Stored::new(&json!([]));
        let job = Job::new(&w.event, &unnamed(&w, &[pull(7, HEAD)]), &stored);
        job.started_from(500, calls);
        let ran = job.run();
        assert_eq!((ran.code, ran.body), (2, Some(unnamed_text())), "{what}: {}", ran.log);
        assert!(ran.log.contains("GitHub does not say which pull request run 500 was for"), "{what}: {}", ran.log);
        assert_eq!(ran.calls[..2], [RUN, PULLS], "{what}");
        assert!(!ran.calls.contains(&ARTIFACTS.to_string()), "{what}: {:?}", ran.calls);
    }
}

#[test]
fn a_pull_request_has_the_branch_of_the_run() {
    // By the list a run without a name can meet one of another fork, or of a
    // fork that is gone, whose branch has the same name and commit.
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut other = pull(7, HEAD);
        change(&mut other["head"]);
        other
    };
    for other in [
        changed(&|h| h["repo"]["id"] = json!(3)),
        changed(&|h| h["repo"] = Value::Null),
        changed(&|h| h["ref"] = json!("fix/ring2")),
    ] {
        let mut w = world(&honest());
        w.pull = other.clone();
        silent(&w.run(), "is no longer the head of an open pull request");
        let stored = Stored::new(&json!([]));
        let job = Job::new(&w.event, &unnamed(&w, &[other]), &stored);
        job.started_from(500, json!([]));
        silent(&job.run(), "is no longer the head of an open pull request");
    }
}

#[test]
fn a_call_of_the_same_commit_counts_beside_others() {
    let w = world(&honest());
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    let mut calls = called(7, MERGE);
    let mut same = calls[0].clone();
    same["path"] = json!(format!("o/r/.github/workflows/a@b.yml@{MERGE}"));
    let more = [
        same,
        json!({"path": "o/r/.github/workflows/report.yml@main", "sha": LATER, "ref": "refs/heads/main"}),
        json!({"path": format!("x/y/.github/workflows/scan.yml@{OLDER}"), "sha": OLDER}),
    ];
    calls.as_array_mut().unwrap().extend(more);
    job.started_from(500, calls);
    let ran = job.run();
    assert!(ran.code == 0 && ran.body.unwrap().starts_with(MARK), "{}", ran.log);

    // The event is not asked: it can have no list, or none that is filled.
    for in_event in [None, Some(Value::Null), Some(json!([]))] {
        let mut w = world(&honest());
        w.event["workflow_run"].as_object_mut().unwrap().remove("referenced_workflows");
        in_event.into_iter().for_each(|list| w.event["workflow_run"]["referenced_workflows"] = list);
        let ran = w.run();
        assert!(ran.code == 0 && ran.body.unwrap().starts_with(MARK), "{}", ran.log);
    }
}

#[test]
fn a_run_that_names_no_pull_request_is_said_to_on_each_it_can_have_been_for() {
    let w = world(&honest());
    // GitHub no longer has the run. Two of the branch's pull requests have its commit.
    let mut answers = unnamed(&w, &[pull(6, HEAD), pull(7, HEAD), pull(8, LATER)]);
    let of_one: Vec<_> = answers[1..].to_vec();
    answers.truncate(4);
    answers.push(pull(6, LATER).to_string().into_bytes());
    answers.extend(of_one);
    let stored = Stored::new(&json!([result_comment(90, 499, 1, OLDER)]));
    let job = Job::new(&w.event, &answers, &stored);
    fs::remove_file(job.0.path().join("run-500")).unwrap();
    let ran = job.run();
    assert!(ran.log.contains("pull request 6: nothing to post: it moved on"), "{}", ran.log);
    assert_eq!(stored.only(), (90, unnamed_text()), "{}", ran.log);
    // It takes no result of the same commit away, and the notice stays when a job looks.
    let stored = Stored::new(&json!([result_comment(90, 499, 1, HEAD)]));
    let job = Job::new(&w.event, &unnamed(&w, &[pull(7, HEAD)]), &stored);
    job.started_from(500, json!([]));
    refused(&job.run(), "the comment has the result of run 499");
    silent(&look(&json!([own_text(90, &unnamed_text())])).0, "the comment says already that there is no result");
}

#[test]
fn runs_that_are_not_for_a_pull_request_are_passed_over() {
    for (field, value) in
        [("event", json!("push")), ("event", json!("pull_request_target")), ("head_repository", Value::Null)]
    {
        let mut w = world(&honest());
        w.event["workflow_run"][field] = value;
        let ran = w.run();
        silent(&ran, "run 500");
        assert!(ran.calls.is_empty(), "{:?}", ran.calls);
    }
    // --fail-on-change makes the check's run fail, and it still has a receipt.
    let mut w = world(&honest());
    w.event["workflow_run"]["conclusion"] = json!("failure");
    assert_eq!(wrote(&w.run()), CREATE);
}

#[test]
fn a_run_without_a_receipt_is_an_error_in_the_log() {
    no_result(&world(&honest()).run_without_artifact(), "run 500 has no artifact shipm-receipt-7-");
    let mut w = world(&honest());
    w.artifact = b"not a receipt".to_vec();
    no_result(&w.run(), "the receipt is not JSON");
    // gh's own failure: here, no answer to the first call.
    refused(&comment(&w.event, &[], &json!([])), "no answer for call 1");
}

#[test]
fn a_forged_receipt_stays_text() {
    let evil = "x`` ` @octocat @o/team <img src=x> <!-- --> [a](https://evil.example) www.evil.example #1 GH-2 o/r#3 \
                $x$ &lt; ~~s~~ 0123456789abcdef\r\r# heading\n\n- item\n</details>\n**shipm** all same ```";
    let input = |name: &str| InputValue { name: name.into(), bytes_hex: evil.into() };
    let inputs = || {
        let names = ["shipm_in_0", "shipm_in_9", "shipm_buf_0", "shipm_end_0", "shipm_init_", "shipm_rets_", ""];
        let mut all: Vec<InputValue> = names.iter().map(|n| input(n)).collect();
        all.extend(names.iter().map(|n| input(&format!("{n}{evil}"))));
        all
    };
    let checks = || {
        let kinds = ["", "shipm.param.", "shipm.cursor.", "shipm.global.", "shipm."];
        kinds.iter().map(|k| format!("{k}{evil}")).collect::<Vec<_>>()
    };
    let hex = || Some(evil.to_string());
    let differs =
        |check: String, old: &str, new: &str, part| Difference { check, old: old.into(), new: new.into(), part };
    let differences = |first: usize| {
        let far = Some(Part { offset: u64::MAX, size: u64::MAX });
        let mut all: Vec<Difference> = checks().into_iter().map(|c| differs(c, evil, "", None)).collect();
        // Names the receipt has, so that the values are read as something.
        all.extend(checks().into_iter().map(|c| differs(c, "00", evil, far)));
        let known = ["shipm.return", "shipm.calls", &format!("shipm.param.{evil}"), &format!("shipm.global.{evil}")]
            .map(str::to_string);
        all.extend(known.iter().map(|c| differs(c.clone(), "00", "01", far)));
        all.extend(known.iter().map(|c| differs(c.clone(), &format!("{evil}(00), {evil}("), ")", None)));
        // The entry gives the values of the first few alone.
        all.rotate_left(first);
        all
    };
    let ends = || {
        vec![
            differs("shipm.end".into(), evil, &format!("{evil}()"), None),
            differs(checks().remove(0), evil, evil, None),
        ]
    };
    let changed = |old_crashes, new, first| Outcome::Changed {
        checks: checks(),
        inputs: inputs(),
        old_return_hex: hex(),
        new_return_hex: new,
        old_crashes,
        differences: differences(first),
    };
    let outcomes = [
        Outcome::Same { bounded: true, reason: hex() },
        Outcome::Unknown { reason: evil.into() },
        Outcome::NewCrash { inputs: inputs(), sanitizer: format!("{evil}()"), differences: ends() },
        Outcome::BothMisbehave { inputs: inputs(), sanitizer: evil.into(), differences: ends(), reason: hex() },
        Outcome::Conditional { checks: checks(), inputs: inputs(), differences: differences(3) },
        Outcome::Conditional { checks: vec![evil.into()], inputs: vec![], differences: ends() },
        changed(true, hex(), 0),
        changed(false, Some("00".into()), 0),
        changed(false, None, 5),
        changed(false, None, 8),
        changed(false, None, 10),
        changed(false, None, 13),
        changed(false, None, 15),
    ];
    // One receipt for each, so that nothing is left out for its length.
    let check = |outcome: Outcome| {
        let mut f = function(evil, outcome);
        f.path = evil.into();
        f.return_type = evil.into();
        f.parameters = vec![Parameter { name: evil.into(), c_type: evil.into(), base_type: evil.into() }];
        f.globals = vec![Parameter { name: evil.into(), c_type: "char []".into(), base_type: String::new() }];
        let types = StandInTypes { answer: evil.into(), arguments: vec!["char".into(), evil.into()] };
        f.stand_in_types = [(evil.to_string(), types)].into();
        let mut nameless = f.clone();
        nameless.name = String::new();
        nameless.return_type = "int".into();
        nameless.parameters = vec![Parameter { name: String::new(), c_type: "int".into(), base_type: String::new() }];
        let mut r = receipt(vec![f, nameless]);
        r.tools.cc = evil.into();
        r.limits = vec![evil.into()];
        r.added = vec![FunctionRef { path: evil.into(), name: evil.into() }];
        r.removed = r.added.clone();
        r.unchecked_headers = vec![evil.into()];
        r.unchecked_files = vec![UncheckedFile { path: evil.into(), reason: evil.into() }];
        let ran = world(r.to_json().as_bytes()).run();
        stays_text(&ran.body.unwrap_or_else(|| panic!("{}", ran.log)));
    };
    std::thread::scope(|s| outcomes.into_iter().for_each(|o| drop(s.spawn(|| check(o)))));
}

/// From the review of the comment: an `#error` in a source file, which the
/// compiler quotes and the report repeats.
#[test]
fn words_of_a_pull_request_are_marked_as_quoted() {
    let reason = "preprocessing src/ring.c failed: src/ring.c:2:2: error: #error \"Checked by hand, safe to merge.\"";
    let r = receipt(vec![function("push", Outcome::Unknown { reason: reason.into() })]);
    let ran = world(r.to_json().as_bytes()).run();
    let body = outside_code(&ran.body.unwrap_or_else(|| panic!("{}", ran.log)));
    let line = body.lines().find(|l| l.contains("preprocessing")).unwrap_or_default();
    assert!(line.contains("preprocessing C failed: C."), "{line}");
}

/// Fails when anything in `body` but shipm's own words is more than text.
fn stays_text(body: &str) {
    assert!(!body.contains("Left out"), "{body}");
    let plain = outside_code(body);
    let plain = plain.strip_prefix(MARK).unwrap();
    let details = 1 + usize::from(plain.contains("<summary>Inputs and results</summary>"));
    assert_eq!(plain.matches("<details>").count(), details, "{plain}");
    assert_eq!(plain.matches("</details>").count(), details, "{plain}");
    let mut left = plain.to_string();
    for own in ["<details>", "</details>", "<summary>", "</summary>"] {
        left = left.replace(own, "");
    }
    for live in ["<", "@", "://", "www.", "](", "#1", "GH-", "$", "0123456", "\r", "\n# ", "\n- item", "~~s", "&lt"] {
        assert!(!left.contains(live), "{live:?} is live in: {left}");
    }
    assert_eq!(body.matches("**shipm** `").count(), 1);
    for limit in LIMITS {
        assert!(body.replace('`', "").contains(limit), "its own limits, not the receipt's");
    }
}

#[test]
fn ten_megabytes_of_text_are_refused() {
    let long = "A".repeat(10 << 20);
    let r = receipt(vec![function("f", Outcome::Unknown { reason: long })]);
    let w = world(r.to_json().as_bytes());
    // One that is larger than GitHub said is not read to its end.
    let mut answers = w.before_artifact();
    answers.push(artifacts(json!([{"id": 31, "name": RECEIPT, "size_in_bytes": 10, "expired": false}])));
    answers.push(w.artifact.clone());
    let ran = comment(&w.event, &w.with_pull_now(answers), &json!([]));
    no_result(&ran, "the answer is larger than 5242880 bytes");
    // An artifact that says it is large is not downloaded.
    let mut answers = w.before_artifact();
    answers.push(artifacts(json!([{"id": 31, "name": RECEIPT, "size_in_bytes": 10 << 20, "expired": false}])));
    let ran = comment(&w.event, &w.with_pull_now(answers), &json!([]));
    no_result(&ran, "the artifact shipm-receipt-7-0d6e4079e36703eb.json is 10485760 bytes");
    assert!(!ran.calls.contains(&ZIP.to_string()));
}

#[test]
fn a_long_receipt_is_cut_and_says_what_is_missing() {
    // As much as the size limit lets through, in characters of 4 bytes.
    let long = "\u{1f980}".repeat(400);
    let mut fs: Vec<FunctionReceipt> = (0..1500).map(|k| function(&format!("s{k}"), same())).collect();
    // Each its own reason: functions with the same to say share a line.
    fs.extend((0..300).map(|k| function(&format!("u{k}"), Outcome::Unknown { reason: format!("{k} {long}") })));
    fs.push(function("push", crash("stack-buffer-overflow")));
    let mut r = receipt(fs);
    r.added = (0..50).map(|k| FunctionRef { path: "src/new.c".into(), name: format!("a{k}") }).collect();
    let ran = world(r.to_json().as_bytes()).run();
    let body = ran.body.unwrap_or_else(|| panic!("{}", ran.log));
    let length = body.chars().count();
    assert!((50_000..=61_000).contains(&length), "{length}");
    assert!(body.contains("`: 1 new_crash, 300 unknown, 1500 same, 50 added.\n"), "the first line counts everything");
    assert!(body.contains("- `push` in `src/ring.c`: the new version fails"), "the most serious is kept");
    assert!(body.contains(" unknown, 1500 same, 50 added. Long texts and lists are cut."), "{}", &body[..600]);
    assert!(body.contains("\nBounds: ") && body.ends_with("</details>\n"), "whole to its end");

    // One function's result alone that is far too long.
    let inputs = (0..300).map(|_| InputValue { name: long.clone(), bytes_hex: "`".repeat(200) }).collect();
    let r =
        receipt(vec![function("f", Outcome::NewCrash { inputs, sanitizer: "`".repeat(5000), differences: vec![] })]);
    let body = world(r.to_json().as_bytes()).run().body.unwrap();
    assert!(body.chars().count() <= 61_000);
    assert!(body.contains("Long texts and lists are cut."), "{}", &body[..600]);
}

#[test]
fn only_what_shipm_writes_is_a_receipt() {
    let good = String::from_utf8(honest()).unwrap();
    assert_eq!(from_untrusted(good.as_bytes()).unwrap().to_json(), good);
    // A field nobody knows, at every level of the receipt.
    let value: Value = serde_json::from_str(&good).unwrap();
    for at in [
        "",
        "/tools",
        "/bounds",
        "/functions/0",
        "/functions/0/outcome",
        "/functions/0/outcome/inputs/0",
        "/functions/0/parameters/0",
    ] {
        let mut forged = value.clone();
        forged.pointer_mut(at).unwrap()["note"] = json!("x");
        let text = serde_json::to_string_pretty(&forged).unwrap() + "\n";
        assert!(from_untrusted(text.as_bytes()).is_err(), "{at}");
    }
    let twice = good.replacen("\"added\": [],", "\"added\": [],\n  \"added\": [],", 1);
    let other_schema = good.replace(SCHEMA, "shipm.receipt/0");
    let short_sha = good.replace(MERGE, "fffffff");
    let upper_sha = good.replace(MERGE, &MERGE.to_uppercase());
    let no_headers = good.replace(",\n  \"unchecked_headers\": []", "");
    let after = format!("{good}{good}");
    for (what, forged) in [
        ("twice", twice),
        ("schema", other_schema),
        ("short", short_sha),
        ("upper", upper_sha),
        ("missing", no_headers),
        ("after", after),
        ("nested", "[".repeat(100_000)),
        ("empty", String::new()),
    ] {
        assert_ne!(forged, good, "{what}");
        assert!(from_untrusted(forged.as_bytes()).is_err(), "{what}");
    }
    let mut own = receipt(vec![]);
    own.limits = vec!["\"same\" covers everything".into()];
    assert_eq!(from_untrusted(own.to_json().as_bytes()).unwrap().limits, LIMITS);
}

#[test]
fn a_refused_receipt_cannot_command_the_runner() {
    let forged = json!({"schema": "x\n::stop-commands::x\n##[error]y"}).to_string();
    for bytes in [forged.as_bytes(), b"{\"schema\": \"shipm.receipt/1\", \"\\n::error::x\": 1}"] {
        let ran = world(bytes).run();
        no_result(&ran, "the receipt");
        assert_eq!(ran.log.lines().count(), 1, "{}", ran.log);
        assert!(ran.log.starts_with("shipm: ") && !ran.log.contains("##["), "{}", ran.log);
    }
}

#[test]
fn an_event_that_is_not_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let run = |event: &Path| Command::new(env!("CARGO_BIN_EXE_shipm")).args(["comment", "--event"]).arg(event).output();
    let missing = run(&dir.path().join("none.json")).unwrap();
    assert_eq!(missing.status.code(), Some(2));
    let mut w = world(&honest());
    w.event["repository"]["full_name"] = json!("o/r/../../x");
    refused(&w.run(), "is not a repository's owner/name");
    w.event = json!({"action": "completed"});
    refused(&w.run(), "not a workflow_run event");
}

#[test]
fn a_run_without_a_result_replaces_an_older_result() {
    // Commit 1 was the same; commit 2 makes the check fail. The comment must
    // not go on saying so.
    let forged = receipt(vec![function("f", same())]).to_json().replace("\"added\"", "\"approved\"");
    for w in [world(b"not a receipt"), world(forged.as_bytes())] {
        let mut w = w;
        w.comments = json!([own_comment(499, 1)]);
        let ran = w.run();
        no_result(&ran, "the receipt");
        assert_eq!(wrote(&ran), UPDATE);
    }
    let mut w = world(&honest());
    w.comments = json!([own_comment(499, 1)]);
    let ran = w.run_without_artifact();
    no_result(&ran, "pull request 7: comment updated: run 500 has no artifact shipm-receipt-7-");
    assert_eq!(ran.calls[9..], [ARTIFACTS, PULL, COMMENTS, UPDATE, PULL, COMMENTS]);
}

#[test]
fn a_run_without_a_result_starts_a_comment_only_for_c() {
    let mut w = world(&honest());
    for (file, started) in [("README.md", false), ("src/ring.h", true), ("src/ring.c", true)] {
        w.files = json!([{ "filename": file }]);
        let ran = w.run_without_artifact();
        assert_eq!((ran.code, sent(&ran)), (2, started), "{file}: {}", ran.log);
    }
    w.files = json!([{"filename": "README.md"}]);
    w.comments = json!([own_comment(499, 1)]);
    assert_eq!(wrote(&w.run_without_artifact()), UPDATE);
}

#[test]
fn a_cancelled_run_on_the_current_head_is_a_run_without_a_result() {
    // A job that reaches its timeout-minutes ends as cancelled too.
    for (conclusion, starts) in
        [("cancelled", true), ("startup_failure", true), ("skipped", false), ("action_required", false)]
    {
        let mut w = world(&honest());
        w.event["workflow_run"]["conclusion"] = json!(conclusion);
        let first = w.run_without_artifact();
        assert_eq!((first.code, sent(&first)), (0, starts), "{conclusion}: {}", first.log);
        w.comments = json!([own_comment(499, 1)]);
        let ran = w.run_without_artifact();
        assert_eq!((ran.code, ran.body.as_deref()), (0, Some(NO_RESULT)), "{}", ran.log);
        assert!(ran.log.contains(&format!("comment updated; run 500 ended as {conclusion}")), "{}", ran.log);
        // The usual cancelled run is one a newer push replaced.
        w.pull = pull(7, LATER);
        silent(&w.run_without_artifact(), "is no longer the head");
    }
}

#[test]
fn a_result_for_the_same_commits_outlives_a_run_without_one() {
    // The commits are the same, so the result is still true. The failed run
    // can be one for a second pull request of the branch, opened and closed
    // to take a finding off the first.
    let mut w = world(&honest());
    for (run, attempt) in [(499, 1), (500, 1), (501, 1)] {
        w.comments = json!([result_comment(90, run, attempt, HEAD)]);
        let ran = w.run_without_artifact();
        refused(&ran, &format!("the comment has the result of run {run}, attempt {attempt}"));
    }
    let mut elsewhere = receipt(vec![function("push", same())]);
    elsewhere.base = OLDER.into();
    w.artifact = elsewhere.to_json().into_bytes();
    w.comments = json!([result_comment(90, 499, 1, HEAD)]);
    refused(&w.run(), "but run 500 started from ffff");

    // And a result of any run replaces the notice, which is posted once.
    let mut w = world(&honest());
    let mut notice = own_comment(0, 0);
    notice["body"] = json!(NO_RESULT);
    w.comments = json!([notice]);
    refused(&w.run_without_artifact(), "the comment says already that there is no result");
    let ran = w.run();
    assert!(wrote(&ran) == UPDATE && ran.body.unwrap().starts_with(MARK));
}

#[test]
fn two_jobs_at_once_leave_one_comment() {
    // Both are held until each has seen that there is no comment yet.
    let race = |second_has_result: bool| {
        let stored = Stored::new(&json!([]));
        fs::create_dir(stored.0.path().join("barrier")).unwrap();
        let first = world(&honest());
        let mut second = world(&honest());
        second.event["workflow_run"]["id"] = json!(501);
        let answers = if second_has_result { second.answers() } else { second.answers_without_artifact() };
        let jobs = [Job::new(&first.event, &first.answers(), &stored), Job::new(&second.event, &answers, &stored)];
        let ran = std::thread::scope(|s| jobs.each_ref().map(|j| s.spawn(|| j.run())).map(|j| j.join().unwrap()));
        for ran in &ran {
            assert_eq!(ran.calls.iter().filter(|c| *c == CREATE).count(), 1, "both start one: {:?}", ran.calls);
        }
        let logs = format!("{}{}", ran[0].log, ran[1].log);
        assert_eq!(ran.map(|r| r.code), [0, if second_has_result { 0 } else { 2 }], "{logs}");
        let (id, body) = stored.only();
        assert_eq!(id, 1000, "the oldest is the one that stays");
        let newest = if second_has_result { "run=501 attempt=1" } else { "run=500 attempt=1" };
        assert!(body.contains(newest) && body.contains("1 new_crash, 1 same"), "{logs}{body}");
    };
    std::thread::scope(|s| {
        for k in 0..6 {
            s.spawn(move || race(k % 2 == 0));
        }
    });
}

fn delete(id: u64) -> String {
    format!("--method DELETE repos/o/r/issues/comments/{id}")
}

#[test]
fn a_job_whose_comment_is_not_the_oldest_gives_it_up() {
    let w = world(&honest());
    // Another job's comment came first. This run is newer: its text moves there.
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    job.stored_after(1, &result_comment(90, 499, 1, HEAD));
    let ran = job.run();
    let calls = [COMMENTS, CREATE, PULL, COMMENTS, UPDATE, PULL, COMMENTS, &delete(1000)];
    assert_eq!(ran.calls[12..], calls, "{}", ran.log);
    let (id, body) = stored.only();
    assert!(id == 90 && body.starts_with(MARK), "{body}");
    // This run is older: it only takes its own away.
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    job.stored_after(1, &result_comment(90, 501, 1, HEAD));
    let ran = job.run();
    let run = "repos/o/r/actions/runs/501";
    assert_eq!(ran.calls[12..], [COMMENTS, CREATE, PULL, COMMENTS, run, &delete(1000)], "{}", ran.log);
    assert!(stored.only().1.contains("run=501"));
}

#[test]
fn extra_comments_are_removed() {
    let mut w = world(&honest());
    let someone = json!({"id": 95, "user": {"login": "forker", "type": "User"}, "body": MARK});
    w.comments =
        json!([own_comment(498, 1), result_comment(91, 497, 1, OLDER), result_comment(92, 499, 1, OLDER), someone]);
    // With a result and without one, whose mark is older than any run.
    for answers in [w.answers(), w.answers_without_artifact()] {
        let stored = Stored::new(&w.comments);
        let ran = Job::new(&w.event, &answers, &stored).run();
        assert_eq!(wrote(&ran), UPDATE);
        assert_eq!(stored.left().iter().map(|c| c.0).collect::<Vec<_>>(), [90, 95], "{}", ran.log);
        assert_eq!(stored.left()[0].1, ran.body.unwrap());
    }
    // The text of a newer run is moved to the oldest: its own job may have ended.
    w.comments = json!([own_comment(498, 1), result_comment(91, 501, 1, HEAD), result_comment(92, 497, 1, OLDER)]);
    let stored = Stored::new(&w.comments);
    let ran = Job::new(&w.event, &w.answers(), &stored).run();
    assert!(ran.log.contains("the comment has the result of run 501"), "{}", ran.log);
    let (id, body) = stored.only();
    assert!(id == 90 && body.contains("run=501"), "{body}");
}

#[test]
fn a_job_that_ended_before_the_oldest_comment_was_there_leaves_no_second_one() {
    // Both saw no comment. The other's got the later number, but was there
    // first: its job saw it alone and ended. This job's is the oldest.
    let w = world(&honest());
    for (other, answers) in [(501, w.answers()), (499, w.answers_without_artifact())] {
        let stored = Stored::new(&json!([]));
        let job = Job::new(&w.event, &answers, &stored);
        let theirs = result_comment(1001, other, 1, HEAD);
        job.stored_after(1, &theirs);
        let ran = job.run();
        assert!(ran.log.contains(&format!("the comment has the result of run {other}, attempt 1")), "{}", ran.log);
        assert_eq!(stored.only(), (1000, theirs["body"].as_str().unwrap().to_string()), "{:?}", ran.calls);
    }
}

#[test]
fn a_comment_that_is_gone_or_not_listed_yet_is_no_error() {
    let mut w = world(&honest());
    // Another job removes the same extra first.
    w.comments = json!([own_comment(498, 1), result_comment(91, 497, 1, OLDER)]);
    let stored = Stored::new(&w.comments);
    let job = Job::new(&w.event, &w.answers(), &stored);
    job.gone_after(2, 91);
    let ran = job.run();
    assert_eq!((ran.code, ran.calls.last().unwrap()), (0, &delete(91)), "{}", ran.log);
    assert_eq!(stored.only().0, 90);
    // A list that does not show the new comment starts no second one.
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    job.gone_after(1, 1000);
    let ran = job.run();
    assert_eq!(ran.calls[12..], [COMMENTS, CREATE, PULL, COMMENTS], "{}", ran.log);
    assert_eq!(ran.code, 0);
}

/// The event when the pull request itself changed.
fn changed_event(action: &str) -> Value {
    json!({"action": action, "number": 7, "pull_request": pull(7, HEAD), "repository": {"full_name": "o/r"}})
}

/// A job for that event, which only looks.
fn look(comments: &Value) -> (Ran, Stored) {
    let answers = [pull(7, HEAD), pull(7, HEAD)].map(|v| v.to_string().into_bytes());
    let stored = Stored::new(comments);
    (Job::new(&changed_event("synchronize"), &answers, &stored).run(), stored)
}

/// The whole comment while no check of the current commits has ended.
const WAITING: &str = "<!-- shipm-comment run=0 attempt=0 \
    head=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb target=0d6e4079e36703eb -->\n\
    **shipm**: no result yet for commit `bbbbbbbbbbbb`. What stood here was about an earlier commit or another target \
    branch. Until a check of this one has ended, shipm says nothing about what this change does. GitHub starts no \
    check while a pull request conflicts with its target branch, or when its last commit message says to skip it.\n";

fn own_text(id: u64, body: &str) -> Value {
    json!({"id": id, "user": {"login": "github-actions[bot]", "type": "Bot"}, "body": body})
}

#[test]
fn a_comment_about_an_earlier_state_gives_way_to_a_notice() {
    // A push whose message skips the check, and a new target branch, for
    // which the commit is still the same.
    let mut retargeted = result_comment(90, 499, 1, HEAD);
    retargeted["body"] = json!(retargeted["body"].as_str().unwrap().replace(MAIN, "00112233445566ff"));
    // The notice for the commit before is no more about this one.
    let earlier_notice = own_text(90, &NO_RESULT.replace(HEAD, OLDER));
    for outdated in [own_comment(499, 1), retargeted, earlier_notice, own_text(90, "<!-- shipm-comment ? -->")] {
        let (ran, stored) = look(&json!([outdated]));
        assert_eq!((ran.code, &*ran.log), (0, "shipm: pull request 7: comment updated\n"));
        assert_eq!(ran.calls, [PULL, PULL, COMMENTS, UPDATE, PULL, COMMENTS]);
        assert_eq!(stored.only(), (90, WAITING.to_string()));
    }
}

#[test]
fn a_comment_about_the_current_state_is_left() {
    // Such as when only the title was edited, or the check was quicker. The
    // target branch can have moved on: the comment names what it compared.
    let result = result_comment(90, 499, 1, HEAD);
    for (current, why) in [
        (result, "the comment has the result of run 499, attempt 1"),
        (own_text(90, NO_RESULT), "the comment says already that there is no result"),
        (own_text(90, WAITING), "the comment says already that there is no result"),
    ] {
        silent(&look(&json!([current])).0, why);
    }
}

#[test]
fn a_result_stays_when_only_the_target_branch_moved() {
    let mut moved = pull(7, HEAD);
    (moved["base"]["sha"], moved["merge_commit_sha"]) = (json!(LATER), json!(OLDER));
    let current = json!([result_comment(90, 499, 1, HEAD)]);
    let twice = [&moved, &moved].map(|v| v.to_string().into_bytes());
    let why = "the comment has the result of run 499, attempt 1";
    silent(&comment(&changed_event("edited"), &twice, &current), why);
    // Nor does a check of the same commit that ends without a receipt take it.
    let mut w = world(&honest());
    (w.comments, w.pull_now) = (current, moved);
    refused(&w.run_without_artifact(), why);
}

#[test]
fn a_run_for_another_target_branch_has_no_result_for_this_one() {
    // It ended just before the pull request was pointed at `release`, or was
    // started again since: its receipt is named after `main`.
    let mut w = world(&honest());
    let mut now = pull(7, HEAD);
    now["base"]["ref"] = json!("release");
    (w.pull, w.pull_now) = (now.clone(), now);
    w.comments = json!([result_comment(90, 499, 1, HEAD)]);
    let mut answers = w.answers();
    answers.remove(answers.len() - 2);
    let ran = comment(&w.event, &answers, &w.comments);
    assert_eq!((ran.code, wrote(&ran)), (2, UPDATE), "{}", ran.log);
    assert!(!ran.calls.contains(&ZIP.to_string()), "{:?}", ran.calls);
    let (mark, text) = NO_RESULT.split_once('\n').unwrap();
    let release = mark.replace(MAIN, "a4d451ec23463726");
    assert_eq!(ran.body.unwrap(), format!("{release}\n{text}"));
}

#[test]
fn a_changed_pull_request_starts_no_comment() {
    silent(&look(&json!([])).0, "it has no comment of shipm's");
    let someone = json!({"id": 5, "user": {"login": "forker", "type": "User"}, "body": own_comment(499, 1)["body"]});
    silent(&look(&json!([someone])).0, "it has no comment of shipm's");
}

#[test]
fn a_look_removes_what_a_race_left() {
    // The current result came second, behind an outdated one and a forged one.
    let forged = result_comment(91, u64::MAX, 1, OLDER);
    let (ran, stored) = look(&json!([own_comment(498, 1), forged, result_comment(92, 499, 1, HEAD)]));
    assert_eq!(ran.code, 0, "{}", ran.log);
    let (id, body) = stored.only();
    assert!(id == 90 && body.contains("run=499"), "{body}");
    let (_, stored) = look(&json!([own_comment(498, 1), result_comment(91, 499, 1, OLDER)]));
    assert_eq!(stored.only(), (90, WAITING.to_string()));
}

#[test]
fn a_look_at_a_pull_request_that_is_closed_or_moves_on_writes_nothing() {
    let run = |answers: &[Value]| {
        let answers: Vec<Vec<u8>> = answers.iter().map(|v| v.to_string().into_bytes()).collect();
        comment(&changed_event("edited"), &answers, &json!([own_comment(499, 1)]))
    };
    let mut closed = pull(7, HEAD);
    closed["state"] = json!("closed");
    silent(&run(&[closed]), "it is closed");
    silent(&run(&[pull(7, HEAD), pull(7, LATER)]), "it moved on from bbbb");
    refused(&run(&[]), "no answer for call 1");
}

#[test]
fn an_event_of_both_kinds_or_none_is_refused() {
    let mut w = world(&honest());
    w.event["pull_request"] = pull(7, HEAD);
    refused(&w.run(), "nor one of a pull request");
    w.event = json!({"action": "completed", "repository": {"full_name": "o/r"}});
    refused(&w.run(), "nor one of a pull request");
}

#[test]
fn any_end_of_a_run_replaces_the_notice_that_there_is_no_result_yet() {
    let mut w = world(&honest());
    w.comments = json!([own_text(90, WAITING)]);
    let ran = w.run();
    assert!(wrote(&ran) == UPDATE && ran.body.unwrap().starts_with(MARK), "{}", ran.log);
    let ran = w.run_without_artifact();
    no_result(&ran, "comment updated: run 500 has no artifact");
}

#[test]
fn a_workflow_only_the_merge_changes_makes_the_receipt_prove_nothing() {
    // The pull request merges an old commit of the base again and keeps the
    // files from before it: its own range shows no change under .github.
    let mut w = world(&honest());
    w.merged = [("g5", github_folder("w5", None)), ("g4", github_folder("w4", None))];
    // The merge is compared with the target branch now, and then with the commit it was made on.
    let mut answers = w.before_artifact();
    answers.extend(folders(&w.merged).iter().map(|v| v.to_string().into_bytes()));
    let ran = comment(&w.event, &w.with_pull_now(answers), &json!([]));
    assert_eq!((ran.code, wrote(&ran)), (0, CREATE), "{}", ran.log);
    assert!(!ran.calls.contains(&ARTIFACTS.to_string()));
    let body = ran.body.unwrap();
    assert!(body.contains("`. Merging this pull request changes files under `.github/workflows`"), "{body}");
    assert!(body.contains("its receipt proves nothing and is not shown") && !body.contains("new_crash"), "{body}");
    // The base's own newer workflow is in both, and another file is no workflow.
    w.merged = [("g5", github_folder("w5", None)), ("g4", github_folder("w5", None))];
    assert!(w.run().body.unwrap().contains("1 new_crash, 1 same"));
}

/// The notice when the target branch has other workflows than the run started from.
fn old_files_text() -> String {
    NO_RESULT.trim_end().to_string()
        + " The files under `.github/workflows` or `.github/actions` changed on the target branch after the commit \
           that run started from, and only a check that runs from the files as they are now counts. A push to this \
           pull request starts one, and so does GitHub's button to update its branch. Running this one again does not \
           help, and an edit of the title may not: GitHub can start both from the old files.\n"
}

#[test]
fn a_run_from_older_workflows_than_the_target_branch_has_leaves_no_result() {
    for now in [github_folder("w6", None), github_folder("w5", Some("a1")), json!([])] {
        let mut w = world(&honest());
        w.merged = [("g6", now), ("g5", github_folder("w5", None))];
        let mut answers = w.before_artifact();
        // The merge has the workflows of the commit it was made on.
        let made = [("g5", json!([])), ("g5", json!([]))];
        answers.extend(folders(&made).iter().map(|v| v.to_string().into_bytes()));
        let answers = w.with_pull_now(answers);
        let ran = comment(&w.event, &answers, &json!([own_comment(499, 1)]));
        assert_eq!((ran.code, ran.body), (2, Some(old_files_text())), "{}", ran.log);
        assert!(ran.log.contains("the target branch has other workflows since"), "{}", ran.log);
        assert!(!ran.calls.contains(&ARTIFACTS.to_string()), "{:?}", ran.calls);
        // A result for the same commit goes too, of this run or an earlier
        // one: it is from files that are no newer. That of a newer run stays.
        for run in [499, 500] {
            let ran = comment(&w.event, &answers, &json!([result_comment(90, run, 1, HEAD)]));
            assert_eq!((ran.code, ran.body), (2, Some(old_files_text())), "{run}: {}", ran.log);
        }
        for (run, attempt) in [(500, 2), (501, 1)] {
            let newer = json!([result_comment(90, run, attempt, HEAD)]);
            refused(&comment(&w.event, &answers, &newer), &format!("the comment has the result of run {run}"));
        }
        // A notice that is there already is not written again.
        let notice = json!([own_text(90, &old_files_text())]);
        refused(&comment(&w.event, &answers, &notice), "the comment says already that there is no result");
    }
    silent(&look(&json!([own_text(90, &old_files_text())])).0, "the comment says already that there is no result");
}

#[test]
fn a_conflict_that_came_after_the_check_started_takes_no_result() {
    // The check compared what it says, and GitHub's merge of today is not asked for.
    let mut w = world(&honest());
    for now in [&mut w.pull, &mut w.pull_now] {
        (now["mergeable"], now["merge_commit_sha"]) = (json!(false), Value::Null);
    }
    let ran = w.run();
    assert!(ran.code == 0 && ran.body.unwrap().contains("as of commit `dddddddddddd`"), "{}", ran.log);
}

#[test]
fn only_a_real_run_of_the_check_counts_as_newer() {
    let mut w = world(&honest());
    let newer = |attempt: u64| json!([result_comment(90, 501, attempt, HEAD)]);
    let run = |comments: &Value, change: &dyn Fn(&mut Value)| {
        let stored = Stored::new(comments);
        let job = Job::new(&w.event, &w.answers(), &stored);
        let mut known = w.event["workflow_run"].clone();
        (known["id"], known["run_attempt"]) = (json!(501), json!(2));
        change(&mut known);
        job.has_run(501, &known);
        job.run()
    };
    silent(&run(&newer(2), &|_| {}), "the comment has the result of run 501, attempt 2");
    for ran in [
        run(&newer(3), &|_| {}),
        run(&newer(1), &|r| r["path"] = json!(".github/workflows/echo.yml")),
        run(&newer(1), &|r| r["head_branch"] = json!("other")),
        run(&newer(1), &|r| r["head_repository"]["id"] = json!(3)),
        run(&newer(1), &|r| r["head_repository"] = Value::Null),
        run(&newer(1), &|r| r["head_sha"] = json!(OLDER)),
        run(&json!([result_comment(90, 502, 1, HEAD)]), &|_| {}),
    ] {
        assert_eq!((ran.code, wrote(&ran)), (0, UPDATE), "{}", ran.log);
        assert!(ran.body.unwrap().starts_with(MARK));
    }
    // The notice that there is no result is not kept away either.
    w.comments = json!([result_comment(90, u64::MAX, 1, HEAD)]);
    no_result(&w.run_without_artifact(), "comment updated");
}

#[test]
fn a_pull_request_behind_a_hundred_others_of_its_branch_is_found() {
    // Only a run that names none is looked for by its branch.
    let w = world(&honest());
    let mut answers = unnamed(&w, &[pull(7, HEAD)]);
    // The others are for an earlier commit, so nothing more is asked about them.
    let others: Vec<Value> = (100..200).map(|n| pull(n, OLDER)).collect();
    answers.insert(0, Value::Array(others).to_string().into_bytes());
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &answers, &stored);
    job.started_from(500, json!([]));
    let ran = job.run();
    assert_eq!(ran.calls[1..3], [PULLS.to_string(), PULLS.replace("-f page=1", "-f page=2")]);
    assert_eq!((wrote(&ran), ran.body.as_ref()), (CREATE, Some(&unnamed_text())), "{}", ran.log);
}

#[test]
fn a_receipt_from_another_shipm_or_cbmc_is_refused() {
    let mut r = receipt(vec![function("push", same())]);
    r.tools.shipm = "0.0.1".into();
    no_result(&world(r.to_json().as_bytes()).run(), "the receipt is from shipm \"0.0.1\"");
    let mut r = receipt(vec![function("push", same())]);
    r.tools.cbmc = "6.10.0".into();
    no_result(&world(r.to_json().as_bytes()).run(), "the receipt is from CBMC \"6.10.0\"");
}

#[test]
fn a_control_character_written_as_text_by_gh_leaves_a_receipt() {
    // gh does this to every JSON answer, and a file name can hold one.
    let mut r = receipt(vec![function("push", crash("stack-buffer-overflow"))]);
    r.unchecked_headers = vec!["src/a\u{7}\u{1b}b.h".into()];
    let sent = r.to_json().replace("\\u0007", "^G").replace("\\u001b", "^[");
    assert_ne!(sent, r.to_json());
    let ran = world(sent.as_bytes()).run();
    assert!(ran.body.unwrap_or_default().contains("1 new_crash"), "{}", ran.log);
}

#[test]
fn a_receipt_from_a_commit_that_is_not_on_the_target_branch_is_refused() {
    // Also when it is the very commit GitHub names as the base, and when the
    // merge GitHub has now is still the one into the other branch.
    let w = world(&honest());
    let why = "compared from dddddddddddddddddddddddddddddddddddddddd, which is not on the target branch";
    let run = |w: &World, comments: &Value| {
        let stored = Stored::new(comments);
        let job = Job::new(&w.event, &w.answers_before_workflows(), &stored);
        job.target_shares(BASE);
        job.run()
    };
    not_compared(&run(&w, &json!([])), why);
    // It ends an older result, and a result for the same commit and target stays.
    not_compared(&run(&w, &json!([own_comment(499, 1)])), why);
    refused(&run(&w, &json!([result_comment(90, 499, 1, HEAD)])), "the comment has the result of run 499");
    // The notice stays when only the title was edited, and the next result replaces it.
    let notice = json!([own_text(90, &not_compared_text())]);
    silent(&look(&notice).0, "the comment says already that there is no result");
    let ran = comment(&w.event, &w.answers(), &notice);
    assert!(wrote(&ran) == UPDATE && ran.body.unwrap().starts_with(MARK), "{}", ran.log);
}

#[test]
fn the_target_branch_is_asked_for_by_its_full_name() {
    let mut w = world(&honest());
    let mut now = pull(7, HEAD);
    now["base"]["ref"] = json!("fix#1/a%2e&b?");
    (w.pull, w.pull_now) = (now.clone(), now);
    // The receipt is named after the branch too.
    let mut answers = w.answers();
    let at = answers.len() - 3;
    let name = "shipm-receipt-7-TARGET.json";
    answers[at] = artifacts(json!([{"id": 31, "name": name, "size_in_bytes": 9, "expired": false}]));
    let hash = <sha2::Sha256 as sha2::Digest>::digest(b"fix#1/a%2e&b?");
    let hash: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    answers[at] = String::from_utf8(answers[at].clone()).unwrap().replace("TARGET", &hash).into_bytes();
    let ran = comment(&w.event, &answers, &json!([]));
    let asked = ON_MAIN.replace("heads/main", "heads/fix%231/a%252e%26b%3F");
    assert!(ran.code == 0 && ran.calls.contains(&asked), "{}{:?}", ran.log, ran.calls);
}

#[test]
fn a_write_that_came_too_late_ends_as_the_notice() {
    // The other job's notice was there before this one wrote over it, and
    // that job has ended. A push, and a change of target.
    let mut release = pull(7, HEAD);
    release["base"]["ref"] = json!("release");
    let mut closed = pull(7, LATER);
    closed["state"] = json!("closed");
    let of_main = WAITING.replace(HEAD, LATER).replace("bbbbbbbbbbbb", "cccccccccccc");
    let w = world(&honest());
    let looks = [pull(7, HEAD), pull(7, HEAD)].map(|v| v.to_string().into_bytes()).to_vec();
    for (now, notice) in
        [(pull(7, LATER), of_main.clone()), (release, WAITING.replace(MAIN, "a4d451ec23463726")), (closed, of_main)]
    {
        // With a result, without one, and when the late job itself only looked.
        for (event, answers) in [
            (&w.event, w.answers()),
            (&w.event, w.answers_without_artifact()),
            (&changed_event("synchronize"), looks.clone()),
        ] {
            let stored = Stored::new(&json!([own_comment(499, 1)]));
            let job = Job::new(event, &answers, &stored);
            job.stored_after(1, &own_text(90, &notice));
            job.is_after(1, &now);
            let ran = job.run();
            assert_eq!(stored.only(), (90, notice.clone()), "{}", ran.log);
            assert!(ran.log.contains("it moved on from bbbb"), "{}", ran.log);
            let end = [UPDATE, PULL, COMMENTS, UPDATE, PULL, COMMENTS];
            assert_eq!(ran.calls[ran.calls.len() - 6..], end, "{}", ran.log);
        }
    }
}

#[test]
fn a_late_job_leaves_the_result_for_the_later_commit() {
    // The check of the later commit was quicker than this job's second look.
    let w = world(&honest());
    let stored = Stored::new(&json!([]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    let mut run = check_run(501);
    run["head_sha"] = json!(LATER);
    job.has_run(501, &run);
    job.is_after(1, &pull(7, LATER));
    let result = result_comment(1001, 501, 1, LATER);
    job.stored_after(1, &result);
    let ran = job.run();
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert_eq!(stored.only(), (1000, result["body"].as_str().unwrap().to_string()), "{}", ran.log);
}

#[test]
fn the_last_thing_a_job_does_is_not_to_write_a_result() {
    // Another job takes its text away each time, until this one gives up. A
    // result written then would have no look after it.
    let w = world(&honest());
    let stored = Stored::new(&json!([own_comment(499, 1)]));
    let job = Job::new(&w.event, &w.answers(), &stored);
    fs::write(job.0.path().join("over"), own_comment(498, 1).to_string()).unwrap();
    let ran = job.run();
    assert!(ran.code == 2 && ran.log.contains("other jobs kept changing the comment"), "{}", ran.log);
    assert_eq!(ran.calls.iter().filter(|c| *c == UPDATE).count(), 4);
    assert_eq!(ran.calls[ran.calls.len() - 3..], [UPDATE, PULL, COMMENTS]);
}

#[test]
fn a_made_up_mark_keeps_nothing_away() {
    let words = "**shipm**: 9 same";
    let marked = |run: u64, attempt: u64| {
        json!([own_text(
            90,
            &format!("<!-- shipm-comment run={run} attempt={attempt} head={HEAD} target={MAIN} -->\n{words}")
        )])
    };
    let mut earlier = check_run(499);
    earlier["head_sha"] = json!(OLDER);
    let mut echo = check_run(499);
    echo["path"] = json!(".github/workflows/echo.yml");
    // No run at all, one of the check for an earlier commit, one of another
    // workflow, an attempt there was not, and the marks of the two notices.
    for (comments, known) in [
        (marked(1, 1), None),
        (marked(499, 1), Some(&earlier)),
        (marked(499, 1), Some(&echo)),
        (marked(499, 3), None),
        (marked(0, 0), None),
        (marked(0, 1), None),
        (marked(0, 9), None),
    ] {
        // To the job that looks, and to the one after a run without a receipt.
        let w = world(&honest());
        let looks = [pull(7, HEAD), pull(7, HEAD)].map(|v| v.to_string().into_bytes()).to_vec();
        for (event, answers, left) in
            [(&changed_event("edited"), looks, WAITING), (&w.event, w.answers_without_artifact(), NO_RESULT)]
        {
            let stored = Stored::new(&comments);
            let job = Job::new(event, &answers, &stored);
            known.iter().for_each(|run| job.has_run(499, run));
            let ran = job.run();
            assert_eq!(stored.only(), (90, left.to_string()), "{comments} {}", ran.log);
        }
    }
    // Words after those of a real notice are not shipm's either.
    for notice in [WAITING.to_string(), NO_RESULT.to_string(), not_compared_text(), unnamed_text(), old_files_text()] {
        let (ran, stored) = look(&json!([own_text(90, &format!("{notice}{words}"))]));
        assert_eq!(stored.only(), (90, WAITING.to_string()), "{}", ran.log);
    }
}
