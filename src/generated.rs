//! The headers a build generated in the user's checkout, copied for gcc.
//!
//! A checkout of one revision lacks them, so gcc looks for them here as well.
//! Beside them lie files that are nobody's business (`.env`), and which
//! folders git tracks nothing in is the pull request's choice. So gcc is never
//! given a folder of the user's checkout. It gets a copy with the headers
//! alone, and every other file in a build folder is there and cannot be
//! opened: were it left out, code could ask for it (`__has_include`), find
//! that it is gone, and be another code than in a real build. gcc ends with an
//! error at a file it may not open.
//!
//! It is a copy because each file given to the sandbox by itself is a mount,
//! and a thousand of them take bubblewrap ten seconds in every run.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{anyhow, bail, Context, Result};
use tempfile::TempDir;

use crate::build::{is_header, link, Checkout};
use crate::tools;

/// The most files and folders of the checkout that are looked at in one check,
/// and the most bytes of headers that are copied.
const MOST_ENTRIES: usize = 500_000;
const MOST_BYTES: u64 = 256 << 20;

/// The one copy of a check. The user's files do not change during it, and the
/// files of a project are built with much the same folders.
#[derive(Debug, Default)]
pub struct Generated {
    copy: Mutex<Option<Copy>>,
}

#[derive(Debug)]
struct Copy {
    root: PathBuf,
    to: TempDir,
    tracked: HashSet<String>,
    /// The paths that were copied, or why one was not.
    done: HashMap<String, Result<(), String>>,
    entries_left: usize,
    bytes_left: u64,
}

impl Generated {
    /// A folder laid out as `checkout`, with the headers in it that the build
    /// may have generated. `named` are the folders and files the build names
    /// there, relative to its root:
    /// - a file is copied, whatever its name;
    /// - of a folder the base tracks files in, the untracked headers, in it
    ///   and in the folders below that the base tracks files in (`config.h`
    ///   from an in-source configure);
    /// - of any other folder, a build folder or a submodule, every header.
    pub fn copy(&self, named: &[String], checkout: &Checkout) -> Result<PathBuf> {
        let mut copy = self.copy.lock().unwrap_or_else(PoisonError::into_inner);
        let copy = match &mut *copy {
            Some(copy) => copy,
            none => none.insert(Copy::of(checkout)?),
        };
        // Files last: a folder that is copied closes those in it that are no
        // headers.
        let (files, folders): (Vec<&String>, Vec<&String>) =
            named.iter().partition(|name| checkout.root.join(name).is_file());
        for name in folders.into_iter().chain(files) {
            if !copy.done.contains_key(name) {
                let done = copy.add(name, checkout).map_err(|e| format!("{e:#}"));
                copy.done.insert(name.clone(), done);
            }
            copy.done[name].clone().map_err(|why| anyhow!(why))?;
        }
        Ok(copy.to.path().to_path_buf())
    }
}

impl Copy {
    fn of(checkout: &Checkout) -> Result<Copy> {
        // Its name is random and long, so no code can hold it.
        let to = tools::folder(tempfile::Builder::new().prefix("shipm-generated-").rand_bytes(20));
        Ok(Copy {
            root: checkout.root.canonicalize().unwrap_or_else(|_| checkout.root.to_path_buf()),
            to: to.context("making a folder for generated headers")?,
            tracked: checkout.files.tracked.iter().cloned().collect(),
            done: HashMap::new(),
            entries_left: MOST_ENTRIES,
            bytes_left: MOST_BYTES,
        })
    }

    fn add(&mut self, name: &str, checkout: &Checkout) -> Result<()> {
        // Without its `.`, but with its `..`: gcc is given the same path.
        let parts = Path::new(name).components().filter(|c| *c != Component::CurDir);
        let name = parts.map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let from = self.root.join(&name);
        if !from.exists() {
            return Ok(());
        }
        let real = checkout.checkouts.lead(&from, &self.root)?;
        let Ok(inside) = real.strip_prefix(&self.root) else { return Ok(()) };
        if is_in_git(inside) || is_in_git(Path::new(&name)) {
            return Ok(());
        }
        // The copy has the links of a build folder. Nothing is written through
        // one: what it leads to stands at its own place.
        let through_link = Path::new(&name).ancestors().any(|at| self.to.path().join(at).is_symlink());
        let to = self.to.path().join(if through_link { inside } else { Path::new(&name) });
        if from.is_file() {
            to.parent().map_or(Ok(()), fs::create_dir_all)?;
            // It can be there, closed, from a folder that was copied before.
            let _ = fs::remove_file(&to);
            return self.file(&from, &to);
        }
        fs::create_dir_all(&to)?;
        if checkout.base_folders.contains(&name) {
            return self.beside_tracked(&name, checkout);
        }
        // `src/..` is no folder git tracks by that name, and is the checkout.
        match real == self.root {
            true => Ok(()),
            false => self.build_folder(from, to, checkout.root),
        }
    }

