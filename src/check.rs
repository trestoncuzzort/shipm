//! `shipm check`: from a range of commits to a receipt.
//!
//! For each C function the range changes: preprocess its file at both
//! revisions (inside the sandbox), rename what each unit defines so the two
//! link side by side, append the harness and the stand-ins to the new unit,
//! audit the linked program, run CBMC on it, run each version as a program of
//! its own on the inputs it proposes, and decide by what the two programs do.
//! After a `same`, CBMC is asked once more, for the changed lines no input
//! reached and for inputs that go through the code, and the two programs run
//! on those: a `same` needs both.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::asbuilt::{self, BuildMacros, Texts};
use crate::asks::{self, Folders};
use crate::attributes::{self, Rewritten};
use crate::audit::{self, Function, Known, Names, Order, Variables};
use crate::behind::{self, Behind};
use crate::blind;
use crate::build::{self, BuildInfo, Cflags, CompileDb, Preprocessed, Preprocessor, Values};
use crate::buildfiles;
use crate::cbmc::{self, CbmcResult, Status};
use crate::cfuncs::Written;
use crate::changed::{self, changed_in_text, changed_in_units, is_file, Changes};
use crate::checkouts::Checkouts;
use crate::ctypes::{global_kind, global_type, GlobalKind, Kind, Typedefs};
use crate::diffparse::parse_unified_zero;
use crate::disk;
use crate::endings::{self, Ending, Version, ENDINGS};
use crate::facts::outside::{self, Difference, Outside};
use crate::facts::{self, promises, Model};
use crate::flags::{another_compiler, Flags};
use crate::git::{ChangedFile, CheckoutFiles, Repo, Sources, TempWorktree};
use crate::handed::{self, Names as Handed};
use crate::harness::{self, Bounds, Global, Plan};
use crate::library::{self, Uses};
use crate::model::{
    CFunction, ChangeStatus, ChangedFunction, FileChange, FunctionChange, InputValue, LineRange, Outcome, Unsupported,
};
use crate::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};
use crate::numbers::Numbers;
use crate::observed;
use crate::others;
use crate::parsed::ParsedUnit;
use crate::probe::{self, Probe};
use crate::reach::{self, Questions};
use crate::receipt::{
    FunctionReceipt, FunctionRef, Parameter, Receipt, StandInTypes, Tools, UncheckedFile, LIMITS, RUN_CAP, SCHEMA,
};
use crate::rename::Unit;
use crate::replay::{self, End, Programs, ReplayRun, Side};
use crate::report::outcome_word;
use crate::stubs::{self, Calls as Made, StandIns};
use crate::text::{
    self, log_line, shorten, without_backtrace, without_own_folders, without_program_folders, without_temp_names,
};
use crate::tools::{self, Started, Toolchain, PINNED_CBMC};
use crate::uses::Differs;
use crate::variadic::{self, Calls};
use crate::verdict::{deepen, settle, try_out, unwind_schedule, Replay, Tried, Twice, NOT_ALL_RAN};
use crate::writes::{self, Writes};

/// The largest source file that is read. The largest hand-kept C files are
/// a few megabytes, and SQLite's single-file build is about nine.
const SOURCE_CAP_BYTES: u64 = 32 << 20;
/// The most a change may take on the disk (see [`disk::over`]), where git
/// writes it for the preprocessor. The base revision has no limit, because
/// its files are the project's own.
const CHECKOUT_CAP_BYTES: u64 = 1 << 30;
/// How long after the run cap a check that has not ended is given up (see
/// [`given_up`]).
const NAMING_GRACE: Duration = Duration::from_secs(60);
/// How long before that no other file is read, and a function's time ends.
/// Until then files are read past the run cap, to name the functions that
/// were not compared: reading an ordinary file takes milliseconds.
const LAST_FILE: Duration = Duration::from_secs(15);
/// The stack of the thread that checks, as large as the one a program starts
/// with. Nothing a pull request holds decides how deep shipm's own calls go.
const STACK_BYTES: usize = 8 << 20;
const PREPROCESS_CAP: Duration = Duration::from_secs(120);
const REPLAY_BUILD_CAP: Duration = Duration::from_secs(120);
/// For asking gcc and CBMC about the types a function uses.
const TYPES_CAP: Duration = Duration::from_secs(60);
/// Both versions of `main` are checked under other names.
const MAIN_ENDS_OPEN: &str = "main may end without a return statement, which returns 0 from main only, and the check \
                              runs it under another name: end it with return 0;";
/// A check of the harness that must fail held, so the rest says nothing.
pub const NEVER_STARTED: &str =
    "a constructor in the code, which runs before main, ends the program or loops past the \
                             unwind bound, so the model checker never reaches the function";
/// Why a crash of only one version is no finding when both read a variable
/// that only another file defines (see [`Programs::unaligned`]).
const ZEROED: &str =
    "a variable of another file is all zeros when the real programs run, so a crash of one of them is not a finding";
/// The search found no difference, and the run that asks whether any input
/// was compared at all gave no answer.
const NOT_ASKED: &str = "no difference was found, but whether any input gets to the comparison was not settled";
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

/// What a check has found so far.
#[derive(Default)]
struct Found {
    functions: Vec<FunctionReceipt>,
    added: Vec<FunctionRef>,
    removed: Vec<FunctionRef>,
    harnesses: Vec<(FunctionRef, String)>,
}

/// What the range changes, listed before any of it is read.
struct Listed {
    repo: Repo,
    base: String,
    head: String,
    tools: Tools,
    entries: Vec<ChangedFile>,
    c_files: Vec<ChangedFile>,
    headers: Vec<String>,
}

/// What the thread that checks leaves for the one that waits for it.
#[derive(Default)]
struct Shared {
    listed: OnceLock<Listed>,
    found: Mutex<Found>,
}

