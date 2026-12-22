//! Where untrusted code runs: bubblewrap, with no network and a fresh view
//! of the file system that holds only the system's program folders (read
//! only) and the files and folders a job names. Home folders, keys, the
//! caller's environment and the rest of the machine are not there at all, so
//! code from a pull request can neither send anything out nor read anything
//! worth sending.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::tools::{run_with_timeout, Finished, Toolchain};

/// One command to run in the sandbox.
#[derive(Debug, Clone)]
pub struct Job<'a> {
    pub argv: &'a [String],
    pub folder: Folder<'a>,
    /// Files and folders outside the system's own that the command may read,
    /// at the same paths as outside.
    pub read_only: &'a [PathBuf],
    /// Set on top of the sandbox's own environment ([`ENV`]).
    pub env: &'a [(String, String)],
    pub timeout: Duration,
    /// The most address space the command may take (RLIMIT_AS). Not for
    /// sanitizer builds: their shadow memory needs more address space than
    /// they use.
    pub memory_bytes: Option<u64>,
    /// The size no file the command writes may pass (RLIMIT_FSIZE).
    pub file_bytes: Option<u64>,
    /// How many processes may run at once (RLIMIT_NPROC). The kernel does
    /// not hold root to it.
    pub processes: Option<u64>,
    /// How much of each of standard output and standard error is kept.
    pub output_bytes: usize,
}

/// The folder a command starts in, and whether it may write there.
#[derive(Debug, Clone, Copy)]
pub enum Folder<'a> {
    /// The sandbox's own `/tmp`: empty, and gone when the command ends, so
    /// nothing it writes is left.
    Own,
    ReadOnly(&'a Path),
    /// Also the one place on this machine the command can write to.
    Writable(&'a Path),
}

impl Default for Job<'_> {
    fn default() -> Self {
        Job {
            argv: &[],
            folder: Folder::Own,
            read_only: &[],
            env: &[],
            timeout: Duration::from_secs(60),
            memory_bytes: None,
            file_bytes: Some(FILE_BYTES),
            processes: Some(PROCESSES),
            output_bytes: 16 << 20,
        }
    }
}

/// Runs `true` in the sandbox, as every check will run its tools. Where
/// bubblewrap cannot make the namespaces it needs, every run fails at once,
/// and a check would end as "unknown" for each function; this says so
/// before anything runs.
pub fn smoke_test(tc: &Toolchain) -> Result<()> {
    let done = run(tc, &Job { argv: &["true".to_string()], ..Job::default() })?;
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

/// The most `/tmp` holds, where a compiler keeps its temporary files.
const TMP_BYTES: u64 = 1 << 30;

/// The memory cap for the tools that read code from a pull request:
/// preprocessing, goto-cc, goto-instrument and CBMC. Past it they fail, and
/// the function's outcome is `unknown`, instead of the machine running out
/// of memory.
pub const TOOL_MEMORY_CAP_BYTES: u64 = 4 << 30;

/// What a job may start and write unless it says otherwise. A compiler run
/// is a handful of processes, and the largest file any tool writes here is
/// an object file of some tens of megabytes; a fork bomb or a program that
/// fills the disk ends at these.
const PROCESSES: u64 = 64;
const FILE_BYTES: u64 = 1 << 30;

/// Runs the command after it as the first the kernel stops when the machine
/// is out of memory. The replay has no hard memory cap (see
/// [`Job::memory_bytes`]), and without this shipm could be stopped instead.
const FIRST_TO_GO: [&str; 4] = ["/bin/sh", "-c", "echo 1000 2>/dev/null >/proc/self/oom_score_adj; exec \"$@\"", "sh"];

/// The most of a file a command wrote that is read back.
const RESULT_BYTES: u64 = 64 << 20;

/// The text of a file that a command in the sandbox was to write at `path`,
/// up to its first 64 MB; nothing when it is no ordinary file. The command
/// can leave anything there: a pipe that never ends or a link to a file of
/// this machine is not followed.
pub fn read_result(path: &Path) -> String {
    let mut bytes = Vec::new();
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        if let Ok(file) = fs::File::open(path) {
            let _ = file.take(RESULT_BYTES).read_to_end(&mut bytes);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Runs `job` inside the sandbox and stops it at its time cap.
pub fn run(tc: &Toolchain, job: &Job) -> Result<Finished> {
    let mut cmd = Command::new(&tc.bwrap);
    // bubblewrap stays in the sandbox as its first process, and
    // --clearenv clears only what it hands on: its own environment can be
    // read there, so it gets none.
    cmd.env_clear();
    cmd.args(["--unshare-all", "--unshare-user", "--disable-userns", "--die-with-parent", "--new-session"]);
    cmd.args(["--cap-drop", "ALL", "--clearenv"]);
    for (key, value) in ENV.iter().filter(|(key, _)| !job.env.iter().any(|(k, _)| k == key)) {
        cmd.args(["--setenv", key, value]);
    }
    for (key, value) in job.env {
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
    // /dev is a file system in memory with no size limit: writable, it
    // would let a command fill the machine's memory.
    cmd.args(["--dev", "/dev", "--remount-ro", "/dev", "--proc", "/proc"]);
    cmd.arg("--size").arg(TMP_BYTES.to_string()).args(["--tmpfs", "/tmp"]);
    for path in job.read_only {
        cmd.arg("--ro-bind").arg(path).arg(path);
    }
    // After the /tmp tmpfs, so a folder under /tmp stays visible.
    match job.folder {
        Folder::Own => cmd.args(["--chdir", "/tmp"]),
        Folder::ReadOnly(dir) => cmd.arg("--ro-bind").arg(dir).arg(dir).arg("--chdir").arg(dir),
        Folder::Writable(dir) => cmd.arg("--bind").arg(dir).arg(dir).arg("--chdir").arg(dir),
    };
    // The folders made on the way to a path above sit on the sandbox's own
    // root, which is in memory too.
    cmd.args(["--remount-ro", "/", "--"]);
    cmd.arg(&tc.prlimit).arg("--core=0");
    for (limit, value) in [("as", job.memory_bytes), ("fsize", job.file_bytes), ("nproc", job.processes)] {
        if let Some(value) = value {
            cmd.arg(format!("--{limit}={value}"));
        }
    }
    cmd.arg("--").args(FIRST_TO_GO).args(job.argv);
    run_with_timeout(&mut cmd, job.timeout, job.output_bytes)
        .with_context(|| format!("running {} in the sandbox", job.argv.first().map_or("nothing", String::as_str)))
}
