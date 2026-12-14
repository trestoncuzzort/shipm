//! Where untrusted code runs: bubblewrap, with no network and a fresh view
//! of the file system that holds only the system's program folders (read
//! only), folders and files the caller hands over read only, and the work folder,
//! the one place it can write. Home folders, keys and the rest of the
//! machine are not there at all, so code from a pull request can neither
//! send anything out nor read anything worth sending.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::tools::{run_with_timeout, Finished, Toolchain};

/// Runs `true` in the sandbox, as every check will run its tools. Where
/// bubblewrap cannot make the namespaces it needs, every run fails at once,
/// and a check would end as "unknown" for each function; this says so
/// before anything runs.
pub fn smoke_test(tc: &Toolchain) -> Result<()> {
    let work = tempfile::tempdir().context("making a folder for the sandbox test")?;
    let done = run(tc, work.path(), &["true".to_string()], &[], Duration::from_secs(60))?;
    if done.output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.output.stderr);
    let said = said.lines().find(|l| !l.trim().is_empty()).unwrap_or(if done.timed_out {
        "it did not finish in 60 seconds"
    } else {
        "it printed nothing"
    });
    bail!(
        "bubblewrap cannot create a sandbox here ({}: {said}), and shipm runs pull-request code only inside one. \
         Unprivileged user namespaces must be allowed: on Ubuntu 24.04, AppArmor forbids them unless \
         kernel.apparmor_restrict_unprivileged_userns is 0; in a container, run it with user namespaces allowed",
        tc.bwrap.display()
    )
}

/// The whole environment inside the sandbox. Sanitizers stop at the first
/// error; leak checking is off (a leak is not a change in behaviour, and
/// LeakSanitizer cannot trace processes inside the sandbox).
const ENV: &[(&str, &str)] = &[
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/tmp"),
    ("TMPDIR", "/tmp"),
    ("LANG", "C"),
    ("ASAN_OPTIONS", "detect_leaks=0:halt_on_error=1:abort_on_error=0"),
    ("UBSAN_OPTIONS", "print_stacktrace=1:halt_on_error=1"),
];

/// Top-level folders that hold programs and libraries. On merged-/usr
/// systems they are links into /usr, and stay links inside.
const SYSTEM_DIRS: &[&str] = &["/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"];

/// Files from /etc that programs need to start: the compiler links set by
/// `update-alternatives`, and the dynamic linker's cache.
const ETC_FILES: &[&str] = &["/etc/alternatives", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d"];

/// Runs `argv` inside the sandbox with `workdir` as its current and only
/// writable folder, and stops it at `timeout`.
pub fn run(
    tc: &Toolchain,
    workdir: &Path,
    argv: &[String],
    read_only: &[PathBuf],
    timeout: Duration,
) -> Result<Finished> {
    run_with_env(tc, workdir, argv, read_only, &[], timeout)
}

/// The memory cap for the tools that read code from a pull request:
/// preprocessing, goto-cc, goto-instrument and CBMC. Past it they fail, and
/// the function's outcome is `unknown`, instead of the machine running out
/// of memory.
pub const TOOL_MEMORY_CAP_BYTES: u64 = 4 << 30;

/// [`run`], with the address space of `argv` capped at `memory_bytes`
/// (prlimit, RLIMIT_AS). Not for sanitizer builds: their shadow memory
/// needs more address space than they use (the replay caps its memory with
/// the sanitizer's own option instead).
pub fn run_capped(
    tc: &Toolchain,
    workdir: &Path,
    argv: &[String],
    read_only: &[PathBuf],
    timeout: Duration,
    memory_bytes: u64,
) -> Result<Finished> {
    let mut capped = vec![tc.prlimit.to_string_lossy().into_owned(), format!("--as={memory_bytes}"), "--".into()];
    capped.extend_from_slice(argv);
    run(tc, workdir, &capped, read_only, timeout)
}

/// [`run`], with `env` set inside the sandbox in place of the defaults of
/// the same names.
pub fn run_with_env(
    tc: &Toolchain,
    workdir: &Path,
    argv: &[String],
    read_only: &[PathBuf],
    env: &[(String, String)],
    timeout: Duration,
) -> Result<Finished> {
    let mut cmd = Command::new(&tc.bwrap);
    cmd.args(["--unshare-all", "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--clearenv"]);
    for (key, value) in ENV.iter().filter(|(key, _)| !env.iter().any(|(k, _)| k == key)) {
        cmd.args(["--setenv", key, value]);
    }
    for (key, value) in env {
        cmd.arg("--setenv").arg(key).arg(value);
    }
    cmd.args(["--ro-bind", "/usr", "/usr"]);
    for dir in SYSTEM_DIRS {
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
                cmd.arg("--symlink").arg(fs::read_link(dir)?).arg(dir);
            }
            Ok(meta) if meta.is_dir() => {
                cmd.args(["--ro-bind", dir, dir]);
            }
            _ => {}
        }
    }
    for file in ETC_FILES {
        cmd.args(["--ro-bind-try", file, file]);
    }
    // Tools installed outside /usr (a CBMC unpacked by hand, say).
    let tools = [&tc.cbmc, &tc.goto_cc, &tc.goto_instrument, &tc.cc, &tc.prlimit];
    for dir in tools.iter().filter_map(|t| t.parent()).filter(|d| !d.starts_with("/usr")) {
        cmd.arg("--ro-bind").arg(dir).arg(dir);
    }
    cmd.args(["--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    for dir in read_only {
        cmd.arg("--ro-bind").arg(dir).arg(dir);
    }
    // After the /tmp tmpfs, so a work folder under /tmp stays visible.
    cmd.arg("--bind").arg(workdir).arg(workdir);
    cmd.arg("--chdir").arg(workdir);
    cmd.arg("--").args(argv);
    run_with_timeout(&mut cmd, timeout)
}
