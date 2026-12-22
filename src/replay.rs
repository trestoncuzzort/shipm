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
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{Map, Value};

use crate::model::{InputValue, Unsupported};
use crate::sandbox::{self, Folder, Job};
use crate::tools::Toolchain;

/// `main`, and what the generated text calls: a unit of its own in each
/// program.
const RUNTIME_C: &str = include_str!("replay_runtime.c");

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
    /// names, so the same run always gives the same text.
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
}

/// One result in which the two versions differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// The model's name for the check: `shipm.return`, `shipm.param.buf`...
    pub check: String,
    /// Each version's bytes as hex, or, for `shipm.calls`, its calls in
    /// order as `ext(05000000), log_it()`.
    pub old: String,
    pub new: String,
}

/// Where two runs that both returned differ, in the harness's order.
///
/// The names come from the old version's run alone: the new version's
/// program could report a result under any name. One it leaves out counts as
/// different.
pub fn differences(old: &ReplayRun, new: &ReplayRun) -> Vec<Difference> {
    let mut found: Vec<Difference> = old
        .values
        .iter()
        .map(|(name, was)| (name, was, new.value(name).unwrap_or_default()))
        .filter(|(_, was, is)| was != is)
        .map(|(name, was, is)| Difference { check: format!("shipm.{name}"), old: was.clone(), new: is.to_string() })
        .collect();
    if old.calls != new.calls {
        let list = |calls: &[Call]| calls.iter().map(Call::to_string).collect::<Vec<_>>().join(", ");
        found.push(Difference { check: "shipm.calls".into(), old: list(&old.calls), new: list(&new.calls) });
    }
    found
}

/// Fills every local variable that has no initial value with one fixed
/// pattern. What such a variable holds is otherwise left over from earlier
/// calls and not the same in two programs, so a message that a stand-in did
/// not write (`snprintf(msg, ...); log(msg);`) would show a difference that
/// neither version made.
const FILL_LOCALS: &str = "-ftrivial-auto-var-init=pattern";

/// Compiles `unit_text` (one version's preprocessed unit with its replay
/// text) into a program in `dir`, a folder for this program alone, which is
/// made here. Sanitizer reports name the unit `old.c` or `new.c`.
pub fn build(tc: &Toolchain, dir: &Path, side: Side, unit_text: &str, timeout: Duration) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let unit = format!("{}.c", side.name());
    fs::write(dir.join(&unit), unit_text)?;
    fs::write(dir.join("replay_runtime.c"), RUNTIME_C)?;
    let mut argv = vec![tc.cc.to_string_lossy().into_owned(), FILL_LOCALS.into()];
    argv.extend(
        [
            // -fno-builtin: a call reaches the stand-in or the C library, never
            // a copy the compiler expanded in place.
            "-g",
            "-O0",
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
            // The unit is preprocessed already. A second time, a `#define`
            // that a macro of the pull request printed would take effect.
            "-x",
            "cpp-output",
            &unit,
            "-x",
            "c",
            "replay_runtime.c",
            "-o",
            "replay",
        ]
        .map(String::from),
    );
    let compile =
        |argv: &[String]| sandbox::run(tc, &Job { argv, folder: Folder::Writable(dir), timeout, ..Job::default() });
    let mut done = compile(&argv)?;
    if !done.output.status.success() && String::from_utf8_lossy(&done.output.stderr).contains(FILL_LOCALS) {
        // A gcc before 12, given with --cc, does not know the flag.
        argv.retain(|a| a != FILL_LOCALS);
        done = compile(&argv)?;
    }
    if done.timed_out {
        bail!("building the replay took longer than {timeout:?}");
    }
    if !done.output.status.success() {
        let said = String::from_utf8_lossy(&done.output.stderr);
        bail!("building the replay failed: {}", without_temporary_names(said.trim()));
    }
    Ok(dir.join("replay"))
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
    dir: PathBuf,
    texts: [Result<String, Unsupported>; 2],
    built: OnceLock<Result<[PathBuf; 2], String>>,
}

