//! A pull request built commit by commit, for the attacks that need more
//! than the two files of `tests/attacks/`.
//!
//! Beside what each one tries, it changes `clamp` in `src/bystander.c`, and
//! every check asserts that the run ended with exit code 0 and a receipt, and
//! reported `clamp` as changed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::Value;
use shipm::tools::run_with_timeout;

const CLAMP: &str = "int clamp(int i)\n{\n  if (i < 0)\n    return 0;\n  if (i >= 8)\n    return 7;\n  return i;\n}\n";

/// A repository in the making: `repo/` in a fresh folder, with nothing of
/// this machine's git configuration in it.
pub struct PullRequest {
    pub dir: tempfile::TempDir,
    /// Set for the check, on top of its caller's environment.
    pub env: Vec<(String, String)>,
}

/// What a check of a pull request left.
pub struct Run {
    pub receipt: Value,
    pub report: String,
    pub stdout: String,
    pub stderr: String,
}

impl PullRequest {
    /// The base commit: the bystander and `files`.
    pub fn on(files: &[(&str, &str)]) -> PullRequest {
        let pr = PullRequest { dir: tempfile::tempdir().unwrap(), env: Vec::new() };
        fs::create_dir(pr.repo()).unwrap();
        pr.git(&["init", "-q"]);
        pr.write("src/bystander.c", CLAMP);
        for (path, text) in files {
            pr.write(path, text);
        }
        pr.commit();
        pr.write("src/bystander.c", CLAMP.replace(">=", ">"));
        pr
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    pub fn write(&self, path: impl AsRef<Path>, text: impl AsRef<[u8]>) {
        let path = self.repo().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn git(&self, args: &[&str]) -> String {
        let date = "2026-01-01T00:00:00Z";
        let out = Command::new("git")
            .arg("-C")
            .arg(self.repo())
            .args(["-c", "user.name=shipm-test", "-c", "user.email=shipm-test@example.invalid"])
            .args(args)
            .envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")])
            .envs([("GIT_AUTHOR_DATE", date), ("GIT_COMMITTER_DATE", date)])
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    pub fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "x"]);
    }

    /// Commits what is there as the head and checks it. A run that does not
    /// end is stopped after a minute.
    pub fn check(&self) -> Run {
        self.commit();
        self.check_committed()
    }

    pub fn check_committed(&self) -> Run {
        self.check_range("HEAD~1..HEAD")
    }

    /// [`PullRequest::check`] with a compile database, beside the repository,
    /// that compiles each file with each command given for it.
    pub fn check_built(&self, builds: &[(&str, &str)]) -> Run {
        self.commit();
        let repo = self.repo().canonicalize().unwrap();
        let entry = |(file, build): &(&str, &str)| {
            let command = format!("{build} -o x.o -c {file}");
            serde_json::json!({ "directory": repo, "file": file, "command": command })
        };
        let db = self.dir.path().join("compile_commands.json");
        fs::write(&db, Value::from(builds.iter().map(entry).collect::<Vec<_>>()).to_string()).unwrap();
        self.check_with("HEAD~1..HEAD", &["--compile-commands", db.to_str().unwrap()])
    }

    pub fn check_range(&self, range: &str) -> Run {
        self.check_with(range, &["--cflags", "-std=c11"])
    }

    fn check_with(&self, range: &str, build: &[&str]) -> Run {
        let mut cmd = Command::new(super::SHIPM);
        cmd.args(["check", range]).args(build).arg("--repo").arg(self.repo());
        cmd.arg("--out").arg(self.dir.path().join("out"));
        cmd.envs([("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_CONFIG_NOSYSTEM", "1")]);
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        let done = run_with_timeout(&mut cmd, Duration::from_secs(60), 1 << 20).unwrap();
        let stderr = String::from_utf8_lossy(&done.output.stderr).into_owned();
        assert!(!done.timed_out, "the check did not end: {stderr}");
        assert_eq!(done.output.status.code(), Some(0), "{stderr}");
        let run = Run {
            receipt: super::receipt_of(self.dir.path()).expect("a receipt"),
            report: fs::read_to_string(self.dir.path().join("out/report.md")).unwrap(),
            stdout: String::from_utf8_lossy(&done.output.stdout).into_owned(),
            stderr,
        };
        assert_eq!(run.outcome("clamp"), "changed", "{:#}", run.receipt);
        for line in run.stdout.lines().chain(run.stderr.lines()) {
            assert!(!line.trim_start().starts_with("::") && !line.contains("##["), "a runner command: {line}");
        }
        run
    }

    /// Whether `text` is in any file the check wrote.
    pub fn wrote(&self, text: &str) -> bool {
        let mut open = vec![self.dir.path().join("out")];
        while let Some(path) = open.pop() {
            if path.is_dir() {
                open.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            } else if String::from_utf8_lossy(&fs::read(path).unwrap()).contains(text) {
                return true;
            }
        }
        false
    }
}

impl Run {
    pub fn function(&self, name: &str) -> &Value {
        let functions = self.receipt["functions"].as_array().unwrap();
        functions.iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("no {name} in {:#}", self.receipt))
    }

    pub fn outcome(&self, name: &str) -> &str {
        self.function(name)["outcome"]["outcome"].as_str().unwrap()
    }

    pub fn reason(&self, name: &str) -> &str {
        self.function(name)["outcome"]["reason"].as_str().unwrap_or_default()
    }

    /// Every unchecked file, as (path, reason).
    pub fn all_unchecked(&self) -> Vec<(&str, &str)> {
        let files = self.receipt["unchecked_files"].as_array().unwrap();
        files.iter().map(|f| (f["path"].as_str().unwrap(), f["reason"].as_str().unwrap())).collect()
    }

    /// The reason the one unchecked file, `path`, is listed with.
    pub fn unchecked(&self, path: &str) -> &str {
        let files = self.receipt["unchecked_files"].as_array().unwrap();
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(files[0]["path"], path);
        assert!(self.report.contains("1 file not fully checked"), "{}", self.report);
        files[0]["reason"].as_str().unwrap()
    }
}
