//! Replay: a counterexample run for real.
//!
//! The old and the new version are two programs. Each is one version's unit
//! with its replay text (see [`Plan::replay`](crate::harness::Plan::replay))
//! and `replay_runtime.c`, compiled by gcc (the compiler that preprocessed
//! the units) with AddressSanitizer and UndefinedBehaviorSanitizer. Each runs
//! alone on the counterexample's inputs and reports what its version did;
//! [`differences`] compares the two reports.
//!
//! The new version is the pull request's code and may do anything it likes
//! inside its program. What keeps that from reaching anything else:
//!
//! - Its program can write only to the sandbox's own `/tmp`, which is in
//!   memory and gone when the run ends. It sees its own binary, read-only,
//!   and no other file of the check.
//! - Its results are what its own process wrote to its own standard output
//!   and error, read as untrusted text. It can lie about itself, never about
//!   the old version.
//! - The old version's program is built from the old unit and generated text
//!   alone, in a folder no other job is given.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{Map, Value};

use crate::endings::is_same_end;
pub use crate::model::Difference;
use crate::model::{InputValue, Part, Unsupported, END, RETURNED};
use crate::names::Tag;
use crate::origin::Origins;
use crate::rename::OLD_SUFFIX;
use crate::sandbox::{self, Folder, Job};
use crate::text::{cut, shorten};
use crate::tools::{self, Toolchain};

/// `main`, and what the generated text calls: a unit of its own in each
/// program.
const RUNTIME_C: &str = include_str!("replay_runtime.c");

/// What comes first in a program for [`Memory::Other`].
const MOVES_C: &str = include_str!("replay_moves.c");

/// One of the two versions of a changed function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

impl Side {
    /// The version's name in file and folder names.
    pub fn name(self) -> &'static str {
        match self {
            Side::Old => "old",
            Side::New => "new",
        }
    }
}

/// How a program's run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The function returned, and every result was reported.
    Returned,
    /// A sanitizer stopped it. The report, without addresses or folder
    /// names, so the same run always gives the same text. It ends with a
    /// line of the unit, as `(new.c:12)`, until [`ReplayRun::located`].
    Crashed(String),
    /// It ended itself without returning: a failed assert, written as
    /// `assert(n >= 0)`, a call that ends the program, as `exit(1)`, or one
    /// to an outside function declared not to return, as `die()`.
    Stopped(String),
    /// It called the function, which was still running when the program was
    /// stopped, this long after its start.
    TimedOut(Duration),
    /// Anything else, which says nothing about the function: the memory cap,
    /// a signal, an exit nothing above accounts for. The text says which.
    Cut(String),
}

/// A call to outside code that a stand-in answered: the function and the
/// bytes of each compared argument, as hex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub name: String,
    pub args: Vec<String>,
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}({})", self.name, self.args.join(", "))
    }
}

/// What one version did on one input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayRun {
    pub end: End,
    /// Every result reported (`return`, `param.buf`, `cursor.p`,
    /// `global.g`) with its bytes as hex, in the harness's order.
    pub values: Vec<(String, String)>,
    /// The calls stand-ins answered, in order.
    pub calls: Vec<Call>,
    /// What makes this run doubtful: an input missing or of the wrong size,
    /// an assumption that does not hold, a bound reached.
    pub problems: Vec<String>,
}

impl ReplayRun {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(n, _)| n == name).map(|(_, hex)| hex.as_str())
    }

    /// A stand-in for outside code supplied an answer.
    pub fn used_stand_in(&self) -> bool {
        !self.calls.is_empty()
    }

    /// The run shows what the version does on exactly the inputs given. One
    /// that was cut short says nothing about what it would have done.
    pub fn is_settled(&self) -> bool {
        self.problems.is_empty()
            && (self.never_ended() || matches!(self.end, End::Returned | End::Crashed(_) | End::Stopped(_)))
    }

    /// It had all of [`HANG_AFTER`] and still ran. No run can show that a
    /// program would never end; this is what was measured.
    pub fn never_ended(&self) -> bool {
        matches!(self.end, End::TimedOut(ran) if ran >= HANG_AFTER)
    }

    /// It had less than [`HANG_AFTER`], or did not get to the function in
    /// that: what it would have done is a question of time.
    pub fn is_late(&self) -> bool {
        match &self.end {
            End::TimedOut(_) => !self.never_ended(),
            End::Cut(why) => why.starts_with(NOT_CALLED),
            _ => false,
        }
    }

    /// The run with the place of a crash in the project's own files: line 12
    /// of the unit becomes the source line it came from. `named` writes a
    /// source file's name as a report shows it.
    pub fn located(mut self, origins: &Origins, named: &dyn Fn(&str) -> String) -> ReplayRun {
        if let End::Crashed(report) = &mut self.end {
            let place = report.strip_suffix(')').and_then(|r| r.rsplit_once(" ("));
            if let Some((what, line)) = place.and_then(|(what, place)| Some((what, unit_line(place)?))) {
                *report = match origins.at(line) {
                    Some((file, line)) => format!("{what} ({}:{line})", named(file)),
                    // Past the unit's own lines stands what shipm wrote.
                    None => format!("{what} (code shipm generated)"),
                };
            }
        }
        self
    }
}

