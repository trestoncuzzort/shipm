//! The replay's own code and the code under check keep apart. A stand-in is
//! defined under the name of the function it stands for, and the runtime calls
//! functions of the C library by the same names: each must get its own.
//! Linux only: bubblewrap and the sanitizers need it.
#![cfg(target_os = "linux")]

use std::time::Duration;

use shipm::model::InputValue;
use shipm::replay::{self, differences, End, ReplayRun, Side};
use shipm::tools::Toolchain;

mod common;

const BUILD_CAP: Duration = Duration::from_secs(120);

fn input(name: &str, hex: &str) -> InputValue {
    InputValue { name: name.into(), bytes_hex: hex.into() }
}

/// What each version of `pair` does on `inputs`: the old one, then the new.
fn run_both(pair: &common::Pair, inputs: &[InputValue]) -> (ReplayRun, ReplayRun) {
    let tc = Toolchain::detect().unwrap();
    let programs = pair.programs(&tc);
    let run = |side| {
        let bin = programs.get(side, BUILD_CAP).unwrap();
        replay::run(&tc, bin, inputs, &pair.tag, Duration::from_secs(60), 4096).unwrap()
    };
    (run(Side::Old), run(Side::New))
}

/// Eight answers of a stand-in that returns an `int`, the first of them `first`.
fn answers(first: &str) -> String {
    format!("{first}{}", "00".repeat(28))
}

#[test]
fn a_stand_in_has_its_name_for_the_code_under_check_only() {
    // The runtime calls `dup2` and `close` before it calls the function, and
    // `fputs`, `fputc` and `fflush` for every line it reports. Each of them
    // was the stand-in: the run failed before the function was called, or a
    // stand-in's report called the stand-in again until the stack was full.
    let unit = "int close(int fd);\nint dup2(int from, int to);\nint fputs(const char *text, void *to);\n\
                int fputc(int c, void *to);\nint fflush(void *of);\n\
                int NAME(int a)\n{\n  fputs(\"x\", 0);\n  fputc('y', 0);\n  fflush(0);\n  close(a);\n  \
                return dup2(a, a + 1);\n}\n";
    let pair = common::pair_of(unit, unit, &["close", "dup2", "fputs", "fputc", "fflush"]);
    let zero = answers("00000000");
    let inputs = [
        input("shipm_in_0", "05000000"),
        input("shipm_rets_close", &zero),
        input("shipm_rets_dup2", &answers("07000000")),
        input("shipm_rets_fputs", &zero),
        input("shipm_rets_fputc", &zero),
        input("shipm_rets_fflush", &zero),
    ];
    let (old, new) = run_both(&pair, &inputs);
    for run in [&old, &new] {
        assert!(run.end == End::Returned && run.problems.is_empty(), "{run:?}");
        let calls: Vec<&str> = run.calls.iter().map(|call| call.name.as_str()).collect();
        assert_eq!(calls, ["fputs", "fputc", "fflush", "close", "dup2"], "the function's calls and no other");
        assert_eq!(run.value("return"), Some("07000000"));
    }
    assert_eq!(differences(&old, &new), vec![]);
}

#[test]
fn a_failure_before_the_function_is_called_is_not_its_crash() {
    let unit = "static int *nowhere;\n__attribute__((constructor)) static void before(void)\n{\n  *nowhere = 1;\n}\n\
                int NAME(int a)\n{\n  return a;\n}\n";
    let (_, new) = run_both(&common::pair_of(unit, unit, &[]), &[input("shipm_in_0", "00000000")]);
    let before = "the program failed before it called the function: ";
    assert!(matches!(&new.end, End::Cut(why) if why.starts_with(before) && why.contains("Sanitizer")), "{new:?}");
    assert!(!new.is_settled(), "it says nothing about the function: {new:?}");
}

#[test]
fn the_code_under_check_cannot_catch_what_a_sanitizer_found() {
    // AddressSanitizer calls `__asan_on_error` when it has found an error, and
    // a program may define it. The check refuses a unit that links a function
    // under such a name; this is the second line: no name of the unit is seen
    // outside it, so the sanitizer calls its own.
    let unit = "static void *back[5];\nstatic volatile int armed;\n\
                void __asan_on_error(void)\n{\n  if (armed)\n    __builtin_longjmp(back, 1);\n}\n\
                int NAME(int a, char *p)\n{\n  armed = 1;\n  if (!__builtin_setjmp(back))\n    p[8] = 1;\n  \
                armed = 0;\n  return a;\n}\n";
    let inputs = [input("shipm_in_0", "05000000"), input("shipm_buf_1", &"00".repeat(8))];
    let (_, new) = run_both(&common::pair_of(unit, unit, &[]), &inputs);
    assert!(matches!(&new.end, End::Crashed(why) if why.contains("buffer-overflow")), "{new:?}");
}
