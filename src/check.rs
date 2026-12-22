//! `shipm check`: from a range of commits to a receipt.
//!
//! For each C function the range changes: preprocess its file at both
//! revisions (inside the sandbox), rename what each unit defines so the two
//! link side by side, append the harness and the stand-ins to the new unit,
//! audit the linked program, run CBMC on it, run each version as a program of
//! its own on the inputs it proposes, and decide by what the two programs do.
//! After a `same`, CBMC is asked once more, for the changed lines no input
//! reached.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::asbuilt::{self, BuildMacros, Texts};
use crate::attributes::Rewritten;
use crate::audit::{self, Function, Known, Names};
use crate::behind::Behind;
use crate::build::{self, BuildInfo, CompileDb, Preprocessed, Preprocessor, Values};
use crate::cbmc::{self, CbmcResult, Status};
use crate::cfuncs::{functions, unread_lines};
use crate::changed::changed_functions;
use crate::ctypes::{global_kind, global_type, GlobalKind, Kind};
use crate::diffparse::parse_unified_zero;
use crate::endings::{self, Ending, Version, ENDINGS};
use crate::flags::{another_compiler, Flags};
use crate::git::{ChangedFile, CheckoutFiles, Repo, TempWorktree};
use crate::harness::{self, Bounds, Global, Plan};
use crate::model::{
    CFunction, ChangeStatus, ChangedFunction, FileChange, FunctionChange, InputValue, LineRange, Outcome, Unsupported,
};
use crate::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};
use crate::others;
use crate::parsed::ParsedUnit;
use crate::probe::{self, Probe};
use crate::reach::{self, Questions};
use crate::receipt::{
    FunctionReceipt, FunctionRef, Parameter, Receipt, StandInTypes, Tools, UncheckedFile, LIMITS, SCHEMA,
};
use crate::rename::Unit;
use crate::replay::{self, Programs, Side};
use crate::report::outcome_word;
use crate::stubs::{self, StandIns};
use crate::text::{self, log_line, shorten, without_program_folders, without_temp_names};
use crate::tools::{Toolchain, PINNED_CBMC};
use crate::verdict::{deepen, settle, unwind_schedule, Replay};

/// The largest source file that is read. The largest hand-kept C files are
/// a few megabytes, and SQLite's single-file build is about nine.
const SOURCE_CAP_BYTES: u64 = 32 << 20;
/// How long after the run cap files are still read, to name the functions
/// that were not compared. Reading an ordinary file takes milliseconds.
const NAMING_GRACE: Duration = Duration::from_secs(60);
const PREPROCESS_CAP: Duration = Duration::from_secs(120);
const REPLAY_BUILD_CAP: Duration = Duration::from_secs(120);
/// Both versions of `main` are checked under other names.
const MAIN_ENDS_OPEN: &str = "main may end without a return statement, which returns 0 from main only, and the check \
                              runs it under another name: end it with return 0;";
/// A check of the harness that must fail held, so the rest says nothing.
pub const NEVER_STARTED: &str =
    "a constructor in the code, which runs before main, ends the program or loops past the \
                             unwind bound, so the model checker never reaches the function";
/// The replay's memory cap, as CBMC's: a replay that reaches it is not a
/// finding.
const REPLAY_MEMORY_CAP_MB: u64 = 4096;

#[derive(Debug, Clone)]
pub struct Options {
    pub repo: PathBuf,
    /// `BASE..HEAD`.
    pub range: String,
    pub compile_commands: Option<PathBuf>,
    pub cflags: Option<String>,
    /// The compiler that preprocesses and builds the replay, in place of
    /// `gcc` from `PATH`; it must read and write gcc's dialect.
    pub cc: Option<PathBuf>,
    pub bounds: Bounds,
    /// Wall-clock cap for the model checker on one function.
    pub time_cap: Duration,
    /// Wall-clock cap for the whole run: functions not started by then are
    /// `unknown: run cap`.
    pub run_cap: Duration,
    /// Compare only this function; the receipt leaves the range's other
    /// changes out.
    pub only: Option<FunctionRef>,
}

/// A finished check: the receipt, and the harness (with its stand-ins)
/// generated for each function that got one.
pub struct Checked {
    pub receipt: Receipt,
    pub harnesses: Vec<(FunctionRef, String)>,
}

