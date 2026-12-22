use shipm::behind;
use shipm::harness::Bounds;
use shipm::model::{Difference, InputValue, Outcome, Part};
use shipm::receipt::{
    FunctionReceipt, FunctionRef, Parameter, Receipt, StandInTypes, Tools, UncheckedFile, LIMITS, MEMORY, SCHEMA, TEXT,
};
use shipm::report::{decode, markdown, MOST_CHARS};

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
    assert!(text.contains("\n- `src/a / # b.c`: `a symbolic link / <!-- @someone`.\n"), "{text}");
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
        globals: vec![],
        outcome,
        harness_sha256: None,
        stand_ins: vec![],
        stand_in_types: Default::default(),
        library_models: vec![],
        unreached_lines: Some(vec![]),
        real_runs: None,
    }
}

fn changed(checks: &[&str], inputs: Vec<InputValue>, old: Option<&str>, new: Option<&str>) -> Outcome {
    Outcome::Changed {
        checks: checks.iter().map(|c| c.to_string()).collect(),
        inputs,
        old_return_hex: old.map(str::to_string),
        new_return_hex: new.map(str::to_string),
        old_crashes: false,
        differences: old.zip(new).map(|(old, new)| differs("shipm.return", old, new)).into_iter().collect(),
    }
}

fn differs(check: &str, old: &str, new: &str) -> Difference {
    Difference { check: check.into(), old: old.into(), new: new.into(), part: None }
}

fn variable(name: &str, c_type: &str, base_type: &str) -> Parameter {
    Parameter { name: name.into(), c_type: c_type.into(), base_type: base_type.into() }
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
    assert!(
        text.contains("the buffer behind `buf`, the global `count` and the calls to outside code differ."),
        "{text}"
    );
}

#[test]
fn a_conditional_crash_says_which_version_crashes() {
    let sanitizer = "UndefinedBehaviorSanitizer: index 4 out of bounds for type 'int [4]' (src/a.c:8)";
    let line = |differences: Vec<Difference>| {
        let inputs = vec![InputValue { name: "shipm_in_0".into(), bytes_hex: "00000000".into() }];
        let outcome = Outcome::Conditional { checks: vec![sanitizer.into()], inputs, differences };
        let text = markdown(&receipt(vec![function("read_at", outcome)]));
        text.lines().find_map(|l| l.strip_prefix("- `read_at` in `src/a.c`: ")).unwrap().to_string()
    };
    let new = vec![differs("shipm.end", "returned", sanitizer), differs("shipm.return", "07000000", "")];
    let on = "for `i = 0` with the stand-ins' answers;";
    assert_eq!(line(new), format!("the new version fails `{sanitizer}` {on} the old version returns `7`."));
    let old = vec![differs("shipm.end", sanitizer, "returned")];
    assert_eq!(line(old), format!("a fix. The old version fails `{sanitizer}` {on} the new version does not."));
    assert_eq!(line(vec![]), format!("both versions stop {on} the new one fails `{sanitizer}`."));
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
        function("crashy", Outcome::NewCrash { inputs: vec![input], sanitizer: sanitizer.into(), differences: vec![] }),
    ]);
    let text = markdown(&r);
    let unknown = text.lines().find(|l| l.contains("`weird`")).unwrap();
    assert_eq!(
        unknown,
        "- `weird` in `src/a.c`: ``cc1: error: `x` in __init__ <img src=x> | [a](b) @octocat / - injected / ### heading``."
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
    assert!(text.contains("- `x = 4294967295`"), "{text}");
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
    let outcome =
        Outcome::BothMisbehave { inputs: vec![input], sanitizer: sanitizer.into(), differences: vec![], reason: None };
    let text = markdown(&receipt(vec![function("at", outcome)]));
    assert!(
        text.contains(&format!(
            "- `at` in `src/a.c`: both versions fail `{sanitizer}` for `i = 9`; what they do after it is not compared, \
             and it matters only if a caller can pass this input."
        )),
        "{text}"
    );
    // On a stand-in's answer, the line says whose value it is.
    let answers = InputValue { name: "shipm_rets_ask".into(), bytes_hex: "ffffff7f".repeat(8) };
    let sanitizer = "UndefinedBehaviorSanitizer: signed integer overflow (new.c:4)";
    let outcome = Outcome::BothMisbehave {
        inputs: vec![answers],
        sanitizer: sanitizer.into(),
        differences: vec![],
        reason: None,
    };
    let text = markdown(&receipt(vec![function("at", outcome)]));
    assert!(
        text.contains(&format!(
            "- `at` in `src/a.c`: both versions fail `{sanitizer}` with the stand-ins' answers; what they do after it \
             is not compared, and it matters only if a caller can pass this input and the outside code can answer so."
        )),
        "{text}"
    );
}

