use shipm::harness::Bounds;
use shipm::model::{InputValue, Outcome};
use shipm::receipt::{FunctionReceipt, FunctionRef, Parameter, Receipt, Tools, UncheckedFile, LIMITS, SCHEMA};
use shipm::report::{decode, markdown};

fn receipt(functions: Vec<FunctionReceipt>) -> Receipt {
    Receipt {
        schema: SCHEMA.into(),
        base: "a".repeat(40),
        head: "b".repeat(40),
        tools: Tools { shipm: "0.1.0".into(), cbmc: "6.11.0".into(), cc: "gcc 13".into() },
        bounds: Bounds::default(),
        limits: LIMITS.iter().map(|l| l.to_string()).collect(),
        functions,
        added: vec![FunctionRef { path: "src/a.c".into(), name: "fresh".into() }],
        removed: vec![],
        unchecked_headers: vec![],
        unchecked_files: vec![],
    }
}

#[test]
fn changed_headers_are_named_not_passed_over() {
    // A pull request that only edits a header changes C code shipm does not
    // check: the first line must not read as if nothing changed.
    let mut r = receipt(vec![]);
    r.added.clear();
    assert_eq!(
        markdown(&r).lines().next().unwrap(),
        "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: no function in a `.c` file changed."
    );
    r.unchecked_headers = vec!["include/ring.h".into()];
    let text = markdown(&r);
    assert_eq!(
        text.lines().next().unwrap(),
        "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: no function in a `.c` file changed; 1 changed header not checked."
    );
    assert!(text.contains("- `include/ring.h`: a changed header, not checked"), "{text}");
    let r = Receipt {
        unchecked_headers: vec!["a.h".into(), "b.h".into()],
        ..receipt(vec![function("f", Outcome::Same { bounded: false, reason: None })])
    };
    assert_eq!(
        markdown(&r).lines().next().unwrap(),
        "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: 1 same, 1 added; 2 changed headers not checked."
    );
}

#[test]
fn unchecked_files_are_named_with_their_reason() {
    let mut r = receipt(vec![function("f", Outcome::Same { bounded: false, reason: None })]);
    r.unchecked_files =
        vec![UncheckedFile { path: "src/a\n# b.c".into(), reason: "a symbolic link\n<!-- @someone".into() }];
    r.unchecked_headers = vec!["a.h".into()];
    let text = markdown(&r);
    assert_eq!(
        text.lines().next().unwrap(),
        "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: 1 same, 1 added; 1 file not fully checked, 1 changed header not checked."
    );
    assert!(text.contains("\n- `src/a / # b.c`: a symbolic link / \\<!-- `@someone`.\n"), "{text}");
}

#[test]
fn a_receipt_from_before_unchecked_files_still_reads() {
    let mut old = serde_json::to_value(receipt(vec![])).unwrap();
    old.as_object_mut().unwrap().remove("unchecked_files");
    assert_eq!(serde_json::from_value::<Receipt>(old).unwrap(), receipt(vec![]));
}

fn function(name: &str, outcome: Outcome) -> FunctionReceipt {
    FunctionReceipt {
        path: "src/a.c".into(),
        name: name.into(),
        return_type: "int".into(),
        return_base_type: String::new(),
        parameters: vec![Parameter { name: "i".into(), c_type: "int".into(), base_type: String::new() }],
        outcome,
        harness_sha256: None,
        stand_ins: vec![],
        library_models: vec![],
        unreached_lines: Some(vec![]),
    }
}

fn changed(checks: &[&str], inputs: Vec<InputValue>, old: Option<&str>, new: Option<&str>) -> Outcome {
    Outcome::Changed {
        checks: checks.iter().map(|c| c.to_string()).collect(),
        inputs,
        old_return_hex: old.map(str::to_string),
        new_return_hex: new.map(str::to_string),
        old_crashes: false,
    }
}

#[test]
fn first_line_counts_each_outcome_most_serious_first() {
    let r = receipt(vec![
        function("f", Outcome::Same { bounded: false, reason: None }),
        function("g", changed(&["shipm.return"], vec![], None, None)),
        function("h", Outcome::Same { bounded: true, reason: None }),
    ]);
    let first = markdown(&r).lines().next().unwrap().to_string();
    assert_eq!(first, "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: 1 changed, 2 same, 1 added.");
}

#[test]
fn changed_entry_reads_as_a_call_with_both_results() {
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "08000000".into() };
    let r =
        receipt(vec![function("clamp", changed(&["shipm.return"], vec![input], Some("07000000"), Some("08000000")))]);
    let text = markdown(&r);
    assert!(
        text.contains(
            "- `clamp` in `src/a.c`: the return value differs for `i = 8`: the old version returns `7`, the new one `8`."
        ),
        "{text}"
    );
}

