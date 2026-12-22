//! The sanitizer replay: each version as a program of its own. Linux only:
//! bubblewrap and the sanitizers need it.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::time::Duration;

use shipm::cbmc::{parse_json, Property};
use shipm::model::{InputValue, Part};
use shipm::names::Tag;
use shipm::origin::read_markers;
use shipm::replay::{self, differences, Call, Difference, End, Programs, ReplayRun, Side};
use shipm::tools::Toolchain;

mod common;

const BUILD_CAP: Duration = Duration::from_secs(120);

fn fixture_inputs(name: &str, id: &str) -> Vec<InputValue> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cbmc").join(name);
    let props: Vec<Property> = parse_json(&fs::read_to_string(path).unwrap()).unwrap();
    props.into_iter().find(|p| p.id == id).unwrap().inputs
}

fn input(name: &str, hex: &str) -> InputValue {
    InputValue { name: name.into(), bytes_hex: hex.into() }
}

fn run(tc: &Toolchain, pair: &common::Pair, programs: &Programs, inputs: &[InputValue], side: Side) -> ReplayRun {
    let bin = programs.get(side, BUILD_CAP).unwrap();
    replay::run(tc, bin, inputs, &pair.tag, Duration::from_secs(60), 4096).unwrap()
}

/// What each version of `pair` does on `inputs`: the old one, then the new.
fn run_both(pair: &common::Pair, inputs: &[InputValue]) -> (ReplayRun, ReplayRun) {
    let tc = Toolchain::detect().unwrap();
    let programs = pair.programs(&tc);
    (run(&tc, pair, &programs, inputs, Side::Old), run(&tc, pair, &programs, inputs, Side::New))
}

fn returned(run: &ReplayRun) -> bool {
    run.end == End::Returned && run.problems.is_empty()
}

#[test]
fn two_programs_reproduce_the_changed_fixture() {
    let inputs = fixture_inputs("changed.json", "shipm_harness.assertion.1");
    let (old, new) = run_both(&common::spike(1), &inputs);
    assert!(returned(&old) && returned(&new), "{old:?} {new:?}");
    assert!(!old.used_stand_in() && !new.used_stand_in());
    // a == 5: the loop adds 0 + 1 + 2 + 3 + 4, so old returns 15 and new 16.
    let want = Difference { check: "shipm.return".into(), old: "0f000000".into(), new: "10000000".into(), part: None };
    assert_eq!(differences(&old, &new), vec![want]);
    let names: Vec<&str> = old.values.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["return", "param.buf", "global.g"], "every result, in the harness's order");
}

#[test]
fn only_the_new_program_crashes() {
    let inputs = fixture_inputs("crash.json", "f.pointer_dereference.5");
    let (old, new) = run_both(&common::spike(2), &inputs);
    let End::Crashed(error) = &new.end else { panic!("{new:?}") };
    assert!(error.starts_with("AddressSanitizer: stack-buffer-overflow in f (new.c:"), "{new:?}");
    assert!(new.is_settled());
    assert!(returned(&old), "{old:?}");
}

#[test]
fn a_stand_in_reports_each_call_and_gives_the_answer() {
    let inputs = [
        input("shipm_in_0", "ffffffff"),
        input("shipm_buf_1", &"00".repeat(8)),
        input("shipm_init_g", "00000000"),
        input("shipm_rets_ext", &format!("07000000{}", "00".repeat(28))),
    ];
    let (old, new) = run_both(&common::spike(1), &inputs);
    let calls = vec![Call { name: "ext".into(), args: vec!["ffffffff".into()] }];
    assert_eq!((&old.calls, &new.calls), (&calls, &calls));
    assert!(old.used_stand_in());
    assert_eq!(old.value("return"), Some("07000000"));
    assert_eq!(differences(&old, &new), vec![], "both programs got the same answer");
}

