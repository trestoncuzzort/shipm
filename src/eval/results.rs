//! What an evaluation found: the results file, putting the shards of a run
//! back together, and the tables a reader sees. Every number in those tables
//! is counted here from the results file.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::case::{is_full_sha, is_name, is_plain_url, Expect, Shard};
use crate::harness::Bounds;
use crate::outdir::{self, OutDir};
use crate::receipt::Tools;

pub const SCHEMA: &str = "shipm.eval/1";
pub const RESULTS_FILE: &str = "results.json";
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// How a case's outcome compares with what the case is known to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// [`Expect::matches`].
    Match,
    /// [`Expect::false_alarm`].
    FalseAlarm,
    /// Any other answer, `unknown` included.
    Miss,
    /// The case's own clone or build failed, so shipm was never asked.
    NotRun,
}

/// One case's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseResult {
    pub set: String,
    pub case: String,
    /// The pull request, the commit, or the source of a pair.
    pub link: String,
    pub file: String,
    pub function: String,
    pub expect: Expect,
    /// shipm's outcome word; `missing` when shipm did not compare the
    /// function; `error` when `shipm check` ended with one; `not_run` when
    /// the case's own clone or build failed.
    pub outcome: String,
    /// `same` only up to a bound that was reached.
    #[serde(default)]
    pub bounded: bool,
    /// Why, for `unknown`, `missing`, `error` and `not_run`.
    pub reason: Option<String>,
    /// The report's sentence on the input shipm found, as Markdown.
    pub finding: Option<String>,
    /// For `changed`: whether the old version crashes on the input shipm
    /// shows.
    #[serde(default)]
    pub old_crashed: Option<bool>,
    pub verdict: Verdict,
    /// Whether a second check of the same commits gave the same receipt,
    /// byte for byte. None when there was no second check.
    pub repeated: Option<bool>,
    /// What the second check answered, when its receipt differed.
    #[serde(default)]
    pub second_answer: Option<String>,
    /// Wall time of the first `shipm check` in whole seconds; the clone and
    /// the build are not counted.
    pub seconds: u64,
}

impl CaseResult {
    pub fn id(&self) -> String {
        format!("{}/{}", self.set, self.case)
    }
}

/// The found fixes whose case says that they remove a crash, and how many of
/// them shipm showed with an input that crashes the old version.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashFixes {
    pub found: usize,
    pub old_crash_shown: usize,
}

impl CrashFixes {
    fn of<'a>(results: impl IntoIterator<Item = &'a CaseResult>) -> CrashFixes {
        let mut n = CrashFixes::default();
        for r in results {
            if r.expect == Expect::ChangedOldCrashes && r.verdict == Verdict::Match {
                n.found += 1;
                n.old_crash_shown += usize::from(r.old_crashed == Some(true));
            }
        }
        n
    }
}

/// A results file: how the run was made, and each case's result, sorted by
/// set, then name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evaluation {
    pub schema: String,
    /// shipm's commit, and the page of the run, when the caller named them.
    pub commit: Option<String>,
    pub run_url: Option<String>,
    /// The tools as the receipts name them: one entry, unless the machines
    /// of a run differ.
    pub tools: Vec<Tools>,
    pub bounds: Bounds,
    /// Seconds for one function, and for one case's check.
    pub time_cap: u64,
    pub run_cap: u64,
    /// How many cases the whole run has, and a SHA-256 over them.
    pub cases: usize,
    pub cases_sha256: String,
    /// How many shards the run was split into, and which one this is. None
    /// for a whole run.
    pub shards: u32,
    pub shard: Option<u32>,
    pub results: Vec<CaseResult>,
}

/// Where the results file states [`CrashFixes`] over all its results.
const CRASH_FIXES: &str = "crash_fixes";

impl Evaluation {
    pub fn load(path: &Path) -> Result<Evaluation> {
        let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let parsing = || format!("parsing {}", path.display());
        let value: serde_json::Value = serde_json::from_str(&text).with_context(parsing)?;
        let stated = value.get(CRASH_FIXES).cloned();
        let eval: Evaluation = serde_json::from_value(value).with_context(parsing)?;
        if stated != Some(serde_json::to_value(CrashFixes::of(&eval.results))?) {
            bail!("{}: {CRASH_FIXES} is not what its results add up to", path.display());
        }
        if eval.schema != SCHEMA {
            bail!("{}: the schema is {}, not {SCHEMA}", path.display(), eval.schema);
        }
        if eval.commit.as_deref().is_some_and(|c| !is_full_sha(c)) {
            bail!("{}: commit is not a full SHA", path.display());
        }
        if eval.run_url.as_deref().is_some_and(|u| !is_plain_url(u)) {
            bail!("{}: run_url is not an https URL", path.display());
        }
        for r in &eval.results {
            if !is_name(&r.set) || !is_name(&r.case) || !is_plain_url(&r.link) {
                bail!("{}: {} is no case's result", path.display(), r.id());
            }
        }
        Ok(eval)
    }