/// Where two runs differ, in the harness's order. When one did not return,
/// that is how they ended, and what the other returned.
///
/// Two versions that both ended themselves are compared by how they ended,
/// the calls they made before, and what the global variables held at each.
///
/// The names come from the old version's run alone: the new version's
/// program could report a result under any name. One it leaves out counts as
/// different. How much it reports is its own choice too, so of a long value
/// only the part that starts to differ is kept.
pub fn differences(old: &ReplayRun, new: &ReplayRun) -> Vec<Difference> {
    if let (End::Stopped(was), End::Stopped(is)) = (&old.end, &new.end) {
        let mut found = Vec::new();
        if !is_same_end(was, is) {
            found.push(Difference { check: END.into(), old: own_names(was), new: own_names(is), part: None });
        }
        if old.calls != new.calls {
            found.push(calls_differ(&old.calls, &new.calls));
        }
        found.extend(seen_differ(old, new));
        return found;
    }
    if (&old.end, &new.end) != (&End::Returned, &End::Returned) {
        let (was, is) = (ended(&old.end), ended(&new.end));
        let mut found = Vec::new();
        if was != is {
            found.push(Difference { check: END.into(), old: was, new: is, part: None });
        }
        let returned = |run: &ReplayRun| match run.end {
            End::Returned => run.value("return").unwrap_or_default().to_string(),
            _ => String::new(),
        };
        let (was, is) = (returned(old), returned(new));
        if was != is {
            found.push(bytes_differ("return", &was, &is));
        }
        return found;
    }
    let mut found: Vec<Difference> = old
        .values
        .iter()
        .filter(|(name, _)| !name.starts_with(DURING))
        .map(|(name, was)| (name, was, new.value(name).unwrap_or_default()))
        .filter(|(_, was, is)| was != is)
        .map(|(name, was, is)| bytes_differ(name, was, is))
        .collect();
    if old.calls != new.calls {
        found.push(calls_differ(&old.calls, &new.calls));
    }
    found.extend(seen_differ(old, new));
    found
}

/// How the name of a value starts that a global variable held during a call to
/// outside code: `during.flash.unlocked`.
pub const DURING: &str = "during.";

/// The values outside code could see in global variables during a call and
/// that differ, each variable once: the first time it does. The k-th one of
/// the old version is compared with the k-th of the new one, which says
/// something only while both make the same calls.
fn seen_differ(old: &ReplayRun, new: &ReplayRun) -> Vec<Difference> {
    if old.calls != new.calls {
        return Vec::new();
    }
    let seen = |run: &ReplayRun| -> Vec<(String, String)> {
        run.values.iter().filter(|(name, _)| name.starts_with(DURING)).cloned().collect()
    };
    let (was, is) = (seen(old), seen(new));
    let mut found: Vec<Difference> = Vec::new();
    for ((name, was), (_, is)) in was.iter().zip(&is).filter(|((a, was), (b, is))| a == b && was != is) {
        let global = name.rsplit('.').next();
        if !found.iter().any(|d| d.check.rsplit('.').next() == global) {
            found.push(bytes_differ(name, was, is));
        }
    }
    found
}

/// How a run ended, as a [`Difference`] and every outcome say it.
pub fn ended(end: &End) -> String {
    match end {
        End::Returned => RETURNED.into(),
        End::Crashed(why) | End::Stopped(why) | End::Cut(why) => own_names(why),
        End::TimedOut(ran) => format!("still running after {} s", ran.as_secs()),
    }
}

/// `text` from the old version's program with its functions called what the
/// project calls them.
pub fn own_names(text: &str) -> String {
    text.replace(OLD_SUFFIX, "")
}

/// The most bytes of a value that a difference keeps.
const KEPT_BYTES: usize = 256;
/// The part starts at a multiple of this, so that it starts with a whole
/// element whatever the number type.
const ALIGNED: usize = 16;

fn bytes_differ(name: &str, was: &str, is: &str) -> Difference {
    let check = format!("shipm.{name}");
    if was.len().max(is.len()) <= 2 * KEPT_BYTES {
        return Difference { check, old: was.into(), new: is.into(), part: None };
    }
    let same = was.bytes().zip(is.bytes()).take_while(|(a, b)| a == b).count() / 2;
    let offset = same / ALIGNED * ALIGNED;
    // Hex digits, so every index is a character's.
    let from = |hex: &str| hex.get(2 * offset..).map_or("", |rest| &rest[..rest.len().min(2 * KEPT_BYTES)]).to_string();
    let part = Some(Part { offset: offset as u64, size: was.len() as u64 / 2 });
    Difference { check, old: from(was), new: from(is), part }
}

