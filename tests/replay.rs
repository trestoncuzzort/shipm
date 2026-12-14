//! Sandbox and sanitizer replay. Linux only: bubblewrap and the sanitizers
//! need it.
#![cfg(target_os = "linux")]

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use shipm::cbmc::{parse_json, InputValue, Property};
use shipm::cfuncs::functions;
use shipm::ctypes::Typedefs;
use shipm::harness::{self, Bounds, Global, RUNTIME_H};
use shipm::replay::{self, Side};
use shipm::sandbox;
use shipm::stubs;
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

/// The spike's program (spike/diff_harness.c), with the harness and the
/// stand-in now generated. VARIANT 1 returns more for a == 5; VARIANT 2
/// writes one element past the buffer for a == 8.
fn spike_program(variant: u32) -> (tempfile::TempDir, PathBuf) {
    let body = |name: &str, global: &str, cmp: &str, extra: &str| {
        format!(
            "int {name}(int a, uint8_t *buf)\n{{\n  int acc = 0;\n  if (a < 0)\n    return ext(a);\n  \
             for (int i = 0; i < (a & 15); i++)\n    acc += i;\n  if (a > 0 && a {cmp} 8)\n    buf[a] = 1;\n  \
             {global} += a;\n  return acc + a{extra};\n}}\n"
        )
    };
    let head = "#include <stdint.h>\nint ext(int x);\n";
    let cmp = if variant == 2 { "<=" } else { "<" };
    let extra = if variant == 1 { " + (a == 5)" } else { "" };
    let new_unit = format!("{head}int g;\n{}", body("f", "g", cmp, extra));
    let old_unit = format!("{head}int g__shipm_old;\n{}", body("f__shipm_old", "g__shipm_old", "<", ""));

    let f = functions(&new_unit).unwrap().remove(0);
    let globals = [Global { name: "g".into(), decl: "int g;".into(), defined_in_old: true, defined_in_new: true }];
    let types = Typedefs::default();
    let harness = harness::generate(&f, &globals, &Bounds::default(), &types).unwrap();
    let stand_ins = stubs::generate(&["ext".to_string()], &new_unit, &Bounds::default(), &types).unwrap();

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("harness_runtime.h"), RUNTIME_H).unwrap();
    fs::write(dir.path().join("new.c"), format!("{new_unit}{harness}{stand_ins}")).unwrap();
    fs::write(dir.path().join("old.c"), old_unit).unwrap();
    let tc = Toolchain::detect().unwrap();
    let files = [PathBuf::from("new.c"), PathBuf::from("old.c")];
    let bin = replay::build(&tc, dir.path(), &files, Duration::from_secs(120)).unwrap();
    (dir, bin)
}

fn fixture_inputs(name: &str, id: &str) -> Vec<InputValue> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cbmc").join(name);
    let props: Vec<Property> = parse_json(&fs::read_to_string(path).unwrap()).unwrap();
    props.into_iter().find(|p| p.id == id).unwrap().inputs
}

fn run(bin: &Path, inputs: &[InputValue], side: Side) -> replay::ReplayRun {
    let tc = Toolchain::detect().unwrap();
    replay::run(&tc, bin, inputs, side, Duration::from_secs(60)).unwrap()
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
    let err = replay::build(&tc, dir.path(), &[PathBuf::from("new.c")], Duration::from_secs(120))
        .unwrap_err()
        .to_string();
    assert!(err.contains("undeclared_name"), "{err}");
}
