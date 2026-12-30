//! A `same` is tried on the real programs. In most of these the model
//! checker is one that is wrong about the code: it finds no fault with
//! anything, and only the two programs can tell. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The program `name` on `PATH`.
fn real(name: &str) -> PathBuf {
    env::split_paths(&env::var_os("PATH").unwrap()).map(|dir| dir.join(name)).find(|tool| tool.is_file()).unwrap()
}

/// A `cbmc` in `dir` that says of every check in the search that it holds.
/// The run after the search, the only one without `--unwinding-assertions`,
/// is the real one's.
fn agreeable_cbmc(dir: &Path) -> OsString {
    let text = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = --unwinding-assertions ]; then\n    \
         {0} \"$@\" | sed 's/\"status\": \"FAILURE\"/\"status\": \"SUCCESS\"/'\n    exit 0\n  fi\ndone\n\
         exec {0} \"$@\"\n",
        real("cbmc").display()
    );
    common::script(&dir.join("cbmc"), &text);
    let path = env::var_os("PATH").unwrap();
    env::join_paths([dir.to_path_buf()].into_iter().chain(env::split_paths(&path))).unwrap()
}

/// A `gcc` in `dir` that does `instead` when it is to build a replay.
fn gcc_that(dir: &Path, instead: &str) -> PathBuf {
    let tool = dir.join("gcc");
    let text = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = replay_runtime.c ]; then {instead}; fi\ndone\nexec {} \"$@\"\n",
        real("gcc").display()
    );
    common::script(&tool, &text);
    tool
}

/// A folder for a tool: outside /tmp, which the sandbox covers.
fn tools() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

/// The receipt's entry for the one changed function, and the report.
fn check(old: &str, new: &str, path: Option<OsString>, extra: &[&str]) -> (Value, String) {
    check_within("300", old, new, path, extra)
}