/// The most calls a difference lists, and the most characters of one.
const LISTED_CALLS: usize = 32;
const CALL_CHARS: usize = 1024;

fn calls_differ(was: &[Call], is: &[Call]) -> Difference {
    let whole = was.len().max(is.len()) <= LISTED_CALLS;
    let same = was.iter().zip(is).take_while(|(a, b)| a == b).count();
    let offset = if whole { 0 } else { same };
    let list = |calls: &[Call]| {
        let calls = calls.iter().skip(offset).take(LISTED_CALLS);
        calls.map(|c| cut(&c.to_string(), CALL_CHARS)).collect::<Vec<_>>().join(", ")
    };
    let part = (!whole).then_some(Part { offset: offset as u64, size: was.len() as u64 });
    Difference { check: "shipm.calls".into(), old: list(was), new: list(is), part }
}

/// Fills every local variable that has no initial value with one fixed
/// pattern. What such a variable holds is otherwise left over from earlier
/// calls and not the same in two programs, so a message that a stand-in did
/// not write (`snprintf(msg, ...); log(msg);`) would show a difference that
/// neither version made.
const FILL_LOCALS: &str = "-ftrivial-auto-var-init=pattern";

/// What a program finds in memory that nothing in it set (the rest of the
/// stack, a fresh allocation) and where its variables stand. Both are the
/// same in each run of one program, but the old and the new version are two
/// programs. A difference that only comes from there is none that the change
/// makes, and in one of the programs for [`Memory::Other`] it is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Memory {
    Usual,
    /// The usual one, for the runs behind a `same`: without the sanitizer's
    /// check for alignment. The model checker has no such check, and the
    /// machine reads the value all the same.
    Unaligned,
    /// The same with other bytes, and [`LAYOUTS`] programs of each version,
    /// in which everything stands somewhere else (see `replay_moves.c`).
    Other,
    /// What the program finds when it is built with the project's own flags
    /// and no sanitizer. The optimizer takes promises for granted that the
    /// code may not keep (`restrict`, no `int` behind a `float *`), and two
    /// arrays stand side by side, where a sanitizer leaves a gap.
    AsBuilt,
}

/// In how many ways the programs for [`Memory::Other`] are laid out.
pub const LAYOUTS: usize = 7;

/// Makes every name that `unit.o` defines the unit's own, but for the one the
/// runtime calls (`$keep`), with the `objcopy` that belongs to the compiler
/// (`$1`). A stand-in is defined under the name of the function it stands for
/// (`close`, `fputs`), and the runtime, the C library and the sanitizers call
/// functions by such names too. Theirs must be the real ones: a stand-in
/// reports its call through the runtime, which would call the stand-in again,
/// or it would report a call the code under check never made. The unit's own
/// calls are bound to its own definitions before that, so they stay.
///
/// It also keeps the code under check from defining what the sanitizers call
/// when they have found an error.
const OWN_NAMES: &str = "\"$(\"$1\" -print-prog-name=objcopy)\" --keep-global-symbol=\"$keep\" unit.o";

/// Compiles a unit and links it with the runtime. Its arguments are the unit,
/// the one name the runtime calls in it, and the compiler with its flags.
const LINK: &str = "set -e; unit=$1; keep=$2; shift 2; \
     \"$@\" -c -x cpp-output \"$unit\" -o unit.o; OWN_NAMES; \
     \"$@\" -x c replay_runtime.c -x none unit.o -o replay";

/// Compiles a unit and the runtime once and links them in each layout. Its
/// arguments are those of [`LINK`].
const LINK_LAYOUTS: &str = "set -e; unit=$1; keep=$2; shift 2; \
     \"$@\" -c -x cpp-output \"$unit\" -o unit.o; OWN_NAMES; \"$@\" -c -x c replay_runtime.c -o runtime.o; \
     for k in 0 1 2 3 4 5 6; do \
     \"$@\" -DMOVE=$((1 << k)) -x c replay_moves.c -x none unit.o runtime.o -o replay-$k; done";

/// Compiles a unit for [`Memory::AsBuilt`]. Its arguments are the unit, the
/// one name the runtime calls in it, the compiler and the project's flags. The
/// runtime is not the project's code. A call to outside code stays the call
/// that is written, as in every replay. `-fno-lto`: an object for the link
/// time optimizer holds no code yet, and no names to make the unit's own.
const LINK_AS_BUILT: &str = "set -e; unit=$1; keep=$2; shift 2; \
     \"$1\" -c -x c replay_runtime.c -o runtime.o; \
     \"$@\" -fno-lto -fno-builtin -ffunction-sections -fdata-sections -c -x cpp-output \"$unit\" -o unit.o; \
     OWN_NAMES; \
     \"$@\" -fno-lto -Wl,--gc-sections unit.o runtime.o -o replay";

/// [`FILL_LOCALS`] in a program built for [`Memory::Other`].
const FILL_LOCALS_OTHERWISE: &str = "-ftrivial-auto-var-init=zero";

