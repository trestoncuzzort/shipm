//! What `shipm comment` asks of GitHub, each question one `gh api` call. gh
//! holds the token; shipm never reads it. Commits are named by SHA, so an
//! answer about one cannot change while the comment is being made. What is
//! asked about a branch is whether it has a commit, and what its files are.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Error, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::receipt::{is_sha, MAX_UNTRUSTED};
use crate::tools::run_with_timeout;

/// The most one JSON answer may hold: a page of 100 comments of 65,536
/// characters each, with room for escapes.
const ANSWER_CAP: usize = 64 << 20;
const CALL_TIME: Duration = Duration::from_secs(60);
/// Items on a page, the most GitHub gives.
const PAGE: usize = 100;
/// GitHub takes no more comments on a pull request after 2,500.
const COMMENT_PAGES: usize = 30;
/// One branch can have a pull request to every other branch.
const PULL_PAGES: usize = 30;

pub struct GitHub {
    /// `owner/name`.
    repo: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Pull {
    pub number: u64,
    pub state: String,
    pub head: Side,
    pub base: Side,
}

/// One end of a pull request.
#[derive(Debug, Clone, Deserialize)]
pub struct Side {
    pub sha: String,
    #[serde(rename = "ref")]
    pub branch: String,
    /// None when the fork was deleted.
    pub repo: Option<RepoId>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RepoId {
    pub id: u64,
}

/// A run of a workflow. GitHub wrote it, but the branch's name is the pull
/// request author's choice.
#[derive(Debug, Clone, Deserialize)]
pub struct Run {
    pub id: u64,
    pub run_attempt: u64,
    /// The workflow's file. A name proves nothing: any workflow can take it.
    pub path: String,
    /// The workflows it called.
    referenced_workflows: Option<Vec<Called>>,
    pub event: String,
    pub conclusion: Option<String>,
    pub head_sha: String,
    pub head_branch: Option<String>,
    pub head_repository: Option<HeadRepository>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HeadRepository {
    pub id: u64,
    pub owner: Owner,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Owner {
    pub login: String,
}

/// A workflow that a run called. GitHub writes this from the workflow files
/// the run started from; no code in the run can change it.
#[derive(Debug, Clone, Deserialize)]
struct Called {
    /// `owner/name/.github/workflows/file.yml@` and what the call names: for
    /// `./.github/workflows/file.yml`, which names nothing, the commit.
    path: String,
    sha: String,
    /// None when the call names a commit.
    #[serde(rename = "ref")]
    from: Option<String>,
}

/// The pull request a run was for, and the merge of it the run started from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Origin {
    pub number: u64,
    pub merge: String,
}

/// What lies between a pull request's base and its head.
pub struct Comparison {
    pub merge_base: String,
    /// The changed files, at most the first 300.
    pub files: Vec<String>,
}

/// A folder of a commit: each name with its object's type and SHA.
pub type Folder = BTreeMap<String, (String, String)>;

#[derive(Debug, Clone, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub user: Option<User>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub login: String,
    #[serde(rename = "type")]
    pub kind: String,
}

impl GitHub {
    pub fn new(repo: &str) -> Result<GitHub> {
        let part = |p: &str| {
            !matches!(p, "" | "." | "..") && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        match repo.split_once('/') {
            Some((owner, name)) if part(owner) && part(name) => Ok(GitHub { repo: repo.to_string() }),
            _ => bail!("{repo:?} is not a repository's owner/name"),
        }
    }

    /// The open pull requests whose head is `branch` of a repository of `owner`.
    pub fn pulls_from(&self, owner: &str, branch: &str) -> Result<Vec<Pull>> {
        let head = format!("head={owner}:{branch}");
        let mut all = Vec::new();
        for page in 1..=PULL_PAGES {
            let (size, page) = (format!("per_page={PAGE}"), format!("page={page}"));
            let args = ["-f", "state=open", "-f", &head, "-f", &size, "-f", &page];
            let mut some: Vec<Pull> = self.json(&[&["--method", "GET", &self.at("pulls")], &args[..]].concat())?;
            let last = some.len() < PAGE;
            all.append(&mut some);
            if last {
                return Ok(all);
            }
        }
        bail!("the branch has more than {} pull requests", PULL_PAGES * PAGE)
    }

    pub fn pull(&self, number: u64) -> Result<Pull> {
        self.json(&[&self.at(&format!("pulls/{number}"))])
    }

    /// The commits a commit was made on, in order.
    pub fn parents(&self, commit: &str) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Answer {
            parents: Vec<Parent>,
        }
        #[derive(Deserialize)]
        struct Parent {
            sha: String,
        }
        let answer: Answer = self.json(&[&self.at(&format!("git/commits/{commit}"))])?;
        Ok(answer.parents.into_iter().map(|p| p.sha).collect())
    }

