//! `shipm comment`: the half of the GitHub Action that can write.
//!
//! It runs in a workflow of its own once a check has finished, and never
//! checks out, builds or runs anything from the pull request. The check had
//! a stranger's code on its machine, so its receipt is only data here: it
//! must compare a commit of the branch the pull request targets with a merge
//! of the pull request's current commit into it, and be from a run that
//! started from this very merge, with the workflows the target branch has now.
//! Which pull request and which merge a run was for is what GitHub says, not
//! the run: it does when the check's workflow calls a second one of its own
//! repository. A run it says nothing about has no result.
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
use sha2::{Digest, Sha256};

use crate::github::{tip_of, Comment, Folder, GitHub, Origin, Pull, Run};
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
    let origin = github.origin(run.id)?;
    let mut pulls = match &origin {
        Some(origin) => vec![github.pull(origin.number)?],
        // Such a run has no result. Its commit and branch say where to write that.
        None => github.pulls_from(&from.owner.login, branch)?,
    };
    pulls.retain(|p| {
        let of_run = p.head.branch == *branch && p.head.repo.as_ref().is_some_and(|r| r.id == from.id);
        of_run && p.state == "open" && p.head.sha == run.head_sha
    });
    if pulls.is_empty() {
        return nothing(format!("{} is no longer the head of an open pull request", run.head_sha));
    }
    let comment = |pull: &Pull| {
        let done = comment_on(&github, &run, pull, origin.as_ref(), workflow);
        done.map(|d| format!("pull request {}: {d}", pull.number))
            .with_context(|| format!("pull request {}", pull.number))
    };
    Ok(pulls.iter().map(comment).collect())
}

/// `origin` is what GitHub says the run was for: this pull request, or nothing.
fn comment_on(github: &GitHub, run: &Run, pull: &Pull, origin: Option<&Origin>, workflow: &str) -> Result<String> {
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
    let (why, cause) = match read_receipt(github, run, pull, origin) {
        Ok(Found::Receipt(receipt)) => {
            let text = Text::result(run, pull, render(&receipt, &run.head_sha), names_anything(&receipt));
            return post(github, workflow, pull, text);
        }
        Ok(Found::OwnWorkflows) => {
            return post(github, workflow, pull, Text::result(run, pull, workflow_notice(pull, true), changes_c));
        }
        Ok(Found::Refused(cause, why)) => (anyhow!(why), cause),
        Err(why) => (why, Cause::Untold),
    };
    // A run that waits for approval, or that its workflow skips, checks
    // nothing by design: it ends an older result, but starts no comment.
    let conclusion = run.conclusion.as_deref().unwrap_or("none");
    let start = changes_c && !matches!(conclusion, "action_required" | "skipped");
    let mark = Mark { run: NO_RECEIPT, about: about(pull) };
    let text = no_receipt_notice(github, &run.head_sha, run.id, cause);
    let takes_back = matches!(cause, Cause::OldFiles);
    let done = post(github, workflow, pull, Text { run: Some(run), mark, text, start, takes_back });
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

/// The artifact `action/fetch.sh` has the receipt uploaded as. Its name says
/// which target branch the pull request had then.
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
    /// Merging the pull request changes the workflows, and the run is of the changed ones.
    OwnWorkflows,
    /// No receipt, or one not to believe: what the notice says of it, and the log.
    Refused(Cause, String),
}

/// Why a run has no result, as far as the notice says it.
#[derive(Clone, Copy)]
enum Cause {
    /// That is only in the log.
    Untold,
    /// GitHub does not say which pull request it was for.
    Unnamed,
    /// It did not compare with the target branch.
    Elsewhere,
    /// The target branch has other workflow files since.
    OldFiles,
}

