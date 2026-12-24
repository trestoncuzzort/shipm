//! One line that would keep shipm reading for hours. No tool runs while shipm
//! reads a file, and no cap ends it, so its own processor time is what these
//! tests measure: `prlimit` ends the run when that is used up, however busy
//! the machine is. The tools it starts have the same limit each.
//!
//! And what no limit of its own ends: the check is given up a minute after its
//! run cap, with a receipt that says so.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::pull_request::PullRequest;
use serde_json::{json, Value};
use shipm::tools::{self, run_with_timeout, Started};

/// Many times what these runs take, and a fraction of what they took when a
/// name cost a walk over all of them.
const PROCESSOR_SECONDS: u32 = 20;
/// Only so that a run which waits for something ends too.
const WALL: Duration = Duration::from_secs(400);

#[track_caller]
fn read_in_time(line: &str) {
    assert_eq!(check(line), ("changed".to_string(), String::new()));
}

/// Checks a pull request that puts `line` in front of a changed function, and
/// gives that function's outcome and the reason, which must be one the report
/// knows as shipm's own.
#[track_caller]
fn check(line: &str) -> (String, String) {
    let f = |sign: &str| format!("int f(int x)\n{{\n  return x {sign} 1;\n}}\n");
    let pr = PullRequest::on(&[("src/a.c", &f("&"))]);
    pr.write("src/a.c", format!("{line}\n{}", f("|")));
    pr.commit();
    let mut cmd = Command::new("prlimit");
    cmd.arg(format!("--cpu={PROCESSOR_SECONDS}")).arg(common::SHIPM).args(["check", "HEAD~1..HEAD", "--repo"]);
    cmd.arg(pr.repo()).args(["--cflags", "-std=c11", "--out"]).arg(pr.dir.path().join("out"));
    cmd.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]);
    let done = run_with_timeout(&mut cmd, WALL, 1 << 20).unwrap();
    let stderr = String::from_utf8_lossy(&done.output.stderr);
    // prlimit becomes shipm: a run that used its time up ends by a signal.
    assert_eq!(done.output.status.code(), Some(0), "{}: {stderr}", done.output.status);
    let receipt = common::receipt_of(pr.dir.path()).expect("a receipt");
    let functions = receipt["functions"].as_array().unwrap();
    let f = functions.iter().find(|f| f["name"] == "f").expect("f is listed");
    let text = |key: &str| f["outcome"][key].as_str().unwrap_or_default().to_string();
    let report = fs::read_to_string(pr.dir.path().join("out/report.md")).unwrap();
    assert!(text("reason").is_empty() || !report.contains(&format!("`{}`", text("reason"))), "{report}");
    (text("outcome"), text("reason"))
}

fn names(n: usize, name: impl Fn(usize) -> String) -> String {
    (0..n).map(name).collect::<Vec<_>>().join(", ")
}

/// What `long double` marks spreads to every name beside it.
#[test]
fn a_mark_on_thousands_of_names() {
    read_in_time(&format!("long double {};", names(6_000, |i| format!("v{i}"))));
}

#[test]
fn thousands_of_variables_in_one_declaration() {
    read_in_time(&format!("static int {};", names(6_000, |i| format!("v{i} = {i}"))));
}

#[test]
fn thousands_of_functions_in_one_declaration() {
    read_in_time(&format!("extern int {};", names(6_000, |i| format!("v{i}(int)"))));
}

/// Here the work and the memory are the square of the names by what the code
/// says: a label counts for every name in front of it.
#[test]
fn thousands_of_labels_on_thousands_of_names() {
    let line = names(6_000, |i| format!("v{i} __asm__(\"w{i}\")"));
    let (outcome, reason) = check(&format!("extern int {line};"));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many attributes, labels or pragmas"), "{reason}");
}

#[test]
fn an_attribute_on_each_of_thousands_of_names() {
    let line = names(6_000, |i| format!("v{i} __attribute__((weak))"));
    let (outcome, reason) = check(&format!("int {line};"));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many attributes, labels or pragmas"), "{reason}");
}

/// Each name would have its own copy of the structure.
#[test]
fn a_long_structure_in_front_of_thousands_of_names() {
    let members: String = (0..6_000).map(|i| format!("int m{i}; ")).collect();
    let (outcome, reason) = check(&format!("struct s {{ {members} }} {};", names(6_000, |i| format!("v{i}"))));
    assert_eq!(outcome, "unknown");
    assert!(reason.contains("so many names one long type"), "{reason}");
}

/// How long after its run cap a check is given up, and what a busy machine
/// may add.
const GRACE: Duration = Duration::from_secs(60);
const SLACK: Duration = Duration::from_secs(15);