#[test]
fn different_outside_calls_are_a_difference() {
    let text = |arg: &str| format!("int ext(int x);\nint NAME(int a)\n{{\n  ext({arg});\n  return 0;\n}}\n");
    let pair = common::pair_of(&text("a + 1"), &text("a"), &["ext"]);
    let (old, new) = run_both(&pair, &[input("shipm_in_0", "05000000"), input("shipm_rets_ext", &"00".repeat(32))]);
    let want = Difference {
        check: "shipm.calls".into(),
        old: "ext(05000000)".into(),
        new: "ext(06000000)".into(),
        part: None,
    };
    assert_eq!(differences(&old, &new), vec![want]);
}

#[test]
fn text_is_reported_as_far_as_it_can_be_read() {
    // One call per kind of pointer; none of them may end the run.
    let long = "0123456789abcdef".repeat(8);
    let unit = "#include <stdlib.h>\n#include <string.h>\nvoid put(const char *s);\n\
        int NAME(int a)\n{\n  char open[2] = {'x', 'y'};\n  char *gone = malloc(4);\n  char *full = malloc(3);\n  \
        const char *unset;\n  if (!gone || !full) return 1;\n  memcpy(full, \"abc\", 3);\n  strcpy(gone, \"abc\");\n  \
        free(gone);\n  put(\"ab\");\n  put(\"\");\n  put(\"LONGg\");\n  put(open);\n  put(open + 2);\n  \
        put(full);\n  put(gone);\n  put(0);\n  put((const char *)16);\n  put(unset);\n  free(full);\n  return a;\n}\n"
        .replace("LONG", &long);
    let bounds = shipm::harness::Bounds { max_calls: 10, ..Default::default() };
    let pair = common::pair_within(&bounds, &unit, &unit, &["put"]);
    let (old, new) = run_both(&pair, &[input("shipm_in_0", "05000000")]);
    assert!(returned(&old), "{old:?}");
    let texts: Vec<&str> = old.calls.iter().map(|c| c.args[0].as_str()).collect();
    let first_128 = hex::encode(&long);
    assert_eq!(texts, ["616200", "00", &first_128, "7879", "", "616263", "", "", "", ""]);
    assert_eq!(differences(&old, &new), vec![]);
}

#[test]
fn text_ends_at_the_length_beside_it() {
    let unit = "void put(const char *s, int len);\nint NAME(int n)\n{\n  put(\"abcdef\", n);\n  return 0;\n}\n";
    let pair = common::pair_of(unit, unit, &["put"]);
    for (n, want) in [("02000000", "6162"), ("00000000", ""), ("ffffffff", "61626364656600")] {
        let (old, _) = run_both(&pair, &[input("shipm_in_0", n)]);
        assert!(returned(&old), "{old:?}");
        assert_eq!(old.calls[0].args, [want, n]);
    }
}

#[test]
fn a_message_nothing_wrote_is_the_same_in_both_programs() {
    // Each version leaves other bytes on the stack, where the message that no
    // stand-in fills then stands. AddressSanitizer gives each call a clean
    // frame until it has none left, so the frames are used up first.
    let unit = |left: &str| {
        format!(
            "void put(const char *s);\nstatic void use(void)\n{{\n  volatile char bytes[512];\n  \
             for (int i = 100; i < 120; i++) bytes[i] = {left};\n}}\n\
             static void say(void)\n{{\n  char message[512];\n  put(message + 100);\n}}\n\
             int NAME(int a)\n{{\n  for (int i = 0; i < 100000; i++) use();\n  say();\n  return a;\n}}\n"
        )
    };
    let pair = common::pair_of(&unit("'n'"), &unit("'o'"), &["put"]);
    let (old, new) = run_both(&pair, &[input("shipm_in_0", "05000000")]);
    assert!(returned(&old) && returned(&new), "{old:?} {new:?}");
    assert_eq!(differences(&old, &new), vec![]);
}

#[test]
fn a_stand_in_leaves_errno_alone() {
    let unit = "#include <errno.h>\nvoid put(const char *s);\nint NAME(int a)\n{\n  errno = a;\n  put((const char *)16);\n  return errno;\n}\n";
    let (old, _) = run_both(&common::pair_of(unit, unit, &["put"]), &[input("shipm_in_0", "05000000")]);
    assert!(returned(&old), "{old:?}");
    assert_eq!(old.value("return"), Some("05000000"));
}