impl Shared {
    fn found(&self) -> MutexGuard<'_, Found> {
        self.found.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Runs the check. An error means a tool or an input is missing or wrong, or
/// git did not finish within the run cap (no receipt); anything that goes
/// wrong for one function becomes that function's `unknown`.
///
/// No cap ends shipm's own reading of a file, so another thread does the
/// work, and this one waits for it until [`NAMING_GRACE`] after the run cap.
/// Then the check is given up: its programs are killed, its folders removed,
/// and the receipt says of every changed `.c` file that it was not checked.
/// The other thread cannot be ended. It starts nothing more, and is gone when
/// the process ends or its reading does.
pub fn check(opts: &Options, progress: &mut dyn FnMut(&str)) -> Result<Checked> {
    let (since, wait) = (Instant::now(), opts.run_cap.saturating_add(NAMING_GRACE));
    let (shared, started) = (Arc::new(Shared::default()), Started::default());
    let (lines, said) = mpsc::channel::<String>();
    let work = {
        let (opts, shared, started) = (opts.clone(), shared.clone(), started.clone());
        move || {
            started.carry();
            work(&opts, &shared, &mut |line| {
                let _ = lines.send(line.to_string());
            })
        }
    };
    let worker = std::thread::Builder::new().stack_size(STACK_BYTES).spawn(work).context("starting a thread")?;
    loop {
        match said.recv_timeout(wait.saturating_sub(since.elapsed())) {
            Ok(line) => progress(&line),
            // The thread is at its end, and its panic is the check's.
            Err(RecvTimeoutError::Disconnected) => {
                return worker.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            }
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    // Before anything is killed: what then fails is no finding.
    let found = std::mem::take(&mut *shared.found());
    started.stop();
    let cap = opts.run_cap.as_secs();
    let Some(listed) = shared.listed.get() else {
        bail!(
            "the check was given up {} seconds after its run cap ({cap} seconds), before it had listed what the \
               range changes, so there is no result",
            NAMING_GRACE.as_secs()
        );
    };
    listed.repo.forget_worktrees();
    progress(&format!("the check did not end by itself and was given up at its run cap ({cap} seconds)"));
    Ok(given_up(opts, listed, found))
}

/// The result of a check that did not end. What was found before stays, and
/// every changed `.c` file counts as not checked, also one whose functions
/// were all compared: nothing says any more which those are.
fn given_up(opts: &Options, listed: &Listed, found: Found) -> Checked {
    let wanted = |f: &&ChangedFile| opts.only.as_ref().is_none_or(|o| o.path == f.new.path || o.path == f.old.path);
    let c_files = listed.c_files.iter().filter(wanted);
    let attributes = listed.entries.iter().filter(|f| attributes::is_attributes_file(&f.new.path));
    let paths: BTreeSet<&String> = c_files.chain(attributes).map(|f| &f.new.path).collect();
    let unchecked = paths.into_iter().map(|path| UncheckedFile { path: path.clone(), reason: RUN_CAP.into() });
    found.result(opts, listed, unchecked.collect())
}

impl Found {
    /// With the files not checked in full, and every changed path nothing has
    /// spoken of yet.
    fn result(mut self, opts: &Options, listed: &Listed, mut unchecked_files: Vec<UncheckedFile>) -> Checked {
        self.functions.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
        self.added.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
        self.removed.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
        self.harnesses.sort_by(|a, b| (&a.0.path, &a.0.name).cmp(&(&b.0.path, &b.0.name)));
        let named = unchecked_files.iter().map(|f| f.path.clone()).chain(listed.headers.iter().cloned()).collect();
        unchecked_files.extend(others::changed(&listed.entries, &listed.c_files, &named));
        unchecked_files.sort_by(|a, b| (&a.path, &a.reason).cmp(&(&b.path, &b.reason)));
        let receipt = Receipt {
            schema: SCHEMA.to_string(),
            base: listed.base.clone(),
            head: listed.head.clone(),
            tools: listed.tools.clone(),
            bounds: opts.bounds,
            limits: LIMITS.iter().map(|l| l.to_string()).collect(),
            functions: self.functions,
            added: self.added,
            removed: self.removed,
            unchecked_headers: listed.headers.clone(),
            unchecked_files,
        };
        Checked { receipt, harnesses: self.harnesses }
    }
}

/// The check itself, on its own thread.
fn work(opts: &Options, shared: &Shared, progress: &mut dyn FnMut(&str)) -> Result<Checked> {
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
        cflags: opts.cflags.as_deref().map(|cflags| Cflags::read(cflags, repo.root())),
        too_large: None,
        included: BTreeSet::new(),
        sources: [&base, &head].map(|rev| Sources::at(&repo, rev)),
        repo: &repo,
        base: base.clone(),
        head: head.clone(),
        db,
        started: Instant::now(),
        base_tree: None,
        head_tree: None,
        checkout: None,
        checkouts: Checkouts::beside(repo.root()),
        units: HashMap::new(),
        traced: HashMap::new(),
        other_units: Default::default(),
        macros: HashMap::new(),
    };
    let mut unchecked_files = Vec::new();
    // Listed before any function is checked: a check that uses its run cap up
    // leaves git no time, and would end without a receipt.
    let entries = repo.changed_entries(&base, &head)?;
    let c_files = repo.changed_c_files(&base, &head)?;
    let listed = shared.listed.get_or_init(|| Listed {
        repo: repo.clone(),
        base: base.clone(),
        head: head.clone(),
        tools,
        headers: others::headers(&entries),
        entries,
        c_files,
    });
    let (entries, changed_files) = (&listed.entries, &listed.c_files);
    run.too_large = disk::over(&repo, [&base, &head], entries, CHECKOUT_CAP_BYTES)?.map(|bytes| {
        let (takes, cap) = (bytes >> 20, CHECKOUT_CAP_BYTES >> 20);
        format!("the change can take {takes} MB on the disk, and a check writes at most {cap} MB of one")
    });
    let rewritten = Rewritten::read(&repo, &base, &head, changed_files)?;
    // What a `.c` file can include, by any name.
    let not_c = entries.iter().flat_map(|f| [&f.old.path, &f.new.path]).filter(|p| !p.ends_with(".c"));
    let included: BTreeSet<String> = not_c.cloned().collect();
    run.included = included.clone();
    // Every file is read before the first comparison, so that the functions
    // nearest to a change come first in all of them.
    let mut files = Vec::new();
    let mut functions = Vec::new();
    for file in changed_files.iter().cloned() {
        if opts.only.as_ref().is_some_and(|only| only.path != file.new.path && only.path != file.old.path) {
            continue;
        }
        let mut unchecked = |reason: String, progress: &mut dyn FnMut(&str)| {
            progress(&log_line(&format!("{}: not checked: {reason}", file.new.path)));
            unchecked_files.push(UncheckedFile { path: file.new.path.clone(), reason });
        };
        repo.finished()?;
        run.make_room();
        let late = run.time_left().is_zero();
        let read = if late { Err(RUN_CAP.into()) } else { guarded(|| read_file(&repo, &file)) };
        let read = match read {
            Ok(read) => read,
            Err(reason) => {
                unchecked(shorten(&reason), progress);
                continue;
            }
        };
        let (changed, unread) = run.changed(&read, &included);
        if let Some(reason) = unread {
            unchecked(reason, progress);
        }
        let ReadFile { change: fc, new: written, source, .. } = read;
        // The first of a name, as everywhere.
        let mut signatures: HashMap<&str, &CFunction> = HashMap::new();
        for f in &written.functions {
            signatures.entry(&f.name).or_insert(f);
        }
        for cf in changed {
            let fref = FunctionRef { path: cf.path.clone(), name: cf.name.clone() };
            if opts.only.as_ref().is_some_and(|only| *only != fref) {
                continue;
            }
            let signature = signatures.get(cf.name.as_str()).copied().cloned();
            let signature = signature.or_else(|| run.signature(&fc.path, &cf.name));
            functions.push((files.len(), cf, fref, signature));
        }
        files.push((fc, source));
    }
    functions.sort_by_key(|(_, cf, ..)| cf.distance);
    let mut current = None;
    for (file, cf, fref, signature) in functions {
        let (fc, source) = &files[file];
        if current.replace(file) != Some(file) {
            repo.finished()?;
            run.make_room();
        }
        let mut compared = match cf.change {
            FunctionChange::Added => {
                shared.found().added.push(fref);
                continue;
            }
            FunctionChange::Removed => {
                shared.found().removed.push(fref);
                continue;
            }
            FunctionChange::NoTokenChange => {
                let same = Outcome::Same { bounded: false, reason: Some("no token change".into()) };
                Compared { unreached_lines: Some(Vec::new()), ..Compared::outcome(same) }
            }
            FunctionChange::Modified if run.started.elapsed() > opts.run_cap => Compared::unknown(RUN_CAP),
            FunctionChange::Modified => {
                guarded(|| Ok(run.compare(fc, source, &cf.name))).unwrap_or_else(|why| Compared::unknown(shorten(&why)))
            }
        };
        // A function that starts near the run cap has less than its own cap.
        if run.time_left().is_zero() && compared.outcome == (Outcome::Unknown { reason: "time cap".into() }) {
            compared.outcome = Outcome::Unknown { reason: RUN_CAP.into() };
        }
        if rewritten.hold_back(&cf.path, &mut compared.outcome) {
            (compared.unreached_lines, compared.real_runs) = (None, None);
        }
        let why = cf.why.as_deref().map(shorten);
        let shown = why.iter().map(|why| format!(" ({why})")).collect::<String>();
        progress(&log_line(&format!("{}: {}: {}{shown}", cf.path, cf.name, outcome_word(&compared.outcome))));
        let mut found = shared.found();
        if let Some(text) = &compared.harness {
            found.harnesses.push((fref.clone(), text.clone()));
        }
        found.functions.push(FunctionReceipt {
            path: cf.path.clone(),
            name: cf.name.clone(),
            return_type: signature.as_ref().map(|f| f.return_type.clone()).unwrap_or_default(),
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
            outcome: because(compared.outcome, why),
            stand_ins: compared.stand_ins,
            stand_in_types: compared.stand_in_types,
            library_models: compared.library_models,
            unreached_lines: compared.unreached_lines,
            real_runs: compared.real_runs,
        });
    }
    repo.finished()?;
    let found = std::mem::take(&mut *shared.found());
    // A file that could not be read is named once, with that reason.
    let known: BTreeSet<String> = unchecked_files.iter().map(|f| f.path.clone()).collect();
    let wanted = |path: &str| !known.contains(path) && opts.only.as_ref().is_none_or(|only| only.path == path);
    unchecked_files.extend(rewritten.unchecked(wanted));
    let named: BTreeSet<String> = unchecked_files.iter().map(|f| f.path.clone()).collect();
    if opts.only.is_none() {
        let one_sided = [found.added.as_slice(), found.removed.as_slice()];
        unchecked_files.extend(others::outside_functions(changed_files, &found.functions, one_sided, &named));
    }
    Ok(found.result(opts, listed, unchecked_files))
}

/// Has the functions compared that would be the same for their tokens alone.
fn compare_all(functions: &mut [ChangedFunction]) {
    for c in functions.iter_mut().filter(|c| c.change == FunctionChange::NoTokenChange) {
        c.change = FunctionChange::Modified;
    }
}

/// Lists the functions of the file that other files see differently though no
/// token of them changed: a prototype can say it, or a pragma.
fn list_declared(functions: &mut Vec<ChangedFunction>, outside: &Outside, fc: &FileChange, units: [&ParsedUnit; 2]) {
    let [old, new] = units;
    let text = new.unit.text();
    let mut line = 1;
    let mut at = 0;
    for d in new.definitions.iter().flatten() {
        line += text[at..d.span.start].matches('\n').count() as u32;
        at = d.span.start;
        let is_here = new.origins.at(line).is_some_and(|(file, _)| is_file(file, &fc.path));
        let differs = match outside.unknown() {
            Some(_) => outside::declared_in_other_words(&d.name, old, new),
            // A type that changed is followed to whatever uses it.
            None => outside.of(&d.name).iter().any(|found| !matches!(found, Difference::Type(..))),
        };
        if !is_here || !differs || !old.functions.iter().any(|f| f.name == d.name) {
            continue;
        }
        let why = Some("is declared in another way".to_string());
        match functions.iter_mut().find(|c| c.name == d.name) {
            Some(known) if known.change == FunctionChange::NoTokenChange => {
                (known.change, known.why) = (FunctionChange::Modified, why);
            }
            Some(_) => {}
            None => {
                let change = FunctionChange::Modified;
                functions.push(ChangedFunction {
                    path: fc.path.clone(),
                    name: d.name.clone(),
                    change,
                    distance: 1,
                    why,
                });
            }
        }
    }
    functions.sort_by_key(|c| c.distance);
}

/// `outcome` with why the function was compared, where it has room for it.
fn because(outcome: Outcome, why: Option<String>) -> Outcome {
    let Some(why) = why else { return outcome };
    match outcome {
        Outcome::Same { bounded, reason } => {
            Outcome::Same { bounded, reason: Some(reason.map_or(why.clone(), |r| format!("{r}; {why}"))) }
        }
        Outcome::Unknown { reason } => Outcome::Unknown { reason: format!("{reason}; {why}") },
        outcome => outcome,
    }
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
    /// The two revisions; one that has no such file writes nothing.
    old: Written,
    new: Written,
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
    if let (Some(_), Some(_)) = (old_src, new_src) {
        if file.old.id != file.new.id {
            if let Some(diff) = parse_unified_zero(&repo.diff_blobs(&file.old.id, &file.new.id)?).pop() {
                (change.old_ranges, change.new_ranges) = (diff.old_ranges, diff.new_ranges);
            }
        }
    } else {
        // All of a file that is new or gone.
        let all = |src: &Option<String>| src.iter().map(|_| LineRange { start: 1, end: u32::MAX }).collect();
        (change.old_ranges, change.new_ranges) = (all(old_src), all(new_src));
    }
    let read = |src: &Option<String>| src.as_deref().map(Written::read).transpose().map(Option::unwrap_or_default);
    let (old, new) = (read(old_src)?, read(new_src)?);
    Ok(ReadFile { old, new, change, source: sources[1].take().unwrap_or_default() })
}

/// Says so when a change touches lines at file scope that do not read as C.
/// Without `unit` a function changed there goes unmentioned. With it, what
/// the compiler sees of the file at the path beside it, the functions there
/// are known, and only a changed line that nothing in it comes from counts.
fn unread_change(
    written: &Written,
    changed: &[LineRange],
    revision: &str,
    unit: Option<(&ParsedUnit, &str)>,
) -> Option<String> {
    let touches = |start: u32, end: u32| {
        let next = changed.partition_point(|r| r.end < start);
        changed.get(next).is_some_and(|r| r.start <= end)
    };
    let Some((unit, path)) = unit else {
        let LineRange { start, end } =
            written.unread.iter().map(|u| u.lines).find(|lines| touches(lines.start, lines.end))?;
        let which = match start == end {
            true => format!("line {start} of the {revision} revision does"),
            false => format!("lines {start} to {end} of the {revision} revision do"),
        };
        return Some(format!("{which} not read as C, so a function changed there is not listed"));
    };
    let mut lines = written.unread.iter().flat_map(|u| &u.code).filter(|line| touches(**line, **line)).peekable();
    lines.peek()?;
    let text = unit.unit.text().lines().enumerate().filter(|(_, line)| !line.trim().is_empty());
    let compiled: HashSet<u32> = text
        .filter_map(|(i, _)| unit.origins.at(i as u32 + 1))
        .filter_map(|(file, line)| is_file(file, path).then_some(line))
        .collect();
    let line = lines.find(|line| !compiled.contains(line))?;
    Some(format!(
        "line {line} of the {revision} revision does not read as C, and nothing the compiler sees comes from it, so a \
         change there may not be checked"
    ))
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
    /// See [`FunctionReceipt::real_runs`].
    real_runs: Option<u32>,
    /// What the return type and each parameter's type stand for, when the
    /// unit names them through a typedef (see `Parameter::base_type`).
    return_base_type: String,
    base_types: Vec<String>,
    /// The two texts that were compared, once there are any.
    models: Option<[Model; 2]>,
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
            real_runs: None,
            return_base_type: String::new(),
            base_types: Vec::new(),
            models: None,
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
            true => through.into(),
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
    cflags: Option<Cflags>,
    /// Why the head revision is not checked out.
    too_large: Option<String>,
    /// The changed paths that are no `.c` file.
    included: BTreeSet<String>,
    /// The files of the base and of the head revision.
    sources: [Sources<'a>; 2],
    started: Instant,
    base_tree: Option<TempWorktree>,
    head_tree: Option<TempWorktree>,
    /// What the user's checkout holds, read once, for the generated headers
    /// the preprocessing sandbox may read from it, and the folders the base
    /// has files in.
    /// The last is [`Run::as_built`].
    checkout: Option<(CheckoutFiles, BTreeSet<String>, BTreeSet<String>)>,
    /// Whose the links on the way to a header folder are.
    checkouts: Checkouts,
    /// Preprocessed units by (head revision?, path), each parsed once, or
    /// why there is none.
    units: HashMap<(bool, String), ReadUnit>,
    /// The same for the other ways the database compiles a file: which file
    /// they are of, and its units by (head revision?, which way).
    other_units: (String, HashMap<(bool, usize), ReadUnit>),
    /// What the change to each file is, by its path at the head revision.
    traced: HashMap<String, Traced>,
    /// What the build's flags change, by the flags (applied and compared).
    macros: HashMap<(Vec<String>, Vec<String>), Rc<BuildMacros>>,
}

/// Two programs and their first runs on `inputs`, made ahead of the rest. A
/// run asked for a second time is made then.
struct Runs<'a> {
    programs: &'a Programs<'a>,
    inputs: Vec<Vec<InputValue>>,
    first: RefCell<Vec<[Option<Result<ReplayRun>>; 2]>>,
    left: &'a (dyn Fn() -> Duration + Sync),
}

impl<'a> Runs<'a> {
    fn of(
        programs: &'a Programs<'a>,
        inputs: Vec<Vec<InputValue>>,
        left: &'a (dyn Fn() -> Duration + Sync),
    ) -> Runs<'a> {
        let (build_cap, _) = replay_caps(left);
        let first = programs.run_all(&inputs, REPLAY_MEMORY_CAP_MB, build_cap, left);
        Runs { programs, inputs, first: RefCell::new(first.into_iter().map(|runs| runs.map(Some)).collect()), left }
    }

    /// The inputs on which both first runs came to an end that the function
    /// chose.
    fn ended(&self) -> Vec<Vec<InputValue>> {
        let ended = |run: &Option<Result<ReplayRun>>| {
            matches!(run, Some(Ok(ReplayRun { end: End::Returned | End::Stopped(_), .. })))
        };
        let first = self.first.borrow();
        self.inputs
            .iter()
            .zip(first.iter())
            .filter(|(_, runs)| runs.iter().all(ended))
            .map(|(i, _)| i.clone())
            .collect()
    }

    fn run(&self, input: &[InputValue], side: Side) -> Result<ReplayRun> {
        let at = self.inputs.iter().position(|i| i == input);
        let known = at.and_then(|at| self.first.borrow_mut()[at][usize::from(side == Side::New)].take());
        known.unwrap_or_else(|| self.programs.run(input, side, REPLAY_MEMORY_CAP_MB, replay_caps(self.left)))
    }
}

/// How long building a replay may take, and running it.
fn replay_caps(left: &(dyn Fn() -> Duration + Sync)) -> (Duration, Duration) {
    (REPLAY_BUILD_CAP.min(left()), replay::HANG_AFTER.min(left()))
}

/// One run of the search: the inputs its harness tries, the stand-ins it has,
/// and whether every call is as the version wrote it, not one of a stand-in
/// for what it hands over (see [`Wording`]).
///
/// The last run is the wide one, which `same` needs. Whatever else a `same`
/// has to cover goes into that one: into its harness for more inputs, into its
/// stand-ins for what outside code does.
#[derive(Clone, PartialEq)]
struct Try {
    texts: Wording,
    /// It looks at every input that passes a bound; the run about how both
    /// versions end leaves those to the ones before it.
    full: bool,
    /// The try before found no fault in the same code within the same bounds: no
    /// check of the code itself can fail.
    settled: bool,
    harness: Rc<str>,
    stand_ins: String,
    /// The same stand-ins for the other texts, in which the search behind a
    /// shared crash goes on.
    behind: String,
}

/// Which texts of the two versions a [`Try`] is about.
#[derive(Clone, Copy, PartialEq)]
struct Wording {
    /// The calls are as the version wrote them.
    as_written: bool,
    /// Variables a version never sets are filled (see [`handed::filled`]).
    filled: bool,
}

impl Wording {
    const AS_WRITTEN: Wording = Wording { as_written: true, filled: false };
}

impl Try {
    fn generated(&self) -> String {
        format!("{}{}", self.harness, self.stand_ins)
    }

