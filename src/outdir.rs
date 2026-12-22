//! The folder results are written to.
//!
//! It is often inside a checkout of the pull request (`out` is the default),
//! and a pull request can commit a symbolic link under any name:
//! `out/report.md`, a folder under `out/`, or `out` itself. Written through,
//! it would replace any file its reader can write. So nothing here is
//! written through a link.

use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

pub struct OutDir {
    dir: PathBuf,
}

impl OutDir {
    /// `dir`, which need not exist yet. It is refused when it is a link, or
    /// is reached through a link that a checkout holds. A link further up,
    /// outside every checkout, is the user's own.
    pub fn at(dir: &Path) -> Result<OutDir> {
        refuse_links(dir)?;
        Ok(OutDir { dir: dir.to_path_buf() })
    }

    /// Refuses `file`, a path below the folder, when a link is on its way or
    /// in its place.
    pub fn check(&self, file: impl AsRef<Path>) -> Result<()> {
        let mut at = refuse_links(&self.dir)?;
        for part in file.as_ref().components() {
            let Component::Normal(name) = part else {
                bail!("{} is not a path inside {}", file.as_ref().display(), self.dir.display());
            };
            at.push(name);
            if is_link(&at) {
                return Err(refusal(&at));
            }
        }
        Ok(())
    }

    /// Opens `file` for writing, empty, and makes the folders on its way.
    pub fn create(&self, file: impl AsRef<Path>) -> Result<fs::File> {
        self.check(&file)?;
        let path = self.dir.join(file);
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::File::create(&path))
            .with_context(|| format!("writing {}", path.display()))
    }

    pub fn write(&self, file: impl AsRef<Path>, text: impl AsRef<[u8]>) -> Result<()> {
        let name = self.dir.join(&file);
        self.create(file)?.write_all(text.as_ref()).with_context(|| format!("writing {}", name.display()))
    }
}

/// Writes one file by its own path, under the same rule.
pub fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    let name = path.file_name().with_context(|| format!("{} names no file", path.display()))?;
    OutDir::at(path.parent().unwrap_or(Path::new("")))?.write(name, text)
}

/// Where `dir` is, with the user's own links followed.
fn refuse_links(dir: &Path) -> Result<PathBuf> {
    // The system gives the current folder without links in it.
    let mut at = if dir.is_absolute() { PathBuf::new() } else { env::current_dir().context("the current folder")? };
    let mut parts = dir.components().peekable();
    while let Some(part) = parts.next() {
        match part {
            Component::Prefix(_) | Component::RootDir => at.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                at.pop();
            }
            Component::Normal(name) => {
                let in_checkout = at.ancestors().any(|above| above.join(".git").symlink_metadata().is_ok());
                at.push(name);
                if is_link(&at) {
                    if in_checkout || parts.peek().is_none() {
                        return Err(refusal(&at));
                    }
                    at = at.canonicalize().with_context(|| format!("following {}", at.display()))?;
                }
            }
        }
    }
    Ok(at)
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_symlink())
}

fn refusal(link: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "{} is a symbolic link, and shipm writes no result through one: a pull request can commit it, to have \
         another file written over. Remove it, or have the results written elsewhere",
        link.display()
    )
}