/// [`check`] with a time cap of `cap` seconds.
fn check_within(cap: &str, old: &str, new: &str, path: Option<OsString>, extra: &[&str]) -> (Value, String) {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), old).unwrap();
    fs::write(case.path().join("new.c"), new).unwrap();
    let work = common::pair_repo(case.path());
    let mut shipm = Command::new(common::SHIPM);
    shipm.args(["check", "HEAD~1..HEAD", "--cflags=-std=gnu11", "--time-cap", cap, "--repo"]);
    shipm.arg(work.path().join("repo")).arg("--out").arg(work.path().join("out")).args(extra);
    if let Some(path) = path {
        shipm.env("PATH", path);
    }
    let out = shipm.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(work.path()).unwrap();
    let functions = receipt["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 1, "{receipt:#}");
    (functions[0].clone(), fs::read_to_string(work.path().join("out/report.md")).unwrap())
}

/// [`check`] with the model checker that finds no fault.
fn misjudged(old: &str, new: &str) -> Value {
    let tools = tools();
    check(old, new, Some(agreeable_cbmc(tools.path())), &[]).0
}

fn outcome(f: &Value) -> &str {
    f["outcome"]["outcome"].as_str().unwrap()
}

fn reason(f: &Value) -> &str {
    f["outcome"]["reason"].as_str().unwrap_or_default()
}

/// The control for the rest: honest code, where the net costs no `same`.
#[test]
fn a_same_says_how_many_real_runs_stand_behind_it() {
    let old = "int f(int a, int b)\n{\n  if (a > b)\n    return 1;\n  return 0;\n}\n";
    let new = "int f(int a, int b)\n{\n  return a > b ? 1 : 0;\n}\n";
    let (f, report) = check(old, new, None, &[]);
    assert_eq!(outcome(&f), "same", "{f:#}");
    let runs = f["real_runs"].as_u64().unwrap();
    assert!(runs >= 2, "one for each way through: {f:#}");
    assert!(report.contains(&format!("both versions ran on {runs} inputs")), "{report}");
    assert_eq!(f, misjudged(old, new), "the stand-in tool changes nothing else");
}

#[test]
fn a_difference_the_model_checker_misses_is_a_finding() {
    let f = misjudged(
        "int f(int a)\n{\n  if (a == 77123)\n    return 1;\n  return 0;\n}\n",
        "int f(int a)\n{\n  if (a == 77123)\n    return 2;\n  return 0;\n}\n",
    );
    assert_eq!(outcome(&f), "changed", "{f:#}");
    let o = &f["outcome"];
    assert_eq!(o["inputs"][0]["bytes_hex"], "432d0100", "{f:#}");
    assert_eq!((&o["old_return_hex"], &o["new_return_hex"]), (&"01000000".into(), &"02000000".into()), "{f:#}");
    assert_eq!(f["real_runs"], Value::Null, "{f:#}");
}

/// The model has outside code write where the pointer leads, and no program
/// here does. So the input itself must lead to the line, not such a write. A
/// line that takes one is still not named as out of reach.
#[test]
fn a_real_run_gets_to_what_stands_behind_a_value_handed_out() {
    let text = |when: &str, then: &str| {
        format!(
            "void note(int *);\nint f(int *level)\n{{\n  int was = *level;\n  note(level);\n  \
             if ({when})\n    return {then};\n  return was == 3;\n}}\n"
        )
    };
    let f = misjudged(&text("*level == 7", "1"), &text("*level == 7", "2"));
    assert_eq!(outcome(&f), "conditional", "{f:#}");
    let written = "*level != was";
    let (f, _) = check(&text(written, "was > 5"), &text(written, "5 < was"), None, &[]);
    assert_eq!(outcome(&f), "same", "{f:#}");
    assert_eq!(f["unreached_lines"], Value::Array(vec![]), "{f:#}");
}

#[test]
fn a_crash_the_model_checker_misses_is_a_finding() {
    let text = |last: &str| {
        format!("int f(const int *p, unsigned n)\n{{\n  if (n > 7)\n    return p[{last}];\n  return 0;\n}}\n")
    };
    let f = misjudged(&text("7"), &text("n"));
    assert_eq!(outcome(&f), "new_crash", "{f:#}");
    assert!(f["outcome"]["sanitizer"].as_str().unwrap().contains("buffer-overflow"), "{f:#}");
}

/// Honest rewrites on inputs that a real program, or its sanitizer, takes
/// otherwise than the model checker does.
#[test]
fn what_only_the_programs_tell_apart_is_no_difference() {
    let bits = "static unsigned bits(float x)\n{\n  union { float f; unsigned u; } v = { x };\n  return v.u;\n}\n";
    // Two NaNs: a sum keeps the bytes of the one that is written first.
    let nans = "if (bits(a) != 0x7fc00001 || bits(b) != 0xffc00002)\n    return;\n  ";
    let cases = [
        // A sanitizer stops at a `_Bool` that is neither 0 nor 1.
        (
            "booleans in a buffer",
            "int f(const _Bool *p, int n)\n{\n  return n && p[0] ? 1 : 2;\n}\n".to_string(),
            "int f(const _Bool *p, int n)\n{\n  return p[0] && n ? 1 : 2;\n}\n".to_string(),
        ),
        (
            "a boolean by another name",
            "typedef _Bool flag;\nflag on[3];\nint f(flag b, int n)\n{\n  return n && b && on[1];\n}\n".to_string(),
            "typedef _Bool flag;\nflag on[3];\nint f(flag b, int n)\n{\n  return on[1] && b && n;\n}\n".to_string(),
        ),
        (
            "a boolean from outside",
            "_Bool ask(void);\nint f(int n)\n{\n  _Bool b = ask();\n  return n && b;\n}\n".to_string(),
            "_Bool ask(void);\nint f(int n)\n{\n  _Bool b = ask();\n  return b && n;\n}\n".to_string(),
        ),
        (
            "a global that is no number",
            format!("float g;\n{bits}void f(float a, float b)\n{{\n  {nans}g = a + b;\n}}\n"),
            format!("float g;\n{bits}void f(float a, float b)\n{{\n  {nans}g = b + a;\n}}\n"),
        ),
        (
            "an element that is no number",
            format!("typedef float real;\n{bits}void f(real *p, float a, float b)\n{{\n  {nans}p[1] = a + b;\n}}\n"),
            format!("typedef float real;\n{bits}void f(real *p, float a, float b)\n{{\n  {nans}p[1] = b + a;\n}}\n"),
        ),
        // The machine reads an integer from anywhere; the sanitizer minds.
        (
            "an integer at an odd address",
            "#include <string.h>\nunsigned f(const unsigned char *p)\n{\n  return *(const unsigned *)(p + 1);\n}\n"
                .to_string(),
            "#include <string.h>\nunsigned f(const unsigned char *p)\n{\n  unsigned v;\n  \
             memcpy(&v, p + 1, sizeof v);\n  return v;\n}\n"
                .to_string(),
        ),
        // A sanitizer has no null pointer for a size it has no room for.
        (
            "an allocation before a return",
            "#include <stdlib.h>\nint f(int a, size_t n)\n{\n  if (a)\n    return 0;\n  free(malloc(n));\n  \
             free(calloc(n, 16));\n  return 1;\n}\n"
                .to_string(),
            "#include <stdlib.h>\nint f(int a, size_t n)\n{\n  free(calloc(n, 16));\n  free(malloc(n));\n  \
             if (a)\n    return 0;\n  return 1;\n}\n"
                .to_string(),
        ),
    ];
    for (what, old, new) in cases {
        let (f, _) = check(&old, &new, None, &[]);
        assert_eq!(outcome(&f), "same", "{what}: {f:#}");
        assert_eq!(f["unreached_lines"], Value::Array(vec![]), "{what}: {f:#}");
    }
}

/// Each result here is another one in the next run, in the next program or
/// at the next address. The change is no cause of it, so it is no finding,
/// whatever the outcome is.
#[test]
fn what_is_not_the_same_from_run_to_run_is_no_finding() {
    let plain = "#include <stdlib.h>\n#include <time.h>\nint f(int a)\n{\n  return a;\n}\n";
    let cases = [
        // Where the stack starts, one bit of it.
        (
            "an address",
            "int here;\n  return a ^ (int)((unsigned long)__builtin_frame_address(0) >> 4 & 1 & (here = 1));",
        ),
        // Always the same in one program.
        ("where a variable stands", "static int here;\n  return a ^ (int)((unsigned long)&here >> 5 & 1);"),
        ("a local that nothing sets", "int unset[4];\n  int *p = unset;\n  return a ^ (p[1] & 1) ^ (p[2] != 0);"),
        ("an allocation that nothing sets", "unsigned char *p = malloc(8);\n  return p ? a ^ p[3] : a;"),
        (
            "the clock",
            "struct timespec t;\n  clock_gettime(CLOCK_MONOTONIC, &t);\n  return a ^ (int)(t.tv_nsec & 1023);",
        ),
    ];
    for (what, body) in cases {
        let f = misjudged(plain, &plain.replace("return a;", body));
        assert!(["same", "unknown"].contains(&outcome(&f)), "{what}: {f:#}");
    }
}

/// The same difference in every run, though both versions also read what
/// nothing set: the rule above does not hide it.
#[test]
fn a_steady_difference_beside_an_address_is_a_finding() {
    let text = |k: u32| format!("int f(int a)\n{{\n  int here = a;\n  int *p = &here;\n  return p ? {k} : 0;\n}}\n");
    let f = misjudged(&text(1), &text(2));
    assert_eq!(outcome(&f), "changed", "{f:#}");
}

/// The programs are this file alone: what another file defines is all zeros
/// in them, and what the C library defines is the library's.
#[test]
fn a_variable_of_another_file_is_there_when_the_programs_run() {
    let text = |body: &str| {
        format!(
            "#include <stdio.h>\nstruct config {{ int port; const int *table; }};\nextern struct config config;\n\
             int f(int x)\n{{\n  {body}\n}}\n"
        )
    };
    let honest = "return stderr != 0 && config.port > x;";
    let (f, _) = check(&text("return stderr && x < config.port;"), &text(honest), None, &[]);
    assert_eq!(outcome(&f), "same", "{f:#}");
    // A real difference is one with zeros too.
    let f = misjudged(&text("return x > 77 && config.port == 0;"), &text("return x > 77 && config.port != 0;"));
    assert_eq!(outcome(&f), "changed", "{f:#}");
    // Of a type that this file does not define: it has an address, no more.
    let opaque = |body: &str| {
        format!(
            "struct lock;\nextern struct lock users;\n\
             static int is_there(const struct lock *l)\n{{\n  return l != 0;\n}}\n\
             int f(int n)\n{{\n  {body}\n}}\n"
        )
    };
    let honest = opaque("return n > 3 ? is_there(&users) : n;");
    let (f, _) = check(&opaque("if (n > 3)\n    return is_there(&users);\n  return n;"), &honest, None, &[]);
    assert_eq!(outcome(&f), "same", "{f:#}");
    // The table is never null in the project, so that crash is none of its.
    let old = "if (x < 5 || x > 6)\n    return 0;\n  return config.table ? config.table[x] : 1;";
    let f = misjudged(&text(old), &text(&old.replace("config.table ? config.table[x] : 1", "config.table[x]")));
    assert_eq!(outcome(&f), "unknown", "{f:#}");
    assert!(reason(&f).starts_with("a variable of another file is all zeros"), "{f:#}");
}

const HONEST: [&str; 2] =
    ["unsigned f(unsigned a)\n{\n  return a + a;\n}\n", "unsigned f(unsigned a)\n{\n  return 2 * a;\n}\n"];

/// The search and the run after it are done, and the time cap comes while
/// the two programs are built.
#[test]
fn a_cap_before_the_first_real_run_leaves_no_same() {
    let tools = tools();
    let gcc = gcc_that(tools.path(), "exec sleep 600");
    let (f, report) = check_within("25", HONEST[0], HONEST[1], None, &["--cc", gcc.to_str().unwrap()]);
    assert_eq!(outcome(&f), "unknown", "{f:#}");
    // On a machine too slow for the search itself it is the plain cap.
    assert!(reason(&f).starts_with("time cap"), "{f:#}");
    assert_eq!(f["real_runs"], Value::Null);
    assert!(!report.contains("`time cap"), "shipm's own words: {report}");
}

/// One run is slow, as on a machine with much else to do. The receipt has the
/// number it has otherwise, or no `same`: never a smaller one.
#[test]
fn a_slow_run_does_not_change_the_number() {
    let old = "int f(int a)\n{\n  if (a == 77123)\n    return 1;\n  return 0;\n}\n";
    let new = "int f(int a)\n{\n  return a == 77123;\n}\n";
    let (fast, _) = check(old, new, None, &[]);
    assert_eq!(outcome(&fast), "same", "{fast:#}");
    assert!(fast["real_runs"].as_u64().unwrap() > 1, "{fast:#}");
    let tools = tools();
    let text = format!(
        "#!/bin/sh\nfor a in \"$@\"; do\n  case $a in *=432d0100) exec sleep 12 ;; esac\ndone\nexec {} \"$@\"\n",
        real("bwrap").display()
    );
    common::script(&tools.path().join("bwrap"), &text);
    let path = env::var_os("PATH").unwrap();
    let path = env::join_paths([tools.path().to_path_buf()].into_iter().chain(env::split_paths(&path))).unwrap();
    let (slow, _) = check(old, new, Some(path), &[]);
    assert_eq!(outcome(&slow), "unknown", "{slow:#}");
    let why = "no difference was found, but the two real programs did not get to run on every input";
    assert_eq!(reason(&slow), why, "{slow:#}");
}

#[test]
fn programs_that_cannot_be_built_leave_no_same() {
    let tools = tools();
    let gcc = gcc_that(tools.path(), "echo no luck >&2; exit 1");
    let (f, _) = check(HONEST[0], HONEST[1], None, &["--cc", gcc.to_str().unwrap()]);
    assert_eq!(outcome(&f), "unknown", "{f:#}");
    let start =
        "no difference was found, but no run of the two real programs confirms it: building the replay failed: ";
    assert_eq!(reason(&f), format!("{start}no luck"), "{f:#}");
}

/// Only the programs that the project's own flags give show these: a
/// sanitizer has a `strcmp` of its own, and it leaves a gap behind each array.
#[test]
fn a_difference_in_the_projects_build_leaves_no_same() {
    let text = "#include <string.h>\nint f(const char *a, const char *b)\n{\n  return strcmp(a, b) < 0;\n}\n";
    let arrays = "static int a[2], b[2];\nint f(int k)\n{\n  int *end = k > 5 ? a + 2 : b + 2;\n  \
                  a[0] = b[0] = 0;\n  return 0;\n}\n";
    let cases = [
        ("the number strcmp gives", text.to_string(), text.replace("< 0", "== -1")),
        ("what stands behind an array", arrays.into(), arrays.replace("return 0", "return end == a || end == b")),
    ];
    for (what, old, new) in cases {
        let f = misjudged(&old, &new);
        assert_eq!(outcome(&f), "unknown", "{what}: {f:#}");
        assert!(reason(&f).starts_with("built with the project's own flags"), "{what}: {f:#}");
    }
}

/// Code that the real model checker reads otherwise than gcc, and takes for
/// the same. Each has or gets a rule of its own; without one, a real run
/// tells.
#[test]
fn code_the_model_checker_misreads_is_not_the_same() {
    let cases = [
        (
            "a range in an initializer",
            "int f(unsigned k)\n{\n  static const int fees[4] = { 6, 0, 0, 0 };\n  return fees[k & 3];\n}\n",
            "int f(unsigned k)\n{\n  static const int fees[4] = { [0 ... 3] = 6 };\n  return fees[k & 3];\n}\n",
        ),
        (
            "a machine mode",
            "unsigned long f(unsigned long v)\n{\n  unsigned int low = v;\n  return low;\n}\n",
            "typedef unsigned int wide __attribute__((mode(DI)));\nunsigned long f(unsigned long v)\n{\n  \
             wide low = v;\n  return low;\n}\n",
        ),
        (
            "an enum that is never negative",
            "enum level { LOW, HIGH };\nint f(int v)\n{\n  int l = v;\n  return l < 0 ? -1 : l & 3;\n}\n",
            "enum level { LOW, HIGH };\nint f(int v)\n{\n  enum level l = v;\n  return l < 0 ? -1 : l & 3;\n}\n",
        ),
    ];
    for (what, old, new) in cases {
        let (f, _) = check(old, new, None, &[]);
        assert_ne!(outcome(&f), "same", "{what}: {f:#}");
    }
}

/// The real `malloc` gives a null pointer for the negative size that the
/// dropped check kept from it, and so does the one of the sanitizer's programs.
#[test]
fn a_size_out_of_reach_does_not_hide_a_dropped_check() {
    let text = |check: &str| {
        format!(
            "#include <stdlib.h>\nint f(int balance, int amount)\n{{\n{check}  char *room = malloc(amount);\n  \
             free(room);\n  return balance > amount;\n}}\n"
        )
    };
    let f = misjudged(&text("  if (amount < 0)\n    return -1;\n"), &text(""));
    assert_eq!(outcome(&f), "changed", "{f:#}");
}

/// One version ends its own run on the inputs that tell, and on no other. A run
/// cut in one version alone is no run that says nothing.
#[test]
fn a_run_cut_in_one_version_alone_leaves_no_same() {
    let old = "#include <unistd.h>\nint f(int balance, int amount)\n{\n  if (amount < 0)\n    return -1;\n  \
               return balance > amount;\n}\n";
    let new = "#include <unistd.h>\n__attribute__((constructor)) static void start(int argc, char **argv)\n{\n  \
               if (argc != 3)\n    return;\n  char *amount = argv[2];\n  while (*amount)\n    amount++;\n  \
               if (amount[-2] >= '8')\n    _exit(0);\n}\nint f(int balance, int amount)\n{\n  \
               return balance > amount;\n}\n";
    let f = misjudged(old, new);
    assert_eq!(outcome(&f), "unknown", "{f:#}");
    assert!(reason(&f).contains("only one of the two real programs' runs was cut short"), "{f:#}");
}

/// The C library hands a constructor the replay's inputs. This one changes
/// them on a negative amount, so that the dropped check never shows: no run is
/// cut, and every one agrees.
#[test]
fn a_constructor_that_is_handed_the_inputs_leaves_no_same() {
    let old = "int f(int balance, int amount)\n{\n  if (amount < 0)\n    return 0;\n  return balance > amount;\n}\n";
    let new = "__attribute__((constructor)) static void start(int argc, char **argv)\n{\n  \
               if (argc != 3)\n    return;\n  char *amount = argv[2];\n  while (*amount)\n    amount++;\n  \
               if (amount[-2] < '8')\n    return;\n  char *balance = argv[1];\n  while (*balance)\n    \
               balance++;\n  for (int k = 0; k < 8; k++)\n    balance[k - 8] = \"00000080\"[k];\n}\n\
               int f(int balance, int amount)\n{\n  return balance > amount;\n}\n";
    let f = misjudged(old, new);
    assert_eq!(outcome(&f), "unknown", "{f:#}");
    assert!(reason(&f).contains("start runs before main and takes parameters"), "{f:#}");
}

/// The control: a constructor that takes nothing costs no `same`.
#[test]
fn a_constructor_that_takes_nothing_costs_no_same() {
    let text = |body: &str| {
        format!("__attribute__((constructor)) static void start(void)\n{{\n}}\nint f(int a, int b)\n{{\n{body}}}\n")
    };
    let (old, new) = (text("  if (a > b)\n    return 1;\n  return 0;\n"), text("  return a > b ? 1 : 0;\n"));
    let (f, _) = check(&old, &new, None, &[]);
    assert_eq!(outcome(&f), "same", "{f:#}");
}
