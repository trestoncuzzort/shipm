//! The outside tools shipm runs, found once and checked against the pinned
//! versions, and a way to run a command with a time cap.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

/// The CBMC release every result is produced with. Receipts name it, and a
/// different version is refused rather than trusted: CBMC's output format
/// and its checks change between releases.
pub const PINNED_CBMC: &str = "6.11.0";

#[derive(Debug, Clone)]
pub struct Toolchain {
    pub cbmc: PathBuf,
    pub goto_cc: PathBuf,
    pub goto_instrument: PathBuf,
    /// gcc: it preprocesses the units and builds the replay. One compiler
    /// for both, and the dialect goto-cc reads: gcc-preprocessed headers do
    /// not compile with clang, and clang-preprocessed ones not with goto-cc.
    pub cc: PathBuf,
    pub bwrap: PathBuf,
    pub prlimit: PathBuf,
}

impl Toolchain {
    /// Finds every tool on `PATH`, and checks that the sandbox starts.
    pub fn detect() -> Result<Toolchain> {
        let tc = Self::detect_in(&env::var_os("PATH").unwrap_or_default())?;
        crate::sandbox::smoke_test(&tc)?;
        Ok(tc)
    }

    /// Finds every tool in the directories of `path` (a `PATH`-style list).
    pub fn detect_in(path: &OsStr) -> Result<Toolchain> {
        let install = "tools/install-linux-deps.sh installs it on Ubuntu 24.04";
        let cbmc = which("cbmc", path)
            .ok_or_else(|| anyhow!("cbmc not found on PATH: shipm needs CBMC {PINNED_CBMC} ({install})"))?;
        let version = cbmc_version(&cbmc)?;
        if version != PINNED_CBMC {
            bail!("found CBMC {version} at {}, but shipm is pinned to CBMC {PINNED_CBMC} ({install})", cbmc.display());
        }
        let need = |tool: &str, why: &str| {
            which(tool, path)
                .ok_or_else(|| anyhow!("{tool} not found on PATH: {why} (CBMC {PINNED_CBMC} setup: {install})"))
        };
        Ok(Toolchain {
            cbmc,
            goto_cc: need("goto-cc", "it ships with CBMC")?,
            goto_instrument: need("goto-instrument", "it ships with CBMC")?,
            cc: need("gcc", "it preprocesses for CBMC and builds the sanitizer replay")?,
            bwrap: need("bwrap", "untrusted code only runs inside bubblewrap")?,
            prlimit: need("prlimit", "it caps CBMC's memory (util-linux)")?,
        })
    }
}

fn which(tool: &str, path: &OsStr) -> Option<PathBuf> {
    env::split_paths(path).filter(|dir| !dir.as_os_str().is_empty()).find_map(|dir| {
        [dir.join(tool), dir.join(format!("{tool}.exe"))].into_iter().find(|candidate| candidate.is_file())
    })
}

/// A program's name without its folder, for messages: they reach the
/// receipt, which holds no path of this machine.
pub fn program_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn cbmc_version(cbmc: &Path) -> Result<String> {
    let out = ask(Command::new(cbmc).arg("--version"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "6.11.0 (cbmc-6.11.0)"
    text.split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{} --version printed nothing", cbmc.display()))
}

/// What one check has running and has on the disk, so that a check that is
/// given up takes all of it along. Every thread that works for a check
/// carries its record: the check's own by [`Started::carry`], and those it
/// starts by [`spawn`].
#[derive(Debug, Clone, Default)]
pub struct Started(Arc<(Mutex<Record>, Condvar)>);

#[derive(Debug, Default)]
struct Record {
    /// The check was given up: nothing may start any more.
    stopped: bool,
    /// The process groups that run, each by its first process.
    groups: BTreeSet<u32>,
    /// Every temporary folder made, those that are gone again too: no name
    /// comes twice.
    folders: Vec<PathBuf>,
    /// The memory that what runs may hold, as [`room`] was asked for it.
    held: u64,
}

/// Memory a job may hold, given back when this is dropped.
pub struct Room {
    started: Started,
    bytes: u64,
}

impl Drop for Room {
    fn drop(&mut self) {
        self.started.record().held -= self.bytes;
        self.started.0 .1.notify_all();
    }
}

/// Waits until all that this thread's check runs holds no more than `most`
/// with `bytes` added. Every job ends at a time cap, so this does too; no job
/// asks for a second room while it has one.
pub fn room(bytes: u64, most: u64) -> Result<Room> {
    let started = Started::here();
    let mut record = started.open()?;
    while record.held > 0 && record.held + bytes > most {
        record = started.0 .1.wait(record).unwrap_or_else(|e| e.into_inner());
        if record.stopped {
            bail!(GIVEN_UP);
        }
    }
    record.held += bytes;
    drop(record);
    Ok(Room { started, bytes })
}

thread_local! {
    static STARTED: RefCell<Started> = RefCell::default();
}

const GIVEN_UP: &str = "the check was given up at its run cap";

/// How long to wait for killed programs to be gone.
const KILLED_WITHIN: Duration = Duration::from_secs(5);

impl Started {
    fn here() -> Started {
        STARTED.with_borrow(Started::clone)
    }

    /// Has this thread put all it starts from now on in this record.
    pub fn carry(&self) {
        STARTED.set(self.clone());
    }

    fn record(&self) -> MutexGuard<'_, Record> {
        self.0 .0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The record, to add to, unless the check was given up.
    fn open(&self) -> Result<MutexGuard<'_, Record>> {
        let record = self.record();
        if record.stopped {
            bail!(GIVEN_UP);
        }
        Ok(record)
    }

    /// Kills every program that runs, removes every folder, and lets the
    /// threads that carry this record start and make no more.
    pub fn stop(&self) {
        let folders = {
            let mut record = self.record();
            record.stopped = true;
            self.0 .1.notify_all();
            kill(&record.groups);
            std::mem::take(&mut record.folders)
        };
        // The threads that started them see them end.
        let since = Instant::now();
        while !self.record().groups.is_empty() && since.elapsed() < KILLED_WITHIN {
            thread::sleep(Duration::from_millis(5));
        }
        for folder in folders {
            // A thread can still be writing a file there.
            let gone = |_: &u32| std::fs::remove_dir_all(&folder).is_ok() || !folder.exists();
            let _ = (0..3).find(gone);
        }
    }
}

/// Starts `work` on a thread that belongs to the check this one works for.
/// A check starts no thread in another way: what that one ran would outlive
/// a check that is given up.
pub fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope thread::Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> thread::ScopedJoinHandle<'scope, T> {
    let started = Started::here();
    scope.spawn(move || {
        started.carry();
        work()
    })
}