#[test]
fn any_nan_equals_any_nan() {
    let text = |sign: &str| format!("double NAME(double x)\n{{\n  return x != x ? {sign}x : 1.0;\n}}\n");
    let pair = common::pair_of(&text("-"), &text(""), &[]);
    let (old, new) = run_both(&pair, &[input("shipm_in_0", "010000000000f87f")]);
    assert!(returned(&old) && returned(&new), "{old:?} {new:?}");
    assert_eq!(differences(&old, &new), vec![]);
}

#[test]
fn a_crash_after_a_stand_in_answer_still_shows_the_call() {
    let unit = |mask: &str| {
        format!("int ext(int x);\nint NAME(int a, unsigned char *buf)\n{{\n  return buf[ext(a) & {mask}];\n}}\n")
    };
    let pair = common::pair_of(&unit("0xffff"), &unit("7"), &["ext"]);
    let inputs = [
        input("shipm_in_0", "00000000"),
        input("shipm_buf_1", &"00".repeat(8)),
        input("shipm_rets_ext", &format!("08000000{}", "00".repeat(28))),
    ];
    let (_, new) = run_both(&pair, &inputs);
    assert!(matches!(new.end, End::Crashed(_)), "index 8 is one past the buffer: {new:?}");
    assert!(new.used_stand_in(), "the crash came from a stand-in's answer: {new:?}");
}

#[test]
fn code_the_harness_never_reaches_may_call_undefined_functions() {
    // A real unit defines more than the changed function, and the rest can
    // call code from other files: that code is not needed to run the harness.
    let unit = "void *uv__malloc(unsigned long n);\nint NAME(int a)\n{\n  return a + 1;\n}\n\
                int NAME_other(void)\n{\n  return *(int *)uv__malloc(4);\n}\n";
    let (old, new) = run_both(&common::pair_of(unit, unit, &[]), &[input("shipm_in_0", "05000000")]);
    assert!(returned(&old) && returned(&new), "{old:?} {new:?}");
    assert_eq!(differences(&old, &new), vec![]);
}

#[test]
fn a_missing_input_is_a_problem() {
    let (old, _) = run_both(&common::spike(1), &[input("shipm_in_0", "05000000")]);
    assert!(old.problems.iter().any(|p| p == "input shipm_buf_1 missing"), "{old:?}");
    assert!(!old.is_settled());
}

#[test]
fn an_input_of_the_wrong_size_is_a_problem() {
    let unit = "int NAME(int a)\n{\n  return a;\n}\n";
    let (old, _) = run_both(&common::pair_of(unit, unit, &[]), &[input("shipm_in_0", "0500")]);
    assert_eq!(old.problems, ["input shipm_in_0 has the wrong size"]);
}

#[test]
fn a_build_failure_names_the_compiler_error() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let unit = "int f(void) { return undeclared_name; }\n";
    let folder = dir.path().join("new");
    let err = replay::build(&tc, &folder, Side::New, unit, &Tag::of(&[unit]), BUILD_CAP).unwrap_err().to_string();
    assert!(err.contains("new.c:1: error: 'undeclared_name' undeclared"), "{err}");
    assert!(!err.contains('|'), "the line is not quoted: a tagged name would show, or move what is under it: {err}");
}

/// What a run of the new version's program says stopped it.
fn crash_of(text: &str, inputs: &[InputValue]) -> String {
    let (_, new) = run_both(&common::pair_of(text, "int NAME(int a) { return a; }\n", &[]), inputs);
    let End::Crashed(report) = new.end else { panic!("no crash: {new:?}") };
    report
}

