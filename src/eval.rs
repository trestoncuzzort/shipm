//! `shipm eval`: runs `shipm check` on cases whose right answer is known,
//! and compares each outcome with it.
//!
//! A case is a commit of an open-source project (with the shell commands
//! that configure its build, so that it writes `compile_commands.json`) or
//! two versions of one file. The clone and the build commands run outside
//! the sandbox, with the network: this is the owner's own evaluation, run on
//! CI, on projects named in this repository. `shipm check` itself runs as it
//! always does.

mod case;
mod results;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

pub use case::{digest, load_cases, packages, Case, CommitCase, Expect, NamedCase, PairCase, Shard, PAIR_FILE};
pub use results::{
    every_case, full_report, headline, merge, merge_dir, overview, with_results, write_pages, CaseResult, Evaluation,
    Verdict, RESULTS_FILE, SCHEMA,
};

use crate::check::{self, Options};
use crate::harness::Bounds;
use crate::model::Outcome;
use crate::outdir::OutDir;
use crate::receipt::{FunctionRef, Receipt};
use crate::report::{self, outcome_word};
use crate::tools::{run_with_timeout, Toolchain};

/// How much of each of a build command's outputs `build.log` keeps.
const BUILD_LOG_BYTES: usize = 1 << 20;

/// How many of a failed build command's last lines the results keep: enough
/// for the message configure prints about a missing package.
const BUILD_REASON_LINES: usize = 12;

pub struct EvalOptions {
    pub cases_dir: PathBuf,
    /// Only these sets; every set when empty.
    pub sets: Vec<String>,
    pub shard: Shard,
    pub out: PathBuf,
    pub time_cap: Duration,
    pub run_cap: Duration,
    /// For each clone and each build command.
    pub build_cap: Duration,
    /// Check each case a second time and compare the receipts.
    pub twice: bool,
    /// shipm's commit and the page of this run, for the results file.
    pub commit: Option<String>,
    pub run_url: Option<String>,
}

/// Runs the shard's cases one at a time, in name order: an outcome that
/// depends on a time cap is another measurement on a loaded machine. Writes
/// `results.json` and `summary.md` to `out` after each case, so a run that is
/// stopped leaves what it had, and each case's receipt, report and build log
/// to `out/<set>/<case>/`.
///
/// Every case file is read and checked before the first clone.
pub fn run(opts: &EvalOptions, progress: &mut dyn FnMut(&str)) -> Result<Evaluation> {
    let cases = load_cases(&opts.cases_dir, &opts.sets)?;
    if opts.commit.as_deref().is_some_and(|c| !case::is_full_sha(c)) {
        bail!("the commit must be a full SHA");
    }
    if opts.run_url.as_deref().is_some_and(|u| !case::is_plain_url(u)) {
        bail!("the run's page must be an https URL");
    }
    // A missing tool or a sandbox that cannot start would fail every case.
    Toolchain::detect()?;
    let out = results::new_output(&opts.out)?;
    let mut eval = Evaluation {
        schema: SCHEMA.to_string(),
        commit: opts.commit.clone(),
        run_url: opts.run_url.clone(),
        tools: Vec::new(),
        bounds: Bounds::default(),
        time_cap: opts.time_cap.as_secs(),
        run_cap: opts.run_cap.as_secs(),
        cases: cases.len(),
        cases_sha256: digest(&cases),
        shards: opts.shard.count,
        shard: (opts.shard.count > 1).then_some(opts.shard.index),
        results: Vec::new(),
    };
    results::write(&eval, &out)?;
    let mine = opts.shard.take(cases);
    for (k, case) in mine.iter().enumerate() {
        progress(&format!("{} ({} of {})", case.id(), k + 1, mine.len()));
        let (result, receipt) = run_case(case, opts, &out, progress)?;
        progress(&format!("{}: {} ({} s)", case.id(), result.outcome, result.seconds));
        if let Some(receipt) = receipt {
            eval.add_tools(&receipt.tools);
        }
        eval.results.push(result);
        results::write(&eval, &out)?;
    }
    Ok(eval)
}

