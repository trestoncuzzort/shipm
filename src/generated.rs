//! The headers a build generated in the user's checkout, put where the build
//! has them.
//!
//! A checkout of one revision lacks them. gcc looks for a quoted header beside
//! the file that names it and then in one folder after another, so a header
//! that lies anywhere else than in the build can lose its turn to another of
//! the same name, and the check reads other code than the build compiles. So
//! what the build generated is laid into shipm's own checkout of the revision,
//! each file at its place.
//!
//! Beside the headers lie files that are nobody's business (`.env`), and which
//! folders git tracks nothing in is the pull request's choice. So only headers
//! are laid, from the folders the build names. Every other file and folder
//! that git does not track is there too, and cannot be opened: were it left
//! out, gcc would go on to the next folder, and code could ask for it
//! (`__has_include`). gcc ends with an error at a file it may not open.
//!
//! The same is done with a file the revision has where the checkout has
//! another that git does not track there. The build writes over such a file, so
//! the committed one is not what is compiled.
//!
//! A build can also change a file git tracks: zlib's `configure` writes its
//! `zconf.h` again. Where both revisions have the file as the checkout's
//! commit has it, both builds change it alike, and the changed one is laid like
//! a generated header. Anywhere else nobody knows what the build makes of it,
//! and it is closed.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

use crate::build::{folders_of, is_header, join_norm, link, Checkout};
use crate::checkouts::follow_links;

/// The most files and folders that are looked at in the folders the build
/// names, and the most bytes of headers that are laid into one checkout.
const MOST_ENTRIES: usize = 500_000;
const MOST_BYTES: u64 = 256 << 20;

/// gcc takes two files for one when they hold the same and were written in the
/// same second. So a header keeps its time, less this: the build can have
/// ended in the second in which shipm writes the revision's own files.
const EARLIER: Duration = Duration::from_secs(24 * 60 * 60);

/// What was laid into each of shipm's own checkouts, by its folder. The user's
/// files do not change during a check, and the files of a project are built
/// with much the same folders.
#[derive(Debug, Default)]
pub struct Generated {
    trees: Mutex<HashMap<PathBuf, Laid>>,
    copies: Copies,
}

/// Where a header was copied to first, and its size, by its path. Another
/// checkout gets a hard link to it: a build folder can hold a hundred thousand.
type Copies = Arc<Mutex<HashMap<PathBuf, (PathBuf, u64)>>>;

#[derive(Debug)]
struct Laid {
    /// The user's checkout, without links.
    root: PathBuf,
    tree: PathBuf,
    tracked: HashSet<String>,
    /// The folders that hold a file git tracks, in the checkout or the base.
    with_tracked: BTreeSet<String>,
    /// What shipm put into the tree, by its path there.
    put: HashMap<PathBuf, Put>,
    /// The folders whose headers were laid.
    opened: HashSet<PathBuf>,
    /// Links laid since the last look at where they lead.
    links: Vec<(PathBuf, PathBuf)>,
    /// The paths the build names that were laid, or why one was not.
    done: HashMap<String, Result<(), String>>,
    copies: Copies,
    /// What the revision has in place of each file that is [`Put::Changed`].
    aside: HashMap<PathBuf, Vec<u8>>,
    /// The file that is preprocessed. It is read as the revision has it.
    compiled: Option<PathBuf>,
    /// The files git tracks that the build names itself (`-include`).
    forced: HashSet<PathBuf>,
    entries_left: usize,
    bytes_left: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Put {
    /// A header, or a link.
    Open,
    /// It cannot be opened.
    Closed,
    /// It cannot be opened, and stands in place of what the revision has.
    Over,
    /// The same, for a file git tracks that is changed in the checkout.
    Changed,
    /// Such a file, as it is in the checkout.
    Built,
}

/// What is laid of a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Nothing,
    /// The headers in it, and in the folders below that the base has files in.
    BesideTracked,
    /// Every header, at any depth.
    Everything,
}

