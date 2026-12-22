//! Files that git writes to disk with other text than it stores.
//!
//! `.gitattributes` can have a checkout re-encode a file
//! (`working-tree-encoding`), put the blob's id into it (`ident`), or send
//! it through a program the user configured (`filter`). With the encoding
//! `ASCII//TRANSLIT` a lookalike of `*/` inside a comment ends the comment,
//! in every checkout and in no blob. Parts of a check read blobs, others a
//! checkout, and no filter runs in one. So nothing is `same` in such a file,
//! and the file is named. An attributes file that changes is named too: it
//! can do this to a file the pull request does not touch.
//!
//! Line endings (`text`, `eol`) are left alone: gcc reads both alike.

use std::collections::BTreeMap;

use anyhow::Result;

use crate::build::is_header;
use crate::git::{ChangedFile, Repo};
use crate::model::{ChangeStatus, Outcome};
use crate::receipt::UncheckedFile;
use crate::text::shorten;

const ATTRIBUTES: [&str; 3] = ["working-tree-encoding", "filter", "ident"];
/// How many files an attributes file's note names.
const NAMED: usize = 3;
/// Read to look for `$Id`; a larger file counts as holding it.
const IDENT_CAP_BYTES: u64 = 32 << 20;

/// The changed `.c` files that are not on disk what they are in git, and the
/// changed attributes files.
#[derive(Debug, Default)]
pub struct Rewritten {
    /// By the path in the head revision: what git does to the file.
    files: BTreeMap<String, String>,
    /// Attributes files, each with its note.
    sources: Vec<UncheckedFile>,
}

impl Rewritten {
    /// Reads the attributes `files`, the changed `.c` files, have at both
    /// revisions. When git cannot say, every one of them counts.
    pub fn read(repo: &Repo, base: &str, head: &str, files: &[ChangedFile]) -> Result<Rewritten> {
        let mut sources = repo.changed_paths(base, head)?;
        sources.retain(|p| is_attributes_file(p));
        Ok(Rewritten::ask(repo, [base, head], files, &sources).unwrap_or_else(|e| {
            let why = shorten(&format!("its attributes could not be read: {e:#}"));
            let note = |path: String| UncheckedFile { path, reason: format!("a changed attributes file; {why}") };
            Rewritten {
                files: files.iter().map(|f| (f.new.path.clone(), why.clone())).collect(),
                sources: sources.into_iter().map(note).collect(),
            }
        }))
    }

    fn ask(repo: &Repo, revisions: [&str; 2], files: &[ChangedFile], sources: &[String]) -> Result<Rewritten> {
        if files.is_empty() && sources.is_empty() {
            return Ok(Rewritten::default());
        }
        // Asked by name in both revisions, whether the file is there or not.
        let c_file = |p: &Vec<u8>| p.ends_with(b".c") || is_header(&String::from_utf8_lossy(p));
        let tracked = if sources.is_empty() { Vec::new() } else { repo.files_at(revisions[1])? };
        let tracked: Vec<Vec<u8>> = tracked.into_iter().filter(c_file).collect();
        let mut effects = Vec::new();
        for (revision, old) in revisions.into_iter().zip([true, false]) {
            let side = |f: &ChangedFile| if old { f.old.path.clone() } else { f.new.path.clone() };
            let mut paths: Vec<Vec<u8>> = files.iter().map(|f| side(f).into_bytes()).collect();
            paths.extend(tracked.iter().cloned());
            let values = repo.attributes(revision, &paths, &ATTRIBUTES)?;
            effects.push(values.iter().map(|v| Effect::of(v)).collect::<Vec<_>>());
        }

        let mut out = Rewritten::default();
        for (k, file) in files.iter().enumerate() {
            let sides = [(ChangeStatus::Added, &file.old, 0), (ChangeStatus::Deleted, &file.new, 1)];
            let there = sides.into_iter().filter(|(without, _, _)| file.status != *without);
            // The head's when both are rewritten.
            let how = there.rev().find_map(|(_, side, revision)| {
                effects[revision][k].on(|| {
                    let bytes = repo.blob(&side.id, IDENT_CAP_BYTES);
                    bytes.map_or(true, |b| b.windows(3).any(|w| w == b"$Id"))
                })
            });
            if let Some(how) = how {
                let what = format!("git writes it to disk with other text than it stores ({how})");
                out.files.insert(file.new.path.clone(), what);
            }
        }
        for source in sources {
            let folder = source.strip_suffix(".gitattributes").unwrap_or_default().as_bytes();
            let other = |k: &usize| effects[0][files.len() + k] != effects[1][files.len() + k];
            let hit: Vec<String> = (0..tracked.len())
                .filter(|k| tracked[*k].starts_with(folder) && other(k))
                .map(|k| String::from_utf8_lossy(&tracked[k]).into_owned())
                .collect();
            let more = hit.len().saturating_sub(NAMED);
            let mut names = hit[..hit.len() - more].join(", ");
            if more > 0 {
                names += &format!(" and {more} more");
            }
            let does = match hit.is_empty() {
                true => "it changes what git writes to disk for no C file or header here".to_string(),
                false => format!("it changes what git writes to disk for {names}, which was not checked"),
            };
            out.sources.push(UncheckedFile {
                path: source.clone(),
                reason: shorten(&format!("a changed attributes file; {does}")),
            });
        }
        Ok(out)
    }