/// Compiles `unit_text` (one version's preprocessed unit with its replay
/// text) into a program in `dir`, a folder for this program alone, which is
/// made here. Sanitizer reports name the unit `old.c` or `new.c`. The
/// generated names in `unit_text` carry `tag`.
pub fn build(tc: &Toolchain, dir: &Path, side: Side, unit_text: &str, tag: &Tag, timeout: Duration) -> Result<PathBuf> {
    build_for(tc, dir, side, unit_text, tag, timeout, (Memory::Usual, &[]))
}

fn build_for(
    tc: &Toolchain,
    dir: &Path,
    side: Side,
    unit_text: &str,
    tag: &Tag,
    timeout: Duration,
    (memory, flags): (Memory, &[String]),
) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let unit = format!("{}.c", side.name());
    fs::write(dir.join(&unit), unit_text)?;
    fs::write(dir.join("replay_runtime.c"), tag.apply(RUNTIME_C))?;
    fs::write(dir.join("replay_moves.c"), tag.apply(MOVES_C))?;
    let fill = if memory == Memory::Other { FILL_LOCALS_OTHERWISE } else { FILL_LOCALS };
    let mut argv = vec![tc.cc.to_string_lossy().into_owned(), fill.into()];
    argv.extend(
        [
            // -fno-builtin: a call reaches the stand-in or the C library, never
            // a copy the compiler expanded in place.
            "-g",
            "-O0",
            // An error is quoted without the line it is about and without a
            // column: a tagged name in front would move it.
            "-fno-diagnostics-show-caret",
            "-fno-show-column",
            "-fno-omit-frame-pointer",
            "-fno-builtin",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=undefined",
            // Each function in its own section, and the linker drops the ones
            // the harness never reaches: a real unit defines more functions than
            // the changed one, and those may call code in other files.
            "-ffunction-sections",
            "-fdata-sections",
            "-Wl,--gc-sections",
        ]
        .map(String::from),
    );
    if memory != Memory::Usual {
        argv.push("-fno-sanitize=alignment".into());
    }
    // The unit is preprocessed already (`-x cpp-output` in the scripts). A
    // second time, a `#define` that a macro of the pull request printed would
    // take effect.
    let script = match memory {
        Memory::Usual | Memory::Unaligned => LINK,
        Memory::Other => LINK_LAYOUTS,
        Memory::AsBuilt => {
            argv.truncate(1);
            argv.extend_from_slice(flags);
            LINK_AS_BUILT
        }
    };
    let script = script.replace("OWN_NAMES", OWN_NAMES);
    let entry = tag.apply(ENTRY);
    argv.splice(0..0, ["/bin/sh", "-c", &script, "sh", &unit, &entry].map(String::from));
    let memory_bytes = Some(sandbox::COMPILER_MEMORY_CAP_BYTES);
    let compile = |argv: &[String]| {
        sandbox::run(tc, &Job { argv, folder: Folder::Writable(dir), timeout, memory_bytes, ..Job::default() })
    };
    let mut done = compile(&argv)?;
    if !done.output.status.success() && String::from_utf8_lossy(&done.output.stderr).contains(fill) {
        // A gcc before 12, given with --cc, does not know the flag.
        argv.retain(|a| a != fill);
        done = compile(&argv)?;
    }
    if done.timed_out {
        bail!("building the replay took longer than {timeout:?}");
    }
    if !done.output.status.success() {
        let said = String::from_utf8_lossy(&done.output.stderr);
        bail!("building the replay failed: {}", tag.readable(&without_object_names(said.trim())));
    }
    Ok(dir.join("replay"))
}

/// The one function of a unit that the runtime calls.
const ENTRY: &str = "shipm_harness";

/// `text` without the names of the objects a build makes: gcc's temporary
/// ones, and the unit's, which the linker names in front of what it misses.
fn without_object_names(text: &str) -> String {
    without_temporary_names(text).replace(" unit.o: ", " <object>: ")
}

/// `text` with gcc's temporary objects (`/tmp/ccpHJClt.o`, a new name in
/// each run) written as `<object>`: a link error goes into the receipt, which
/// is the same for the same commits.
fn without_temporary_names(text: &str) -> String {
    const START: &str = "/tmp/cc";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(START) {
        let name = &rest[at + START.len()..];
        let end = name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(name.len());
        out.push_str(&rest[..at]);
        rest = match name[end..].strip_prefix(".o") {
            Some(after) => {
                out.push_str("<object>");
                after
            }
            None => {
                out.push_str(START);
                name
            }
        };
    }
    out + rest
}

/// The old and the new version of one function as programs, each in a folder
/// of its own under `dir`, built together the first time one is asked for.
pub struct Programs<'a> {
    tc: &'a Toolchain,
    tag: &'a Tag,
    dir: PathBuf,
    texts: [Result<String, Unsupported>; 2],
    memory: Memory,
    /// The project's, for [`Memory::AsBuilt`].
    flags: Vec<String>,
    /// Variables that the units only declare, and that nothing defines when
    /// they are another file's.
    elsewhere: Vec<String>,
    zeroed: AtomicBool,
    built: OnceLock<Result<[PathBuf; 2], String>>,
}

