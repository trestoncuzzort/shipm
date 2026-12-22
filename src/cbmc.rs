//! Running CBMC on a harness and reading what it reports.
//!
//! The flags were fixed by the Task 0 spike, whose JSON outputs are kept as
//! test fixtures (`tests/fixtures/cbmc/`), so the parser is tested against
//! what CBMC really prints.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

use crate::audit::{self, Function};
use crate::harness::{Bounds, STARTED};
use crate::names::{Tag, OLD_SUFFIX};
use crate::sandbox::{self, Folder, Job};
use crate::text::without_backtrace;
use crate::tools::{program_name, Finished, Toolchain};
use crate::writes::Reader;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Success,
    Failure,
    /// CBMC decided nothing about the property. Never read as a success.
    Unknown,
}

pub use crate::model::InputValue;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    /// CBMC's name for it, such as `shipm_harness.assertion.1` or `f.overflow.3`.
    pub id: String,
    /// The assertion's text: `shipm.return` for the harness's own checks.
    pub description: String,
    /// The function the property sits in.
    pub function: String,
    pub status: Status,
    /// The inputs of the counterexample, for a failed property.
    pub inputs: Vec<InputValue>,
    /// What outside code wrote on the way to it, and where to.
    pub wrote: Vec<String>,
}

impl Property {
    pub fn failed(&self) -> bool {
        self.status == Status::Failure
    }

    /// A loop ran past the unwinding bound.
    pub fn is_unwinding(&self) -> bool {
        self.id.contains(".unwind.")
    }

