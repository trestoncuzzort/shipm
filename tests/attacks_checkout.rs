//! What a pull request's files do to the person or the job that runs the
//! check, before any of its code runs: links where the results go, and trees
//! that keep git busy without end. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::pull_request::PullRequest;
use shipm::git::Repo;
use shipm::outdir::OutDir;
use shipm::tools::{run_with_timeout, Finished};

const OLD_F: &str = "int f(int a)\n{\n  /* keep the low bits */\n  return a & 3;\n}\n";
const NEW_F: &str = "int f(int a)\n{\n  return a | 3;\n}\n";

/// A pull request that changes `f`, not committed yet.
fn changes_f() -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write("src/a.c", NEW_F);
    pr
}

/// `shipm check` in a checkout of the pull request, as the README shows it:
/// the results go to `out/` there, unless `args` name another folder.
fn check_here(pr: &PullRequest, args: &[&str]) -> Finished {
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--cflags", "-std=c11"]).args(args).current_dir(pr.repo());
    let done = run_with_timeout(&mut cmd, Duration::from_secs(60), 1 << 20).unwrap();
    assert!(!done.timed_out);
    done
}

fn stderr(done: &Finished) -> String {
    String::from_utf8_lossy(&done.output.stderr).into_owned()
}

/// The check ended with exit code 2 and names `link`.
fn assert_refused(done: &Finished, link: &str) {
    let said = stderr(done);
    assert_eq!(done.output.status.code(), Some(2), "{said}");
    assert!(said.contains(&format!("{link} is a symbolic link")), "{said}");
}

#[test]
fn links_where_the_results_go() {
    let pr = changes_f();
    let mine = ["notes", "settings"].map(|name| pr.dir.path().join(name));
    for file in &mine {
        fs::write(file, "mine\n").unwrap();
    }
    fs::create_dir_all(pr.repo().join("out/harness/src")).unwrap();
    symlink(&mine[0], pr.repo().join("out/report.md")).unwrap();
    symlink(&mine[1], pr.repo().join("out/harness/src/a.c--f.c")).unwrap();
    pr.commit();
    assert_refused(&check_here(&pr, &[]), "out/report.md");

    // The harness alone: its name is known only after the check.
    fs::remove_file(pr.repo().join("out/report.md")).unwrap();
    assert_refused(&check_here(&pr, &[]), "out/harness/src/a.c--f.c");
    assert!(!pr.repo().join("out/receipt.json").exists(), "a refused run leaves no receipt");
    for file in &mine {
        assert_eq!(fs::read_to_string(file).unwrap(), "mine\n", "{} was overwritten", file.display());
    }
}

#[test]
fn a_link_in_place_of_a_results_folder() {
    // What is committed as a link, `--out`, and the link the refusal names.
    for (link, out) in [("out", "out"), ("out/harness", "out"), ("out/harness/src", "out"), ("build", "build/out")] {
        let pr = changes_f();
        let mine = pr.dir.path().join("mine");
        fs::create_dir(&mine).unwrap();
        let at = pr.repo().join(link);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        symlink("../".repeat(link.split('/').count()) + "mine", &at).unwrap();
        pr.commit();
        assert_eq!(at.canonicalize().unwrap(), mine.canonicalize().unwrap());
        assert_refused(&check_here(&pr, &["--out", out]), link);
        let absolute = pr.repo().join(out);
        assert_refused(&check_here(&pr, &["--out", absolute.to_str().unwrap()]), link);
        assert_eq!(fs::read_dir(&mine).unwrap().count(), 0, "{link}: written outside the results folder");
    }
}

/// A link to a file that is not there: writing through it would create one.
#[test]
fn a_link_that_leads_nowhere() {
    let pr = changes_f();
    fs::create_dir(pr.repo().join("out")).unwrap();
    symlink("../../new", pr.repo().join("out/receipt.json")).unwrap();
    pr.commit();
    assert_refused(&check_here(&pr, &[]), "out/receipt.json");
    assert!(!pr.dir.path().join("new").exists());
}

/// Results of an earlier run are written over, committed ones too.
#[test]
fn a_second_run_into_the_same_folder() {
    let pr = changes_f();
    pr.write("out/report.md", "from the pull request\n");
    pr.commit();
    let mut receipts = Vec::new();
    for _ in 0..2 {
        let done = check_here(&pr, &[]);
        assert_eq!(done.output.status.code(), Some(0), "{}", stderr(&done));
        assert!(fs::read_to_string(pr.repo().join("out/report.md")).unwrap().contains("clamp"));
        assert!(pr.repo().join("out/harness/src/a.c--f.c").is_file());
        receipts.push(fs::read(pr.repo().join("out/receipt.json")).unwrap());
    }
    assert_eq!(receipts[0], receipts[1]);
}