impl<'a> Programs<'a> {
    /// `old` and `new` are each version's unit with its replay text and
    /// stand-ins, their generated names tagged, or why there is none.
    pub fn new(
        tc: &'a Toolchain,
        tag: &'a Tag,
        dir: PathBuf,
        old: Result<String, Unsupported>,
        new: Result<String, Unsupported>,
    ) -> Programs<'a> {
        let (flags, elsewhere, zeroed) = (Vec::new(), Vec::new(), AtomicBool::new(false));
        let (texts, memory) = ([old, new], Memory::Usual);
        Programs { tc, tag, dir, texts, memory, flags, elsewhere, zeroed, built: OnceLock::new() }
    }

    /// The same two versions built for [`Memory::Unaligned`], beside these. A
    /// variable in `elsewhere` that the linker does not find is all zeros in
    /// them. It does find one of the C library's (`stderr`).
    pub fn unaligned(&self, elsewhere: &[String]) -> Programs<'a> {
        Programs { elsewhere: elsewhere.to_vec(), ..self.built_for(Memory::Unaligned, "unaligned") }
    }

    /// The same two versions built for [`Memory::Other`], beside these: get
    /// one with [`Programs::run_laid_out`].
    pub fn in_other_memory(&self) -> Programs<'a> {
        self.built_for(Memory::Other, "other-memory")
    }

    /// The same two versions built for [`Memory::AsBuilt`], beside these, with
    /// the project's `flags`. Their harness has to be one that calls the
    /// function [`from afar`](crate::harness::Plan::from_afar).
    pub fn as_built(&self, flags: &[String], elsewhere: &[String]) -> Programs<'a> {
        let (flags, elsewhere) = (flags.to_vec(), elsewhere.to_vec());
        Programs { flags, elsewhere, ..self.built_for(Memory::AsBuilt, "as-built") }
    }

    fn built_for(&self, memory: Memory, folder: &str) -> Programs<'a> {
        let Programs { tc, tag, texts, flags, elsewhere, .. } = self;
        Programs {
            tc,
            tag,
            dir: self.dir.join(folder),
            texts: texts.clone(),
            memory,
            flags: flags.clone(),
            elsewhere: elsewhere.clone(),
            zeroed: AtomicBool::new(false),
            built: OnceLock::new(),
        }
    }

    /// Whether a variable of another file is all zeros in the programs that
    /// were built.
    pub fn zeroed(&self) -> bool {
        self.zeroed.load(Ordering::Relaxed)
    }

    /// [`Programs::run`], in one of the [`LAYOUTS`].
    pub fn run_laid_out(
        &self,
        layout: usize,
        input: &[InputValue],
        side: Side,
        memory_mb: u64,
        (build_timeout, timeout): (Duration, Duration),
    ) -> Result<ReplayRun> {
        let bin = self.get(side, build_timeout)?.with_file_name(format!("replay-{}", layout % LAYOUTS));
        run(self.tc, &bin, input, self.tag, timeout, memory_mb)
    }

    /// Runs both programs on each of `inputs`, one after the other: the old
    /// version's run and the new one's, in the order of the inputs. `left`
    /// says how much time there still is. An input that has not started after
    /// [`RUNS_CAP`] does not run: its runs are late, with no time at all.
    pub fn run_all(
        &self,
        inputs: &[Vec<InputValue>],
        memory_mb: u64,
        build_timeout: Duration,
        left: &(dyn Fn() -> Duration + Sync),
    ) -> Vec<[Result<ReplayRun>; 2]> {
        let one = |input: &[InputValue], side: Side| {
            self.run(input, side, memory_mb, (build_timeout, HANG_AFTER.min(left())))
        };
        // Built before the clock starts.
        let _ = self.get(Side::Old, build_timeout);
        let started = Instant::now();
        let late = || ReplayRun { end: End::TimedOut(Duration::ZERO), values: vec![], calls: vec![], problems: vec![] };
        // One after the other: each holds all the memory a check may have.
        let both = |input: &Vec<InputValue>| match started.elapsed() > RUNS_CAP {
            true => [0, 1].map(|_| Ok(late())),
            false => [Side::Old, Side::New].map(|side| one(input, side)),
        };
        inputs.iter().map(both).collect()
    }

    /// Runs the program of `side` on `input`, as [`run`] does.
    pub fn run(
        &self,
        input: &[InputValue],
        side: Side,
        memory_mb: u64,
        (build_timeout, timeout): (Duration, Duration),
    ) -> Result<ReplayRun> {
        let bin = self.get(side, build_timeout)?;
        // Without a sanitizer the kernel can cap the memory. The C library's
        // own memcmp gives another number near the end of a page, so chance
        // must not say where a buffer stands.
        let cap = (self.memory == Memory::AsBuilt).then_some(memory_mb << 20);
        run_capped(self.tc, bin, input, self.tag, timeout, (memory_mb, cap))
    }

    /// The program that runs `side`. A build that failed is not tried again.
    pub fn get(&self, side: Side, build_timeout: Duration) -> Result<&Path> {
        let built = self.built.get_or_init(|| self.build(build_timeout).map_err(|e| format!("{e:#}")));
        match (built, side) {
            (Ok([old, _]), Side::Old) => Ok(old),
            (Ok([_, new]), Side::New) => Ok(new),
            (Err(why), _) => Err(anyhow!("{why}")),
        }
    }

    fn build(&self, timeout: Duration) -> Result<[PathBuf; 2]> {
        let [old, new] = self.texts.each_ref().map(|t| t.as_ref().map_err(|u| anyhow!("unsupported: {}", u.0)));
        let (old, new) = (old?, new?);
        let one = |side: Side, text: &str| {
            let build = |text: &str| {
                let how = (self.memory, self.flags.as_slice());
                build_for(self.tc, &self.dir.join(side.name()), side, text, self.tag, timeout, how)
            };
            build(text).or_else(|e| {
                let missing = |name: &&String| e.to_string().contains(&format!("undefined reference to `{name}'"));
                let missing: Vec<&String> = self.elsewhere.iter().filter(missing).collect();
                if missing.is_empty() {
                    return Err(e);
                }
                self.zeroed.store(true, Ordering::Relaxed);
                // One of a type that this file does not define has an address
                // and nothing else.
                let with_zeros = |said: &str| {
                    let zeros = |name: &&String| match said.contains(&format!("storage size of '{name}'")) {
                        true => self.tag.apply(&format!("\nchar shipm_zero_{name}[64] __asm__(\"{name}\");")),
                        false => format!("\n__typeof__({name}) {name};"),
                    };
                    build(&format!("{text}{}\n", missing.iter().map(zeros).collect::<String>()))
                };
                with_zeros("").or_else(|e| with_zeros(&e.to_string()))
            })
        };
        thread::scope(|scope| {
            let other = tools::spawn(scope, || one(Side::Old, old));
            let new = one(Side::New, new);
            let old = other.join().map_err(|_| anyhow!("building the replay of the old version failed"))?;
            Ok([old?, new?])
        })
    }
}

