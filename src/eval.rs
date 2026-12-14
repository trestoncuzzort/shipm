//! `shipm eval`: runs `shipm check` on real merged fixes and compares each
//! outcome with what the fix is known to change.
//!
//! Each case names a repository, the fix's parent and the fix, the one
//! function the fix changed, and the shell commands that configure the
//! project's build so that it writes `compile_commands.json`. The clone and
//! those commands run outside the sandbox, with the network: this is the
//! owner's own evaluation, run on CI, on projects named in this repository.
//! `shipm check` itself runs as it always does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::build::first_lines;
use crate::check::{self, Options};
use crate::harness::Bounds;
use crate::model::Outcome;
use crate::receipt::FunctionRef;
use crate::report::{self, outcome_word};

/// One merged fix: where to get it, how to configure its build, and what it
/// is known to change.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    /// The repository, as an https URL.
    pub repo: String,
    /// The merged pull request, for people reading the results.
    pub pull_request: String,
    /// The commit the fix was merged onto, and the fix (full SHAs).
    pub base: String,
    pub head: String,
    /// The file and the function the fix changed.
    pub file: String,
    pub function: String,
    /// Shell commands, run in a checkout of `base`, that write
    /// `compile_commands`.
    pub build: Vec<String>,
    /// Where `build` writes the compilation database, from the checkout.
    #[serde(default = "default_compile_commands")]
    pub compile_commands: String,
    pub expect: Expect,
}

fn default_compile_commands() -> String {
    "build/compile_commands.json".to_string()
}

/// What the commit is known to do to the function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    /// A fix: some input gets a different result, and the old version does
    /// not crash on it.
    Changed,
    /// A fix: some input crashes the old version (or makes it undefined)
    /// and not the new one.
    ChangedOldCrashes,
    /// A refactor: every input gets the same result from both versions.
    Same,
}

impl Expect {
    /// Whether shipm's outcome is the one the commit is known to have. For a
    /// refactor, both versions failing alike on an input is also right: it
    /// reports no difference.
    pub fn matches(self, outcome: &Outcome) -> bool {
        matches!(
            (self, outcome),
            (Expect::Changed, Outcome::Changed { old_crashes: false, .. })
                | (Expect::ChangedOldCrashes, Outcome::Changed { old_crashes: true, .. })
                | (Expect::Same, Outcome::Same { .. } | Outcome::BothMisbehave { .. })
        )
    }

    /// Whether shipm reported a difference the commit is known not to make:
    /// a finding on a refactor. `unknown` is not one.
    pub fn false_alarm(self, outcome: &Outcome) -> bool {
        self == Expect::Same
            && matches!(outcome, Outcome::Changed { .. } | Outcome::NewCrash { .. } | Outcome::Conditional { .. })
    }

    fn word(self) -> &'static str {
        match self {
            Expect::Changed => "changed",
            Expect::ChangedOldCrashes => "changed (old crashes)",
            Expect::Same => "same",
        }
    }
}

impl Case {
    /// Reads a case and checks what the runner hands to git: `repo` is one
    /// project on GitHub (`https://github.com/<owner>/<name>`),
    /// `pull_request` is a pull request of that project, and `base` and
    /// `head` are full SHAs, so no field can name another host, a local
    /// path or a git option.
    pub fn parse(text: &str) -> Result<Case> {
        let case: Case = toml::from_str(text)?;
        let part = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        let project = case.repo.strip_prefix("https://github.com/").and_then(|rest| rest.split_once('/'));
        if !project.is_some_and(|(owner, name)| part(owner) && part(name)) {
            bail!("repo must be https://github.com/<owner>/<name>, not {}", case.repo);
        }
        let number = case.pull_request.strip_prefix(&format!("{}/pull/", case.repo));
        if !number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            bail!("pull_request must be a pull request of {}, not {}", case.repo, case.pull_request);
        }
        for (field, sha) in [("base", &case.base), ("head", &case.head)] {
            if sha.len() != 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("{field} must be a full commit SHA, not {sha}");
            }
        }
        Ok(case)
    }

    pub fn load(path: &Path) -> Result<Case> {
        let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Case::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }
}

/// One case's result, as `results.json` records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseResult {
    pub case: String,
    pub pull_request: String,
    pub file: String,
    pub function: String,
    pub expect: Expect,
    /// shipm's outcome word, `missing` when shipm did not compare the
    /// function, or `error` when the case could not run.
    pub outcome: String,
    /// Why, for `unknown`, `missing` and `error`.
    pub reason: Option<String>,
    pub matched: bool,
    /// shipm reported a difference on a refactor (see [`Expect::false_alarm`]).
    #[serde(default)]
    pub false_alarm: bool,
    /// Wall time of `shipm check` in whole seconds; the clone and the build
    /// are not counted.
    pub seconds: u64,
}

pub struct EvalOptions {
    pub cases_dir: PathBuf,
    pub out: PathBuf,
    pub time_cap: Duration,
    pub run_cap: Duration,
}