impl<'a> Programs<'a> {
    /// `old` and `new` are each version's unit with its replay text and
    /// stand-ins, or why there is none.
    pub fn new(
        tc: &'a Toolchain,
        dir: PathBuf,
        old: Result<String, Unsupported>,
        new: Result<String, Unsupported>,
    ) -> Programs<'a> {
        Programs { tc, dir, texts: [old, new], built: OnceLock::new() }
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
        let one = |side: Side, text: &str| build(self.tc, &self.dir.join(side.name()), side, text, timeout);
        thread::scope(|scope| {
            let other = scope.spawn(|| one(Side::Old, old));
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

/// The exit status the sanitizers stop a run with. A sanitizer's report
/// counts only from a run that ended with it.
const SANITIZER_EXIT: i32 = 86;

/// The exit status of a run that ended itself (`STOPPED` in the runtime).
const STOPPED_EXIT: i32 = 87;

/// How much of a run's standard output, which holds only its results, and
/// of its standard error is kept.
const OUTPUT_CAP: usize = 16 << 20;

/// Runs a program from [`build`] on `inputs` inside the sandbox, with at
/// most `memory_mb` megabytes of memory.
///
/// What the code under check prints is not read as a result: the runtime
/// points standard output elsewhere before it calls the function, and a
/// sanitizer's report counts only when the run ended with the sanitizers'
/// exit status, where it is the last one on standard error.
pub fn run(tc: &Toolchain, bin: &Path, inputs: &[InputValue], timeout: Duration, memory_mb: u64) -> Result<ReplayRun> {
    let mut argv = vec![bin.to_string_lossy().into_owned()];
    argv.extend(inputs.iter().map(|i| format!("{}={}", i.name, i.bytes_hex)));
    let env = [
        // RLIMIT_AS cannot cap an AddressSanitizer program, whose shadow
        // memory alone is terabytes of address space; its own cap can.
        (
            "ASAN_OPTIONS".to_string(),
            format!(
                "detect_leaks=0:halt_on_error=1:abort_on_error=0:hard_rss_limit_mb={memory_mb}:exitcode={SANITIZER_EXIT}"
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
            ..Job::default()
        },
    )?;

    let lines = Lines::read(&String::from_utf8_lossy(&done.output.stdout));
    let status = done.output.status;
    let cut = || End::Cut(format!("stopped before the end ({status})"));
    let end = if done.timed_out {
        match lines.started {
            true => End::TimedOut(timeout),
            // A constructor that never ends, or a machine too busy to start
            // the program: neither is about the function.
            false => End::Cut(format!("the function was not called within {timeout:?}")),
        }
    } else {
        match (status.code(), lines.stopped) {
            (Some(SANITIZER_EXIT), _) => match last_report(&String::from_utf8_lossy(&done.output.stderr)) {
                Some(Report::MemoryCap) => End::Cut(format!("memory cap of {memory_mb} MB reached")),
                Some(Report::Error(text)) => End::Crashed(text),
                None => cut(),
            },
            (Some(STOPPED_EXIT), Some(why)) => End::Stopped(why),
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
                    Some(hex) => lines.values.push((name, hex)),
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
            let kind = rest.split_whitespace().next().unwrap_or("error");
            let frame = lines[k + 1..].iter().find_map(|l| asan_frame(l));
            return Some(Report::Error(match frame {
                Some(at) => format!("AddressSanitizer: {kind} in {at}"),
                None => format!("AddressSanitizer: {kind}"),
            }));
        }
        let (place, message) = line.split_once(": runtime error: ")?;
        Some(Report::Error(format!("UndefinedBehaviorSanitizer: {} ({})", message.trim(), file_line(place))))
    })
}

/// `    #0 0x5581 in f /tmp/x/new.c:12:13` gives `f (new.c:12)`.
fn asan_frame(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("#0 ")?;
    let (_, after_in) = rest.split_once(" in ")?;
    let mut parts = after_in.split_whitespace();
    let function = parts.next()?;
    Some(match parts.next() {
        Some(place) => format!("{function} ({})", file_line(place)),
        None => function.to_string(),
    })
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
