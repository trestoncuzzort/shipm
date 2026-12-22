//! What `shipm comment` asks of GitHub, each question one `gh api` call. gh
//! holds the token; shipm never reads it. Commits are named by SHA, so an
//! answer about one cannot change while the comment is being made. What is
//! asked about a branch is whether it has a commit, and what its files are.

use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Error, Result};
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
/// One branch can have a pull request to every other branch, and closed ones.
const PULL_PAGES: usize = 30;
/// How often GitHub is asked for a pull request's merge, which it makes some
/// time after a push. The wait doubles from one second each time.
const MERGE_TRIES: u32 = 5;
/// The changes of a pull request's target branch, by a person or by GitHub
/// when that branch was merged and deleted. Only GraphQL names the branch.
const RETARGETS: &str = "timelineItems(last:100,itemTypes:[BASE_REF_CHANGED_EVENT,\
    AUTOMATIC_BASE_CHANGE_SUCCEEDED_EVENT]){pageInfo{hasPreviousPage}nodes{\
    ...on BaseRefChangedEvent{at:createdAt from:previousRefName}\
    ...on AutomaticBaseChangeSucceededEvent{at:createdAt from:oldBase}}}";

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
    /// None until GitHub has tried to merge it, and in a list.
    pub mergeable: Option<bool>,
    /// That merge, when it worked.
    pub merge_commit_sha: Option<String>,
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
    /// Of the first attempt: a later one starts from the same commit.
    pub created_at: String,
    /// The workflow's file. A name proves nothing: any workflow can take it.
    pub path: String,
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

/// A change of a pull request's target branch.
#[derive(Debug, Clone, Deserialize)]
pub struct Retarget {
    pub at: String,
    /// The branch it targeted before.
    pub from: String,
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

    /// The pull requests whose head is `branch` of a repository of `owner`, closed ones too.
    pub fn pulls_from(&self, owner: &str, branch: &str) -> Result<Vec<Pull>> {
        let head = format!("head={owner}:{branch}");
        let mut all = Vec::new();
        for page in 1..=PULL_PAGES {
            let (size, page) = (format!("per_page={PAGE}"), format!("page={page}"));
            let args = ["-f", "state=all", "-f", &head, "-f", &size, "-f", &page];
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

    /// Every change of target of the pull requests `numbers`.
    pub fn retargets(&self, numbers: &[u64]) -> Result<Vec<Retarget>> {
        #[derive(Deserialize)]
        struct Answer {
            data: Data,
        }
        #[derive(Deserialize)]
        struct Data {
            repository: BTreeMap<String, Timeline>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Timeline {
            timeline_items: Items,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Items {
            page_info: PageInfo,
            nodes: Vec<Retarget>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PageInfo {
            has_previous_page: bool,
        }
        let (owner, name) = self.repo.split_once('/').unwrap_or_default();
        let (owner, name) = (format!("owner={owner}"), format!("name={name}"));
        let mut all = Vec::new();
        for some in numbers.chunks(PAGE) {
            let each: String = some.iter().map(|n| format!("p{n}:pullRequest(number:{n}){{{RETARGETS}}}")).collect();
            let query =
                format!("query=query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{each}}}}}");
            let answer: Answer = self.json(&["graphql", "-f", &owner, "-f", &name, "-f", &query])?;
            let mut found = answer.data.repository;
            for n in some {
                let items = found.remove(&format!("p{n}")).map(|t| t.timeline_items);
                let items = items.with_context(|| format!("GitHub said nothing about pull request {n}"))?;
                if items.page_info.has_previous_page {
                    bail!("the target branch of pull request {n} was changed more than {PAGE} times");
                }
                all.extend(items.nodes);
            }
        }
        Ok(all)
    }

    /// The commit that merges `head`, a pull request's, into its base, and
    /// the base's commit it was made on. GitHub makes it to test the merge,
    /// and starts the pull request's workflows from its files.
    pub fn merge(&self, number: u64, head: &str) -> Result<(String, String)> {
        for n in 0..MERGE_TRIES {
            if n > 0 {
                thread::sleep(Duration::from_secs(1 << (n - 1)));
            }
            let pull = self.pull(number)?;
            if pull.mergeable == Some(false) {
                bail!("it cannot be merged as it is, so the workflow its check ran from is not known");
            }
            let (Some(true), Some(merge)) = (pull.mergeable, pull.merge_commit_sha) else { continue };
            // One of an earlier push can still be named.
            if let [base, merged] = &self.parents(&merge)?[..] {
                if merged == head {
                    return Ok((merge, base.clone()));
                }
            }
        }
        bail!("GitHub did not say what merging it gives, so the workflow its check ran from is not known")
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

/// A time as GitHub writes it, `2026-12-01T03:06:27Z`, in seconds from a fixed one.
pub fn seconds(time: &str) -> Result<i64> {
    let read = || {
        let part = |from: usize, to: usize| time.get(from..to)?.parse::<i64>().ok();
        // Years that start in March have their leap day at the end.
        let (year, month) = match (part(0, 4)?, part(5, 7)?) {
            (year, month @ 1..=2) => (year - 1, month + 9),
            (year, month) => (year, month - 3),
        };
        let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + part(8, 10)?;
        let of_day = part(11, 13)? * 3600 + part(14, 16)? * 60 + part(17, 19)?;
        (time.get(19..) == Some("Z")).then_some(days * 86400 + of_day)
    };
    read().with_context(|| format!("{time:?} is not a time as GitHub writes it"))
}

/// A branch's name as part of an address: it can hold a `#` or a `%`.
fn in_path(branch: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./".contains(&b);
    branch.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Whether gh failed because GitHub has no such thing.
pub fn not_found(e: &Error) -> bool {
    e.to_string().contains("(HTTP 404)")
}