    /// The same run in the text the search behind a shared crash goes on in.
    fn generated_behind(&self) -> String {
        format!("{}{}", self.harness, self.behind)
    }
}

/// What a comparison of a file's functions cannot see for itself.
struct Traced {
    /// The variables that may start with another value.
    starts: BTreeSet<String>,
    /// The words of the assembler code outside every function that changed.
    assembly: BTreeSet<String>,
    differs: Differs,
    /// What other files see of the file's names.
    outside: Outside,
    /// The names of `outside` that are static in one version only and that
    /// another file git tracks holds, each with that file.
    named: BTreeMap<String, String>,
}

/// How much preprocessed text the units kept may hold together. Parsed, a
/// unit takes many times that.
const UNITS_KEPT_BYTES: usize = 16 << 20;

impl Run<'_> {
    /// Before going on to another file: drops the units, once they are large.
    /// A file that is come back to is then read again.
    fn make_room(&mut self) {
        let kept: usize = self.units.values().flatten().map(|unit| unit.unit.text().len()).sum();
        if kept > UNITS_KEPT_BYTES {
            self.units.clear();
        }
    }

    /// The functions of a file that changed, and why they may not be all of
    /// them. `included` are the changed paths that are no `.c` file.
    fn changed(&mut self, file: &ReadFile, included: &BTreeSet<String>) -> (Vec<ChangedFunction>, Option<String>) {
        let ReadFile { change: fc, old, new, .. } = file;
        let mut changed = changed_in_text(fc, &old.functions, &new.functions);
        let unread = |units: [Option<(&ParsedUnit, &str)>; 2]| {
            unread_change(new, &fc.new_ranges, "head", units[1])
                .or_else(|| unread_change(old, &fc.old_ranges, "base", units[0]))
        };
        let in_text = unread([None, None]);
        let headers = included.iter().any(|path| build::is_header(path));
        let same_text = changed.iter().all(|c| c.change == FunctionChange::NoTokenChange);
        let one_sided = matches!(fc.status, ChangeStatus::Added | ChangeStatus::Deleted);
        if one_sided && in_text.is_none() {
            return (changed, None);
        }
        let compiled = match self.started.elapsed() > self.opts.run_cap {
            true => Err(RUN_CAP.to_string()),
            false => guarded(|| {
                let before = (fc.status != ChangeStatus::Added).then(|| self.unit_of(fc, false)).transpose();
                let after = (fc.status != ChangeStatus::Deleted).then(|| self.unit_of(fc, true)).transpose();
                let (before, after) = (before.map_err(|why| anyhow!(why))?, after.map_err(|why| anyhow!(why))?);
                if before.iter().chain(&after).any(|unit| unit.definitions.is_none()) {
                    bail!("its brackets do not pair up once it is preprocessed");
                }
                let (before, after) = (before.as_deref(), after.as_deref());
                let old = changed::Version { path: &fc.old_path, written: &old.functions, unit: before };
                let new = changed::Version { path: &fc.path, written: &new.functions, unit: after };
                let note = unread([before.map(|u| (u, old.path)), after.map(|u| (u, new.path))]);
                let read = |unit: &ParsedUnit| {
                    let named = unit.origins.files().iter().map(|f| f.strip_prefix("./").unwrap_or(f));
                    named.into_iter().any(|f| included.contains(f))
                };
                let reads_changed = before.into_iter().chain(after).any(read);
                let mut changes = changed_in_units(fc, &changed, &old, &new);
                let flags = self.flags_of(fc).map_err(|why| anyhow!(why))?;
                let visibility = flags.compared.iter().rev().find_map(|flag| flag.strip_prefix("-fvisibility="));
                let outside = match (before, after) {
                    (Some(before), Some(after)) => {
                        let outside = Outside::compare(&self.tc, [before, after], visibility, PREPROCESS_CAP);
                        list_declared(&mut changes.functions, &outside, fc, [before, after]);
                        outside
                    }
                    _ => Outside::default(),
                };
                Ok((changes, outside, note, reads_changed))
            }),
        };
        match compiled {
            Ok((Changes { mut functions, starts, unused, assembly, differs }, outside, note, reads_changed)) => {
                // To another compiler, or with the flags of another build, a
                // line that is dropped here can be code.
                let only_comments = same_text && !headers && !reads_changed && old.beside == new.beside;
                let is_built_otherwise = self.another_compiler(fc).is_some() || !self.other_builds(fc).is_empty();
                if !only_comments && is_built_otherwise {
                    compare_all(&mut functions);
                }
                let in_assembly = "assembler code outside every function changed, and what it changes is not checked";
                let note = note.or_else(|| (!assembly.is_empty()).then(|| in_assembly.to_string()));
                let (named, is_static) = self.named_elsewhere(fc, &outside);
                self.traced.insert(fc.path.clone(), Traced { starts, assembly, differs, outside, named });
                // Of a file without any function, `others` says it.
                let has_functions = !old.functions.is_empty() || !new.functions.is_empty();
                let unused = unused.first().filter(|_| has_functions).map(|first| {
                    let others =
                        if unused.len() > 1 { format!(" and {} more", unused.len() - 1) } else { String::new() };
                    shorten(&format!(
                        "{first}{others} changed and no function of this file uses it; what other files do with it is \
                         not checked"
                    ))
                });
                let notes: Vec<String> = note.into_iter().chain(unused).chain(is_static).collect();
                (functions, (!notes.is_empty()).then(|| notes.join("; ")))
            }
            Err(why) => {
                // Unchanged text says nothing about what the compiler sees.
                compare_all(&mut changed);
                let beside = !one_sided && (headers || old.beside != new.beside);
                let missed =
                    || format!("{}; a function changed only through a macro or a header is not listed", shorten(&why));
                (changed, in_text.or_else(|| beside.then(missed)))
            }
        }
    }

