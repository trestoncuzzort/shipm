//! `shipm comment` against a fake `gh`, first on `PATH`: it answers its n-th
//! call with the n-th canned answer and records the call, so each test names
//! every request made to GitHub, in order. No test touches the network.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};
use shipm::harness::Bounds;
use shipm::model::{InputValue, Outcome};
use shipm::receipt::{
    from_untrusted, FunctionReceipt, FunctionRef, Parameter, Receipt, Tools, UncheckedFile, LIMITS, SCHEMA,
};

const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const LATER: &str = "cccccccccccccccccccccccccccccccccccccccc";
/// The base branch's tip, which is past where the pull request starts.
const TIP: &str = "dddddddddddddddddddddddddddddddddddddddd";

const PULLS: &str = "--method GET repos/o/r/pulls -f state=open -f head=forker:fix/ring -f per_page=100";
const TREE_BASE: &str = "repos/o/r/git/trees/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TREE_HEAD: &str = "repos/o/r/git/trees/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ARTIFACTS: &str = "repos/o/r/actions/runs/500/artifacts?name=shipm-receipt&per_page=100";
const ZIP: &str = "repos/o/r/actions/artifacts/31/zip";
const COMMENTS: &str = "repos/o/r/issues/7/comments?per_page=100&page=1";
const PULL: &str = "repos/o/r/pulls/7";
const CREATE: &str = "--method POST repos/o/r/issues/7/comments --input BODY";
const UPDATE: &str = "--method PATCH repos/o/r/issues/comments/90 --input BODY";

fn compare() -> String {
    format!("repos/o/r/compare/{TIP}...{HEAD}?per_page=1")
}

const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
n=$(($(cat "$here/count") + 1))
echo "$n" > "$here/count"
shift
line= last=
for a in "$@"; do
  if [ "$last" = --input ]; then cp "$a" "$here/posted"; a=BODY; fi
  line="$line $a" last=$a
done
echo "${line# }" >> "$here/calls"
[ -f "$here/answer-$n" ] || { echo "no answer for call $n" >&2; exit 1; }
cat "$here/answer-$n"
"#;

struct Ran {
    code: i32,
    log: String,
    calls: Vec<String>,
    /// The body of the comment sent, if one was.
    body: Option<String>,
}

