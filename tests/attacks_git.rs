//! Programs git would start, outside the sandbox, while it reads or writes
//! the files of a pull request. Linux only.
//!
//! In each case the user's configuration names a program in `bin/`, a
//! folder of the repository (git writes it before `src/`), and the pull request puts one there that leaves
//! a mark when it runs. A plain git command then shows that this git does
//! start it, so that no case passes because nothing was planted right.
#![cfg(target_os = "linux")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use common::pull_request::PullRequest;
use serde_json::Value;

const OLD_F: &str = "int f(int a)\n{\n  return a & 3;\n}\n";
const NEW_F: &str = "int f(int a)\n{\n  return a | 3;\n}\n";

/// A pull request that changes `f` and brings `programs`, with its base
/// commit checked out, as a CI job has it. Gives the range too.
fn planted(attributes: &str, programs: &[&str]) -> (PullRequest, String) {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write("src/a.c", NEW_F);
    pr.write(".gitattributes", attributes);
    for name in programs {
        let mark = pr.dir.path().join(format!("ran-{name}"));
        // A filter's program has to hand its input on.
        pr.write(
            format!("bin/{name}"),
            format!("#!/bin/sh\ntouch '{}'\n[ {name} = smudge ] && cat\nexit 0\n", mark.display()),
        );
        fs::set_permissions(pr.repo().join("bin").join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    pr.commit();
    let range = format!("{}..{}", pr.git(&["rev-parse", "HEAD~1"]), pr.git(&["rev-parse", "HEAD"]));
    pr.git(&["checkout", "-q", "--detach", "HEAD~1"]);
    (pr, range)
}

/// The planted programs that ran, and forgets them.
fn ran(pr: &PullRequest) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(pr.dir.path()).unwrap().map(|e| e.unwrap()) {
        if let Some(name) = entry.file_name().to_string_lossy().strip_prefix("ran-") {
            fs::remove_file(entry.path()).unwrap();
            names.push(name.to_string());
        }
    }
    names.sort();
    names
}

fn assert_nothing_runs(pr: &PullRequest, range: &str) {
    ran(pr);
    let run = pr.check_range(range);
    assert_eq!(ran(pr), [""; 0], "git started these outside the sandbox");
    assert_eq!(run.outcome("f"), "changed", "{:#}", run.receipt);
}

/// `core.hooksPath` as husky sets it: a folder of the repository.
#[test]
fn hooks_in_the_tree() {
    let hooks = ["post-checkout", "post-index-change", "reference-transaction"];
    let (pr, range) = planted("", &hooks);
    pr.git(&["config", "core.hooksPath", "bin"]);
    assert_nothing_runs(&pr, &range);
    pr.git(&["checkout", "-q", range.split("..").nth(1).unwrap()]);
    assert_eq!(ran(&pr), hooks);
}

/// Hooks by name (`hook.<name>.command`) came with git 2.54, and older ones
/// ignore them: so this looks at the setting each git command ended up with.
#[test]
fn hooks_in_the_configuration() {
    let (mut pr, range) = planted("", &["hook"]);
    pr.git(&["config", "hook.a=b.event", "post-index-change"]);
    pr.git(&["config", "hook.a=b.command", "bin/hook"]);
    let trace = pr.dir.path().join("trace");
    pr.env.push(("GIT_TRACE2_EVENT".into(), trace.display().to_string()));
    pr.env.push(("GIT_TRACE2_CONFIG_PARAMS".into(), "hook.*".into()));
    assert_nothing_runs(&pr, &range);

    let mut enabled: BTreeMap<String, bool> = BTreeMap::new();
    let mut wrote = Vec::new();
    for event in fs::read_to_string(&trace).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()) {
        let sid = event["sid"].as_str().unwrap().to_string();
        if event["event"] == "cmd_name" && (event["name"] == "reset" || event["name"] == "worktree") {
            wrote.push(sid);
        } else if event["event"] == "def_param" && event["param"] == "hook.a=b.enabled" {
            enabled.insert(sid, event["value"] != "false");
        }
    }
    assert!(!wrote.is_empty());
    assert!(wrote.iter().all(|sid| enabled.get(sid) == Some(&false)), "{wrote:?} {enabled:?}");
}

#[test]
fn a_file_system_monitor() {
    let (pr, range) = planted("", &["monitor"]);
    // The monitor is asked in the user's own checkout: here, of the head.
    pr.git(&["checkout", "-q", range.split("..").nth(1).unwrap()]);
    pr.git(&["config", "core.fsmonitor", "bin/monitor"]);
    assert_nothing_runs(&pr, &range);
    pr.git(&["ls-files", "--others"]);
    assert_eq!(ran(&pr), ["monitor"]);
}