/// One case's result, and its receipt when the check gave one. An error is
/// this machine's (a file that cannot be written), not the case's.
fn run_case(
    case: &NamedCase,
    opts: &EvalOptions,
    out: &OutDir,
    progress: &mut dyn FnMut(&str),
) -> Result<(CaseResult, Option<Receipt>)> {
    let folder = PathBuf::from(case.id());
    let work = tempfile::tempdir()?;
    let mut result = CaseResult {
        set: case.set.clone(),
        case: case.name.clone(),
        link: case.case.link().to_string(),
        file: case.case.file().to_string(),
        function: case.case.function().to_string(),
        expect: case.case.expect(),
        outcome: "not_run".to_string(),
        bounded: false,
        reason: None,
        finding: None,
        old_crashed: None,
        verdict: Verdict::NotRun,
        repeated: None,
        second_answer: None,
        seconds: 0,
    };
    let mut log = out.create(folder.join("build.log"))?;
    let mut steps = Steps { folder: work.path(), cap: opts.build_cap, env: &[], log: &mut log, progress };
    let options = match prepare(&case.case, &mut steps, opts) {
        Ok(options) => options,
        Err(e) => {
            // The work folder's name differs from run to run.
            let reason = format!("{e:#}").replace(&*work.path().to_string_lossy(), "");
            progress(&format!("{}: {reason}", case.id()));
            result.reason = Some(reason);
            return Ok((result, None));
        }
    };

    let start = Instant::now();
    let checked = check::check(&options, progress);
    result.seconds = start.elapsed().as_secs();
    let receipt = match checked {
        Ok(checked) => checked.receipt,
        Err(e) => {
            result.outcome = "error".to_string();
            result.reason = Some(format!("{e:#}"));
            result.verdict = Verdict::Miss;
            return Ok((result, None));
        }
    };
    let json = receipt.to_json();
    out.write(folder.join("receipt.json"), &json)?;
    out.write(folder.join("report.md"), report::markdown(&receipt))?;
    judge(&mut result, &receipt);

    if opts.twice {
        progress(&format!("{}: again", case.id()));
        // The same record, filled in from the second receipt, for its answer.
        let mut second = result.clone();
        let again = match check::check(&options, progress) {
            Ok(checked) => {
                second.reason = None;
                judge(&mut second, &checked.receipt);
                checked.receipt.to_json()
            }
            Err(e) => {
                (second.outcome, second.reason) = ("error".to_string(), Some(format!("{e:#}")));
                format!("{e:#}\n")
            }
        };
        result.repeated = Some(again == json);
        if again != json {
            result.second_answer = Some(match second.reason {
                Some(reason) => format!("{}: {reason}", second.outcome),
                None => second.outcome,
            });
            out.write(folder.join("receipt-second.json"), again)?;
        }
    }
    Ok((result, Some(receipt)))
}

/// Fills in what the receipt says about the case's function.
fn judge(result: &mut CaseResult, receipt: &Receipt) {
    let Some(f) = receipt.functions.iter().find(|f| f.path == result.file && f.name == result.function) else {
        let one_side = |fs: &[FunctionRef]| fs.iter().any(|f| f.path == result.file && f.name == result.function);
        let reason = if one_side(&receipt.added) || one_side(&receipt.removed) {
            "only one of the two versions has this function"
        } else {
            "shipm found no change to this function in the range"
        };
        result.outcome = "missing".to_string();
        result.reason = Some(reason.to_string());
        result.verdict = Verdict::Miss;
        return;
    };
    result.outcome = outcome_word(&f.outcome).to_string();
    if let Outcome::Changed { old_crashes, .. } = &f.outcome {
        result.old_crashed = Some(*old_crashes);
    }
    match &f.outcome {
        Outcome::Unknown { reason } => result.reason = Some(reason.clone()),
        Outcome::Same { bounded, .. } => result.bounded = *bounded,
        _ => {
            // The receipt is about this one function, so the report has one
            // line that starts with its name.
            let who = format!("- `{}` in `{}`: ", f.name, f.path);
            let report = report::markdown(receipt);
            result.finding = report.lines().find_map(|line| line.strip_prefix(&who)).map(str::to_string);
        }
    }
    result.verdict = if result.expect.matches(&f.outcome) {
        Verdict::Match
    } else if result.expect.false_alarm(&f.outcome) {
        Verdict::FalseAlarm
    } else {
        Verdict::Miss
    };
}

