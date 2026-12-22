//! A thin wrapper over the `git` command line.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

use crate::model::ChangeStatus;

/// Settings that make git's output the same whatever the user's own
/// configuration says (prefixes, colour, quoting, external diff tools).
const STABLE_CONFIG: &[&str] = &[
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "color.ui=false",
];

pub struct Repo {
    root: PathBuf,
}

impl Repo {
    pub fn open(path: &Path) -> Result<Repo> {
        let out = run_git(path, &["rev-parse", "--show-toplevel"])
            .with_context(|| format!("{} is not inside a git repository", path.display()))?;
        Ok(Repo { root: PathBuf::from(out.trim()) })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The full commit SHA a revision names.
    pub fn resolve(&self, rev: &str) -> Result<String> {
        let spec = format!("{rev}^{{commit}}");
        let out = run_git(&self.root, &["rev-parse", "--verify", "--quiet", &spec])
            .with_context(|| format!("unknown revision {rev}"))?;
        Ok(out.trim().to_string())
    }

    /// `git diff -U0 -M` between two revisions, limited to `*.c` files.
    pub fn diff_u0(&self, base: &str, head: &str) -> Result<String> {
        run_git(
            &self.root,
            &[
                "diff",
                "-U0",
                "-M",
                "--no-color",
                "--no-ext-diff",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                base,
                head,
                "--",
                "*.c",
            ],
        )
    }

    /// Every `*.c` file the range changes, as git lists them (`--raw -z`):
    /// names whole, whatever they hold, and contents by object id, so that
    /// nothing after this asks git for a file by a name a pull request chose.
    pub fn changed_c_files(&self, base: &str, head: &str) -> Result<Vec<ChangedFile>> {
        let args = ["diff", "--raw", "-z", "-M", "--no-abbrev", "--no-ext-diff", base, head, "--", "*.c"];
        let out = run_git_bytes(&self.root, &args)?;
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
        run_git(&self.root, &[&args[..], &[old_id, new_id]].concat())
    }

    /// The bytes of a blob, or an error when there are more than `cap`.
    pub fn blob(&self, id: &str, cap: u64) -> Result<Vec<u8>> {
        let size: u64 = run_git(&self.root, &["cat-file", "-s", id])?.trim().parse().context("the size of a blob")?;
        if size > cap {
            bail!("larger than {} MB", cap >> 20);
        }
        run_git_bytes(&self.root, &["cat-file", "blob", id])
    }

    /// Every file the range changes, by its path in `head`, sorted.
    pub fn changed_files(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let out = run_git(&self.root, &["diff", "--name-only", "-M", "-z", "--no-ext-diff", base, head])?;
        let mut files: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
        files.sort();
        Ok(files)
    }

    /// A file's contents at a revision.
    pub fn show(&self, rev: &str, path: &str) -> Result<String> {
        let spec = format!("{rev}:{path}");
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(STABLE_CONFIG)
            .args(["show", &spec])
            .output()
            .context("running git")?;
        if !out.status.success() {
            bail!("git show {spec}: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// What the user's checkout holds: the files git tracks (submodules
    /// left out) and those it does not, ignored ones included, as
    /// repository-relative paths.
    pub fn checkout_files(&self) -> Result<CheckoutFiles> {
        // `-s`: "<mode> <object> <stage>\t<path>", to leave out submodules
        // (mode 160000), whose files are not the superproject's.
        let staged = run_git(&self.root, &["ls-files", "-s", "-z"])?;
        let tracked = staged
            .split('\0')
            .filter_map(|entry| {
                let (meta, path) = entry.split_once('\t')?;
                (!meta.starts_with("160000")).then(|| path.to_string())
            })
            .collect();
        let others = run_git(&self.root, &["ls-files", "--others", "-z"])?;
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
        run_git(&self.root, &["worktree", "add", "--no-checkout", "--detach", "--quiet", &path_str, rev])
            .with_context(|| format!("checking out {rev}"))?;
        let tree = TempWorktree { repo: self.root.clone(), path, _dir: dir };
        let off = self.filters_off()?;
        let mut args: Vec<&str> = off.iter().flat_map(|setting| ["-c", setting.as_str()]).collect();
        args.extend(["reset", "--hard", "--quiet"]);
        if let Err(e) = run_git(&tree.path, &args) {
            // git goes on past a file it cannot write and fails at the end.
            // With nothing written, the checkout itself is what failed.
            let wrote = std::fs::read_dir(&tree.path)?.flatten().any(|f| f.file_name() != ".git");
            if !wrote {
                return Err(e.context(format!("checking out {rev}")));
            }
        }
        Ok(tree)
    }

    /// Settings that turn off every filter the user's configuration defines.
    /// A pull request's `.gitattributes` chooses which files go through one,
    /// and Git LFS's asks the server the pull request's `.lfsconfig` names.
    fn filters_off(&self) -> Result<Vec<String>> {
        // Exit code 1, with nothing printed: there is no filter.
        let listed = run_git(&self.root, &["config", "--name-only", "-z", "--get-regexp", r"^filter\."]);
        let mut off = Vec::new();
        for key in listed.unwrap_or_default().split('\0') {
            let Some((filter, _)) = key.rsplit_once('.') else { continue };
            off.extend(["smudge=", "process=", "required=false"].map(|setting| format!("{filter}.{setting}")));
        }
        off.sort();
        off.dedup();
        Ok(off)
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
    repo: PathBuf,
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
        let _ = run_git(&self.repo, &["worktree", "remove", "--force", &path]);
        let _ = run_git(&self.repo, &["worktree", "prune"]);
    }
}

fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&run_git_bytes(dir, args)?).into_owned())
}

fn run_git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(STABLE_CONFIG)
        .args(args)
        .output()
        .context("running git (is it installed?)")?;
    if !out.status.success() {
        bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}
