//! A thin wrapper over the `git` command line.
//!
//! git reads the commits of a stranger here, outside the sandbox, and a
//! user's configuration can have it start programs while it does: hooks,
//! filters, a file system monitor. Where such a setting names a path inside
//! the repository (`core.hooksPath=.husky`), the program is the pull
//! request's own. So every git command goes through [`Git`], which turns
//! them all off.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

use crate::model::ChangeStatus;

/// Settings every git command gets, whatever the user's configuration says.
const SETTINGS: &[&str] = &[
    // The same output everywhere: prefixes, quoting, colour.
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "core.quotePath=false",
    "color.ui=false",
    // No program started: writing an index runs `post-index-change`, moving
    // a ref `reference-transaction`, and reading an index asks the monitor.
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    // A checkout stays out of the submodules a pull request names.
    "submodule.recurse=false",
];

/// Environment variables that hold the values `--config-env` reads.
const EMPTY: (&str, &str) = ("SHIPM_GIT_EMPTY", "");
const FALSE: (&str, &str) = ("SHIPM_GIT_FALSE", "false");

/// Runs git in one folder, with nothing the configuration there names
/// started.
#[derive(Debug, Clone)]
struct Git {
    dir: PathBuf,
    /// Options that turn off what is configured by a name of its own.
    off: Vec<String>,
}

impl Git {
    /// Reads which filters and hooks are configured for `dir`. A pull
    /// request's `.gitattributes` chooses the files that go through a filter,
    /// and Git LFS's asks the server the pull request's `.lfsconfig` names.
    /// Hooks can have names too (`hook.<name>.command`, since git 2.54), and
    /// `core.hooksPath` says nothing about those.
    fn at(dir: &Path) -> Result<Git> {
        let mut git = Git { dir: dir.to_path_buf(), off: Vec::new() };
        let keys = git.bytes(&["config", "--list", "--name-only", "-z"])?;
        let mut off = Vec::new();
        for key in keys.split(|b| *b == 0) {
            let of = |section: &[u8]| key.starts_with(section);
            let values: &[(&str, &str)] = if of(b"filter.") {
                &[("smudge", EMPTY.0), ("process", EMPTY.0), ("required", FALSE.0)]
            } else if of(b"hook.") {
                &[("enabled", FALSE.0)]
            } else {
                continue;
            };
            let key =
                std::str::from_utf8(key).context("a filter or hook in git's configuration is not named in UTF-8")?;
            let Some((named, _)) = key.rsplit_once('.').filter(|(named, _)| named.contains('.')) else { continue };
            // Not `-c`: that takes a name up to its first `=`, and a filter
            // can be named `a=b`.
            off.extend(values.iter().map(|(what, value)| format!("--config-env={named}.{what}={value}")));
        }
        off.sort();
        off.dedup();
        git.off = off;
        Ok(git)
    }

    fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, Stdio::null())
    }

    /// Runs git, with `index` in place of the repository's own index.
    fn run(&self, args: &[&str], index: Option<&Path>, stdin: Stdio) -> Result<Vec<u8>> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(SETTINGS.iter().flat_map(|setting| ["-c", setting]))
            .args(&self.off)
            .args(args)
            .envs([EMPTY, FALSE])
            .envs(index.map(|index| ("GIT_INDEX_FILE", index)))
            .stdin(stdin)
            .output()
            .context("running git (is it installed?)")?;
        if !out.status.success() {
            bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(args)?).into_owned())
    }
}

pub struct Repo {
    root: PathBuf,
    git: Git,
}

