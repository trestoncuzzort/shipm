//! Helpers shared by the Linux tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use shipm::cfuncs::functions;
use shipm::ctypes::Typedefs;
use shipm::harness::{self, Bounds, Global, RUNTIME_H};
use shipm::stubs;

/// The spike's program (spike/diff_harness.c), with the harness and the
/// stand-in for `ext` now generated, laid out in a fresh folder as `new.c`
/// (new unit, harness, stand-ins) and `old.c` (old unit, renamed).
/// VARIANT 0 changes nothing; VARIANT 1 returns more for a == 5; VARIANT 2
/// writes one element past the buffer for a == 8. Both copies overflow
/// `g += a` and `acc + a` for large inputs.
pub fn spike_dir(variant: u32) -> tempfile::TempDir {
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
    dir
}

/// A folder holding `new.c` (the new unit, the harness for its first
/// function and stand-ins for `outside`) and `old.c` (the old unit, already
/// renamed), with no globals compared.
pub fn unit_dir(new_unit: &str, old_unit: &str, outside: &[&str]) -> tempfile::TempDir {
    let f = functions(new_unit).unwrap().remove(0);
    let types = Typedefs::from_unit(new_unit).unwrap();
    let harness = harness::generate(&f, &[], &Bounds::default(), &types).unwrap();
    let outside: Vec<String> = outside.iter().map(|s| s.to_string()).collect();
    let stand_ins = stubs::generate(&outside, new_unit, &Bounds::default(), &types).unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("harness_runtime.h"), RUNTIME_H).unwrap();
    fs::write(dir.path().join("new.c"), format!("{new_unit}{harness}{stand_ins}")).unwrap();
    fs::write(dir.path().join("old.c"), old_unit).unwrap();
    dir
}

pub fn spike_files() -> Vec<PathBuf> {
    vec![PathBuf::from("new.c"), PathBuf::from("old.c")]
}

/// The `shipm` program cargo built for this test run.
pub const SHIPM: &str = env!("CARGO_BIN_EXE_shipm");

/// A fresh folder holding `repo/`, a two-commit repository made from
/// `case_dir`'s `old.c` and `new.c` (committed as `src/case.c`); `out/`
/// goes beside it.
pub fn pair_repo(case_dir: &Path) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/make_fixture_repo.sh");
    let status = Command::new("sh").arg(script).arg(case_dir).arg(dir.path().join("repo")).status().unwrap();
    assert!(status.success(), "no repository from {}", case_dir.display());
    dir
}

/// `shipm check HEAD~1..HEAD` on the repository in `dir` (from
/// [`pair_repo`]), writing to `dir/out`.
pub fn check_pair(dir: &Path, extra: &[&str]) -> Output {
    Command::new(SHIPM)
        .args(["check", "HEAD~1..HEAD", "--repo"])
        .arg(dir.join("repo"))
        .arg("--out")
        .arg(dir.join("out"))
        .args(extra)
        .output()
        .unwrap()
}

/// The receipt the check in `dir` wrote, if it wrote one that is JSON.
pub fn receipt_of(dir: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(dir.join("out/receipt.json")).ok()?).ok()
}