/// A check whose own work a test holds up, as a slow machine would. Input that
/// keeps shipm busy for minutes on any machine would also fill its memory.
struct Slow {
    shipm: Child,
    since: Instant,
    mark: String,
    folder: PathBuf,
}

impl Slow {
    fn start(pr: &PullRequest, cap: Duration) -> Slow {
        let (folder, mark) = (pr.dir.path().to_path_buf(), format!("SLOW_{}_{}", std::process::id(), cap.as_secs()));
        fs::create_dir(folder.join("tmp")).unwrap();
        let mut cmd = Command::new(common::SHIPM);
        cmd.args(["check", "HEAD~1..HEAD", "--fail-on-change", "--run-cap", &cap.as_secs().to_string(), "--repo"]);
        cmd.arg(pr.repo()).arg(format!("--cflags=-std=c11 -D{mark}")).arg("--out").arg(folder.join("out"));
        cmd.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]);
        cmd.env("TMPDIR", folder.join("tmp")).stdout(Stdio::null());
        let shipm = cmd.stderr(fs::File::create(folder.join("said")).unwrap()).spawn().unwrap();
        Slow { shipm, since: Instant::now(), mark, folder }
    }

    fn said(&self) -> String {
        fs::read_to_string(self.folder.join("said")).unwrap()
    }

    /// Whether it still runs. One that never ends is not left behind.
    #[track_caller]
    fn runs(&mut self) -> bool {
        if self.since.elapsed() > WALL {
            self.shipm.kill().unwrap();
        }
        self.shipm.try_wait().unwrap().is_none()
    }

    /// Its own, without the programs it runs.
    fn processor_seconds(&self) -> f64 {
        let stat = fs::read_to_string(format!("/proc/{}/stat", self.shipm.id())).unwrap_or_default();
        let after_name = stat.rsplit(')').next().unwrap_or_default();
        // In hundredths, for the program and for the kernel on its behalf.
        after_name.split_whitespace().skip(11).take(2).filter_map(|n| n.parse::<f64>().ok()).sum::<f64>() / 100.0
    }

    fn signal(&self, signal: &str) {
        let _ = Command::new("kill").args([signal, &self.shipm.id().to_string()]).status();
    }

    /// The receipt and the report, once it has ended with `code`, and nothing
    /// it started or made is left.
    #[track_caller]
    fn left(mut self, code: i32, pr: &PullRequest) -> (Value, String) {
        let status = self.shipm.wait().unwrap();
        assert_eq!(status.code(), Some(code), "{status}: {}", self.said());
        // A killed program takes a moment to go.
        let ended = Instant::now();
        while !running(&self.mark).is_empty() {
            assert!(ended.elapsed() < Duration::from_secs(5), "still running: {:#?}", running(&self.mark));
            thread::sleep(Duration::from_millis(50));
        }
        let temporary: Vec<_> = fs::read_dir(self.folder.join("tmp")).unwrap().collect();
        assert!(temporary.is_empty(), "{temporary:?}");
        assert_eq!(pr.git(&["worktree", "list"]).lines().count(), 1, "git's record of a checkout");
        let report = fs::read_to_string(self.folder.join("out/report.md")).unwrap();
        (common::receipt_of(&self.folder).expect("a receipt"), report)
    }
}

/// The command lines of the programs that have `mark` in theirs.
fn running(mark: &str) -> Vec<String> {
    let lines = fs::read_dir("/proc").unwrap().flatten().filter_map(|p| fs::read(p.path().join("cmdline")).ok());
    let lines = lines.map(|line| String::from_utf8_lossy(&line).replace('\0', " "));
    lines.filter(|line| line.contains(mark)).collect()
}

