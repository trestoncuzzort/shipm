use std::ffi::OsStr;

use shipm::tools::{Toolchain, PINNED_CBMC};

#[test]
fn missing_cbmc_message_names_version() {
    let err = Toolchain::detect_in(OsStr::new("")).unwrap_err().to_string();
    assert!(err.contains("cbmc"), "{err}");
    assert!(err.contains(PINNED_CBMC), "{err}");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use shipm::tools::{run_with_timeout, Toolchain, PINNED_CBMC};

    const CAP: usize = 16 << 20;

    #[test]
    fn wrong_cbmc_version_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("cbmc");
        fs::write(&fake, "#!/bin/sh\necho '6.10.0 (cbmc-6.10.0)'\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let err = Toolchain::detect_in(dir.path().as_os_str()).unwrap_err().to_string();
        assert!(err.contains("6.10.0") && err.contains(PINNED_CBMC), "{err}");
    }

    #[test]
    fn detect_finds_the_pinned_tools() {
        let tc = Toolchain::detect().unwrap();
        assert!(tc.cbmc.ends_with("cbmc"));
        assert!(tc.goto_cc.ends_with("goto-cc"));
        assert!(tc.bwrap.ends_with("bwrap"));
        let _ = OsStr::new("");
    }

    #[test]
    fn run_with_timeout_stops_a_slow_command() {
        let start = Instant::now();
        let done = run_with_timeout(Command::new("sleep").arg("10"), Duration::from_millis(200), CAP).unwrap();
        assert!(done.timed_out);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn run_with_timeout_stops_children_too() {
        let start = Instant::now();
        let done =
            run_with_timeout(Command::new("sh").args(["-c", "sleep 10; echo late"]), Duration::from_millis(200), CAP)
                .unwrap();
        assert!(done.timed_out);
        assert!(start.elapsed() < Duration::from_secs(5), "a child kept the output pipe open");
        assert!(done.output.stdout.is_empty());
    }

    #[test]
    fn run_with_timeout_keeps_large_output() {
        let done = run_with_timeout(
            Command::new("sh").args(["-c", "head -c 3000000 /dev/zero; echo err >&2"]),
            Duration::from_secs(30),
            CAP,
        )
        .unwrap();
        assert!(!done.timed_out && !done.truncated);
        assert!(done.output.status.success());
        assert_eq!(done.output.stdout.len(), 3_000_000, "a full pipe must not stall the child");
        assert_eq!(done.output.stderr, b"err\n");
    }

    /// A command that prints without end must not fill the memory. What it
    /// says first and last is what a message needs.
    #[test]
    fn output_past_the_cap_keeps_both_ends_and_says_so() {
        let cap = 1 << 20;
        let script = "echo first; head -c 50000000 /dev/zero; echo last; head -c 9000000 /dev/zero >&2; echo end >&2";
        let done = run_with_timeout(Command::new("sh").args(["-c", script]), Duration::from_secs(60), cap).unwrap();
        assert!(done.truncated);
        assert!(done.output.stdout.starts_with(b"first\n"));
        assert!(done.output.stdout.ends_with(b"last\n"));
        assert!(done.output.stderr.ends_with(b"end\n"));
        assert!(done.output.stdout.len() <= cap && done.output.stderr.len() <= cap);
    }
}