    /// A bound of the check was reached: loop unwinding, or more calls to
    /// one outside function than its stand-in can answer.
    pub fn is_bound(&self) -> bool {
        self.is_unwinding() || self.description.starts_with("shipm.bound.")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CbmcResult {
    pub properties: Vec<Property>,
    /// CBMC was stopped at the time cap; nothing was decided.
    pub timed_out: bool,
}

impl CbmcResult {
    /// Takes out the check that a model with constructors starts with (see
    /// [`STARTED`]): whether any input got to the harness.
    pub fn take_started(&mut self) -> bool {
        let start = self.properties.iter().position(|p| p.description == STARTED);
        start.is_some_and(|at| self.properties.remove(at).failed())
    }
}

/// Where a check starts, by its untagged name.
const ENTRY: &str = "shipm_harness";

/// The linked program, in the folder its files are in.
const PROGRAM: &str = "harness.goto";

/// The CBMC flags for a check within `bounds`.
pub fn flags(bounds: &Bounds) -> Vec<String> {
    let unwind = bounds.unwind.to_string();
    [
        "--function",
        ENTRY,
        "--unwind",
        &unwind,
        "--unwinding-assertions",
        // Without it CBMC takes `for (;;);` as an assumption that no input
        // gets there, and the path is gone.
        "--no-self-loops-to-assumptions",
        "--unwindset",
        "memcmp.0:1025",
        "--bounds-check",
        "--pointer-check",
        "--div-by-zero-check",
        "--signed-overflow-check",
        "--json-ui",
        "--trace",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The CBMC flags for asking what an input within `bounds` reaches: the same
/// paths, cut at the same bounds, and no check but the text's own assertions.
pub fn reach_flags(bounds: &Bounds) -> Vec<String> {
    let checks = |flag: &String| flag.ends_with("-check") || flag == "--unwinding-assertions" || flag == "--trace";
    let mut flags = flags(bounds);
    flags.retain(|flag| !checks(flag));
    // What is reached depends on the branches alone: slicing leaves out the
    // values that no branch reads, most of the work in arithmetic code.
    flags.extend(["--no-standard-checks", "--no-unwinding-assertions", "--slice-formula"].map(str::to_string));
    flags
}

/// Every check of a version's own code that CBMC makes unasked or because of
/// [`flags`]. goto-instrument makes fewer unasked, so it is told each one.
const OWN_CHECKS: [&str; 6] = [
    "--bounds-check",
    "--pointer-check",
    "--pointer-primitive-check",
    "--div-by-zero-check",
    "--signed-overflow-check",
    "--undefined-shift-check",
];

/// Makes assumptions of the checks CBMC adds to a program. The assertions in
/// the program's text stay.
const ASSUME_CHECKS: &str = "--assert-to-assume";

/// CBMC's address-space cap, the one every tool that reads the pull
/// request's code runs under. Past it CBMC fails, and the function's outcome
/// is `unknown`, instead of the machine running out of memory.
pub const MEMORY_CAP_BYTES: u64 = sandbox::TOOL_MEMORY_CAP_BYTES;

/// The time cap for goto-cc and goto-instrument, which only compile and list.
const TOOL_TIMEOUT: Duration = Duration::from_secs(300);

/// Links `files` (paths relative to `workdir`), whose generated names carry
/// `tag`, into the program [`run`] checks, and lists its functions for the
/// [`audit`]. `None` when both together took longer than `timeout`.
pub fn link(
    tc: &Toolchain,
    workdir: &Path,
    files: &[PathBuf],
    tag: &Tag,
    timeout: Duration,
) -> Result<Option<Vec<Function>>> {
    let deadline = Instant::now() + timeout;
    let mut argv = vec![path(&tc.goto_cc)];
    // With an entry point goto-cc writes out what every variable starts with:
    // the audit reads tables of functions there.
    argv.extend(["--function".to_string(), tag.apply(ENTRY)]);
    argv.extend(files.iter().map(|f| path(f)));
    argv.extend(["-o".to_string(), PROGRAM.to_string()]);
    let done = run_tool(tc, workdir, &argv, left(deadline), OUTPUT_CAP)?;
    if done.timed_out {
        return Ok(None);
    }
    if !done.output.status.success() {
        bail!("goto-cc failed: {}", tag.readable(&said(&done)));
    }
    let argv = [path(&tc.goto_instrument), "--show-goto-functions".into(), "--json-ui".into(), PROGRAM.into()];
    let done = run_tool(tc, workdir, &argv, left(deadline), LISTING_CAP)?;
    if done.timed_out {
        return Ok(None);
    }
    if !done.output.status.success() {
        bail!("goto-instrument failed: {}", tag.readable(&said(&done)));
    }
    audit::read(&String::from_utf8_lossy(&done.output.stdout)).map(Some)
}

/// CBMC's symbol table for `unit`, a file in `workdir`, as JSON: every
/// function as it is written, before CBMC has chosen an order for its parts.
/// `None` when that took longer than `timeout`.
pub fn symbols(tc: &Toolchain, workdir: &Path, unit: &str, timeout: Duration) -> Result<Option<String>> {
    let argv = [&path(&tc.cbmc), "--show-symbol-table", "--json-ui", unit].map(str::to_string);
    let done = run_tool(tc, workdir, &argv, timeout.min(TOOL_TIMEOUT), LISTING_CAP)?;
    if !done.timed_out && crashed(&done) {
        bail!("cbmc failed: {}", said(&done));
    }
    Ok((!done.timed_out).then(|| String::from_utf8_lossy(&done.output.stdout).into_owned()))
}

/// The enums of the program [`link`] left in `workdir`, by CBMC's names for
/// them: how many bits each has, and whether it is signed.
pub fn enums(tc: &Toolchain, workdir: &Path, timeout: Duration) -> Result<BTreeMap<String, (usize, bool)>> {
    let argv = [path(&tc.goto_instrument), "--show-symbol-table".into(), "--json-ui".into(), PROGRAM.into()];
    let done = run_tool(tc, workdir, &argv, timeout.min(TOOL_TIMEOUT), OUTPUT_CAP)?;
    if done.timed_out || !done.output.status.success() {
        bail!("goto-instrument listed no types");
    }
    let listed: Value = serde_json::from_slice(&done.output.stdout).context("reading the types of the program")?;
    let tables = listed.as_array().into_iter().flatten().filter_map(|part| part.get("symbolTable")?.as_object());
    let of = |(name, symbol): (&String, &Value)| {
        let c_type = symbol.get("type").filter(|t| t["id"] == "c_enum")?;
        let number = &c_type["sub"][0];
        let bits = number["namedSub"]["width"]["id"].as_str()?.parse().ok()?;
        Some((name.clone(), (bits, number["id"] == "signedbv")))
    };
    Ok(tables.flatten().filter_map(of).collect())
}

/// The time from now to `deadline`, and never more than the tools' own cap.
fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now()).min(TOOL_TIMEOUT)
}

/// What a goto-cc error says about the two versions, when it is a type
/// conflict between them; `None` for any other error. The harness declares
/// the old copy of `target`, and of each compared global, with the new
/// version's types, so goto-cc refuses the link when a type they use (a
/// typedef, a structure) is defined differently in the old unit.
pub fn type_conflict(error: &str, target: &str) -> Option<String> {
    if error.contains(&format!("conflicting function declarations '{target}{OLD_SUFFIX}'")) {
        return Some("signature changed: a type it uses is defined differently in each version".into());
    }
    let after = error.split("conflicting types for variable '").nth(1)?;
    let global = after.split('\'').next()?.strip_suffix(OLD_SUFFIX)?;
    Some(format!("global {global} has a different type in each version"))
}

/// Runs CBMC on the program [`link`] left in `workdir`, in the sandbox, with
/// its memory capped, for at most `timeout`.
pub fn run(tc: &Toolchain, workdir: &Path, tag: &Tag, bounds: &Bounds, timeout: Duration) -> Result<CbmcResult> {
    run_with(tc, workdir, tag, &flags(bounds), timeout)
}

/// [`run`] for a program whose own code [`run`] has found no fault in within the
/// same bounds: only the assertions in the program's text are asked, and
/// whether a bound was passed.
pub fn run_settled(
    tc: &Toolchain,
    workdir: &Path,
    tag: &Tag,
    bounds: &Bounds,
    timeout: Duration,
) -> Result<CbmcResult> {
    let mut flags = flags(bounds);
    flags.retain(|flag| !flag.ends_with("-check"));
    flags.push("--no-standard-checks".into());
    // That turns this one off too.
    flags.retain(|flag| flag != "--unwinding-assertions");
    flags.push("--unwinding-assertions".into());
    run_with(tc, workdir, tag, &flags, timeout)
}

/// [`run`] with [`reach_flags`]: an assertion fails when an input reaches it,
/// and comes with that input.
pub fn reached(tc: &Toolchain, workdir: &Path, tag: &Tag, bounds: &Bounds, timeout: Duration) -> Result<CbmcResult> {
    let mut flags = reach_flags(bounds);
    // CBMC would take a small array apart, slicing would drop the elements
    // that no question names, and the trace would not show the rest either.
    flags.extend(["--no-array-field-sensitivity", "--trace"].map(str::to_string));
    run_with(tc, workdir, tag, &flags, timeout)
}

/// [`run`], for inputs on which no check that CBMC adds fails either: they are
/// assumptions, and only the assertions in the program's text are asked.
pub fn run_unharmed(
    tc: &Toolchain,
    workdir: &Path,
    tag: &Tag,
    bounds: &Bounds,
    timeout: Duration,
) -> Result<CbmcResult> {
    let mut flags = flags(bounds);
    flags.push(ASSUME_CHECKS.into());
    run_with(tc, workdir, tag, &flags, timeout)
}

/// [`reached`], for the inputs [`run_unharmed`] looks at.
pub fn reached_unharmed(
    tc: &Toolchain,
    workdir: &Path,
    tag: &Tag,
    bounds: &Bounds,
    timeout: Duration,
) -> Result<CbmcResult> {
    let mut flags = reach_flags(bounds);
    flags.retain(|flag| flag != "--no-standard-checks");
    flags.extend(OWN_CHECKS.map(str::to_string));
    flags.push(ASSUME_CHECKS.into());
    run_with(tc, workdir, tag, &flags, timeout)
}

/// Compiles `unit` into `out`, for [`link`], with each check of its own code
/// as an assumption: no input on which one fails goes on. `false` when that
/// took longer than `timeout`.
pub fn assume_checks(
    tc: &Toolchain,
    workdir: &Path,
    unit: &Path,
    out: &Path,
    tag: &Tag,
    timeout: Duration,
) -> Result<bool> {
    const CHECKED: &str = "checked.goto";
    let deadline = Instant::now() + timeout;
    let compile = [&path(&tc.goto_cc), "-c", &path(unit), "-o", CHECKED].map(str::to_string).to_vec();
    let mut assume = vec![path(&tc.goto_instrument), ASSUME_CHECKS.into()];
    assume.extend(OWN_CHECKS.map(str::to_string));
    assume.extend([CHECKED.into(), path(out)]);
    for argv in [compile, assume] {
        let done = run_tool(tc, workdir, &argv, left(deadline), OUTPUT_CAP)?;
        if done.timed_out {
            return Ok(false);
        }
        if !done.output.status.success() {
            bail!("{} failed: {}", program_name(&argv[0]), tag.readable(&said(&done)));
        }
    }
    Ok(true)
}

fn run_with(tc: &Toolchain, workdir: &Path, tag: &Tag, flags: &[String], timeout: Duration) -> Result<CbmcResult> {
    let mut argv = vec![path(&tc.cbmc), PROGRAM.into()];
    argv.extend(flags.iter().map(|flag| tag.apply(flag)));
    let done = run_tool(tc, workdir, &argv, timeout, OUTPUT_CAP)?;
    if done.timed_out {
        return Ok(CbmcResult { properties: Vec::new(), timed_out: true });
    }
    let text = tag.remove(&String::from_utf8_lossy(&done.output.stdout));
    let failed = || format!("cbmc exited with {}: {}", done.output.status, tag.readable(&tail(&done.output.stderr)));
    match parse_json(&text) {
        Ok(properties) => Ok(CbmcResult { properties, timed_out: false }),
        // Where its output breaks off differs from run to run.
        Err(_) if crashed(&done) => bail!(failed()),
        Err(e) => Err(e.context(failed())),
    }
}

/// How much a tool may print. A counterexample's trace takes megabytes.
const OUTPUT_CAP: usize = 256 << 20;

/// How much the listing of a program may hold. It spells out every entry of
/// every table: a file with one of 20,000 rows takes 300 MB.
const LISTING_CAP: usize = 1 << 30;

/// Runs one of CBMC's tools in the sandbox on files in `workdir`, with its
/// memory capped.
fn run_tool(tc: &Toolchain, workdir: &Path, argv: &[String], timeout: Duration, output_cap: usize) -> Result<Finished> {
    let done = sandbox::run(
        tc,
        &Job {
            argv,
            folder: Folder::Writable(workdir),
            timeout,
            memory_bytes: Some(MEMORY_CAP_BYTES),
            output_bytes: output_cap,
            ..Job::default()
        },
    )?;
    if done.truncated && !done.timed_out {
        bail!("{} printed more than {} MB", program_name(&argv[0]), output_cap >> 20);
    }
    Ok(done)
}

fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Whether a signal ended a tool. The sandbox gives it as an exit code.
pub(crate) fn crashed(done: &Finished) -> bool {
    done.output.status.code().is_none_or(|code| code >= 128)
}

/// What a tool that failed said, or how it ended when it said nothing.
pub(crate) fn said(done: &Finished) -> String {
    let said = tail(&done.output.stderr);
    if said.is_empty() {
        done.output.status.to_string()
    } else {
        said
    }
}

/// The last lines of a tool's error output, for error messages. Of a report
/// about its own crash the first ones: they say what failed, and what follows
/// can be a page of the expression it was at.
fn tail(bytes: &[u8]) -> String {
    let text = without_backtrace(&String::from_utf8_lossy(bytes));
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let report = lines.iter().position(|l| *l == "Invariant check failed");
    let start = report.unwrap_or(lines.len().saturating_sub(8));
    lines[start..].iter().take(8).copied().collect::<Vec<_>>().join("\n")
}

/// Reads CBMC's `--json-ui` output.
pub fn parse_json(text: &str) -> Result<Vec<Property>> {
    let messages: Vec<Value> = serde_json::from_str(text).context("cbmc output is not JSON")?;
    let Some(results) = messages.iter().find_map(|m| m.get("result")) else {
        let errors: Vec<&str> = messages
            .iter()
            .filter(|m| m.get("messageType").and_then(Value::as_str) == Some("ERROR"))
            .filter_map(|m| m.get("messageText").and_then(Value::as_str))
            .collect();
        if errors.is_empty() {
            bail!("cbmc reported no results");
        }
        bail!("cbmc reported no results: {}", errors.join("; "));
    };
    results.as_array().ok_or_else(|| anyhow!("cbmc's result is not a list"))?.iter().map(property).collect()
}

fn property(p: &Value) -> Result<Property> {
    let field = |name: &str| {
        p.get(name).and_then(Value::as_str).map(str::to_string).ok_or_else(|| anyhow!("a property without {name}"))
    };
    let status = match field("status")?.as_str() {
        "SUCCESS" => Status::Success,
        "FAILURE" => Status::Failure,
        _ => Status::Unknown,
    };
    let function =
        p.get("sourceLocation").and_then(|l| l.get("function")).and_then(Value::as_str).unwrap_or("").to_string();
    let trace = p.get("trace").and_then(Value::as_array).filter(|_| status == Status::Failure);
    let inputs = trace.map(|trace| trace_inputs(trace)).unwrap_or_default();
    let wrote = trace.map(|trace| trace_writes(trace)).unwrap_or_default();
    Ok(Property { id: field("property")?, description: field("description")?, function, status, inputs, wrote })
}

/// What outside code wrote (see [`crate::writes`]).
fn trace_writes(trace: &[Value]) -> Vec<String> {
    let mut reader = Reader::default();
    for step in trace {
        let name = step.get("lhs").and_then(Value::as_str).filter(|name| name.starts_with("shipm_"));
        let bits = step.get("value").and_then(|v| v.get("binary")).and_then(Value::as_str);
        if let (Some(name), Some(bits)) = (name, bits) {
            reader.take(name, bits);
        }
    }
    reader.finish()
}

/// The first value assigned to each harness input. Inputs are declared,
/// never assigned, so the first assignment is the value CBMC chose; later
/// ones are the function writing into a buffer.
fn trace_inputs(trace: &[Value]) -> Vec<InputValue> {
    let mut seen = BTreeSet::new();
    let mut inputs = Vec::new();
    for step in trace {
        if step.get("stepType").and_then(Value::as_str) != Some("assignment") {
            continue;
        }
        let Some(lhs) = step.get("lhs").and_then(Value::as_str) else { continue };
        if !is_input_name(lhs) || !seen.insert(lhs.to_string()) {
            continue;
        }
        if let Some(bytes) = step.get("value").and_then(value_bytes) {
            inputs.push(InputValue { name: lhs.to_string(), bytes_hex: hex::encode(bytes) });
        }
    }
    inputs
}

fn is_input_name(lhs: &str) -> bool {
    let numbered =
        |prefix: &str| lhs.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let named = |prefix: &str| {
        lhs.strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    };
    numbered("shipm_in_")
        || numbered("shipm_buf_")
        || numbered("shipm_end_")
        || named("shipm_init_")
        || named("shipm_rets_")
        || lhs == "shipm_new_first"
}

/// The bytes of a trace value, little-endian. Values without a bit
/// pattern (pointers, structs) give `None`.
fn value_bytes(v: &Value) -> Option<Vec<u8>> {
    if let Some(bits) = v.get("binary").and_then(Value::as_str) {
        return bits_to_bytes(bits);
    }
    if v.get("name").and_then(Value::as_str) != Some("array") {
        return None;
    }
    let mut elements: Vec<(u64, &Value)> = v
        .get("elements")?
        .as_array()?
        .iter()
        .map(|e| Some((e.get("index")?.as_u64()?, e.get("value")?)))
        .collect::<Option<_>>()?;
    elements.sort_by_key(|(index, _)| *index);
    let mut bytes = Vec::new();
    for (expected, (index, value)) in elements.into_iter().enumerate() {
        if index != expected as u64 {
            return None;
        }
        bytes.extend(value_bytes(value)?);
    }
    Some(bytes)
}

/// A most-significant-first bit string as little-endian bytes, padded with
/// zero bits to whole bytes (`_Bool` comes as a single bit).
fn bits_to_bytes(bits: &str) -> Option<Vec<u8>> {
    if bits.is_empty() || !bits.bytes().all(|b| b == b'0' || b == b'1') {
        return None;
    }
    let padded = format!("{}{bits}", "0".repeat((8 - bits.len() % 8) % 8));
    let mut bytes: Vec<u8> =
        padded.as_bytes().chunks(8).map(|chunk| chunk.iter().fold(0u8, |acc, b| acc << 1 | (b - b'0'))).collect();
    bytes.reverse();
    Some(bytes)
}