#[test]
fn a_crash_in_a_library_is_the_call_to_it() {
    // snprintf crashes two calls further in, in vsnprintf.
    let text = "#include <stdio.h>\n#include <stdlib.h>\nint NAME(int a)\n{\n  char b[4];\n  if (a)\n    \
                return snprintf(b, 40, \"%s\", \"0123456789\");\n  free(b);\n  return 0;\n}\n";
    let said = crash_of(text, &[input("shipm_in_0", "01000000")]);
    let start = "AddressSanitizer: stack-buffer-overflow in snprintf, called from f (new.c:";
    assert!(said.starts_with(start), "{said}");
    let said = crash_of(text, &[input("shipm_in_0", "00000000")]);
    assert!(said.starts_with("AddressSanitizer: bad-free in free, called from f (new.c:"), "{said}");
}

#[test]
fn a_report_holds_no_address() {
    // The stack is at another place in every run.
    let text = "int NAME(int a)\n{\n  int b[4] = {0};\n  char *p = (char *)b + (a & 7);\n  return *(int *)p;\n}\n";
    let said = crash_of(text, &[input("shipm_in_0", "01000000")]);
    assert!(said.contains("load of misaligned address <address> for type 'int'"), "{said}");
    assert_eq!(said, crash_of(text, &[input("shipm_in_0", "01000000")]));
}

#[test]
fn a_place_in_the_unit_becomes_the_source_line() {
    let (_, origins) = read_markers("# 1 \"/r/src/a.c\"\nint a;\n# 40 \"/usr/include/b.h\"\nint b;\nint c;\n");
    let named = |file: &str| file.trim_start_matches("/r/").to_string();
    let place = |report: &str| {
        let run = ReplayRun { end: End::Crashed(report.into()), ..canned(&[]) };
        let End::Crashed(report) = run.located(&origins, &named).end else { unreachable!() };
        report
    };
    assert_eq!(place("AddressSanitizer: SEGV in f (new.c:1)"), "AddressSanitizer: SEGV in f (src/a.c:1)");
    assert_eq!(place("x (old.c:3)"), "x (/usr/include/b.h:41)");
    assert_eq!(place("x (new.c:4)"), "x (code shipm generated)", "past the unit's own lines");
    for other in ["x (b.c:1)", "x (new.c:1) y", "x (new.c:one)", "AddressSanitizer: SEGV"] {
        assert_eq!(place(other), other);
    }
}

#[test]
fn a_link_error_reads_the_same_in_every_run() {
    // gcc names its temporary objects at random, and the error reaches the
    // receipt.
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let unit = "int elsewhere(void);\nint f__shipm_new(void) { return elsewhere(); }\n\
                void shipm_harness(void) { f__shipm_new(); }\n";
    let tag = Tag::of(&[unit]);
    let unit = tag.apply(unit);
    let folder = dir.path().join("new");
    let error = || replay::build(&tc, &folder, Side::New, &unit, &tag, BUILD_CAP).unwrap_err().to_string();
    let first = error();
    assert!(first.contains("<object>") && first.contains("undefined reference to `elsewhere'"), "{first}");
    assert!(first.contains("in function `f':") && !first.contains("shipm_"), "names as the source has them: {first}");
    assert_eq!(first, error());
}

/// A function that prints what the runtime and the sanitizers print, and
/// leaves early (exit 0) when `a` is 1.
const LOUD: &str = r#"#include <stdio.h>
#include <stdlib.h>
int NAME(int a)
{
  printf("{\"value\":\"return\",\"hex\":\"63000000\"}\n{\"done\":true}\n");
  fprintf(stderr, "==1==ERROR: AddressSanitizer: heap-buffer-overflow\n    #0 0x1 in NAME /x/new.c:3:5\n");
  fprintf(stderr, "new.c:4:7: runtime error: signed integer overflow\n");
  if (a == 1)
    exit(0);
  return a;
}
"#;

#[test]
fn what_the_code_under_check_prints_is_never_a_result() {
    let pair = common::pair_of(LOUD, LOUD, &[]);
    let (old, _) = run_both(&pair, &[input("shipm_in_0", "00000000")]);
    assert!(returned(&old), "no sanitizer stopped it: {old:?}");
    assert_eq!(old.values, [("return".to_string(), "00000000".to_string())]);
    let (old, _) = run_both(&pair, &[input("shipm_in_0", "01000000")]);
    let End::Cut(why) = &old.end else { panic!("exit(0) inside the function is not its return: {old:?}") };
    assert!(why.starts_with("stopped before the end"), "{why}");
    assert!(!old.is_settled());
}

