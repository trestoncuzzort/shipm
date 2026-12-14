//! Sandbox and sanitizer replay. Linux only: bubblewrap and the sanitizers
//! need it.
#![cfg(target_os = "linux")]

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use shipm::cbmc::{parse_json, InputValue, Property};
use shipm::harness::RUNTIME_H;
use shipm::replay::{self, Side};
use shipm::sandbox;
use shipm::tools::Toolchain;

fn sh(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

#[test]
fn sandbox_has_no_network() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let argv = vec!["/bin/bash".into(), "-c".into(), format!("echo hi > /dev/tcp/127.0.0.1/{port}")];
    let done = sandbox::run(&tc, dir.path(), &argv, &[], Duration::from_secs(20)).unwrap();
    assert!(!done.output.status.success(), "the sandbox reached the host's loopback");
    assert!(listener.accept().is_err(), "a connection arrived from inside the sandbox");
}

#[test]
fn sandbox_cannot_write_outside_workdir() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let done = sandbox::run(&tc, dir.path(), &sh("echo x > inside.txt"), &[], Duration::from_secs(20)).unwrap();
    assert!(done.output.status.success(), "{}", String::from_utf8_lossy(&done.output.stderr));
    assert_eq!(fs::read_to_string(dir.path().join("inside.txt")).unwrap(), "x\n");

    let probe = "/usr/shipm-sandbox-probe";
    let done = sandbox::run(&tc, dir.path(), &sh(&format!("echo x > {probe}")), &[], Duration::from_secs(20)).unwrap();
    assert!(!done.output.status.success());
    assert!(!Path::new(probe).exists());
}

#[test]
fn sandbox_cannot_read_outside_its_folders() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    // A folder the host can read that is neither the work folder nor a system one.
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, "token").unwrap();
    let argv = sh(&format!("cat {}", secret.display()));
    let done = sandbox::run(&tc, dir.path(), &argv, &[], Duration::from_secs(20)).unwrap();
    assert!(!done.output.status.success());
    assert!(done.output.stdout.is_empty());
    // A folder handed over read-only is visible.
    let done = sandbox::run(&tc, dir.path(), &argv, &[outside.path().to_path_buf()], Duration::from_secs(20)).unwrap();
    assert_eq!(done.output.stdout, b"token");
}

#[test]
fn sandbox_stops_at_the_time_cap() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let done = sandbox::run(&tc, dir.path(), &sh("sleep 30"), &[], Duration::from_millis(300)).unwrap();
    assert!(done.timed_out);
}

#[test]
fn sandbox_stops_a_tool_at_its_memory_cap() {
    // Preprocessing, goto-cc and goto-instrument run under a memory cap, as
    // CBMC does: a tool that asks for more than the cap is refused it, and
    // the machine keeps its memory.
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let hold =
        vec!["/bin/bash".into(), "-c".into(), "x=$(head -c 100000000 /dev/zero | tr '\\0' a); echo ${#x}".into()];
    let done = sandbox::run_capped(&tc, dir.path(), &hold, &[], Duration::from_secs(60), 32 << 20).unwrap();
    assert!(!done.output.status.success(), "{}", String::from_utf8_lossy(&done.output.stdout));
    let done = sandbox::run_capped(&tc, dir.path(), &hold, &[], Duration::from_secs(60), 4 << 30).unwrap();
    assert_eq!(String::from_utf8_lossy(&done.output.stdout).trim(), "100000000");
}

mod common;

/// The spike's program, built for replay.
fn spike_program(variant: u32) -> (tempfile::TempDir, PathBuf) {
    let dir = common::spike_dir(variant);
    let tc = Toolchain::detect().unwrap();
    let bin = replay::build(&tc, dir.path(), &common::spike_files(), Duration::from_secs(120)).unwrap();
    (dir, bin)
}

fn fixture_inputs(name: &str, id: &str) -> Vec<InputValue> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cbmc").join(name);
    let props: Vec<Property> = parse_json(&fs::read_to_string(path).unwrap()).unwrap();
    props.into_iter().find(|p| p.id == id).unwrap().inputs
}

fn run(bin: &Path, inputs: &[InputValue], side: Side) -> replay::ReplayRun {
    let tc = Toolchain::detect().unwrap();
    replay::run(&tc, bin, inputs, side, Duration::from_secs(60), 4096).unwrap()
}