    /// Turns a `same` for a function of the file at `path` into `unknown`
    /// when git rewrites the file, and says whether it did.
    pub fn hold_back(&self, path: &str, outcome: &mut Outcome) -> bool {
        let Some(how) = self.files.get(path).filter(|_| matches!(outcome, Outcome::Same { .. })) else { return false };
        *outcome = Outcome::Unknown { reason: format!("no difference found, but {how}") };
        true
    }

    /// What the report names: the attributes files, and the rewritten files
    /// that `wanted` keeps.
    pub fn unchecked(self, wanted: impl Fn(&str) -> bool) -> Vec<UncheckedFile> {
        let files = self.files.into_iter().filter(|(path, _)| wanted(path));
        let note = |how: String| format!("{how}, so a function changed there may not be listed");
        let files = files.map(|(path, how)| UncheckedFile { path, reason: note(how) });
        self.sources.into_iter().chain(files).collect()
    }
}

pub fn is_attributes_file(path: &str) -> bool {
    path.rsplit('/').next() == Some(".gitattributes")
}

/// Whether a file with this `working-tree-encoding` keeps its text. git leaves
/// UTF-8 as it is, and stops at an encoding that is only set or unset, so
/// those count as another.
pub fn is_as_stored(encoding: &str) -> bool {
    ["", "unspecified", "utf-8", "utf8"].contains(&encoding.to_ascii_lowercase().as_str())
}

/// What the attributes of one file have a checkout do to it.
#[derive(Debug, PartialEq, Eq)]
struct Effect {
    /// The encoding or the filter, as written in an attributes file.
    always: Option<String>,
    /// `$Id$` is filled in.
    ident: bool,
}

impl Effect {
    /// From the values of [`ATTRIBUTES`], as `git check-attr` prints them.
    fn of(values: &[String]) -> Effect {
        let [encoding, filter, ident] = values else { return Effect { always: None, ident: false } };
        let as_stored = is_as_stored(encoding);
        let filtered = !["", "unspecified", "unset"].contains(&filter.as_str());
        let always = match (as_stored, filtered) {
            (false, _) => Some(format!("working-tree-encoding={encoding}")),
            (true, true) => Some(format!("filter={filter}")),
            (true, false) => None,
        };
        Effect { always, ident: ident == "set" }
    }

    /// What is done to a file; `has_id` is asked whether it holds `$Id`.
    fn on(&self, has_id: impl FnOnce() -> bool) -> Option<String> {
        self.always.clone().or_else(|| (self.ident && has_id()).then(|| "ident".to_string()))
    }
}