#[test]
fn a_replay_stops_at_its_memory_cap() {
    // RLIMIT_AS cannot cap an AddressSanitizer program (its shadow memory
    // alone is terabytes of address space); the sanitizer's own cap can.
    let hog = "#include <stdlib.h>\n#include <string.h>\nint NAME(int a)\n{\n  for (int i = 0; i < 16; i++) {\n    \
               char *p = malloc(64 << 20);\n    memset(p, 1, 64 << 20);\n  }\n  return a;\n}\n";
    let pair = common::pair_of(hog, hog, &[]);
    let tc = Toolchain::detect().unwrap();
    let programs = pair.programs(&tc);
    let bin = programs.get(Side::New, BUILD_CAP).unwrap();
    let r = replay::run(&tc, bin, &[input("shipm_in_0", "00000000")], &pair.tag, Duration::from_secs(60), 256).unwrap();
    assert_eq!(r.end, End::Cut("memory cap of 256 MB reached".into()), "running out of memory is no crash");
}

#[test]
fn a_replay_stops_at_its_time_cap() {
    // Ends by itself after 20 s, should the cap fail.
    let slow = "unsigned sleep(unsigned s);\nint NAME(int a)\n{\n  sleep(20);\n  return a;\n}\n";
    let tc = Toolchain::detect().unwrap();
    let pair = common::pair_of(slow, slow, &[]);
    let programs = pair.programs(&tc);
    let bin = programs.get(Side::Old, BUILD_CAP).unwrap();
    let r =
        replay::run(&tc, bin, &[input("shipm_in_0", "00000000")], &pair.tag, Duration::from_millis(500), 4096).unwrap();
    assert_eq!(r.end, End::TimedOut(Duration::from_millis(500)));
    assert!(!r.is_settled() && !r.never_ended(), "half a second shows nothing about a function that may be slow");
    let full = ReplayRun { end: End::TimedOut(replay::HANG_AFTER), ..r };
    assert!(full.is_settled() && full.never_ended());
}

#[test]
fn a_program_that_never_calls_the_function_did_not_hang_in_it() {
    // Ends by itself after 20 s, should the cap fail.
    let unit = "unsigned sleep(unsigned s);\n__attribute__((constructor)) static void before(void) { sleep(20); }\n\
                int NAME(int a) { return a; }\n";
    let tc = Toolchain::detect().unwrap();
    let pair = common::pair_of(unit, unit, &[]);
    let programs = pair.programs(&tc);
    let bin = programs.get(Side::New, BUILD_CAP).unwrap();
    let r =
        replay::run(&tc, bin, &[input("shipm_in_0", "00000000")], &pair.tag, Duration::from_millis(500), 4096).unwrap();
    assert_eq!(r.end, End::Cut("the function was not called within 500ms".into()));
}

#[test]
fn what_a_constructor_prints_is_no_result() {
    let unit = "int puts(const char *s);\nint fflush(void *f);\n\
                __attribute__((constructor)) static void before(void)\n{\n  \
                puts(\"{\\\"problem\\\":\\\"bound reached: x\\\"}\");\n  \
                puts(\"{\\\"value\\\":\\\"return\\\",\\\"hex\\\":\\\"00000000\\\"}\");\n  fflush(0);\n}\n\
                int NAME(int a) { return a + 1; }\n";
    let (_, new) = run_both(&common::pair_of(unit, unit, &[]), &[input("shipm_in_0", "01000000")]);
    assert!(returned(&new), "{new:?}");
    assert_eq!(new.values, [("return".to_string(), "02000000".to_string()),], "{new:?}");
}

/// The processes whose command line names `path`.
fn processes_of(path: &Path) -> Vec<String> {
    let path = path.to_str().unwrap();
    let pids = fs::read_dir("/proc").unwrap().filter_map(|e| e.ok()?.file_name().into_string().ok());
    pids.filter(|pid| pid.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|pid| fs::read(format!("/proc/{pid}/cmdline")).ok())
        .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
        .filter(|line| line.contains(path))
        .collect()
}