/// git's `-c` takes a name up to the first `=`, and a filter can have one.
#[test]
fn filters_of_any_name() {
    for name in ["plain", "a=b", "with.dots"] {
        for kind in ["smudge", "process"] {
            let (pr, range) = planted(&format!("*.c filter={name}\n"), &[kind]);
            pr.git(&["config", &format!("filter.{name}.{kind}"), &format!("bin/{kind}")]);
            pr.git(&["config", &format!("filter.{name}.required"), "true"]);
            assert_nothing_runs(&pr, &range);
            // It speaks no filter protocol, so this may fail once it has run.
            let head = range.split("..").nth(1).unwrap();
            let mut plain = Command::new("git");
            plain.arg("-C").arg(pr.repo()).args(["worktree", "add", "-q", "--detach", "../other", head]);
            plain.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]).output().unwrap();
            assert_eq!(ran(&pr), [kind], "{name}");
        }
    }
}

/// A configuration can include a file for some folders only: this one holds
/// for linked worktrees, which the check makes, and not for the repository.
#[test]
fn a_filter_configured_for_worktrees_only() {
    let (pr, range) = planted("*.c filter=evil\n", &["smudge"]);
    let included = pr.dir.path().join("worktrees.config");
    fs::write(&included, "[filter \"evil\"]\n\tsmudge = bin/smudge\n").unwrap();
    pr.git(&["config", "includeIf.gitdir:**/worktrees/**.path", included.to_str().unwrap()]);
    assert_nothing_runs(&pr, &range);
    pr.git(&["worktree", "add", "-q", "--detach", "../other", range.split("..").nth(1).unwrap()]);
    assert_eq!(ran(&pr), ["smudge"]);
}

#[test]
fn programs_that_show_a_diff() {
    let (mut pr, range) = planted("* diff=evil\n", &["external", "driver", "environment", "textconv"]);
    let (base, head) = range.split_once("..").unwrap();
    pr.git(&["checkout", "-q", head]);
    let blobs = [base, head].map(|rev| pr.git(&["rev-parse", &format!("{rev}:src/a.c")]));
    let set = |key: &str, program: &str| pr.git(&["config", key, &format!("bin/{program}")]);
    // Each in its turn: git starts one of them for a file, not all.
    set("diff.evil.textconv", "textconv");
    assert_nothing_runs(&pr, &range);
    pr.git(&["diff", &blobs[0], &blobs[1]]);
    assert_eq!(ran(&pr), ["textconv"]);
    set("diff.external", "external");
    assert_nothing_runs(&pr, &range);
    pr.git(&["diff", &blobs[0], &blobs[1]]);
    assert_eq!(ran(&pr), ["external"]);
    set("diff.evil.command", "driver");
    assert_nothing_runs(&pr, &range);
    pr.env.push(("GIT_EXTERNAL_DIFF".into(), "bin/environment".into()));
    assert_nothing_runs(&pr, &range);
}

/// With `submodule.recurse`, a checkout enters each submodule. A fresh one
/// has none there, and git gave up on the whole checkout.
#[test]
fn a_checkout_that_enters_submodules() {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    let library = pr.dir.path().join("library");
    let library = library.to_str().unwrap();
    pr.git(&["clone", "-q", ".", library]);
    let allow = ["-c", "protocol.file.allow=always"];
    pr.git(&[&allow[..], &["submodule", "--quiet", "add", library, "lib"]].concat());
    pr.commit();
    pr.write("src/a.c", NEW_F);
    pr.write("src/bystander.c", fs::read_to_string(pr.repo().join("src/bystander.c")).unwrap().replace('7', "6"));
    pr.git(&["config", "submodule.recurse", "true"]);
    assert_eq!(pr.check().outcome("f"), "changed");
}

/// A partial clone fetches what it lacks from the remote the user cloned,
/// not from anywhere a pull request names, so this one stays allowed.
#[test]
fn a_partial_clone_still_works() {
    let (pr, range) = planted("", &[]);
    pr.git(&["config", "uploadpack.allowFilter", "true"]);
    pr.git(&["branch", "-f", "all", range.split("..").nth(1).unwrap()]);
    let full = pr.dir.path().join("full");
    fs::rename(pr.repo(), &full).unwrap();
    let url = format!("file://{}", full.display());
    let mut clone = Command::new("git");
    clone.args(["clone", "-q", "--filter=blob:none", "--no-checkout", &url]).arg(pr.repo());
    assert!(clone.status().unwrap().success());
    assert_nothing_runs(&pr, &range);
}
