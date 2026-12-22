//! What the tools of one check hold in memory, all of them at one time. A
//! hosted job on the smallest machine has 7 GB; when a pull request uses that
//! up, the job is ended from outside and there is no receipt. No test here
//! fills any memory: a `bwrap` that writes down what it is asked for stands in
//! front of the real one.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::Duration;

use common::pull_request::PullRequest;
use shipm::tools::run_with_timeout;

const MOST: u64 = 5 << 30;

/// Preprocessors, compilers and the model checker, some side by side.
#[test]
fn the_tools_of_a_check_never_hold_more_than_a_small_machine_has() {
    let pr = PullRequest::on(&[("src/a.c", "int g(int);\nint f(int x)\n{\n  return g(x) & 1;\n}\n")]);
    pr.write("src/a.c", "int g(int);\n#define ONE 1\nint f(int x)\n{\n  return g(x) & ONE;\n}\n");
    pr.commit();
    let (tools, log) = (pr.dir.path().join("tools"), pr.dir.path().join("log"));
    fs::create_dir(&tools).unwrap();
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|p| p.join("bwrap")).find(|p| p.is_file());
    let script = format!(
        "#!/bin/sh\necho \"start $$ $*\" | /usr/bin/tr '\\n' ' ' | /usr/bin/sed 's/$/\\n/' >>'{log}'\n'{real}' \"$@\"\n\
         code=$?\necho \"end $$\" >>'{log}'\nexit $code\n",
        log = log.display(),
        real = real.expect("bwrap").display()
    );
    fs::write(tools.join("bwrap"), script).unwrap();
    fs::set_permissions(tools.join("bwrap"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--cflags=-std=c11 -O2", "--repo"]).arg(pr.repo());
    cmd.arg("--out").arg(pr.dir.path().join("out"));
    cmd.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]);
    cmd.env("PATH", format!("{}:{}", tools.display(), std::env::var("PATH").unwrap()));
    let done = run_with_timeout(&mut cmd, Duration::from_secs(300), 1 << 20).unwrap();
    assert_eq!(done.output.status.code(), Some(0), "{}", String::from_utf8_lossy(&done.output.stderr));

    let text = fs::read_to_string(&log).unwrap();
    let (mut runs, mut most, mut side_by_side) = (Vec::<(&str, u64)>::new(), 0, 0);
    let mut preprocessors = 0;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words[0] == "end" {
            runs.retain(|(id, _)| *id != words[1]);
            continue;
        }
        let number = |of: Option<&str>| of.and_then(|n| n.parse::<u64>().ok());
        let own = number(words.iter().find_map(|w| w.strip_prefix("--as=")));
        let folder =
            number(words.iter().position(|w| *w == "--size").map(|at| words[at + 1])).expect("a size for /tmp");
        // The first run asks whether the sandbox starts; the others without a
        // limit are the two versions themselves, built with sanitizers.
        let bare = words.ends_with(&["true"]) || words.iter().any(|w| w.ends_with("/replay"));
        assert!(own.is_some() || bare, "no limit: {line}");
        if words.contains(&"-E") {
            preprocessors += 1;
            assert_eq!(own, Some(1 << 30), "{line}");
        }
        runs.push((words[1], own.unwrap_or(4 << 30) + folder));
        most = most.max(runs.iter().map(|(_, bytes)| bytes).sum());
        side_by_side = side_by_side.max(runs.len());
    }
    assert!(preprocessors >= 8, "{text}");
    assert!(side_by_side >= 2, "the count sees runs that overlap");
    assert!(most <= MOST, "{} MB at one time", most >> 20);
}
