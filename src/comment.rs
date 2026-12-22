//! `shipm comment`: the half of the GitHub Action that can write.
//!
//! It runs in a workflow of its own once a check has finished, and never
//! checks out, builds or runs anything from the pull request. The check had
//! a stranger's code on its machine, so its receipt is only data here: it
//! must be about the pull request's current commit, compared from where the
//! pull request starts, and written by a workflow the pull request did not
//! change. The report is then rendered again from it.
//!
//! A run that left no receipt to accept is said to have none, in fixed words,
//! so that an older result does not stay on screen; nothing from the receipt
//! or from an error goes into them. The exit code is 0 when a result was
//! posted or nothing needs saying, and 2 when the receipt is refused or
//! missing or GitHub cannot be reached; the log says why.

use std::fs;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::github::{Comment, Folder, GitHub, Pull};
use crate::receipt::{self, is_sha, Receipt};
use crate::report::{self, outcome_word};

/// The workflow that runs the check, unless `--workflow` names another.
pub const WORKFLOW: &str = ".github/workflows/shipm.yml";
/// The artifact the check's workflow uploads, and the file in it.
pub const ARTIFACT: &str = "shipm-receipt";
pub const RECEIPT_FILE: &str = "receipt.json";

/// How often a job writes its text again when another job takes it away.
const TRIES: usize = 5;
/// The login and account type of the workflow's own token.
const AUTHOR: (&str, &str) = ("github-actions[bot]", "Bot");
/// How shipm's comment starts, so that a later run finds it.
const MARKER: &str = "<!-- shipm-comment ";
/// The most characters a comment holds. GitHub takes 65,536.
const COMMENT_CAP: usize = 60_000;
/// The most characters of one text, and entries of one list, inside a function's result.
const TEXT_CAP: usize = 300;
const LIST_CAP: usize = 32;
/// The folders a workflow's own files come from.
const WORKFLOW_FOLDERS: [&str; 2] = ["workflows", "actions"];
/// `compare` lists no more files than this.
const COMPARED_FILES: usize = 300;

