//! The evaluation's case files: what a case says, the rules it is checked by
//! before anything is cloned or run, and which cases one shard takes.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::Outcome;

/// What a case is known to do to its function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    /// A fix: some input gets a different result.
    Changed,
    /// A fix that removes a crash: some input crashes the old version (or
    /// makes it undefined) and not the new one. Others may only get a
    /// different result.
    ChangedOldCrashes,
    /// A pair labelled different (`expect = "changed"` in a pair case): some
    /// input tells the versions apart. The label does not say whether one of
    /// them crashes there.
    Differs,
    /// Every input gets the same result from both versions.
    Same,
}

impl Expect {
    /// Whether shipm's outcome is the one the case is known to have.
    ///
    /// - A fix: `changed`, whether or not the old version crashes on the
    ///   input shipm shows. A fix can have inputs of both kinds, and which
    ///   one is shown is the solver's choice. Whether a removed crash was
    ///   shown is counted apart (`CaseResult::old_crashed`).
    /// - A pair labelled different: `changed` or `new_crash`, both replayed
    ///   differences. Not `conditional`, which holds only if outside code can
    ///   answer as a stand-in did.
    /// - A case expected to stay the same: `same`, or `both_misbehave`, which
    ///   reports no difference.
    pub fn matches(self, outcome: &Outcome) -> bool {
        matches!(
            (self, outcome),
            (Expect::Changed | Expect::ChangedOldCrashes, Outcome::Changed { .. })
                | (Expect::Differs, Outcome::Changed { .. } | Outcome::NewCrash { .. })
                | (Expect::Same, Outcome::Same { .. } | Outcome::BothMisbehave { .. })
        )
    }

    /// Whether shipm reported a difference the case is known not to have: a
    /// finding where `same` is expected. `unknown` is not one.
    pub fn false_alarm(self, outcome: &Outcome) -> bool {
        self == Expect::Same
            && matches!(outcome, Outcome::Changed { .. } | Outcome::NewCrash { .. } | Outcome::Conditional { .. })
    }

    pub fn word(self) -> &'static str {
        match self {
            Expect::Changed => "changed",
            Expect::ChangedOldCrashes => "changed (old crashes)",
            Expect::Differs => "changed or new_crash",
            Expect::Same => "same",
        }
    }
}

/// One case: a commit in a project, or two versions of a file.
#[derive(Debug, Clone)]
pub enum Case {
    Commit(CommitCase),
    Pair(PairCase),
}

/// A commit someone else's project merged: where to get it, how to configure
/// its build, and what it is known to change.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitCase {
    /// The repository, as an https URL.
    pub repo: String,
    /// The merged pull request, or the commit itself when it came through
    /// none: for people reading the results. A case names exactly one.
    pub pull_request: Option<String>,
    pub commit: Option<String>,
    /// The commit the change was merged onto, and the change (full SHAs).
    pub base: String,
    pub head: String,
    /// The file and the function to compare.
    pub file: String,
    pub function: String,
    /// Shell commands, run in a checkout of `base`, that write
    /// `compile_commands`.
    pub build: Vec<String>,
    /// Where `build` writes the compilation database, from the checkout.
    #[serde(default = "default_compile_commands")]
    pub compile_commands: String,
    /// Ubuntu packages `build` needs.
    #[serde(default)]
    pub apt: Vec<String>,
    pub expect: Expect,
}

/// Two versions of one file, `old.c` and `new.c` beside `case.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairCase {
    pub function: String,
    pub expect: Expect,
    /// Where the pair came from.
    pub source: String,
    #[serde(default = "default_cflags")]
    pub cflags: String,
    /// The folder that holds `old.c` and `new.c`.
    #[serde(skip)]
    pub folder: PathBuf,
}

fn default_compile_commands() -> String {
    "build/compile_commands.json".to_string()
}

fn default_cflags() -> String {
    "-std=c11".to_string()
}

/// Where a pair's file is committed in the repository made from it.
pub const PAIR_FILE: &str = "src/case.c";