    /// Of the names in `outside` that are static in one version only, those
    /// that another file git tracks holds, in either revision, and a line
    /// about the others. Only another file can get another definition.
    fn named_elsewhere(&self, fc: &FileChange, outside: &Outside) -> (BTreeMap<String, String>, Option<String>) {
        let is_static = |found: &[Difference]| found.iter().any(|d| matches!(d, Difference::Static { .. }));
        let names: BTreeSet<&str> =
            outside.iter().filter(|(_, found)| is_static(found)).map(|(name, _)| name).collect();
        let mut named = BTreeMap::new();
        for (rev, path) in [(&self.head, &fc.path), (&self.base, &fc.old_path)] {
            match self.repo.naming(rev, &names, path) {
                Ok(found) => found.into_iter().for_each(|(name, file)| _ = named.entry(name).or_insert(file)),
                // Then any of them may be named anywhere.
                Err(_) => names.iter().for_each(|name| _ = named.entry(name.to_string()).or_default()),
            }
        }
        let mut alone = names.iter().filter(|name| !named.contains_key(**name));
        let line = alone.next().map(|first| {
            let more = match alone.count() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            shorten(&format!(
                "{first}{more} became static or stopped being so, and no other file that git tracks names it"
            ))
        });
        (named, line)
    }

    /// Why a `same` for `name` says too little: other files see it, or a
    /// variable or an outside function it uses, differently in each version.
    fn seen_differently(&self, path: &str, name: &str, units: [&ParsedUnit; 2]) -> Option<String> {
        let Traced { outside, named, .. } = self.traced.get(path)?;
        if let Some(why) = outside.unknown() {
            return Some(Difference::Unknown(why.to_string()).sentence(name));
        }
        let differs = |name: &str, is_called: bool| {
            outside.of(name).iter().find_map(|found| match found {
                Difference::Static { .. } => {
                    let file = named.get(name).filter(|_| !is_called)?;
                    let file = if file.is_empty() { "another file" } else { file };
                    Some(format!("{}, and {file} names it, so it may get another definition", found.sentence(name)))
                }
                found => Some(found.sentence(name)),
            })
        };
        if outside.is_empty() {
            return None;
        }
        if let Some(why) = differs(name, false) {
            return Some(why);
        }
        let mut names = BTreeSet::new();
        for unit in units {
            // What the syntax tree does not know for a variable of the file
            // counts by its name alone.
            let known = unit.unit.file_scope_variables();
            let functions = unit.unit.defined_functions();
            let used = unit.unit.names_used(name).into_iter();
            names.extend(used.filter(|n| !known.contains_key(n) && !functions.contains(n)));
            names.extend(unit.unit.reachable(name).globals);
        }
        let is_called = |name: &str| units.iter().any(|unit| unit.prototypes.iter().any(|p| p.name == name));
        names.iter().find_map(|used| differs(used, is_called(used)))
    }

    /// The signature of a function that only the compiler sees.
    fn signature(&self, path: &str, name: &str) -> Option<CFunction> {
        let unit = self.units.get(&(true, path.to_string()))?.as_ref().ok()?;
        unit.functions.iter().find(|f| f.name == name).cloned()
    }

    /// One revision of a changed file, as [`Run::unit`] gives it.
    fn unit_of(&mut self, fc: &FileChange, head: bool) -> Result<Rc<ParsedUnit>, String> {
        let flags = self.flags_of(fc)?;
        self.unit(head, if head { &fc.path } else { &fc.old_path }, &flags)
    }

    /// The flags of a file's build, or why its functions cannot be checked.
    fn flags_of(&self, fc: &FileChange) -> Result<Flags, String> {
        let flags = match build::build_info(self.db.as_ref(), self.cflags.as_ref(), &fc.path) {
            BuildInfo::Missing => return Err("no build information".into()),
            BuildInfo::Flags(flags) => {
                Flags { applied: build::repo_relative(&flags.applied, self.repo.root()), ..flags }
            }
        };
        match &flags.refused {
            Some(why) => Err(self.scrub(why, Path::new("/nonexistent"))),
            None => Ok(flags),
        }
    }

    /// Until no other file is read and no function goes on.
    fn time_left(&self) -> Duration {
        let end = self.opts.run_cap.saturating_add(NAMING_GRACE - LAST_FILE);
        end.saturating_sub(self.started.elapsed())
    }

    /// What is left of the run cap itself, where the tools that read a file
    /// for a later comparison stop.
    fn reading_left(&self) -> Duration {
        self.opts.run_cap.saturating_sub(self.started.elapsed())
    }

    /// The other ways the database compiles the file.
    fn other_builds(&self, fc: &FileChange) -> Vec<Flags> {
        build::other_builds(self.db.as_ref(), self.cflags.as_ref(), &fc.path)
    }

    /// Why finding no difference in the file says nothing about its build.
    fn another_compiler(&self, fc: &FileChange) -> Option<String> {
        let compiler = self.flags_of(fc).ok()?.compiler?;
        another_compiler(&compiler, &self.tc.cc)
    }

    /// Compares `name` in the file `change` is about, whose head revision
    /// reads `source`.
    fn compare(&mut self, change: &FileChange, source: &str, name: &str) -> Compared {
        let (old, new) = match (self.unit_of(change, false), self.unit_of(change, true)) {
            (Ok(old), Ok(new)) => (old, new),
            (Err(why), _) | (_, Err(why)) => return Compared::unknown(why),
        };
        for unit in [&new, &old] {
            if let Some(misread) = unit.misread(name) {
                return Compared::unknown(format!(
                    "the definition of {misread} does not read as C to shipm, so what it does is not known"
                ));
            }
        }
        if let Some(why) = probe::depends(name, &old, &new) {
            return Compared::unknown(why);
        }
        let work = match tools::folder(tempfile::Builder::new().prefix("shipm-fn-")) {
            Ok(dir) => dir,
            Err(e) => return Compared::unknown(format!("{e:#}")),
        };
        let mut compared = match self.compare_units(name, &old, &new, change, source, work.path()) {
            Ok(compared) => compared,
            Err(e) => Compared::unknown(self.scrub(&format!("{e:#}"), work.path())),
        };
        // A finding is a difference between the versions as this gcc reads
        // them, in one of the builds; that there is none says nothing about
        // another compiler, or about another build of the same file. Behind a
        // crash both versions share, "no other difference" says as much. Nor
        // does it say anything when the model checker took a type for
        // something else than gcc does.
        if found_nothing(&compared.outcome) {
            let unseen = || self.unseen_change(&change.path, name, &old, &new).map(|why| shorten(&why));
            let unseen = endings::unseen(name, &old.unit, &new.unit)
                .or_else(|| observed::unseen(name, &old.unit, &new.unit).unwrap_or_else(|e| Some(format!("{e:#}"))))
                .or_else(unseen);
            let why = unseen.or_else(|| {
                // A finding was replayed on what gcc compiles. That there is
                // none rests on the model checker's reading of the code.
                let hit_bound = matches!(compared.outcome, Outcome::Same { bounded: true, .. });
                let other = old
                    .read_otherwise(name)
                    .or_else(|| new.read_otherwise(name))
                    .map(|why| self.scrub(&why, work.path()))
                    .or_else(|| audit::constructor_with_parameters(&old, &new))
                    .or_else(|| self.another_compiler(change))
                    .or_else(|| self.seen_differently(&change.path, name, [&old, &new]))
                    .or_else(|| {
                        promises::differ(
                            name,
                            [&old, &new].map(|v| facts::Version { unit: v.unit.text(), index: &v.declared }),
                        )
                    })
                    .or_else(|| self.not_in_every_build(change, name, [&old, &new]))
                    .or_else(|| self.types_differ(name, [&old, &new], compared.models.as_ref(), work.path()))
                    .or_else(|| blind::unseen(name, &old, &new, &self.opts.bounds, hit_bound));
                other.map(|why| format!("no difference found, but {why}"))
            });
            if let Some(why) = why {
                (compared.unreached_lines, compared.real_runs) = (None, None);
                leave_open(&mut compared.outcome, why);
            }
        }
        compared
    }

    /// The type `name` uses that the model checker takes for something else
    /// than gcc does, in either version. `models` is what it was given, and
    /// `work` the function's work folder.
    fn types_differ(
        &self,
        name: &str,
        [old, new]: [&ParsedUnit; 2],
        models: Option<&[Model; 2]>,
        work: &Path,
    ) -> Option<String> {
        let Some(models) = models else { return Some("the types it uses could not be measured".into()) };
        let versions = [old, new].map(|v| facts::Version { unit: v.unit.text(), index: &v.declared });
        let cap = self.opts.time_cap.min(TYPES_CAP).min(self.time_left());
        let why = facts::differ(&self.tc, &work.join("types"), name, versions, models, cap)?;
        Some(self.scrub(&why, work))
    }

