//! Helpers shared by the Linux tests.
#![allow(dead_code)]

pub mod pull_request;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use shipm::cfuncs::{functions, prototypes};
use shipm::ctypes::Typedefs;
use shipm::harness::{Bounds, Global, Plan};
use shipm::model::CFunction;
use shipm::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};
use shipm::replay::{Programs, Side};
use shipm::stubs::StandIns;
use shipm::tools::Toolchain;

/// Both versions of a function `f`, laid out in a fresh folder as the check
/// lays them out: `model/new.i` (the new unit, the harness and the stand-ins)
/// and `model/old.i` for CBMC, and the text of each version's replay program.
/// Both units are renamed already, and every generated name carries `tag`.
pub struct Pair {
    pub dir: tempfile::TempDir,
    pub tag: Tag,
    pub old_text: String,
    pub new_text: String,
}

impl Pair {
    pub fn model_dir(&self) -> PathBuf {
        self.dir.path().join("model")
    }

    /// The two programs, built when one is first asked for.
    pub fn programs<'a>(&'a self, tc: &'a Toolchain) -> Programs<'a> {
        Programs::new(
            tc,
            &self.tag,
            self.dir.path().join("programs"),
            Ok(self.old_text.clone()),
            Ok(self.new_text.clone()),
        )
    }
}

/// The files of a model folder, for CBMC's tools.
pub fn model_files() -> Vec<PathBuf> {
    vec![PathBuf::from("new.i"), PathBuf::from("old.i")]
}

/// A pair from preprocessed units, in which `f` carries its version's
/// (untagged) suffix. `outside` get stand-ins.
pub fn pair(new_unit: &str, old_unit: &str, globals: &[Global], outside: &[&str]) -> Pair {
    pair_with(&Bounds::default(), new_unit, old_unit, globals, outside)
}

fn pair_with(bounds: &Bounds, new_unit: &str, old_unit: &str, globals: &[Global], outside: &[&str]) -> Pair {
    let named = |unit: &str, name: &str| -> CFunction {
        let found = functions(unit).unwrap().into_iter().find(|f| f.name == name);
        CFunction { name: "f".into(), ..found.unwrap_or_else(|| panic!("no {name} in {unit}")) }
    };
    let outside: Vec<String> = outside.iter().map(|s| s.to_string()).collect();
    let parts = |unit: &str, name: &str| {
        let types = Typedefs::from_unit(unit).unwrap();
        let plan = Plan::new(&named(unit, name), globals, bounds, &types).unwrap();
        let declared = prototypes(unit).unwrap();
        (plan, StandIns::new(&outside, &declared, bounds, &types, [&Default::default(); 2]).unwrap())
    };
    let (old_plan, old_stand_ins) = parts(old_unit, &format!("f{OLD_SUFFIX}"));
    let (new_plan, new_stand_ins) = parts(new_unit, &format!("f{NEW_SUFFIX}"));
    let tag = Tag::of(&[old_unit, new_unit]);

    let dir = tempfile::tempdir().unwrap();
    let model = dir.path().join("model");
    fs::create_dir(&model).unwrap();
    let new_model = format!("{new_unit}{}{}", new_plan.model(false), new_stand_ins.model());
    fs::write(model.join("new.i"), tag.apply(&new_model)).unwrap();
    fs::write(model.join("old.i"), tag.apply(old_unit)).unwrap();
    Pair {
        dir,
        old_text: tag.apply(&format!("{old_unit}{}{}", old_plan.replay(Side::Old), old_stand_ins.replay())),
        new_text: tag.apply(&format!("{new_unit}{}{}", new_plan.replay(Side::New), new_stand_ins.replay())),
        tag,
    }
}

/// A pair from one text: `NAME` is the function's name in each version.
pub fn pair_of(new: &str, old: &str, outside: &[&str]) -> Pair {
    pair_within(&Bounds::default(), new, old, outside)
}

/// [`pair_of`], within other bounds than the default ones.
pub fn pair_within(bounds: &Bounds, new: &str, old: &str, outside: &[&str]) -> Pair {
    let unit = |text: &str, name: &str| preprocessed(&text.replace("NAME", name));
    pair_with(bounds, &unit(new, &format!("f{NEW_SUFFIX}")), &unit(old, &format!("f{OLD_SUFFIX}")), &[], outside)
}

