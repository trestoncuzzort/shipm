//! `shipm comment`: the half of the GitHub Action that can write.
//!
//! It runs in a workflow of its own once a check has finished, and never
//! checks out, builds or runs anything from the pull request. The check had
//! a stranger's code on its machine, so its receipt is only data here: it
//! must compare the branch the pull request targets with a merge of the pull
//! request's current commit into it, and be written by a workflow that this
//! merge does not change. The report is then rendered again from it.
//!
//! The target branch can move on without an event that reaches shipm, so the
//! comment names the commit of it that was compared, and stays.
//!
//! A run that left no receipt to accept is said to have none, in fixed words,
//! so that an older result does not stay on screen; nothing from the receipt
//! or from an error goes into them. A check can also not start at all: a
//! commit message can skip it. So the same workflow runs when the pull
//! request itself changes, and then only looks: a comment about another commit
//! or target branch than it has now gives way to a notice, also in fixed words.
//!
//! The exit code is 0 when a result was posted or nothing needs saying, and 2
//! when the receipt is refused or missing or GitHub cannot be reached; the
//! log says why.

use std::cmp::Reverse;
use std::fs;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::github::{Comment, Folder, GitHub, Pull, Run};
use crate::receipt::{self, is_sha, Receipt};
use crate::report::{self, outcome_word};

/// The workflow that runs the check, unless `--workflow` names another.
pub const WORKFLOW: &str = ".github/workflows/shipm.yml";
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

/// Of the two events, each holds its own one of `workflow_run` and `pull_request`.
#[derive(Deserialize)]
struct Event {
    action: String,
    repository: Repository,
    workflow_run: Option<Run>,
    pull_request: Option<Numbered>,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

/// The pull request of an event. The rest is read anew: it can have changed since.
#[derive(Deserialize)]
struct Numbered {
    number: u64,
}

/// Comments on the pull request `event` is about; the exit code.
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

/// What was done, or why it was not, for each pull request the event is about.
fn handle(event: &Path, workflow: &str) -> Result<Vec<Result<String>>> {
    let text = fs::read(event).with_context(|| format!("reading {}", event.display()))?;
    let neither = "the event is not a workflow_run event, nor one of a pull request";
    let event: Event = serde_json::from_slice(&text).context(neither)?;
    let run = match (event.workflow_run, event.pull_request) {
        (Some(run), None) => run,
        (None, Some(Numbered { number })) => {
            let done = look(&GitHub::new(&event.repository.full_name)?, number, workflow);
            let done = done.map(|d| format!("pull request {number}: {d}"));
            return Ok(vec![done.with_context(|| format!("pull request {number}"))]);
        }
        _ => bail!(neither),
    };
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
    let comment = |pull: &Pull| {
        let done = comment_on(&github, &run, pull, workflow, only);
        done.map(|d| format!("pull request {}: {d}", pull.number))
            .with_context(|| format!("pull request {}", pull.number))
    };
    Ok(pulls.iter().map(comment).collect())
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
        return post(github, workflow, pull, &Text::result(run, pull, workflow_notice(pull, false), changes_c));
    }
    if run.path != workflow {
        bail!("run {} is of {}, not of {workflow}", run.id, run.path);
    }
    // GitHub ran the check from the merge, not from the head, and the two can
    // differ where the comparison above shows nothing: a merge in the pull
    // request can take back what its base has since.
    let merge = github.merge(pull.number, &run.head_sha);
    let read = match merge.and_then(|(merge, onto)| changes_workflows(github, &onto, &merge)) {
        Ok(true) => {
            return post(github, workflow, pull, &Text::result(run, pull, workflow_notice(pull, true), changes_c));
        }
        Ok(false) => read_receipt(github, run, pull),
        Err(why) => Err(why),
    };
    let conclusion = run.conclusion.as_deref().unwrap_or("none");
    let why = match read {
        Ok(Some(receipt)) => {
            let text = Text::result(run, pull, render(&receipt, &run.head_sha), names_anything(&receipt));
            return post(github, workflow, pull, &text);
        }
        Ok(None) if !only && conclusion == "success" => {
            return Ok(format!("nothing to post: run {} was for another pull request of the branch", run.id));
        }
        Ok(None) => anyhow!("run {} has no artifact {}", run.id, receipt_name(pull)),
        Err(why) => why,
    };
    // A run that waits for approval, or that its workflow skips, checks
    // nothing by design: it ends an older result, but starts no comment.
    let start = changes_c && !matches!(conclusion, "action_required" | "skipped");
    let mark = Mark { run: NO_RECEIPT, about: about(pull) };
    let done =
        post(github, workflow, pull, &Text { run: Some(run), mark, text: no_receipt_notice(github, run), start });
    // A failed post is the smaller news, and still in the log.
    let done = done.unwrap_or_else(|e| format!("the notice could not be posted: {e:#}"));
    match conclusion {
        "success" | "failure" | "timed_out" => Err(why.context(done)),
        _ => Ok(format!("{done}; run {} ended as {conclusion}: {why:#}", run.id)),
    }
}