    pub fn to_json(&self) -> Result<String> {
        // Through a Value, so that keys are sorted, as in a receipt.
        let mut value = serde_json::to_value(self)?;
        value[CRASH_FIXES] = serde_json::to_value(CrashFixes::of(&self.results))?;
        Ok(format!("{}\n", serde_json::to_string_pretty(&value)?))
    }

    /// Whether both are parts of one run: everything but the tools, which
    /// may differ between machines, and the results.
    fn same_run(&self, other: &Evaluation) -> bool {
        let header = |e: &Evaluation| Evaluation { tools: Vec::new(), shard: None, results: Vec::new(), ..e.clone() };
        header(self) == header(other)
    }

    pub fn add_tools(&mut self, tools: &Tools) {
        if !self.tools.contains(tools) {
            self.tools.push(tools.clone());
            self.tools.sort_by(|a, b| (&a.shipm, &a.cbmc, &a.cc).cmp(&(&b.shipm, &b.cbmc, &b.cc)));
        }
    }
}

/// Puts the shards of one run together. Refuses anything less than the whole
/// run: shards of different runs, a shard that is missing or there twice, or
/// one that stopped before its last case.
pub fn merge(mut shards: Vec<Evaluation>) -> Result<Evaluation> {
    shards.sort_by_key(|s| s.shard);
    let Some(first) = shards.first() else { bail!("no shards to merge") };
    let mut whole = Evaluation { shard: None, results: Vec::new(), ..first.clone() };
    let have: Vec<u32> = shards.iter().map(|s| s.shard.unwrap_or(1)).collect();
    let missing: Vec<String> = (1..=whole.shards).filter(|k| !have.contains(k)).map(|k| k.to_string()).collect();
    if !missing.is_empty() {
        bail!("of {} shards, these are missing: {}", whole.shards, missing.join(", "));
    }
    if have.len() != whole.shards as usize {
        bail!("{} results files for {} shards", have.len(), whole.shards);
    }
    for (shard, index) in shards.into_iter().zip(have) {
        if !whole.same_run(&shard) {
            bail!("shard {index} is from another run: its commit, caps or cases differ from the first shard's");
        }
        let due = Shard { index, count: whole.shards }.take((0..whole.cases).collect::<Vec<_>>()).len();
        if shard.results.len() != due {
            bail!("shard {index} stopped early: it has {} of its {due} results", shard.results.len());
        }
        for tools in &shard.tools {
            whole.add_tools(tools);
        }
        whole.results.extend(shard.results);
    }
    whole.results.sort_by(|a, b| (&a.set, &a.case).cmp(&(&b.set, &b.case)));
    if let Some(twice) = whole.results.windows(2).find(|w| w[0].id() == w[1].id()) {
        bail!("two shards ran {}", twice[0].id());
    }
    Ok(whole)
}

/// Merges the results files in `dir`'s folders, one folder per shard, into
/// `out`, and copies each case's files there: `out` then holds what a run
/// without shards writes.
pub fn merge_dir(dir: &Path, out: &Path) -> Result<Evaluation> {
    let mut folders: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    folders.push(dir.to_path_buf());
    folders.retain(|f| f.join(RESULTS_FILE).is_file());
    folders.sort();
    let shards = folders.iter().map(|f| Evaluation::load(&f.join(RESULTS_FILE))).collect::<Result<Vec<_>>>()?;
    let copies: Vec<(PathBuf, String)> =
        folders.iter().zip(&shards).flat_map(|(f, s)| s.results.iter().map(|r| (f.clone(), r.id()))).collect();
    let whole = merge(shards)?;
    let out = new_output(out)?;
    for (folder, id) in copies {
        let from = folder.join(&id);
        if from.is_dir() {
            for entry in fs::read_dir(&from)? {
                let entry = entry?;
                let mut to = out.create(Path::new(&id).join(entry.file_name()))?;
                fs::File::open(entry.path())
                    .and_then(|mut from| io::copy(&mut from, &mut to))
                    .with_context(|| format!("copying {}", entry.path().display()))?;
            }
        }
    }
    write(&whole, &out)?;
    Ok(whole)
}