/// How long a replay may run. One version returning while the other still
/// runs after this long is a finding, and the report names the time: a slow
/// machine could make a slow function look like one that never ends.
pub const HANG_AFTER: Duration = Duration::from_secs(10);

/// How long [`Programs::run_all`] starts runs. All of them together take a
/// second or two, unless the code sleeps or waits.
const RUNS_CAP: Duration = Duration::from_secs(30);

/// How the end of a run starts that was over before it called the function.
const NOT_CALLED: &str = "the function was not called within";

/// How the end of a run starts in which a sanitizer stopped the program before
/// it called the function.
const BEFORE_THE_CALL: &str = "the program failed before it called the function: ";

/// The exit status the sanitizers stop a run with. A sanitizer's report
/// counts only from a run that ended with it.
const SANITIZER_EXIT: i32 = 86;

/// The exit status of a run that ended itself (`STOPPED` in the runtime).
const STOPPED_EXIT: i32 = 87;

/// How much of a run's standard output, which holds only its results, and
/// of its standard error is kept.
const OUTPUT_CAP: usize = 16 << 20;

/// Runs a program from [`build`], whose generated names carry `tag`, on
/// `inputs` inside the sandbox, with at most `memory_mb` megabytes of memory.
///
/// What the code under check prints is not read as a result: the runtime
/// points standard output elsewhere before it calls the function, and a
/// sanitizer's report counts only when the run ended with the sanitizers'
/// exit status, where it is the last one on standard error.
pub fn run(
    tc: &Toolchain,
    bin: &Path,
    inputs: &[InputValue],
    tag: &Tag,
    timeout: Duration,
    memory_mb: u64,
) -> Result<ReplayRun> {
    run_capped(tc, bin, inputs, tag, timeout, (memory_mb, None))
}

/// Runs the command after it with its code and its stack at the same addresses
/// each time. `setarch` comes with `prlimit`, in util-linux. It has to run in
/// the sandbox: AppArmor takes the setting away where bubblewrap starts. Some
/// containers forbid it, and there the addresses change as ever.
const FIXED_ADDRESSES: [&str; 4] =
    ["sh", "-c", "setarch -R true 2>/dev/null && exec setarch -R -- \"$@\"; exec \"$@\"", "sh"];