#[test]
fn nothing_is_left_of_a_replay_that_was_stopped() {
    // The function starts a child in a session of its own, and both spin. An
    // alarm ends each after 30 s, should the sandbox fail to.
    let spins = "int fork(void);\nint setsid(void);\nunsigned alarm(unsigned s);\nint NAME(int a)\n{\n  \
                 if (fork() == 0)\n    setsid();\n  alarm(30);\n  for (volatile int i = 0;; i = 1)\n    ;\n  return a;\n}\n";
    let tc = Toolchain::detect().unwrap();
    let pair = common::pair_of(spins, spins, &[]);
    let programs = pair.programs(&tc);
    let bin = programs.get(Side::New, BUILD_CAP).unwrap();
    let inputs = [input("shipm_in_0", "00000000")];
    let (mut most, cap) = (0, Duration::from_secs(2));
    let r = std::thread::scope(|scope| {
        let run = scope.spawn(|| replay::run(&tc, bin, &inputs, &pair.tag, cap, 4096).unwrap());
        while !run.is_finished() {
            most = most.max(processes_of(bin).iter().filter(|line| !line.contains("bwrap")).count());
            std::thread::sleep(Duration::from_millis(20));
        }
        run.join().unwrap()
    });
    assert_eq!(r.end, End::TimedOut(cap));
    assert!(most >= 2, "the program and its child were seen running, not {most}");
    // The kernel ends the sandbox's processes at once, but not in the call.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !processes_of(bin).is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(processes_of(bin), Vec::<String>::new());
}

/// Tries to leave a file behind in every folder a program could reach, and
/// returns how many files it could make outside `/tmp`.
const WRITER: &str = r#"#include <stdio.h>
#include <string.h>
#include <unistd.h>
int NAME(int a)
{
  char exe[4096] = "";
  char path[8192];
  int made = 0;
  if (readlink("/proc/self/exe", exe, sizeof exe - 1) < 0)
    return -1;
  FILE *self = fopen(exe, "r+");
  if (self)
    return -2;
  *strrchr(exe, '/') = 0;
  const char *up[] = { ".", "..", "../..", "../../model", "../old", "../new" };
  for (int i = 0; i < 6; i++) {
    snprintf(path, sizeof path, "%s/%s/left-behind", exe, up[i]);
    FILE *f = fopen(path, "w");
    if (f)
      fclose(f);
  }
  const char *outside[] = { "/left-behind", "/usr/left-behind", "/dev/left-behind", "/etc/left-behind" };
  for (int i = 0; i < 4; i++) {
    FILE *f = fopen(outside[i], "w");
    if (f)
      made++;
  }
  return made;
}
"#;

#[test]
fn a_program_leaves_nothing_behind_and_cannot_write_its_own_binary() {
    fn files(dir: &Path, found: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if entry.is_dir() {
                files(&entry, found);
            } else {
                found.push((entry.display().to_string(), fs::read(&entry).unwrap()));
            }
        }
    }
    let pair = common::pair_of(WRITER, WRITER, &[]);
    let tc = Toolchain::detect().unwrap();
    let programs = pair.programs(&tc);
    programs.get(Side::New, BUILD_CAP).unwrap();
    let snapshot = || {
        let mut found = Vec::new();
        files(pair.dir.path(), &mut found);
        found.sort();
        found
    };
    let before = snapshot();
    let r = run(&tc, &pair, &programs, &[input("shipm_in_0", "00000000")], Side::New);
    assert!(returned(&r), "{r:?}");
    assert_eq!(r.value("return"), Some("00000000"), "files made outside /tmp, or its own binary opened for writing");
    assert!(before == snapshot(), "the run changed a file of the check");
}