#[test]
fn both_misbehave_says_what_the_search_for_another_difference_came_to() {
    let says = |reason: &str| {
        let reason = Some(reason.to_string());
        let outcome = Outcome::BothMisbehave { inputs: vec![], sanitizer: "x".into(), differences: vec![], reason };
        let text = markdown(&receipt(vec![function("at", outcome)]));
        let said = text.split_once("pass this input. Beyond that, ").unwrap_or_else(|| panic!("{text}")).1;
        said.lines().next().unwrap().to_string()
    };
    for own in [behind::NOTHING_ELSE, behind::NOTHING_LEFT, behind::OUT_OF_TIME] {
        assert_eq!(says(own), format!("{own}."));
    }
    let up_to = format!("{}; no difference up to unwind 4", behind::OUT_OF_TIME);
    assert_eq!(says(&up_to), format!("{up_to}."));
    // Why it settled nothing reads as it does for an unknown function.
    let unsettled = |why: &str| says(&format!("{}{why}", behind::UNSETTLED));
    assert_eq!(unsettled("goto-cc failed: a [b]"), format!("{}goto-cc failed: `a [b]`.", behind::UNSETTLED));
    let not_reproduced = unsettled("not reproduced: shipm_in_0 = 07000000");
    assert_eq!(not_reproduced, format!("{}not reproduced: `i = 7`.", behind::UNSETTLED));
}

#[test]
fn a_call_that_does_not_return_reads_as_stopping() {
    // die() is declared not to return: the new version stops there, it does
    // not fail a check called die().
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "2f000000".into() };
    let outcome = Outcome::NewCrash { inputs: vec![input.clone()], sanitizer: "die()".into(), differences: vec![] };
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
        differences: vec![differs("shipm.end", "die()", "returned"), differs("shipm.return", "", "00000000")],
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
        let outcome = Outcome::NewCrash { inputs: vec![input.clone()], sanitizer: why.into(), differences: vec![] };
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
    assert!(text.contains("- `f` in `src/a / <img src=x>.c`: `a / # heading \u{fffd}emas`."), "{text}");
    // An empty name must not leave two backticks that a later text closes.
    r.functions[0].name = String::new();
    r.functions[0].path = "x``<img src=x>".into();
    assert!(markdown(&r).contains("- ` ` in ```x``<img src=x>```: "), "{}", markdown(&r));
}

#[test]
fn text_from_tools_makes_no_link_and_no_formula() {
    let reason = "see https://a.example (www.b.example) #12 GH-12 o/r#5 me@c.example 0123abc $x$ but #include x";
    let text = markdown(&receipt(vec![function("f", Outcome::Unknown { reason: reason.into() })]));
    assert!(text.contains(&format!("- `f` in `src/a.c`: `{reason}`.\n")), "{text}");
}

#[test]
fn a_name_that_is_not_plain_c_stands_in_a_code_span() {
    let checks = ["shipm.param.<b>", "shipm.global.@octocat"];
    let input = InputValue { name: "shipm_in_0".into(), bytes_hex: "00`<i>".into() };
    let mut f = function("f", changed(&checks, vec![input], None, None));
    f.parameters[0].name = "`<u>".into();
    let text = markdown(&receipt(vec![f]));
    assert!(text.contains("the buffer behind `<b>` and the global `@octocat` differ for "), "{text}");
    assert!(text.contains("- `` `<u> = 0x00`<i> ``"), "{text}");
}