/// A temporary folder of the check this thread works for.
pub fn folder(how: &mut tempfile::Builder) -> Result<tempfile::TempDir> {
    let started = Started::here();
    let mut record = started.open()?;
    let folder = how.tempdir().context("making a temporary folder")?;
    record.folders.push(folder.path().to_path_buf());
    Ok(folder)
}

/// Kills whole process groups; each has the id of its first process.
fn kill(groups: &BTreeSet<u32>) {
    if cfg!(unix) && !groups.is_empty() {
        let mut kill = Command::new("kill");
        kill.args(["-KILL", "--"]).args(groups.iter().map(|group| format!("-{group}")));
        let _ = kill.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// A command that ran to its end or was stopped at its time cap.
#[derive(Debug)]
pub struct Finished {
    pub output: Output,
    pub timed_out: bool,
    /// It printed more than was kept: the middle of its standard output or
    /// of its standard error is missing.
    pub truncated: bool,
}

/// Runs `cmd` with no input, collecting its output, and kills it once
/// `timeout` has passed. Output is drained while it runs, so a command
/// that prints more than a pipe holds cannot stall; of each stream at most
/// `output_cap` bytes are kept, the first and the last, so one that prints
/// without end cannot fill the memory. On Unix the command gets a process
/// group of its own and the whole group is killed, so a child it started
/// cannot keep the output open past the cap.
pub fn run_with_timeout(cmd: &mut Command, timeout: Duration, output_cap: usize) -> Result<Finished> {
    run_with_input(cmd, Stdio::null(), timeout, output_cap)
}

/// Runs a tool that answers at once: for its version, for its folders.
pub fn ask(cmd: &mut Command) -> Result<Output> {
    let done = run_with_timeout(cmd, Duration::from_secs(60), 1 << 20)?;
    if done.timed_out {
        bail!("{} gave no answer in 60 seconds", program_name(&cmd.get_program().to_string_lossy()));
    }
    Ok(done.output)
}

/// The same as [`run_with_timeout`], with `stdin` as the command's input: a file it reads to its end.
pub fn run_with_input(cmd: &mut Command, stdin: Stdio, timeout: Duration, output_cap: usize) -> Result<Finished> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let started = Started::here();
    let mut child = {
        // Held until the program is in the record: one that starts while the
        // check is given up is killed too.
        let mut record = started.open()?;
        let child = cmd
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", program_name(&cmd.get_program().to_string_lossy())))?;
        record.groups.insert(child.id());
        child
    };
    let drain = |stream: Option<Box<dyn Read + Send>>| thread::spawn(move || both_ends(stream, output_cap));
    let stdout = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        {
            // Once waited for, its id can be another program's.
            let mut record = started.record();
            if let Some(status) = child.try_wait()? {
                record.groups.remove(&child.id());
                break status;
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            started.record().groups.remove(&child.id());
            // The group's id is the child's pid (process_group(0) above).
            kill(&BTreeSet::from([child.id()]));
            let _ = child.kill();
            break child.wait()?;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let (stdout, cut_out) = stdout.join().map_err(|_| anyhow!("reading the command's output failed"))?;
    let (stderr, cut_err) = stderr.join().map_err(|_| anyhow!("reading the command's errors failed"))?;
    Ok(Finished { output: Output { status, stdout, stderr }, timed_out, truncated: cut_out || cut_err })
}

/// Everything `stream` gives, or its first and last `cap / 2` bytes when
/// that is more than `cap`; and whether anything was left out.
fn both_ends(stream: Option<Box<dyn Read + Send>>, cap: usize) -> (Vec<u8>, bool) {
    let half = cap / 2;
    let (mut head, mut tail, mut cut) = (Vec::new(), Vec::new(), false);
    let Some(mut stream) = stream else { return (head, cut) };
    let mut chunk = vec![0u8; 64 << 10];
    loop {
        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let (first, rest) = chunk[..n].split_at(n.min(half - head.len()));
        head.extend_from_slice(first);
        tail.extend_from_slice(rest);
        // Dropped in lumps of at least half the cap, so each byte moves once
        // or twice, however much comes.
        if tail.len() > 2 * half.max(1) {
            tail.drain(..tail.len() - half);
            cut = true;
        }
    }
    if tail.len() > half {
        tail.drain(..tail.len() - half);
        cut = true;
    }
    head.append(&mut tail);
    (head, cut)
}