    fn beside_tracked(&mut self, folder: &str, checkout: &Checkout) -> Result<()> {
        let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        let Checkout { files, base_folders, checkouts, .. } = *checkout;
        for file in files.untracked.iter().filter(|f| f.starts_with(&prefix) && is_header(f)) {
            let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir);
            let from = self.root.join(file);
            if !base_folders.contains(dir) || !from.is_file() {
                continue;
            }
            let real = checkouts.lead(&from, &self.root)?;
            if real.strip_prefix(&self.root).is_ok_and(|inside| !is_in_git(inside)) {
                let to = self.to.path().join(file);
                to.parent().map_or(Ok(()), fs::create_dir_all)?;
                self.file(&real, &to)?;
            }
        }
        Ok(())
    }

    /// Copies the folder `from` with its headers, the links in it as links. A
    /// link can name the checkout as the user does, by `root`.
    fn build_folder(&mut self, from: PathBuf, to: PathBuf, root: &Path) -> Result<()> {
        let mut open = vec![(from, to)];
        while let Some((from, to)) = open.pop() {
            let Ok(entries) = fs::read_dir(&from) else {
                close_folder(&to)?;
                continue;
            };
            fs::create_dir_all(&to)?;
            for entry in entries.flatten() {
                self.entries_left = self.entries_left.checked_sub(1).with_context(|| {
                    format!("the folders the build reads in the checkout hold more than {MOST_ENTRIES} files")
                })?;
                let (from, to) = (entry.path(), to.join(entry.file_name()));
                let Ok(kind) = entry.file_type() else { continue };
                if entry.file_name().eq_ignore_ascii_case(".git") {
                    match from.is_dir() {
                        true => close_folder(&to)?,
                        false => close_file(&to)?,
                    }
                } else if kind.is_dir() {
                    open.push((from, to));
                } else if kind.is_symlink() {
                    self.link(&from, &to, root)?;
                } else if self.is_tracked(&from) {
                    // The checkout of the revision has it, if there is one.
                } else if kind.is_file() && is_header(&entry.file_name().to_string_lossy()) {
                    self.file(&from, &to)?;
                } else {
                    close_file(&to)?;
                }
            }
        }
        Ok(())
    }

    fn is_tracked(&self, file: &Path) -> bool {
        file.strip_prefix(&self.root).ok().and_then(Path::to_str).is_some_and(|file| self.tracked.contains(file))
    }

    /// A link leads to what is in the copy at that place, if anything is.
    fn link(&self, from: &Path, to: &Path, root: &Path) -> Result<()> {
        let target = fs::read_link(from)?;
        let inside = [self.root.as_path(), root].iter().find_map(|root| target.strip_prefix(root).ok());
        let target = inside.map_or(target.clone(), |inside| self.to.path().join(inside));
        add_once(link(&target, to))
    }

    fn file(&mut self, from: &Path, to: &Path) -> Result<()> {
        let Ok(file) = File::open(from) else { return close_file(to) };
        // Two folders of the build can hold the same file.
        if to.symlink_metadata().is_ok() {
            return Ok(());
        }
        let copied = io::copy(&mut file.take(self.bytes_left + 1), &mut File::create(to)?)?;
        self.bytes_left = self.bytes_left.checked_sub(copied).with_context(|| {
            let most = MOST_BYTES >> 20;
            format!("the headers in the folders the build reads in the checkout take more than {most} MB")
        })?;
        Ok(())
    }
}

fn is_in_git(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == ".git")
}

/// Makes a file that is there and that nobody can open.
fn close_file(at: &Path) -> Result<()> {
    add_once(File::create_new(at).and_then(|_| allow(at, 0o000)))
}

/// Makes a folder in which nothing can be opened. It can be listed, or it
/// could not be removed.
fn close_folder(at: &Path) -> Result<()> {
    add_once(fs::create_dir(at).and_then(|()| allow(at, 0o400)))
}

#[cfg(unix)]
fn allow(at: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(at, fs::Permissions::from_mode(mode))
}

/// The sandbox only runs on Linux.
#[cfg(not(unix))]
fn allow(_: &Path, _: u32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

fn add_once(added: io::Result<()>) -> Result<()> {
    match added {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => bail!(e),
        _ => Ok(()),
    }
}
