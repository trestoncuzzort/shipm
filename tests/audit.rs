//! The audit's rules, on programs goto-instrument really printed.
//!
//! Each folder in `tests/fixtures/audit/` holds the two linked files and the
//! recorded `program.json` (`record.sh` there makes it). They use the plain
//! names; the tag is put into the recording here, as the check puts it into
//! the text it links.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use shipm::audit::{objection, read, source_objection, weak_objection, Function, Known, Statement};
use shipm::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audit")
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn known(stand_ins: &[&str]) -> Known {
    Known {
        tag: Tag::of(&["old", "new"]),
        target: "f".into(),
        stand_ins: set(stand_ins),
        harness_calls: set(&["memcmp", "memcpy"]),
    }
}

fn program(name: &str) -> Vec<Function> {
    let json = std::fs::read_to_string(fixtures().join(name).join("program.json")).unwrap();
    read(&known(&[]).tag.apply(&json)).unwrap()
}

/// What the audit says about a recorded program.
fn says(name: &str, stand_ins: &[&str]) -> Option<String> {
    objection(&program(name), &known(stand_ins))
}

#[track_caller]
fn refused(name: &str, stand_ins: &[&str], reason: &str) {
    assert_eq!(says(name, stand_ins).as_deref(), Some(reason), "{name}");
}

#[test]
fn honest_programs_raise_no_objection() {
    // A call to the real memcmp, a static helper, a stand-in that assumes.
    assert_eq!(says("honest_change", &["ext"]), None);
    assert_eq!(says("compiler_barrier", &[]), None);
    assert_eq!(says("main_in_the_file", &[]), None);
    // Assembly elsewhere in the file, as in a header of a kernel or a libc.
    assert_eq!(says("unreached_assembly", &[]), None);
    // A call through a table that holds no function with assembly.
    assert_eq!(says("pointer_call_entry", &[]), None);
}

#[test]
fn a_program_is_read_as_goto_instrument_prints_it() {
    let tag = known(&[]).tag;
    let program = program("honest_change");
    let f = |name: &str| program.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
    let new = f(&tag.apply("f__shipm_new"));
    assert!(new.has_body);
    assert_eq!(new.statements, []);
    assert_eq!(new.calls, set(&["ext", "memcmp", &tag.apply("twice__shipm_new")]));
    assert_eq!(new.takes, set(&[]), "variables are no functions");
    assert_eq!(f("ext").statements, [Statement::Assume]);
    assert!(!f("memcmp").has_body);
}

#[test]
fn assembly_and_pointer_calls_are_told_apart() {
    let tag = known(&[]).tag;
    let of = |fixture: &str, name: &str| {
        let name = tag.apply(name);
        program(fixture).into_iter().find(|f| f.name == name).unwrap()
    };
    let barrier = Statement::Assembly { barrier: true };
    let assembly = Statement::Assembly { barrier: false };
    assert_eq!(of("compiler_barrier", "f__shipm_new").statements, [barrier, barrier], "inputs and clobbers are fine");
    assert_eq!(of("inline_assembly", "f__shipm_new").statements, [assembly]);
    assert_eq!(of("assembly_in_a_helper", "load__shipm_old").statements, [assembly], "an output is a result");
    assert_eq!(of("pointer_call", "f__shipm_new").statements, [Statement::PointerCall]);
    assert_eq!(of("pointer_call_entry", "__CPROVER_initialize").takes, set(&[&tag.apply("plain__shipm_new")]));
}