impl CommitCase {
    /// Reads a case and checks what the runner hands to git, apt and the
    /// results: `repo` is one project on GitHub
    /// (`https://github.com/<owner>/<name>`), `pull_request` or `commit` is
    /// one of that project's, `base` and `head` are full SHAs, and `apt`
    /// holds package names, so no field can name another host, a local path
    /// or an option.
    pub fn parse(text: &str) -> Result<CommitCase> {
        let case: CommitCase = toml::from_str(text)?;
        let part = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        let project = case.repo.strip_prefix("https://github.com/").and_then(|rest| rest.split_once('/'));
        if !project.is_some_and(|(owner, name)| part(owner) && part(name)) {
            bail!("repo must be https://github.com/<owner>/<name>, not {}", case.repo);
        }
        for (field, sha) in [("base", &case.base), ("head", &case.head)] {
            if !is_full_sha(sha) {
                bail!("{field} must be a full commit SHA, not {sha}");
            }
        }
        match (&case.pull_request, &case.commit) {
            (Some(link), None) => {
                let number = link.strip_prefix(&format!("{}/pull/", case.repo));
                if !number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
                    bail!("pull_request must be a pull request of {}, not {link}", case.repo);
                }
            }
            (None, Some(link)) => {
                if *link != format!("{}/commit/{}", case.repo, case.head) {
                    bail!("commit must be {}/commit/<head>, not {link}", case.repo);
                }
            }
            _ => bail!("a case names a pull_request or a commit, and not both"),
        }
        for package in &case.apt {
            // Debian's rule for a package name, which starts with no `-`.
            let first = package.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
            let rest = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '-' | '.');
            if !first || package.ends_with(['+', '-']) || !package.chars().all(rest) {
                bail!("apt must hold Ubuntu package names, not {package}");
            }
        }
        check_function(&case.function)?;
        for (field, path) in [("file", &case.file), ("compile_commands", &case.compile_commands)] {
            let inside = Path::new(path).components().all(|c| matches!(c, Component::Normal(_)));
            if path.is_empty() || !inside || path.contains(['`', '|']) || path.contains(char::is_control) {
                bail!("{field} must be a path inside the repository, not {path}");
            }
        }
        if case.expect == Expect::Differs {
            bail!("expect must be changed, changed_old_crashes or same");
        }
        Ok(case)
    }
}

impl PairCase {
    /// Reads a pair's `case.toml`. Its flags are plain words: no quoting, and
    /// no `@file`, which would be read outside the sandbox.
    pub fn parse(text: &str) -> Result<PairCase> {
        let mut case: PairCase = toml::from_str(text)?;
        check_function(&case.function)?;
        case.expect = match case.expect {
            Expect::Changed => Expect::Differs,
            Expect::Same => Expect::Same,
            _ => bail!("a pair's expect must be changed or same"),
        };
        if !is_plain_url(&case.source) {
            bail!("source must be an https URL, not {}", case.source);
        }
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | '+' | '.' | ',' | '/' | ' ');
        if !case.cflags.chars().all(plain) {
            bail!("cflags must be plain compiler flags, not {}", case.cflags);
        }
        Ok(case)
    }
}

fn check_function(name: &str) -> Result<()> {
    let first = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    if !first || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("function must be the name of a C function, not {name}");
    }
    Ok(())
}

pub fn is_full_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit())
}

/// An https URL that can stand in a Markdown link and a table as it is.
pub fn is_plain_url(url: &str) -> bool {
    let plain = |c: char| c.is_ascii_graphic() && !matches!(c, '(' | ')' | '<' | '>' | '|' | '`' | '"' | '\\');
    url.strip_prefix("https://").is_some_and(|rest| !rest.is_empty() && rest.chars().all(plain))
}

impl Case {
    pub fn function(&self) -> &str {
        match self {
            Case::Commit(c) => &c.function,
            Case::Pair(p) => &p.function,
        }
    }

    /// The function's file, in the repository `shipm check` runs on.
    pub fn file(&self) -> &str {
        match self {
            Case::Commit(c) => &c.file,
            Case::Pair(_) => PAIR_FILE,
        }
    }

    pub fn expect(&self) -> Expect {
        match self {
            Case::Commit(c) => c.expect,
            Case::Pair(p) => p.expect,
        }
    }

    /// The page a reader opens to see where the case came from.
    pub fn link(&self) -> &str {
        match self {
            Case::Commit(c) => c.pull_request.as_deref().or(c.commit.as_deref()).unwrap_or(&c.repo),
            Case::Pair(p) => &p.source,
        }
    }

    fn apt(&self) -> &[String] {
        match self {
            Case::Commit(c) => &c.apt,
            Case::Pair(_) => &[],
        }
    }
}

/// A case with its place among the cases.
#[derive(Debug, Clone)]
pub struct NamedCase {
    pub set: String,
    pub name: String,
    pub case: Case,
    /// SHA-256 of the case's files.
    digest: [u8; 32],
}

impl NamedCase {
    /// `<set>/<name>`: also the folder its receipt and report go to.
    pub fn id(&self) -> String {
        format!("{}/{}", self.set, self.name)
    }
}