    /// Why two versions that compare as the same may still differ: `name`
    /// reaches a variable whose initial value may have changed, and both
    /// versions start from one value of a variable that can change (a
    /// constant that both define keeps its own in each); or it reaches
    /// assembler code that changed, which the model checker does not read.
    fn unseen_change(&self, path: &str, name: &str, old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
        let Traced { starts, assembly, .. } = self.traced.get(path)?;
        if starts.is_empty() && assembly.is_empty() {
            return None;
        }
        let units = [old, new];
        let keeps_its_own = |variable: &str| {
            units.iter().all(|unit| {
                let declared = unit.unit.file_scope_variables();
                let constant = |decl: &String| global_kind(decl, &unit.types) == GlobalKind::Constant;
                unit.unit.defined_variables().contains(variable) && declared.get(variable).is_some_and(constant)
            })
        };
        let reached = units.map(|unit| unit.unit.reachable(name).globals);
        if let Some(variable) = reached.iter().flatten().find(|g| starts.contains(*g) && !keeps_its_own(g)) {
            return Some(format!(
                "no difference while {variable} starts with the same value in both versions, but its initial value may \
                 not be the same"
            ));
        }
        let used = units.map(|unit| unit.unit.names_used(name));
        let symbol = used.iter().flatten().find(|n| assembly.contains(*n))?;
        Some(format!(
            "assembler code outside every function changed, and it names {symbol}, which this function reaches"
        ))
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
        let deadline = Instant::now() + self.opts.time_cap.min(self.time_left());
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
        let mut elsewhere = Vec::new();
        for g in &reached {
            let (Some(old_decl), Some(decl)) = (old_vars.get(g), new_vars.get(g)) else { continue };
            let (defined_in_old, defined_in_new) = (old_defined.contains(g), new_defined.contains(g));
            // What is left out here, `audit::unseen` looks for before a `same`.
            let kinds = [global_kind(old_decl, &old.types), global_kind(decl, types)];
            if !defined_in_old && !defined_in_new && kinds != [GlobalKind::Tracked, GlobalKind::Tracked] {
                elsewhere.push(g.clone());
                continue;
            }
            // `const` in one version only: neither a constant of both nor one
            // that can start from any value.
            if matches!(
                kinds,
                [GlobalKind::Constant, GlobalKind::Tracked] | [GlobalKind::Tracked, GlobalKind::Constant]
            ) {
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
        if let Some(why) = audit::attribute_objection(name, old, new) {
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
        let (old_plan, new_plan) = match Plan::pair((old_f, &old.types), (f, types), &globals, bounds) {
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
        // So does what a call may hand over the address of: it is told by its
        // name (see `handed::objects`).
        let taken = old_unit.functions_as_values(name);
        let own_functions = old_unit.defined_functions();
        strip.extend(reached.iter().filter(|g| old_defined.contains(*g)).map(String::as_str));
        strip.extend(taken.iter().filter(|f| own_functions.contains(*f)).map(String::as_str));
        let mut renamed: BTreeSet<String> = old_defined.clone();
        renamed.extend(tracked.iter().map(|g| g.to_string()));
        let old_text = Unit::parse(old_unit.strip_static(&strip))?.with_suffix(&tag.apply(OLD_SUFFIX), &renamed);
        // The new unit: its functions are renamed too, so that none of them
        // answers a call meant for the C library or for the old version. Its
        // variables keep their names. A non-static `inline` target has no
        // external definition at -O0.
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
        let (mut old_model, old_text) = texts(old_text, old_unit, &old_endings)?;
        let (mut new_model, new_text) = texts(new_text, new_unit, &new_endings)?;
        // CBMC takes an enum for a signed number, and gcc for an unsigned one,
        // so it is told in the texts it is given and nowhere else. What is
        // generated for the model names the new version's types.
        let model = |text: &str, unit: &Unit, suffix: &str| {
            let suffix = tag.apply(suffix);
            let endings = endings::anywhere(unit);
            let stand_ins =
                endings.iter().map(|e| (e.stand_in, e.name)).chain(renames.iter().map(|(from, to)| (*to, *from)));
            let stand_ins = stand_ins.map(|(name, source)| (tag.apply(name), source.to_string())).collect();
            Model::of(text, &format!("{name}{suffix}"), &suffix, &tag).with_stand_ins(stand_ins, endings.len())
        };
        let models = [model(&old_model, old_unit, OLD_SUFFIX), model(&new_model, new_unit, NEW_SUFFIX)];
        let tell = |new: &str| models[1].tell(new);

        // CBMC's tools get a folder that no program of either version is
        // given. The names end in .i: the units are preprocessed already, and
        // a second time a `#define` that a macro printed would take effect.
        let model_dir = dir.join("model");
        let files = [PathBuf::from("new.i"), PathBuf::from("old.i")];
        fs::create_dir(&model_dir)?;
        let mut known = Known {
            tag: tag.clone(),
            target: name.to_string(),
            stand_ins: BTreeSet::new(),
            harness_calls: harness::LIBRARY_CALLS.iter().map(|n| n.to_string()).collect(),
            harness_names: BTreeSet::new(),
            old_assumes: false,
            old_pure: old.source.pure(),
            new_pure: new.source.pure(),
            without_pointers: without_pointers([&old.types, &new.types]),
        };
        // Links both versions' texts with this generated text and audits the
        // program that comes out: it, or why there is nothing to check.
        let link = |texts: [&str; 2], generated: &str, known: &Known| -> Result<Result<Vec<Function>, String>> {
            fs::write(model_dir.join("old.i"), models[0].tell(texts[0])?)?;
            fs::write(model_dir.join("new.i"), tell(&format!("{}{}", texts[1], tag.apply(generated)))?)?;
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
        let mut linked = (Wording::AS_WRITTEN, format!("{}{}", new_plan.model(ends_runs), none.model()));
        // A call that hands over something after `...` has a name of its own
        // in it, so that it also shows the types of that. Where the names do
        // not compile the calls keep their own, and nothing is `same`.
        let declared = [old.prototypes.as_slice(), new.prototypes.as_slice()];
        let open_ended = variadic::open_ended(&used, &defined_functions, &no_return, declared);
        let mut calls = Calls::find([&old_model, &new_model], &open_ended)?;
        let mut marked = None;
        if !calls.is_empty() {
            let [old_marked, new_marked] = calls.marked([&old_model, &new_model], &tag);
            if let Ok(Ok(program)) = link([&old_marked, &new_marked], &linked.1, &known) {
                let enums = match program.iter().any(Function::hands_an_enum) {
                    true => cbmc::enums(&self.tc, &model_dir, left()).unwrap_or_default(),
                    false => BTreeMap::new(),
                };
                marked = Some(calls.read(program, &tag, &enums));
            }
        }
        let program = match marked {
            Some(program) => audit::objection(&program, &known).map_or(Ok(program), Err),
            None => link([&old_model, &new_model], &linked.1, &known)?,
        };
        let program = match program {
            Ok(program) => program,
            Err(why) => return Ok(Compared::unknown(why)),
        };
        // From here on these calls go to stand-ins that name what they are
        // given. The programs that call the real library keep their text.
        let replayed =
            [calls.typed(0, &old_text, &old.prototypes, &tag)?, calls.typed(1, &new_text, &new.prototypes, &tag)?];
        let as_written = [old_model.clone(), new_model.clone()];
        if !calls.is_empty() {
            // What was linked last has a name for each call.
            linked.1.clear();
        }
        if !calls.with().is_empty() {
            old_model = calls.typed(0, &old_model, &old.prototypes, &tag)?;
            new_model = calls.typed(1, &new_model, &new.prototypes, &tag)?;
        }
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
        let outside = stubs::outside_functions(&undefined, &used);
        let library_models = stubs::library_models(&undefined, &used);
        let declared = [(old.prototypes.as_slice(), &old.types), (new.prototypes.as_slice(), types)];
        let uncompared = variadic::uncompared(&program, &known, &outside.iter().cloned().collect(), declared);
        if let Some(name) =
            stubs::declared_differently(&outside, (&old.prototypes, &old.types), (&new.prototypes, types))
        {
            return Ok(Compared::unknown(format!(
                "outside function {name} is declared differently in each version, so its calls cannot be compared"
            )));
        }
        let uncompared = uncompared.or_else(|| {
            declared.iter().find_map(|(prototypes, types)| stubs::not_compared(&outside, prototypes, types))
        });
        if let Some(why) = audit::undeclared_arguments(&program, &outside, [&old.prototypes, &new.prototypes]) {
            return Ok(Compared::unknown(why));
        }
        known.stand_ins = outside.iter().cloned().collect();
        // What `same` would leave open: something outside code is handed and
        // nothing compares, or could write and the model does not.
        let compared: BTreeSet<String> = tracked.iter().map(|g| g.to_string()).collect();
        let variables = [Variables::read(old_unit, &old.types, name), Variables::read(new_unit, types, name)];
        let mut written = writes::parameters(&outside, declared);
        let tracked_globals = globals.iter().filter(|g| compared.contains(&g.name));
        let declared = [&old.no_return, &new.no_return];
        // What a call shows of the variables neither version writes is the
        // same in both, and comparing it takes the model checker long.
        let changes = audit::written(&program, &known);
        let is_shown = |g: &&Global| compared.contains(&g.name) && changes.variables.contains(&g.name);
        let shown: Vec<Global> = globals.iter().filter(is_shown).cloned().collect();
        let shows_errno = errno && changes.stores;
        let uses = Uses::of(old_unit, name)?.and(Uses::of(new_unit, name)?);
        let library = library::open(&undefined, uses);
        known.stand_ins.extend(library.names.iter().cloned());
        let objects = handed::objects(name, (old_unit, &old.types), (new_unit, types), &outside, &tracked);
        known.harness_names = objects.iter().flat_map(|o| o.in_both()).map(|name| tag.apply(name)).collect();
        // A version that writes through no pointer leaves them as they were.
        let shown_buffers = if changes.stores { plan.buffers() } else { Vec::new() };
        let names = Handed { objects, buffers: plan.buffers() };
        let stand_ins = StandIns::new(&outside, &new.prototypes, bounds, types, declared).map(|all| {
            all.with_assert(asserts)
                .with_endings(all_endings)
                .showing(&shown, shows_errno, types)
                .with_library(library, ends_runs)
                .naming(names.clone())
                .showing_buffers(shown_buffers.clone())
        });
        let with_more = |all: &StandIns| all.clone().with_more(calls.with(), &new.prototypes, types);
        let (plain_stand_ins, model_stand_ins) = match stand_ins.and_then(|all| Ok((with_more(&all)?, all))) {
            Ok((with_more, plain)) => (plain, with_more),
            Err(u) => return Ok(Compared::unknown(format!("unsupported: {}", u.0))),
        };
        // `sscanf` writes to what follows the format.
        written.modelled.extend(model_stand_ins.pointers_after_the_named());
        let open = uncompared.or_else(|| {
            let [was, is] = &variables;
            audit::unmodelled_writes(&program, &known, &compared, &written, (was, &old.types), (is, types))
        });

        // Outside calls go to the real C library first: what that pair of
        // programs shows needs no stand-in's answer. It links only when the
        // library is all the outside code there is. In the other pair each
        // version has stand-ins for what it calls, from its own prototypes.
        // The real library sets errno too, so there it counts only for a
        // function that names it.
        let programs = |(folder, afar): (&str, bool),
                        texts: [&str; 2],
                        errno: bool,
                        stand_ins: &dyn Fn(&ParsedUnit) -> Result<StandIns, Unsupported>| {
            let text = |unit: &ParsedUnit, text: &str, plan: &Plan, side: Side| {
                let endings = if side == Side::Old { &old_endings } else { &new_endings };
                let stand_ins = stand_ins(unit)?.with_assert(asserts).with_endings(endings.clone()).in_program_of(side);
                let plan = plan.clone().with_errno(errno).from_afar(afar);
                let plan = if stand_ins.may_be_handed_more() || !shown_buffers.is_empty() {
                    plan.naming_buffers()
                } else {
                    plan
                };
                let generated = format!("{}{}", plan.replay(side), stand_ins.replay());
                let text = format!("{text}{}", tag.apply(&generated));
                stubs::with_own_names(text, &stand_ins.functions(), &tag).map_err(|e| Unsupported(format!("{e:#}")))
            };
            Programs::new(
                &self.tc,
                &tag,
                dir.join(folder),
                text(old, texts[0], &old_plan, Side::Old),
                text(new, texts[1], &new_plan, Side::New),
            )
        };
        let library_programs = |to| programs(to, [&old_text, &new_text], names_errno, &|_| Ok(StandIns::none()));
        let library = library_programs(("library", false));
        let stand_in_programs = |to, text: bool| {
            programs(to, [&replayed[0], &replayed[1]], errno, &|unit| {
                let used = unit.unit.names_used(name);
                let outside: Vec<String> = outside.iter().filter(|n| used.contains(*n)).cloned().collect();
                let all = StandIns::new(&outside, &unit.prototypes, bounds, &unit.types, [&unit.no_return; 2])?
                    .with_more(calls.with(), &unit.prototypes, &unit.types)?
                    .showing(&shown, shows_errno, &unit.types)
                    .naming(names.clone())
                    .showing_buffers(shown_buffers.clone());
                Ok(if text { all } else { all.without_text() })
            })
        };
        let stand_ins = stand_in_programs(("stand-ins", false), true);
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
        let mut answers = model_stand_ins.number_types(types);
        answers.retain(|_, t| !t.answer.is_empty());
        let mut numbers = plan.numbers(types);
        for (name, t) in &answers {
            numbers.add(&format!("shipm_rets_{name}"), "", &t.answer);
        }
        // Small unwind bounds first: most differences show within a loop
        // iteration or two, and a run at the full bound can outgrow the time
        // or memory cap where a small one finishes in seconds.
        // One link for each generated text, not for each bound.
        let hit = RefCell::new(HitBounds::default());
        let typed = [old_model.clone(), new_model.clone()];
        // A variable that a version never sets holds what the replay has there
        // in the tries that compare what is handed over. `None` when there is
        // no such variable.
        let fill = |texts: &[String; 2]| -> Result<Option<[String; 2]>> {
            let one = |text: &str, unit: &Unit, suffix: &str, types: &Typedefs| {
                handed::filled(text, &unit.reachable(name).functions, &tag.apply(suffix), types, &tag)
            };
            let filled =
                [one(&texts[0], old_unit, OLD_SUFFIX, &old.types)?, one(&texts[1], new_unit, NEW_SUFFIX, types)?];
            let [old, new] = filled.each_ref().map(Option::is_some);
            let or_as_is = |k: usize, filled: Option<String>| filled.unwrap_or_else(|| texts[k].clone());
            let [was, is] = filled;
            Ok((old || new).then(|| [or_as_is(0, was), or_as_is(1, is)]))
        };
        let filled = match model_stand_ins.may_be_handed_more() {
            true => [fill(&as_written)?, fill(&typed)?],
            false => [None, None],
        };
        let has_unset = filled.iter().any(Option::is_some);
        // The unwind bound of the last run, and the largest one to go to.
        let (unwound, deepest) = (Cell::new(bounds.unwind), Cell::new(bounds.unwind));
        let mut search = |t: &Try| -> Outcome {
            let generated = t.generated();
            let own = if t.texts.as_written { &as_written } else { &typed };
            let [was, is] = match &filled[!t.texts.as_written as usize] {
                Some(filled) if t.texts.filled => filled,
                _ => own,
            };
            if (t.texts, &generated) != (linked.0, &linked.1) {
                match link([was, is], &generated, &known) {
                    Ok(Ok(_)) => linked = (t.texts, generated),
                    Ok(Err(reason)) => return Outcome::Unknown { reason },
                    Err(e) => return Outcome::Unknown { reason: format!("{e:#}") },
                }
            }
            let mut schedule = unwind_schedule(bounds.unwind);
            schedule.retain(|unwind| *unwind <= deepest.get());
            deepen(&schedule, |unwind| {
                unwound.set(unwind);
                let time_cap = || Ok(Outcome::Unknown { reason: "time cap".into() });
                if left().is_zero() {
                    return time_cap();
                }
                let bounds_now = Bounds { unwind, ..*bounds };
                let run = if t.settled { cbmc::run_settled } else { cbmc::run };
                let mut found = run(&self.tc, &model_dir, &tag, &bounds_now, left())?;
                if has_constructors && !found.timed_out && !found.take_started() {
                    return Ok(Outcome::Unknown { reason: NEVER_STARTED.into() });
                }
                if t.full {
                    *hit.borrow_mut() = HitBounds::of(&found, &bounds_now);
                }
                numbers.store(&mut found);
                match settle(&found, &replays, crash_doubt.as_deref(), t.full && unwind == bounds.unwind) {
                    // A replay the cap cut short says nothing more than that.
                    Outcome::Unknown { .. } if left().is_zero() => time_cap(),
                    outcome => Ok(outcome),
                }
            })
        };
        // One try after the other, each only when the one before found nothing:
        // what a pointer leads to is costlier to compare than a number and shows
        // less, and so is what a call hands over after `...`, which can be most
        // of what there is. The last one compares everything and has outside
        // code write what it can reach, and `same` needs its answer. No replay
        // shows such a write, so where the last one ends in nothing but that,
        // everything is compared once more without them.
        let without_more = model_stand_ins.without_more();
        let writing = match &open {
            Some(_) => model_stand_ins.clone(),
            None => model_stand_ins.writing(Writes::new(tracked_globals, errno), &written),
        };
        let started = || if has_constructors { plan.clone().after_constructors() } else { plan.clone() };
        let named = |stand_ins: &StandIns| match stand_ins.need_buffers() {
            true => started().naming_buffers(),
            false => started(),
        };
        let harness = |stand_ins: &StandIns| -> Rc<str> { named(stand_ins).model(ends_runs).into() };
        // The text of `stand_ins`, and whether it is for the filled texts: a
        // try that compares numbers alone looks at every value an unset
        // variable can hold.
        let text = |stand_ins: &StandIns| match has_unset && stand_ins.are_handed_more() {
            true => (stand_ins.clone().in_filled().model(), true),
            false => (stand_ins.model(), false),
        };
        // The first two leave the calls as they are written: one stand-in for
        // `printf` costs less than one for each way it is called. The first one
        // compares the least beside the results: what a call was handed makes a
        // finding `conditional`, and the search ends at the first.
        let plain = |stand_ins: StandIns, behind: StandIns, settled: bool| {
            let (text, filled) = text(&stand_ins);
            Try {
                texts: Wording { as_written: true, filled },
                full: true,
                settled,
                harness: harness(&stand_ins),
                stand_ins: text,
                behind: behind.model(),
            }
        };
        let all = |stand_ins: &StandIns| {
            let (text, filled) = text(stand_ins);
            Try {
                texts: Wording { as_written: calls.with().is_empty(), filled },
                full: true,
                settled: false,
                harness: harness(stand_ins),
                behind: stand_ins.model(),
                stand_ins: text,
            }
        };
        let without_writes = |wide: &Try, stand_ins: StandIns| {
            let (text, _) = text(&stand_ins);
            writing.is_writing().then(|| Try { behind: stand_ins.model(), stand_ins: text, ..wide.clone() })
        };
        let mut tries = vec![
            plain(plain_stand_ins.with_numbers_only(), without_more.without_text(), false),
            // The one before found no fault in the code.
            plain(plain_stand_ins.clone(), without_more, true),
        ];
        // What a version does with a variable that neither it nor outside code
        // set is looked at with the writes too, and with what a call hands over
        // after `...`, before such variables are filled.
        let is_first_unfilled = has_unset && (writing.is_writing() || !calls.with().is_empty());
        if is_first_unfilled {
            tries.push(all(&writing.without_text()));
        }
        tries.push(all(&writing));
        tries.dedup_by(|b, a| Try { settled: a.settled, ..b.clone() } == *a);
        let still = without_writes(&all(&writing), model_stand_ins.clone())
            .filter(|t| !tries.iter().any(|other| Try { settled: t.settled, ..other.clone() } == *t));
        let mut tried = tries.remove(0);
        let mut outcome = search(&tried);
        // Every later try starts from equal results, so what it finds is told
        // by a call.
        let is_conditional = |found: &Outcome| matches!(found, Outcome::Conditional { .. });
        let mut may_need_no_answer = is_conditional(&outcome);
        while matches!(outcome, Outcome::Same { .. }) && !tries.is_empty() {
            tried = tries.remove(0);
            outcome = search(&tried);
        }
        let shows = |found: &Outcome| !matches!(found, Outcome::Unknown { .. } | Outcome::Same { .. });
        let had_writes = tries.len() <= is_first_unfilled as usize;
        if let (Outcome::Unknown { .. }, true, Some(still)) = (&outcome, had_writes, still) {
            let found = search(&still);
            if shows(&found) {
                (outcome, tried) = (found, still);
            }
        }
        // Then the inputs on which both versions end their run, with the same
        // writes. What passes a bound was looked at above.
        let versions = [
            Version { unit: old_unit, endings: &old_endings, no_return: &old.no_return },
            Version { unit: new_unit, endings: &new_endings, no_return: &new.no_return },
        ];
        let at_ends = |stand_ins: StandIns| {
            let stand_ins = stand_ins.comparing_ends();
            Try { harness: named(&stand_ins).ends().into(), full: false, ..all(&stand_ins) }
        };
        let was_same = matches!(outcome, Outcome::Same { .. });
        let ends = versions.iter().all(|v| endings::can_end(name, v)).then(|| {
            let ends = at_ends(writing.clone());
            (has_unset.then(|| at_ends(writing.without_text())).filter(|first| *first != ends), ends)
        });
        // The same without the writes, where they may be all that differs.
        let ends_without_writes = |ends: &Try| without_writes(ends, model_stand_ins.clone().comparing_ends());
        let ends = ends.map(|(first, ends)| {
            if let (Outcome::Same { bounded, .. }, Some(first)) = (&outcome, &first) {
                let bounded = *bounded;
                outcome = match search(first) {
                    Outcome::Same { bounded: cut, .. } => Outcome::Same { bounded: bounded || cut, reason: None },
                    open @ Outcome::Unknown { .. } => {
                        ends_without_writes(&ends).map(|t| search(&t)).filter(shows).unwrap_or(open)
                    }
                    found => found,
                };
            }
            ends
        });
        if let (Outcome::Same { bounded, .. }, Some(ends)) = (&outcome, &ends) {
            let bounded = *bounded;
            outcome = match search(ends) {
                Outcome::Same { bounded: cut, .. } => Outcome::Same { bounded: bounded || cut, reason: None },
                open @ Outcome::Unknown { .. } => {
                    ends_without_writes(ends).map(|t| search(&t)).filter(shows).unwrap_or(open)
                }
                found => found,
            };
        }
        let mut generated = tried.generated();
        // A difference that needs a stand-in's answer is `conditional`, and the
        // same function can have one that needs none. So one more try makes no
        // call whose answer is made up. As everywhere the replay decides: only
        // what it shows without an answer takes the place of the first finding.
        // It goes as deep as that one was, so it costs no more than the search
        // for it did.
        let mut without_answers = |at_the_ends: bool| -> Option<(Outcome, String)> {
            let is_built = |side| library.get(side, REPLAY_BUILD_CAP.min(left())).is_ok();
            let calls = if is_built(Side::Old) && is_built(Side::New) { Made::Library } else { Made::None };
            let only = |stand_ins: &StandIns| stand_ins.making_only(calls);
            let t = match at_the_ends {
                true => at_ends(only(&model_stand_ins)),
                false => {
                    let numbers = only(&plain_stand_ins.with_numbers_only());
                    plain(numbers.clone(), numbers, false)
                }
            };
            deepest.set(unwound.get());
            let found = search(&t);
            matches!(found, Outcome::Changed { .. } | Outcome::NewCrash { .. }).then(|| (found, t.generated()))
        };
        let is_of_the_ends = was_same && is_conditional(&outcome);
        may_need_no_answer |= is_of_the_ends;
        if is_conditional(&outcome) && may_need_no_answer {
            if let Some((found, text)) = without_answers(is_of_the_ends) {
                outcome = found;
                if !is_of_the_ends {
                    generated = text;
                }
            }
        }
        // The same runs with questions in place of the checks. Text takes no
        // part in what is reached, and costs the most.
        let asking = |questions: &Questions, stand_ins: &StandIns| {
            let harness = plan.reach(ends_runs, &questions.before, reach::COMPARED);
            let stand_ins = stand_ins.without_text().asking(reach::ENDED).model();
            let generated = tag.apply(&format!("{}{harness}{stand_ins}{}", questions.asks, questions.after));
            tell(&format!("{}{generated}", questions.unit))
        };
        if let Outcome::BothMisbehave { .. } = outcome {
            let mut texts: Vec<String> = [tried].iter().chain(&tries).map(Try::generated_behind).collect();
            let questions = Questions::none(&new_model);
            let model = |text: &str| tell(&format!("{new_model}{}", tag.apply(text)));
            let behind = Behind {
                tc: &self.tc,
                dir: &model_dir,
                known: &known,
                old_model: &models[0].tell(&old_model)?,
                models: texts.iter().map(|text| model(text)).collect::<Result<_>>()?,
                ends: ends.as_ref().map(|t| model(&t.generated_behind())).transpose()?,
                asks: (asking(&questions, &writing)?, &questions),
                has_constructors,
                bounds: hit.borrow().within,
                full_unwind: bounds.unwind,
                replays: &replays,
                numbers: &numbers,
                left: &left,
            };
            let (found, asked) = behind.look(outcome);
            outcome = found;
            generated = texts.swap_remove(asked);
            if is_conditional(&outcome) && asked == 0 {
                if let Some(shown) = without_answers(false) {
                    (outcome, generated) = shown;
                }
            }
            if let Outcome::BothMisbehave { reason: Some(reason), .. } = &mut outcome {
                *reason = self.scrub(reason, dir);
            }
        }
        if let Outcome::Unknown { reason } = &mut outcome {
            *reason = self.scrub(reason, dir);
        }
        // Both say that nothing else differs: not where it was not looked at.
        if found_nothing(&outcome) {
            if let Some(why) = audit::unseen(&program, &known, &compared, &variables[0], &variables[1]) {
                leave_open(&mut outcome, why);
            }
        }
        if let Some(why) = open {
            outcome = variadic::hold_back(outcome, why);
        }
        if found_nothing(&outcome) {
            let starts = new_plan.ends_of_cursors().filter_map(|k| old_f.params.get(k)).find(|p| !is_end_name(&p.name));
            let start = starts.map(|p| {
                let name = if p.name.is_empty() { "the pointer after the cursor" } else { &p.name };
                format!(
                    "{name} is only tried as the end of the text the cursor before it goes through, never as its start"
                )
            });
            let text = || handed::unseen(name, old_unit, new_unit).unwrap_or_else(|e| Some(format!("{e:#}")));
            if let Some(why) = start.or_else(text) {
                leave_open(&mut outcome, why);
            }
        }
        if found_nothing(&outcome) {
            let open = self.open_order(name, [old, new], &model_dir, left());
            if let Some(why) = open.unwrap_or_else(|e| Some(self.scrub(&format!("{e:#}"), dir))) {
                leave_open(&mut outcome, why);
            }
        }
        let (mut unreached_lines, mut real_runs) = (None, None);
        if let Outcome::Same { bounded, .. } = outcome {
            // The same pair at the same bounds, with questions in place of
            // the checks. The search alone cannot tell "no difference" from
            // "nothing was compared", so a `same` needs this run's answer:
            // `None` when there is none, `Err` for what the audit says of the
            // program. A constructor that never lets the harness start needs
            // no check of its own: nothing is compared then, which is the
            // first question.
            let ask_with = |questions: &Questions, stand_ins: &StandIns| -> Option<Result<reach::Answer, String>> {
                fs::write(model_dir.join("reach.i"), asking(questions, stand_ins).ok()?).ok()?;
                fs::write(model_dir.join("reach-old.i"), models[0].tell(&questions.old_unit).ok()?).ok()?;
                let files = [PathBuf::from("reach.i"), PathBuf::from("reach-old.i")];
                let program = cbmc::link(&self.tc, &model_dir, &files, &tag, left()).ok()??;
                if let Some(why) = audit::objection(&program, &known) {
                    return Some(Err(why));
                }
                questions.read(&cbmc::reached(&self.tc, &model_dir, &tag, &hit.borrow().within, left()).ok()?).map(Ok)
            };
            // The real programs' stand-ins write nothing. An input that leads
            // somewhere only after such a write would not lead there in them,
            // so the inputs come from a run without. What that one does not
            // reach, the one with the writes may.
            let ask = |questions: &Questions| -> Option<Result<reach::Answer, String>> {
                let answer = match ask_with(questions, &model_stand_ins)? {
                    Ok(answer) if writing.is_writing() && !answer.reached_all() => answer,
                    other => return Some(other),
                };
                let wide = ask_with(questions, &writing)?;
                Some(wide.map(|wide| match answer.inputs.is_empty() {
                    true => wide,
                    false => reach::Answer { inputs: answer.inputs, ..wide },
                }))
            };
            let asked = |t: &Traced| reach::asked(name, change, source, old, new, &t.differs).ok().flatten();
            let asked = self.traced.get(&change.path).and_then(asked);
            let answers: Vec<String> = answers.into_keys().collect();
            let inputs = plan.inputs();
            let functions = [old_unit, new_unit].map(|unit| unit.reachable(name).functions);
            let versions = [
                reach::Version { unit: &old_model, functions: &functions[0], origins: &old.origins },
                reach::Version { unit: &new_model, functions: &functions[1], origins: &new.origins },
            ];
            let [was, is] = &versions;
            let questions =
                Questions::new(name, [was, is], &change.path, asked.as_ref(), (&inputs, &answers), &tag).ok();
            let plain = || Questions::plain([&old_model, &new_model], (&inputs, &answers));
            // The programs are built while the model checker answers. Marks
            // that do not compile must not hide that nothing was compared.
            // Text that the C library would have written is not compared in
            // the model, so not in these programs either.
            let written = model_stand_ins.take_written_text();
            let without_text = written.then(|| stand_in_programs(("without-text", false), false));
            let stand_ins = without_text.as_ref().unwrap_or(&stand_ins);
            let pairs: Vec<Programs> = if outside.is_empty() { vec![stand_ins] } else { vec![&library, stand_ins] }
                .into_iter()
                .map(|programs| programs.unaligned(&elsewhere))
                .collect();
            let flags = self.flags_of(change).map(|f| [f.dialect(), f.compared].concat()).unwrap_or_default();
            let far_stand_ins = stand_in_programs(("far-stand-ins", true), false);
            let far_library = library_programs(("far-library", true));
            let built: Vec<Programs> =
                if outside.is_empty() { vec![&far_stand_ins] } else { vec![&far_library, &far_stand_ins] }
                    .into_iter()
                    .map(|programs| programs.as_built(&flags, &elsewhere))
                    .collect();
            let build_cap = REPLAY_BUILD_CAP.min(left());
            let answer = std::thread::scope(|scope| {
                for programs in pairs.iter().chain(&built) {
                    tools::spawn(scope, || programs.get(Side::Old, build_cap).is_ok());
                }
                questions.and_then(|q| ask(&q)).or_else(|| ask(&plain()))
            });
            match answer {
                Some(Err(reason)) => outcome = Outcome::Unknown { reason },
                // Without a bound in the way, two runs that both end in a
                // failed assert, or a call that does not return, end alike.
                Some(Ok(answer)) if !answer.compared && (bounded || !answer.ended) => {
                    outcome = Outcome::Unknown { reason: hit.borrow().nothing_compared() };
                }
                Some(Ok(answer)) => {
                    let inputs = (answer.inputs.as_slice(), &numbers);
                    let tried = self.try_real(inputs, (&pairs, &built), [old, new], crash_doubt.as_deref(), &left);
                    match tried {
                        Tried::Same(runs) => (unreached_lines, real_runs) = (answer.unreached, Some(runs)),
                        Tried::Not(Outcome::Unknown { reason }) => {
                            let cap = if left().is_zero() { "time cap; " } else { "" };
                            let reason =
                                if left().is_zero() { NOT_ALL_RAN.to_string() } else { self.scrub(&reason, dir) };
                            outcome = Outcome::Unknown { reason: format!("{cap}{reason}") };
                        }
                        Tried::Not(found) => outcome = found,
                    }
                }
                None => {
                    let cap = if left().is_zero() { "time cap; " } else { "" };
                    outcome = Outcome::Unknown { reason: format!("{cap}{NOT_ASKED}") };
                }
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
            harness: Some(generated),
            stand_ins: outside,
            stand_in_types: model_stand_ins.number_types(types),
            library_models,
            globals: compared_globals,
            unreached_lines,
            real_runs,
            return_base_type: types.base_type(&f.return_type).unwrap_or_default(),
            base_types: f.params.iter().map(|p| types.number_type(&p.type_text).unwrap_or_default()).collect(),
            models: Some(models),
        })
    }

    /// Runs both versions of `units` as real programs on `inputs`, each of
    /// `pairs` in turn (see [`try_out`]). `built` are the same pairs as the
    /// project builds them.
    fn try_real(
        &self,
        (inputs, numbers): (&[Vec<InputValue>], &Numbers),
        (pairs, built): (&[Programs], &[Programs]),
        units: [&ParsedUnit; 2],
        crash_doubt: Option<&str>,
        left: &(dyn Fn() -> Duration + Sync),
    ) -> Tried {
        let inputs = &numbers.stored(inputs);
        let located = |run: ReplayRun, side: Side| {
            let run = numbers.one_nan(run);
            run.located(&units[usize::from(side == Side::New)].origins, &|file| self.source_name(file))
        };
        // The first runs are made here, the few that follow when they are asked for.
        let first: Vec<Runs> = pairs.iter().map(|p| Runs::of(p, inputs.clone(), left)).collect();
        let first_built: Vec<Runs> = built.iter().zip(&first).map(|(p, f)| Runs::of(p, f.ended(), left)).collect();
        let zeroed = pairs.iter().any(Programs::zeroed).then_some(ZEROED);
        let others: Vec<Programs> = pairs.iter().map(|p| p.in_other_memory()).collect();
        let of = |runs: &Runs, input: &[InputValue], side: Side| Ok(located(runs.run(input, side)?, side));
        let of = &of;
        let runs: Vec<_> = first.iter().map(|runs| move |i: &[InputValue], side: Side| of(runs, i, side)).collect();
        let builts: Vec<_> =
            first_built.iter().map(|runs| move |i: &[InputValue], side: Side| of(runs, i, side)).collect();
        let agains: Vec<_> = others
            .iter()
            .map(|programs| {
                move |layout: usize, input: &[InputValue], side: Side| {
                    let run = programs.run_laid_out(layout, input, side, REPLAY_MEMORY_CAP_MB, replay_caps(left));
                    Ok(located(run?, side))
                }
            })
            .collect();
        let pairs: Vec<Twice> =
            runs.iter().zip(&agains).zip(&builts).map(|((run, again), built)| Twice { run, again, built }).collect();
        try_out(inputs, &pairs, crash_doubt.or(zeroed))
    }

    /// Why finding no difference in `name` says nothing, or `None`: its
    /// result, in either of `units`, hangs on an order of evaluation that C
    /// leaves open (see [`Order`]). Each unit is listed once, in the folder
    /// `dir`, however many of its functions are compared.
    fn open_order(&self, name: &str, units: [&ParsedUnit; 2], dir: &Path, cap: Duration) -> Result<Option<String>> {
        let missing: Vec<(usize, &str)> = (0..2)
            .filter(|side| units[*side].order.get().is_none())
            .map(|side| (side, units[side].unit.text()))
            .collect();
        let tc = &self.tc;
        let list = |side: usize, text: &str| -> Result<Option<Order>> {
            let file = format!("order-{side}.i");
            fs::write(dir.join(&file), text)?;
            cbmc::symbols(tc, dir, &file, cap)?.map(|json| Order::read(&json)).transpose()
        };
        let listed: Vec<Result<Option<Order>>> = std::thread::scope(|scope| {
            let list = &list;
            let jobs: Vec<_> =
                missing.iter().map(|(side, text)| tools::spawn(scope, move || list(*side, text))).collect();
            let stopped = |_| Err(anyhow!("reading a unit's symbols stopped"));
            jobs.into_iter().map(|j| j.join().unwrap_or_else(stopped)).collect()
        });
        for ((side, _), order) in missing.iter().zip(listed) {
            let Some(order) = order? else { return Ok(Some("time cap".into())) };
            let _ = units[*side].order.set(order);
        }
        for order in units.iter().filter_map(|unit| unit.order.get()) {
            if let Some(why) = order.objection(name)? {
                return Ok(Some(why));
            }
        }
        Ok(None)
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
            // What the cap stopped says how long it had, which differs.
            if self.reading_left().is_zero() {
                return RUN_CAP.into();
            }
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
    fn not_in_every_build(&mut self, change: &FileChange, name: &str, units: [&ParsedUnit; 2]) -> Option<String> {
        let others = self.other_builds(change);
        let first = &self.flags_of(change).ok()?;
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
                    // The same text, but `inline` may mean something else.
                    true => probe::depends(name, &read[0], &read[1])
                        .or_else(|| audit::attribute_objection(name, &read[0], &read[1])),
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

    /// Those of the files git tracks and the build changed that a build of
    /// either revision writes the same way: both have the file as the
    /// checkout's commit has it, and the range changes nothing it is known to
    /// be made from.
    fn as_built(&self, files: &CheckoutFiles) -> BTreeSet<String> {
        let is_as_built = |path: &str, id: &str| {
            self.sources.iter().all(|revision| revision.id(path) == Some(id))
                && !self.included.iter().any(|changed| buildfiles::can_change(changed, path))
        };
        let settled = files.changed.iter().filter(|(path, id)| id.as_deref().is_some_and(|id| is_as_built(path, id)));
        settled.map(|(path, _)| path.clone()).collect()
    }

    fn unit_uncached(&mut self, head: bool, path: &str, flags: &Flags) -> Result<ParsedUnit> {
        if let Some(why) = self.too_large.as_ref().filter(|_| head) {
            bail!("{why}");
        }
        let macros = self.build_macros(flags)?;
        let rev = if head { self.head.clone() } else { self.base.clone() };
        let slot = if head { &mut self.head_tree } else { &mut self.base_tree };
        if slot.is_none() {
            *slot = Some(self.repo.worktree(&rev)?);
        }
        let tree = slot.as_ref().map(|t| t.path().to_path_buf()).context("no checkout")?;
        if self.checkout.is_none() {
            let base = self.repo.files_at(&self.base)?;
            let base: Vec<_> = base.iter().map(|file| String::from_utf8_lossy(file)).collect();
            let files = self.repo.checkout_files()?;
            let as_built = self.as_built(&files);
            self.checkout = Some((files, build::folders_of(base.iter().map(|file| file.as_ref())), as_built));
        }
        let (files, base_folders, as_built) = self.checkout.as_ref().context("no file list")?;
        let (root, checkouts) = (self.repo.root(), &self.checkouts);
        let checkout = build::Checkout { root, files, base_folders, as_built, checkouts };
        let preprocessor = Preprocessor {
            tc: &self.tc,
            worktree: &tree,
            file: path,
            flags: &flags.applied,
            checkout: Some(checkout),
            timeout: PREPROCESS_CAP.min(self.reading_left()),
        };
        let read = |values| -> Result<Preprocessed> { preprocessor.read(values) };
        let differ = !macros.is_empty();
        // Side by side, so the other readings cost little waiting.
        let (checked, other, texts) = std::thread::scope(|scope| {
            let other = tools::spawn(scope, || read(Values::Other));
            let texts = tools::spawn(scope, || differ.then(|| Texts::read(&preprocessor, flags)).transpose());
            (read(Values::Checked), other.join(), texts.join())
        });
        let checked = checked?;
        let is_put = |at: &Path| self.checkouts.generated.has_put(&tree, at);
        let folders = Folders::new(&tree, &flags.applied, build::system_folders(&self.tc.cc)?, &is_put);
        let asked = asks::objection(&checked.origins, path, &flags.applied, &folders, |paths| {
            let read = self.sources[usize::from(head)].read(paths, asbuilt::SOURCE_BYTES);
            read.into_iter().map(|(path, bytes)| (path.clone(), bytes)).collect()
        });
        let other = other
            .map_err(|_| anyhow!("the second preprocessing of {path} stopped"))?
            .context("with other values for __LINE__, __DATE__, __TIME__, __TIMESTAMP__ and __FILE__")?;
        let texts = texts.map_err(|_| anyhow!("preprocessing {path} as the build does stopped"))??;
        let (mut unit, parse) = ParsedUnit::with_tree(checked.text, checked.origins)?;
        asked.into_iter().for_each(|why| unit.readings.refuse(why));
        unit.readings.ask(&self.tc, unit.unit.text(), &flags.applied, PREPROCESS_CAP.min(self.reading_left()));
        // Stopped at the run cap, it would say how long it had, which differs.
        if self.reading_left().is_zero() {
            bail!(RUN_CAP);
        }
        unit.gnu89_inline = flags.gnu89_inline();
        let mut probe = Probe::read(&unit, &parse, &other.text, &mut || {
            for (values, name) in [(Values::OtherCtype, "__NO_CTYPE"), (Values::OtherPath, "__FILE__")] {
                if !probe::same_code(unit.unit.text(), &read(values)?.text) {
                    return Ok(name);
                }
            }
            Ok("__LINE__")
        })?;
        let texts =
            texts.as_ref().map(|texts| (texts, other.text.as_str(), &preprocessor, &self.sources[usize::from(head)]));
        asbuilt::compare(&mut probe, &unit, &parse, flags, &macros, texts)?;
        probe.forget(&tree.display().to_string());
        unit.probe = probe;
        if unit.source.switches_options() && !preprocessor.is_what_is_compiled(&flags.compared)? {
            unit.source.refuse(
                "a #pragma GCC target or optimize changes macros in a real build only, and the code comes out \
                 different with them",
            );
        }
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
        let mut out = without_temp_names(&without_backtrace(text));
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
        let out = without_program_folders(&without_own_folders(&out));
        let lines: Vec<&str> = out.lines().take(6).collect();
        shorten(&lines.join("\n"))
    }
}

/// The tags of the structures and unions that hold no pointer in any of the
/// units that define them.
fn without_pointers(types: [&Typedefs; 2]) -> BTreeSet<String> {
    let tags = |holds: bool| {
        let all = types.into_iter().flat_map(Typedefs::tags).filter(move |(_, held)| *held == holds);
        all.map(|(tag, _)| tag.to_string()).collect::<BTreeSet<_>>()
    };
    &tags(false) - &tags(true)
}

/// Whether the outcome says that there is no difference, or no other one
/// than a crash both versions share.
fn found_nothing(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Same { .. } => true,
        Outcome::BothMisbehave { reason, .. } => reason.as_deref() == Some(behind::NOTHING_ELSE),
        _ => false,
    }
}

/// Whether a parameter's name says that it is the end of a buffer.
fn is_end_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "e"
        || ["end", "lim", "last", "stop", "max", "eof", "tail", "bound", "until"].iter().any(|w| name.contains(w))
}

/// Takes back what [`found_nothing`] is about: `why` it is not known.
fn leave_open(outcome: &mut Outcome, why: String) {
    match outcome {
        Outcome::BothMisbehave { reason, .. } => *reason = Some(format!("{}{why}", behind::UNSETTLED)),
        outcome => *outcome = Outcome::Unknown { reason: why },
    }
}

/// The compiler's name for itself: the first line of `--version`.
fn compiler_version(cc: &Path) -> Result<String> {
    let out =
        tools::ask(Command::new(cc).arg("--version")).with_context(|| format!("running {} --version", cc.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().next().unwrap_or_default().trim().to_string())
}
