//! Attacks on the half of the Action that holds a write token. The comment
//! above each test says what the attacker does. `gh` is a fake, first on
//! `PATH`; no test touches the network. `tests/comment.rs` has the rules one
//! by one.
#![cfg(unix)]

mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use common::script;
use serde_json::{json, Value};
use shipm::harness::Bounds;
use shipm::receipt::{Receipt, Tools, LIMITS, SCHEMA};

const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MERGE: &str = "ffffffffffffffffffffffffffffffffffffffff";
/// What a comment with the result of [`receipt`] says.
const RESULT: &str = "`src/ring.h`";

/// A receipt that names one changed header.
fn receipt() -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: BASE.into(),
        head: HEAD.into(),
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

const FAKE_GH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case "$*" in
*"--method POST"*|*"--method PATCH"*)
  for last; do :; done
  cp "$last" "$here/posted"
  sed 's/^{/{"id":1000,"user":{"login":"github-actions[bot]","type":"Bot"},/' "$last" > "$here/one"
  { printf '['; cat "$here/one"; printf ']'; } > "$here/comments"
  cat "$here/one" ;;
*/comments*) cat "$here/comments" ;;
*"-f state=open"*) cat "$here/pulls" ;;
*/pulls/7*) cat "$here/pull" ;;
*/compare/*) cat "$here/compare" ;;
*/git/commits/*) cat "$here/merge" ;;
*/git/trees/*)
  sha=${*##*/}
  if [ -f "$here/tree-$sha" ]; then cat "$here/tree-$sha"; else cat "$here/tree"; fi ;;