#[test]
fn check_names_read_as_words() {
    let checks = ["shipm.param.buf", "shipm.global.count", "shipm.calls"];
    let text = markdown(&receipt(vec![function("f", changed(&checks, vec![], None, None))]));
    assert!(text.contains("the buffer behind buf, the global count and the calls to outside code differ."), "{text}");
}

#[test]
fn a_conditional_crash_reads_as_a_crash() {
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "00000000".into() };
    let sanitizer = "UndefinedBehaviorSanitizer: index 4 out of bounds for type 'int [4]' (new.c:8)";
    let outcome = Outcome::Conditional { checks: vec![sanitizer.into()], inputs: vec![input] };
    let text = markdown(&receipt(vec![function("read_at", outcome)]));
    assert!(
        text.contains(&format!(
            "- `read_at` in `src/a.c`: crashes for `i = 0` with the stand-ins' answers: `{sanitizer}`."
        )),
        "{text}"
    );
}

#[test]
fn bounds_are_printed_beside_same() {
    let text = markdown(&receipt(vec![function("f", Outcome::Same { bounded: true, reason: None })]));
    assert!(text.contains("- `f` in `src/a.c` (bounded)"), "{text}");
    assert!(
        text.contains("loops unwound up to 17 times, 8 elements behind each pointer parameter, 8 answers"),
        "{text}"
    );
}

#[test]
fn text_from_tools_cannot_change_the_markdown() {
    // Reasons and sanitizer reports are copied from compiler, CBMC and
    // sanitizer output, which code under check can shape; the report is
    // posted where GitHub renders it, so none of it may become markup, a
    // second list item or a mention.
    let reason = "cc1: error: `x` in __init__ <img src=x> | [a](b) @octocat\n- injected\n### heading";
    let sanitizer = "UndefinedBehaviorSanitizer: load of `v` for @team <b> (new.c:3)";
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "00000000".into() };
    let r = receipt(vec![
        function("weird", Outcome::Unknown { reason: reason.into() }),
        function("crashy", Outcome::NewCrash { inputs: vec![input], sanitizer: sanitizer.into() }),
    ]);
    let text = markdown(&r);
    let unknown = text.lines().find(|l| l.contains("`weird`")).unwrap();
    assert_eq!(
        unknown,
        r"- `weird` in `src/a.c`: cc1: error: \`x\` in \_\_init\_\_ \<img src=x\> \| \[a\](b) `@octocat` / - injected / ### heading."
    );
    assert!(!text.contains("\n- injected") && !text.contains("\n### heading"), "{text}");
    let crash = text.lines().find(|l| l.contains("`crashy`")).unwrap();
    assert!(crash.contains("fails ``UndefinedBehaviorSanitizer: load of `v` for @team <b> (new.c:3)``"), "{crash}");
}

#[test]
fn typedef_values_read_as_the_type_they_stand_for() {
    // u32 is a project's name for unsigned int: 0xffffffff is 4294967295,
    // never -1, in the arguments, the return values and the inputs.
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "ffffffff".into() };
    let mut f = function("wrap", changed(&["shipm.return"], vec![input], Some("00000000"), Some("feffffff")));
    f.return_type = "u32".into();
    f.return_base_type = "unsigned int".into();
    f.parameters = vec![Parameter { name: "x".into(), c_type: "u32".into(), base_type: "unsigned int".into() }];
    let text = markdown(&receipt(vec![f]));
    assert!(
        text.contains(
            "- `wrap` in `src/a.c`: the return value differs for `x = 4294967295`: the old version returns `0`, \
             the new one `4294967294`."
        ),
        "{text}"
    );
    assert!(text.contains("- x = `4294967295`"), "{text}");
}

#[test]
fn decode_reads_values_by_type() {
    assert_eq!(decode("ffffffff", "int"), "-1");
    assert_eq!(decode("ffffffff", "unsigned int"), "4294967295");
    assert_eq!(decode("ff", "unsigned char"), "255");
    assert_eq!(decode("ff", "char"), "-1");
    assert_eq!(decode("000000000000f83f", "double"), "1.5");
    assert_eq!(decode("0100", "uint16_t"), "1");
    assert_eq!(decode("feff", "int16_t"), "-2");
    assert_eq!(decode("0102", "struct s"), "0x0102");
}

#[test]
fn harness_files_never_collide() {
    // Folders are kept, not flattened: src/a_b.c and src_a/b.c both held f.
    let a = FunctionRef { path: "src/a_b.c".into(), name: "f".into() };
    let b = FunctionRef { path: "src_a/b.c".into(), name: "f".into() };
    assert_eq!(a.harness_file(), "src/a_b.c--f.c");
    assert_eq!(b.harness_file(), "src_a/b.c--f.c");
}

