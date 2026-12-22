//! Repositories below the folders a build has gcc read.
//!
//! A header folder can hold a clone, and a clone's `.git/config` can hold a
//! password. The sandbox gets such a folder whole, and a pull request can
//! include any file in it, to have gcc quote it. So every `.git` in there is
//! closed: it is there and cannot be opened. Were it left out, code could ask
//! for it (`__has_include`), find that it is gone, and be another code than in
//! a real build. gcc ends with an error at a file it may not open.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{bail, Result};

/// The most files and folders that are looked at below one folder. A hundred
/// thousand take about a tenth of a second.
const MOST_ENTRIES: usize = 2_000_000;

/// The most repositories that are closed in one run: bubblewrap takes no more
/// than 9000 arguments, and each needs six.
const MOST_CLOSED: usize = 1_000;

/// A `.git` file holds one path.
const GITDIR_BYTES: u64 = 64 << 10;

/// The folders looked through so far. They are the user's, and do not change
/// during a check.
#[derive(Debug, Default)]
pub struct Clones {
    seen: Mutex<HashMap<PathBuf, Result<Below, String>>>,
}

/// What there is below a folder.
#[derive(Debug, Clone, Default)]
struct Below {
    close: BTreeSet<PathBuf>,
    /// Where a `.git` that is a link or a file leads to, without links. It
    /// can be in another folder the build names.
    elsewhere: BTreeSet<PathBuf>,
}

impl Clones {
    /// The paths to close in `reads`, the files and folders the sandbox is
    /// given. An error names a folder as the repository at `root` does.
    pub fn in_folders(&self, reads: &[PathBuf], root: &Path) -> Result<Vec<PathBuf>> {
        self.in_folders_of(reads, root, MOST_ENTRIES)
    }

    /// [`Clones::in_folders`], for folders of at most `most` files.
    pub fn in_folders_of(&self, reads: &[PathBuf], root: &Path, most: usize) -> Result<Vec<PathBuf>> {
        let name = |folder: &Path| {
            // Of a folder elsewhere only its name: a receipt holds no path of
            // this machine.
            let inside = folder.strip_prefix(root).ok().or(folder.file_name().map(Path::new));
            inside.unwrap_or(folder).display().to_string()
        };
        let mut all = Below::default();
        let folders: Vec<&PathBuf> = reads.iter().filter(|read| read.is_dir()).collect();
        for folder in &folders {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            let below = seen.entry(folder.to_path_buf()).or_insert_with(|| Below::of(folder, most));
            match below {
                Ok(below) => {
                    all.close.extend(below.close.iter().cloned());
                    all.elsewhere.extend(below.elsewhere.iter().cloned());
                }
                Err(why) => bail!("the build reads the folder {}, and shipm does not: {why}", name(folder)),
            }
        }
        for folder in &folders {
            let Ok(real) = folder.canonicalize() else { continue };
            for rest in all.elsewhere.iter().filter_map(|place| place.strip_prefix(&real).ok()) {
                if rest.as_os_str().is_empty() {
                    bail!("the build reads the folder {}, and shipm does not: {REPOSITORY}", name(folder));
                }
                all.close.insert(folder.join(rest));
            }
        }
        // Another run of shipm can keep its checkouts there, and end.
        all.close.retain(|path| path.symlink_metadata().is_ok());
        // Nothing can be put into a folder that is closed.
        let is_outermost = |path: &&PathBuf| !path.ancestors().skip(1).any(|above| all.close.contains(above));
        let close: Vec<PathBuf> = all.close.iter().filter(is_outermost).cloned().collect();
        if close.len() > MOST_CLOSED {
            bail!("the build reads folders that hold more than {MOST_CLOSED} git repositories, and shipm does not");
        }
        Ok(close)
    }
}

const REPOSITORY: &str = "it is a git repository's own";

impl Below {
    /// Looks through `folder`, following no link: what one leads to is in the
    /// sandbox only if it is below a folder that is looked through as well.
    fn of(folder: &Path, most: usize) -> Result<Below, String> {
        let mut below = Below::default();
        let mut open = vec![folder.to_path_buf()];
        let mut left = most;
        while let Some(at) = open.pop() {
            let Ok(entries) = fs::read_dir(&at) else {
                // Nobody opens a file in a folder they may not enter. One
                // that can be entered and not listed can hold anything.
                if at.join(".").symlink_metadata().is_ok() {
                    return Err("a folder in it cannot be listed, and could hold a git repository".into());
                }
                continue;
            };
            let mut folders = Vec::new();
            // What git knows a repository by, under any name.
            let mut signs = 0;
            for entry in entries.flatten() {
                left = left.checked_sub(1).ok_or_else(|| {
                    format!("it holds more than {most} files, too many to look for git repositories in")
                })?;
                let name = entry.file_name();
                if name.eq_ignore_ascii_case(".git") {
                    below.add(&at, &entry.path());
                } else if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders.push(entry.path());
                }
                signs += usize::from(["HEAD", "objects", "refs"].iter().any(|sign| name == *sign));
            }
            match signs == 3 {
                true if at == folder => return Err(REPOSITORY.into()),
                true => drop(below.close.insert(at)),
                false => open.extend(folders),
            }
        }
        Ok(below)
    }

    /// Adds `git`, a `.git` in the folder `at`.
    fn add(&mut self, at: &Path, git: &Path) {
        let Ok(kind) = git.symlink_metadata() else { return };
        if kind.is_dir() {
            self.close.insert(git.to_path_buf());
            return;
        }
        // Nothing can be put in place of a link, so what it leads to is closed.
        if kind.is_symlink() {
            self.elsewhere.extend(git.canonicalize());
        } else {
            // Where case makes no difference, a file that is closed under one
            // name can still be opened under another. A folder cannot.
            self.close.extend(spellings().map(|name| at.join(name)).filter(|path| path.symlink_metadata().is_ok()));
        }
        let Some(place) = gitdir(git) else { return };
        self.elsewhere.extend(at.join(place).canonicalize());
    }
}

/// `.git` in small and capital letters.
fn spellings() -> impl Iterator<Item = String> {
    (0..8).map(|capitals| {
        let letter = |(k, c): (usize, char)| if capitals >> k & 1 == 1 { c.to_ascii_uppercase() } else { c };
        format!(".{}", "git".chars().enumerate().map(letter).collect::<String>())
    })
}

/// The folder a `.git` file names.
fn gitdir(file: &Path) -> Option<PathBuf> {
    // Opening a pipe would wait for a writer.
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(file).ok()?.take(GITDIR_BYTES).read_to_string(&mut text).ok()?;
    Some(PathBuf::from(text.strip_prefix("gitdir:")?.trim()))
}
