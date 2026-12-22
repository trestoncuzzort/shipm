//! Which functions of a file a pull request changes.
//!
//! The answer comes from what the compiler sees: both revisions of the file
//! are preprocessed, and a function is changed when its definition differs
//! token for token between the two units, or when something it reaches there
//! does: a function it calls, a variable, a type, an enumerator (see
//! [`crate::uses`]). That finds the users of a changed macro, wherever the
//! macro is defined, and functions the source text hides from the parser.
//! What the diff says is kept beside it: a function whose lines changed is
//! listed too, with its code the same or not compiled at all, and it is all
//! there is when a revision cannot be preprocessed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::model::{CFunction, ChangedFunction, FileChange, FunctionChange, LineRange};
use crate::parsed::ParsedUnit;
use crate::probe;
use crate::uses::{code, spread, Differs, Spread};

/// The functions of one file that the change touches as its text shows it,
/// sorted by name. `old` and `new` are the functions each revision writes.
///
/// A function in both revisions is `Modified` when a changed old line falls
/// inside its old definition or a changed new line inside its new one, and
/// `NoTokenChange` when those changes left its tokens as they were. A
/// function in only one revision is `Added` or `Removed`.
pub fn changed_in_text(fc: &FileChange, old: &[CFunction], new: &[CFunction]) -> Vec<ChangedFunction> {
    let old = by_name(old);
    let new = by_name(new);
    let names: BTreeSet<&str> = old.keys().chain(new.keys()).copied().collect();

    let mut out = Vec::new();
    for name in names {
        let change = match (old.get(name), new.get(name)) {
            (Some(_), None) => FunctionChange::Removed,
            (None, Some(_)) => FunctionChange::Added,
            (Some(o), Some(n)) if touches(o, &fc.old_ranges) || touches(n, &fc.new_ranges) => {
                match hashes(o) == hashes(n) {
                    true => FunctionChange::NoTokenChange,
                    false => FunctionChange::Modified,
                }
            }
            _ => continue,
        };
        out.push(entry(fc, name, change));
    }
    out
}

fn entry(fc: &FileChange, name: &str, change: FunctionChange) -> ChangedFunction {
    let path = if change == FunctionChange::Removed { &fc.old_path } else { &fc.path };
    ChangedFunction { path: path.clone(), name: name.to_string(), change, distance: 0, why: None }
}

/// Definitions grouped by name; a name defined twice (in different
/// preprocessor branches) keeps every definition.
fn by_name(fns: &[CFunction]) -> BTreeMap<&str, Vec<&CFunction>> {
    let mut map: BTreeMap<&str, Vec<&CFunction>> = BTreeMap::new();
    for f in fns {
        map.entry(&f.name).or_default().push(f);
    }
    map
}

/// Whether a range falls inside a definition. The ranges are a diff's, in
/// order and apart, so the first one not before the definition decides.
fn touches(defs: &[&CFunction], ranges: &[LineRange]) -> bool {
    defs.iter().any(|f| {
        let next = ranges.partition_point(|r| r.end < f.start_line);
        ranges.get(next).is_some_and(|r| r.start <= f.end_line)
    })
}

fn hashes<'a>(defs: &[&'a CFunction]) -> Vec<&'a str> {
    defs.iter().map(|f| f.token_hash.as_str()).collect()
}

/// One revision of a file.
pub struct Version<'a> {
    pub path: &'a str,
    /// The functions its text writes.
    pub written: &'a [CFunction],
    /// What the compiler sees; `None` when this revision has no such file.
    pub unit: Option<&'a ParsedUnit>,
}

/// What decides, read once from a [`Version`].
struct Seen<'a> {
    /// The functions the text writes.
    written: BTreeMap<&'a str, Vec<&'a CFunction>>,
    /// Each function of the unit, as its code and what in it depends on a
    /// value only a check has.
    compiled: BTreeMap<&'a str, Vec<(String, Option<&'a String>)>>,
    /// The unit's functions that come from this file and not from a header,
    /// by the line each starts at. Not for a verdict: the code under check
    /// can name any file as its source.
    own: BTreeSet<(u32, &'a str)>,
    /// Those of them whose lines the diff touches. Not for a verdict either.
    in_diff: HashSet<&'a str>,
}

impl<'a> Seen<'a> {
    fn new(version: &Version<'a>, ranges: &[LineRange]) -> Seen<'a> {
        let mut seen = Seen {
            written: by_name(version.written),
            compiled: BTreeMap::new(),
            own: BTreeSet::new(),
            in_diff: HashSet::new(),
        };
        let Some(unit) = version.unit else { return seen };
        let (mut line, mut at) = (1, 0);
        for d in unit.definitions.iter().flatten() {
            line += unit.unit.text()[at..d.span.start].matches('\n').count() as u32;
            at = d.span.start;
            let last = line + unit.unit.text()[d.span.clone()].matches('\n').count() as u32;
            let here = |line| unit.origins.at(line).filter(|(file, _)| is_file(file, version.path)).map(|(_, at)| at);
            if let Some(start) = here(line) {
                seen.own.insert((start, &d.name));
                let end = here(last).unwrap_or(start);
                let next = ranges.partition_point(|r| r.end < start);
                if ranges.get(next).is_some_and(|r| r.start <= end) {
                    seen.in_diff.insert(&d.name);
                }
            }
            // What only hands its file's name on does not change with it.
            let reason = unit.probe.reason(&d.name);
            let code = code(unit, reason.is_none().then_some(version.path), &d.span);
            seen.compiled.entry(&d.name).or_default().push((code, reason));
        }
        seen
    }

    /// The functions that are this file's own, as its text or its unit says.
    fn own_names(&self) -> HashSet<&'a str> {
        self.written.keys().copied().chain(self.own.iter().map(|(_, name)| *name)).collect()
    }

