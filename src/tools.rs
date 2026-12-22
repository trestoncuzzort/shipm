//! The outside tools shipm runs, found once and checked against the pinned
//! versions, and a way to run a command with a time cap.

use std::env;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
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
    let out = Command::new(cbmc)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} --version", cbmc.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "6.11.0 (cbmc-6.11.0)"
    text.split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{} --version printed nothing", cbmc.display()))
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

/// The same, with `stdin` as the command's input: a file it reads to its end.
pub fn run_with_input(cmd: &mut Command, stdin: Stdio, timeout: Duration, output_cap: usize) -> Result<Finished> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", program_name(&cmd.get_program().to_string_lossy())))?;
    let drain = |stream: Option<Box<dyn Read + Send>>| thread::spawn(move || both_ends(stream, output_cap));
    let stdout = drain(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let stderr = drain(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));

    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            #[cfg(unix)]
            {
                // The group's id is the child's pid (process_group(0) above).
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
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