impl Generated {
    /// Lays into `tree`, shipm's checkout of one revision, the headers of the
    /// user's `checkout` that the build may have generated. `named` are the
    /// folders and files the build names, relative to its root:
    /// - a file is laid, whatever its name;
    /// - of a folder the base tracks files in, the untracked headers, in it
    ///   and in the folders below that the base tracks files in (`config.h`
    ///   from an in-source configure);
    /// - of any other folder, a build folder or a submodule, every header.
    ///
    /// Of the headers git tracks that are changed in the checkout, those that
    /// are [`Checkout::as_built`] are laid as they are there, in the same
    /// folders and beside `file`, which is to be preprocessed.
    pub fn lay(&self, named: &[String], tree: &Path, file: &str, checkout: &Checkout) -> Result<()> {
        let mut trees = self.trees.lock().unwrap_or_else(PoisonError::into_inner);
        if !trees.contains_key(tree) {
            trees.insert(tree.to_path_buf(), Laid::new(tree, checkout, self.copies.clone())?);
        }
        let laid = trees.get_mut(tree).context("a checkout just added")?;
        for name in named {
            if !laid.done.contains_key(name) {
                let done = laid.add(name, checkout).map_err(|e| format!("{e:#}"));
                laid.done.insert(name.clone(), done);
            }
        }
        laid.close_loose_links()?;
        laid.compile(Path::new(file))?;
        laid.lay_changed(Path::new(file), checkout.as_built)?;
        named.iter().try_for_each(|name| laid.done[name].clone().map_err(|why| anyhow!(why)))
    }

    /// Whether the revision has no file at `path` in `tree`, and shipm put one
    /// there or closed the one it has.
    pub fn has_put(&self, tree: &Path, path: &Path) -> bool {
        let trees = self.trees.lock().unwrap_or_else(PoisonError::into_inner);
        trees.get(tree).is_some_and(|laid| match laid.put.get(path) {
            None | Some(Put::Built) => false,
            Some(Put::Changed) => !laid.aside.contains_key(path),
            Some(Put::Open | Put::Closed | Put::Over) => true,
        })
    }

    /// Why gcc could not open a file that git tracks, when that is what
    /// `said`, its error message, is about.
    pub fn why_closed(&self, tree: &Path, said: &str) -> Option<String> {
        let trees = self.trees.lock().unwrap_or_else(PoisonError::into_inner);
        let laid = trees.get(tree)?;
        let named = said.lines().find_map(|line| {
            let (_, rest) = line.split_once("fatal error: ")?;
            rest.strip_suffix(": Permission denied")
        })?;
        // It can be named through a link.
        let real = follow_links(&laid.tree.join(named), &|_, _| Ok(())).ok()?;
        let inside = real.strip_prefix(&laid.tree).ok()?;
        inside.ancestors().find_map(|at| {
            let name = join_norm(".", &at.to_string_lossy());
            match laid.put.get(at)? {
                Put::Over => Some(format!("the revision has a file {name} of its own, and the build writes over it")),
                Put::Changed => Some(format!(
                    "git tracks {name}, the checkout has it changed, and shipm cannot tell what a build of this \
                     revision reads there"
                )),
                Put::Open | Put::Closed | Put::Built => None,
            }
        })
    }
}

impl Laid {
    fn new(tree: &Path, checkout: &Checkout, copies: Copies) -> Result<Laid> {
        let without_links = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let tracked = &checkout.files.tracked;
        let mut with_tracked = folders_of(tracked.iter().map(String::as_str));
        with_tracked.extend(checkout.base_folders.iter().cloned());
        let mut laid = Laid {
            root: without_links(checkout.root),
            tree: without_links(tree),
            tracked: tracked.iter().cloned().collect(),
            with_tracked,
            put: HashMap::new(),
            opened: HashSet::new(),
            links: Vec::new(),
            done: HashMap::new(),
            copies,
            aside: HashMap::new(),
            compiled: None,
            forced: HashSet::new(),
            entries_left: MOST_ENTRIES,
            bytes_left: MOST_BYTES,
        };
        for path in checkout.files.changed.keys() {
            laid.set_aside(Path::new(path))?;
        }
        laid.walk(PathBuf::new(), Of::Nothing, checkout.base_folders)?;
        Ok(laid)
    }

    fn add(&mut self, name: &str, checkout: &Checkout) -> Result<()> {
        let from = self.root.join(name);
        if !from.exists() {
            return Ok(());
        }
        let real = checkout.checkouts.lead(&from, &self.root)?;
        // The build goes through these links, so they are laid as well.
        let links = RefCell::new(Vec::new());
        follow_links(&from, &|link, _| {
            links.borrow_mut().push(link.to_path_buf());
            Ok(())
        })?;
        for link in links.into_inner() {
            let Ok(path) = link.strip_prefix(&self.root).map(Path::to_path_buf) else { continue };
            self.open_way(path.parent().unwrap_or(Path::new("")), checkout.base_folders)?;
            self.link(&path)?;
        }
        let Ok(inside) = real.strip_prefix(&self.root).map(Path::to_path_buf) else { return Ok(()) };
        if is_in_git(&inside) {
            return Ok(());
        }
        if real.is_file() {
            if self.is_tracked(&inside) {
                self.forced.insert(inside);
                return Ok(());
            }
            self.open_way(inside.parent().unwrap_or(Path::new("")), checkout.base_folders)?;
            return self.copy(&inside);
        }
        self.open_way(&inside, checkout.base_folders)?;
        let is_of_base = inside.to_str().is_some_and(|inside| checkout.base_folders.contains(inside));
        self.walk(inside, if is_of_base { Of::BesideTracked } else { Of::Everything }, checkout.base_folders)
    }

