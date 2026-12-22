//! The changed paths that nothing else in a check speaks of.
//!
//! C can include any file, a submodule's pointer is one path that stands for
//! a whole tree, and so is a link to a folder. A range that changes only
//! such a path must not read as one that changes nothing, so every changed
//! path ends in the receipt: compared, named with a reason, or, where shipm
//! does not read it as C, with [`FileKind::Other`]'s, which the report counts in
//! one line. None of it changes an outcome.

use std::collections::BTreeSet;

use crate::build::is_header;
use crate::buildfiles::{self, is_build_file};
use crate::git::ChangedFile;
use crate::receipt::{FunctionReceipt, FunctionRef, UncheckedFile};

const LINK: &str = "a changed symbolic link; what it leads to, which can be a whole folder, was not looked at";
const SUBMODULE: &str = "a changed submodule; the files it brings were not looked at";
const OUTSIDE: &str =
    "no function in it changed; a change outside them (a macro, a global variable, a type, a comment) \
                       is not traced to the functions that use it";
/// Short: a receipt can hold it thousands of times.
const OTHER: &str = "not read as C";

/// What an unchecked file is, as the report's first line counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A `.c` file or an attributes file, with a reason of its own.
    File,
    Build,
    Submodule,
    Link,
    /// A `.c` file that changed outside its functions only.
    Outside,
    /// A document, a script, a table: whatever is none of the others.
    Other,
}

impl FileKind {
    pub fn of(file: &UncheckedFile) -> FileKind {
        match file.reason.as_str() {
            LINK => FileKind::Link,
            SUBMODULE => FileKind::Submodule,
            OUTSIDE => FileKind::Outside,
            OTHER => FileKind::Other,
            _ if is_build_file(&file.path) => FileKind::Build,
            _ => FileKind::File,
        }
    }
}

/// The changed headers among `entries`. A link or a submodule with a
/// header's name is what it is, and not one of them.
pub fn headers(entries: &[ChangedFile]) -> Vec<String> {
    let plain = entries.iter().filter(|f| f.old.special().is_none() && f.new.special().is_none());
    plain.map(|f| &f.new.path).filter(|path| is_header(path)).cloned().collect()
}

/// Every path the range changes (`entries`) that is not in `named` and not one of
/// `c_files`, with what it is.
pub fn changed(entries: &[ChangedFile], c_files: &[ChangedFile], named: &BTreeSet<String>) -> Vec<UncheckedFile> {
    let c_paths: BTreeSet<&str> = c_files.iter().flat_map(|f| [f.old.path.as_str(), f.new.path.as_str()]).collect();
    let mut out = Vec::new();
    for file in entries {
        let path = file.new.path.clone();
        if named.contains(&path) || c_paths.contains(path.as_str()) {
            continue;
        }
        // What it is comes before what it is called: a submodule can be
        // named `build`.
        let sides = [&file.old, &file.new];
        let reason = if sides.iter().any(|s| s.is_submodule()) {
            SUBMODULE
        } else if sides.iter().any(|s| s.is_link()) {
            LINK
        } else if is_build_file(&path) {
            buildfiles::NOTE
        } else {
            OTHER
        };
        out.push(UncheckedFile { path, reason: reason.into() });
    }
    out
}

/// The changed `.c` files that neither a function nor `named` speaks of.
pub fn outside_functions(
    c_files: &[ChangedFile],
    compared: &[FunctionReceipt],
    listed: [&[FunctionRef]; 2],
    named: &BTreeSet<String>,
) -> Vec<UncheckedFile> {
    let with_function: BTreeSet<&str> =
        compared.iter().map(|f| f.path.as_str()).chain(listed.into_iter().flatten().map(|f| f.path.as_str())).collect();
    let spoken_of = |path: &str| with_function.contains(path) || named.contains(path);
    let silent = c_files.iter().filter(|f| !spoken_of(&f.new.path) && !spoken_of(&f.old.path));
    silent.map(|f| UncheckedFile { path: f.new.path.clone(), reason: OUTSIDE.into() }).collect()
}
