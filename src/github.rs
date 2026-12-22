//! What `shipm comment` asks of GitHub, each question one `gh api` call. gh
//! holds the token; shipm never reads it. Commits are always named by SHA,
//! so an answer about one cannot change while the comment is being made.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::receipt::MAX_UNTRUSTED;
use crate::tools::run_with_timeout;

/// The most one JSON answer may hold: a page of 100 comments of 65,536
/// characters each, with room for escapes.
const ANSWER_CAP: usize = 64 << 20;
const CALL_TIME: Duration = Duration::from_secs(60);
/// Items on a page, the most GitHub gives.
const PAGE: usize = 100;
/// GitHub takes no more comments on a pull request after 2,500.
const COMMENT_PAGES: usize = 30;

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
    pub fn open_pulls(&self, owner: &str, branch: &str) -> Result<Vec<Pull>> {
        let head = format!("head={owner}:{branch}");
        self.json(&["--method", "GET", &self.at("pulls"), "-f", "state=open", "-f", &head, "-f", "per_page=100"])
    }

    pub fn pull(&self, number: u64) -> Result<Pull> {
        self.json(&[&self.at(&format!("pulls/{number}"))])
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

    /// The folder `sha` names (a tree, or a commit for its top folder); None
    /// when it holds more than GitHub lists.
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

    /// The file `file` in the newest artifact `name` of a run.
    pub fn artifact_file(&self, run: u64, name: &str, file: &str) -> Result<Vec<u8>> {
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
        let Some(artifact) = newest else { bail!("run {run} has no artifact {name}") };
        if artifact.size_in_bytes > MAX_UNTRUSTED as u64 {
            bail!("the artifact {name} is {} bytes, more than {MAX_UNTRUSTED}", artifact.size_in_bytes);
        }
        let zip = self.call(&[&self.at(&format!("actions/artifacts/{}/zip", artifact.id))], MAX_UNTRUSTED)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("artifact.zip");
        fs::write(&path, zip)?;
        // unzip reads a stranger's bytes: it gets no token, and writes no file.
        let mut unzip = Command::new("unzip");
        unzip.env_clear().env("PATH", env::var_os("PATH").unwrap_or_default()).arg("-p").arg(&path).arg(file);
        let done = run_with_timeout(&mut unzip, CALL_TIME, MAX_UNTRUSTED)?;
        if done.truncated {
            bail!("{file} in the artifact {name} is larger than {MAX_UNTRUSTED} bytes");
        }
        if done.timed_out || !done.output.status.success() {
            bail!("no {file} could be read from the artifact {name}: {}", String::from_utf8_lossy(&done.output.stderr));
        }
        Ok(done.output.stdout)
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
            Err(e) if e.to_string().contains("(HTTP 404)") => Ok(()),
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