*/artifacts/31/zip) cat "$here/receipt.json" ;;
*/artifacts*) cat "$here/artifacts" ;;
*/actions/runs/*) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;;
*) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#;

/// The comment `shipm comment` posts on pull request 7 for `receipt`, if any, and its log.
fn posted(receipt: &Receipt, comments: Value, prepare: impl Fn(&Path)) -> (Option<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::write(at("receipt.json"), receipt.to_json()).unwrap();
    let pull = json!({
        "number": 7, "state": "open", "mergeable": true, "merge_commit_sha": MERGE,
        "head": {"sha": HEAD, "ref": "fix", "repo": {"id": 2}},
        "base": {"sha": BASE, "ref": "main", "repo": {"id": 1}},
    });
    let event = json!({
        "action": "completed", "repository": {"full_name": "o/r"},
        "workflow_run": {
            "id": 500, "run_attempt": 1, "path": ".github/workflows/shipm.yml", "event": "pull_request",
            "conclusion": "success", "head_sha": HEAD, "head_branch": "fix",
            "head_repository": {"id": 2, "owner": {"login": "forker"}},
        },
    });
    let artifact = json!({"id": 31, "name": "receipt.json", "size_in_bytes": 9, "expired": false});
    for (name, value) in [
        ("pull", pull.clone()),
        ("pulls", json!([pull])),
        ("compare", json!({"merge_base_commit": {"sha": BASE}, "files": [{"filename": "src/ring.c"}]})),
        ("merge", json!({"parents": [{"sha": BASE}, {"sha": HEAD}]})),
        ("tree", json!({"tree": [], "truncated": false})),
        ("artifacts", json!({ "artifacts": [artifact] })),
        ("comments", comments),
        ("event", event),
    ] {
        fs::write(at(name), value.to_string()).unwrap();
    }
    script(&at("gh"), FAKE_GH);
    prepare(dir.path());
    let out = Command::new(env!("CARGO_BIN_EXE_shipm"))
        .args(["comment", "--event"])
        .arg(at("event"))
        .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap()))
        .env("GH_TOKEN", "canary-token")
        .output()
        .unwrap();
    let body = fs::read(at("posted")).ok().map(|b| {
        let sent: Value = serde_json::from_slice(&b).unwrap();
        sent["body"].as_str().unwrap().to_string()
    });
    (body, String::from_utf8(out.stderr).unwrap())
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

/// `main` merged a fix. The attacker merges the same two commits again but
/// keeps the files from before the fix, and adds a harmless edit (`evil`).
/// `honest` makes the same edit on top of `main` as it was before.
const TWO_MERGE_BASES: &str = r#"
at() { export GIT_AUTHOR_DATE="2026-01-0$1T00:00:00Z" GIT_COMMITTER_DATE="2026-01-0$1T00:00:00Z"; }
git init -q -b main; mkdir -p src .github/workflows
at 1; echo 'int get(const int *a, int i) { return a[i & 15]; }' > src/get.c
echo 'int twice(int x) { return x * 2; }' > src/twice.c
echo 'uses: shipm@old' > .github/workflows/shipm.yml
git add .; git commit -qm start
git switch -qc fix; at 2; echo 'int get(const int *a, int i) { return a[i & 7]; }' > src/get.c
echo 'uses: shipm@new' > .github/workflows/shipm.yml; git commit -qam fix
git switch -q main; at 3; echo hi > README; git add .; git commit -qm readme; before=$(git rev-parse HEAD)
at 4; git merge -q --no-ff -m 'merge the fix' fix
git switch -qc evil "$before"; at 5; git merge -q -s ours --no-ff -m 'merge fix' fix
echo 'int twice(int x) { return x + x; }' > src/twice.c; git commit -qam twice
git switch -qc honest "$before"; echo 'int twice(int x) { return x + x; }' > src/twice.c; git commit -qam twice
git config uploadpack.allowFilter true; git config uploadpack.allowAnySHA1InWant true
"#;

fn two_merge_bases() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("r")).unwrap();
    sh(&dir.path().join("r"), TWO_MERGE_BASES);
    dir
}

/// `action/fetch.sh` for a pull request from `head` to `main`: what it did,
/// and the older commit it picked, if it picked one.
fn fetched(repo: &Path, head: &str) -> (Output, Option<String>) {
    let work = tempfile::tempdir().unwrap();
    let sha = |name: &str| sh(repo, &format!("git rev-parse {name}"));
    let event = json!({"pull_request": {"base": {"sha": sha("main")}, "head": {"sha": sha(head)}}});
    let at = |name: &str| work.path().join(name);
    fs::write(at("event"), event.to_string()).unwrap();
    fs::create_dir(at("run")).unwrap();
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("action/fetch.sh"))
        .arg(at("run"))
        .env("GITHUB_SERVER_URL", format!("file://{}", repo.parent().unwrap().display()))
        .env("GITHUB_REPOSITORY", repo.file_name().unwrap())
        .env("GITHUB_EVENT_PATH", at("event"))
        .env("GITHUB_OUTPUT", at("output"))
        .env_remove("SHIPM_TOKEN")
        .output()
        .unwrap();
    let text = fs::read_to_string(at("output")).unwrap_or_default();
    let base = text.lines().find_map(|l| l.strip_prefix("merge-base=")).map(str::to_string);
    (out, base)
}

/// Attack: take a merged fix out again without the report naming it.
#[test]
fn the_compared_range_holds_every_file_that_merging_changes() {
    let dir = two_merge_bases();
    let repo = dir.path().join("r");
    let merged =
        |head: &str| sh(&repo, &format!("git diff --name-only main $(git merge-tree --write-tree main {head}) -- src"));
    // The range git would pick leaves the fix's file out, so none is picked.
    assert_eq!(sh(&repo, "git diff --name-only $(git merge-base main evil) evil -- src"), "src/twice.c");
    assert_eq!(merged("evil"), "src/get.c\nsrc/twice.c");
    let (out, base) = fetched(&repo, "evil");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success() && said.contains("more than one merge base"), "{said}");
    assert_eq!(base, None);
    // The same edit without the merge is compared, and whole.
    let (out, base) = fetched(&repo, "honest");
    let base = base.unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(sh(&repo, &format!("git diff --name-only {base} honest -- src")), merged("honest"));
}

/// Attack: with the same merge, run an older version of the check's
/// workflow, which may lack what stops it above, and hand in its receipt.
#[test]
fn a_workflow_that_counts_as_unchanged_is_the_one_on_main() {
    let dir = two_merge_bases();
    let repo = dir.path().join("r");
    let folder = |tree: &str| sh(&repo, &format!("git rev-parse {tree}:.github"));
    let git_picks = sh(&repo, "git merge-base main evil");
    let merge = sh(&repo, "git merge-tree --write-tree main evil");
    assert_eq!(folder(&git_picks), folder("evil"), "the pull request's own range shows no change");
    let text = sh(&repo, &format!("git show {merge}:.github/workflows/shipm.yml"));
    assert_eq!(text, "uses: shipm@old", "what GitHub runs");

    // GitHub's answers for these commits. The base is the merge's first
    // parent as well as where the range starts, so it gets main's files here.
    let trees = |of: [(&'static str, String); 3]| {
        move |at: &Path| {
            for (commit, github) in &of {
                let top = json!({"tree": [{"path": ".github", "type": "tree", "sha": github}], "truncated": false});
                fs::write(at.join(format!("tree-{commit}")), top.to_string()).unwrap();
                let inside =
                    json!({"tree": [{"path": "workflows", "type": "tree", "sha": github}], "truncated": false});
                fs::write(at.join(format!("tree-{github}")), inside.to_string()).unwrap();
            }
        }
    };
    let (main, old) = (folder("main"), folder(&merge));
    let same = [(BASE, main.clone()), (HEAD, main.clone()), (MERGE, main.clone())];
    let (body, log) = posted(&receipt(), json!([]), trees(same));
    assert!(body.expect(&log).contains(RESULT), "{log}");
    let (body, log) = posted(&receipt(), json!([]), trees([(BASE, main.clone()), (HEAD, main), (MERGE, old)]));
    let body = body.expect(&log);
    assert!(!body.contains(RESULT) && body.contains("its receipt proves nothing and is not shown"), "{body}");
}

/// Attack: a second pull request with the same head to an old branch whose
/// shipm.yml still pins an older shipm, with a hole that is fixed since. The
/// event does not say which pull request a run was for.
#[test]
fn a_receipt_of_another_shipm_version_is_not_believed() {
    let mut old = receipt();
    old.tools.shipm = "0.0.1".into();
    let (body, log) = posted(&old, json!([]), |_| {});
    let body = body.expect(&log);
    assert!(!body.contains(RESULT) && body.contains("shipm got no receipt it accepts"), "{log}{body}");
}

/// Attack: an archive that takes over `unzip`. It would get no token in its
/// environment, but its parent has it in its own, and both are one user.
#[test]
fn unzip_cannot_read_the_token() {
    let leak = |dir: &Path| {
        let text = "#!/bin/sh\ntr '\\0' '\\n' < /proc/$PPID/environ | grep '^GH_TOKEN=' > \"$(dirname \"$0\")/leak\"\n\
                    cat \"$(dirname \"$0\")/receipt.json\"\n";
        for name in ["unzip", "bsdtar", "7z", "python3", "funzip", "zcat"] {
            script(&dir.join(name), text);
        }
        // Read back through the log: gh fails with it on the next call.
        script(&dir.join("gh-real"), FAKE_GH);
        let gh =
            "#!/bin/sh\nhere=$(dirname \"$0\")\nif [ -f \"$here/leak\" ]; then cat \"$here/leak\" >&2; exit 1; fi\n\
                  exec \"$here/gh-real\" \"$@\"\n";
        script(&dir.join("gh"), gh);
    };
    let (body, log) = posted(&receipt(), json!([]), leak);
    assert!(!log.contains("canary-token"), "{log}");
    assert!(body.expect(&log).contains(RESULT), "no program was needed to read the receipt");
}

/// Attack: another workflow of the project that repeats a stranger's text in
/// a comment. Its author is the same bot, and this run number is never passed.
#[test]
fn a_mark_from_the_future_does_not_silence_shipm() {
    let forged = format!("<!-- shipm-comment run={} attempt=1 range=x -->\n**shipm**: all same", u64::MAX);
    let comments = json!([{"id": 9, "user": {"login": "github-actions[bot]", "type": "Bot"}, "body": forged}]);
    let (body, log) = posted(&receipt(), comments, |_| {});
    assert!(body.expect(&log).contains(RESULT), "{log}");
}