/// The pull request changed: a comment about the commit or the target branch
/// it had must not stand there as if it were about what it has now. No check
/// has to have started for that, so this starts no comment and waits for none.
fn look(github: &GitHub, number: u64, workflow: &str) -> Result<String> {
    let pull = github.pull(number)?;
    if pull.state != "open" {
        return Ok("nothing to post: it is closed".to_string());
    }
    if !is_sha(&pull.head.sha) {
        bail!("GitHub named no commit of the pull request");
    }
    let mark = Mark { run: WAITING, about: about(&pull) };
    let text = waiting_notice(&pull.head.sha);
    post(github, workflow, &pull, &Text { run: None, mark, text, start: false })
}

/// The branch a pull request targets, as `action/fetch.sh` writes it: a
/// branch's name can hold what neither a file's name nor a mark can.
fn target(pull: &Pull) -> String {
    hex::encode(&Sha256::digest(&pull.base.branch)[..8])
}

/// The artifact `action/fetch.sh` has the receipt uploaded as. A run does not
/// say which pull request it was for, and one commit can have several, or one
/// that is pointed at another branch; this name does.
///
/// It must end in `.json`. `gh` writes a control character in a JSON answer
/// as text (`^G`), which leaves a receipt that is still valid; in any other
/// text it refuses to print one, and a file name in a pull request can hold one.
fn receipt_name(pull: &Pull) -> String {
    format!("shipm-receipt-{}-{}.json", pull.number, target(pull))
}

/// The run's receipt for this pull request, if it left one.
fn read_receipt(github: &GitHub, run: &Run, pull: &Pull) -> Result<Option<Receipt>> {
    let Some(bytes) = github.artifact(run.id, &receipt_name(pull))? else { return Ok(None) };
    let receipt = receipt::from_untrusted(&bytes)?;
    let (old, new) = (&receipt.base, &receipt.head);
    if github.parents(new)? != [old.as_str(), run.head_sha.as_str()] {
        bail!("the receipt compares {old} with {new}, which is no merge of {} into it", run.head_sha);
    }
    // What GitHub names as the base is the target branch as it was at the
    // last push or change of target. The merge can be on a later commit of
    // it; one on an earlier, or on another branch, is from before that.
    if *old != pull.base.sha && github.compare(&pull.base.sha, old)?.merge_base != pull.base.sha {
        bail!("the receipt compares from {old}, which does not have the target branch's {}", pull.base.sha);
    }
    Ok(Some(receipt))
}

/// What a job wants shipm's comment to say.
struct Text<'a> {
    /// The run the job is for; None when the pull request changed and the job only looks.
    run: Option<&'a Run>,
    mark: Mark,
    text: String,
    /// Whether it is worth a first comment.
    start: bool,
}