    /// A run of a workflow; None when there is none with this id.
    pub fn run(&self, id: u64) -> Result<Option<Run>> {
        match self.json(&[&self.at(&format!("actions/runs/{id}"))]) {
            Err(e) if not_found(&e) => Ok(None),
            run => run.map(Some),
        }
    }

    /// Which pull request the run `id` was for, and the merge it started
    /// from; None when it names none, or more than one.
    ///
    /// A run from a fork does not say so itself. But a workflow it calls by
    /// `./.github/workflows/` is of the commit the run started from, and for
    /// that one GitHub names both. It is asked for by the run's number: in an
    /// event the list is optional.
    pub fn origin(&self, id: u64) -> Result<Option<Origin>> {
        let called = self.run(id)?.and_then(|run| run.referenced_workflows).unwrap_or_default();
        let mut origins: BTreeSet<Origin> = called.iter().filter_map(|c| self.origin_of(c)).collect();
        Ok(origins.pop_first().filter(|_| origins.is_empty()))
    }

    /// What a call says of the run's origin, if it is one of the same commit.
    /// One to a named branch, or to another repository, says nothing of it.
    fn origin_of(&self, called: &Called) -> Option<Origin> {
        let number = called.from.as_deref()?.strip_prefix("refs/pull/")?.strip_suffix("/merge")?.parse().ok()?;
        let own = called.path.strip_prefix(&self.repo)?.strip_prefix("/.github/workflows/")?;
        let same = own.rsplit_once('@')?.1 == called.sha && is_sha(&called.sha);
        same.then(|| Origin { number, merge: called.sha.clone() })
    }

    /// The commit `sha` and the newest one of the repository's own `branch`.
    pub fn compare_with_branch(&self, sha: &str, branch: &str) -> Result<Comparison> {
        self.compare(sha, &tip_of(branch))
    }

    pub fn compare(&self, base: &str, head: &str) -> Result<Comparison> {
        #[derive(Deserialize)]
        struct Answer {
            merge_base_commit: Commit,
            files: Option<Vec<File>>,
        }
        #[derive(Deserialize)]
        struct Commit {
            sha: String,
        }
        #[derive(Deserialize)]
        struct File {
            filename: String,
        }
        let answer: Answer = self.json(&[&self.at(&format!("compare/{base}...{head}?per_page=1"))])?;
        let files = answer.files.unwrap_or_default().into_iter().map(|f| f.filename).collect();
        Ok(Comparison { merge_base: answer.merge_base_commit.sha, files })
    }

    /// The folder `sha` names (a tree, or a commit or [`tip_of`] a branch for
    /// its top folder); None when it holds more than GitHub lists.
    pub fn folder(&self, sha: &str) -> Result<Option<Folder>> {
        #[derive(Deserialize)]
        struct Answer {
            tree: Vec<Entry>,
            truncated: bool,
        }
        #[derive(Deserialize)]
        struct Entry {
            path: String,
            #[serde(rename = "type")]
            kind: String,
            sha: String,
        }
        let answer: Answer = self.json(&[&self.at(&format!("git/trees/{sha}"))])?;
        Ok((!answer.truncated).then(|| answer.tree.into_iter().map(|e| (e.path, (e.kind, e.sha))).collect()))
    }