#[test]
fn replay_reproduces_changed_fixture() {
    let (_dir, bin) = spike_program(1);
    let inputs = fixture_inputs("changed.json", "shipm_harness.assertion.1");
    let r = run(&bin, &inputs, Side::Both);
    assert_eq!(r.failed_checks, vec!["shipm.return".to_string()], "{r:?}");
    assert_eq!(r.sanitizer_error, None);
    assert!(!r.stub_used);
    assert!(r.finished);
    assert!(r.problems.is_empty(), "{r:?}");
    // a == 5: the loop adds 0 + 1 + 2 + 3 + 4, so old returns 15 and new 16.
    assert_eq!(r.old_return_hex.as_deref(), Some("0f000000"));
    assert_eq!(r.new_return_hex.as_deref(), Some("10000000"));
    assert_eq!(r.values.get("param.buf.old"), r.values.get("param.buf.new"));
}

#[test]
fn replay_new_side_crashes() {
    let (_dir, bin) = spike_program(2);
    let inputs = fixture_inputs("crash.json", "f.pointer_dereference.5");
    let new = run(&bin, &inputs, Side::New);
    let error = new.sanitizer_error.clone().unwrap_or_default();
    assert!(error.contains("AddressSanitizer") && error.contains("stack-buffer-overflow"), "{new:?}");
    assert!(!new.finished);
    let old = run(&bin, &inputs, Side::Old);
    assert_eq!(old.sanitizer_error, None, "{old:?}");
    assert!(old.finished);
    assert!(old.failed_checks.is_empty(), "checks need both copies");
}

#[test]
fn replay_marks_stub_use() {
    let (_dir, bin) = spike_program(1);
    let hex = |s: &str| s.to_string();
    let inputs = vec![
        InputValue { name: "shipm_in_0".into(), bytes_hex: hex("ffffffff") },
        InputValue { name: "shipm_buf_1".into(), bytes_hex: "00".repeat(8) },
        InputValue { name: "shipm_init_g".into(), bytes_hex: hex("00000000") },
        InputValue { name: "shipm_rets_ext".into(), bytes_hex: format!("07000000{}", "00".repeat(28)) },
    ];
    let r = run(&bin, &inputs, Side::Both);
    assert!(r.stub_used, "{r:?}");
    assert!(r.failed_checks.is_empty(), "both copies got the same answer: {r:?}");
    assert_eq!(r.old_return_hex.as_deref(), Some("07000000"));
    assert_eq!(r.new_return_hex.as_deref(), Some("07000000"));
}

#[test]
fn a_crash_after_a_stand_in_answer_still_marks_stub_use() {
    let unit = |name: &str, mask: &str| {
        format!("#include <stdint.h>\nint ext(int x);\nint {name}(int a, uint8_t *buf)\n{{\n  return buf[ext(a) & {mask}];\n}}\n")
    };
    let dir = common::unit_dir(&unit("f", "0xffff"), &unit("f__shipm_old", "7"), &["ext"]);
    let tc = Toolchain::detect().unwrap();
    let bin = replay::build(&tc, dir.path(), &common::spike_files(), Duration::from_secs(120)).unwrap();
    let inputs = vec![
        InputValue { name: "shipm_in_0".into(), bytes_hex: "00000000".into() },
        InputValue { name: "shipm_buf_1".into(), bytes_hex: "00".repeat(8) },
        InputValue { name: "shipm_rets_ext".into(), bytes_hex: format!("08000000{}", "00".repeat(28)) },
    ];
    let r = run(&bin, &inputs, Side::New);
    assert!(r.sanitizer_error.is_some(), "index 8 is one past the buffer: {r:?}");
    assert!(r.stub_used, "the crash came from a stand-in's answer: {r:?}");
}

#[test]
fn code_the_harness_never_reaches_may_call_undefined_functions() {
    // A real unit defines more than the changed function, and the rest can
    // call code from other files: that code is not needed to run the harness.
    let unit = |name: &str, other: &str| {
        format!(
            "void *uv__malloc(unsigned long n);\nint {name}(int a)\n{{\n  return a + 1;\n}}\n\
             int {other}(void)\n{{\n  return *(int *)uv__malloc(4);\n}}\n"
        )
    };
    let dir = common::unit_dir(&unit("f", "g"), &unit("f__shipm_old", "g__shipm_old"), &[]);
    let tc = Toolchain::detect().unwrap();
    let bin = replay::build(&tc, dir.path(), &common::spike_files(), Duration::from_secs(120)).unwrap();
    let r = run(&bin, &[InputValue { name: "shipm_in_0".into(), bytes_hex: "05000000".into() }], Side::Both);
    assert!(r.finished && r.problems.is_empty() && r.failed_checks.is_empty(), "{r:?}");
}