/// Lowercase letters, digits and `-`: what a set or a case may be called.
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Reads and checks every case under `dir`, sorted by set, then name. `dir`
/// holds one folder per set; or it is a set itself, when it holds cases.
/// With `only`, just the sets it names.
pub fn load_cases(dir: &Path, only: &[String]) -> Result<Vec<NamedCase>> {
    let mut sets: Vec<(String, PathBuf)> = Vec::new();
    let entries = sorted_entries(dir)?;
    if entries.iter().any(|p| is_case(p)) {
        let name = fs::canonicalize(dir)?.file_name().unwrap_or_default().to_string_lossy().into_owned();
        sets.push((if is_name(&name) { name } else { "cases".to_string() }, dir.to_path_buf()));
    } else {
        for path in entries.into_iter().filter(|p| p.is_dir()) {
            sets.push((checked_name(&path)?, path));
        }
    }
    if let Some(missing) = only.iter().find(|name| !sets.iter().any(|(set, _)| set == *name)) {
        bail!("no set {missing} in {}", dir.display());
    }
    sets.retain(|(set, _)| only.is_empty() || only.contains(set));

    let mut cases = Vec::new();
    for (set, folder) in &sets {
        let before = cases.len();
        for path in sorted_entries(folder)? {
            if let Some((name, case, digest)) =
                load_case(&path).with_context(|| format!("reading the case {}", path.display()))?
            {
                cases.push(NamedCase { set: set.clone(), name, case, digest });
            }
        }
        if cases.len() == before {
            bail!("no cases in {}", folder.display());
        }
    }
    if cases.is_empty() {
        bail!("no cases in {}", dir.display());
    }
    cases.sort_by(|a, b| (&a.set, &a.name).cmp(&(&b.set, &b.name)));
    if let Some(twice) = cases.windows(2).find(|w| w[0].id() == w[1].id()) {
        bail!("two cases are called {}", twice[0].id());
    }
    Ok(cases)
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(dir)
        .and_then(|entries| entries.map(|e| e.map(|e| e.path())).collect::<std::io::Result<Vec<_>>>())
        .with_context(|| format!("reading {}", dir.display()))?;
    paths.sort();
    Ok(paths)
}

fn is_case(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "toml") || path.join("case.toml").is_file()
}

fn checked_name(path: &Path) -> Result<String> {
    let name = if path.is_dir() { path.file_name() } else { path.file_stem() };
    let name = name.unwrap_or_default().to_string_lossy().into_owned();
    if !is_name(&name) {
        bail!("{}: a name is lowercase letters, digits and -", path.display());
    }
    Ok(name)
}

/// The case at `path` in a set: a `.toml` file, or a folder. Other files (a
/// licence, the record of what was left out) are none. A folder that is no
/// case is an error, so that a misnamed file never drops a case silently.
fn load_case(path: &Path) -> Result<Option<(String, Case, [u8; 32])>> {
    let mut hash = Sha256::new();
    let mut read = |file: &Path| -> Result<String> {
        let bytes = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let case = if path.is_dir() {
        let mut pair = PairCase::parse(&read(&path.join("case.toml"))?)?;
        read(&path.join("old.c"))?;
        read(&path.join("new.c"))?;
        pair.folder = path.to_path_buf();
        Case::Pair(pair)
    } else if is_case(path) {
        Case::Commit(CommitCase::parse(&read(path)?)?)
    } else {
        return Ok(None);
    };
    Ok(Some((checked_name(path)?, case, hash.finalize().into())))
}

/// One SHA-256 for a list of cases, over their names and files: it says
/// which cases a results file is about.
pub fn digest(cases: &[NamedCase]) -> String {
    let mut hash = Sha256::new();
    for c in cases {
        hash.update(c.id().as_bytes());
        hash.update([0]);
        hash.update(c.digest);
    }
    hex::encode(hash.finalize())
}

/// One of `count` parts of a run, counted from 1; written `2/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shard {
    pub index: u32,
    pub count: u32,
}

impl Shard {
    pub const WHOLE: Shard = Shard { index: 1, count: 1 };

    /// This shard's cases: every `count`-th one, so that each set, and with
    /// it the slow cases, is spread over all shards.
    pub fn take<T>(self, cases: Vec<T>) -> Vec<T> {
        let mine = |k: usize| k as u64 % u64::from(self.count) == u64::from(self.index) - 1;
        cases.into_iter().enumerate().filter(|(k, _)| mine(*k)).map(|(_, c)| c).collect()
    }
}

impl FromStr for Shard {
    type Err = String;

    fn from_str(s: &str) -> Result<Shard, String> {
        s.split_once('/')
            .and_then(|(index, count)| Some(Shard { index: index.parse().ok()?, count: count.parse().ok()? }))
            .filter(|s| (1..=s.count).contains(&s.index))
            .ok_or_else(|| "a shard is K/N, with K from 1 to N".to_string())
    }
}

impl fmt::Display for Shard {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.index, self.count)
    }
}

/// The Ubuntu packages these cases' builds need, sorted, each once.
pub fn packages(cases: &[NamedCase]) -> BTreeSet<&str> {
    cases.iter().flat_map(|c| c.case.apt()).map(String::as_str).collect()
}