    /// Closes a file git tracks that is changed in the checkout.
    fn set_aside(&mut self, path: &Path) -> Result<()> {
        let Some(to) = self.room(path)? else { return Ok(()) };
        match to.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => close(&to, false)?,
            // git holds names that no file system takes, and nothing opens
            // those.
            Err(_) => return Ok(()),
            Ok(meta) => {
                if meta.is_file() {
                    self.aside.insert(path.to_path_buf(), fs::read(&to)?);
                }
                self.write_over(path, false)?;
            }
        }
        self.put.insert(path.to_path_buf(), Put::Changed);
        Ok(())
    }

    /// Gives `file` what the revision has in it, for gcc to preprocess: that
    /// is what is compared, whatever the checkout has. The one before it is
    /// closed again, because another file can include it.
    fn compile(&mut self, file: &Path) -> Result<()> {
        if self.compiled.as_deref() == Some(file) {
            return Ok(());
        }
        if let Some(last) = self.compiled.take() {
            self.set_aside(&last)?;
        }
        if self.put.get(file) == Some(&Put::Changed) {
            if let Some(text) = self.aside.get(file) {
                let to = self.tree.join(file);
                fs::remove_file(&to)?;
                fs::write(&to, text)?;
                self.put.remove(file);
                self.compiled = Some(file.to_path_buf());
            }
        }
        Ok(())
    }

    /// Lays the changed headers that both revisions' builds change alike. Not
    /// those in other places: what the user wrote into a tracked `secrets.h`
    /// is as private there as in a file git does not track.
    fn lay_changed(&mut self, file: &Path, as_built: &BTreeSet<String>) -> Result<()> {
        for name in as_built {
            let path = Path::new(name);
            let folder = path.parent().unwrap_or(Path::new(""));
            let is_beside = file.parent() == Some(folder);
            let is_read = is_header(name) && (is_beside || self.opened.contains(folder)) || self.forced.contains(path);
            if is_read && self.put.get(path) == Some(&Put::Changed) {
                fs::remove_file(self.tree.join(path))?;
                self.put.remove(path);
                self.copy(path)?;
                if self.put.get(path) == Some(&Put::Open) {
                    self.put.insert(path.to_path_buf(), Put::Built);
                }
            }
        }
        Ok(())
    }

    /// Opens the closed folders on the way to `folder`, and itself. What is in
    /// them is closed instead.
    fn open_way(&mut self, folder: &Path, base_folders: &BTreeSet<String>) -> Result<()> {
        for at in from_the_top(folder) {
            if self.put.get(&at) == Some(&Put::Closed) && self.folder(&at)? {
                self.walk(at, Of::Nothing, base_folders)?;
            }
        }
        Ok(())
    }

    /// Goes through `folder` of the user's checkout and puts what git does not
    /// track there into the tree.
    fn walk(&mut self, folder: PathBuf, of: Of, base_folders: &BTreeSet<String>) -> Result<()> {
        let mut left = vec![(folder, of)];
        while let Some((folder, of)) = left.pop() {
            let entries = match fs::read_dir(self.root.join(&folder)) {
                Ok(entries) => entries,
                Err(e) if folder == Path::new("") => return Err(e).context("listing the checkout"),
                Err(_) => {
                    self.close(&folder, true)?;
                    continue;
                }
            };
            if of != Of::Nothing {
                self.opened.insert(folder.clone());
            }
            for entry in entries.flatten() {
                if of != Of::Nothing {
                    self.entries_left = self.entries_left.checked_sub(1).with_context(|| {
                        format!("the folders the build reads in the checkout hold more than {MOST_ENTRIES} files")
                    })?;
                }
                let (from, name) = (entry.path(), entry.file_name());
                let path = folder.join(&name);
                let Ok(kind) = entry.file_type() else { continue };
                let is_header = is_header(&name.to_string_lossy());
                if name.eq_ignore_ascii_case(".git") {
                    // The tree has its own.
                    if folder != Path::new("") {
                        self.close(&path, from.is_dir())?;
                    }
                } else if kind.is_dir() {
                    let is_among = |folders: &BTreeSet<String>| path.to_str().is_none_or(|p| folders.contains(p));
                    let below = match of {
                        Of::Everything => Of::Everything,
                        Of::BesideTracked if is_among(base_folders) => Of::BesideTracked,
                        _ => Of::Nothing,
                    };
                    let is_held = is_among(&self.with_tracked);
                    if below == Of::Nothing {
                        if self.opened.contains(&path) || self.put.contains_key(&path) {
                            continue;
                        }
                        if !is_held && !is_folder(&self.tree.join(&path)) {
                            self.close(&path, true)?;
                            continue;
                        }
                    } else if !is_held && !self.folder(&path)? {
                        continue;
                    }
                    left.push((path, below));
                } else if self.is_tracked(&path) {
                    // The tree has it, if the revision does.
                } else if kind.is_symlink() {
                    match of {
                        // It leads nowhere in the build either.
                        _ if !from.exists() => {}
                        Of::Everything => self.link(&path)?,
                        Of::BesideTracked if is_header && from.is_file() => self.link(&path)?,
                        _ => self.close(&path, from.is_dir())?,
                    }
                } else if kind.is_file() && is_header && of != Of::Nothing {
                    self.copy(&path)?;
                } else {
                    self.close(&path, false)?;
                }
            }
        }
        Ok(())
    }

    fn is_tracked(&self, path: &Path) -> bool {
        path.to_str().is_some_and(|path| self.tracked.contains(path))
    }

    /// Makes `path` a folder of the tree in which files can be put. Not
    /// through a link: the revision can have one there. `false` when the
    /// revision has something else there, which is then closed.
    fn folder(&mut self, path: &Path) -> Result<bool> {
        for at in from_the_top(path) {
            let to = self.tree.join(&at);
            match self.put.get(&at) {
                Some(Put::Over | Put::Changed) => return Ok(false),
                Some(Put::Closed) => {
                    fs::remove_dir(&to)?;
                    self.put.remove(&at);
                }
                _ => {}
            }
            match to.symlink_metadata() {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    self.write_over(&at, true)?;
                    return Ok(false);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&to)?,
                // No file system takes the name.
                Err(_) => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Makes room for something at `path`. `None` when it is not to be put
    /// there: something is already, or the way there is closed.
    fn room(&mut self, path: &Path) -> Result<Option<PathBuf>> {
        if self.put.contains_key(path) || !self.folder(path.parent().unwrap_or(Path::new("")))? {
            return Ok(None);
        }
        Ok(Some(self.tree.join(path)))
    }

    /// Opens what was closed at `path`, a file or a link.
    fn reopen(&mut self, path: &Path) -> Result<()> {
        if self.put.get(path) == Some(&Put::Closed) {
            let to = self.tree.join(path);
            match is_folder(&to) {
                true => fs::remove_dir(&to)?,
                false => fs::remove_file(&to)?,
            }
            self.put.remove(path);
        }
        Ok(())
    }

    /// Puts something at `path` that is there and that nobody can open.
    fn close(&mut self, path: &Path, is_a_folder: bool) -> Result<()> {
        let Some(to) = self.room(path)? else { return Ok(()) };
        if to.symlink_metadata().is_err() {
            close(&to, is_a_folder)?;
            self.put.insert(path.to_path_buf(), Put::Closed);
        } else if !is_same(&self.root.join(path), &to) {
            self.write_over(path, is_a_folder)?;
        }
        Ok(())
    }

    /// Closes what the revision has at `path`.
    fn write_over(&mut self, path: &Path, is_a_folder: bool) -> Result<()> {
        let to = self.tree.join(path);
        match is_folder(&to) {
            true => fs::remove_dir_all(&to)?,
            false => fs::remove_file(&to)?,
        }
        close(&to, is_a_folder)?;
        self.put.insert(path.to_path_buf(), Put::Over);
        Ok(())
    }

    fn copy(&mut self, path: &Path) -> Result<()> {
        self.reopen(path)?;
        let from = self.root.join(path);
        let Ok(file) = File::open(&from) else { return self.close(path, false) };
        let Some(to) = self.room(path)? else { return Ok(()) };
        let written = file.metadata()?.modified()?.checked_sub(EARLIER).context("a file without a time")?;
        if to.symlink_metadata().is_ok() {
            if !is_same(&from, &to) {
                return self.write_over(path, false);
            }
            return Ok(File::options().append(true).open(&to)?.set_modified(written)?);
        }
        let first = self.copies.lock().unwrap_or_else(PoisonError::into_inner).get(path).cloned();
        let copied = match first.filter(|(first, _)| fs::hard_link(first, &to).is_ok()) {
            Some((_, size)) => size,
            None => {
                let mut copy = File::create_new(&to)?;
                let copied = io::copy(&mut file.take(self.bytes_left + 1), &mut copy)?;
                copy.set_modified(written)?;
                self.copies.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf(), (to, copied));
                copied
            }
        };
        self.put.insert(path.to_path_buf(), Put::Open);
        self.bytes_left = self.bytes_left.checked_sub(copied).with_context(|| {
            let most = MOST_BYTES >> 20;
            format!("the headers in the folders the build reads in the checkout take more than {most} MB")
        })?;
        Ok(())
    }

    /// Lays a link of the user's to what the tree has at the place it leads
    /// to: of a file git tracks, the revision's own. It is closed when it
    /// leads out of the checkout, but for the system's folders, or through a
    /// link that git tracks: the revision's can lead elsewhere.
    fn link(&mut self, path: &Path) -> Result<()> {
        self.reopen(path)?;
        let from = self.root.join(path);
        let real = follow_links(&from, &|link, _| match link.strip_prefix(&self.root) {
            Ok(link) if self.is_tracked(link) => bail!("git tracks it"),
            _ => Ok(()),
        });
        let Ok(real) = real else { return self.close(path, from.is_dir()) };
        let target = match real.strip_prefix(&self.root) {
            Ok(inside) if !is_in_git(inside) => {
                self.links.push((path.to_path_buf(), inside.to_path_buf()));
                let up = "../".repeat(path.components().count() - 1);
                Path::new(&up).join(if up.is_empty() && inside == Path::new("") { Path::new(".") } else { inside })
            }
            Err(_) if real.starts_with("/usr") => real,
            _ => return self.close(path, from.is_dir()),
        };
        let Some(to) = self.room(path)? else { return Ok(()) };
        if to.symlink_metadata().is_ok() {
            return match is_same(&from, &to) {
                true => Ok(()),
                false => self.write_over(path, from.is_dir()),
            };
        }
        link(&target, &to)?;
        self.put.insert(path.to_path_buf(), Put::Open);
        Ok(())
    }

    /// Closes the links that lead to nothing in the tree, or to another place:
    /// the revision lacks the file, or has a link on the way.
    fn close_loose_links(&mut self) -> Result<()> {
        for (path, target) in std::mem::take(&mut self.links) {
            if self.put.get(&path) != Some(&Put::Open) || self.is_reached(&target) {
                continue;
            }
            fs::remove_file(self.tree.join(&path))?;
            self.put.remove(&path);
            self.close(&path, self.root.join(&path).is_dir())?;
        }
        Ok(())
    }

    /// Whether a path leads to the same place in the tree as in the checkout,
    /// or to an error.
    fn is_reached(&self, path: &Path) -> bool {
        for at in from_the_top(path) {
            if matches!(self.put.get(&at), Some(Put::Closed | Put::Over | Put::Changed)) {
                return true;
            }
            if self.tree.join(&at).symlink_metadata().map_or(true, |meta| meta.is_symlink()) {
                return false;
            }
        }
        true
    }
}