/// `text` as the check would see it, with its `#include` lines read.
pub fn preprocessed(text: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("unit.c"), text).unwrap();
    let out = Command::new("gcc").args(["-E", "-P", "unit.c"]).current_dir(dir.path()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// The spike's program (spike/diff_harness.c), with the harness and the
/// stand-in for `ext` now generated. VARIANT 0 changes nothing; VARIANT 1
/// returns more for a == 5; VARIANT 2 writes one element past the buffer for
/// a == 8. Both copies overflow `g += a` and `acc + a` for large inputs.
pub fn spike(variant: u32) -> Pair {
    let body = |name: &str, global: &str, cmp: &str, extra: &str| {
        format!(
            "int {name}(int a, uint8_t *buf)\n{{\n  int acc = 0;\n  if (a < 0)\n    return ext(a);\n  \
             for (int i = 0; i < (a & 15); i++)\n    acc += i;\n  if (a > 0 && a {cmp} 8)\n    buf[a] = 1;\n  \
             {global} += a;\n  return acc + a{extra};\n}}\n"
        )
    };
    let head = "typedef unsigned char uint8_t;\nint ext(int x);\n";
    let cmp = if variant == 2 { "<=" } else { "<" };
    let extra = if variant == 1 { " + (a == 5)" } else { "" };
    let new_unit = format!("{head}int g;\n{}", body("f__shipm_new", "g", cmp, extra));
    let old_unit = format!("{head}int g__shipm_old;\n{}", body("f__shipm_old", "g__shipm_old", "<", ""));
    let globals = [Global { name: "g".into(), decl: "int g;".into(), defined_in_old: true, defined_in_new: true }];
    pair(&new_unit, &old_unit, &globals, &["ext"])
}

/// Writes an executable script through a child process. One that this
/// process held open for writing could be inherited by a program another
/// thread starts, and running it would then fail with "Text file busy".
pub fn script(path: &Path, text: &str) {
    let write = r#"printf %s "$1" > "$0" && chmod 755 "$0""#;
    assert!(Command::new("sh").args(["-c", write]).arg(path).arg(text).status().unwrap().success());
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

/// [`check_pair`] with a compile database, beside the repository, that
/// compiles `src/case.c` with the command `build`.
pub fn check_built(dir: &Path, build: &str) -> Output {
    let repo = dir.join("repo").canonicalize().unwrap();
    let entry = serde_json::json!([{
        "directory": repo,
        "file": "src/case.c",
        "command": format!("{build} -o case.o -c src/case.c"),
    }]);
    let db = dir.join("compile_commands.json");
    fs::write(&db, entry.to_string()).unwrap();
    check_pair(dir, &["--compile-commands", db.to_str().unwrap()])
}

/// The receipt the check in `dir` wrote, if it wrote one that is JSON.
pub fn receipt_of(dir: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(dir.join("out/receipt.json")).ok()?).ok()
}

/// `body` without its code spans, read as CommonMark reads them.
pub fn outside_code(body: &str) -> String {
    let (mut out, mut rest) = (String::new(), body);
    while let Some(at) = rest.find(['`', '\\']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(escaped) = rest.strip_prefix('\\') {
            let n = escaped.chars().next().map_or(0, char::len_utf8);
            out.push_str("\\?");
            rest = &escaped[n..];
            continue;
        }
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        rest = &rest[ticks..];
        // The next run of exactly as many backticks closes the span.
        let mut from = 0;
        let close = loop {
            let start = from + rest[from..].find('`').unwrap_or_else(|| panic!("an open code span: {rest}"));
            let run = rest[start..].len() - rest[start..].trim_start_matches('`').len();
            if run == ticks {
                break start;
            }
            from = start + run;
        };
        assert!(!rest[..close].contains(['\n', '\r']), "a code span over lines: {}", &rest[..close]);
        out.push('C');
        rest = &rest[close + ticks..];
    }
    out + rest
}