#[test]
fn a_function_used_as_a_value_is_found_wherever_it_stands() {
    let symbol = |name: &str| format!(r#"{{"id": "symbol", "namedSub": {{"identifier": {{"id": "{name}"}}}}}}"#);
    let address = |name: &str| format!(r#"{{"id": "address_of", "sub": [{}]}}"#, symbol(name));
    let list = |code: String, id: &str| {
        let empty = ["g", "h"].map(|n| format!(r#"{{"isBodyAvailable": false, "name": "{n}"}}"#)).join(", ");
        let json = format!(
            r#"[{{"functions": [{{"instructions": [{{"code": {code}, "instructionId": "{id}"}}],
                "isBodyAvailable": true, "name": "f"}}, {empty}]}}]"#
        );
        read(&json).unwrap().remove(0)
    };
    // p = &g; and call(&g, &h); as goto-instrument nests them.
    let assign = list(format!(r#"{{"sub": [{}, {}]}}"#, symbol("f::1::p"), address("g")), "ASSIGN");
    assert_eq!((assign.calls, assign.takes), (set(&[]), set(&["g"])));
    let call = list(
        format!(r#"{{"sub": [{{"id": "nil"}}, {}, {{"sub": [{}, {}]}}]}}"#, symbol("call"), address("g"), address("h")),
        "FUNCTION_CALL",
    );
    assert_eq!((call.calls, call.takes), (set(&["call"]), set(&["g", "h"])));
}

#[test]
fn a_function_under_a_name_shipm_did_not_give_is_refused() {
    refused(
        "label_to_memcmp",
        &[],
        "the code defines a function that links as memcmp, a name shipm did not give it, so calls meant for other \
         code could reach it",
    );
    // goto-instrument calls this one internal; its name says nothing.
    refused(
        "internal_label",
        &[],
        "the code defines a function that links as __CPROVER_helper, a name shipm did not give it, so calls meant \
         for other code could reach it",
    );
    // The stand-in's name is known only because the check generated it.
    refused(
        "honest_change",
        &[],
        "the code defines a function that links as ext, a name shipm did not give it, so calls meant for other code \
         could reach it",
    );
}

#[test]
fn a_harness_call_that_goes_elsewhere_is_refused() {
    let reason = "the code redirects a call the harness makes to strncmp, so the comparison cannot be trusted";
    refused("alias_memcmp", &[], reason);
    refused("declared_label", &[], reason);
}

#[test]
fn an_assumption_in_either_version_is_refused() {
    let new = "f contains an assumption in the new version, which hides paths from the model checker";
    refused("assume_false", &[], new);
    refused("escaped_label_to_assume", &[], new);
    refused(
        "verifier_assume",
        &[],
        "f contains an assumption in the old version, which hides paths from the model checker",
    );
}

#[test]
fn assembly_the_compared_function_reaches_is_refused() {
    refused(
        "inline_assembly",
        &[],
        "f contains inline assembly in the new version, which the model checker leaves out",
    );
    refused(
        "assembly_in_a_helper",
        &[],
        "load contains inline assembly in the old version, which the model checker leaves out",
    );
    let stop = "stop contains inline assembly in the new version, which the model checker leaves out";
    refused("assembly_in_a_table", &[], stop);
    // Linked without an entry point the table's contents are not listed, so
    // the call could reach any function.
    refused("pointer_call", &[], stop);
}

#[test]
fn a_helper_only_one_version_defines_here_is_refused() {
    refused(
        "helper_moved_in",
        &["rate"],
        "rate is defined in this file in the new version only, and the old version uses one from outside it",
    );
    refused(
        "helper_moved_out",
        &["rate"],
        "rate is defined in this file in the old version only, and the new version uses one from outside it",
    );
}

#[test]
fn names_of_another_check_are_no_names_of_this_one() {
    // The plain names are what a pull request can write.
    let json = std::fs::read_to_string(fixtures().join("compiler_barrier/program.json")).unwrap();
    assert_eq!(
        objection(&read(&json).unwrap(), &known(&[])).as_deref(),
        Some("the linked program does not hold the harness")
    );
    let mut program = program("compiler_barrier");
    let guess = Tag::of(&["a guess"]);
    for suffix in [OLD_SUFFIX, NEW_SUFFIX] {
        let mut forged = program[0].clone();
        (forged.name, forged.has_body) = (guess.apply(&format!("f{suffix}")), true);
        program.push(forged);
        assert!(objection(&program, &known(&[])).unwrap().contains("a name shipm did not give it"));
        program.pop();
    }
}

#[test]
fn a_label_cannot_write_into_the_report() {
    let mut program = program("compiler_barrier");
    let mut forged = program[0].clone();
    (forged.name, forged.has_body) = (format!("`](http://x)\n# {}", "a".repeat(200)), true);
    program.push(forged);
    let said = objection(&program, &known(&[])).unwrap();
    assert!(said.contains("links as ???http???x????aaa"), "{said}");
    assert!(said.len() < 250, "{said}");
}

#[test]
fn deep_expressions_are_read() {
    let depth = 200_000;
    let json = format!(
        r#"[{{"functions": [{{"instructions": [{{"code": {}"x"{}, "instructionId": "ASSUME"}}],
            "isBodyAvailable": true, "name": "f"}}]}}]"#,
        r#"{"sub": ["#.repeat(depth),
        "]}".repeat(depth)
    );
    let program = read(&json).unwrap();
    assert_eq!(program[0].statements, [Statement::Assume]);
}