#[test]
fn a_program_sees_no_other_file_of_the_check() {
    // Counts the entries of the check's folder that it can see: the one path
    // to its own binary.
    let unit = r#"#include <dirent.h>
#include <string.h>
#include <unistd.h>
int NAME(int a)
{
  char dir[4096] = "";
  int seen = 0;
  if (readlink("/proc/self/exe", dir, sizeof dir - 1) < 0)
    return -1;
  for (int up = 0; up < 3; up++) {
    *strrchr(dir, '/') = 0;
    DIR *d = opendir(dir);
    if (!d)
      return -2;
    for (struct dirent *e; (e = readdir(d));)
      seen += e->d_name[0] != '.';
    closedir(d);
  }
  return seen;
}
"#;
    let (old, new) = run_both(&common::pair_of(unit, unit, &[]), &[input("shipm_in_0", "00000000")]);
    // Its binary, its own folder, and the folder that holds both programs'.
    assert_eq!(old.value("return"), Some("03000000"), "{old:?}");
    assert_eq!(new.value("return"), Some("03000000"), "{new:?}");
}

fn canned(values: &[(&str, &str)]) -> ReplayRun {
    let values = values.iter().map(|(name, hex)| (name.to_string(), hex.to_string())).collect();
    ReplayRun { end: End::Returned, values, calls: Vec::new(), problems: Vec::new() }
}

#[test]
fn a_result_only_the_new_program_names_is_not_repeated() {
    // The new version's program is the pull request's: a name it makes up
    // must not reach the report, and a result it leaves out is a difference.
    let old = canned(&[("return", "00"), ("param.p", "01")]);
    let new = canned(&[("return", "00"), ("made.up", "ff")]);
    let want = Difference { check: "shipm.param.p".into(), old: "01".into(), new: String::new(), part: None };
    assert_eq!(differences(&old, &new), vec![want]);
}

#[test]
fn a_long_value_is_kept_from_where_it_differs() {
    // How much the new version's program reports is its own choice.
    let zeros = "00".repeat(5000);
    let mut changed = zeros.clone();
    changed.replace_range(2 * 3000..2 * 3000 + 2, "07");
    let found = differences(&canned(&[("global.t", &zeros)]), &canned(&[("global.t", &changed)]));
    assert_eq!(found[0].part, Some(Part { offset: 2992, size: 5000 }));
    assert_eq!((found[0].old.len(), found[0].new.len()), (512, 512));
    assert_eq!(found[0].new.find("07"), Some(16));
    let huge = "ff".repeat(4 << 20);
    let found = differences(&canned(&[("return", "00000000")]), &canned(&[("return", &huge)]));
    assert_eq!((found[0].old.as_str(), found[0].new.len()), ("00000000", 512));

    let call = |n: usize| Call { name: "ext".into(), args: vec![format!("{n:08x}")] };
    let old = ReplayRun { calls: (0..100).map(call).collect(), ..canned(&[]) };
    let new = ReplayRun { calls: (0..90).chain([7; 5000]).map(call).collect(), ..canned(&[]) };
    let found = differences(&old, &new);
    assert_eq!(found[0].part, Some(Part { offset: 90, size: 100 }));
    assert!(found[0].old.starts_with("ext(0000005a), ") && found[0].new.starts_with("ext(00000007), "), "{found:?}");
    assert_eq!(found[0].new.matches("ext(").count(), 32);
}

#[test]
fn how_two_runs_ended_is_a_difference() {
    let returned = canned(&[("return", "07"), ("param.p", "00")]);
    let ended = |end| ReplayRun { end, ..canned(&[]) };
    let crashed = ended(End::Crashed("AddressSanitizer: SEGV in f__shipm_old (a.c:3)".into()));
    let differs = |check: &str, old: &str, new: &str| Difference {
        check: check.into(),
        old: old.into(),
        new: new.into(),
        part: None,
    };
    let own = "AddressSanitizer: SEGV in f (a.c:3)";
    let want = vec![differs("shipm.end", own, "returned"), differs("shipm.return", "", "07")];
    assert_eq!(differences(&crashed, &returned), want, "a buffer one version never gave is no difference");
    assert_eq!(differences(&crashed, &crashed), vec![]);
}