/// A link outside every checkout is the user's own, unless it is the results
/// folder itself.
#[test]
fn links_of_the_users_own() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("real")).unwrap();
    symlink("real", dir.path().join("link")).unwrap();
    OutDir::at(&dir.path().join("link/out")).unwrap().write("a/b", "text").unwrap();
    assert_eq!(fs::read_to_string(dir.path().join("real/out/a/b")).unwrap(), "text");
    assert!(OutDir::at(&dir.path().join("link")).is_err());
    let out = OutDir::at(&dir.path().join("real")).unwrap();
    for file in ["../above", "/tmp/elsewhere", "a/../../above"] {
        assert!(out.write(file, "text").is_err(), "{file}");
    }
    assert!(!dir.path().join("above").exists());
}

/// `shipm eval` writes by the same rule, in its folder and beside its pages.
#[test]
fn links_where_an_evaluation_goes() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let at = |name: &str| dir.path().join(name);
    fs::write(at("mine"), "mine\n").unwrap();
    for folder in ["run", "pages"] {
        fs::create_dir(at(folder)).unwrap();
    }
    let eval = |args: &[&str]| {
        let mut cmd = Command::new(common::SHIPM);
        cmd.arg("eval").args(args).current_dir(dir.path());
        run_with_timeout(&mut cmd, Duration::from_secs(60), 1 << 20).unwrap()
    };

    symlink("../new", at("run/results.json")).unwrap();
    let cases = root.join("tests/fixtures/eval/pairs");
    assert_refused(&eval(&[cases.to_str().unwrap(), "--out", "run"]), "run/results.json");
    assert!(!at("new").exists());

    fs::copy(root.join("evals/results.json"), at("pages/results.json")).unwrap();
    fs::copy(root.join("evals/README.md"), at("pages/README.md")).unwrap();
    symlink("../mine", at("pages/results.md")).unwrap();
    let done = eval(&["readme", "pages/README.md", "--results", "pages/results.json"]);
    assert_refused(&done, "pages/results.md");
    assert_eq!(fs::read_to_string(at("mine")).unwrap(), "mine\n");
}

/// Twelve trees, each ten times in the next: 10^12 files in a few kilobytes.
/// Gives the commit that adds them.
fn tree_without_end(pr: &PullRequest) -> String {
    let make_tree = |entries: String| {
        let mut git = Command::new("git");
        git.arg("-C").arg(pr.repo()).arg("mktree").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut git = git.spawn().unwrap();
        git.stdin.take().unwrap().write_all(entries.as_bytes()).unwrap();
        String::from_utf8(git.wait_with_output().unwrap().stdout).unwrap().trim().to_string()
    };
    let ten = |kind: &str, id: &str| (0..10).map(|i| format!("{kind} {id}\tn{i}\n")).collect::<String>();
    let mut tree = make_tree(ten("100644 blob", &pr.git(&["rev-parse", "HEAD:src/a.c"])));
    for _ in 1..12 {
        tree = make_tree(ten("040000 tree", &tree));
    }
    let top = make_tree(format!("{}\n040000 tree {tree}\tbomb\n", pr.git(&["ls-tree", "HEAD"])));
    pr.git(&["commit-tree", "-p", "HEAD~1", "-m", "x", &top])
}

/// Checks `HEAD~1..head` with `cap` as the run cap, and asserts that the run
/// ended with exit code 2 and no receipt. Gives what it said. A run that does not end is stopped after 40 s, and git with it.
fn no_result(pr: &PullRequest, head: &str, cap: &str, path: Option<&Path>) -> String {
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", &format!("HEAD~1..{head}"), "--cflags", "-std=c11", "--run-cap", cap, "--repo"]);
    cmd.arg(pr.repo()).arg("--out").arg(pr.dir.path().join("out"));
    if let Some(path) = path {
        cmd.env("PATH", format!("{}:{}", path.display(), std::env::var("PATH").unwrap()));
    }
    let done = run_with_timeout(&mut cmd, Duration::from_secs(40), 1 << 20).unwrap();
    let said = stderr(&done);
    assert!(!done.timed_out, "still running after 40 s: {said}");
    assert_eq!(done.output.status.code(), Some(2), "{said}");
    assert!(!pr.dir.path().join("out").exists(), "a run without a result wrote one");
    said
}