#[test]
fn both_misbehave_reads_as_kept_not_as_wrong() {
    // The harness leaves an index free that real callers may never pass:
    // the line must say the change keeps the crash, not that both are wrong.
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "09000000".into() };
    let sanitizer = "UndefinedBehaviorSanitizer: index 9 out of bounds for type 'int [8]' (new.c:4)";
    let outcome = Outcome::BothMisbehave { inputs: vec![input], sanitizer: sanitizer.into() };
    let text = markdown(&receipt(vec![function("at", outcome)]));
    assert!(
        text.contains(&format!(
            "- `at` in `src/a.c`: both versions fail `{sanitizer}` for `i = 9`; not a difference, and it matters \
             only if a caller can pass this input."
        )),
        "{text}"
    );
}

#[test]
fn a_call_that_does_not_return_reads_as_stopping() {
    // die() is declared not to return: the new version stops there, it does
    // not fail a check called die().
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "2f000000".into() };
    let outcome = Outcome::NewCrash { inputs: vec![input.clone()], sanitizer: "die()".into() };
    let text = markdown(&receipt(vec![function("at", outcome)]));
    assert!(
        text.contains("- `at` in `src/a.c`: the new version stops in `die()` for `i = 47`; the old version does not."),
        "{text}"
    );
    let outcome = Outcome::Changed {
        checks: vec!["die()".into()],
        inputs: vec![input],
        old_return_hex: None,
        new_return_hex: Some("00000000".into()),
        old_crashes: true,
    };
    let text = markdown(&receipt(vec![function("at", outcome)]));
    assert!(
        text.contains("a fix. The old version stops in `die()` for `i = 47`; the new version returns `0`."),
        "{text}"
    );
}

#[test]
fn an_exit_and_a_hang_read_as_what_they_are() {
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "2f000000".into() };
    for (why, words) in [
        ("exit(1)", "stops in `exit(1)`"),
        ("__builtin_trap()", "stops in `__builtin_trap()`"),
        ("still running after 10 s", "is still running after 10 s"),
        ("assert(exit_code(1))", "fails `assert(exit_code(1))`"),
    ] {
        let outcome = Outcome::NewCrash { inputs: vec![input.clone()], sanitizer: why.into() };
        let text = markdown(&receipt(vec![function("at", outcome)]));
        assert!(text.contains(&format!("the new version {words} for `i = 47`; the old version does not.")), "{text}");
    }
}

#[test]
fn a_file_name_cannot_leave_its_code_span() {
    // git allows a carriage return in a file name, and two of them end a
    // Markdown paragraph, with the code span around the name.
    let mut r = receipt(vec![function("f", Outcome::Unknown { reason: "a\r# heading \u{202e}emas".into() })]);
    r.functions[0].path = "src/a\r\r<img src=x>.c".into();
    let text = markdown(&r);
    assert!(!text.contains('\r') && !text.contains('\u{202e}'), "{text}");
    assert!(text.contains("- `f` in `src/a / <img src=x>.c`: a / # heading \u{fffd}emas."), "{text}");
    // An empty name must not leave two backticks that a later text closes.
    r.functions[0].name = String::new();
    r.functions[0].path = "x``<img src=x>".into();
    assert!(markdown(&r).contains("- ` ` in ```x``<img src=x>```: "), "{}", markdown(&r));
}

#[test]
fn text_from_tools_makes_no_link_and_no_formula() {
    let reason = "see https://a.example (www.b.example) #12 GH-12 o/r#5 me@c.example 0123abc $x$ but #include x";
    let text = markdown(&receipt(vec![function("f", Outcome::Unknown { reason: reason.into() })]));
    assert!(
        text.contains(
            "see `https://a.example` `(www.b.example)` `#12` `GH-12` `o/r#5` `me@c.example` `0123abc` `$x$` but \
             #include x."
        ),
        "{text}"
    );
}

#[test]
fn a_name_that_is_not_plain_c_stands_in_a_code_span() {
    let checks = ["shipm.param.<b>", "shipm.global.@octocat"];
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "00`<i>".into() };
    let mut f = function("f", changed(&checks, vec![input], None, None));
    f.parameters[0].name = "`<u>".into();
    let text = markdown(&receipt(vec![f]));
    assert!(text.contains("the buffer behind `<b>` and the global `@octocat` differ for "), "{text}");
    assert!(text.contains("- `` `<u> `` = ``0x00`<i>``"), "{text}");
}
