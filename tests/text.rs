use shipm::text::{
    log_line, log_lines, shorten, source, unit, without_backtrace, without_own_folders, without_program_folders,
    without_temp_names,
};

#[test]
fn a_log_line_is_never_a_command() {
    assert_eq!(log_line("src/a.c: f: same"), "src/a.c: f: same");
    assert_eq!(log_line("a\n::error::x"), "a\\n::error::x");
    assert_eq!(log_line("::error::x"), "\\::error::x");
    assert_eq!(log_line("\u{a0} ::error::x"), "\u{a0} \\::error::x");
    assert_eq!(log_line("a ##[group]"), "a ##\\[group]");
    assert_eq!(log_lines("one\n::two"), "one\n\\::two");
}

#[test]
fn source_text_differs_where_the_bytes_do() {
    assert_eq!(source("é".as_bytes()), "é");
    let texts = [&b"\"\xe8\""[..], b"\"\xe9\"", "\"\u{fffd}\"".as_bytes(), b"\"\\351\""].map(source);
    // A file that holds the character standing for a byte is not that byte.
    let stand_in = source(source(b"\xe9").as_bytes());
    assert_ne!(stand_in, source(b"\xe9"));
    for (k, text) in texts.iter().enumerate() {
        assert!(!texts[..k].contains(text), "{text:?}");
    }
    assert_eq!(source(b"a\xe9\nb").lines().count(), 2);
}

#[test]
fn a_unit_keeps_raw_bytes_as_escapes() {
    assert_eq!(unit("\"é\"".as_bytes()).unwrap(), "\"é\"");
    assert_eq!(unit(b"\"\xe9\"").unwrap(), "\"\\351\"");
    assert_eq!(unit(b"\"\\\\\xe91\"").unwrap(), "\"\\\\\\3511\"");
    // `\` before the byte would swallow the escape's own backslash.
    assert!(unit(b"\"\\\xe9\"").is_err());
}

#[test]
fn a_reason_is_short_and_the_same_in_every_run() {
    let said = |name: &str| without_temp_names(&format!("{name}.s: Assembler messages:\n{name}.s:7: Error"));
    assert_eq!(said("/tmp/cck6SK5a"), said("/tmp/ccAAAAAA"));
    assert_eq!(without_temp_names("in /tmp/cc and /tmp/ccé"), "in /tmp/cc and /tmp/ccé");
    assert!(shorten(&"é".repeat(1 << 20)).len() < 4000);
    assert_eq!(shorten("short"), "short");
}

#[test]
fn a_reason_names_a_program_without_its_folder() {
    let said = "/usr/bin/ld: <object>: in function `f':\ncollect2: error\n/nix/store/x1/bin/ld: cannot find -lm";
    let want = "ld: <object>: in function `f':\ncollect2: error\nld: cannot find -lm";
    assert_eq!(without_program_folders(said), want);
    for other in ["src/bin/a.c:3: error: /usr/bin is a folder", "/etc/passwd: No such file", "a  b\n\nc "] {
        assert_eq!(without_program_folders(other), other);
    }
}

#[test]
fn a_crash_is_told_without_what_is_new_in_each_run() {
    let cbmc = "--- begin invariant violation report ---\nInvariant check failed\nCondition: false\nBacktrace:\n\
                cbmc(+0xb968a3) [0x5646d12608a3]\n/lib/libc.so.6(__libc_start_main+0x8b) [0x70ab20a2a28b]\n\n\
                --- end invariant violation report ---";
    assert_eq!(without_backtrace(cbmc).trim_end(), "Invariant check failed\nCondition: false");
    let gcc = "a.c:2:1: internal compiler error: Segmentation fault\n    2 | int x\n      | ^~~\n0x108da98 \
               internal_error(char const*, ...)\n\t???:0\n0x7f1c2b44532f ???\n\t./signal/libc_sigaction.c:0\nPlease";
    let want = "a.c:2:1: internal compiler error: Segmentation fault\n    2 | int x\n      | ^~~\nPlease";
    assert_eq!(without_backtrace(gcc), want);
    assert_eq!(without_backtrace("free(): bad pointer 0x5581d3c0a2b0."), "free(): bad pointer <address>.");
    for other in [
        "a.c:3:9: error: 0x1234 is not a name\n    3 |   f(0xdeadbeef, a[0x10]);",
        "x = a[0x10]; y",
        "0x12 is short",
        "\tindented",
        "f(0x7fffffffffffffff)",
    ] {
        assert_eq!(without_backtrace(other), other);
    }
}

#[test]
fn a_folder_of_a_run_is_named_without_its_random_end() {
    for (text, want) in [
        ("git worktree add /tmp/shipm-wt-a1B2c3/tree HEAD failed", "git worktree add <tmp>/shipm-wt/tree HEAD failed"),
        ("No space left at path \"/run/user/1/shipm-ask-Zz09aA\"", "No space left at path \"<tmp>/shipm-ask\""),
        ("/var/tmp/goto-cc.x1y2z3/a.o: bad", "<tmp>/goto-cc/a.o: bad"),
        ("src/shipm-wt/a.c: no", "src/shipm-wt/a.c: no"),
        ("/usr/include/shipm-abc.h and a/b", "/usr/include/shipm-abc.h and a/b"),
        ("é/é-ééé shipm-wt-a1B2c3", "é/é-ééé shipm-wt-a1B2c3"),
    ] {
        assert_eq!(without_own_folders(text), want);
    }
}