#[test]
fn a_tree_without_end() {
    let pr = changes_f();
    pr.commit();
    let head = tree_without_end(&pr);
    let said = no_result(&pr, &head, "2", None);
    assert!(said.contains("git diff did not finish within the run cap (2 seconds)"), "{said}");
}

/// With a longer run cap, git's list of the same tree would fill the memory
/// of the machine first. Here git notes the memory cap shipm gave it, and
/// goes on with a smaller one, so that the test itself needs little.
#[test]
fn a_tree_without_end_does_not_fill_the_memory() {
    let pr = changes_f();
    pr.commit();
    let head = tree_without_end(&pr);
    let given = pr.dir.path().join("given");
    let note = format!("ulimit -d >'{}'; ulimit -d 200000", given.display());
    let said = no_result(&pr, &head, "600", Some(&git_that(&pr, "--name-only", &note)));
    assert!(said.contains("shipm caps git's memory"), "{said}");
    assert_eq!(fs::read_to_string(given).unwrap().trim(), (2 << 20).to_string(), "in KB");
}

/// A folder with a `git` that first runs `script` for the commands that hold
/// the argument `on`, and is the real one otherwise.
fn git_that(pr: &PullRequest, on: &str, script: &str) -> PathBuf {
    let bin = pr.dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let paths = std::env::var_os("PATH").unwrap();
    let real = std::env::split_paths(&paths).map(|dir| dir.join("git")).find(|git| git.is_file()).unwrap();
    let real = real.display();
    let text = format!("#!/bin/sh\ncase \" $* \" in *' {on} '*) {script};; esac\nexec {real} \"$@\"\n");
    fs::write(bin.join("git"), text).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// A command about one file or one checkout, stopped at its cap, ends the run
/// as well: it is no `unknown` in a receipt that reads as a finished check.
#[test]
fn a_checkout_without_end() {
    let pr = changes_f();
    pr.commit();
    let said = no_result(&pr, "HEAD", "3", Some(&git_that(&pr, "reset", "sleep 60")));
    assert!(said.contains("git reset did not finish within the run cap"), "{said}");
    assert_eq!(pr.git(&["worktree", "list"]).lines().count(), 1, "a checkout is left in git's list");
}

#[test]
fn a_line_diff_without_end() {
    let pr = changes_f();
    pr.commit();
    let said = no_result(&pr, "HEAD", "3", Some(&git_that(&pr, "-U0", "sleep 60")));
    assert!(said.contains("git diff did not finish within the run cap"), "{said}");
}

/// Past the run cap, files are still read to name what was not compared.
#[test]
fn a_file_is_read_after_the_run_cap() {
    let pr = changes_f();
    pr.commit();
    let repo = Repo::open_within(&pr.repo(), Duration::from_secs(2)).unwrap();
    let files = repo.changed_c_files("HEAD~1", "HEAD").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(repo.blob(&files[0].new.id, 1 << 20).unwrap(), NEW_F.as_bytes());
    repo.finished().unwrap();
    assert!(repo.changed_files("HEAD~1", "HEAD").is_err());
    assert!(repo.finished().unwrap_err().to_string().contains("within the run cap (2 seconds)"));
}

/// git runs in a process group of its own, so an interrupt at the terminal
/// ends shipm alone, and git must not run on for hours without it.
#[test]
fn git_ends_with_shipm() {
    let pr = changes_f();
    pr.commit();
    let pid_file = pr.dir.path().join("pid");
    // `exec` keeps the process id.
    let bin = git_that(&pr, "--raw", &format!("echo $$ >'{}'; exec sleep 60", pid_file.display()));
    let mut shipm = Command::new(common::SHIPM)
        .args(["check", "HEAD~1..HEAD", "--cflags", "-std=c11"])
        .current_dir(pr.repo())
        .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let wait_for = |what: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !what() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        what()
    };
    let pid = || fs::read_to_string(&pid_file).ok().filter(|pid| pid.ends_with('\n'));
    let started = wait_for(&|| pid().is_some());
    shipm.kill().unwrap();
    shipm.wait().unwrap();
    assert!(started, "git was not started");
    let process = PathBuf::from("/proc").join(pid().unwrap().trim());
    // Gone, or a zombie that nobody has collected yet.
    let ended = || fs::read_to_string(process.join("stat")).map_or(true, |stat| stat.contains(") Z "));
    assert!(wait_for(&ended), "git runs on without shipm");
}
