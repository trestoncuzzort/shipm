//! Replay: a counterexample run for real. The harness is compiled by gcc
//! (the compiler that preprocessed the units) with AddressSanitizer and
//! UndefinedBehaviorSanitizer and run inside the sandbox on the
//! counterexample's inputs; it prints every value and check as a line of
//! JSON (see `harness_runtime.h`).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

use crate::cbmc::InputValue;
use crate::sandbox;
use crate::tools::Toolchain;

/// The replay driver: `main` from the runtime header, a unit of its own.
pub const REPLAY_MAIN: &str = "#define SHIPM_REPLAY_MAIN\n#include \"harness_runtime.h\"\n";

/// Which copies run. One copy alone tells which one a sanitizer stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
    Both,
}

impl Side {
    fn arg(self) -> &'static str {
        match self {
            Side::Old => "old",
            Side::New => "new",
            Side::Both => "both",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayRun {
    /// The harness's checks that did not hold (only when both copies ran).
    pub failed_checks: Vec<String>,
    /// The first sanitizer report, without addresses or folder names, so
    /// the same run always gives the same text.
    pub sanitizer_error: Option<String>,
    /// A stand-in for outside code supplied an answer.
    pub stub_used: bool,
    pub old_return_hex: Option<String>,
    pub new_return_hex: Option<String>,
    /// Every value the harness printed (`return.old`, `param.buf.new`,
    /// `global.g.old`...), as hex.
    pub values: BTreeMap<String, String>,
    /// The harness printed its last line: nothing stopped it.
    pub finished: bool,
    pub timed_out: bool,
    /// What makes this replay doubtful: an input missing or of the wrong
    /// size, an assumption that does not hold, a bound reached, a stop
    /// without a sanitizer report.
    pub problems: Vec<String>,
}

/// Compiles `files` (relative to `workdir`, with `harness_runtime.h`
/// beside them) and the replay driver into `workdir/replay`.
pub fn build(tc: &Toolchain, workdir: &Path, files: &[PathBuf], timeout: Duration) -> Result<PathBuf> {
    fs::write(workdir.join("replay_main.c"), REPLAY_MAIN)?;
    let mut argv: Vec<String> = [
        // -fno-builtin: a call reaches the stand-in or the C library, never
        // a copy the compiler expanded in place.
        "-g",
        "-O0",
        "-fno-omit-frame-pointer",
        "-fno-builtin",
        "-fsanitize=address,undefined",
        "-fno-sanitize-recover=undefined",
        "-DSHIPM_REPLAY",
        // Each function in its own section, and the linker drops the ones
        // the harness never reaches: a real unit defines more functions than
        // the changed one, and those may call code in other files.
        "-ffunction-sections",
        "-fdata-sections",
        "-Wl,--gc-sections",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    argv.insert(0, tc.cc.to_string_lossy().into_owned());
    argv.extend(files.iter().map(|f| f.to_string_lossy().into_owned()));
    argv.extend(["replay_main.c", "-o", "replay"].map(String::from));
    let done = sandbox::run(tc, workdir, &argv, &[], timeout)?;
    if done.timed_out {
        bail!("building the replay took longer than {timeout:?}");
    }
    if !done.output.status.success() {
        bail!("building the replay failed: {}", String::from_utf8_lossy(&done.output.stderr).trim());
    }
    Ok(workdir.join("replay"))
}

/// Runs the replay binary on `inputs` inside the sandbox.
pub fn run(tc: &Toolchain, bin: &Path, inputs: &[InputValue], side: Side, timeout: Duration) -> Result<ReplayRun> {
    let workdir = bin.parent().ok_or_else(|| anyhow!("the replay binary has no folder"))?;
    let mut argv = vec![bin.to_string_lossy().into_owned(), side.arg().to_string()];
    argv.extend(inputs.iter().map(|i| format!("{}={}", i.name, i.bytes_hex)));
    let done = sandbox::run(tc, workdir, &argv, &[], timeout)?;

    let mut run = ReplayRun { timed_out: done.timed_out, ..ReplayRun::default() };
    for line in String::from_utf8_lossy(&done.output.stdout).lines() {
        // Lines the harness did not print (if the code under test writes to
        // standard output) are not JSON objects and are skipped.
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(line) else { continue };
        let text = |key: &str| m.get(key).and_then(Value::as_str).map(str::to_string);
        if let (Some(id), Some(ok)) = (text("check"), m.get("ok").and_then(Value::as_bool)) {
            if !ok {
                run.failed_checks.push(id);
            }
        } else if let (Some(what), Some(hex)) = (text("value"), text("hex")) {
            match what.as_str() {
                "return.old" => run.old_return_hex = Some(hex.clone()),
                "return.new" => run.new_return_hex = Some(hex.clone()),
                _ => {}
            }
            run.values.insert(what, hex);
        } else if let Some(name) = text("missing_input") {
            run.problems.push(format!("input {name} missing"));
        } else if let Some(name) = text("input_size") {
            run.problems.push(format!("input {name} has the wrong size"));
        } else if let Some(name) = text("bad_input") {
            run.problems.push(format!("input {name} is not hex"));
        } else if let Some(what) = text("assumption_failed") {
            run.problems.push(format!("assumption does not hold: {what}"));
        } else if let Some(id) = text("bound") {
            run.problems.push(format!("bound reached: {id}"));
        } else if let Some(used) = m.get("stub_used").and_then(Value::as_bool) {
            run.stub_used = used;
        } else if m.get("done").and_then(Value::as_bool) == Some(true) {
            run.finished = true;
        }
    }
    run.sanitizer_error = sanitizer_error(&String::from_utf8_lossy(&done.output.stderr));
    if run.timed_out {
        run.problems.push(format!("time cap of {timeout:?} reached"));
    } else if !run.finished && run.sanitizer_error.is_none() {
        run.problems.push(format!("stopped before the end ({})", done.output.status));
    }
    Ok(run)
}

/// The first sanitizer report in `stderr`, made deterministic: the kind of
/// error and where it happened (function, file name and line), without
/// addresses, process ids or folders.
fn sanitizer_error(stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr.lines().collect();
    for (k, line) in lines.iter().enumerate() {
        if let Some(rest) = line.split("ERROR: AddressSanitizer: ").nth(1) {
            let kind = rest.split_whitespace().next().unwrap_or("error");
            let frame = lines[k + 1..].iter().find_map(|l| asan_frame(l));
            return Some(match frame {
                Some(at) => format!("AddressSanitizer: {kind} in {at}"),
                None => format!("AddressSanitizer: {kind}"),
            });
        }
        if let Some((place, message)) = line.split_once(": runtime error: ") {
            return Some(format!("UndefinedBehaviorSanitizer: {} ({})", message.trim(), file_line(place)));
        }
    }
    None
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
