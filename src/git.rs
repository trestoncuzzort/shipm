//! A thin wrapper over the `git` command line.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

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

    /// A detached checkout of `rev` in a temporary directory.
    pub fn worktree(&self, rev: &str) -> Result<TempWorktree> {
        let dir = tempfile::Builder::new().prefix("shipm-wt-").tempdir()?;
        let path = dir.path().join("tree");
        let path_str = path.to_string_lossy().into_owned();
        run_git(&self.root, &["worktree", "add", "--detach", "--quiet", &path_str, rev])
            .with_context(|| format!("checking out {rev}"))?;
        Ok(TempWorktree { repo: self.root.clone(), path, _dir: dir })
    }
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
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