impl Repo {
    pub fn open(path: &Path) -> Result<Repo> {
        let out = Git::at(path)
            .and_then(|git| git.text(&["rev-parse", "--show-toplevel"]))
            .with_context(|| format!("{} is not inside a git repository", path.display()))?;
        let root = PathBuf::from(out.trim());
        Ok(Repo { git: Git::at(&root)?, root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The full commit SHA a revision names.
    pub fn resolve(&self, rev: &str) -> Result<String> {
        let spec = format!("{rev}^{{commit}}");
        let out = self
            .git
            .text(&["rev-parse", "--verify", "--quiet", &spec])
            .with_context(|| format!("unknown revision {rev}"))?;
        Ok(out.trim().to_string())
    }

    /// Every `*.c` file the range changes, as git lists them (`--raw -z`):
    /// names whole, whatever they hold, and contents by object id, so that
    /// nothing after this asks git for a file by a name a pull request chose.
    pub fn changed_c_files(&self, base: &str, head: &str) -> Result<Vec<ChangedFile>> {
        let args = ["diff", "--raw", "-z", "-M", "--no-abbrev", "--no-ext-diff", base, head, "--", "*.c"];
        let out = self.git.bytes(&args)?;
        let mut fields = out.split(|b| *b == 0);
        let mut files = Vec::new();
        while let Some(meta) = fields.next().filter(|f| !f.is_empty()) {
            // ":100644 100644 <old id> <new id> M", or R087 with two paths.
            let meta = String::from_utf8_lossy(meta).into_owned();
            let words: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let [old_mode, new_mode, old_id, new_id, letter] = words[..] else {
                bail!("git diff --raw gave a line shipm cannot read: {meta}");
            };
            let old_path = fields.next().context("git diff --raw ended inside an entry")?;
            let (status, path) = match letter.as_bytes().first() {
                Some(b'A') => (ChangeStatus::Added, old_path),
                Some(b'D') => (ChangeStatus::Deleted, old_path),
                Some(b'R' | b'C') => {
                    (ChangeStatus::Renamed, fields.next().context("git diff --raw ended inside an entry")?)
                }
                _ => (ChangeStatus::Modified, old_path),
            };
            let side = |mode: &str, id: &str, path: &[u8]| Side {
                path: String::from_utf8_lossy(path).into_owned(),
                utf8_path: std::str::from_utf8(path).is_ok(),
                mode: mode.to_string(),
                id: id.to_string(),
            };
            files.push(ChangedFile {
                status,
                old: side(old_mode, old_id, old_path),
                new: side(new_mode, new_id, path),
            });
        }
        Ok(files)
    }

    /// `git diff -U0` between two blobs. As text, whatever the bytes and the
    /// attributes say: a zero byte in a comment, or `*.c -diff`, would
    /// otherwise give "Binary files differ" and hide every changed line.
    pub fn diff_blobs(&self, old_id: &str, new_id: &str) -> Result<String> {
        let args = ["diff", "-U0", "--inter-hunk-context=0", "--text", "--no-color", "--no-ext-diff", "--no-textconv"];
        self.git.text(&[&args[..], &[old_id, new_id]].concat())
    }

    /// The bytes of a blob, or an error when there are more than `cap`.
    pub fn blob(&self, id: &str, cap: u64) -> Result<Vec<u8>> {
        let size: u64 = self.git.text(&["cat-file", "-s", id])?.trim().parse().context("the size of a blob")?;
        if size > cap {
            bail!("larger than {} MB", cap >> 20);
        }
        self.git.bytes(&["cat-file", "blob", id])
    }

    /// Every file the range changes, by its path in `head`, sorted.
    pub fn changed_files(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let out = self.git.text(&["diff", "--name-only", "-M", "-z", "--no-ext-diff", base, head])?;
        let mut files: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
        files.sort();
        Ok(files)
    }

    /// Every path the range touches, sorted, a renamed file by both names.
    pub fn changed_paths(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let out = self.git.text(&["diff", "--name-only", "--no-renames", "-z", "--no-ext-diff", base, head])?;
        let mut paths: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
        paths.sort();
        Ok(paths)
    }

    /// Every path in a revision, in git's order.
    pub fn files_at(&self, rev: &str) -> Result<Vec<Vec<u8>>> {
        let out = self.git.bytes(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", rev])?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(<[u8]>::to_vec).collect())
    }

    /// The values of the attributes `names` for each of `paths`, as a
    /// checkout of `rev` applies them. They are read from an index of that
    /// revision, as a checkout does: an attributes file on disk can itself
    /// have been rewritten. (`check-attr --source` would need git 2.40.)
    pub fn attributes(&self, rev: &str, paths: &[Vec<u8>], names: &[&str]) -> Result<Vec<Vec<String>>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let dir = tempfile::Builder::new().prefix("shipm-ix-").tempdir()?;
        let (index, list) = (dir.path().join("index"), dir.path().join("paths"));
        // The whole tree, and all of it in that one file.
        let whole = ["core.splitIndex=false", "core.sparseCheckout=false", "index.sparse=false"];
        let mut args: Vec<&str> = whole.iter().flat_map(|setting| ["-c", setting]).collect();
        args.extend(["read-tree", rev]);
        self.git.run(&args, Some(&index), Stdio::null())?;
        fs::write(&list, paths.join(&0))?;
        let args = [&["check-attr", "--cached", "--stdin", "-z"], names].concat();
        let out = self.git.run(&args, Some(&index), File::open(&list)?.into())?;
        // "<path> <name> <value>" for each, in the order asked.
        let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
        let values: Vec<String> =
            fields.as_chunks::<3>().0.iter().map(|[_, _, value]| String::from_utf8_lossy(value).into_owned()).collect();
        if values.len() != paths.len() * names.len() {
            bail!("git check-attr gave {} values, not {}", values.len(), paths.len() * names.len());
        }
        Ok(values.chunks(names.len()).map(<[String]>::to_vec).collect())
    }

    /// What the user's checkout holds: the files git tracks (submodules
    /// left out) and those it does not, ignored ones included, as
    /// repository-relative paths.
    pub fn checkout_files(&self) -> Result<CheckoutFiles> {
        // `-s`: "<mode> <object> <stage>\t<path>", to leave out submodules
        // (mode 160000), whose files are not the superproject's.
        let staged = self.git.text(&["ls-files", "-s", "-z"])?;
        let tracked = staged
            .split('\0')
            .filter_map(|entry| {
                let (meta, path) = entry.split_once('\t')?;
                (!meta.starts_with("160000")).then(|| path.to_string())
            })
            .collect();
        let others = self.git.text(&["ls-files", "--others", "-z"])?;
        let untracked = others.split('\0').filter(|p| !p.is_empty() && !p.ends_with('/')).map(str::to_string).collect();
        Ok(CheckoutFiles { tracked, untracked })
    }

    /// A detached checkout of `rev` in a temporary directory, with no filter
    /// run. A file the disk does not take (a name longer than a file name may
    /// be) is left out and the others are there: what needs it then fails by
    /// itself, and says so.
    pub fn worktree(&self, rev: &str) -> Result<TempWorktree> {
        let dir = tempfile::Builder::new().prefix("shipm-wt-").tempdir()?;
        let path = dir.path().join("tree");
        let path_str = path.to_string_lossy().into_owned();
        self.git
            .text(&["worktree", "add", "--no-checkout", "--detach", "--quiet", &path_str, rev])
            .with_context(|| format!("checking out {rev}"))?;
        let tree = TempWorktree { repo: self.git.clone(), path, _dir: dir };
        // Asked again there: a configuration can include a file for some
        // folders only.
        if let Err(e) = Git::at(&tree.path)?.text(&["reset", "--hard", "--quiet"]) {
            // git goes on past a file it cannot write and fails at the end.
            // With nothing written, the checkout itself is what failed.
            let wrote = std::fs::read_dir(&tree.path)?.flatten().any(|f| f.file_name() != ".git");
            if !wrote {
                return Err(e.context(format!("checking out {rev}")));
            }
        }
        Ok(tree)
    }
}

/// A changed file, as [`Repo::changed_c_files`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: ChangeStatus,
    /// For an added file, `old` holds the new path and no object; for a
    /// deleted one, `new` holds the old path and no object.
    pub old: Side,
    pub new: Side,
}

/// One version of a changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    /// The path, with U+FFFD for what is not UTF-8 in it.
    pub path: String,
    pub utf8_path: bool,
    mode: String,
    pub id: String,
}

impl Side {
    /// What the entry is when it is no ordinary file.
    pub fn special(&self) -> Option<&'static str> {
        match self.mode.as_str() {
            "120000" => Some("a symbolic link"),
            "160000" => Some("a submodule"),
            _ => None,
        }
    }
}

/// The files of the user's checkout, as [`Repo::checkout_files`] lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutFiles {
    pub tracked: Vec<String>,
    pub untracked: Vec<String>,
}

/// A checkout made by [`Repo::worktree`]; git forgets it when this is dropped.
pub struct TempWorktree {
    repo: Git,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl TempWorktree {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorktree {
    fn drop(&mut self) {
        let path = self.path.to_string_lossy().into_owned();
        let _ = self.repo.text(&["worktree", "remove", "--force", &path]);
        let _ = self.repo.text(&["worktree", "prune"]);
    }
}