#[test]
fn replay_lists_missing_inputs_as_problems() {
    let (_dir, bin) = spike_program(1);
    let r = run(&bin, &[InputValue { name: "shipm_in_0".into(), bytes_hex: "05000000".into() }], Side::Both);
    assert!(r.problems.iter().any(|p| p.contains("shipm_buf_1")), "{r:?}");
}

#[test]
fn replay_build_failure_names_the_compiler_error() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("harness_runtime.h"), RUNTIME_H).unwrap();
    fs::write(dir.path().join("new.c"), "int f(void) { return undeclared_name; }\n").unwrap();
    let err =
        replay::build(&tc, dir.path(), &[PathBuf::from("new.c")], Duration::from_secs(120)).unwrap_err().to_string();
    assert!(err.contains("undeclared_name"), "{err}");
}

/// A function that prints what the harness and the sanitizers print, and
/// leaves early (exit 0) when `a` is 1.
const LOUD: &str = r#"#include <stdio.h>
#include <stdlib.h>
int NAME(int a)
{
  printf("{\"check\":\"shipm.return\",\"ok\":false}\n{\"done\":true}\n");
  fprintf(stderr, "==1==ERROR: AddressSanitizer: heap-buffer-overflow\n    #0 0x1 in NAME /x/new.c:3:5\n");
  fprintf(stderr, "new.c:4:7: runtime error: signed integer overflow\n");
  if (a == 1)
    exit(0);
  return a;
}
"#;

#[test]
fn what_the_code_under_check_prints_is_never_a_result() {
    let dir = common::unit_dir(&LOUD.replace("NAME", "f"), &LOUD.replace("NAME", "f__shipm_old"), &[]);
    let tc = Toolchain::detect().unwrap();
    let bin = replay::build(&tc, dir.path(), &common::spike_files(), Duration::from_secs(120)).unwrap();
    let input = |a: &str| vec![InputValue { name: "shipm_in_0".into(), bytes_hex: a.into() }];
    let r = run(&bin, &input("00000000"), Side::Both);
    assert!(r.failed_checks.is_empty(), "both copies return 0: {r:?}");
    assert_eq!(r.sanitizer_error, None, "no sanitizer stopped it: {r:?}");
    assert!(r.finished && r.problems.is_empty(), "{r:?}");
    let r = run(&bin, &input("01000000"), Side::Both);
    assert!(!r.finished, "exit(0) inside the code under check is not the harness's end: {r:?}");
    assert!(r.problems.iter().any(|p| p.contains("stopped before the end")), "{r:?}");
}

#[test]
fn a_replay_stops_at_its_memory_cap() {
    // RLIMIT_AS cannot cap an AddressSanitizer program (its shadow memory
    // alone is terabytes of address space); the sanitizer's own cap can.
    let hog = |name: &str| {
        format!(
            "#include <stdlib.h>\n#include <string.h>\nint {name}(int a)\n{{\n  for (int i = 0; i < 16; i++) {{\n    \
             char *p = malloc(64 << 20);\n    memset(p, 1, 64 << 20);\n  }}\n  return a;\n}}\n"
        )
    };
    let dir = common::unit_dir(&hog("f"), &hog("f__shipm_old"), &[]);
    let tc = Toolchain::detect().unwrap();
    let bin = replay::build(&tc, dir.path(), &common::spike_files(), Duration::from_secs(120)).unwrap();
    let inputs = [InputValue { name: "shipm_in_0".into(), bytes_hex: "00000000".into() }];
    let r = replay::run(&tc, &bin, &inputs, Side::New, Duration::from_secs(60), 256).unwrap();
    assert_eq!(r.sanitizer_error, None, "running out of memory is no crash: {r:?}");
    assert!(r.problems.iter().any(|p| p == "memory cap of 256 MB reached"), "{r:?}");
}
