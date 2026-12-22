//! The files a user names for a check, read outside the sandbox: the compile
//! database, and the files of flags (`@flags.rsp`) in it or in `--cflags`.
//!
//! One of them can lie in a checkout that holds a pull request, and then its
//! contents, or a link in its place, are the pull request's. So a file git
//! tracks is read as a git object, by id, and so is every file it names in
//! turn. A link git tracks is not followed, here or on the way to a folder the
//! sandbox is given to read. Where git cannot say whether it tracks a path,
//! the path counts as the pull request's. Every read has a size limit, because
//! a file such as `/proc/self/pagemap` says it is empty and does not end.

use std::collections::{HashMap, VecDeque};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{bail, Context, Result};

use crate::build::join_norm;
use crate::clones::Clones;
use crate::generated::Generated;
use crate::git::{Repo, Side};

/// The most that is read of one file git tracks: a few kilobytes in git can
/// be any number of bytes.
const TRACKED_BYTES: u64 = 64 << 20;

/// How many links may lead to a file, as Linux has it.
const LINKS: usize = 40;

/// The checkouts a path can lie in, as git knows them. Looking for `.git` is
/// not enough: `GIT_DIR` and `GIT_WORK_TREE` make a checkout of any folder.
#[derive(Debug, Default)]
pub struct Checkouts {
    /// Folders git is asked about, besides those that hold a `.git`.
    folders: Vec<PathBuf>,
    opened: Mutex<HashMap<PathBuf, Option<Repo>>>,
    /// The repositories in the folders the sandbox is given.
    pub clones: Clones,
    /// The headers of the checkout that were laid into shipm's own ones.
    pub generated: Generated,
}

/// What a file holds.
pub struct Found {
    pub bytes: Vec<u8>,
    /// The repository that tracks it, if one does.
    pub repo: Option<Repo>,
}

impl Checkouts {
    /// The checkouts around the current folder and `repo`, and any other a
    /// path turns out to lie in.
    pub fn beside(repo: &Path) -> Checkouts {
        Checkouts { folders: vec![PathBuf::from("."), repo.to_path_buf()], ..Checkouts::default() }
    }

    /// Whether `path`, absolute and without links, lies in a checkout.
    pub fn hold(&self, path: &Path) -> bool {
        dot_git_above(path).is_some() || !self.around(path).is_empty()
    }

    /// The repositories whose checkout `path` lies in. git is never started
    /// in the folder of the path itself: a pull request can commit a folder
    /// that git takes for a bare repository, with a configuration in it.
    fn around(&self, path: &Path) -> Vec<Repo> {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        let folders = self.folders.iter().cloned().chain(dot_git_above(path));
        let repos = folders.filter_map(|dir| opened.entry(dir).or_insert_with_key(|dir| Repo::open(dir).ok()).clone());
        repos.filter(|repo| path.starts_with(repo.root())).collect()
    }

    /// What git tracks at `path`, and in which repository. An error when git
    /// cannot say: a submodule can be the pull request's, and the repository
    /// around it knows nothing of the files in it.
    fn tracked(&self, path: &Path) -> Result<Option<(Repo, Side)>> {
        let repos = self.around(path);
        if dot_git_above(path).is_some_and(|dir| !repos.iter().any(|repo| repo.root() == dir)) {
            bail!("git does not open the repository {} is in", path.display());
        }
        for repo in &repos {
            if let Some(side) = repo.staged(path)? {
                return Ok(Some((repo.clone(), side)));
            }
        }
        let innermost = repos.iter().max_by_key(|repo| repo.root().as_os_str().len());
        if innermost.map_or(Ok(false), |repo| repo.in_submodule(path))? {
            bail!("{} is in a submodule that has no repository", path.display());
        }
        Ok(None)
    }