/// [`run`], for a program without a sanitizer when there are `memory_bytes`:
/// the kernel refuses more than that, and each run has the same addresses.
fn run_capped(
    tc: &Toolchain,
    bin: &Path,
    inputs: &[InputValue],
    tag: &Tag,
    timeout: Duration,
    (memory_mb, memory_bytes): (u64, Option<u64>),
) -> Result<ReplayRun> {
    let mut argv = vec![bin.to_string_lossy().into_owned()];
    if memory_bytes.is_some() {
        argv.splice(0..0, FIXED_ADDRESSES.map(String::from));
    }
    argv.extend(inputs.iter().map(|i| format!("{}={}", tag.apply(&i.name), i.bytes_hex)));
    let env = [
        // RLIMIT_AS cannot cap an AddressSanitizer program, whose shadow
        // memory alone is terabytes of address space; its own cap can. And
        // `malloc` gives a null pointer for a size it has no room for, as the
        // C library's does, instead of ending the program.
        (
            "ASAN_OPTIONS".to_string(),
            format!(
                "detect_leaks=0:halt_on_error=1:abort_on_error=0:allocator_may_return_null=1:\
                 hard_rss_limit_mb={memory_mb}:exitcode={SANITIZER_EXIT}"
            ),
        ),
        ("UBSAN_OPTIONS".to_string(), format!("print_stacktrace=1:halt_on_error=1:exitcode={SANITIZER_EXIT}")),
    ];
    let done = sandbox::run(
        tc,
        &Job {
            argv: &argv,
            folder: Folder::Own,
            read_only: &[bin.to_path_buf()],
            env: &env,
            timeout,
            output_bytes: OUTPUT_CAP,
            memory_bytes,
            ..Job::default()
        },
    )?;

    let lines = Lines::read(&tag.readable(&String::from_utf8_lossy(&done.output.stdout)));
    let status = done.output.status;
    let cut = || End::Cut(format!("stopped before the end ({status})"));
    let end = if done.timed_out {
        match lines.started {
            true => End::TimedOut(timeout),
            // A constructor that never ends, or a machine too busy to start
            // the program: neither is about the function.
            false => End::Cut(format!("{NOT_CALLED} {timeout:?}")),
        }
    } else {
        match (status.code(), lines.stopped) {
            (Some(SANITIZER_EXIT), _) => {
                match last_report(&tag.readable(&String::from_utf8_lossy(&done.output.stderr))) {
                    Some(Report::MemoryCap) => End::Cut(format!("memory cap of {memory_mb} MB reached")),
                    // Until then only the runtime's own start ran, and what
                    // the unit runs before `main` (a constructor): neither
                    // is the function's doing, so it is no finding about it.
                    Some(Report::Error(text)) if !lines.started => {
                        End::Cut(format!("{BEFORE_THE_CALL}{}", shorten(&text)))
                    }
                    Some(Report::Error(text)) => End::Crashed(shorten(&text)),
                    None => cut(),
                }
            }
            (Some(STOPPED_EXIT), Some(why)) => End::Stopped(shorten(&why)),
            // The last line and the runtime's own exit: code under check that
            // ends the program early (exit(0)) never gets both.
            (Some(0), None) if lines.done => End::Returned,
            _ => cut(),
        }
    };
    Ok(ReplayRun { end, values: lines.values, calls: lines.calls, problems: lines.problems })
}

/// What a program reported, one JSON object a line (see `replay_runtime.c`).
/// Anything else on its standard output was printed before `main`.
#[derive(Default)]
struct Lines {
    values: Vec<(String, String)>,
    calls: Vec<Call>,
    problems: Vec<String>,
    started: bool,
    stopped: Option<String>,
    done: bool,
}

impl Lines {
    /// Names and values reach the receipt and the report, so a name must be
    /// one and a value must be hex, whatever program wrote them.
    fn read(text: &str) -> Lines {
        let mut lines = Lines::default();
        for line in text.lines() {
            let Ok(Value::Object(m)) = serde_json::from_str::<Value>(line) else { continue };
            let text = |key: &str| m.get(key).and_then(Value::as_str).map(str::to_string);
            if let Some(name) = text("value") {
                match text("hex").filter(|hex| is_name(&name) && is_hex(hex)) {
                    Some(mut hex) => {
                        if name == "return" {
                            hex.truncate(NUMBER_DIGITS);
                        }
                        lines.values.push((name, hex));
                    }
                    None => lines.problems.push("a result that cannot be read".into()),
                }
            } else if let Some(name) = text("call") {
                match call_args(&m).filter(|_| is_name(&name)) {
                    Some(args) => lines.calls.push(Call { name, args }),
                    None => lines.problems.push("a call that cannot be read".into()),
                }
            } else if let Some(why) = text("problem") {
                lines.problems.push(why);
            } else if let Some(why) = text("stopped") {
                lines.stopped = Some(why);
            } else if m.get("started").and_then(Value::as_bool) == Some(true) {
                // What came before was printed by a constructor, not by the
                // runtime.
                lines = Lines { started: true, ..Lines::default() };
            } else if m.get("done").and_then(Value::as_bool) == Some(true) {
                lines.done = true;
            }
        }
        lines
    }
}

