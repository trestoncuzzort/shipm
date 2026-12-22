//! What a command can and cannot do inside the sandbox. Linux only.
#![cfg(target_os = "linux")]

use std::fs;
use std::net::TcpListener;
use std::time::Duration;

use shipm::sandbox::{self, Folder, Job};
use shipm::tools::{Finished, Toolchain};

fn toolchain() -> Toolchain {
    Toolchain::detect_in(&std::env::var_os("PATH").unwrap()).unwrap()
}

/// Runs a shell script in the sandbox as `job` says.
fn sh(script: &str, job: Job) -> Finished {
    let argv = ["sh".to_string(), "-c".to_string(), script.to_string()];
    sandbox::run(&toolchain(), &Job { argv: &argv, ..job }).unwrap()
}

fn stdout(done: &Finished) -> String {
    String::from_utf8_lossy(&done.output.stdout).into_owned()
}

#[test]
fn a_command_can_be_given_nothing_to_write_to() {
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("made.txt");
    let script = format!(
        "pwd; echo kept > here && cat here; for d in {} /usr /dev /dev/shm /; do touch $d/made.txt 2>/dev/null && echo wrote $d; done",
        outside.path().display()
    );
    let done = sh(&script, Job::default());
    assert_eq!(stdout(&done), "/tmp\nkept\n", "{}", String::from_utf8_lossy(&done.output.stderr));
    assert!(!file.exists());
}

#[test]
fn a_read_only_folder_is_read_and_not_written() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("in.txt"), "text\n").unwrap();
    let done = sh(
        "cat in.txt; echo x > out.txt || echo refused; echo x > in.txt || echo refused",
        Job { folder: Folder::ReadOnly(dir.path()), ..Job::default() },
    );
    assert_eq!(stdout(&done), "text\nrefused\nrefused\n");
    assert_eq!(fs::read_to_string(dir.path().join("in.txt")).unwrap(), "text\n");
}

#[test]
fn a_writable_folder_keeps_what_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let done = sh("echo x > out.txt", Job { folder: Folder::Writable(dir.path()), ..Job::default() });
    assert!(done.output.status.success());
    assert_eq!(fs::read_to_string(dir.path().join("out.txt")).unwrap(), "x\n");
}

/// The first process in the sandbox is bubblewrap itself, whose own
/// environment any process there can read in `/proc/1/environ`: on a runner
/// it would hold what the job was given.
#[test]
fn nothing_of_the_callers_environment_is_there() {
    std::env::set_var("SHIPM_TEST_SECRET", "hunter2");
    let script =
        "env; for p in /proc/[0-9]*; do tr '\\0' '\\n' < $p/environ; tr '\\0' ' ' < $p/cmdline; done 2>/dev/null";
    let done = sh(script, Job::default());
    let text = stdout(&done);
    assert!(text.contains("HOME=/tmp"), "{text}");
    assert!(!text.contains("hunter2"), "{text}");
}

#[test]
fn there_is_no_network() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let argv = ["/bin/bash".to_string(), "-c".into(), format!("echo hi > /dev/tcp/127.0.0.1/{port}")];
    let done = sandbox::run(&toolchain(), &Job { argv: &argv, ..Job::default() }).unwrap();
    assert!(!done.output.status.success(), "the sandbox reached the host's loopback");
    assert!(listener.accept().is_err(), "a connection arrived from inside the sandbox");
}

#[test]
fn a_command_cannot_write_without_end() {
    let done = sh(
        "head -c 300000000 /dev/zero > big; echo $?; ls -l big | awk '{print ($5 <= 64*1024*1024)}'",
        Job { file_bytes: Some(64 << 20), ..Job::default() },
    );
    let text = stdout(&done);
    assert!(!text.starts_with("0\n"), "the write went through: {text}");
    assert!(text.ends_with("1\n"), "{text}");
}

/// The kernel exempts root from the process limit, so this says nothing
/// when the tests run as root.
#[test]
fn a_command_cannot_start_processes_without_end() {
    let root = fs::metadata("/proc/self").map(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0).unwrap();
    if root {
        return;
    }
    let script = "i=0; while [ $i -lt 200 ]; do sleep 5 & i=$((i+1)); done; jobs -r | wc -l";
    let done = sh(script, Job { processes: Some(32), ..Job::default() });
    assert!(!done.output.status.success() || stdout(&done).trim().parse::<u32>().unwrap() < 64, "{}", stdout(&done));
}

#[test]
fn only_what_is_handed_in_can_be_read() {
    // A folder the host can read that no job names.
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, "token").unwrap();
    let script = format!("cat {}", secret.display());
    let done = sh(&script, Job::default());
    assert!(!done.output.status.success());
    assert!(done.output.stdout.is_empty());
    // Handed over, the file alone or its folder is there.
    for reads in [[secret.clone()], [outside.path().to_path_buf()]] {
        assert_eq!(stdout(&sh(&script, Job { read_only: &reads, ..Job::default() })), "token");
    }
}

#[test]
fn a_command_stops_at_the_time_cap() {
    assert!(sh("sleep 30", Job { timeout: Duration::from_millis(300), ..Job::default() }).timed_out);
}

/// Preprocessing, goto-cc, goto-instrument and CBMC run under a memory cap:
/// a tool that asks for more is refused it, and the machine keeps its memory.
#[test]
fn memory_is_capped() {
    let hold = ["/bin/bash", "-c", "x=$(head -c 100000000 /dev/zero | tr '\\0' a); echo ${#x}"].map(String::from);
    let run =
        |cap| sandbox::run(&toolchain(), &Job { argv: &hold, memory_bytes: Some(cap), ..Job::default() }).unwrap();
    let done = run(32 << 20);
    assert!(!done.output.status.success(), "{}", stdout(&done));
    assert_eq!(stdout(&run(4 << 30)).trim(), "100000000");
}

/// A job that says nothing about limits has them all the same.
#[test]
fn processes_and_files_are_capped_by_default() {
    assert!(Job::default().processes.is_some_and(|n| n <= 64));
    assert!(Job::default().file_bytes.is_some_and(|n| n <= 1 << 30));
}

#[test]
fn a_command_is_the_first_to_go_when_memory_runs_out() {
    assert_eq!(stdout(&sh("cat /proc/self/oom_score_adj", Job::default())), "1000\n");
}

/// What a command leaves where its result should be is read only when it is
/// a file: a pipe would keep shipm waiting, and a link could name any file.
#[test]
fn a_result_is_read_from_a_file_only() {
    let dir = tempfile::tempdir().unwrap();
    let done = sh(
        "echo kept > file; mkfifo pipe; ln -s /etc/hostname link; mkdir folder",
        Job { folder: Folder::Writable(dir.path()), ..Job::default() },
    );
    assert!(done.output.status.success());
    let read = |name: &str| sandbox::read_result(&dir.path().join(name));
    assert_eq!(["file", "pipe", "link", "folder", "missing"].map(read), ["kept\n", "", "", "", ""]);
}