/// The run's receipt for this pull request.
///
/// Code that gets out of the sandbox can write any receipt, under any name.
/// So first, from GitHub alone: the run was for this pull request, and it
/// started from a merge into the target branch, with the workflows that
/// branch has now. A check can be started weeks later from the files of its
/// first day, by an approval or by running it again, and those may have a
/// hole that is closed since.
fn read_receipt(github: &GitHub, run: &Run, pull: &Pull, origin: Option<&Origin>) -> Result<Found> {
    let refused = |cause, why| Ok(Found::Refused(cause, why));
    let Some(Origin { merge, .. }) = origin else {
        return refused(Cause::Unnamed, format!("GitHub does not say which pull request run {} was for", run.id));
    };
    let parents = github.parents(merge)?;
    let [onto, head] = &parents[..] else { bail!("run {} started from {merge}, which is no merge", run.id) };
    if *head != run.head_sha {
        bail!("run {} started from {merge}, which is no merge of {}", run.id, run.head_sha);
    }
    // What GitHub names as the base is the target branch as it was at the
    // last push or change of target. The merge can be on a later commit of
    // it; one on an earlier, or on another branch, is from before that.
    let base = &pull.base.sha;
    if onto != base && github.compare(base, onto)?.merge_base != *base {
        let why = format!("run {} compared from {onto}, which does not have the target branch's {base}", run.id);
        return refused(Cause::Elsewhere, why);
    }
    // A branch that is ahead of the target has all of it too. Right after a
    // change of target GitHub can still start the check from the merge into
    // such a branch, and what that one brings along would go unnamed.
    if github.compare_with_branch(onto, &pull.base.branch)?.merge_base != *onto {
        let why = format!("run {} compared from {onto}, which is not on the target branch", run.id);
        return refused(Cause::Elsewhere, why);
    }
    // The merge, not the pull request's commit, is what GitHub ran the check
    // from. The two can differ where the pull request's own range shows
    // nothing: a merge in it can take back what its base has since.
    if changes_workflows(github, &tip_of(&pull.base.branch), merge)? {
        if changes_workflows(github, onto, merge)? {
            return Ok(Found::OwnWorkflows);
        }
        let why = format!("run {} started from {merge}, and the target branch has other workflows since", run.id);
        return refused(Cause::OldFiles, why);
    }
    let name = receipt_name(pull);
    let Some(bytes) = github.artifact(run.id, &name)? else {
        return refused(Cause::Untold, format!("run {} has no artifact {name}", run.id));
    };
    let receipt = receipt::from_untrusted(&bytes)?;
    if (&receipt.base, &receipt.head) != (onto, merge) {
        let (old, new) = (&receipt.base, &receipt.head);
        bail!("the receipt compares {old} with {new}, but run {} started from {merge}, a merge into {onto}", run.id);
    }
    Ok(Found::Receipt(Box::new(receipt)))
}

/// What a job wants shipm's comment to say.
struct Text<'a> {
    /// The run the job is for; None when the pull request changed and the job only looks.
    run: Option<&'a Run>,
    mark: Mark,
    text: String,
    /// Whether it is worth a first comment.
    start: bool,
    /// Whether this notice replaces a result of the run it is about, or of an earlier one.
    takes_back: bool,
}

impl Text<'_> {
    fn result<'a>(run: &'a Run, pull: &Pull, text: String, start: bool) -> Text<'a> {
        let mark = Mark { run: (run.id, run.run_attempt), about: about(pull) };
        Text { run: Some(run), mark, text, start, takes_back: false }
    }

    /// That there is no result yet for what the pull request is now.
    fn waiting(pull: &Pull) -> Result<Text<'static>> {
        if !is_sha(&pull.head.sha) {
            bail!("GitHub named no commit of the pull request");
        }
        let mark = Mark { run: WAITING, about: about(pull) };
        Ok(Text { run: None, mark, text: waiting_notice(&pull.head.sha), start: false, takes_back: false })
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
/// and any result replaces a notice: the result is still true, and a run
/// that ends without one can be of the pull request author's making. Only a
/// run refused for its old workflow files takes back a result, its own or an
/// earlier run's: that one has no better files behind it, and those may have
/// let its receipt be made up.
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
    let taken_back = |other: &Mark| wanted.takes_back && other.run > NO_RECEIPT;
    let stays = |other: &Mark| {
        newer(other) || (notice && other.about == mine.about && other.run >= mine.run && !taken_back(other))
    };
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
    let causes = [Cause::Untold, Cause::Unnamed, Cause::Elsewhere, Cause::OldFiles];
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
        Cause::Unnamed => {
            " GitHub does not say which pull request that run was for, so its receipt could be about another one. \
             GitHub does say it when the check's workflow on the target branch calls its job from a second workflow \
             file of the same repository, with `uses: ./.github/workflows/shipm-check.yml`. A maintainer can add \
             that file, as shipm's README shows. After that, a push to this pull request starts a check that counts; \
             running this one again does not help."
        }
        Cause::OldFiles => {
            " The files under `.github/workflows` or `.github/actions` changed on the target branch after the commit \
             that run started from, and only a check that runs from the files as they are now counts. A push to this \
             pull request starts one, and so does GitHub's button to update its branch. Running this one again does \
             not help, and an edit of the title may not: GitHub can start both from the old files."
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
