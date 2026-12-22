//! What a change takes on the disk once git has checked it out.
//!
//! A few kilobytes of commits can stand for any number of files, and git's
//! sizes are not the disk's. A folder and a submodule have none, and each
//! takes a block. An attribute has git write a file longer than it stores it,
//! and one line in `.gitattributes` does so to files the change does not
//! touch. So everything is counted here before any of it is written.

use std::collections::HashSet;

use anyhow::Result;

use crate::attributes::is_as_stored;
use crate::git::{ChangedFile, Repo};

/// What a file or a folder takes at least, and a file's size is a multiple of.
const BLOCK_BYTES: u64 = 4 << 10;

/// The attributes that make a file longer on its way to the disk.
const ATTRIBUTES: [&str; 3] = ["working-tree-encoding", "ident", "eol"];

/// UTF-32 writes four bytes for a letter. Of all the encodings glibc has,
/// with `//TRANSLIT` too, none writes more for each byte of UTF-8.
const WORST_ENCODING: u64 = 4;
/// `eol=crlf` on a file of empty lines.
const WORST_EOL: u64 = 2;
/// The mark an encoding can put before a file, or the escape after it.
const MARK_BYTES: u64 = 16;

/// How many times as long as in git a file may be on the disk.
fn growth(values: &[String], id: &str) -> u64 {
    let [encoding, ident, eol] = values else { return worst(id) };
    let encoding = if is_as_stored(encoding) { 1 } else { WORST_ENCODING };
    let ident = if ident == "set" { ident_growth(id) } else { 1 };
    encoding * ident * if eol == "crlf" { WORST_EOL } else { 1 }
}

/// `$Id$` becomes `$Id: <the blob's id> $`.
fn ident_growth(id: &str) -> u64 {
    ("$Id:  $".len() + id.len()).div_ceil("$Id$".len()) as u64
}

fn worst(id: &str) -> u64 {
    WORST_ENCODING * WORST_EOL * ident_growth(id)
}

/// The whole blocks a file of `size` bytes in git takes, in bytes.
fn on_disk(size: Option<u64>, growth: u64) -> u64 {
    let size = size.unwrap_or(0).saturating_mul(growth);
    let mark = if growth > 1 { MARK_BYTES } else { 0 };
    size.saturating_add(mark).div_ceil(BLOCK_BYTES).max(1).saturating_mul(BLOCK_BYTES)
}

/// The most that the change from `base` to `head`, with its `entries`, can
/// take on the disk, when that is more than `cap` bytes. The rest of the
/// checkout is the project's own and is not counted.
pub fn over(repo: &Repo, [base, head]: [&str; 2], entries: &[ChangedFile], cap: u64) -> Result<Option<u64>> {
    let mut sides: Vec<_> = entries.iter().map(|entry| &entry.new).filter(|side| side.is_there()).collect();
    sides.sort_by(|a, b| a.path.cmp(&b.path));
    let submodules = sides.iter().filter(|side| side.is_submodule()).count() as u64;
    let folders = folders(sides.iter().map(|side| (side.path.as_str(), side.utf8_path)));
    let empty = folders.saturating_add(submodules).saturating_mul(BLOCK_BYTES);

    // Only the changed files are asked for their size, not every file: a
    // partial clone would fetch them one by one.
    let files: Vec<_> = sides.into_iter().filter(|side| !side.is_submodule()).collect();
    let ids: Vec<&str> = files.iter().map(|side| side.id.as_str()).collect();
    let sizes = repo.sizes(&ids)?;
    let total = |growths: &[u64]| {
        let files = sizes.iter().zip(growths).map(|(size, growth)| on_disk(*size, *growth));
        files.fold(empty, u64::saturating_add)
    };
    // The attributes of a revision take an index of all of it, so they are
    // read only where they can matter.
    let mut growths: Vec<u64> = ids.iter().map(|id| worst(id)).collect();
    if total(&growths) > cap {
        let paths: Vec<Vec<u8>> = files.iter().map(|side| side.path.clone().into_bytes()).collect();
        // Where git cannot say, the worst stands: a change can also bring more
        // names than an index may hold here.
        let values = repo.attributes(head, &paths, &ATTRIBUTES).unwrap_or_default();
        for ((known, side), values) in growths.iter_mut().zip(&files).zip(&values) {
            // A path that is not UTF-8 was asked about by another name.
            if side.utf8_path {
                *known = growth(values, &side.id);
            }
        }
    }
    let mut bytes = total(&growths);
    if entries.iter().any(|entry| entry.new.path.rsplit('/').next() == Some(".gitattributes")) {
        let changed: HashSet<&[u8]> = files.iter().map(|side| side.path.as_bytes()).collect();
        bytes = bytes.saturating_add(rewritten(repo, base, head, &changed)?);
    }
    Ok((bytes > cap).then_some(bytes))
}

/// What the files outside `changed` take that git writes longer in `head`
/// than in `base`: only their attributes changed.
fn rewritten(repo: &Repo, base: &str, head: &str, changed: &HashSet<&[u8]>) -> Result<u64> {
    let (paths, ids): (Vec<Vec<u8>>, Vec<String>) =
        repo.blobs_at(head)?.into_iter().filter(|(path, _)| !changed.contains(path.as_slice())).unzip();
    let [before, after] = [base, head].map(|rev| repo.attributes(rev, &paths, &ATTRIBUTES).unwrap_or_default());
    let grows = |k: usize, id: &str| {
        let old = before.get(k).map_or(1, |values| growth(values, id));
        let new = after.get(k).map_or_else(|| worst(id), |values| growth(values, id));
        (new > old).then_some(new)
    };
    let longer: Vec<(&str, u64)> =
        ids.iter().enumerate().filter_map(|(k, id)| Some((id.as_str(), grows(k, id)?))).collect();
    let sizes = repo.sizes(&longer.iter().map(|(id, _)| *id).collect::<Vec<_>>())?;
    Ok(sizes.into_iter().zip(&longer).map(|(size, (_, growth))| on_disk(size, *growth)).fold(0, u64::saturating_add))
}

/// How many folders hold `paths`, which are sorted, so that those in one
/// folder stand together. A path that is not UTF-8 is known by a name others
/// may share, so its folders all count.
fn folders<'a>(paths: impl Iterator<Item = (&'a str, bool)>) -> u64 {
    let mut before = "";
    let mut count = 0;
    for (path, is_utf8) in paths {
        let all = path.matches('/').count();
        let shared = if is_utf8 { shared_folders(before, path) } else { 0 };
        count += (all - shared) as u64;
        if is_utf8 {
            before = path;
        }
    }
    count
}

/// How many folders two paths have in common.
fn shared_folders(a: &str, b: &str) -> usize {
    let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b);
    same.filter(|(byte, _)| *byte == b'/').count()
}