/// `a`, `a/b` and `a/b/c` for `a/b/c`.
fn from_the_top(path: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> =
        path.ancestors().filter(|at| !at.as_os_str().is_empty()).map(Path::to_path_buf).collect();
    all.reverse();
    all
}

fn is_in_git(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Normal(name) if name == OsStr::new(".git")))
}

fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}

/// Whether two files hold the same, or two links say the same.
fn is_same(a: &Path, b: &Path) -> bool {
    let (Ok(of_a), Ok(of_b)) = (a.symlink_metadata(), b.symlink_metadata()) else { return false };
    if of_a.is_symlink() && of_b.is_symlink() {
        return fs::read_link(a).ok() == fs::read_link(b).ok();
    }
    if !of_a.is_file() || !of_b.is_file() || of_a.len() != of_b.len() {
        return false;
    }
    fs::read(a).is_ok_and(|a| fs::read(b).is_ok_and(|b| a == b))
}

/// Makes a file, or a folder, in which nothing can be read. The folder can be
/// listed, or it could not be removed.
fn close(at: &Path, is_a_folder: bool) -> Result<()> {
    match is_a_folder {
        true => fs::create_dir(at)?,
        false => drop(File::create_new(at)?),
    }
    Ok(allow(at, if is_a_folder { 0o400 } else { 0o000 })?)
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
