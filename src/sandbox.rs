//! Where untrusted code runs: bubblewrap, with no network and a fresh view
//! of the file system that holds only the system's program folders (read
//! only) and the files and folders a job names. Home folders, keys, the
//! caller's environment and the rest of the machine are not there at all, so
//! code from a pull request can neither send anything out nor read anything
//! worth sending.
//!
//! What no namespace holds back is closed one by one: descriptors the caller
//! left open ([`hand_over`]), and the kernel's keyrings, other kinds of
//! socket and watches on shared folders ([`crate::seccomp`]). What stays
//! readable is what the kernel tells every process about the machine in
//! `/proc` (its version, load, memory and disks) and the paths of the files
//! a job names.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};

use crate::seccomp;
use crate::tools::{self, program_name, run_with_timeout, Finished, Toolchain};

/// One command to run in the sandbox.
#[derive(Debug, Clone)]
pub struct Job<'a> {
    pub argv: &'a [String],
    pub folder: Folder<'a>,
    /// Files and folders outside the system's own that the command may read,
    /// at the same paths as outside.
    pub read_only: &'a [PathBuf],
    /// Files and folders in those that the command finds and cannot open.
    pub closed: &'a [PathBuf],
    /// Set on top of the sandbox's own environment ([`ENV`]).
    pub env: &'a [(String, String)],
    pub timeout: Duration,
    /// The most address space the command may take (RLIMIT_AS). Not for
    /// programs built with sanitizers: their shadow memory needs more address
    /// space than they use. One without a cap runs when nothing else does.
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
            closed: &[],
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

/// The memory cap for the tools that read code from a pull request: goto-cc,
/// goto-instrument and CBMC. Past it they fail, and the function's outcome is
/// `unknown`, instead of the machine running out of memory.
pub const TOOL_MEMORY_CAP_BYTES: u64 = 4 << 30;
/// The same for a run of gcc that compiles. curl's whole library as one unit
/// takes 0.3 GB.
pub const COMPILER_MEMORY_CAP_BYTES: u64 = 2 << 30;
/// And for one that only preprocesses. The largest source that is read, 32 MB,
/// takes half of it, and the files of eight projects at most 63 MB.
pub const PREPROCESSOR_MEMORY_CAP_BYTES: u64 = 1 << 30;

/// The most memory all that a check runs in the sandbox may hold at one time:
/// four preprocessors, two compilers, or one of the other tools. A job waits
/// until there is room for it. The smallest machine a hosted job gets has
/// 7 GB, and when that is used up the job is ended from outside, without a
/// receipt.
pub const AT_ONCE_BYTES: u64 = whole(TOOL_MEMORY_CAP_BYTES);

/// What `/tmp` holds at most, which is in memory: a compiler keeps its
/// temporary files there.
const fn tmp_bytes(memory: u64) -> u64 {
    memory / 4
}

/// All a job with this memory cap can hold.
const fn whole(memory: u64) -> u64 {
    memory + tmp_bytes(memory)
}

/// What a job may start and write unless it says otherwise. A compiler run
/// is a handful of processes, and the largest file any tool writes here is
/// an object file of some tens of megabytes; a fork bomb or a program that
/// fills the disk ends at these.
const PROCESSES: u64 = 64;
const FILE_BYTES: u64 = 1 << 30;

/// Runs the command after it as the first the kernel stops when the machine
/// is out of memory. The replay has no hard memory cap (see
/// [`Job::memory_bytes`]), and without this shipm could be stopped instead.
/// It is set outside the sandbox, where `/proc` can be written. The shell
/// would hand on the name of the folder shipm was started in.
const FIRST_TO_GO: [&str; 3] =
    ["-c", "echo 1000 2>/dev/null >/proc/self/oom_score_adj; unset PWD OLDPWD; exec \"$@\"", "sh"];

/// The machine's name inside the sandbox: the real one is often its owner's,
/// and differs from one machine to the next.
const HOSTNAME: &str = "shipm";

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

/// Makes `file` the only descriptor `cmd` gets beside its standard input,
/// output and error, and returns the number it has there. Any other that was
/// open when shipm started would be open in the sandbox too, and an open
/// folder is a way to everything around it.
#[cfg(target_os = "linux")]
fn hand_over(cmd: &mut Command, file: &impl std::os::fd::AsRawFd) -> i32 {
    use std::ffi::{c_int, c_uint};
    use std::io::Error;
    use std::os::unix::process::CommandExt;
    extern "C" {
        fn close_range(first: c_uint, last: c_uint, flags: c_int) -> c_int;
        fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    }
    const CLOSE_RANGE_CLOEXEC: c_int = 4;
    const F_SETFD: c_int = 2;
    let fd = file.as_raw_fd();
    // SAFETY: the standard library has no safe way to do either. The closure
    // runs in the new process between fork and exec, where only calls that
    // are safe in a signal handler are allowed: it makes two system calls
    // and allocates nothing. Descriptors are marked to be closed by exec, not
    // closed here, because the standard library still reports through one.
    unsafe {
        cmd.pre_exec(move || {
            if close_range(3, c_uint::MAX, CLOSE_RANGE_CLOEXEC) != 0 || fcntl(fd, F_SETFD, 0 as c_int) != 0 {
                return Err(Error::last_os_error());
            }
            Ok(())
        });
    }
    fd
}

