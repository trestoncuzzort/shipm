//! Running CBMC on a harness and reading what it reports.
//!
//! The flags were fixed by the Task 0 spike, whose JSON outputs are kept as
//! test fixtures (`tests/fixtures/cbmc/`), so the parser is tested against
//! what CBMC really prints.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

use crate::harness::Bounds;
use crate::rename::OLD_SUFFIX;
use crate::sandbox::{self, Folder, Job};
use crate::tools::{program_name, Finished, Toolchain};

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

/// The CBMC flags for a check within `bounds`.
pub fn flags(bounds: &Bounds) -> Vec<String> {
    let unwind = bounds.unwind.to_string();
    [
        "--function",
        "shipm_harness",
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

/// CBMC's address-space cap, the one every tool that reads the pull
/// request's code runs under. Past it CBMC fails, and the function's outcome
/// is `unknown`, instead of the machine running out of memory.
pub const MEMORY_CAP_BYTES: u64 = sandbox::TOOL_MEMORY_CAP_BYTES;

/// The time cap for goto-cc and goto-instrument, which only compile and list.
const TOOL_TIMEOUT: Duration = Duration::from_secs(300);

/// Functions without a body once `files` are linked: code outside both
/// units, CBMC's own internals and the C library functions CBMC models.
/// `None` when linking and listing took longer than `timeout`.
pub fn undefined_functions(
    tc: &Toolchain,
    workdir: &Path,
    files: &[PathBuf],
    timeout: Duration,
) -> Result<Option<BTreeSet<String>>> {
    let deadline = Instant::now() + timeout;
    if !goto_cc(tc, workdir, files, "undefined.goto", timeout)? {
        return Ok(None);
    }
    let argv = [path(&tc.goto_instrument), "--list-undefined-functions".into(), "undefined.goto".into()];
    let done = run_tool(tc, workdir, &argv, left(deadline))?;
    if done.timed_out {
        return Ok(None);
    }
    if !done.output.status.success() {
        bail!("goto-instrument failed: {}", tail(&done.output.stderr));
    }
    Ok(Some(
        String::from_utf8_lossy(&done.output.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("Reading GOTO program"))
            .map(str::to_string)
            .collect(),
    ))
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

/// Compiles `files` (paths relative to `workdir`) with goto-cc and runs
/// CBMC on them in the sandbox, with its memory capped; both together stop
/// at `timeout`.
pub fn run(
    tc: &Toolchain,
    workdir: &Path,
    files: &[PathBuf],
    bounds: &Bounds,
    timeout: Duration,
) -> Result<CbmcResult> {
    run_with(tc, workdir, files, flags(bounds), timeout)
}

/// [`run`] with [`reach_flags`]: an assertion fails when an input reaches it.
pub fn reached(
    tc: &Toolchain,
    workdir: &Path,
    files: &[PathBuf],
    bounds: &Bounds,
    timeout: Duration,
) -> Result<CbmcResult> {
    run_with(tc, workdir, files, reach_flags(bounds), timeout)
}

fn run_with(
    tc: &Toolchain,
    workdir: &Path,
    files: &[PathBuf],
    flags: Vec<String>,
    timeout: Duration,
) -> Result<CbmcResult> {
    let deadline = Instant::now() + timeout;
    if !goto_cc(tc, workdir, files, "harness.goto", timeout)? {
        return Ok(CbmcResult { properties: Vec::new(), timed_out: true });
    }
    let mut argv = vec![path(&tc.cbmc), "harness.goto".into()];
    argv.extend(flags);
    let done = run_tool(tc, workdir, &argv, deadline.saturating_duration_since(Instant::now()))?;
    if done.timed_out {
        return Ok(CbmcResult { properties: Vec::new(), timed_out: true });
    }
    let text = String::from_utf8_lossy(&done.output.stdout);
    let properties = parse_json(&text)
        .with_context(|| format!("cbmc exited with {}: {}", done.output.status, tail(&done.output.stderr)))?;
    Ok(CbmcResult { properties, timed_out: false })
}

/// Compiles `files` into `out_name`; `false` when that took longer than
/// `timeout` (or the tools' own cap, whichever is shorter).
fn goto_cc(tc: &Toolchain, workdir: &Path, files: &[PathBuf], out_name: &str, timeout: Duration) -> Result<bool> {
    let mut argv = vec![path(&tc.goto_cc)];
    argv.extend(files.iter().map(|f| path(f)));
    argv.extend(["-o".to_string(), out_name.to_string()]);
    let done = run_tool(tc, workdir, &argv, timeout.min(TOOL_TIMEOUT))?;
    if done.timed_out {
        return Ok(false);
    }
    if !done.output.status.success() {
        bail!("goto-cc failed: {}", tail(&done.output.stderr));
    }
    Ok(true)
}

/// How much a tool may print. A counterexample's trace takes megabytes.
const OUTPUT_CAP: usize = 256 << 20;

/// Runs one of CBMC's tools in the sandbox on files in `workdir`, with its
/// memory capped.
fn run_tool(tc: &Toolchain, workdir: &Path, argv: &[String], timeout: Duration) -> Result<Finished> {
    let done = sandbox::run(
        tc,
        &Job {
            argv,
            folder: Folder::Writable(workdir),
            timeout,
            memory_bytes: Some(MEMORY_CAP_BYTES),
            output_bytes: OUTPUT_CAP,
            ..Job::default()
        },
    )?;
    if done.truncated && !done.timed_out {
        bail!("{} printed more than {} MB", program_name(&argv[0]), OUTPUT_CAP >> 20);
    }
    Ok(done)
}

fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The last lines of a tool's error output, for error messages.
fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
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
    let inputs = match p.get("trace").and_then(Value::as_array) {
        Some(trace) if status == Status::Failure => trace_inputs(trace),
        _ => Vec::new(),
    };
    Ok(Property { id: field("property")?, description: field("description")?, function, status, inputs })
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