/// Runs the check. An error means a tool or an input is missing or wrong, or
/// git did not finish within the run cap (no receipt); anything that goes
/// wrong for one function becomes that function's `unknown`.
pub fn check(opts: &Options, progress: &mut dyn FnMut(&str)) -> Result<Checked> {
    let mut tc = Toolchain::detect()?;
    if let Some(cc) = &opts.cc {
        tc.cc = cc.clone();
    }
    let (base_rev, head_rev) = opts
        .range
        .split_once("..")
        .filter(|(b, h)| !b.is_empty() && !h.is_empty() && !h.starts_with('.'))
        .ok_or_else(|| anyhow!("the range must be BASE..HEAD, not {}", opts.range))?;
    let repo = Repo::open_within(&opts.repo, opts.run_cap)?;
    let base = repo.resolve(base_rev)?;
    let head = repo.resolve(head_rev)?;
    let db = match &opts.compile_commands {
        Some(path) => Some(CompileDb::load(path, repo.root())?),
        None => None,
    };
    let tools = Tools {
        shipm: env!("CARGO_PKG_VERSION").to_string(),
        cbmc: PINNED_CBMC.to_string(),
        cc: compiler_version(&tc.cc)?,
    };

    let mut run = Run {
        tc,
        opts,
        repo: &repo,
        base: base.clone(),
        head: head.clone(),
        db,
        started: Instant::now(),
        base_tree: None,
        head_tree: None,
        checkout: None,
        units: HashMap::new(),
        other_units: Default::default(),
        macros: HashMap::new(),
    };
    let mut functions_out = Vec::new();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut harnesses = Vec::new();
    let mut unchecked_files = Vec::new();
    // Listed before any function is checked: a check that uses its run cap up
    // leaves git no time, and would end without a receipt.
    let entries = repo.changed_entries(&base, &head)?;
    let unchecked_headers = others::headers(&entries);
    let changed_files = repo.changed_c_files(&base, &head)?;
    let rewritten = Rewritten::read(&repo, &base, &head, &changed_files)?;
    for file in changed_files.iter().cloned() {
        if opts.only.as_ref().is_some_and(|only| only.path != file.new.path && only.path != file.old.path) {
            continue;
        }
        let mut unchecked = |reason: String, progress: &mut dyn FnMut(&str)| {
            progress(&log_line(&format!("{}: not checked: {reason}", file.new.path)));
            unchecked_files.push(UncheckedFile { path: file.new.path.clone(), reason });
        };
        repo.finished()?;
        // Only this file's functions need its units, and a large one takes
        // hundreds of megabytes.
        run.units.clear();
        let late = run.started.elapsed() > opts.run_cap + NAMING_GRACE;
        let read = if late { Err("run cap".into()) } else { guarded(|| read_file(&repo, &file)) };
        let ReadFile { change: fc, changed, written, unread, source } = match read {
            Ok(read) => read,
            Err(reason) => {
                unchecked(shorten(&reason), progress);
                continue;
            }
        };
        if let Some(reason) = unread {
            unchecked(reason, progress);
        }
        for cf in changed {
            let fref = FunctionRef { path: cf.path.clone(), name: cf.name.clone() };
            if opts.only.as_ref().is_some_and(|only| *only != fref) {
                continue;
            }
            let mut compared = match cf.change {
                FunctionChange::Added => {
                    added.push(fref);
                    continue;
                }
                FunctionChange::Removed => {
                    removed.push(fref);
                    continue;
                }
                FunctionChange::NoTokenChange => {
                    let same = Outcome::Same { bounded: false, reason: Some("no token change".into()) };
                    Compared { unreached_lines: Some(Vec::new()), ..Compared::outcome(same) }
                }
                FunctionChange::Modified if run.started.elapsed() > opts.run_cap => Compared::unknown("run cap"),
                FunctionChange::Modified => guarded(|| Ok(run.compare(&fc, &source, &cf.name)))
                    .unwrap_or_else(|why| Compared::unknown(shorten(&why))),
            };
            if rewritten.hold_back(&cf.path, &mut compared.outcome) {
                compared.unreached_lines = None;
            }
            progress(&log_line(&format!("{}: {}: {}", cf.path, cf.name, outcome_word(&compared.outcome))));
            let signature = written.iter().find(|f| f.name == cf.name);
            if let Some(text) = &compared.harness {
                harnesses.push((fref.clone(), text.clone()));
            }
            functions_out.push(FunctionReceipt {
                path: cf.path.clone(),
                name: cf.name.clone(),
                return_type: signature.map(|f| f.return_type.clone()).unwrap_or_default(),
                return_base_type: compared.return_base_type,
                parameters: signature
                    .map(|f| {
                        f.params
                            .iter()
                            .enumerate()
                            .map(|(k, p)| Parameter {
                                name: p.name.clone(),
                                c_type: p.type_text.clone(),
                                base_type: compared.base_types.get(k).cloned().unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                globals: compared.globals,
                harness_sha256: compared.harness.as_ref().map(|t| hex::encode(Sha256::digest(t.as_bytes()))),
                outcome: compared.outcome,
                stand_ins: compared.stand_ins,
                stand_in_types: compared.stand_in_types,
                library_models: compared.library_models,
                unreached_lines: compared.unreached_lines,
            });
        }
    }
    repo.finished()?;
    functions_out.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    added.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    removed.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    harnesses.sort_by(|a, b| (&a.0.path, &a.0.name).cmp(&(&b.0.path, &b.0.name)));
    // A file that could not be read is named once, with that reason.
    let known: BTreeSet<String> = unchecked_files.iter().map(|f| f.path.clone()).collect();
    let wanted = |path: &str| !known.contains(path) && opts.only.as_ref().is_none_or(|only| only.path == path);
    unchecked_files.extend(rewritten.unchecked(wanted));
    // Then every changed path nothing has spoken of yet.
    let mut named: BTreeSet<String> = unchecked_files.iter().map(|f| f.path.clone()).collect();
    if opts.only.is_none() {
        let listed = [added.as_slice(), removed.as_slice()];
        unchecked_files.extend(others::outside_functions(&changed_files, &functions_out, listed, &named));
    }
    named.extend(unchecked_headers.iter().cloned());
    unchecked_files.extend(others::changed(&entries, &changed_files, &named));
    unchecked_files.sort_by(|a, b| (&a.path, &a.reason).cmp(&(&b.path, &b.reason)));

    let receipt = Receipt {
        schema: SCHEMA.to_string(),
        base,
        head,
        tools,
        bounds: opts.bounds,
        limits: LIMITS.iter().map(|l| l.to_string()).collect(),
        functions: functions_out,
        added,
        removed,
        unchecked_headers,
        unchecked_files,
    };
    Ok(Checked { receipt, harnesses })
}

/// Runs `work` on something a pull request holds. An error, or a panic (a
/// bug in shipm that this input finds), is the reason that one thing was not
/// checked, never the end of the run.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(done) => done.map_err(|e| format!("{e:#}")),
        Err(_) => Err("shipm failed on it (a bug in shipm)".into()),
    }
}

/// What the source text of a changed file says, before any preprocessing.
struct ReadFile {
    change: FileChange,
    changed: Vec<ChangedFunction>,
    /// The functions the head revision defines.
    written: Vec<CFunction>,
    /// Why the functions above may not be all that changed.
    unread: Option<String>,
    /// The head revision's text; empty when it has no such file.
    source: String,
}

/// The first line of a Git LFS pointer: the file's contents are elsewhere.
const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/";

fn read_file(repo: &Repo, file: &ChangedFile) -> Result<ReadFile> {
    let (has_old, has_new) = (file.status != ChangeStatus::Added, file.status != ChangeStatus::Deleted);
    let sides = [(has_old, &file.old, "base"), (has_new, &file.new, "head")];
    let mut sources = [None, None];
    for (source, (_, side, revision)) in sources.iter_mut().zip(sides).filter(|(_, (there, _, _))| *there) {
        if let Some(what) = side.special() {
            bail!("{what} in the {revision} revision, not a file of C code");
        }
        if !side.utf8_path {
            bail!("its name is not UTF-8");
        }
        let bytes =
            repo.blob(&side.id, SOURCE_CAP_BYTES).with_context(|| format!("reading the {revision} revision"))?;
        if bytes.starts_with(LFS_POINTER) {
            bail!("a Git LFS pointer in the {revision} revision, not C code");
        }
        *source = Some(text::source(&bytes));
    }
    let [old_src, new_src] = &sources;
    let mut change = FileChange {
        path: file.new.path.clone(),
        old_path: file.old.path.clone(),
        old_ranges: Vec::new(),
        new_ranges: Vec::new(),
        status: file.status,
    };
    let mut unread = None;
    if let (Some(old_src), Some(new_src)) = (old_src, new_src) {
        if file.old.id != file.new.id {
            if let Some(diff) = parse_unified_zero(&repo.diff_blobs(&file.old.id, &file.new.id)?).pop() {
                (change.old_ranges, change.new_ranges) = (diff.old_ranges, diff.new_ranges);
            }
        }
        unread = unread_change(new_src, &change.new_ranges, "head")?;
        if unread.is_none() {
            unread = unread_change(old_src, &change.old_ranges, "base")?;
        }
    }
    Ok(ReadFile {
        changed: changed_functions(&change, old_src.as_deref(), new_src.as_deref())?,
        written: new_src.as_deref().map(functions).transpose()?.unwrap_or_default(),
        change,
        unread,
        source: sources[1].take().unwrap_or_default(),
    })
}

/// Says so when a change touches lines at file scope that do not read as C:
/// a function changed there would otherwise go unmentioned.
fn unread_change(src: &str, changed: &[LineRange], revision: &str) -> Result<Option<String>> {
    let unread = unread_lines(src)?;
    let first = unread.iter().find(|lines| {
        let next = changed.partition_point(|r| r.end < lines.start);
        changed.get(next).is_some_and(|r| r.start <= lines.end)
    });
    Ok(first.map(|lines| {
        let which = match lines.start == lines.end {
            true => format!("line {} of the {revision} revision does", lines.start),
            false => format!("lines {} to {} of the {revision} revision do", lines.start, lines.end),
        };
        format!("{which} not read as C, so a function changed there is not listed")
    }))
}

/// One function's result.
struct Compared {
    outcome: Outcome,
    harness: Option<String>,
    stand_ins: Vec<String>,
    stand_in_types: BTreeMap<String, StandInTypes>,
    library_models: Vec<String>,
    globals: Vec<Parameter>,
    /// See [`FunctionReceipt::unreached_lines`].
    unreached_lines: Option<Vec<u32>>,
    /// What the return type and each parameter's type stand for, when the
    /// unit names them through a typedef (see `Parameter::base_type`).
    return_base_type: String,
    base_types: Vec<String>,
}

impl Compared {
    fn outcome(outcome: Outcome) -> Compared {
        Compared {
            outcome,
            harness: None,
            stand_ins: Vec::new(),
            stand_in_types: BTreeMap::new(),
            library_models: Vec::new(),
            globals: Vec::new(),
            unreached_lines: None,
            return_base_type: String::new(),
            base_types: Vec::new(),
        }
    }

    fn unknown(reason: impl Into<String>) -> Compared {
        Compared::outcome(Outcome::Unknown { reason: reason.into() })
    }
}

/// The bounds of one model checker run, and which of them cut a path short.
#[derive(Default)]
struct HitBounds {
    within: Bounds,
    unwind: bool,
    calls: bool,
}

impl HitBounds {
    fn of(found: &CbmcResult, within: &Bounds) -> HitBounds {
        let mut hit = HitBounds { within: *within, ..HitBounds::default() };
        for p in found.properties.iter().filter(|p| p.is_bound() && p.status != Status::Success) {
            *(if p.is_unwinding() { &mut hit.unwind } else { &mut hit.calls }) = true;
        }
        hit
    }

    /// Why a `same` with no input at the comparison is none.
    fn nothing_compared(&self) -> String {
        let mut bounds = Vec::new();
        if self.unwind {
            bounds.push(format!("loops unwound up to {} times", self.within.unwind));
        }
        if self.calls {
            bounds.push(format!("{} answers per outside function", self.within.max_calls));
        }
        let through = "nothing was compared: no input gets through both versions";
        match bounds.is_empty() {
            true => format!("{through} (a path that ends in exit or abort is not compared)"),
            false => format!("{through} within the bounds ({})", bounds.join(", ")),
        }
    }
}

/// A preprocessed unit, or why there is none.
type ReadUnit = Result<Rc<ParsedUnit>, String>;

struct Run<'a> {
    tc: Toolchain,
    opts: &'a Options,
    repo: &'a Repo,
    base: String,
    head: String,
    db: Option<CompileDb>,
    started: Instant,
    base_tree: Option<TempWorktree>,
    head_tree: Option<TempWorktree>,
    /// What the user's checkout holds, read once, for the generated headers
    /// the preprocessing sandbox may read from it.
    checkout: Option<CheckoutFiles>,
    /// Preprocessed units by (head revision?, path), each parsed once, or
    /// why there is none.
    units: HashMap<(bool, String), ReadUnit>,
    /// The same for the other ways the database compiles a file: which file
    /// they are of, and its units by (head revision?, which way).
    other_units: (String, HashMap<(bool, usize), ReadUnit>),
    /// What the build's flags change, by the flags (applied and compared).
    macros: HashMap<(Vec<String>, Vec<String>), Rc<BuildMacros>>,
}

impl Run<'_> {
    /// Compares `name` in the file `change` is about, whose head revision
    /// reads `source`.
    fn compare(&mut self, change: &FileChange, source: &str, name: &str) -> Compared {
        let (path, old_path) = (change.path.as_str(), change.old_path.as_str());
        let flags = match build::build_info(self.db.as_ref(), self.opts.cflags.as_deref(), path) {
            BuildInfo::Missing => return Compared::unknown("no build information"),
            BuildInfo::Flags(flags) => {
                Flags { applied: build::repo_relative(&flags.applied, self.repo.root()), ..flags }
            }
        };
        if let Some(why) = &flags.refused {
            return Compared::unknown(self.scrub(why, Path::new("/nonexistent")));
        }
        let old = match self.unit(false, old_path, &flags) {
            Ok(unit) => unit,
            Err(why) => return Compared::unknown(why),
        };
        let new = match self.unit(true, path, &flags) {
            Ok(unit) => unit,
            Err(why) => return Compared::unknown(why),
        };
        if let Some(why) = probe::depends(name, &old, &new) {
            return Compared::unknown(why);
        }
        let work = match tempfile::Builder::new().prefix("shipm-fn-").tempdir() {
            Ok(dir) => dir,
            Err(e) => return Compared::unknown(format!("making a work folder: {e}")),
        };
        let mut compared = match self.compare_units(name, &old, &new, change, source, work.path()) {
            Ok(compared) => compared,
            Err(e) => Compared::unknown(self.scrub(&format!("{e:#}"), work.path())),
        };
        // A finding is a difference between the versions as this gcc reads
        // them, in one of the builds; that there is none says nothing about
        // another compiler, or about another build of the same file.
        if let Outcome::Same { .. } = compared.outcome {
            let compiler = flags.compiler.as_deref().and_then(|cc| another_compiler(cc, &self.tc.cc));
            if let Some(why) = compiler.or_else(|| self.not_in_every_build(change, name, &flags, [&old, &new])) {
                compared.outcome = Outcome::Unknown { reason: format!("no difference found, but {why}") };
                compared.unreached_lines = None;
            }
        }
        compared
    }

    /// The pipeline after preprocessing, in the work folder `dir`. All of it
    /// counts against the time cap, from here: the links and the replays as
    /// well as the model checking.
    fn compare_units(
        &self,
        name: &str,
        old: &ParsedUnit,
        new: &ParsedUnit,
        change: &FileChange,
        source: &str,
        dir: &Path,
    ) -> Result<Compared> {
        let deadline = Instant::now() + self.opts.time_cap;
        let left = || deadline.saturating_duration_since(Instant::now());
        let bounds = &self.opts.bounds;
        let Some(f) = new.functions.iter().find(|f| f.name == name) else {
            return Ok(Compared::unknown("not found in the head revision after preprocessing"));
        };
        let Some(old_f) = old.functions.iter().find(|f| f.name == name) else {
            return Ok(Compared::unknown("not found in the base revision after preprocessing"));
        };
        if let Some(why) = harness::signature_change(old_f, f) {
            return Ok(Compared::unknown(why));
        }
        // What a tool would read otherwise than the compiler does. Such code
        // can hide a change, so nothing said about it would hold.
        if let Some(why) = old.source.objection().or_else(|| new.source.objection()) {
            return Ok(Compared::unknown(why));
        }
        let types = &new.types;
        let mut no_return: BTreeSet<String> = new.no_return.union(&old.no_return).cloned().collect();
        let (old_unit, new_unit) = (&old.unit, &new.unit);

        // Globals present in both units that either copy reaches. Those
        // defined in neither unit and not comparable (stderr) stay shared.
        let old_vars = old_unit.file_scope_variables();
        let new_vars = new_unit.file_scope_variables();
        let old_defined = old_unit.defined_variables();
        let new_defined = new_unit.defined_variables();
        let mut reached = old_unit.reachable(name).globals;
        reached.extend(new_unit.reachable(name).globals);
        let mut globals = Vec::new();
        for g in &reached {
            let (Some(_), Some(decl)) = (old_vars.get(g), new_vars.get(g)) else { continue };
            let (defined_in_old, defined_in_new) = (old_defined.contains(g), new_defined.contains(g));
            if !defined_in_old && !defined_in_new && global_kind(decl, types) != GlobalKind::Tracked {
                continue;
            }
            globals.push(Global { name: g.clone(), decl: decl.clone(), defined_in_old, defined_in_new });
        }
        let tracked: Vec<&str> = globals
            .iter()
            .filter(|g| global_kind(&g.decl, types) == GlobalKind::Tracked)
            .map(|g| g.name.as_str())
            .collect();
        let (old_used, new_used) = (old_unit.names_used(name), new_unit.names_used(name));
        let all_defined = |unit: &Unit| -> BTreeSet<String> {
            unit.defined_functions().into_iter().chain(unit.defined_variables()).collect()
        };
        if let Some(why) = audit::link_objection(
            &Names { source: &old.source, used: &old_used, defined: &all_defined(old_unit) },
            &Names { source: &new.source, used: &new_used, defined: &all_defined(new_unit) },
        ) {
            return Ok(Compared::unknown(why));
        }
        let used: BTreeSet<String> = old_used.union(&new_used).cloned().collect();
        if used.contains("main") && (old_unit.main_ends_open() || new_unit.main_ends_open()) {
            return Ok(Compared::unknown(MAIN_ENDS_OPEN));
        }
        // A failed assert calls the stand-in that ends a copy's run, in both
        // units; CBMC would otherwise run on past it. So does a call to an
        // outside function declared not to return (`die()`): a stand-in that
        // returned would run code the real program never reaches.
        let asserts = used.contains(stubs::ASSERT_FAIL);
        let defined_functions: BTreeSet<String> =
            new_unit.defined_functions().into_iter().chain(old_unit.defined_functions()).collect();
        no_return.retain(|n| used.contains(n) && !defined_functions.contains(n));
        // So do `exit`, `abort` and the like, each version by its own.
        let old_endings = endings::reached(old_unit, name);
        let new_endings = endings::reached(new_unit, name);
        let ends_runs = asserts
            || !stubs::outside_functions(&no_return, &used).is_empty()
            || !(old_endings.is_empty() && new_endings.is_empty());
        // The model and the new version's program are written from the new
        // unit, and the old version's program from the old unit alone.
        let plans = Plan::new(f, &globals, bounds, types)
            .and_then(|new| Ok((new, Plan::new(&harness::with_names_of(old_f, f), &globals, bounds, &old.types)?)));
        let (new_plan, old_plan) = match plans {
            Ok(plans) => plans,
            Err(u) => return Ok(Compared::unknown(format!("unsupported type: {}", u.0))),
        };

        // The generated names, in the texts below only: a receipt, a stored
        // harness and a report have them without the tag.
        let tag = Tag::of(&[old_unit.text(), new_unit.text()]);

        // The old unit: the target and the tracked globals lose `static` so
        // the harness in the other unit reaches them, then every function
        // and every variable it defines (plus the tracked globals) is renamed.
        let mut strip = vec![name];
        strip.extend(tracked.iter().copied());
        let mut renamed: BTreeSet<String> = old_defined.clone();
        renamed.extend(tracked.iter().map(|g| g.to_string()));
        let old_text = Unit::parse(old_unit.strip_static(&strip))?.with_suffix(&tag.apply(OLD_SUFFIX), &renamed);
        // The new unit: its functions are renamed too, so that none of them
        // answers a call meant for the C library or for the old version. Its
        // variables keep their names. A non-static `inline` target has no
        // external definition at -O0.
        let new_name = format!("{name}{}", tag.apply(NEW_SUFFIX));
        let new_text =
            Unit::parse(new_unit.strip_static(&[name]))?.with_suffix(&tag.apply(NEW_SUFFIX), &BTreeSet::new());
        let assert_renamed = [(stubs::ASSERT_FAIL, stubs::ASSERT_STAND_IN)];
        let renames = if asserts { &assert_renamed[..] } else { &[] };
        // Each version's text for the model and for its replay program. In
        // the model no ending keeps its name, so that one still used by it is
        // seen to hide (see `endings::hidden`).
        let texts = |text: String, unit: &Unit, reached: &[&'static Ending]| -> Result<(String, String)> {
            let in_model = endings::anywhere(unit);
            let in_replay: Vec<&'static Ending> = reached.iter().copied().filter(|e| !e.sanitized).collect();
            let model = endings::rewrite(text.clone(), renames, &in_model, &tag)?;
            let replay =
                if in_replay == in_model { model.clone() } else { endings::rewrite(text, renames, &in_replay, &tag)? };
            Ok((model, replay))
        };
        let (old_model, old_text) = texts(old_text, old_unit, &old_endings)?;
        let (new_model, new_text) = texts(new_text, new_unit, &new_endings)?;

        // CBMC's tools get a folder that no program of either version is
        // given. The names end in .i: the units are preprocessed already, and
        // a second time a `#define` that a macro printed would take effect.
        let model_dir = dir.join("model");
        let files = [PathBuf::from("new.i"), PathBuf::from("old.i")];
        fs::create_dir(&model_dir)?;
        fs::write(model_dir.join("old.i"), &old_model)?;
        let mut known = Known {
            tag: tag.clone(),
            target: name.to_string(),
            stand_ins: BTreeSet::new(),
            harness_calls: harness::LIBRARY_CALLS.iter().map(|n| n.to_string()).collect(),
            old_assumes: false,
            old_pure: old.source.pure(),
            new_pure: new.source.pure(),
        };
        // Links the model with this generated text and audits the program
        // that comes out: it, or why there is nothing to check.
        let link = |generated: &str, known: &Known| -> Result<Result<Vec<Function>, String>> {
            fs::write(model_dir.join("new.i"), format!("{new_model}{}", tag.apply(generated)))?;
            let program = match cbmc::link(&self.tc, &model_dir, &files, &tag, left()) {
                Ok(Some(program)) => program,
                Ok(None) => return Ok(Err("time cap".into())),
                Err(e) => return cbmc::type_conflict(&format!("{e:#}"), name).map(Err).ok_or(e),
            };
            Ok(match audit::objection(&program, known) {
                Some(why) => Err(why),
                None => Ok(program),
            })
        };

        // The first link, without stand-ins for outside code, shows which
        // functions need one, and a type that differs between the versions.
        // Where nothing is missing, it is the program that is checked.
        let mut all_endings = old_endings.clone();
        all_endings.extend(new_endings.iter().filter(|e| !old_endings.contains(e)));
        let none = StandIns::none().with_assert(asserts).with_endings(all_endings.clone());
        let mut linked = format!("{}{}", new_plan.model(ends_runs), none.model());
        let program = match link(&linked, &known)? {
            Ok(program) => program,
            Err(why) => return Ok(Compared::unknown(why)),
        };
        let undefined = audit::undefined(&program);
        if let Some(ending) = endings::hidden(&undefined) {
            return Ok(Compared::unknown(format!("{ending} is used under another name or in a table of functions")));
        }
        // errno is a result when either file reads or writes it anywhere: the
        // linked program shows it however the source spells it (a pointer to
        // it, a label), and a function can reach it without naming it.
        let names_errno = used.contains(stubs::ERRNO);
        let errno = undefined.contains(stubs::ERRNO);
        if names_errno && !errno {
            return Ok(Compared::unknown(format!("the file defines {}, which errno is read through", stubs::ERRNO)));
        }
        let plan = new_plan.clone().with_errno(errno);
        // A constructor runs before the harness, and can end the program by a
        // call that the compared function never reaches.
        let before = audit::before_harness(&program);
        let has_constructors = !before.is_empty();
        let ending_there = |e: &&Ending| before.contains(&tag.apply(e.stand_in));
        for ending in ENDINGS.iter().filter(ending_there) {
            if !all_endings.contains(&ending) {
                all_endings.push(ending);
            }
        }
        let ends_runs = ends_runs || !all_endings.is_empty();
        let harness_text = match has_constructors {
            true => plan.clone().after_constructors().model(ends_runs),
            false => plan.model(ends_runs),
        };
        let outside = stubs::outside_functions(&undefined, &used);
        let library_models = stubs::library_models(&undefined, &used);
        if let Some(name) =
            stubs::declared_differently(&outside, (&old.prototypes, &old.types), (&new.prototypes, types))
        {
            return Ok(Compared::unknown(format!(
                "outside function {name} is declared differently in each version, so its calls cannot be compared"
            )));
        }
        known.stand_ins = outside.iter().cloned().collect();
        let declared = [&old.no_return, &new.no_return];
        let model_stand_ins = match StandIns::new(&outside, &new.prototypes, bounds, types, declared) {
            Ok(stand_ins) => stand_ins.with_assert(asserts).with_endings(all_endings),
            Err(u) => return Ok(Compared::unknown(format!("unsupported: {}", u.0))),
        };

        // Outside calls go to the real C library first: what that pair of
        // programs shows needs no stand-in's answer. It links only when the
        // library is all the outside code there is. In the other pair each
        // version has stand-ins for what it calls, from its own prototypes.
        // The real library sets errno too, so there it counts only for a
        // function that names it.
        let programs = |folder: &str, errno: bool, stand_ins: &dyn Fn(&ParsedUnit) -> Result<StandIns, Unsupported>| {
            let text = |unit: &ParsedUnit, text: &str, plan: &Plan, side: Side| {
                let endings = if side == Side::Old { &old_endings } else { &new_endings };
                let stand_ins = stand_ins(unit)?.with_assert(asserts).with_endings(endings.clone());
                let generated = format!("{}{}", plan.clone().with_errno(errno).replay(side), stand_ins.replay());
                Ok(format!("{text}{}", tag.apply(&generated)))
            };
            Programs::new(
                &self.tc,
                &tag,
                dir.join(folder),
                text(old, &old_text, &old_plan, Side::Old),
                text(new, &new_text, &new_plan, Side::New),
            )
        };
        let library = programs("library", names_errno, &|_| Ok(StandIns::none()));
        let stand_ins = programs("stand-ins", errno, &|unit| {
            let used = unit.unit.names_used(name);
            let outside: Vec<String> = outside.iter().filter(|n| used.contains(*n)).cloned().collect();
            StandIns::new(&outside, &unit.prototypes, bounds, &unit.types, [&unit.no_return; 2])
        });
        let run = |programs: &Programs, inputs: &[InputValue], side: Side| {
            let bin = programs.get(side, REPLAY_BUILD_CAP.min(left()))?;
            let done = replay::run(&self.tc, bin, inputs, &tag, replay::HANG_AFTER.min(left()), REPLAY_MEMORY_CAP_MB)?;
            let unit = if side == Side::Old { old } else { new };
            Ok(done.located(&unit.origins, &|file| self.source_name(file)))
        };
        let with_library = |inputs: &[InputValue], side: Side| run(&library, inputs, side);
        let with_stand_ins = |inputs: &[InputValue], side: Side| run(&stand_ins, inputs, side);
        let replays: Vec<Replay> =
            if outside.is_empty() { vec![&with_stand_ins] } else { vec![&with_library, &with_stand_ins] };
        // A structure argument's pointers hold arbitrary bytes, so a crash
        // through one says nothing about a real caller.
        let crash_doubt = f.params.iter().enumerate().find_map(|(k, p)| match types.classify(&p.type_text) {
            Kind::Record { c_type } if types.holds_pointer(&c_type) => {
                let label = if p.name.is_empty() { format!("p{k}") } else { p.name.clone() };
                Some(format!(
                    "structure {label} holds pointers, which shipm fills with arbitrary bytes, so a crash or a hang is not a finding"
                ))
            }
            _ => None,
        });
        // Small unwind bounds first: most differences show within a loop
        // iteration or two, and a run at the full bound can outgrow the time
        // or memory cap where a small one finishes in seconds.
        // One link for each generated text, not for each bound.
        let mut hit = HitBounds::default();
        let mut search = |stand_in_text: &str| -> Outcome {
            let generated = format!("{harness_text}{stand_in_text}");
            if generated != linked {
                match link(&generated, &known) {
                    Ok(Ok(_)) => linked = generated,
                    Ok(Err(reason)) => return Outcome::Unknown { reason },
                    Err(e) => return Outcome::Unknown { reason: format!("{e:#}") },
                }
            }
            deepen(&unwind_schedule(bounds.unwind), |unwind| {
                let time_cap = || Ok(Outcome::Unknown { reason: "time cap".into() });
                if left().is_zero() {
                    return time_cap();
                }
                let bounds_now = Bounds { unwind, ..*bounds };
                let mut found = cbmc::run(&self.tc, &model_dir, &tag, &bounds_now, left())?;
                if has_constructors && !found.timed_out && !found.take_started() {
                    return Ok(Outcome::Unknown { reason: NEVER_STARTED.into() });
                }
                hit = HitBounds::of(&found, &bounds_now);
                match settle(&found, &replays, crash_doubt.as_deref(), unwind == bounds.unwind) {
                    // A replay the cap cut short says nothing more than that.
                    Outcome::Unknown { .. } if left().is_zero() => time_cap(),
                    outcome => Ok(outcome),
                }
            })
        };
        // Text last, and only when nothing else differs: it is the costliest
        // thing to compare and shows the least, a conditional difference.
        let mut stand_in_text = model_stand_ins.without_text().model();
        let mut outcome = search(&stand_in_text);
        if matches!(outcome, Outcome::Same { .. }) && model_stand_ins.take_text() {
            stand_in_text = model_stand_ins.model();
            outcome = search(&stand_in_text);
        }
        // The same runs with questions in place of the checks. Text takes no
        // part in what is reached, and costs the most.
        let asking = |questions: &Questions| {
            let harness = plan.reach(ends_runs, reach::COMPARED);
            let stand_ins = model_stand_ins.without_text().asking(reach::ENDED).model();
            let generated = tag.apply(&format!("{}{harness}{stand_ins}", questions.asks));
            format!("{}{generated}", questions.unit)
        };
        if let Outcome::BothMisbehave { .. } = outcome {
            let mut texts = vec![stand_in_text.clone()];
            if stand_in_text != model_stand_ins.model() {
                texts.push(model_stand_ins.model());
            }
            let questions = Questions::none(&new_model);
            let model = |text: &String| format!("{new_model}{}", tag.apply(&format!("{harness_text}{text}")));
            let behind = Behind {
                tc: &self.tc,
                dir: &model_dir,
                known: &known,
                old_model: &old_model,
                models: texts.iter().map(model).collect(),
                asks: (asking(&questions), &questions),
                has_constructors,
                bounds: hit.within,
                full_unwind: bounds.unwind,
                replays: &replays,
                left: &left,
            };
            let (found, asked) = behind.look(outcome);
            outcome = found;
            stand_in_text = texts.swap_remove(asked);
            if let Outcome::BothMisbehave { reason: Some(reason), .. } = &mut outcome {
                *reason = self.scrub(reason, dir);
            }
        }
        if let Outcome::Unknown { reason } = &mut outcome {
            *reason = self.scrub(reason, dir);
        }
        if let Outcome::Same { .. } = outcome {
            let old = Version { unit: old_unit, endings: &old_endings, no_return: &old.no_return };
            let new = Version { unit: new_unit, endings: &new_endings, no_return: &new.no_return };
            if let Some(reason) = endings::unseen(name, &old, &new) {
                outcome = Outcome::Unknown { reason };
            }
        }
        let mut unreached_lines = None;
        if let Outcome::Same { bounded, .. } = outcome {
            // The same pair at the same bounds, with questions in place of
            // the checks. What goes wrong here says nothing about the `same`,
            // but for what the audit says of the program: `Err`. A
            // constructor that never lets the harness start needs no check of
            // its own: nothing is compared then, which is the first question.
            let ask = |questions: &Questions| -> Option<Result<reach::Answer, String>> {
                fs::write(model_dir.join("reach.i"), asking(questions)).ok()?;
                let files = [PathBuf::from("reach.i"), PathBuf::from("old.i")];
                let program = cbmc::link(&self.tc, &model_dir, &files, &tag, left()).ok()??;
                if let Some(why) = audit::objection(&program, &known) {
                    return Some(Err(why));
                }
                questions.read(&cbmc::reached(&self.tc, &model_dir, &tag, &hit.within, left()).ok()?).map(Ok)
            };
            let changed = reach::changed_lines(source, &change.new_ranges, name).ok().flatten();
            let questions =
                changed.and_then(|c| Questions::new(&new_model, &new.origins, &change.path, &new_name, &c, &tag).ok());
            // Marks that do not compile must not hide that nothing was
            // compared.
            match questions.and_then(|q| ask(&q)).or_else(|| ask(&Questions::none(&new_model))) {
                Some(Err(reason)) => outcome = Outcome::Unknown { reason },
                // Without a bound in the way, two runs that both end in a
                // failed assert, or a call that does not return, end alike.
                Some(Ok(answer)) if !answer.compared && (bounded || !answer.ended) => {
                    outcome = Outcome::Unknown { reason: hit.nothing_compared() };
                }
                Some(Ok(answer)) => unreached_lines = answer.unreached,
                None => {}
            }
        }
        let global = |g: &Global| {
            let c_type = global_type(&g.decl);
            Parameter { name: g.name.clone(), base_type: types.number_type(&c_type).unwrap_or_default(), c_type }
        };
        let mut compared_globals: Vec<Parameter> =
            globals.iter().filter(|g| tracked.contains(&g.name.as_str())).map(global).collect();
        if errno {
            compared_globals.push(Parameter { name: "errno".into(), c_type: "int".into(), base_type: String::new() });
            compared_globals.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Ok(Compared {
            outcome,
            harness: Some(format!("{harness_text}{stand_in_text}")),
            stand_ins: outside,
            stand_in_types: model_stand_ins.number_types(types),
            library_models,
            globals: compared_globals,
            unreached_lines,
            return_base_type: types.base_type(&f.return_type).unwrap_or_default(),
            base_types: f.params.iter().map(|p| types.number_type(&p.type_text).unwrap_or_default()).collect(),
        })
    }

    /// `path` at the base or head revision, preprocessed inside the sandbox
    /// in a checkout of that revision, parsed, and compared with what it is
    /// under other values for the macros shipm sets (see [`crate::probe`])
    /// and with the rest of the build's flags (see [`crate::asbuilt`]).
    /// Each unit is read once, however many of its functions changed.
    fn unit(&mut self, head: bool, path: &str, flags: &Flags) -> Result<Rc<ParsedUnit>, String> {
        let key = (head, path.to_string());
        if let Some(done) = self.units.get(&key) {
            return done.clone();
        }
        let result = self.read_unit(head, path, flags);
        self.units.insert(key, result.clone());
        result
    }

    fn read_unit(&mut self, head: bool, path: &str, flags: &Flags) -> Result<Rc<ParsedUnit>, String> {
        self.unit_uncached(head, path, flags).map(Rc::new).map_err(|e| {
            let tree = if head { &self.head_tree } else { &self.base_tree };
            let text = format!("{e:#}");
            match tree {
                Some(t) => self.scrub(&text, t.path()),
                None => self.scrub(&text, Path::new("/nonexistent")),
            }
        })
    }

    /// Why a `same` for `name`, found with the database's `first` entry for
    /// the file, does not hold for the others: one gives code that is not
    /// that of `units`, the old and new one compared, token by token. A
    /// library is often built twice, shared and static, and the code is the
    /// same in both.
    fn not_in_every_build(
        &mut self,
        change: &FileChange,
        name: &str,
        first: &Flags,
        units: [&ParsedUnit; 2],
    ) -> Option<String> {
        let others = build::other_builds(self.db.as_ref(), self.opts.cflags.as_deref(), &change.path);
        if self.other_units.0 != change.path {
            self.other_units = (change.path.clone(), HashMap::new());
        }
        let ways = others.len() + 1;
        for (way, flags) in others.into_iter().enumerate() {
            let flags = Flags { applied: build::repo_relative(&flags.applied, self.repo.root()), ..flags };
            let why = match &flags.refused {
                Some(why) => Some(self.scrub(why, Path::new("/nonexistent"))),
                None => flags.compiler.as_deref().and_then(|cc| another_compiler(cc, &self.tc.cc)),
            };
            let why = why.or_else(|| {
                let mut same = true;
                let mut read = Vec::new();
                for (head, path) in [(false, &change.old_path), (true, &change.path)] {
                    if self.started.elapsed() > self.opts.run_cap {
                        return Some("the run cap came before it was read".into());
                    }
                    let unit = match self.other_units.1.get(&(head, way)) {
                        Some(known) => known.clone(),
                        None => {
                            let unit = self.read_unit(head, path, &flags);
                            self.other_units.1.insert((head, way), unit.clone());
                            unit
                        }
                    };
                    match unit {
                        Ok(unit) => {
                            same &=
                                asbuilt::same_in_both_builds(unit.unit.text(), units[usize::from(head)].unit.text());
                            read.push(unit);
                        }
                        Err(why) => return Some(why),
                    }
                }
                match same {
                    true => probe::depends(name, &read[0], &read[1]),
                    false => Some("its code is not the code that was compared".into()),
                }
            });
            if let Some(why) = why {
                let told = flags.told_from(first).map(|told| format!(" ({told})")).unwrap_or_default();
                return Some(format!(
                    "the compile database compiles the file in {ways} ways and only the first was compared; in \
                     another{told}, {why}"
                ));
            }
        }
        None
    }

    fn unit_uncached(&mut self, head: bool, path: &str, flags: &Flags) -> Result<ParsedUnit> {
        let macros = self.build_macros(flags)?;
        let rev = if head { self.head.clone() } else { self.base.clone() };
        let slot = if head { &mut self.head_tree } else { &mut self.base_tree };
        if slot.is_none() {
            *slot = Some(self.repo.worktree(&rev)?);
        }
        let tree = slot.as_ref().map(|t| t.path().to_path_buf()).context("no checkout")?;
        if self.checkout.is_none() {
            self.checkout = Some(self.repo.checkout_files()?);
        }
        let files = self.checkout.as_ref().context("no file list")?;
        let preprocessor = Preprocessor {
            tc: &self.tc,
            worktree: &tree,
            file: path,
            flags: &flags.applied,
            checkout: Some(build::Checkout { root: self.repo.root(), files }),
            timeout: PREPROCESS_CAP,
        };
        let read = |values| -> Result<Preprocessed> { preprocessor.read(values) };
        let differ = !macros.is_empty();
        // Side by side, so the other readings cost little waiting.
        let (checked, other, texts) = std::thread::scope(|scope| {
            let other = scope.spawn(|| read(Values::Other));
            let texts = scope.spawn(|| differ.then(|| Texts::read(&preprocessor, flags)).transpose());
            (read(Values::Checked), other.join(), texts.join())
        });
        let checked = checked?;
        let other = other
            .map_err(|_| anyhow!("the second preprocessing of {path} stopped"))?
            .context("with other values for __LINE__, __DATE__, __TIME__, __TIMESTAMP__ and __FILE__")?;
        let texts = texts.map_err(|_| anyhow!("preprocessing {path} as the build does stopped"))??;
        let (mut unit, tree) = ParsedUnit::with_tree(checked.text, checked.origins)?;
        let mut probe = Probe::read(&unit, &tree, &other.text, &mut || {
            for (values, name) in [(Values::OtherCtype, "__NO_CTYPE"), (Values::OtherPath, "__FILE__")] {
                if !probe::same_code(unit.unit.text(), &read(values)?.text) {
                    return Ok(name);
                }
            }
            Ok("__LINE__")
        })?;
        let texts = texts.as_ref().map(|texts| (texts, other.text.as_str(), &preprocessor));
        asbuilt::compare(&mut probe, &unit, &tree, flags, &macros, texts)?;
        unit.probe = probe;
        Ok(unit)
    }

    /// A source file as a report names it: by its path in the repository,
    /// or, for a header from anywhere else, by its name alone.
    fn source_name(&self, file: &str) -> String {
        let trees = [&self.base_tree, &self.head_tree].into_iter().flatten().map(TempWorktree::path);
        let inside = trees.chain([self.repo.root()]).find_map(|root| Path::new(file).strip_prefix(root).ok());
        let path = inside.unwrap_or(Path::new(file));
        if path.is_absolute() {
            return path.file_name().map_or(String::new(), |name| name.to_string_lossy().into_owned());
        }
        build::join_norm(".", &path.to_string_lossy())
    }

    /// The macros the build's flags change. Most files of a project have the
    /// same flags, so they are asked for once.
    fn build_macros(&mut self, flags: &Flags) -> Result<Rc<BuildMacros>> {
        if flags.compared.is_empty() {
            return Ok(Rc::default());
        }
        let key = (flags.applied.clone(), flags.compared.clone());
        if let Some(known) = self.macros.get(&key) {
            return Ok(known.clone());
        }
        let macros = Rc::new(BuildMacros::ask(&self.tc, flags)?);
        self.macros.insert(key, macros.clone());
        Ok(macros)
    }

    /// `text` without the machine's folders in it, so receipts match across
    /// machines and runs, and shortened to its first lines.
    fn scrub(&self, text: &str, work: &Path) -> String {
        let mut out = without_temp_names(text);
        let mut dirs: Vec<(String, &str)> = vec![(work.display().to_string(), "<work>")];
        if let Some(t) = &self.base_tree {
            dirs.push((t.path().display().to_string(), "<base>"));
        }
        if let Some(t) = &self.head_tree {
            dirs.push((t.path().display().to_string(), "<head>"));
        }
        dirs.push((self.repo.root().display().to_string(), "<repo>"));
        for (dir, name) in dirs {
            if !dir.is_empty() {
                out = out.replace(&dir, name);
            }
        }
        let out = without_program_folders(&out);
        let lines: Vec<&str> = out.lines().take(6).collect();
        shorten(&lines.join("\n"))
    }
}

/// The compiler's name for itself: the first line of `--version`.
fn compiler_version(cc: &Path) -> Result<String> {
    let out = Command::new(cc)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} --version", cc.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().next().unwrap_or_default().trim().to_string())
}