#[derive(Deserialize)]
struct Event {
    action: String,
    workflow_run: Run,
    repository: Repository,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

/// The finished run of the check. GitHub wrote it, but the branch's name is
/// the pull request author's choice.
#[derive(Deserialize)]
struct Run {
    id: u64,
    run_attempt: u64,
    /// The workflow's file. A name proves nothing: any workflow can take it.
    path: String,
    event: String,
    conclusion: Option<String>,
    head_sha: String,
    head_branch: Option<String>,
    head_repository: Option<HeadRepository>,
}

#[derive(Deserialize)]
struct HeadRepository {
    id: u64,
    owner: Owner,
}

#[derive(Deserialize)]
struct Owner {
    login: String,
}

/// Comments on the pull request of the run in `event`; the exit code.
pub fn run(event: &Path, workflow: &str) -> u8 {
    let results = match handle(event, workflow) {
        Ok(results) => results,
        Err(e) => vec![Err(e)],
    };
    let mut code = 0;
    for result in results {
        match result {
            Ok(done) => eprintln!("{}", log_line(&done)),
            Err(e) => {
                eprintln!("{}", log_line(&format!("error: {e:#}")));
                code = 2;
            }
        }
    }
    code
}

/// `text` as one line of a workflow's log. The runner takes a line that
/// starts with `::`, or holds `##[`, as a command, and text from a receipt
/// can hold either.
fn log_line(text: &str) -> String {
    let line: String = text.chars().take(2000).map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("shipm: {}", line.replace("##[", "## ["))
}

/// What was done, or why it was not, for each pull request the run is about.
fn handle(event: &Path, workflow: &str) -> Result<Vec<Result<String>>> {
    let text = fs::read(event).with_context(|| format!("reading {}", event.display()))?;
    let event: Event = serde_json::from_slice(&text).context("the event is not a workflow_run event")?;
    let run = event.workflow_run;
    let nothing = |why: String| Ok(vec![Ok(format!("nothing to post: {why}"))]);
    if event.action != "completed" || run.event != "pull_request" {
        return nothing(format!("run {} is not a finished run for a pull request", run.id));
    }
    if !is_sha(&run.head_sha) {
        bail!("the event's head is not a full commit SHA");
    }
    let (Some(branch), Some(from)) = (&run.head_branch, &run.head_repository) else {
        return nothing(format!("the branch run {} was for is gone", run.id));
    };
    let github = GitHub::new(&event.repository.full_name)?;
    // For a fork the event names no pull request, so it is found by its head.
    let mut pulls = github.open_pulls(&from.owner.login, branch)?;
    pulls.retain(|p| {
        p.head.sha == run.head_sha && p.head.branch == *branch && p.head.repo.as_ref().is_some_and(|r| r.id == from.id)
    });
    if pulls.is_empty() {
        return nothing(format!("{} is no longer the head of an open pull request", run.head_sha));
    }
    // One branch can have a pull request to each of several branches.
    let only = pulls.len() == 1;
    let about = |pull: &Pull| {
        let done = comment_on(&github, &run, pull, workflow, only);
        done.map(|d| format!("pull request {}: {d}", pull.number))
            .with_context(|| format!("pull request {}", pull.number))
    };
    Ok(pulls.iter().map(about).collect())
}

fn comment_on(github: &GitHub, run: &Run, pull: &Pull, workflow: &str, only: bool) -> Result<String> {
    let range = github.compare(&pull.base.sha, &run.head_sha)?;
    let base = range.merge_base;
    if !is_sha(&base) {
        bail!("GitHub named no commit the pull request starts from");
    }
    let c = |f: &String| f.ends_with(".c") || f.ends_with(".h");
    let changes_c = range.files.len() >= COMPARED_FILES || range.files.iter().any(c);
    if changes_workflows(github, &base, &run.head_sha)? {
        let body = workflow_notice(&base, &run.head_sha);
        return post(github, run, pull, &base, Some(&body), changes_c);
    }
    if run.path != workflow {
        bail!("run {} is of {}, not of {workflow}", run.id, run.path);
    }
    let why = match read_receipt(github, run) {
        Ok(receipt) if receipt.base == base => {
            return post(github, run, pull, &base, Some(&render(&receipt)), names_anything(&receipt));
        }
        Ok(receipt) => {
            let why = format!("the receipt compares from {}, but the pull request starts at {base}", receipt.base);
            if !only {
                return Ok(format!("nothing to post: {why}"));
            }
            anyhow!(why)
        }
        Err(why) => why,
    };
    // A run that waits for approval, or that its workflow skips, checks
    // nothing by design: it ends an older result, but starts no comment.
    let conclusion = run.conclusion.as_deref().unwrap_or("none");
    let start = changes_c && !matches!(conclusion, "action_required" | "skipped");
    let done = post(github, run, pull, &base, None, start);
    // A failed post is the smaller news, and still in the log.
    let done = done.unwrap_or_else(|e| format!("the notice could not be posted: {e:#}"));
    match conclusion {
        "success" | "failure" | "timed_out" => Err(why.context(done)),
        _ => Ok(format!("{done}; run {} ended as {conclusion}: {why:#}", run.id)),
    }
}

fn read_receipt(github: &GitHub, run: &Run) -> Result<Receipt> {
    let receipt = receipt::from_untrusted(&github.artifact_file(run.id, ARTIFACT, RECEIPT_FILE)?)?;
    if receipt.head != run.head_sha {
        bail!("the receipt is for commit {}, but the run was for {}", receipt.head, run.head_sha);
    }
    Ok(receipt)
}

/// Makes `result`, or without one the notice that there is none, shipm's one
/// comment on the pull request, unless a comment that must stay is there;
/// `start` is whether it is worth a first one.
///
/// Two jobs can do this at once, and GitHub has no way to write only if
/// nothing changed. So all of them write to the oldest comment, which none
/// deletes, and each looks again after it wrote: it removes the others, and
/// writes again when its text did not stay.
///
/// The notice never replaces a result for the same two commits, and any
/// result replaces the notice: the result is still true, and the run without
/// one can have been for another pull request of the same branch, opened to
/// hide it.
fn post(github: &GitHub, run: &Run, pull: &Pull, base: &str, result: Option<&str>, start: bool) -> Result<String> {
    let now = github.pull(pull.number)?;
    if now.state != "open" || now.head.sha != run.head_sha || now.base.branch != pull.base.branch {
        return Ok(format!("nothing to post: it moved on from {} while this ran", run.head_sha));
    }
    let this = (run.id, run.run_attempt);
    // The notice is written as from no run, so that every result is newer.
    let mine = Mark { run: result.map_or((0, 0), |_| this), range: format!("{base}..{}", run.head_sha) };
    let stays =
        |other: &Mark| if result.is_some() { other.run > this } else { other.run > this || other.range == mine.range };
    let text = result.map_or_else(|| no_receipt_notice(github, run, base), str::to_string);
    let body = format!("{MARKER}run={} attempt={} range={} -->\n{text}", mine.run.0, mine.run.1, mine.range);
    let mut created: Option<Comment> = None;
    let mut done = None;
    for _ in 0..TRIES {
        let mut own = github.comments(pull.number)?;
        own.retain(is_own);
        // GitHub may list a comment only some time after it took it.
        if let Some(new) = created.as_ref().filter(|new| own.iter().all(|c| c.id != new.id)) {
            own.push(new.clone());
        }
        own.sort_by_key(|c| c.id);
        let marks: Vec<Mark> = own.iter().map(mark_of).collect();
        let written = done.is_some();
        if let Some(newer) = marks.iter().find(|m| stays(m) && !(written && **m == mine)) {
            remove_extras(github, &own, &marks, &mine, this)?;
            return Ok(match newer.run {
                (0, 0) => "nothing to post: the comment says already that there is no result".to_string(),
                (id, attempt) => format!("nothing to post: the comment has the result of run {id}, attempt {attempt}"),
            });
        }
        match own.first() {
            Some(_) if written && marks[0] == mine => {
                remove_extras(github, &own, &marks, &mine, this)?;
                return Ok(done.unwrap_or_default());
            }
            Some(oldest) => {
                github.update_comment(oldest.id, &body)?;
                done = Some("comment updated".to_string());
            }
            None if !start => return Ok("nothing to post: it changes no C function that was checked".to_string()),
            None => {
                created = Some(github.create_comment(pull.number, &body)?);
                done = Some("comment created".to_string());
            }
        }
    }
    bail!("other jobs kept changing the comment")
}

/// Deletes shipm's comments but the oldest. One newer than all the others
/// stays too, unless `this` run is newer and about other commits: its job
/// still has to move that text to the oldest.
fn remove_extras(github: &GitHub, own: &[Comment], marks: &[Mark], mine: &Mark, this: (u64, u64)) -> Result<()> {
    let newest = marks.iter().map(|m| m.run).max().unwrap_or_default();
    for (comment, mark) in own.iter().zip(marks).skip(1) {
        let outdated = mark.run < this && mark.range != mine.range;
        if mark.run <= marks[0].run || mark.run < newest || outdated {
            github.delete_comment(comment.id).context("removing a second comment")?;
        }
    }
    Ok(())
}

/// Whether the pull request changes a file workflows are read from. GitHub
/// takes the check's workflow from the pull request merged into its base, so
/// one that does may have written the receipt itself; and one that adds a
/// workflow can leave the check a cache it filled. What cannot be told counts
/// as changed.
fn changes_workflows(github: &GitHub, base: &str, head: &str) -> Result<bool> {
    let (Some(old), Some(new)) = (github.folder(base)?, github.folder(head)?) else { return Ok(true) };
    let (old, new) = (old.get(".github"), new.get(".github"));
    if old == new {
        return Ok(false);
    }
    let inside = |entry: Option<&(String, String)>| match entry {
        None => Ok(Some(Folder::new())),
        Some((kind, sha)) if kind == "tree" => github.folder(sha),
        Some(_) => Ok(None),
    };
    let (Some(old), Some(new)) = (inside(old)?, inside(new)?) else { return Ok(true) };
    Ok(WORKFLOW_FOLDERS.iter().any(|name| old.get(*name) != new.get(*name)))
}

/// shipm's comment on a pull request. Someone else can write the marker, so
/// the author counts too.
fn is_own(comment: &Comment) -> bool {
    comment.user.as_ref().is_some_and(|u| (u.login.as_str(), u.kind.as_str()) == AUTHOR)
        && comment.body.as_ref().is_some_and(|b| b.starts_with(MARKER))
}

/// Which run and attempt a comment of shipm's is from (0 and 0 for the
/// notice that there is no result), and the two commits it is about.
#[derive(Debug, Clone, Default, PartialEq)]
struct Mark {
    run: (u64, u64),
    range: String,
}

/// The mark in a comment's first line; one that cannot be read is older than any run.
fn mark_of(comment: &Comment) -> Mark {
    let read = || {
        let line = comment.body.as_ref()?.strip_prefix(MARKER)?.split_once(" -->")?.0;
        let (run, rest) = line.strip_prefix("run=")?.split_once(" attempt=")?;
        let (attempt, range) = rest.split_once(" range=")?;
        Some(Mark { run: (run.parse().ok()?, attempt.parse().ok()?), range: range.to_string() })
    };
    read().unwrap_or_default()
}

/// Fixed words: why there is no result can be a stranger's text, so that is
/// for the log.
fn no_receipt_notice(github: &GitHub, run: &Run, base: &str) -> String {
    let head = &run.head_sha[..12];
    format!(
        "**shipm** `{}..{head}`: no result for commit `{head}`. shipm got no receipt it accepts from \
         [run {}]({}) of the check, so it says nothing about what this change does.\n",
        &base[..12],
        run.id,
        github.run_page(run.id)
    )
}

fn workflow_notice(base: &str, head: &str) -> String {
    format!(
        "**shipm** `{}..{}`: no result. This pull request changes files under `.github/workflows` or \
         `.github/actions`, and the check runs from those, so its receipt proves nothing and is not shown. Read \
         that change first; `shipm check {base}..{head}` on a machine of your own gives a result to trust.\n",
        &base[..12],
        &head[..12]
    )
}

/// The receipt's lists of findings and files, by field, whichever the
/// receipt type has: everything in it that is a list, but the limits.
fn lists(receipt: &Value) -> impl Iterator<Item = (&String, &Vec<Value>)> {
    let fields = receipt.as_object().into_iter().flatten();
    fields.filter(|(field, _)| *field != "limits").filter_map(|(field, v)| Some((field, v.as_array()?)))
}

/// Whether the receipt names a function or a file at all.
fn names_anything(receipt: &Receipt) -> bool {
    let value = serde_json::to_value(receipt).expect("a receipt always serialises");
    let any = lists(&value).any(|(_, list)| !list.is_empty());
    any
}

/// The comment for a receipt, without its marker: the report, with long
/// texts cut, and with the least serious entries left out when it would not
/// fit. It says so when anything is missing, and the first line always
/// counts everything.
fn render(receipt: &Receipt) -> String {
    let mut sorted = receipt.clone();
    let rank = |word: &str| report::ORDER.iter().position(|w| *w == word);
    sorted.functions.sort_by_key(|f| rank(outcome_word(&f.outcome)));

    let mut value = serde_json::to_value(&sorted).expect("a receipt always serialises");
    let mut cut = false;
    for (field, v) in value.as_object_mut().into_iter().flatten() {
        match v {
            Value::Array(items) if field != "limits" => items.iter_mut().for_each(|i| shorten(i, &mut cut)),
            Value::Object(_) => shorten(v, &mut cut),
            _ => {}
        }
    }
    // One word for each entry, in the order they are kept: functions, most
    // serious first, then the other lists.
    let mut words: Vec<String> = sorted.functions.iter().map(|f| outcome_word(&f.outcome).to_string()).collect();
    for (field, list) in lists(&value).filter(|(field, _)| *field != "functions") {
        words.extend(list.iter().map(|_| field.replace('_', " ")));
    }

    let all = report::markdown(&keep(&value, words.len()));
    let first = all.lines().next().unwrap_or_default();
    let with = |kept: usize| {
        let mut notes = format!("This is about commit `{}` alone, not about a later push.", &receipt.head[..12]);
        if kept < words.len() {
            let mut counts: Vec<(&str, usize)> = Vec::new();
            for word in &words[kept..] {
                match counts.last_mut() {
                    Some((last, n)) if last == word => *n += 1,
                    _ => counts.push((word, 1)),
                }
            }
            let counts: Vec<String> = counts.iter().map(|(word, n)| format!("{n} {word}")).collect();
            notes += &format!(" Left out here, because a comment has a size limit: {}.", counts.join(", "));
        }
        if cut {
            notes += " Long texts and lists are cut.";
        }
        if cut || kept < words.len() {
            notes += &format!(" The run's artifact `{ARTIFACT}` holds all of it.");
        }
        let text = if kept == words.len() { all.clone() } else { report::markdown(&keep(&value, kept)) };
        let rest = text.split_once('\n').map_or("", |(_, rest)| rest);
        format!("{first}\n\n{notes}\n{rest}")
    };
    let fits = |text: &String| text.chars().count() <= COMMENT_CAP;
    let whole = with(words.len());
    if fits(&whole) {
        return whole;
    }
    // Doubled first: rendering is only ever twice as long as what fits.
    let (mut best, mut low, mut high) = (with(0), 0, 1);
    while high < words.len() {
        let text = with(high);
        if !fits(&text) {
            break;
        }
        (best, low, high) = (text, high, 2 * high);
    }
    high = high.min(words.len());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        let text = with(middle);
        if fits(&text) {
            (best, low) = (text, middle);
        } else {
            high = middle;
        }
    }
    best
}