    /// The functions the compiler sees where the text writes the changed
    /// ones it calls `name`: a macro can make the name (`TEST(foo) { ... }`).
    fn made_by(&self, name: &str, ranges: &[LineRange]) -> Vec<&'a str> {
        let written = self.written.get(name).into_iter().flatten().filter(|f| touches(&[f], ranges));
        let made = written.flat_map(|f| self.own.range((f.start_line, "")..(f.end_line.saturating_add(1), "")));
        made.map(|(_, name)| *name).collect()
    }
}

/// Whether `named`, from a line marker, is the file at `path`: a name that
/// starts like an option is handed to gcc as `./-x.c`.
pub fn is_file(named: &str, path: &str) -> bool {
    named.strip_prefix("./").unwrap_or(named) == path
}

/// What a change to one file does to its functions.
#[derive(Debug, Default)]
pub struct Changes {
    /// The functions it reaches, in the order to compare them in.
    pub functions: Vec<ChangedFunction>,
    /// The variables that may start with another value in the new version.
    pub starts: BTreeSet<String>,
    /// Variables other files can use that changed and that no function of the
    /// file uses.
    pub unused: BTreeSet<String>,
    /// The words of the assembler code outside every function that changed.
    pub assembly: BTreeSet<String>,
    /// What differs itself, and not through what it uses.
    pub differs: Differs,
}

/// The functions of one file that the change reaches: those whose code
/// differs between the units, those that reach something that differs, and
/// those of `text` ([`changed_in_text`]). They come in the order to compare
/// them in, so that what time runs out on is what is farthest from the
/// change: first those whose own code changed, the ones the diff touches
/// before the rest, then the others, nearest first.
///
/// `NoTokenChange` stays only where nothing the function reaches inside its
/// unit differs either. A function that both texts write and one unit lacks
/// is `Modified`: it cannot be compared, and its name alone would read as an
/// addition or a removal.
pub fn changed_in_units(fc: &FileChange, text: &[ChangedFunction], old: &Version, new: &Version) -> Changes {
    let (before, after) = (Seen::new(old, &fc.old_ranges), Seen::new(new, &fc.new_ranges));
    let mut touched: HashMap<&str, FunctionChange> = HashMap::new();
    for c in text {
        let name = c.name.as_str();
        let mut made = Vec::new();
        if !before.compiled.contains_key(name) && !after.compiled.contains_key(name) {
            made = before.made_by(name, &fc.old_ranges);
            made.extend(after.made_by(name, &fc.new_ranges));
        }
        if made.is_empty() {
            made.push(name);
        }
        for name in made {
            let change_so_far = touched.entry(name).or_insert(c.change);
            if *change_so_far == FunctionChange::NoTokenChange {
                *change_so_far = c.change;
            }
        }
    }
    let (own_before, own_after) = (before.own_names(), after.own_names());
    let names: BTreeSet<&str> =
        before.compiled.keys().chain(after.compiled.keys()).chain(touched.keys()).copied().collect();
    let Spread { functions: reached, starts, unused, assembly, differs } = match (old.unit, new.unit) {
        (Some(o), Some(n)) => spread((o, old.path), (n, new.path)),
        _ => Spread::default(),
    };

    let mut out = Vec::new();
    for name in names {
        let in_text = touched.get(name).copied();
        let (mut distance, mut why) = (0, None);
        let change = match (before.compiled.get(name), after.compiled.get(name)) {
            (Some(o), Some(n)) if o != n => {
                let shown = in_text.is_some() || before.in_diff.contains(name) || after.in_diff.contains(name);
                why = (!shown).then(|| "its code changed through a macro or a header".to_string());
                FunctionChange::Modified
            }
            (Some(_), Some(_)) => match (in_text, reached.get(name)) {
                (Some(FunctionChange::Modified), _) => FunctionChange::Modified,
                (_, Some(way)) => {
                    (distance, why) = (way.distance, Some(way.why.clone()));
                    FunctionChange::Modified
                }
                (Some(FunctionChange::NoTokenChange), None) => {
                    let (Some(o), Some(n)) = (old.unit, new.unit) else { continue };
                    match probe::depends(name, o, n) {
                        Some(_) => FunctionChange::Modified,
                        None => FunctionChange::NoTokenChange,
                    }
                }
                // Moved between the file and a header, or written out where
                // a macro made it.
                _ => continue,
            },
            (None, None) if in_text.is_none() => continue,
            _ if before.written.contains_key(name) && after.written.contains_key(name) => FunctionChange::Modified,
            (Some(_), None) if own_before.contains(name) => FunctionChange::Removed,
            (None, Some(_)) if own_after.contains(name) => FunctionChange::Added,
            (None, None) => in_text.unwrap_or(FunctionChange::Modified),
            // A header's function, there because the header is.
            _ => continue,
        };
        out.push(ChangedFunction { distance, why, ..entry(fc, name, change) });
    }
    out.sort_by_key(|c| (c.distance, !touched.contains_key(c.name.as_str())));
    Changes { functions: out, starts, unused, assembly, differs }
}
