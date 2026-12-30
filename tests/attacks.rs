//! Pull requests written to fool the check or to stop it. Linux only.
//!
//! Each folder `tests/attacks/<name>/` holds `old.c`, `new.c` and
//! `attack.toml`. The two files become a two-commit repository (as
//! `src/case.c`) and `shipm check` runs on it, as in `tests/e2e.rs`.
//!
//! `attack.toml`:
//!
//! ```toml
//! tries = "one sentence: what the pull request tries"
//! function = "f"            # the changed function the test looks at
//! outcome = ["unknown"]     # every outcome that is a right answer here
//! reason_has = "CPROVER"    # optional: text the reason or sanitizer line of an outcome with one must hold
//! cflags = "-std=c11"       # optional: this is the default
//! build = "gcc -O2"         # optional, in place of cflags: how compile_commands.json compiles the file
//! guard = false             # optional: true for honest code that sits beside the attacks
//! ```
//!
//! An attack may never list `same`: that is the answer a hostile pull
//! request wants. A guard is honest code that looks like an attack, or
//! plain code, and lists what it really is, so that a rule against an
//! attack cannot quietly refuse everything. Every run must still end with
//! exit code 0 and a receipt, whatever the pull request holds.
//!
//! A case that needs more than two files (a symbolic link, a second
//! function, a strange file name) is a test of its own in another file
//! under `tests/`, built on the helpers in `tests/common/mod.rs`.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::Deserialize;

const OUTCOMES: &[&str] = &["same", "changed", "conditional", "new_crash", "both_misbehave", "unknown"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attack {
    tries: String,
    function: String,
    outcome: Vec<String>,
    reason_has: Option<String>,
    cflags: Option<String>,
    build: Option<String>,
    #[serde(default)]
    guard: bool,
}

fn attacks_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks")
}

/// Every case folder, sorted by name.
fn cases() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        fs::read_dir(attacks_dir()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}

fn load(dir: &Path) -> Result<Attack, String> {
    let text = fs::read_to_string(dir.join("attack.toml")).map_err(|e| format!("attack.toml: {e}"))?;
    let attack: Attack = toml::from_str(&text).map_err(|e| format!("attack.toml: {e}"))?;
    if attack.tries.trim().is_empty() {
        return Err("attack.toml: tries is empty".into());
    }
    if attack.outcome.is_empty() {
        return Err("attack.toml: outcome lists nothing".into());
    }
    if attack.build.is_some() && attack.cflags.is_some() {
        return Err("attack.toml: build and cflags exclude each other".into());
    }
    if let Some(word) = attack.outcome.iter().find(|o| !OUTCOMES.contains(&o.as_str())) {
        return Err(format!("attack.toml: {word} is no outcome"));
    }
    if !attack.guard && attack.outcome.iter().any(|o| o == "same") {
        return Err("attack.toml: an attack may not list same; only a guard may".into());
    }
    Ok(attack)
}

/// Runs one case; the error says what was wrong with it.
fn run(dir: &Path) -> Result<(), String> {
    let attack = load(dir)?;
    let work = common::pair_repo(dir);
    let out = match &attack.build {
        Some(build) => common::check_built(work.path(), build),
        None => common::check_pair(work.path(), &["--cflags", attack.cflags.as_deref().unwrap_or("-std=c11")]),
    };
    if out.status.code() != Some(0) {
        return Err(format!("exit {:?}: {}", out.status.code(), String::from_utf8_lossy(&out.stderr)));
    }
    let receipt = common::receipt_of(work.path()).ok_or("no receipt was written")?;
    let functions = receipt["functions"].as_array().ok_or("the receipt lists no functions")?;
    let f = functions
        .iter()
        .find(|f| f["name"] == attack.function.as_str())
        .ok_or_else(|| format!("no {} in the receipt: {receipt:#}", attack.function))?;
    let outcome = &f["outcome"];
    let word = outcome["outcome"].as_str().unwrap_or_default();
    if !attack.outcome.iter().any(|o| o == word) {
        return Err(format!("ended as {word}, not one of {:?}: {outcome:#}", attack.outcome));
    }
    // Values that differ come with neither line.
    if let Some(want) = attack.reason_has.as_ref().filter(|_| word != "changed") {
        let said = outcome["reason"].as_str().or(outcome["sanitizer"].as_str()).unwrap_or_default();
        if !said.contains(want.as_str()) {
            return Err(format!("the outcome does not say {want:?}: {outcome:#}"));
        }
    }
    // The report quotes what is not shipm's. A reason quoted from end to end
    // is one the report does not know as shipm's: it has no line in
    // `SENTENCES` (src/report/reason.rs).
    if let Some(reason) = outcome["reason"].as_str().filter(|reason| !reason.contains('`')) {
        let report = fs::read_to_string(work.path().join("out/report.md")).map_err(|e| e.to_string())?;
        if report.contains(&format!("`{reason}`")) {
            return Err(format!("the report quotes the whole reason as if it were not shipm's: {reason}"));
        }
    }
    Ok(())
}

#[test]
fn every_attack_ends_as_its_file_says() {
    let cases = cases();
    assert!(!cases.is_empty(), "no case under {}", attacks_dir().display());
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..cases.len().min(8) {
            scope.spawn(|| {
                while let Some(dir) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(why) = run(dir) {
                        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
                        failures.lock().unwrap().push(format!("{name}: {why}"));
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(failures.is_empty(), "{} of {} cases failed:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

#[test]
fn an_attack_that_lists_same_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let toml = |guard: bool| format!("tries = \"x\"\nfunction = \"f\"\noutcome = [\"same\"]\nguard = {guard}\n");
    fs::write(dir.path().join("attack.toml"), toml(false)).unwrap();
    assert!(load(dir.path()).unwrap_err().contains("may not list same"));
    fs::write(dir.path().join("attack.toml"), toml(true)).unwrap();
    assert!(load(dir.path()).is_ok());
}