impl Text<'_> {
    fn result<'a>(run: &'a Run, pull: &Pull, text: String, start: bool) -> Text<'a> {
        let mark = Mark { run: (run.id, run.run_attempt), about: about(pull) };
        Text { run: Some(run), mark, text, start }
    }
}

/// Makes `wanted` shipm's one comment on the pull request, unless a comment
/// that must stay is there.
///
/// Two jobs can do this at once, and GitHub has no way to write only if
/// nothing changed. So all of them write to the oldest comment, which none
/// deletes, and each looks again after it wrote: it removes the others, and
/// writes again when its text did not stay. A text that must stay and is not
/// on the oldest is moved there by whoever sees it. The job that wrote it may
/// have ended: the oldest comment can become visible after a later one.
///
/// A notice never replaces a result for the same commit and target branch,
/// and any result replaces a notice: the result is still true, and the run
/// without one can have been for another pull request of the same branch,
/// opened to hide it.
fn post(github: &GitHub, workflow: &str, pull: &Pull, wanted: &Text) -> Result<String> {
    let now = github.pull(pull.number)?;
    if now.state != "open" || now.head.sha != pull.head.sha || now.base.branch != pull.base.branch {
        return Ok(format!("nothing to post: it moved on from {} while this ran", pull.head.sha));
    }
    let mine = &wanted.mark;
    let this = wanted.run.map(|run| (run.id, run.run_attempt));
    let newer = |other: &Mark| this.is_some_and(|this| other.run > this);
    let notice = mine.run <= NO_RECEIPT;
    let stays = |other: &Mark| newer(other) || (notice && other.about == mine.about && other.run >= mine.run);
    let body = format!("{MARKER}run={} attempt={} {} -->\n{}", mine.run.0, mine.run.1, mine.about, wanted.text);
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
        let mut marks: Vec<Mark> = own.iter().map(mark_of).collect();
        for mark in &mut marks {
            let counts = match wanted.run {
                Some(run) => !newer(mark) || is_from_a_run(github, mark, run, workflow)?,
                None => mark.about == mine.about,
            };
            if !counts {
                *mark = Mark::default();
            }
        }
        let written = done.is_some();
        let staying = (0..own.len()).filter(|k| stays(&marks[*k]) && !(written && marks[*k] == *mine));
        // The newest, and of equal ones the oldest comment.
        if let Some(at) = staying.min_by_key(|k| Reverse(marks[*k].run)) {
            if at > 0 {
                github.update_comment(own[0].id, own[at].body.as_deref().unwrap_or_default())?;
                continue;
            }
            remove_extras(github, &own)?;
            return Ok(match marks[at].run {
                WAITING | NO_RECEIPT => "nothing to post: the comment says already that there is no result".to_string(),
                (id, attempt) => format!("nothing to post: the comment has the result of run {id}, attempt {attempt}"),
            });
        }
        match own.first() {
            Some(_) if written && marks[0] == *mine => {
                remove_extras(github, &own)?;
                return Ok(done.unwrap_or_default());
            }
            Some(oldest) => {
                github.update_comment(oldest.id, &body)?;
                done = Some("comment updated".to_string());
            }
            None if !wanted.start => {
                let why = match wanted.run {
                    Some(_) => "it changes no C function that was checked",
                    None => "it has no comment of shipm's",
                };
                return Ok(format!("nothing to post: {why}"));
            }
            None => {
                created = Some(github.create_comment(pull.number, &body)?);
                done = Some("comment created".to_string());
            }
        }
    }
    bail!("other jobs kept changing the comment")
}

/// Whether the run in `mark`, newer than `this`, is one of the check for the
/// same branch. Another workflow of the project can post a stranger's words
/// under the same name, and a made-up number would never be passed, so that
/// shipm stayed silent for good.
fn is_from_a_run(github: &GitHub, mark: &Mark, this: &Run, workflow: &str) -> Result<bool> {
    let Some(run) = github.run(mark.run.0)? else { return Ok(false) };
    let from = |run: &Run| (run.head_repository.as_ref().map(|r| r.id), run.head_branch.clone());
    Ok(run.path == workflow && mark.run.1 <= run.run_attempt && from(&run) == from(this))
}

