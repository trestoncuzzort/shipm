//! Maps a file's changed line ranges to the C functions they touch.

use std::collections::BTreeMap;

use anyhow::Result;

use crate::cfuncs::functions;
use crate::model::{CFunction, ChangedFunction, FileChange, FunctionChange, LineRange};

/// The functions of one file that the change touches, sorted by name.
///
/// A function in both revisions is `Modified` when a changed old line falls
/// inside its old definition or a changed new line inside its new one, and
/// `NoTokenChange` when those changes left its tokens as they were. A
/// function in only one revision is `Added` or `Removed`. Changes outside
/// every function (macros, globals, types) are not reported here.
pub fn changed_functions(
    fc: &FileChange,
    old_src: Option<&str>,
    new_src: Option<&str>,
) -> Result<Vec<ChangedFunction>> {
    let old = by_name(old_src.map(functions).transpose()?.unwrap_or_default());
    let new = by_name(new_src.map(functions).transpose()?.unwrap_or_default());

    let mut names: Vec<&String> = old.keys().chain(new.keys()).collect();
    names.sort();
    names.dedup();

    let mut out = Vec::new();
    for name in names {
        let change = match (old.get(name), new.get(name)) {
            (Some(_), None) => Some(FunctionChange::Removed),
            (None, Some(_)) => Some(FunctionChange::Added),
            (Some(o), Some(n)) => {
                let touched = touches(o, &fc.old_ranges) || touches(n, &fc.new_ranges);
                if !touched {
                    None
                } else if hashes(o) == hashes(n) {
                    Some(FunctionChange::NoTokenChange)
                } else {
                    Some(FunctionChange::Modified)
                }
            }
            (None, None) => None,
        };
        if let Some(change) = change {
            let path = if change == FunctionChange::Removed { &fc.old_path } else { &fc.path };
            out.push(ChangedFunction { path: path.clone(), name: name.clone(), change });
        }
    }
    Ok(out)
}

/// Definitions grouped by name; a name defined twice (in different
/// preprocessor branches) keeps every definition.
fn by_name(fns: Vec<CFunction>) -> BTreeMap<String, Vec<CFunction>> {
    let mut map: BTreeMap<String, Vec<CFunction>> = BTreeMap::new();
    for f in fns {
        map.entry(f.name.clone()).or_default().push(f);
    }
    map
}

/// Whether a range falls inside a definition. The ranges are a diff's, in
/// order and apart, so the first one not before the definition decides.
fn touches(defs: &[CFunction], ranges: &[LineRange]) -> bool {
    defs.iter().any(|f| {
        let next = ranges.partition_point(|r| r.end < f.start_line);
        ranges.get(next).is_some_and(|r| r.start <= f.end_line)
    })
}

fn hashes(defs: &[CFunction]) -> Vec<&str> {
    defs.iter().map(|f| f.token_hash.as_str()).collect()
}