/// No limit ends the walk over a file once it is parsed. Each of these files
/// takes shipm a second or more, and it is held up inside the first one until
/// the check is given up, however fast the machine is.
#[test]
fn files_that_are_read_past_the_run_cap_leave_a_receipt_that_names_them() {
    let many: String = (0..40_000).map(|i| format!("int g{i}(){{}}\n")).collect();
    let paths: Vec<String> = (0..8).map(|k| format!("src/a{k}.c")).collect();
    let base: Vec<(&str, &str)> = paths.iter().map(|path| (path.as_str(), many.as_str())).collect();
    let pr = PullRequest::on(&base);
    for path in &paths {
        pr.write(path, format!("int f(int x)\n{{\n  return x;\n}}\n{many}"));
    }
    pr.write("src/.gitattributes", "*.h ident\n");
    pr.write("src/z.h", "int z;\n");
    pr.write("notes.txt", "text\n");
    pr.commit();
    let cap = Duration::from_secs(5);
    let mut slow = Slow::start(&pr, cap);
    // What git lists comes first, and costs shipm itself next to nothing.
    while slow.runs() && slow.processor_seconds() < 0.2 {
        thread::sleep(Duration::from_millis(2));
    }
    slow.signal("-STOP");
    thread::sleep((cap + GRACE + Duration::from_secs(1)).saturating_sub(slow.since.elapsed()));
    slow.signal("-CONT");
    while slow.runs() {
        thread::sleep(Duration::from_millis(20));
    }
    let took = slow.since.elapsed();
    let (receipt, report) = slow.left(0, &pr);
    assert!(took < cap + GRACE + SLACK, "{took:?}");
    for list in ["functions", "added", "removed"] {
        assert_eq!(receipt[list], json!([]), "{list}");
    }
    assert_eq!(receipt["unchecked_headers"], json!(["src/z.h"]));
    let files = receipt["unchecked_files"].as_array().unwrap();
    let of = |path: &str| files.iter().find(|f| f["path"] == path).expect(path)["reason"].clone();
    for path in paths.iter().map(String::as_str).chain(["src/bystander.c", "src/.gitattributes"]) {
        assert_eq!(of(path), "run cap", "{path}");
    }
    assert_eq!(files.len(), 11, "and notes.txt: {files:?}");
    let first = report.lines().next().unwrap();
    assert!(first.contains("stopped at its run cap before the end, no function compared; 10 files not"), "{first}");
    assert!(report.contains("\nThe check used up its time. "), "{report}");
    assert!(report.contains("`src/a7.c`, `src/bystander.c`: run cap.\n"), "{report}");
}

#[test]
fn what_was_found_before_a_check_is_given_up_stays() {
    let g = |sum: &str| format!("int g(int x)\n{{\n  return (x & 7) * {sum};\n}}\n");
    let pr = PullRequest::on(&[("src/z.c", &g("3"))]);
    pr.write("src/z.c", g("(1 + 2)"));
    pr.commit();
    let cap = Duration::from_secs(30);
    let mut slow = Slow::start(&pr, cap);
    while slow.runs() && !slow.said().contains("clamp: changed") {
        thread::sleep(Duration::from_millis(2));
    }
    slow.signal("-STOP");
    thread::sleep((cap + GRACE + Duration::from_secs(1)).saturating_sub(slow.since.elapsed()));
    slow.signal("-CONT");
    let (receipt, _) = slow.left(3, &pr);
    let functions = receipt["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 1, "{functions:?}");
    assert_eq!(functions[0]["name"], "clamp");
    let files = json!([{"path": "src/bystander.c", "reason": "run cap"}, {"path": "src/z.c", "reason": "run cap"}]);
    assert_eq!(receipt["unchecked_files"], files);
}

/// In a process that goes on, as the MCP server does, the end of the process
/// ends nothing.
#[test]
fn a_check_that_is_given_up_takes_its_programs_and_folders_along() {
    let started = Started::default();
    let (sent, folder) = mpsc::channel();
    let theirs = started.clone();
    let check = thread::spawn(move || {
        theirs.carry();
        let folder = tools::folder(&mut tempfile::Builder::new()).unwrap();
        sent.send(folder.path().to_path_buf()).unwrap();
        let sleep = || run_with_timeout(Command::new("sleep").arg("300.125"), WALL, 1024).unwrap();
        let ended = thread::scope(|scope| {
            let other = tools::spawn(scope, sleep);
            [sleep(), other.join().unwrap()].map(|done| done.output.status.success())
        });
        let more = run_with_timeout(&mut Command::new("true"), WALL, 1024).is_err();
        (ended, more, tools::folder(&mut tempfile::Builder::new()).is_err())
    });
    let folder = folder.recv().unwrap();
    while running("300.125").len() < 2 {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(folder.is_dir());
    started.stop();
    assert!(!folder.exists());
    assert_eq!(check.join().unwrap(), ([false, false], true, true));
    assert_eq!(running("300.125"), Vec::<String>::new());
    // Another check in the same process goes on.
    assert!(run_with_timeout(&mut Command::new("true"), WALL, 1024).unwrap().output.status.success());
}

/// What a thread runs and the folders it makes go with a check that is given
/// up only if `tools` started the thread and made the folders.
#[test]
fn every_thread_and_folder_of_a_check_is_in_its_record() {
    // No check runs in these while they make their own.
    let others = ["tools.rs", "mcp.rs", "eval.rs", "github.rs"];
    let mut folders = vec![PathBuf::from("src")];
    while let Some(folder) = folders.pop() {
        for path in fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            match path.is_dir() {
                true => folders.push(path),
                false if others.iter().any(|name| path.ends_with(name)) => {}
                false => {
                    let text = fs::read_to_string(&path).unwrap();
                    assert!(!text.contains("scope.spawn(") && !text.contains("tempdir()"), "{}", path.display());
                }
            }
        }
    }
}