fn comment(event: &Value, answers: &[Vec<u8>]) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("gh"), FAKE_GH).unwrap();
    fs::set_permissions(at("gh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(at("count"), "0").unwrap();
    fs::write(at("calls"), "").unwrap();
    fs::write(at("event.json"), event.to_string()).unwrap();
    for (n, answer) in answers.iter().enumerate() {
        fs::write(at(&format!("answer-{}", n + 1)), answer).unwrap();
    }
    let path = format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_shipm"))
        .args(["comment", "--event"])
        .arg(at("event.json"))
        .env("PATH", path)
        .output()
        .unwrap();
    assert!(out.stdout.is_empty());
    let posted = fs::read(at("posted")).ok().map(|b| serde_json::from_slice::<Value>(&b).unwrap());
    Ran {
        code: out.status.code().unwrap(),
        log: String::from_utf8(out.stderr).unwrap(),
        calls: fs::read_to_string(at("calls")).unwrap().lines().map(str::to_string).collect(),
        body: posted.map(|p| p["body"].as_str().unwrap().to_string()),
    }
}

/// What GitHub holds in a test; each test changes the part it is about.
struct World {
    event: Value,
    pulls: Value,
    files: Value,
    /// The `.github` folder's SHA at the base and at the head, and what is in each.
    github: [(&'static str, Value); 2],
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

fn world(receipt: &[u8]) -> World {
    World {
        event: json!({
            "action": "completed",
            "repository": {"full_name": "o/r"},
            "workflow_run": {
                "id": 500, "run_attempt": 1, "name": "shipm", "path": ".github/workflows/shipm.yml",
                "event": "pull_request", "conclusion": "success", "head_sha": HEAD, "head_branch": "fix/ring",
                "head_repository": {"id": 2, "full_name": "forker/r", "owner": {"login": "forker"}},
                "pull_requests": [],
            },
        }),
        pulls: json!([pull(7, HEAD)]),
        files: json!([{"filename": "src/ring.c"}]),
        github: [("g1", json!([])), ("g1", json!([]))],
        artifact: zipped(receipt),
        comments: json!([]),
        pull_now: pull(7, HEAD),
    }
}

/// An artifact as `actions/upload-artifact` stores it.
fn zipped(receipt: &[u8]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("receipt.json"), receipt).unwrap();
    let done = Command::new("zip").args(["-q", "a.zip", "receipt.json"]).current_dir(dir.path()).status().unwrap();
    assert!(done.success());
    fs::read(dir.path().join("a.zip")).unwrap()
}

fn tree(entries: Value) -> Value {
    json!({"tree": entries, "truncated": false})
}

impl World {
    fn before_receipt(&self) -> Vec<Vec<u8>> {
        let compared = json!({"merge_base_commit": {"sha": BASE}, "files": self.files});
        let top = |sha: &str| tree(json!([{"path": ".github", "type": "tree", "sha": sha}]));
        let mut all = vec![self.pulls.clone(), compared, top(self.github[0].0), top(self.github[1].0)];
        if self.github[0].0 != self.github[1].0 {
            all.extend(self.github.iter().map(|(_, inside)| tree(inside.clone())));
        }
        all.iter().map(|v| v.to_string().into_bytes()).collect()
    }

    /// Runs with a receipt to read.
    fn run(&self) -> Ran {
        let mut answers = self.before_receipt();
        let listed = json!({"artifacts": [
            {"id": 31, "name": "shipm-receipt", "size_in_bytes": self.artifact.len(), "expired": false},
            {"id": 30, "name": "shipm-receipt", "size_in_bytes": 10, "expired": false},
        ]});
        answers.push(listed.to_string().into_bytes());
        answers.push(self.artifact.clone());
        self.finish(answers)
    }

    /// Runs where the receipt must not even be fetched.
    fn run_without_receipt(&self) -> Ran {
        self.finish(self.before_receipt())
    }

    fn finish(&self, mut answers: Vec<Vec<u8>>) -> Ran {
        answers.extend([&self.comments, &self.pull_now, &json!({})].map(|v| v.to_string().into_bytes()));
        comment(&self.event, &answers)
    }
}

fn own_comment(run: u64, attempt: u64) -> Value {
    json!({
        "id": 90, "user": {"login": "github-actions[bot]", "type": "Bot"},
        "body": format!("<!-- shipm-comment run={run} attempt={attempt} -->\n**shipm** an older report"),
    })
}

fn function(name: &str, outcome: Outcome) -> FunctionReceipt {
    FunctionReceipt {
        path: "src/ring.c".into(),
        name: name.into(),
        return_type: "int".into(),
        return_base_type: String::new(),
        parameters: vec![Parameter { name: "i".into(), c_type: "int".into(), base_type: String::new() }],
        outcome,
        harness_sha256: None,
        stand_ins: vec![],
        library_models: vec![],
    }
}

fn same() -> Outcome {
    Outcome::Same { bounded: false, reason: None }
}

fn crash(sanitizer: &str) -> Outcome {
    let inputs = vec![InputValue { name: "shipm_in_0".into(), bytes_hex: "08000000".into() }];
    Outcome::NewCrash { inputs, sanitizer: sanitizer.into() }
}

fn receipt(functions: Vec<FunctionReceipt>) -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: BASE.into(),
        head: HEAD.into(),
        tools: Tools { shipm: "0.1.0".into(), cbmc: "6.11.0".into(), cc: "gcc (Ubuntu 13.3.0) 13.3.0".into() },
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

fn refused(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 2, "{}", ran.log);
    assert!(ran.log.contains("nothing posted: ") && ran.log.contains(why), "{}", ran.log);
    assert_eq!(ran.body, None);
    assert!(!ran.calls.iter().any(|c| c.contains("POST") || c.contains("PATCH")), "{:?}", ran.calls);
}

fn silent(ran: &Ran, why: &str) {
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert!(ran.log.contains("nothing to post: ") && ran.log.contains(why), "{}", ran.log);
    assert_eq!(ran.body, None);
    assert!(!ran.calls.iter().any(|c| c.contains("POST") || c.contains("PATCH")), "{:?}", ran.calls);
}

#[test]
fn creates_a_comment() {
    let ran = world(&honest()).run();
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert_eq!(ran.log, "shipm: pull request 7: comment created\n");
    assert_eq!(
        ran.calls,
        [PULLS, &compare(), TREE_BASE, TREE_HEAD, ARTIFACTS, ZIP, COMMENTS, PULL, CREATE],
        "every request, in order"
    );
    let body = ran.body.unwrap();
    assert!(
        body.starts_with(
            "<!-- shipm-comment run=500 attempt=1 -->\n**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: 1 new_crash, 1 same.\n\n\
             This is about commit `bbbbbbbbbbbb` alone, not about a later push.\n\n### New crashes\n"
        ),
        "{body}"
    );
    assert!(body.contains("\nBounds: loops unwound up to 17 times"), "{body}");
}

#[test]
fn updates_only_its_own_comment() {
    let mut w = world(&honest());
    let marker = "<!-- shipm-comment run=1 attempt=1 -->\nmine";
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
    assert_eq!((ran.code, ran.calls.last().unwrap().as_str()), (0, UPDATE), "{}", ran.log);

    // Without its own among them, it starts one.
    w.comments.as_array_mut().unwrap().pop();
    assert_eq!(w.run().calls.last().unwrap(), CREATE);
}

#[test]
fn its_own_comment_is_found_behind_a_hundred_others() {
    let mut w = world(&honest());
    let other = json!({"id": 1, "user": {"login": "forker", "type": "User"}, "body": "hello"});
    w.comments = Value::Array(vec![other; 100]);
    let mut answers = w.before_receipt();
    let listed = json!({"artifacts": [{"id": 31, "name": "shipm-receipt", "size_in_bytes": 9, "expired": false}]});
    answers.extend([listed.to_string().into_bytes(), w.artifact.clone(), w.comments.to_string().into_bytes()]);
    answers.extend([json!([own_comment(499, 1)]), w.pull_now.clone(), json!({})].map(|v| v.to_string().into_bytes()));
    let ran = comment(&w.event, &answers);
    let second = "repos/o/r/issues/7/comments?per_page=100&page=2";
    assert_eq!(ran.calls[6..], [COMMENTS, second, PULL, UPDATE], "{}", ran.log);
}

#[test]
fn refuses_a_receipt_for_another_commit() {
    let mut r = receipt(vec![function("push", same())]);
    r.head = LATER.into();
    refused(&world(r.to_json().as_bytes()).run(), "the receipt is for commit cccc");
    let mut r = receipt(vec![function("push", same())]);
    r.base = HEAD.into();
    refused(&world(r.to_json().as_bytes()).run(), "but the pull request starts at aaaa");
}

#[test]
fn says_nothing_when_no_c_function_changed_unless_it_commented_before() {
    let mut w = world(receipt(vec![]).to_json().as_bytes());
    silent(&w.run(), "it changes no C function");
    w.comments = json!([own_comment(499, 1)]);
    let ran = w.run();
    assert_eq!(ran.calls.last().unwrap(), UPDATE);
    assert!(ran.body.unwrap().contains("no function in a `.c` file changed."));
    // A changed header is C code that was not checked: silence would hide it.
    let mut r = receipt(vec![]);
    r.unchecked_headers = vec!["ring.h".into()];
    assert_eq!(world(r.to_json().as_bytes()).run().calls.last().unwrap(), CREATE);
}

#[test]
fn a_push_before_the_comment_job_started_is_seen() {
    let mut w = world(&honest());
    w.pulls = json!([pull(7, LATER)]);
    let ran = w.run();
    silent(&ran, "is no longer the head of an open pull request");
    assert_eq!(ran.calls, [PULLS]);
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
        w.comments = json!([own_comment(run, attempt)]);
        silent(&w.run(), &format!("the comment is from the newer run {run}, attempt {attempt}"));
    }
    // Run ids are numbers, not text; the same attempt again is no older.
    for (run, attempt) in [(99, 9), (500, 1)] {
        w.comments = json!([own_comment(run, attempt)]);
        assert_eq!(w.run().calls.last().unwrap(), UPDATE);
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
            [PULLS, &compare(), TREE_BASE, TREE_HEAD, trees[0], trees[1], COMMENTS, PULL, CREATE],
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
    assert_eq!(w.run_without_receipt().calls.last().unwrap(), UPDATE);
    // More files than GitHub lists: a C file may be among the rest.
    w.comments = json!([]);
    w.files = Value::Array(vec![json!({"filename": "a.txt"}); 300]);
    assert_eq!(w.run_without_receipt().calls.last().unwrap(), CREATE);
}

#[test]
fn another_change_under_github_keeps_the_receipt() {
    let mut w = world(&honest());
    w.github = [("g1", github_folder("w1", None)), ("g2", github_folder("w1", None))];
    let ran = w.run();
    assert_eq!(ran.calls.last().unwrap(), CREATE, "{}", ran.log);
    assert!(ran.body.unwrap().contains("1 new_crash, 1 same"));
}

#[test]
fn one_branch_with_two_pull_requests() {
    // Both have the run's head; the receipt fits the one that starts where it does.
    let w = world(&honest());
    let mut answers = w.before_receipt();
    answers[0] = json!([pull(6, HEAD), pull(7, HEAD)]).to_string().into_bytes();
    let listed = json!({"artifacts": [{"id": 31, "name": "shipm-receipt", "size_in_bytes": 9, "expired": false}]});
    let fetched = [listed.to_string().into_bytes(), w.artifact.clone()];
    let mut all = answers.clone();
    all[1] = json!({"merge_base_commit": {"sha": LATER}, "files": []}).to_string().into_bytes();
    all.extend(fetched.clone());
    all.extend(answers[1..].to_vec());
    all.extend(fetched);
    all.extend([json!([]), pull(7, HEAD), json!({})].map(|v| v.to_string().into_bytes()));
    let ran = comment(&w.event, &all);
    assert_eq!(ran.code, 0, "{}", ran.log);
    assert!(
        ran.log.contains("pull request 6: nothing to post: ") && ran.log.contains("pull request 7: comment created")
    );
    assert_eq!(ran.calls.iter().filter(|c| c.contains("POST")).collect::<Vec<_>>(), [CREATE]);
}

#[test]
fn runs_that_are_not_a_finished_check_are_passed_over() {
    for (field, value) in [
        ("event", json!("push")),
        ("event", json!("pull_request_target")),
        ("conclusion", json!("cancelled")),
        ("conclusion", json!("action_required")),
        ("head_repository", Value::Null),
    ] {
        let mut w = world(&honest());
        w.event["workflow_run"][field] = value;
        let ran = w.run();
        silent(&ran, "run 500");
        assert!(ran.calls.is_empty(), "{:?}", ran.calls);
    }
    // --fail-on-change makes the check's run fail, and it still has a receipt.
    let mut w = world(&honest());
    w.event["workflow_run"]["conclusion"] = json!("failure");
    assert_eq!(w.run().calls.last().unwrap(), CREATE);
}

#[test]
fn a_run_without_a_receipt_is_an_error_in_the_log() {
    let w = world(&honest());
    let mut answers = w.before_receipt();
    answers.push(json!({"artifacts": []}).to_string().into_bytes());
    refused(&comment(&w.event, &answers), "run 500 has no artifact shipm-receipt");
    let mut w = world(&honest());
    w.artifact = b"not a zip".to_vec();
    refused(&w.run(), "no receipt.json could be read");
    // gh's own failure: here, no answer to the first call.
    refused(&comment(&w.event, &[]), "no answer for call 1");
}

/// `body` without its code spans, read as CommonMark reads them.
fn outside_code(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some(at) = rest.find(['`', '\\']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(escaped) = rest.strip_prefix('\\') {
            let n = escaped.chars().next().map_or(0, char::len_utf8);
            out.push_str("\\?");
            rest = &escaped[n..];
            continue;
        }
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        rest = &rest[ticks..];
        // The next run of exactly as many backticks closes the span.
        let mut from = 0;
        let close = loop {
            let start = from + rest[from..].find('`').unwrap_or_else(|| panic!("an open code span: {rest}"));
            let run = rest[start..].len() - rest[start..].trim_start_matches('`').len();
            if run == ticks {
                break start;
            }
            from = start + run;
        };
        assert!(!rest[..close].contains(['\n', '\r']), "a code span over lines: {}", &rest[..close]);
        out.push('C');
        rest = &rest[close + ticks..];
    }
    out + rest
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
    let changed = |old_crashes, new| Outcome::Changed {
        checks: checks(),
        inputs: inputs(),
        old_return_hex: hex(),
        new_return_hex: new,
        old_crashes,
    };
    let outcomes = [
        Outcome::Same { bounded: true, reason: hex() },
        Outcome::Unknown { reason: evil.into() },
        Outcome::NewCrash { inputs: inputs(), sanitizer: format!("{evil}()") },
        Outcome::BothMisbehave { inputs: inputs(), sanitizer: evil.into() },
        Outcome::Conditional { checks: checks(), inputs: inputs() },
        Outcome::Conditional { checks: vec![evil.into()], inputs: vec![] },
        changed(true, hex()),
        changed(false, Some("00".into())),
        changed(false, None),
    ];
    // One receipt for each, so that nothing is left out for its length.
    let check = |outcome: Outcome| {
        let mut f = function(evil, outcome);
        f.path = evil.into();
        f.return_type = evil.into();
        f.parameters = vec![Parameter { name: evil.into(), c_type: evil.into(), base_type: evil.into() }];
        let mut nameless = f.clone();
        nameless.name = String::new();
        nameless.return_type = "int".into();
        nameless.parameters = vec![Parameter { name: String::new(), c_type: "int".into(), base_type: String::new() }];
        let mut r = receipt(vec![f, nameless]);
        r.tools = Tools { shipm: evil.into(), cbmc: evil.into(), cc: evil.into() };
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

/// Fails when anything in `body` but shipm's own words is more than text.
fn stays_text(body: &str) {
    assert!(!body.contains("Left out"), "{body}");
    let plain = outside_code(body);
    let plain = plain.strip_prefix("<!-- shipm-comment run=500 attempt=1 -->").unwrap();
    let details = 1 + usize::from(plain.contains("<summary>Inputs</summary>"));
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
        assert!(body.contains(limit), "its own limits, not the receipt's");
    }
}

#[test]
fn ten_megabytes_of_text_are_refused() {
    let long = "A".repeat(10 << 20);
    let r = receipt(vec![function("f", Outcome::Unknown { reason: long })]);
    let w = world(r.to_json().as_bytes());
    assert!(w.artifact.len() < 1 << 20, "small until it is unpacked");
    refused(&w.run(), "receipt.json in the artifact shipm-receipt is larger than 5242880 bytes");
    // An artifact that says it is large is not downloaded.
    let mut answers = w.before_receipt();
    let listed =
        json!({"artifacts": [{"id": 31, "name": "shipm-receipt", "size_in_bytes": 10 << 20, "expired": false}]});
    answers.push(listed.to_string().into_bytes());
    let ran = comment(&w.event, &answers);
    refused(&ran, "the artifact shipm-receipt is 10485760 bytes");
    assert_eq!(ran.calls.last().unwrap(), ARTIFACTS);
}

#[test]
fn a_long_receipt_is_cut_and_says_what_is_missing() {
    // As much as the size limit lets through, in characters of 4 bytes.
    let long = "\u{1f980}".repeat(400);
    let mut fs: Vec<FunctionReceipt> = (0..1500).map(|k| function(&format!("s{k}"), same())).collect();
    fs.extend((0..300).map(|k| function(&format!("u{k}"), Outcome::Unknown { reason: long.clone() })));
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
    let r = receipt(vec![function("f", Outcome::NewCrash { inputs, sanitizer: "`".repeat(5000) })]);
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
    let short_sha = good.replace(HEAD, "bbbbbbb");
    let upper_sha = good.replace(HEAD, &HEAD.to_uppercase());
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
        refused(&ran, "the receipt");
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