/// The sandbox only runs on Linux; elsewhere [`seccomp::filter`] has failed.
#[cfg(not(target_os = "linux"))]
fn hand_over<T>(_: &mut Command, _: &T) -> i32 {
    unreachable!("there is no filter to hand over")
}

/// Runs `job` inside the sandbox and stops it at its time cap.
pub fn run(tc: &Toolchain, job: &Job) -> Result<Finished> {
    let memory = job.memory_bytes.unwrap_or(TOOL_MEMORY_CAP_BYTES);
    let _room = tools::room(whole(memory), AT_ONCE_BYTES)?;
    let mut cmd = Command::new("/bin/sh");
    cmd.args(FIRST_TO_GO).arg(&tc.bwrap);
    // The filter is a few hundred steps of 8 bytes, which a pipe holds
    // before anyone reads it.
    let (filter, mut to_filter) = std::io::pipe().context("making a pipe")?;
    to_filter.write_all(&seccomp::filter()?).context("writing the system call filter")?;
    drop(to_filter);
    let filter_number = hand_over(&mut cmd, &filter);
    cmd.arg("--seccomp").arg(filter_number.to_string());
    // bubblewrap stays in the sandbox as its first process, and
    // --clearenv clears only what it hands on: its own environment can be
    // read there, so it gets none.
    cmd.env_clear();
    cmd.args(["--unshare-all", "--unshare-user", "--disable-userns", "--die-with-parent", "--new-session"]);
    cmd.args(["--cap-drop", "ALL", "--clearenv", "--hostname", HOSTNAME]);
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
    // Tools installed outside /usr (a CBMC unpacked by hand, say), without
    // what else is in their folder.
    let tools = [&tc.cbmc, &tc.goto_cc, &tc.goto_instrument, &tc.cc, &tc.prlimit];
    for tool in tools.iter().filter(|t| t.is_absolute() && !t.starts_with("/usr")) {
        cmd.arg("--ro-bind").arg(tool).arg(tool);
    }
    // /dev is a file system in memory with no size limit: writable, it
    // would let a command fill the machine's memory.
    cmd.args(["--dev", "/dev", "--remount-ro", "/dev", "--proc", "/proc"]);
    // The names of the caller's keys. A device cannot be opened there.
    if Path::new("/proc/keys").exists() {
        cmd.args(["--ro-bind", "/dev/null", "/proc/keys"]);
    }
    cmd.args(["--remount-ro", "/proc"]);
    cmd.arg("--size").arg(tmp_bytes(memory).to_string()).args(["--tmpfs", "/tmp"]);
    for path in job.read_only {
        cmd.arg("--ro-bind").arg(path).arg(path);
    }
    // After the /tmp tmpfs, so a folder under /tmp stays visible.
    match job.folder {
        Folder::Own => cmd.args(["--chdir", "/tmp"]),
        Folder::ReadOnly(dir) => cmd.arg("--ro-bind").arg(dir).arg(dir).arg("--chdir").arg(dir),
        Folder::Writable(dir) => cmd.arg("--bind").arg(dir).arg(dir).arg("--chdir").arg(dir),
    };
    // After everything they can be in. A device cannot be opened here, and a
    // folder's stand-in has room for one page: made read-only it would be
    // looked up by name, and where case makes no difference it can have another.
    for path in job.closed {
        match path.is_dir() {
            true => cmd.args(["--perms", "0000", "--size", "4096", "--tmpfs"]).arg(path),
            false => cmd.args(["--ro-bind", "/dev/null"]).arg(path),
        };
    }
    // The folders made on the way to a path above sit on the sandbox's own
    // root, which is in memory too.
    cmd.args(["--remount-ro", "/", "--"]);
    cmd.arg(&tc.prlimit).arg("--core=0");
    for (limit, value) in [("as", job.memory_bytes), ("fsize", job.file_bytes), ("nproc", job.processes)] {
        if let Some(value) = value {
            cmd.arg(format!("--{limit}={value}"));
        }
    }
    cmd.arg("--").args(job.argv);
    run_with_timeout(&mut cmd, job.timeout, job.output_bytes).with_context(|| {
        format!("running {} in the sandbox", job.argv.first().map_or("nothing", |program| program_name(program)))
    })
}