/// The entry of the one function `f`, and all that stands below the bounds.
fn entry_and_details(f: FunctionReceipt) -> (String, String) {
    let text = markdown(&receipt(vec![f]));
    let line = text.lines().find(|l| l.starts_with("- `f` in `src/a.c`: ")).unwrap_or_else(|| panic!("{text}"));
    let details = text.split_once("<summary>Inputs and results</summary>").map_or("", |(_, rest)| rest);
    let details = details.split_once("</details>").map_or("", |(details, _)| details);
    (line["- `f` in `src/a.c`: ".len()..].to_string(), details.to_string())
}

/// A changed `f` whose results differ as `differences` say.
fn differing(differences: Vec<Difference>) -> FunctionReceipt {
    let checks: Vec<&str> = differences.iter().map(|d| d.check.as_str()).collect();
    let mut f = function("f", changed(&checks, vec![], None, None));
    let Outcome::Changed { differences: all, .. } = &mut f.outcome else { unreachable!() };
    *all = differences;
    f
}

#[test]
fn a_buffer_shows_the_first_element_that_differs() {
    let old = "0100000002000000030000000000000000000000000000000000000000000000";
    let new = "01000000feffffff040000000000000000000000000000000000000000000000";
    let mut f = differing(vec![differs("shipm.param.out", old, new)]);
    f.parameters = vec![variable("out", "s32 *", "int")];
    let (line, details) = entry_and_details(f);
    assert_eq!(line, "the buffer behind `out` differs: `out[1]` is `2` in the old version, `-2` in the new one.");
    assert!(
        details.contains(
            "\n- the buffer behind `out` after the call: `{1, 2, 3, 0, 0, 0, 0, 0}` in the old version, \
             `{1, -2, 4, 0, 0, 0, 0, 0}` in the new one\n"
        ),
        "{details}"
    );
}