/// Makes the output folder. One that already holds results is refused, so
/// that a run never mixes its receipts with another's.
pub fn new_output(out: &Path) -> Result<OutDir> {
    let dir = OutDir::at(out)?;
    if out.join(RESULTS_FILE).exists() {
        bail!("{} already holds the results of a run: name another folder", out.display());
    }
    fs::create_dir_all(out).with_context(|| format!("making {}", out.display()))?;
    Ok(dir)
}

/// Writes `results.json` and `summary.md`.
pub fn write(eval: &Evaluation, out: &OutDir) -> Result<()> {
    out.write(RESULTS_FILE, eval.to_json()?)?;
    out.write("summary.md", full_report(eval))
}

/// `n` of a thing: `1 case`, `2 cases`.
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Text from a tool or a build as a code span in a table: its first line,
/// with nothing in it that ends the span or the cell.
fn code(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    let more = if line.chars().count() > 200 { "..." } else { "" };
    span(&format!("{}{more}", line.chars().take(200).collect::<String>()))
}

/// The end of a build's output as a code span in a table, its lines joined
/// with " / ".
fn code_end(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let line = lines.join(" / ");
    let left_out = line.chars().count().saturating_sub(400);
    let more = if left_out > 0 { "..." } else { "" };
    span(&format!("{more}{}", line.chars().skip(left_out).collect::<String>()))
}

fn span(line: &str) -> String {
    let line: String = line.chars().filter(|c| !c.is_control()).collect();
    format!("`{}`", line.replace('`', "'").replace('\\', "/").replace('|', "\\|"))
}

/// A set shipm was developed on, by its name. Its results are shown, and
/// left out of every total.
fn is_development(set: &str) -> bool {
    set.ends_with("-dev")
}

#[derive(Default)]
struct Tally {
    cases: usize,
    not_run: usize,
    matched: usize,
    false_alarms: usize,
    /// Misses, by what shipm said instead.
    unknown: usize,
    no_difference: usize,
    other: usize,
}

impl Tally {
    fn of<'a>(results: impl IntoIterator<Item = &'a CaseResult>) -> Tally {
        let mut t = Tally::default();
        for r in results {
            t.cases += 1;
            match r.verdict {
                Verdict::NotRun => t.not_run += 1,
                Verdict::Match => t.matched += 1,
                Verdict::FalseAlarm => t.false_alarms += 1,
                Verdict::Miss if r.outcome == "unknown" => t.unknown += 1,
                Verdict::Miss if no_difference(r) => t.no_difference += 1,
                Verdict::Miss => t.other += 1,
            }
        }
        t
    }

    fn ran(&self) -> usize {
        self.cases - self.not_run
    }
}

/// shipm's answer was `both_misbehave`.
fn fail_alike(r: &CaseResult) -> bool {
    r.outcome == "both_misbehave"
}

/// The worst miss: shipm reported no difference where there is one.
fn no_difference(r: &CaseResult) -> bool {
    r.expect != Expect::Same && matches!(r.outcome.as_str(), "same" | "both_misbehave")
}

/// One sentence per kind of case: how many changes shipm found, how many
/// non-changes it judged the same, and how often it cried wolf.
pub fn headline(eval: &Evaluation) -> String {
    let held_out: Vec<&CaseResult> = eval.results.iter().filter(|r| !is_development(&r.set)).collect();
    let (results, note) = if held_out.is_empty() {
        (eval.results.iter().collect(), " These are cases shipm was developed on.")
    } else {
        (held_out, "")
    };
    let side = |same: bool| Tally::of(results.iter().copied().filter(|r| (r.expect == Expect::Same) == same));
    let (change, keep) = (side(false), side(true));
    let mut parts = Vec::new();
    if change.ran() > 0 {
        let n = count(change.ran(), "change");
        let verb = if change.ran() == 1 { "alters" } else { "alter" };
        parts.push(format!("Of {n} that {verb} what a function does, shipm found {}.", change.matched));
    }
    if keep.ran() > 0 {
        let n = count(keep.ran(), "change");
        let verb = if keep.ran() == 1 { "keeps" } else { "keep" };
        // `both_misbehave` is a right answer here, and it is not `same`:
        // shipm found an input both versions fail on, and no difference.
        let alike =
            results.iter().filter(|r| r.expect == Expect::Same && r.verdict == Verdict::Match && fail_alike(r)).count();
        let both = match alike {
            0 => String::new(),
            _ => format!(", found both versions failing alike in {alike}"),
        };
        parts.push(format!(
            "Of {n} that {verb} what a function does, shipm judged {} the same{both} and raised {}.",
            keep.matched - alike,
            count(keep.false_alarms, "false alarm")
        ));
    }
    if parts.is_empty() {
        parts.push("No case ran.".to_string());
    }
    format!("{}{note}", parts.join(" "))
}