#[test]
fn output_that_is_not_a_whole_program_is_an_error() {
    let error = |json: &str| format!("{:#}", read(json).unwrap_err());
    let json = std::fs::read_to_string(fixtures().join("compiler_barrier/program.json")).unwrap();
    assert!(error(json.trim_end().strip_suffix(']').unwrap()).contains("neither a comma nor an end"));
    for cut in [0, 1, json.len() / 3, json.len() / 2] {
        assert!(error(&json[..cut]).contains("not the JSON it should be"), "cut at {cut}");
    }
    assert!(error(&format!("{json}[]")).contains("text after the end"));
    assert!(error(r#"[{"program": "goto-instrument"}]"#).contains("listed no functions"));
    assert!(error(r#"[{"messageText": "out of memory", "messageType": "ERROR"}]"#).contains("out of memory"));
    assert!(error(r#"[{"functions": [{"isBodyAvailable": true}]}]"#).contains("without a name"));
    assert!(error(r#"[{"functions": [{"name": "f"}]}]"#).contains("whether f has a body"));
}

const CPROVER: &str = "the code holds the text CPROVER, written out or in escapes: with the model checker's own names \
                       it can hide paths and turn checks off";

#[test]
fn the_model_checkers_names_are_found_however_they_are_written() {
    for unit in [
        "void f(void) { __CPROVER_assume(0); }",
        "#pragma CPROVER check disable \"signed-overflow\"\n",
        " # pragma CPROVER check disable\n",
        "void e(_Bool) asm(\"__CPROVER_assume\");",
        "void e(_Bool) asm(\"__CPR\" \"OVER_assume\");",
        "void e(_Bool) asm(\"__CPR\"\n#pragma GCC warning \"x\"\n  L\"OVER_assume\");",
        r#"void e(_Bool) asm("__\x43PROVER_assume");"#,
        r#"void e(_Bool) asm("__\x143PROVER_assume");"#,
        r#"void e(_Bool) asm("__\103PR" "\117VER_assume");"#,
        r#"void e(_Bool) asm("__\u0043PROVER_assume");"#,
        r"void f(void) { __CPR\u004fVER_assume(0); }",
    ] {
        assert_eq!(source_objection(unit).as_deref(), Some(CPROVER), "{unit}");
    }
}

#[test]
fn a_directive_that_would_run_again_is_refused() {
    let reason = |word: &str| {
        format!(
            "a macro in the code prints a #{word} line, which would change the code below it when it is preprocessed \
             again"
        )
    };
    for (unit, word) in [
        ("int a;\n # define memcmp equal\n", "define"),
        ("#include \"new.c\"\n", "include"),
        ("%: undef memcmp\n", "undef"),
        ("/* */ # if 0\n", "if"),
        (" # /**/ define memcmp equal\n", ""),
    ] {
        assert_eq!(source_objection(unit), Some(reason(word)), "{unit}");
    }
    let spliced = "the preprocessed code holds a backslash outside a string, which can join two lines when it is \
                   preprocessed again";
    for unit in [" # \\\ndefine memcmp equal\n", "int a; / \\\n* int b;\n", "# pragma x \\\n"] {
        assert_eq!(source_objection(unit).as_deref(), Some(spliced), "{unit}");
    }
}

#[test]
fn names_that_belong_to_the_check_are_refused() {
    let unit = "extern int shipm_side __attribute__((weak));";
    assert_eq!(
        source_objection(unit).as_deref(),
        Some("the code uses the name shipm_side, and names with shipm_ in them belong to the check")
    );
    assert!(source_objection("int f__shipm_old(int);").is_some());
    assert!(source_objection("int SHIPM_RUN_NEW;").is_some());
}

#[test]
fn a_weak_name_the_file_does_not_define_is_refused() {
    let used = set(&["f", "a", "hook"]);
    let defined = set(&["f"]);
    let reason = "hook is declared weak and not defined in this file, and the model checker cannot see that it may be \
                  missing";
    for unit in [
        "extern int hook __attribute__((weak));",
        "__attribute__((__weak__)) extern int hook;",
        "extern int hook asm(\"x\") __attribute__((weak));",
        "[[gnu::weak]] void hook(void);",
        "static void hook(void) __attribute__((weakref(\"other\")));",
        "int f(int a) { extern int hook __attribute__((weak)); return &hook ? a : 0; }",
        "__attribute__((weak)) extern struct { int x; } hook;",
        "extern __attribute__((weak)) __typeof__((int){0}) hook;",
        "int f(int a) { return a; }\nvoid hook(void) __attribute__((weak));",
        "void hook(void);\n#pragma weak hook\n",
        "# pragma weak hook = other\n",
    ] {
        assert_eq!(weak_objection(unit, &used, &defined).as_deref(), Some(reason), "{unit}");
    }
    for unit in [
        "extern int other __attribute__((weak)); int hook(void);",
        "int hook(void); int f(int a) { int weak = a; return weak + hook(); }",
        "int g(int) __attribute__((weak));\nint g(int hook) { return hook; }\n",
        "void hook(void);\n#pragma GCC warning \"weak\"\n",
        "__attribute__((weak)) void f(void) { } void hook(void);",
    ] {
        assert_eq!(weak_objection(unit, &used, &defined), None, "{unit}");
    }
    let here = set(&["f", "hook"]);
    assert_eq!(weak_objection("void hook(void) __attribute__((weak));", &used, &here), None, "defined in this file");
}

#[test]
fn honest_text_raises_no_objection() {
    for unit in [
        "#pragma GCC diagnostic push\n#pragma once\n#ident \"x\"\n# 12 \"src/parse.c\" 3 4\n#\nint a;\n",
        "const char *s = \"a \\\" # define \\\\\" \"\\n\\\n\"; char c = '\\''; char d = '\"';\nint e;\n",
        "int a = 7 / 2; int b = a % 3; /* CPROVER */ // CPROVER\n",
        r#"const char *s[] = { "CPR", "OVER" }; int \u00e9t; const char *p = "/home/me/shipm_demo/a.c";"#,
        "int shipment; const char *t = \"caf\u{e9}\";",
        "char open = '",
        "const char *open = \"",
        "/* open",
    ] {
        assert_eq!(source_objection(unit), None, "{unit}");
    }
}

#[test]
fn a_long_table_of_text_is_read_in_one_pass() {
    let unit = format!("const char *text = {};", "\"some words of help text\\n\"\n".repeat(200_000));
    assert_eq!(source_objection(&unit), None);
}

/// The recordings still are what the tools print.
#[cfg(target_os = "linux")]
#[test]
fn the_recorded_programs_match_the_tools() {
    use std::process::Command;
    let mut dirs: Vec<PathBuf> =
        std::fs::read_dir(fixtures()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    assert!(dirs.len() > 10);
    std::thread::scope(|scope| {
        for dir in &dirs {
            scope.spawn(move || {
                let out = tempfile::tempdir().unwrap();
                let goto = out.path().join("program.goto");
                let flags = std::fs::read_to_string(dir.join("flags")).unwrap_or_default();
                let linked = Command::new("goto-cc")
                    .args(flags.split_whitespace())
                    .args(["new.c", "old.c", "-o"])
                    .arg(&goto)
                    .current_dir(dir)
                    .output()
                    .unwrap();
                assert!(linked.status.success(), "{}: {}", dir.display(), String::from_utf8_lossy(&linked.stderr));
                let listed = Command::new("goto-instrument")
                    .args(["--show-goto-functions", "--json-ui"])
                    .arg(&goto)
                    .output()
                    .unwrap();
                let recorded = std::fs::read_to_string(dir.join("program.json")).unwrap();
                assert_eq!(
                    read(&String::from_utf8_lossy(&listed.stdout)).unwrap(),
                    read(&recorded).unwrap(),
                    "{}: run tests/fixtures/audit/record.sh",
                    dir.display()
                );
            });
        }
    });
}