/// Runs every `*.toml` case in `cases_dir`, in name order. Writes
/// `results.json` and `summary.md` to `out`, and each case's receipt and
/// report to `out/<case>/`.
pub fn run(opts: &EvalOptions, progress: &mut dyn FnMut(&str)) -> Result<Vec<CaseResult>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(&opts.cases_dir)
        .with_context(|| format!("reading {}", opts.cases_dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "toml"));
    paths.sort();
    if paths.is_empty() {
        bail!("no case files (*.toml) in {}", opts.cases_dir.display());
    }
    fs::create_dir_all(&opts.out)?;
    let mut results = Vec::new();
    for path in &paths {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let case = Case::load(path)?;
        let result = run_case(&name, &case, opts, progress).unwrap_or_else(|e| CaseResult {
            case: name.clone(),
            pull_request: case.pull_request.clone(),
            file: case.file.clone(),
            function: case.function.clone(),
            expect: case.expect,
            outcome: "error".into(),
            reason: Some(format!("{e:#}")),
            matched: false,
            false_alarm: false,
            seconds: 0,
        });
        progress(&format!("{name}: {} ({} s)", result.outcome, result.seconds));
        results.push(result);
    }
    let value = serde_json::to_value(&results)?;
    fs::write(opts.out.join("results.json"), format!("{}\n", serde_json::to_string_pretty(&value)?))?;
    fs::write(opts.out.join("summary.md"), summary(&results))?;
    Ok(results)
}

fn run_case(name: &str, case: &Case, opts: &EvalOptions, progress: &mut dyn FnMut(&str)) -> Result<CaseResult> {
    let work = tempfile::tempdir()?;
    let repo = work.path().join("repo");
    progress(&format!("{name}: cloning {}", case.repo));
    let repo_arg = repo.to_string_lossy();
    run_in(work.path(), "git", &["clone", "--quiet", "--filter=blob:none", "--", &case.repo, &repo_arg])?;
    run_in(&repo, "git", &["checkout", "--quiet", "--detach", &case.base])?;
    for command in &case.build {
        progress(&format!("{name}: {command}"));
        run_in(&repo, "sh", &["-c", command])?;
    }

    let start = Instant::now();
    let checked = check::check(
        &Options {
            repo: repo.clone(),
            range: format!("{}..{}", case.base, case.head),
            compile_commands: Some(repo.join(&case.compile_commands)),
            cflags: None,
            cc: None,
            bounds: Bounds::default(),
            time_cap: opts.time_cap,
            run_cap: opts.run_cap,
            only: Some(FunctionRef { path: case.file.clone(), name: case.function.clone() }),
        },
        progress,
    )?;
    let seconds = start.elapsed().as_secs();

    let case_out = opts.out.join(name);
    fs::create_dir_all(&case_out)?;
    fs::write(case_out.join("receipt.json"), checked.receipt.to_json())?;
    fs::write(case_out.join("report.md"), report::markdown(&checked.receipt))?;

    let found = checked.receipt.functions.iter().find(|f| f.path == case.file && f.name == case.function);
    let (outcome, reason, matched, false_alarm) = match found {
        Some(f) => {
            let reason = match &f.outcome {
                Outcome::Unknown { reason } => Some(reason.clone()),
                _ => None,
            };
            let (matched, false_alarm) = (case.expect.matches(&f.outcome), case.expect.false_alarm(&f.outcome));
            (outcome_word(&f.outcome).to_string(), reason, matched, false_alarm)
        }
        None => {
            ("missing".to_string(), Some("shipm found no change to this function in the range".into()), false, false)
        }
    };
    Ok(CaseResult {
        case: name.to_string(),
        pull_request: case.pull_request.clone(),
        file: case.file.clone(),
        function: case.function.clone(),
        expect: case.expect,
        outcome,
        reason,
        matched,
        false_alarm,
        seconds,
    })
}

/// Runs `program` with `args` in `dir`; an error carries the first lines of
/// what it printed to stderr.
fn run_in(dir: &Path, program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        bail!("{program} {} failed ({}): {}", args.join(" "), out.status, first_lines(&out.stderr));
    }
    Ok(())
}

/// A Markdown table of the results, under a line that counts the fixes
/// found and, when there are refactors, the refactors judged the same and
/// the false alarms.
pub fn summary(results: &[CaseResult]) -> String {
    let (refactors, fixes): (Vec<&CaseResult>, Vec<&CaseResult>) =
        results.iter().partition(|r| r.expect == Expect::Same);
    let count = |rs: &[&CaseResult]| rs.iter().filter(|r| r.matched).count();
    let mut s = format!("**shipm eval**: {} of {} merged fixes found as expected.", count(&fixes), fixes.len());
    if !refactors.is_empty() {
        let alarms = refactors.iter().filter(|r| r.false_alarm).count();
        let plural = if alarms == 1 { "" } else { "s" };
        s.push_str(&format!(
            " {} of {} refactors judged the same; {alarms} false alarm{plural}.",
            count(&refactors),
            refactors.len()
        ));
    }
    s.push_str("\n\n| Case | Function | Expected | shipm | Seconds |\n|---|---|---|---|---|\n");
    for r in results {
        let outcome = match &r.reason {
            Some(reason) => format!("{}: {}", r.outcome, reason.lines().next().unwrap_or_default()),
            None => r.outcome.clone(),
        };
        let mark = match (r.matched, r.false_alarm) {
            (true, _) => "yes",
            (false, true) => "no: false alarm",
            (false, false) => "no",
        };
        s.push_str(&format!(
            "| [{}]({}) | `{}` | {} | {outcome} ({mark}) | {} |\n",
            r.case,
            r.pull_request,
            r.function,
            r.expect.word(),
            r.seconds
        ));
    }
    s
}