/// The hex digits of the longest number a function returns. More is a line
/// the code under check wrote itself, and the receipt keeps this value whole.
const NUMBER_DIGITS: usize = 32;

fn call_args(line: &Map<String, Value>) -> Option<Vec<String>> {
    let args = line.get("args")?.as_array()?;
    args.iter().map(|a| a.as_str().filter(|hex| is_hex(hex)).map(str::to_string)).collect()
}

/// A C identifier, or two joined by a dot (`param.buf`).
fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

fn is_hex(text: &str) -> bool {
    text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What the sanitizers said when they stopped a run.
#[derive(Debug, PartialEq, Eq)]
enum Report {
    MemoryCap,
    Error(String),
}

/// The last sanitizer report in `stderr`, which is the one that stopped the
/// program, whatever the code under check printed before it. Made
/// deterministic: the kind of error and where it happened (function, file
/// name and line), without addresses, process ids or folders.
fn last_report(stderr: &str) -> Option<Report> {
    let lines: Vec<&str> = stderr.lines().collect();
    lines.iter().enumerate().rev().find_map(|(k, line)| {
        if line.contains("AddressSanitizer: hard rss limit exhausted") {
            return Some(Report::MemoryCap);
        }
        if let Some((_, rest)) = line.split_once("ERROR: AddressSanitizer: ") {
            let mut words = rest.split_whitespace();
            // These two start a sentence where the others give a name.
            let kind = match (words.next().unwrap_or("error"), words.next()) {
                ("attempting", Some("free")) => "bad-free",
                ("attempting", Some(kind)) => kind,
                ("requested", _) => "allocation-size-too-big",
                (kind, _) => kind,
            };
            let stack = lines[k + 1..].iter().skip_while(|l| frame(l).is_none()).map_while(|l| frame(l));
            return Some(Report::Error(match crashed_in(&stack.collect::<Vec<_>>()) {
                Some(at) => format!("AddressSanitizer: {kind} in {at}"),
                None => format!("AddressSanitizer: {kind}"),
            }));
        }
        let (place, message) = line.split_once(": runtime error: ")?;
        let message = without_addresses(message.trim());
        Some(Report::Error(format!("UndefinedBehaviorSanitizer: {message} ({})", file_line(place))))
    })
}

/// One line of a stack: the function, empty when it has no name, and the
/// file and line when the program knows them.
struct Frame<'a> {
    function: &'a str,
    place: Option<String>,
}

/// `    #0 0x5581 in f /tmp/x/new.c:12:13` gives `f` and `new.c:12`. Code
/// without line numbers names its library there, `(/lib/libc.so.6+0x2a1c9)`,
/// which says nothing about the project.
fn frame(line: &str) -> Option<Frame<'_>> {
    let (number, rest) = line.trim_start().strip_prefix('#')?.split_once(' ')?;
    number.parse::<u32>().ok()?;
    let (function, place) = match rest.split_once(" in ") {
        Some((_, named)) => named.split_once(' ').unwrap_or((named, "")),
        None => ("", ""),
    };
    let place = place.trim();
    Some(Frame { function, place: (!place.is_empty() && !place.starts_with('(')).then(|| file_line(place)) })
}

/// Where a crash happened, from the innermost frame out: `f (new.c:12)`. A
/// crash inside a library's code is the project's call to it:
/// `memcpy, called from f (new.c:12)`.
fn crashed_in(stack: &[Frame]) -> Option<String> {
    let at = |f: &Frame| match &f.place {
        Some(place) => format!("{} ({place})", f.function),
        None => f.function.to_string(),
    };
    let own = stack.iter().position(|f| f.place.as_deref().and_then(unit_line).is_some());
    match own {
        Some(k) if k > 0 && !stack[k - 1].function.is_empty() => {
            Some(format!("{}, called from {}", stack[k - 1].function, at(&stack[k])))
        }
        Some(k) => Some(at(&stack[k])),
        None => stack.first().filter(|f| !f.function.is_empty()).map(at),
    }
}

/// The line that `new.c:12` or `old.c:12` names in a version's unit (see
/// [`build`]).
fn unit_line(place: &str) -> Option<u32> {
    [Side::Old, Side::New].iter().find_map(|side| place.strip_prefix(side.name())?.strip_prefix(".c:")?.parse().ok())
}

/// `text` with each address (`0x7ffd5e8e3b44`) written as `<address>`: the
/// next run has others.
fn without_addresses(text: &str) -> String {
    let mut parts = text.split("0x");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let digits = part.bytes().take_while(u8::is_ascii_hexdigit).count();
        out.push_str(if digits > 0 { "<address>" } else { "0x" });
        out.push_str(&part[digits..]);
    }
    out
}

/// `/tmp/x/new.c:12:13` gives `new.c:12`.
fn file_line(place: &str) -> String {
    let name = place.rsplit('/').next().unwrap_or(place);
    let mut parts = name.split(':');
    match (parts.next(), parts.next()) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        _ => name.to_string(),
    }
}