#[test]
fn a_char_buffer_reads_as_c_writes_it() {
    let mut f = differing(vec![differs("shipm.param.s", "6122005c0a800031", "6122275c0a800031")]);
    f.parameters = vec![variable("s", "char *", "")];
    let (line, details) = entry_and_details(f);
    assert_eq!(line, r"the buffer behind `s` differs: `s[2]` is `'\0'` in the old version, `'\''` in the new one.");
    // `\0` before a digit would read as another character.
    assert!(details.contains(r#"`"a\"\0\\\n\200\0001"` in the old version"#), "{details}");
}

#[test]
fn a_global_reads_as_its_type() {
    let mut f = differing(vec![
        differs("shipm.global.head", "affeff80", "00000000"),
        differs("shipm.global.table", "01000200", "01000300"),
        differs("shipm.global.grid", "0102", "0202"),
        differs("shipm.global.last", "01", "02"),
    ]);
    f.globals = vec![
        variable("grid", "unsigned char [][]", ""),
        variable("head", "int", ""),
        variable("last", "u8", "unsigned char"),
        variable("table", "u16 []", "unsigned short"),
    ];
    let (line, details) = entry_and_details(f);
    assert_eq!(
        line,
        "the global `head`, the global `table`, the global `grid` and the global `last` differ: `head` ends as `-2130706769` in \
         the old version, `0` in the new one; `table[1]` is `2` in the old version, `3` in the new one; element 0 of \
         `grid` is `1` in the old version, `2` in the new one; 1 more."
    );
    // What the entry shows a part of, and what it leaves out.
    assert!(!details.contains("global `head`"), "{details}");
    for item in
        ["global `table` after the call: `{1, 2}` in the old version, `{1, 3}`", "global `last` after the call: `1`"]
    {
        assert!(details.contains(item), "no {item} in {details}");
    }
}

#[test]
fn a_part_of_a_long_value_is_counted_from_its_place() {
    let mut difference = differs("shipm.global.table", "0000000001000000", "0000000002000000");
    difference.part = Some(Part { offset: 4096, size: 65536 });
    let mut f = differing(vec![difference]);
    f.globals = vec![variable("table", "int []", "")];
    let (line, details) = entry_and_details(f);
    assert_eq!(line, "the global `table` differs: `table[1025]` is `1` in the old version, `2` in the new one.");
    assert!(details.contains("the global `table` after the call, from byte 4096 of 65536: `{0, 1}` in"), "{details}");
}

#[test]
fn calls_read_with_their_arguments() {
    let (old, new) = ("ext(05000000), put(ffffffff, 41)", "ext(05000000), put(ffffffff, 42), put(00000000, 41)");
    let mut f = differing(vec![differs("shipm.calls", old, new)]);
    let types = |arguments: &[&str]| StandInTypes {
        answer: "int".into(),
        arguments: arguments.iter().map(|a| a.to_string()).collect(),
    };
    f.stand_in_types =
        [("ext".to_string(), types(&["unsigned int"])), ("put".to_string(), types(&["int", "char"]))].into();
    let (line, details) = entry_and_details(f.clone());
    assert_eq!(
        line,
        "the calls to outside code differ: call 2 is `put(-1, 65)` in the old version, `put(-1, 66)` in the new one."
    );
    assert!(details.contains("`ext(5)`, `put(-1, 66)`, `put(0, 65)` in the new one"), "{details}");
    // One version makes a call the other does not.
    let Outcome::Changed { differences, .. } = &mut f.outcome else { unreachable!() };
    differences[0].old = String::new();
    let (line, _) = entry_and_details(f);
    assert!(line.ends_with("call 1 is missing in the old version, `ext(5)` in the new one."), "{line}");
}

#[test]
fn a_cursor_reads_as_a_place_in_its_buffer() {
    let stops = |hex: &str| format!("{hex}00000000000000");
    let mut f = differing(vec![differs("shipm.cursor.p", &stops("04"), "ffffffffffffffff")]);
    f.parameters = vec![variable("p", "const u16 **", "unsigned short")];
    let (line, _) = entry_and_details(f);
    assert_eq!(
        line,
        "where `p` stops differs: `p` stops at `buffer start + 2` in the old version, `a place outside its buffer` in the \
         new one."
    );
}

#[test]
fn a_cursor_reads_as_a_place_in_another_buffer_or_as_text() {
    let line_of = |d: Difference, c_type: &str| {
        let mut f = differing(vec![d]);
        f.parameters = vec![variable("p", c_type, "")];
        entry_and_details(f).0
    };
    let line = line_of(differs("shipm.cursor.p", "0400000002000000", "feffffffffffffff"), "const int **");
    assert_eq!(
        line,
        "where `p` stops differs: `p` stops at `start of parameter 2's buffer + 1` in the old version, `a null pointer` in \
         the new one."
    );
    let line = line_of(differs("shipm.text.p", "677565737400", "61646d696e00"), "const char **");
    assert_eq!(
        line,
        "the text `p` points to differs: `p` points to `\"guest\"` in the old version, `\"admin\"` in the new one."
    );
}

#[test]
fn a_new_crash_says_what_the_old_version_did() {
    let crash = |differences| Outcome::NewCrash { inputs: vec![], sanitizer: "assert(n > 0)".into(), differences };
    let (line, _) = entry_and_details(function(
        "f",
        crash(vec![differs("shipm.end", "returned", "assert(n > 0)"), differs("shipm.return", "f9ffffff", "")]),
    ));
    assert_eq!(line, "the new version fails `assert(n > 0)`; the old version returns `-7`.");
    let (line, _) = entry_and_details(function("f", crash(vec![differs("shipm.end", "die()", "assert(n > 0)")])));
    assert_eq!(line, "the new version fails `assert(n > 0)`; the old version stops in `die()`.");
}

#[test]
fn a_finding_says_which_globals_it_starts_from() {
    let input = |name: &str, hex: &str| InputValue { name: name.into(), bytes_hex: hex.into() };
    let inputs = vec![input("shipm_init_head", "affeff80"), input("shipm_init_table", "0100ffff")];
    let mut f = function("f", changed(&["shipm.return"], inputs, Some("00000000"), Some("01000000")));
    f.globals = vec![variable("head", "int", ""), variable("table", "short []", "")];
    let (line, details) = entry_and_details(f.clone());
    let says = " It starts from `head = -2130706769` and `table = {1, -1}`, values shipm chose and the program may \
                never have.";
    assert!(line.ends_with(says), "{line}");
    assert!(details.contains("- `head` at the start = `-2130706769`\n"), "{details}");
    let Outcome::Changed { inputs, .. } = &mut f.outcome else { unreachable!() };
    inputs.clear();
    assert!(!entry_and_details(f).0.contains("It starts from"));
}

#[test]
fn a_reason_names_inputs_as_the_function_does() {
    let reason = "not reproduced: shipm_in_0 = 4d000000, shipm_buf_1 = 6100, shipm_init_t = 00ff..., 2 more; no \
                  difference up to unwind 4";
    let mut f = function("f", Outcome::Unknown { reason: reason.into() });
    f.parameters.push(variable("name", "char *", ""));
    assert_eq!(
        entry_and_details(f).0,
        "not reproduced: `i = 77`, the buffer behind `name` = `\"a\\0\"`, `t` at the start starts with `0x00ff`, 2 more; \
         no difference up to unwind 4."
    );
}

/// The words are shipm's, the names in them the pull request's.
#[test]
fn what_outside_code_may_write_is_said_in_plain_words() {
    let none = "no difference found, but";
    let refused = |check: &str| format!("{none} {}", shipm::writes::refused(check).unwrap());
    for (reason, shown) in [
        (shipm::writes::needed(&["stat to argument 2".into()]), "`stat to argument 2`"),
        (refused("shipm.handed.fill.1"), "argument 1 of `fill` leads to another place"),
        (refused("shipm.past.fill.1"), "argument 1 of `fill` leads to more than the 1024 bytes"),
        (refused("shipm.past.table"), "`table` has more than the 1024 bytes"),
        (
            format!("{none} f may write through a pointer that its argument 2 leads to, which is not looked at"),
            "`f` may write through a pointer that its argument 2 leads to",
        ),
        (
            format!("{none} f may write through a pointer that the new version turns into something else, which is not looked at"),
            "`f` may write through a pointer that the new version turns into something else",
        ),
        (format!("{none} f may write to g, which is not looked at"), "`f` may write to `g`, which is not looked at"),
    ] {
        let entry = entry_and_details(function("f", Outcome::Unknown { reason: reason.clone() })).0;
        assert!(entry.contains(shown), "{reason}: {entry}");
    }
}

#[test]
fn functions_with_the_same_to_say_share_a_line() {
    let unknown = |name: &str, reason: &str| function(name, Outcome::Unknown { reason: reason.into() });
    let mut fs =
        vec![unknown("a", "run cap"), unknown("b", "run cap"), unknown("c", "time cap"), unknown("d", "run cap")];
    fs.push(FunctionReceipt { path: "src/b.c".into(), ..unknown("e", "run cap") });
    fs.extend((0..20).map(|k| function(&format!("s{k}"), Outcome::Same { bounded: true, reason: None })));
    let text = markdown(&receipt(fs));
    for line in ["- `a`, `b` in `src/a.c`: run cap.", "- `c` in `src/a.c`: time cap.", "- `d` in `src/a.c`: run cap."] {
        assert!(text.contains(&format!("\n{line}\n")), "no {line} in {text}");
    }
    assert!(text.contains("\n- `e` in `src/b.c`: run cap.\n"), "{text}");
    assert!(text.contains("`s15` in `src/a.c` (bounded)\n- `s16`, "), "{text}");
}

#[test]
fn a_long_report_is_cut_and_says_so() {
    // Hundreds of findings, then functions the run cap left, then more.
    let finding = |k: usize| {
        let inputs = vec![InputValue { name: "shipm_in_0".into(), bytes_hex: "08000000".into() }];
        function(&format!("changed_{k:03}"), changed(&["shipm.return"], inputs, Some("07000000"), Some("08000000")))
    };
    let mut fs: Vec<FunctionReceipt> = (0..500).map(finding).collect();
    fs.extend((0..300).map(|k| function(&format!("late_{k}"), Outcome::Unknown { reason: "run cap".into() })));
    let last = Outcome::NewCrash { inputs: vec![], sanitizer: "AddressSanitizer: SEGV".into(), differences: vec![] };
    fs.push(function("crashes", last));
    let text = markdown(&receipt(fs.clone()));
    let length = text.chars().count();
    assert!((MOST_CHARS - 1000..=MOST_CHARS).contains(&length), "{length}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "**shipm** `aaaaaaaaaaaa..bbbbbbbbbbbb`: 1 new_crash, 500 changed, 300 unknown, 1 added.");
    assert!(text.contains("\n- `crashes` in `src/a.c`: the new version fails"), "the most serious is kept: {text}");
    // Whole findings, and the numbers add up.
    let shown = text.matches("\n- `changed_").count();
    assert!(shown > 100 && shown < 500, "{shown}");
    assert_eq!(text.matches("the old version returns `7`, the new one `8`.\n").count(), shown);
    assert_eq!(text.matches("` in `src/a.c`:\n\n- `i = 8`\n").count(), shown);
    let left = format!(
        "Left out below, to keep this short: {} changed, 300 unknown, 1 added. `receipt.json` holds all of it.",
        500 - shown
    );
    assert_eq!(lines[2], left);
    assert_eq!(text.matches("<details>").count(), text.matches("</details>").count());
    assert!(text.ends_with("`gcc 13`.\n</details>\n"), "whole to its end");

    // One more finding never makes the report say less than it could.
    fs.truncate(5);
    let whole = markdown(&receipt(fs));
    assert!(!whole.contains("Left out") && !whole.contains("are cut"), "{whole}");
}

#[test]
fn one_finding_can_never_fill_the_report() {
    // As much as one receipt can hold, in what needs the most escaping.
    let long = "`".repeat(5000);
    let input = |k: usize| InputValue { name: format!("shipm_in_{k}"), bytes_hex: long.clone() };
    let checks: Vec<String> = (0..500).map(|k| format!("shipm.param.{k}{long}")).collect();
    let mut f = function(&long, Outcome::Unknown { reason: long.clone() });
    f.path = long.clone();
    f.outcome = Outcome::Changed {
        inputs: (0..500).map(input).collect(),
        differences: checks.iter().map(|c| differs(c, &long, "00")).collect(),
        checks,
        old_return_hex: None,
        new_return_hex: None,
        old_crashes: false,
    };
    let text = markdown(&receipt(vec![f]));
    assert!(text.chars().count() <= MOST_CHARS);
    assert!(text.contains("1 changed") && !text.contains("Left out"), "it is shown: {}", &text[..500]);
    assert!(text.contains("\nLong texts and lists are cut. `receipt.json` holds all of it.\n"), "{}", &text[..500]);
}

#[test]
fn what_outside_code_could_see_says_when() {
    let mut f = differing(vec![differs("shipm.during.flash.unlocked", "01000000", "00000000")]);
    f.globals = vec![variable("unlocked", "int", "int")];
    let (line, details) = entry_and_details(f);
    assert!(line.contains("the global `unlocked` during a call to `flash()` differs"), "{line}");
    assert!(line.contains("`unlocked` is `1` in the old version, `0` in the new one"), "{line}");
    assert!(!details.contains("shipm.during"), "{details}");
}

#[test]
fn two_ends_read_with_their_status() {
    let (line, _) = entry_and_details(differing(vec![differs("shipm.end", "exit(2)", "quit(1)")]));
    assert!(line.contains("how the run ends differs"), "{line}");
    assert!(line.contains("the old version stops in `exit(2)`, the new one stops in `quit(1)`"), "{line}");
}

#[test]
fn large_floats_stay_short() {
    assert_eq!(decode(&hex::encode(f64::MAX.to_le_bytes()), "double"), "1.7976931348623157e308");
    assert_eq!(decode(&hex::encode((-1.5e-30f32).to_le_bytes()), "float"), "-1.5e-30");
    assert_eq!(decode(&hex::encode(0.25f32.to_le_bytes()), "float"), "0.25");
}

#[test]
fn a_text_argument_reads_as_text() {
    let told = |old: &str, new: &str| {
        let types = StandInTypes { answer: String::new(), arguments: vec!["int".into(), TEXT.into()] };
        let mut f = function("f", changed(&["shipm.calls"], vec![], None, None));
        f.stand_in_types = [("log_msg".to_string(), types)].into();
        let Outcome::Changed { differences, .. } = &mut f.outcome else { unreachable!() };
        *differences = vec![differs("shipm.calls", old, new)];
        entry_and_details(f).0
    };
    let line = told("log_msg(02000000, 6469736b00)", "log_msg(02000000, 6469736b0a22601b00)");
    let both =
        "call 1 is `log_msg(2, \"disk\")` in the old version, ``log_msg(2, \"disk\\n\\\"`\\033\")`` in the new one";
    assert!(line.contains(both), "{line}");
    // Cut at the most a stand-in reads; and a pointer to nothing.
    let line = told("log_msg(02000000, 6e6f207370616365206c656674206f6e)", "log_msg(02000000, )");
    let both = "`log_msg(2, \"no space left on\"...)` in the old version, `log_msg(2, no text)` in the new one";
    assert!(line.contains(both), "{line}");
}

#[test]
fn an_argument_that_is_no_number_reads_as_what_it_leads_to() {
    let told = |old: &[u8], new: &[u8]| {
        let types = StandInTypes { answer: String::new(), arguments: vec![MEMORY.into()] };
        let mut f = function("f", changed(&["shipm.calls"], vec![], None, None));
        f.stand_in_types = [("take".to_string(), types)].into();
        let Outcome::Changed { differences, .. } = &mut f.outcome else { unreachable!() };
        let call = |bytes: &[u8]| format!("take({})", hex::encode(bytes));
        *differences = vec![differs("shipm.calls", &call(old), &call(new))];
        entry_and_details(f).0
    };
    let line = told(b"&users+4:", b"null:");
    assert!(line.contains("`take(&users+4)` in the old version, `take(null)` in the new one"), "{line}");
    let line = told(b":\x01\x00", b"&users:\x02");
    assert!(line.contains("`take({01 00})` in the old version, `take(&users {02})` in the new one"), "{line}");
    let line = told(b"&a\n# b:", b":");
    assert!(line.contains("`take(0x26610a2320623a)`"), "a name the program made up: {line}");
}

#[test]
fn what_a_call_that_ends_the_run_is_handed_is_told() {
    let mut f = function("f", changed(&["shipm.during.die.1"], vec![], None, None));
    let Outcome::Changed { differences, .. } = &mut f.outcome else { unreachable!() };
    *differences = vec![differs("shipm.during.die.1", "6c61726765", "736d616c6c00")];
    let line = entry_and_details(f).0;
    assert!(line.contains("argument 1 of `die()` is"), "{line}");
    assert!(line.contains("\"large\"") && line.contains("\"small\""), "{line}");
}

#[test]
fn what_stands_behind_a_parameter_during_a_call_is_told() {
    let told = |check: &str, old: &str, new: &str| {
        let mut f = function("f", changed(&[check], vec![], None, None));
        let Outcome::Changed { differences, .. } = &mut f.outcome else { unreachable!() };
        *differences = vec![differs(check, old, new)];
        entry_and_details(f).0
    };
    let line = told("shipm.during.next.at$list", "0100000000000000", "feffffffffffffff");
    assert!(line.contains("where `list` points during a call to `next()`"), "{line}");
    assert!(line.contains("`byte 1` in the old version, `null` in the new one"), "{line}");
    let line = told("shipm.during.quit.1d", "000000000000f83f", "0000000000000440");
    assert!(line.contains("argument 1 of `quit()` is `1.5` in the old version, `2.5` in the new one"), "{line}");
    let line = told("shipm.during.run.behind$busy", "01", "00");
    assert!(line.contains("the buffer behind `busy` during a call to `run()`"), "{line}");
}

#[test]
fn two_versions_that_go_wrong_in_different_ways_are_told_apart() {
    const HANG: &str = "still running after 10 s";
    const OVERFLOW: &str = "UndefinedBehaviorSanitizer: signed integer overflow (src/a.c:7)";
    let differences = vec![differs("shipm.end", OVERFLOW, HANG)];
    let sanitizer = format!("{OVERFLOW} (old version), {HANG} (new version)");
    let both = Outcome::BothMisbehave {
        inputs: vec![],
        sanitizer: sanitizer.clone(),
        differences: differences.clone(),
        reason: None,
    };
    let conditional = Outcome::Conditional { checks: vec![sanitizer], inputs: vec![], differences };
    let words = format!("the old version fails `{OVERFLOW}` and the new one is still running after 10 s");
    for outcome in [both, conditional] {
        let (line, _) = entry_and_details(function("f", outcome));
        assert!(line.contains(&words), "{line}");
    }
    // Two failures that are not one: a write past an array, added where the
    // old version overflows, is not a failure "both versions" have.
    const INDEX: &str = "UndefinedBehaviorSanitizer: index 7 out of bounds for type 'int [4]' (src/a.c:9)";
    let failing = |old: &str, new: &str| {
        let both = Outcome::BothMisbehave {
            inputs: vec![],
            sanitizer: new.into(),
            differences: vec![differs("shipm.end", old, new)],
            reason: None,
        };
        entry_and_details(function("f", both)).0
    };
    let line = failing(OVERFLOW, INDEX);
    let apart = format!(
        "the old version fails `{OVERFLOW}` and the new one fails `{INDEX}`; one failure is not compared with another"
    );
    assert!(line.contains(&apart) && !line.contains("both versions fail"), "{line}");
    // The same failure on another line is one failure: every edit moves the lines.
    let moved = OVERFLOW.replace("a.c:7", "a.c:8");
    let line = failing(OVERFLOW, &moved);
    assert!(line.contains(&format!("both versions fail `{moved}`; what they do after it is not compared")), "{line}");
}

#[test]
fn unreached_lines_are_named_and_a_forged_list_has_an_end() {
    let told = |unreached_lines| {
        let same = Outcome::Same { bounded: true, reason: None };
        let text = markdown(&receipt(vec![FunctionReceipt { unreached_lines, ..function("f", same) }]));
        text.lines().find(|l| l.starts_with("- `f` in ")).unwrap().to_string()
    };
    let named = |lines: &str| {
        format!(
            "- `f` in `src/a.c` (bounded): the bounds never reach code on {lines}, so what it does was not compared."
        )
    };
    assert_eq!(told(Some(vec![])), "- `f` in `src/a.c` (bounded)");
    assert_eq!(told(Some(vec![5])), named("line 5"));
    assert_eq!(told(Some(vec![5, 7, 8, 9, 12])), named("lines 5, 7 to 9 and 12"));
    assert_eq!(told(Some(vec![1234567])), named("line `1234567`"));
    assert!(told(None).ends_with(": whether the bounds reach the changed lines is not known."));
    let many = told(Some((0..100_000).map(|k| k * 2).collect()));
    assert!(many.contains(" and 99968 more, so ") && many.len() < 1000, "{many}");
}

#[test]
fn changed_build_files_are_counted_apart() {
    let why =
        "a changed build file; both versions were read with the flags and generated headers the check was given, \
               and what this change does to those was not checked";
    let mut r = receipt(vec![]);
    r.added.clear();
    let unchecked = |path: &str, reason: &str| UncheckedFile { path: path.into(), reason: reason.into() };
    r.unchecked_files = vec![unchecked("Makefile", why), unchecked("big.c", "larger than 4 MB")];
    let text = markdown(&r);
    let first = "changed; 1 file not fully checked, 1 changed build file not checked.";
    assert!(text.lines().next().unwrap().ends_with(first), "{text}");
    assert!(text.contains(&format!("- `Makefile`: {why}.\n")), "{text}");
}

/// A receipt from outside can hold a reason of megabytes, and `shipm comment`
/// renders it: read sentence by sentence, each would be a call on the stack.
#[test]
fn a_reason_of_megabytes_is_quoted_and_cut() {
    for text in [
        vec!["time cap"; 400_000].join("; "),
        format!("{}time cap", "no difference found, but ".repeat(150_000)),
        format!("time cap{}", "; a function changed only through a macro or a header is not listed".repeat(50_000)),
    ] {
        for cut in [text.len(), 16 << 10] {
            let report = markdown(&receipt(vec![function("f", Outcome::Unknown { reason: text[..cut].into() })]));
            assert!(report.contains("`f` in "), "{report}");
        }
    }
}