/// Deletes shipm's comments but the oldest, which has the text that stays.
fn remove_extras(github: &GitHub, own: &[Comment]) -> Result<()> {
    own.iter().skip(1).try_for_each(|c| github.delete_comment(c.id).context("removing a second comment"))
}

/// Whether a file workflows are read from differs between two commits.
/// GitHub takes the check's workflow from the pull request merged into its
/// base, so one that changes it may have written the receipt itself; and one
/// that adds a workflow can leave the check a cache it filled. What cannot be
/// told counts as changed.
fn changes_workflows(github: &GitHub, old: &str, new: &str) -> Result<bool> {
    let (Some(old), Some(new)) = (github.folder(old)?, github.folder(new)?) else { return Ok(true) };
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

/// In place of a run in the mark of a notice, so that every result is newer:
/// no result yet, and none from a run that has ended.
const WAITING: (u64, u64) = (0, 0);
const NO_RECEIPT: (u64, u64) = (0, 1);

/// What a comment on the pull request is about: its commit and its target branch.
fn about(pull: &Pull) -> String {
    format!("head={} target={}", pull.head.sha, target(pull))
}

/// Which run and attempt a comment of shipm's is from, and what it is [`about`].
#[derive(Debug, Clone, Default, PartialEq)]
struct Mark {
    run: (u64, u64),
    about: String,
}

/// The mark in a comment's first line; one that cannot be read is older than any run.
fn mark_of(comment: &Comment) -> Mark {
    let read = || {
        let line = comment.body.as_ref()?.strip_prefix(MARKER)?.split_once(" -->")?.0;
        let (run, rest) = line.strip_prefix("run=")?.split_once(" attempt=")?;
        let (attempt, about) = rest.split_once(' ')?;
        Some(Mark { run: (run.parse().ok()?, attempt.parse().ok()?), about: about.to_string() })
    };
    read().unwrap_or_default()
}

/// Fixed words: why there is no result can be a stranger's text, so that is
/// for the log.
fn no_receipt_notice(github: &GitHub, run: &Run) -> String {
    format!(
        "**shipm**: no result for commit `{}`. shipm got no receipt it accepts from [run {}]({}) of the check, so it \
         says nothing about what this change does.\n",
        &run.head_sha[..12],
        run.id,
        github.run_page(run.id)
    )
}

fn waiting_notice(head: &str) -> String {
    format!(
        "**shipm**: no result yet for commit `{}`. What stood here was about an earlier commit or another target \
         branch. Until a check of this one has ended, shipm says nothing about what this change does. GitHub starts \
         no check while a pull request conflicts with its target branch, or when its last commit message says to skip \
         it.\n",
        &head[..12]
    )
}

/// `hidden` is for a change that only the merge shows.
fn workflow_notice(pull: &Pull, hidden: bool) -> String {
    let who = if hidden { "Merging this pull request" } else { "This pull request" };
    let list = if hidden { " (GitHub's list of changed files can leave it out)" } else { "" };
    format!(
        "**shipm**: no result for commit `{}`. {who} changes files under `.github/workflows` or `.github/actions`, \
         and the check runs from those, so its receipt proves nothing and is not shown. Read that change first{list}. \
         On a machine of your own, `git fetch origin pull/{}/merge` and then `shipm check FETCH_HEAD^1..FETCH_HEAD` \
         give a result to trust.\n",
        &pull.head.sha[..12],
        pull.number
    )
}

/// What a result is about, in a line under the first.
fn note(receipt: &Receipt, head: &str) -> String {
    format!(
        "This is about commit `{}` alone, not about a later push: what merging it changes in the target branch as of \
         commit `{}`.",
        &head[..12],
        &receipt.base[..12]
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
fn render(receipt: &Receipt, head: &str) -> String {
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
        let mut notes = note(receipt, head);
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
            notes += " The run's artifact holds all of it.";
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