/// Makes the repository `shipm check` runs on, in the steps' folder.
fn prepare(case: &Case, steps: &mut Steps, opts: &EvalOptions) -> Result<Options> {
    let repo = steps.folder.join("repo");
    let (range, compile_commands, cflags) = match case {
        Case::Commit(c) => {
            let to = repo.to_string_lossy();
            steps.run(steps.folder, "git", &["clone", "--quiet", "--filter=blob:none", "--", &c.repo, &to])?;
            // A commit no branch holds any more is fetched by its name.
            for sha in [&c.base, &c.head] {
                steps.run(&repo, "git", &["cat-file", "-e", &format!("{sha}^{{commit}}")])?;
            }
            steps.run(&repo, "git", &["checkout", "--quiet", "--detach", &c.base])?;
            for command in &c.build {
                steps.shell(&repo, command)?;
            }
            let database = repo.join(&c.compile_commands);
            if !database.is_file() {
                bail!("the build commands ended well but wrote no {}", c.compile_commands);
            }
            (format!("{}..{}", c.base, c.head), Some(database), None)
        }
        Case::Pair(p) => {
            pair_repo(p, &repo, steps)?;
            ("HEAD~1..HEAD".to_string(), None, Some(p.cflags.clone()))
        }
    };
    Ok(Options {
        repo,
        range,
        compile_commands,
        cflags,
        cc: None,
        bounds: Bounds::default(),
        time_cap: opts.time_cap,
        run_cap: opts.run_cap,
        only: Some(FunctionRef { path: case.file().to_string(), name: case.function().to_string() }),
    })
}

/// A repository with two commits: `old.c`, then `new.c`, as [`PAIR_FILE`].
/// The same pair gives the same commit SHAs, and so the same receipt, on
/// every machine.
fn pair_repo(pair: &PairCase, repo: &Path, steps: &mut Steps) -> Result<()> {
    steps.env = PAIR_GIT_ENV;
    let file = repo.join(PAIR_FILE);
    fs::create_dir_all(file.parent().unwrap_or(repo))?;
    steps.run(repo, "git", &["-c", "init.defaultBranch=main", "init", "--quiet", "--template="])?;
    for (version, message) in [("old.c", "old"), ("new.c", "new")] {
        fs::copy(pair.folder.join(version), &file).with_context(|| format!("copying {version}"))?;
        steps.run(repo, "git", &["add", "--", PAIR_FILE])?;
        steps.run(repo, "git", &["commit", "--quiet", "--allow-empty", "-m", message])?;
    }
    Ok(())
}

/// Runs a case's own commands, outside the sandbox, each up to a time cap,
/// and logs them.
struct Steps<'a> {
    folder: &'a Path,
    cap: Duration,
    env: &'static [(&'static str, &'static str)],
    log: &'a mut fs::File,
    progress: &'a mut dyn FnMut(&str),
}

/// For a pair's repository: the caller's git settings (hooks, signing, line
/// endings) have no say in it, and its commits have fixed names and dates.
const PAIR_GIT_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_AUTHOR_NAME", "shipm"),
    ("GIT_AUTHOR_EMAIL", "shipm@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z"),
    ("GIT_COMMITTER_NAME", "shipm"),
    ("GIT_COMMITTER_EMAIL", "shipm@example.invalid"),
    ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z"),
];

impl Steps<'_> {
    fn run(&mut self, dir: &Path, program: &str, args: &[&str]) -> Result<()> {
        self.step(dir, program, args, &format!("{program} {}", args.join(" ")))
    }

    /// Runs a build command with its errors and its other output in one
    /// stream, so that the last lines are the last it printed.
    fn shell(&mut self, dir: &Path, command: &str) -> Result<()> {
        self.step(dir, "sh", &["-c", &format!("exec 2>&1\n{command}")], command)
    }

    fn step(&mut self, dir: &Path, program: &str, args: &[&str], line: &str) -> Result<()> {
        (self.progress)(&format!("  {line}"));
        writeln!(self.log, "$ {line}")?;
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").envs(self.env.iter().copied());
        let done = run_with_timeout(&mut cmd, self.cap, BUILD_LOG_BYTES)?;
        let output = [done.output.stdout, done.output.stderr].concat();
        self.log.write_all(&output)?;
        if done.timed_out {
            bail!("`{line}` did not end in {} seconds{}", self.cap.as_secs(), last_lines(&output));
        }
        if !done.output.status.success() {
            bail!("`{line}` failed ({}){}", done.output.status, last_lines(&output));
        }
        Ok(())
    }
}

/// How a failed command's output ended, on lines of their own: its last lines
/// that are not blank. The cause is there: what a configure script prints
/// first says nothing about it. `build.log` has the rest.
fn last_lines(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    let end = &lines[lines.len().saturating_sub(BUILD_REASON_LINES)..];
    if end.is_empty() {
        return String::new();
    }
    format!("; its output ends:\n{}", end.join("\n"))
}