    /// Where `path` leads, for the sandbox to read what is there. A pull
    /// request can put a link in place of any folder the user's build names,
    /// to have gcc read a private file and quote it. So no link that git
    /// tracks may be on the way, wherever it leads. An error names the link as
    /// the repository at `root` does.
    pub fn lead(&self, path: &Path, root: &Path) -> Result<PathBuf> {
        follow_links(path, &|link, _| {
            // Of a link elsewhere only its name: a receipt holds no path of
            // this machine.
            let name = link.strip_prefix(root).ok().or(link.file_name().map(Path::new)).unwrap_or(link).display();
            match self.tracked(link) {
                Ok(None) => Ok(()),
                Ok(Some(_)) => bail!(
                    "the build reads through the symbolic link {name}, which git tracks, and shipm does not follow \
                     it: name what it leads to instead"
                ),
                Err(_) => bail!(
                    "the build reads through the symbolic link {name}, and shipm does not follow it, because it \
                     cannot tell whether git tracks it"
                ),
            }
        })
    }

    /// Reads the file at `path`, of at most `cap` bytes. When a file that
    /// `within` tracks names it, it must be tracked there too, and nothing
    /// but git looks at the name.
    pub fn read(&self, path: &Path, cap: u64, within: Option<&Repo>) -> Result<Found> {
        self.find(path, cap, within).with_context(|| format!("reading {}", path.display()))
    }

    fn find(&self, path: &Path, cap: u64, within: Option<&Repo>) -> Result<Found> {
        let blob = |repo: &Repo, side: &Side| -> Result<Found> {
            if let Some(what) = side.special() {
                bail!("it is {what} in the repository, and shipm does not follow one: name the file itself");
            }
            Ok(Found { bytes: repo.blob(&side.id, cap.min(TRACKED_BYTES))?, repo: Some(repo.clone()) })
        };
        if let Some(repo) = within {
            let here = env::current_dir().context("the current folder")?;
            let path = join_norm(&here.to_string_lossy(), &path.to_string_lossy());
            let side = repo.staged(Path::new(&path))?;
            return blob(repo, &side.context("a file in the repository names it, and git does not track it")?);
        }
        let path = self.without_links(path)?;
        if let Some((repo, side)) = self.tracked(&path)? {
            return blob(&repo, &side);
        }
        // Opening a pipe would wait for a writer.
        if !fs::metadata(&path)?.is_file() {
            bail!("not an ordinary file");
        }
        let mut bytes = Vec::new();
        File::open(&path)?.take(cap + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > cap {
            bail!("larger than {} MB", cap >> 20);
        }
        Ok(Found { bytes, repo: None })
    }

    fn without_links(&self, path: &Path) -> Result<PathBuf> {
        follow_links(path, &|link, _| {
            let Some((_, side)) = self.tracked(link)? else { return Ok(()) };
            let what = side.special().unwrap_or("a file");
            bail!("{} is {what} in the repository, and shipm does not follow one: name the file itself", link.display())
        })
    }
}

/// Where `path` is once its links are followed, one at a time: the user's own
/// can lead to one a pull request committed. `may` is asked about each link,
/// and told whether it is the end of the path.
pub fn follow_links(path: &Path, may: &dyn Fn(&Path, bool) -> Result<()>) -> Result<PathBuf> {
    // The system gives the current folder without links in it.
    let mut at = if path.is_absolute() { PathBuf::new() } else { env::current_dir().context("the current folder")? };
    let parts = |path: &Path| path.components().map(|c| c.as_os_str().to_os_string()).collect::<Vec<OsString>>();
    let mut left: VecDeque<OsString> = parts(path).into();
    let mut links = 0;
    while let Some(part) = left.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::ParentDir) => {
                at.pop();
            }
            Some(Component::Normal(name)) => at.push(name),
            Some(Component::CurDir) | None => {}
            Some(root) => at.push(root),
        }
        if !at.symlink_metadata().is_ok_and(|meta| meta.is_symlink()) {
            continue;
        }
        may(&at, left.is_empty())?;
        links += 1;
        if links > LINKS {
            bail!("too many links");
        }
        let target = fs::read_link(&at).with_context(|| format!("following {}", at.display()))?;
        at.pop();
        for part in parts(&target).into_iter().rev() {
            left.push_front(part);
        }
    }
    Ok(at)
}

/// The nearest folder above `path` with a `.git` in it. No pull request can
/// commit one.
fn dot_git_above(path: &Path) -> Option<PathBuf> {
    path.ancestors().skip(1).find(|dir| dir.join(".git").symlink_metadata().is_ok()).map(Path::to_path_buf)
}