/// The receipt with only the first `kept` entries of its lists, functions first.
fn keep(receipt: &Value, mut kept: usize) -> Receipt {
    let mut short = serde_json::Map::new();
    let mut fields: Vec<(&String, &Value)> = receipt.as_object().into_iter().flatten().collect();
    fields.sort_by_key(|(field, _)| *field != "functions");
    for (field, value) in fields {
        let value = match value {
            Value::Array(list) if field != "limits" => {
                let list: Vec<Value> = list.iter().take(kept).cloned().collect();
                kept -= list.len();
                Value::Array(list)
            }
            other => other.clone(),
        };
        short.insert(field.clone(), value);
    }
    serde_json::from_value(Value::Object(short)).expect("a receipt with fewer entries is a receipt")
}

/// Cuts every long text and list in `value`, and notes in `cut` that it did.
fn shorten(value: &mut Value, cut: &mut bool) {
    match value {
        Value::String(text) => {
            if let Some((at, _)) = text.char_indices().nth(TEXT_CAP) {
                text.truncate(at);
                text.push('…');
                *cut = true;
            }
        }
        Value::Array(items) => {
            *cut |= items.len() > LIST_CAP;
            items.truncate(LIST_CAP);
            items.iter_mut().for_each(|i| shorten(i, cut));
        }
        Value::Object(fields) => fields.values_mut().for_each(|v| shorten(v, cut)),
        _ => {}
    }
}