/// The results in short: the headline, how the run was made, a table by set,
/// why shipm answered `unknown`, and every case it got wrong by name.
pub fn overview(eval: &Evaluation) -> String {
    let mut s = format!("**{}**\n\n{}\n\n", headline(eval), provenance(eval));

    s.push_str(
        "| Set | Right answer | Cases | Not run | Right | Old crash shown | False alarms | Missed: `unknown` | Missed: no difference reported | Missed: other |\n\
         |---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut row = |name: &str, same: bool, results: Vec<&CaseResult>| {
        let crash = match CrashFixes::of(results.iter().copied()) {
            CrashFixes { found: 0, .. } => "-".to_string(),
            CrashFixes { found, old_crash_shown } => format!("{old_crash_shown} of {found}"),
        };
        let t = Tally::of(results);
        if t.cases > 0 {
            let (answer, alarms, wrong_same) = if same {
                ("no difference", t.false_alarms.to_string(), "-".to_string())
            } else {
                ("a difference", "-".to_string(), t.no_difference.to_string())
            };
            let _ = writeln!(
                s,
                "| {name} | {answer} | {} | {} | {} | {crash} | {alarms} | {} | {wrong_same} | {} |",
                t.cases, t.not_run, t.matched, t.unknown, t.other
            );
        }
    };
    let mut sets: Vec<&str> = eval.results.iter().map(|r| r.set.as_str()).collect();
    sets.dedup();
    for set in &sets {
        for same in [false, true] {
            let of_set = eval.results.iter().filter(|r| r.set == *set && (r.expect == Expect::Same) == same);
            row(&format!("`{set}`"), same, of_set.collect());
        }
    }
    let held_out: Vec<&&str> = sets.iter().filter(|s| !is_development(s)).collect();
    if held_out.len() > 1 {
        let label = if held_out.len() == sets.len() { "**all**" } else { "**all but `-dev`**" };
        for same in [false, true] {
            let of_all = eval.results.iter().filter(|r| !is_development(&r.set) && (r.expect == Expect::Same) == same);
            row(label, same, of_all.collect());
        }
    }

    let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
    for r in eval.results.iter().filter(|r| r.outcome == "unknown") {
        let reason = r.reason.as_deref().unwrap_or_default();
        *reasons.entry(reason.split([':', ';', '\n']).next().unwrap_or_default().trim()).or_default() += 1;
    }
    let mut reasons: Vec<(&str, usize)> = reasons.into_iter().collect();
    reasons.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    if !reasons.is_empty() {
        let list: Vec<String> = reasons.iter().map(|(reason, n)| format!("{} {n}", code(reason))).collect();
        let _ = writeln!(s, "\nReasons for `unknown`, over all sets: {}.", list.join(", "));
    }

    let mut section = |title: &str, wanted: &dyn Fn(&CaseResult) -> bool| {
        let rows: Vec<String> = eval
            .results
            .iter()
            .filter(|r| wanted(r))
            .map(|r| {
                let second = r.second_answer.as_deref().map(|a| format!("; the second time {}", code(a)));
                format!("- [{}]({}), `{}`: {}{}\n", r.id(), r.link, r.function, answer(r), second.unwrap_or_default())
            })
            .collect();
        if !rows.is_empty() {
            let _ = write!(s, "\n{title}:\n\n{}", rows.concat());
        }
    };
    section("False alarms", &|r| r.verdict == Verdict::FalseAlarm);
    section("No difference reported where there is one", &|r| r.verdict == Verdict::Miss && no_difference(r));
    section("Not run, because the case's own clone or build failed", &|r| r.verdict == Verdict::NotRun);
    section("Receipts that differed between the two checks", &|r| r.repeated == Some(false));
    s
}

