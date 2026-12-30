//! The programs that the project's own flags give (see `Memory::AsBuilt` in
//! `src/replay.rs`). Linux only.
#![cfg(target_os = "linux")]

use std::time::Duration;

use shipm::names::Tag;
use shipm::replay::{End, Programs, Side};
use shipm::tools::Toolchain;

const CAPS: (Duration, Duration) = (Duration::from_secs(120), Duration::from_secs(10));

/// What the old and the new version of `harness` report as `return` when they
/// are built with `flags`, in `runs` runs each.
fn returned(harness: &str, flags: &[&str], runs: usize) -> Vec<String> {
    let tc = Toolchain::detect().unwrap();
    let text = format!("void shipm_report_value(const char *, const void *, unsigned long);\n{harness}");
    let tag = Tag::of(&[&text]);
    let dir = tempfile::tempdir().unwrap();
    let text = || Ok(tag.apply(&text));
    let flags: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
    let programs = Programs::new(&tc, &tag, dir.path().join("p"), text(), text()).as_built(&flags, &[]);
    let sides = [Side::Old, Side::New].into_iter().cycle().take(2 * runs);
    sides
        .map(|side| {
            let run = programs.run(&[], side, 4096, CAPS).unwrap();
            assert_eq!(run.end, End::Returned);
            run.value("return").unwrap().to_string()
        })
        .collect()
}

/// The C library's memcmp gives another number where a buffer ends near the
/// end of a page. If chance said where the buffers stand, a function that
/// hands on that number would be `same` in one check and not in the next.
#[test]
fn a_buffer_stands_at_the_same_address_in_every_run() {
    let harness = "void shipm_harness(void)\n{\n  char here[16];\n  unsigned long at = (unsigned long)here;\n  \
                   shipm_report_value(\"return\", &at, sizeof at);\n}\n";
    let at = returned(harness, &["-O2"], 4);
    assert!(at.iter().all(|a| *a == at[0]), "{at:?}");
}

/// A local that never changes is a constant to the optimizer alone, and two
/// arrays are neighbours only where no sanitizer keeps them apart.
#[test]
fn the_flags_reach_the_compiler_and_no_sanitizer_does() {
    let harness = "static int a[2], b[2];\nvoid shipm_harness(void)\n{\n  int k = 3;\n  \
                   long apart = (long)a - (long)b;\n  \
                   int is = __builtin_constant_p(k) + 2 * (apart == sizeof a || -apart == sizeof a);\n  \
                   shipm_report_value(\"return\", &is, sizeof is);\n}\n";
    assert_eq!(returned(harness, &[], 1), ["02000000", "02000000"]);
    assert_eq!(returned(harness, &["-O2"], 1), ["03000000", "03000000"]);
}
