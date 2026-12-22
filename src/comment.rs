//! `shipm comment`: the half of the GitHub Action that can write.
//!
//! It runs in a workflow of its own once a check has finished, and never
//! checks out, builds or runs anything from the pull request. The check had
//! a stranger's code on its machine, so its receipt is only data here: it
//! must compare a commit of the branch the pull request targets with a merge
//! of the pull request's current commit into it, and be written by a workflow
//! that this merge does not change. A run does not say which pull request it
//! was for, so there must be none from the same branch whose check could have
//! run from other files. The report is then rendered again from the receipt.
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
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::github::{not_found, seconds, tip_of, Comment, Folder, GitHub, Pull, Run};
use crate::others::FileKind;
use crate::receipt::{self, is_sha, Receipt};
use crate::report::{markdown_for, Place, MOST_CHARS};

/// The workflow that runs the check, unless `--workflow` names another.
pub const WORKFLOW: &str = ".github/workflows/shipm.yml";
/// How often a job writes its text again when another job takes it away.
const TRIES: usize = 5;
/// The login and account type of the workflow's own token.
const AUTHOR: (&str, &str) = ("github-actions[bot]", "Bot");
/// How shipm's comment starts, so that a later run finds it.
const MARKER: &str = "<!-- shipm-comment ";
/// The folders a workflow's own files come from.
const WORKFLOW_FOLDERS: [&str; 2] = ["workflows", "actions"];
/// For how long after a change of target GitHub may still start a check from
/// the merge into the old one, in seconds. Up to 29 were seen.
const RETARGET_LAG: i64 = 600;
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
    let mut all = github.pulls_from(&from.owner.login, branch)?;
    all.retain(|p| p.head.branch == *branch && p.head.repo.as_ref().is_some_and(|r| r.id == from.id));
    let pulls: Vec<&Pull> = all.iter().filter(|p| p.state == "open" && p.head.sha == run.head_sha).collect();
    if pulls.is_empty() {
        return nothing(format!("{} is no longer the head of an open pull request", run.head_sha));
    }
    // One branch can have a pull request to each of several branches.
    let only = pulls.len() == 1;
    let comment = |pull: &&Pull| {
        let done = comment_on(&github, &run, pull, &all, workflow, only);
        done.map(|d| format!("pull request {}: {d}", pull.number))
            .with_context(|| format!("pull request {}", pull.number))
    };
    Ok(pulls.iter().map(comment).collect())
}