    /// The newest artifact `name` of a run, if it has one: one file, uploaded
    /// as it is, so that no program has to unpack a stranger's archive beside
    /// the token. The address ends in `zip` for such a file too.
    pub fn artifact(&self, run: u64, name: &str) -> Result<Option<Vec<u8>>> {
        #[derive(Deserialize)]
        struct Answer {
            artifacts: Vec<Artifact>,
        }
        #[derive(Deserialize)]
        struct Artifact {
            id: u64,
            name: String,
            size_in_bytes: u64,
            expired: bool,
        }
        let list = self.at(&format!("actions/runs/{run}/artifacts?name={name}&per_page=100"));
        let answer: Answer = self.json(&[&list])?;
        // A run started again keeps the artifacts of its earlier attempts.
        let newest = answer.artifacts.into_iter().filter(|a| a.name == name && !a.expired).max_by_key(|a| a.id);
        let Some(artifact) = newest else { return Ok(None) };
        if artifact.size_in_bytes > MAX_UNTRUSTED as u64 {
            bail!("the artifact {name} is {} bytes, more than {MAX_UNTRUSTED}", artifact.size_in_bytes);
        }
        self.call(&[&self.at(&format!("actions/artifacts/{}/zip", artifact.id))], MAX_UNTRUSTED).map(Some)
    }

    /// Every comment on a pull request, oldest first.
    pub fn comments(&self, number: u64) -> Result<Vec<Comment>> {
        let mut all = Vec::new();
        for page in 1..=COMMENT_PAGES {
            let path = self.at(&format!("issues/{number}/comments?per_page={PAGE}&page={page}"));
            let mut some: Vec<Comment> = self.json(&[&path])?;
            let last = some.len() < PAGE;
            all.append(&mut some);
            if last {
                return Ok(all);
            }
        }
        bail!("pull request {number} has more than {} comments", COMMENT_PAGES * PAGE)
    }

    /// Adds a comment to a pull request, and gives it back as GitHub stored it.
    pub fn create_comment(&self, number: u64, body: &str) -> Result<Comment> {
        self.send("POST", &self.at(&format!("issues/{number}/comments")), body)
    }

    pub fn update_comment(&self, id: u64, body: &str) -> Result<Comment> {
        self.send("PATCH", &self.at(&format!("issues/comments/{id}")), body)
    }

    /// Deletes a comment; one that is gone already is no error.
    pub fn delete_comment(&self, id: u64) -> Result<()> {
        match self.call(&["--method", "DELETE", &self.at(&format!("issues/comments/{id}"))], ANSWER_CAP) {
            Err(e) if not_found(&e) => Ok(()),
            done => done.map(drop),
        }
    }

    /// Where a person finds a run's log.
    pub fn run_page(&self, run: u64) -> String {
        format!("https://github.com/{}/actions/runs/{run}", self.repo)
    }

    /// The body goes through a file: it can be longer than an argument.
    fn send(&self, method: &str, path: &str, body: &str) -> Result<Comment> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("comment.json");
        fs::write(&file, serde_json::json!({ "body": body }).to_string())?;
        let file = file.to_str().context("the temporary folder's path is not UTF-8")?;
        self.json(&["--method", method, path, "--input", file])
    }

    fn at(&self, path: &str) -> String {
        format!("repos/{}/{path}", self.repo)
    }

    fn json<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T> {
        let answer = self.call(args, ANSWER_CAP)?;
        serde_json::from_slice(&answer).with_context(|| format!("reading the answer to gh api {}", args.join(" ")))
    }

    fn call(&self, args: &[&str], cap: usize) -> Result<Vec<u8>> {
        let shown = args.join(" ");
        let mut gh = Command::new("gh");
        gh.arg("api").args(args).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
        let done = run_with_timeout(&mut gh, CALL_TIME, cap).context("shipm comment needs GitHub's gh on PATH")?;
        if done.timed_out {
            bail!("gh api {shown}: no answer after {} s", CALL_TIME.as_secs());
        }
        if !done.output.status.success() {
            bail!("gh api {shown}: {}", String::from_utf8_lossy(&done.output.stderr).trim());
        }
        if done.output.stdout.len() > cap || done.truncated {
            bail!("gh api {shown}: the answer is larger than {cap} bytes");
        }
        Ok(done.output.stdout)
    }
}

/// The newest commit of the repository's own `branch`, as part of an address.
/// In full, so that no tag of the same name is meant.
pub fn tip_of(branch: &str) -> String {
    format!("refs/heads/{}", in_path(branch))
}

/// A branch's name as part of an address: it can hold a `#` or a `%`.
fn in_path(branch: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./".contains(&b);
    branch.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Whether gh failed because GitHub has no such thing.
fn not_found(e: &Error) -> bool {
    e.to_string().contains("(HTTP 404)")
}