fn provenance(eval: &Evaluation) -> String {
    let run = match &eval.run_url {
        Some(url) => format!("[eval run {}]({url})", url.rsplit('/').next().unwrap_or_default()),
        None => "a local run".to_string(),
    };
    let at = match &eval.commit {
        Some(sha) => format!(" at commit [`{}`]({REPOSITORY}/commit/{sha})", &sha[..7]),
        None => String::new(),
    };
    let twice: Vec<bool> = eval.results.iter().filter_map(|r| r.repeated).collect();
    let repeated = if twice.is_empty() {
        "Each case was checked once.".to_string()
    } else {
        format!(
            "{} checked twice on the same commits: {} of {} receipts came out the same, byte for byte.",
            if twice.len() == 1 { "1 case was".to_string() } else { format!("{} cases were", twice.len()) },
            twice.iter().filter(|same| **same).count(),
            twice.len()
        )
    };
    let tools: Vec<String> =
        eval.tools.iter().map(|t| format!("shipm {}, CBMC {}, {}", t.shipm, t.cbmc, code(&t.cc))).collect();
    let tools = if tools.is_empty() { String::new() } else { format!(" Tools: {}.", tools.join("; ")) };
    let b = &eval.bounds;
    format!(
        "From {run}{at}, {} in {}, with a time cap of {} seconds per function. {repeated} \"Same\" holds within the \
         bounds: loops unwound up to {} times, {} elements behind each pointer parameter, {} answers per outside \
         function.{tools}",
        count(eval.results.len(), "case"),
        count(eval.shards as usize, "job"),
        eval.time_cap,
        b.unwind,
        b.buf_len,
        b.max_calls
    )
}

/// What shipm said about a case, for a table or a list.
fn answer(r: &CaseResult) -> String {
    let word = match r.outcome.as_str() {
        "same" if r.bounded => "same (bounded)",
        "not_run" => "not run",
        word => word,
    };
    // The finding is Markdown from the report, where only code spans can
    // still hold a bar.
    match (&r.finding, &r.reason) {
        (Some(finding), _) => format!("{word}: {}", finding.replace('|', "\\|")),
        // A failed build: the command, then the end of what it printed.
        (None, Some(reason)) if r.verdict == Verdict::NotRun && reason.trim().contains('\n') => {
            let (command, output) = reason.split_once('\n').unwrap_or((reason, ""));
            format!("{word}: {} {}", code(command), code_end(output))
        }
        (None, Some(reason)) => format!("{word}: {}", code(reason)),
        (None, None) => word.to_string(),
    }
}

/// The overview, then every case.
pub fn full_report(eval: &Evaluation) -> String {
    let mut s = overview(eval);
    let mut set = "";
    for r in &eval.results {
        if r.set != set {
            set = &r.set;
            let _ = write!(
                s,
                "\n### {set}\n\n| Case | Function | Expected | shipm | Right | Seconds |\n|---|---|---|---|---|---|\n"
            );
        }
        let right = match r.verdict {
            Verdict::Match => "yes",
            Verdict::Miss => "no",
            Verdict::FalseAlarm => "no: false alarm",
            Verdict::NotRun => "-",
        };
        let _ = writeln!(
            s,
            "| [{}]({}) | `{}` | {} | {} | {right} | {} |",
            r.case,
            r.link,
            r.function,
            r.expect.word(),
            answer(r),
            r.seconds
        );
    }
    s
}

const BLOCK_START: &str = "<!-- results -->\n";
const BLOCK_END: &str = "<!-- /results -->";

/// `page` with the text between its two results marks replaced by the
/// overview of `eval` and a link to every case, `table`.
pub fn with_results(page: &str, eval: &Evaluation, table: &str) -> Result<String> {
    let (Some((before, rest)), 1) = (page.split_once(BLOCK_START), page.matches(BLOCK_START).count()) else {
        bail!("it needs one line {}", BLOCK_START.trim())
    };
    let Some((_, after)) = rest.split_once(BLOCK_END) else { bail!("it needs a line {BLOCK_END} below") };
    Ok(format!(
        "{before}{BLOCK_START}<!-- Written by `shipm eval readme` from results.json. Do not edit. -->\n\n{}\nEvery case, \
         with shipm's answer: [{table}]({table}).\n{BLOCK_END}{after}",
        overview(eval)
    ))
}

/// Writes the results block of each page in `pages`, and every case to
/// `results.md` beside `results`.
pub fn write_pages(results: &Path, pages: &[PathBuf]) -> Result<()> {
    let eval = Evaluation::load(results)?;
    if eval.shard.is_some() {
        bail!("{} holds one shard of a run: merge the shards first", results.display());
    }
    let table = results.with_file_name("results.md");
    for page in pages {
        let text = fs::read_to_string(page).with_context(|| format!("reading {}", page.display()))?;
        let link = table.strip_prefix(page.parent().unwrap_or(Path::new(""))).unwrap_or(&table);
        let text = with_results(&text, &eval, &link.to_string_lossy())
            .with_context(|| format!("writing the results into {}", page.display()))?;
        outdir::write(page, text)?;
    }
    outdir::write(&table, every_case(&eval))
}

/// The page of every case: `results.md`.
pub fn every_case(eval: &Evaluation) -> String {
    format!(
        "# Evaluation: every case\n\n<!-- Written by `shipm eval readme` from results.json. Do not edit. -->\n\n{}",
        full_report(eval)
    )
}