/// `all` are the pull requests from the same branch, this one and closed ones too.
fn comment_on(github: &GitHub, run: &Run, pull: &Pull, all: &[Pull], workflow: &str, only: bool) -> Result<String> {
    let range = github.compare(&pull.base.sha, &run.head_sha)?;
    let base = range.merge_base;
    if !is_sha(&base) {
        bail!("GitHub named no commit the pull request starts from");
    }
    let c = |f: &String| f.ends_with(".c") || f.ends_with(".h");
    let changes_c = range.files.len() >= COMPARED_FILES || range.files.iter().any(c);
    if changes_workflows(github, &base, &run.head_sha)? {
        return post(github, workflow, pull, Text::result(run, pull, workflow_notice(pull, false), changes_c));
    }
    if run.path != workflow {
        bail!("run {} is of {}, not of {workflow}", run.id, run.path);
    }
    // GitHub ran the check from the merge, not from the head, and the two can
    // differ where the comparison above shows nothing: a merge in the pull
    // request can take back what its base has since.
    let read = github.merge(pull.number, &run.head_sha).and_then(|made| {
        let (merge, onto) = &made;
        Ok(if changes_workflows(github, onto, merge)? {
            None
        } else {
            Some(read_receipt(github, run, pull, all, &made)?)
        })
    });
    let conclusion = run.conclusion.as_deref().unwrap_or("none");
    let (why, cause) = match read {
        Ok(None) => {
            return post(github, workflow, pull, Text::result(run, pull, workflow_notice(pull, true), changes_c));
        }
        Ok(Some(Found::Receipt(receipt))) => {
            let text = Text::result(run, pull, render(&receipt, &run.head_sha), names_anything(&receipt));
            return post(github, workflow, pull, text);
        }
        Ok(Some(Found::Nothing)) if !only && conclusion == "success" => {
            return Ok(format!("nothing to post: run {} was for another pull request of the branch", run.id));
        }
        Ok(Some(Found::Nothing)) => (anyhow!("run {} has no artifact {}", run.id, receipt_name(pull)), Cause::Untold),
        Ok(Some(Found::Refused(cause, why))) => (anyhow!(why), cause),
        Err(why) => (why, Cause::Untold),
    };
    // A run that waits for approval, or that its workflow skips, checks
    // nothing by design: it ends an older result, but starts no comment.
    let start = changes_c && !matches!(conclusion, "action_required" | "skipped");
    let mark = Mark { run: NO_RECEIPT, about: about(pull) };
    let text = no_receipt_notice(github, &run.head_sha, run.id, cause);
    let done = post(github, workflow, pull, Text { run: Some(run), mark, text, start });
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
    let notice = Text::waiting(&pull)?;
    post(github, workflow, &pull, notice)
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

/// What a run left for a pull request.
enum Found {
    Receipt(Box<Receipt>),
    /// No artifact of the right name.
    Nothing,
    /// A receipt not to believe, for a reason the notice names; how that shows.
    Refused(Cause, String),
}

/// Why a run has no result, as far as the notice says it.
#[derive(Clone, Copy)]
enum Cause {
    /// That is only in the log.
    Untold,
    /// It did not compare with the target branch.
    Elsewhere,
    /// It may be of a pull request to a branch with other workflow files.
    OtherFiles,
    /// It may have started before a change of target.
    Retargeted,
}

/// The run's receipt for this pull request. `made` is the merge GitHub has for
/// it now, and the commit that was made on.
fn read_receipt(github: &GitHub, run: &Run, pull: &Pull, all: &[Pull], made: &(String, String)) -> Result<Found> {
    let Some(bytes) = github.artifact(run.id, &receipt_name(pull))? else { return Ok(Found::Nothing) };
    let receipt = receipt::from_untrusted(&bytes)?;
    let (old, new) = (&receipt.base, &receipt.head);
    let known = (new, old) == (&made.0, &made.1);
    if !known && github.parents(new)? != [old.as_str(), run.head_sha.as_str()] {
        bail!("the receipt compares {old} with {new}, which is no merge of {} into it", run.head_sha);
    }
    // What GitHub names as the base is the target branch as it was at the
    // last push or change of target. The merge can be on a later commit of
    // it; one on an earlier, or on another branch, is from before that.
    if *old != pull.base.sha && github.compare(&pull.base.sha, old)?.merge_base != pull.base.sha {
        let base = &pull.base.sha;
        let why = format!("the receipt compares from {old}, which does not have the target branch's {base}");
        return Ok(Found::Refused(Cause::Elsewhere, why));
    }
    // A branch that is ahead of the target has all of it too. Right after a
    // change of target GitHub can still start the check from the merge into
    // such a branch, and what that one brings along would go unnamed.
    if github.compare_with_branch(old, &pull.base.branch)?.merge_base != *old {
        let why = format!("the receipt compares from {old}, which is not on the target branch");
        return Ok(Found::Refused(Cause::Elsewhere, why));
    }
    if let Some((cause, why)) = other_origin(github, run, pull, all, &made.1)? {
        return Ok(Found::Refused(cause, why));
    }
    Ok(Found::Receipt(Box::new(receipt)))
}

/// Why `run` may have started from other workflow files than those of the
/// commit `onto` of the pull request's target branch, if it may.
///
/// GitHub takes the check from the merge into the branch a pull request
/// targets, and does not say for a fork which pull request a run was for. The
/// receipt's name does, but the run chose it. So a second pull request, to a
/// branch whose check lets the pull request's code out, could leave a made-up
/// receipt for this one. A closed one counts: it can have been open when the
/// run started, and an edit of it starts one too.
fn other_origin(github: &GitHub, run: &Run, pull: &Pull, all: &[Pull], onto: &str) -> Result<Option<(Cause, String)>> {
    let created = seconds(&run.created_at)?;
    // Asked for after the list of pull requests, so that no change is missed between the two.
    let numbers: Vec<u64> = all.iter().map(|p| p.number).collect();
    let mut before = BTreeSet::new();
    for change in github.retargets(&numbers)? {
        let at = seconds(&change.at)?;
        if at > created {
            let why = format!("a pull request of the branch had another target when run {} was created", run.id);
            return Ok(Some((Cause::Retargeted, why)));
        }
        if at + RETARGET_LAG >= created {
            before.insert(change.from);
        }
    }
    // Where the target, the other branch and the pull request have the same
    // files, so has each merge of them.
    let other =
        |tip: &str| Ok(changes_workflows(github, onto, tip)? || changes_workflows(github, onto, &run.head_sha)?);
    before.remove(&pull.base.branch);
    for branch in &before {
        if other(&tip_of(branch)).or_else(|e| if not_found(&e) { Ok(true) } else { Err(e) })? {
            let why = format!("run {} may have started from the merge into {branch}, the target until then", run.id);
            return Ok(Some((Cause::Retargeted, why)));
        }
    }
    let mut seen = BTreeSet::from([&pull.base.branch]);
    for p in all.iter().filter(|p| seen.insert(&p.base.branch)) {
        // Of a branch that is gone, the commit GitHub noted is left.
        if other(&tip_of(&p.base.branch)).or_else(|e| if not_found(&e) { other(&p.base.sha) } else { Err(e) })? {
            let why = format!(
                "run {} may be of pull request {}, to {}, where the check runs from other files",
                run.id, p.number, p.base.branch
            );
            return Ok(Some((Cause::OtherFiles, why)));
        }
    }
    Ok(None)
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

    /// That there is no result yet for what the pull request is now.
    fn waiting(pull: &Pull) -> Result<Text<'static>> {
        if !is_sha(&pull.head.sha) {
            bail!("GitHub named no commit of the pull request");
        }
        let mark = Mark { run: WAITING, about: about(pull) };
        Ok(Text { run: None, mark, text: waiting_notice(&pull.head.sha), start: false })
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
///
/// The pull request can also move on between a look at it and a write, and the
/// job that puts up the notice about that may have ended before the write goes
/// over it. So each write is followed by another look, and a job that finds it
/// was late puts the notice there itself.
fn post(github: &GitHub, workflow: &str, pull: &Pull, wanted: Text) -> Result<String> {
    let (mut pull, mut wanted) = (pull.clone(), wanted);
    let mut created: Option<Comment> = None;
    let mut done = None;
    let mut late = String::new();
    for round in 0..TRIES {
        // Every round but the first follows a write.
        let now = github.pull(pull.number)?;
        let moved = now.head.sha != pull.head.sha || now.base.branch != pull.base.branch;
        if round == 0 && (moved || now.state != "open") {
            return Ok(format!("nothing to post: it moved on from {} while this ran", pull.head.sha));
        }
        if moved {
            late = format!("it moved on from {} while this wrote: ", pull.head.sha);
            (wanted, pull, done) = (Text::waiting(&now)?, now, None);
        }
        // No look follows the last round, so it writes nothing that could be
        // out of date: no job copies a comment, and none writes about a run.
        let last = round + 1 == TRIES;
        let mine = &wanted.mark;
        let mut own = github.comments(pull.number)?;
        own.retain(is_own);
        // GitHub may list a comment only some time after it took it.
        if let Some(new) = created.as_ref().filter(|new| own.iter().all(|c| c.id != new.id)) {
            own.push(new.clone());
        }
        own.sort_by_key(|c| c.id);
        let marks: Vec<Mark> = own.iter().map(mark_of).collect();
        let written = done.is_some();
        if let Some(at) = staying(github, workflow, &pull, &wanted, written, &own, &marks)? {
            if at > 0 {
                if last {
                    break;
                }
                github.update_comment(own[0].id, own[at].body.as_deref().unwrap_or_default())?;
                continue;
            }
            remove_extras(github, &own)?;
            return Ok(match marks[at].run {
                WAITING | NO_RECEIPT => {
                    format!("{late}nothing to post: the comment says already that there is no result")
                }
                (id, attempt) => {
                    format!("{late}nothing to post: the comment has the result of run {id}, attempt {attempt}")
                }
            });
        }
        if written && marks.first() == Some(mine) {
            remove_extras(github, &own)?;
            return Ok(done.unwrap_or_default());
        }
        if last && wanted.run.is_some() {
            break;
        }
        let body = format!("{MARKER}run={} attempt={} {} -->\n{}", mine.run.0, mine.run.1, mine.about, wanted.text);
        match own.first() {
            Some(oldest) => {
                let updated = github.update_comment(oldest.id, &body)?;
                if created.as_ref().is_some_and(|c| c.id == updated.id) {
                    created = Some(updated);
                }
                done = Some(format!("{late}comment updated"));
            }
            None if !wanted.start => {
                let why = match wanted.run {
                    Some(_) => "it changes no C function that was checked",
                    None => "it has no comment of shipm's",
                };
                return Ok(format!("{late}nothing to post: {why}"));
            }
            None => {
                created = Some(github.create_comment(pull.number, &body)?);
                done = Some("comment created".to_string());
            }
        }
    }
    bail!("other jobs kept changing the comment")
}

/// Which of shipm's comments must stay instead of what is `wanted`: the
/// newest, and of equal ones the oldest. `written` when `wanted` was written
/// already, so that a comment with its mark is this job's own.
///
/// Another workflow of the project can post a stranger's words under the same
/// name, with a made-up mark. So one that would stay has to be
/// [`is_genuine`]; the others are written over in any case.
fn staying(
    github: &GitHub,
    workflow: &str,
    pull: &Pull,
    wanted: &Text,
    written: bool,
    own: &[Comment],
    marks: &[Mark],
) -> Result<Option<usize>> {
    let mine = &wanted.mark;
    let this = wanted.run.map(|run| (run.id, run.run_attempt));
    let newer = |other: &Mark| this.is_some_and(|this| other.run > this);
    let notice = mine.run <= NO_RECEIPT;
    let stays = |other: &Mark| newer(other) || (notice && other.about == mine.about && other.run >= mine.run);
    let mut may: Vec<usize> =
        (0..own.len()).filter(|k| stays(&marks[*k]) && !(written && marks[*k] == *mine)).collect();
    may.sort_by_key(|k| Reverse(marks[*k].run));
    for at in may {
        if is_genuine(github, workflow, pull, &marks[at], &own[at])? {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Whether a comment is what its mark says. A result has to name a run of the
/// check for this pull request's branch and the commit that run was for; a
/// made-up number would never be passed, so that shipm stayed silent for good.
/// A notice has to be in shipm's fixed words. Not told apart is a comment that
/// names a real run of this commit, which its next result replaces.
fn is_genuine(github: &GitHub, workflow: &str, pull: &Pull, mark: &Mark, comment: &Comment) -> Result<bool> {
    if mark.run <= NO_RECEIPT {
        let words = comment.body.as_deref().and_then(|b| b.split_once('\n')).map_or("", |(_, words)| words).trim_end();
        return Ok(is_notice(github, &pull.head.sha, words));
    }
    let Some(run) = github.run(mark.run.0)? else { return Ok(false) };
    let of_run = (run.head_repository.map(|r| r.id), run.head_branch.as_deref());
    let of_pull = (pull.head.repo.as_ref().map(|r| r.id), Some(pull.head.branch.as_str()));
    let commit = mark.about.strip_prefix("head=").and_then(|a| a.split(' ').next());
    Ok(run.path == workflow
        && mark.run.1 <= run.run_attempt
        && of_run == of_pull
        && commit == Some(run.head_sha.as_str()))
}

/// Whether `words` are one of the notices that there is no result for `head`.
fn is_notice(github: &GitHub, head: &str, words: &str) -> bool {
    let run = || words.split_once("[run ")?.1.split_once(']')?.0.parse().ok();
    let causes = [Cause::Untold, Cause::Elsewhere, Cause::OtherFiles, Cause::Retargeted];
    let ended = |run: u64| causes.iter().any(|c| no_receipt_notice(github, head, run, *c).trim_end() == words);
    waiting_notice(head).trim_end() == words || run().is_some_and(ended)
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
/// for the log. A `cause` gets words of its own where nobody has to have meant
/// it and a maintainer can end it.
fn no_receipt_notice(github: &GitHub, head: &str, run: u64, cause: Cause) -> String {
    let more = match cause {
        Cause::Untold => "",
        Cause::Elsewhere => {
            " That run did not compare with the branch this pull request targets now. This can happen when the target \
             branch was changed just before: GitHub may still start the check from the old one. The next push, or an \
             edit of the pull request's title, starts a new check; running this one again does not help."
        }
        Cause::OtherFiles => {
            " There is, or was, a pull request from the same branch to another target branch, and the files under \
             `.github/workflows` or `.github/actions` are not the same on both target branches and in this pull \
             request. GitHub does not say which of the two a check was for, so a receipt from the other one could \
             pass for this one's. Make those files the same in all three places and then edit this pull request's \
             title, which starts a new check, or open the change again from a branch with a new name."
        }
        Cause::Retargeted => {
            " The target branch of a pull request from this branch was changed after that run was created or shortly \
             before, so the run may have started from the files of another branch. Some minutes after such a change, \
             a push or an edit of this pull request's title starts a check that counts; running this one again does \
             not help."
        }
    };
    format!(
        "**shipm**: no result for commit `{}`. shipm got no receipt it accepts from [run {run}]({}) of the check, so \
         it says nothing about what this change does.{more}\n",
        &head[..12],
        github.run_page(run)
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

/// Whether the receipt names a function or a file at all, those that are not
/// C aside: a change to the documentation alone is worth no comment.
fn names_anything(r: &Receipt) -> bool {
    !(r.functions.is_empty()
        && r.added.is_empty()
        && r.removed.is_empty()
        && r.unchecked_headers.is_empty()
        && r.unchecked_files.iter().all(|f| FileKind::of(f) == FileKind::Other))
}

/// The comment for a receipt, without its marker: the report, which is cut
/// to fit and says so.
fn render(receipt: &Receipt, head: &str) -> String {
    let place = Place {
        most: MOST_CHARS,
        size: |text| text.chars().count(),
        note: note(receipt, head),
        entry_hint: "",
        rest_hint: "The run's artifact holds all of it.",
    };
    markdown_for(receipt, &place)
}
