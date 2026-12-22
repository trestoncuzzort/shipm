//! The audit's rules, on programs goto-instrument really printed.
//!
//! Each folder in `tests/fixtures/audit/` holds the two linked files and the
//! recorded `program.json` (`record.sh` there makes it). They use the plain
//! names; the tag is put into the recording here, as the check puts it into
//! the text it links.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use shipm::audit::{
    before_harness, handed_more, link_objection, objection, read, unseen, Function, Handed, Known, Leads, Names,
    Source, Statement, Variables,
};
use shipm::ctypes::Typedefs;
use shipm::names::{Tag, NEW_SUFFIX, OLD_SUFFIX};
use shipm::rename::Unit;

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
        harness_names: BTreeSet::new(),
        old_assumes: false,
        old_pure: set(&["strlen"]),
        new_pure: set(&["strlen", "bump", "count", "note", "twice", "size"]),
        without_pointers: BTreeSet::new(),
    }
}

/// What the text of a unit says against every function in it.
fn source_objection(unit: &str) -> Option<String> {
    Source::read(unit).objection()
}

/// What the text says about a function `f` that uses `used`, when the old
/// version's unit is `old` and the new one's is `new`.
fn links(old: &str, new: &str, used: &[&str], defined: &[&str]) -> Option<String> {
    let (used, defined) = (set(used), set(defined));
    let (old, new) = (Source::read(old), Source::read(new));
    assert_eq!((old.objection(), new.objection()), (None, None));
    let names = |source| Names { source, used: &used, defined: &defined };
    link_objection(&names(&old), &names(&new))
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
    // `const` and `pure` on functions that keep the promise.
    assert_eq!(says("honest_const", &[]), None);
    // A colour in a string: goto-instrument prints the escape character as
    // it is, in the middle of its JSON.
    let json = std::fs::read_to_string(fixtures().join("control_characters/program.json")).unwrap();
    assert!(json.contains('\u{1b}') && serde_json::from_str::<serde_json::Value>(&json).is_err());
    assert_eq!(says("control_characters", &[]), None);
}

#[test]
fn a_variable_no_comparison_sees_is_named() {
    // The units as they are before the check renames their functions.
    let variables = |file: &str, suffix: &str| {
        let text = std::fs::read_to_string(fixtures().join("leaves_variables_out").join(file)).unwrap();
        let text = text.replace(suffix, "");
        Variables::read(&Unit::parse(text.clone()).unwrap(), &Typedefs::from_unit(&text).unwrap(), "f")
    };
    let (old, new) = (variables("old.c", OLD_SUFFIX), variables("new.c", NEW_SUFFIX));
    let program = program("leaves_variables_out");
    let mut compared = set(&["compared"]);
    // Each one it names is compared from then on, so the next one is named.
    // The function writes through some pointer, so every address it takes
    // counts: `only_compared` too, though nothing writes to it.
    let mut named = Vec::new();
    while let Some(why) = unseen(&program, &known(&[]), &compared, &old, &new) {
        let name = why.split(' ').next().unwrap().to_string();
        let is_changed =
            why.ends_with("may be changed by the new version, and what is in it afterwards is not compared");
        assert_eq!(is_changed, name != "others_can_set", "{why}");
        named.push(name.clone());
        // A static local variable is never compared.
        if !compared.insert(name.clone()) || name == "count" {
            break;
        }
    }
    assert_eq!(named, ["count"]);
    let mut without_locals = program.clone();
    for f in &mut without_locals {
        f.sets.retain(|v| !v.contains("::"));
    }
    let mut named = Vec::new();
    while let Some(why) = unseen(&without_locals, &known(&[]), &compared, &old, &new) {
        let name = why.split(' ').next().unwrap().to_string();
        assert!(compared.insert(name.clone()), "{why}");
        named.push(name);
    }
    named.sort();
    let all = ["in_a_block", "only_compared", "others_can_set", "set_by_pointer", "set_outright", "through_a_cast"];
    assert_eq!(named, all, "neither a constant, nor what nothing can set, nor what is only read");
}

#[test]
fn what_runs_before_the_harness_is_what_a_constructor_reaches() {
    let tag = known(&[]).tag;
    assert_eq!(before_harness(&program("honest_change")), set(&[]));
    let mut program = program("pointer_call_entry");
    assert_eq!(before_harness(&program), set(&[]), "a table that is filled at the start runs nothing");
    // The way goto-cc lists a constructor: called where variables are set.
    let (start, helper, exit) = ("start__shipm_new", "f__shipm_new", "shipm_exit");
    let of = |name: &str| tag.apply(name);
    let mut constructor = program.iter().find(|f| f.name == of(helper)).unwrap().clone();
    (constructor.name, constructor.calls) = (of(start), set(&[&of(exit)]));
    constructor.takes.clear();
    constructor.statements.clear();
    program.push(constructor);
    program.iter_mut().find(|f| f.name == "__CPROVER_initialize").unwrap().calls.insert(of(start));
    assert_eq!(before_harness(&program), set(&[&of(start), &of(exit)]), "exit too, which has no body here");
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

/// After `...`, to a function declared `f()`, and through a pointer; not what
/// a function of the unit is handed, nor what a function no version runs
/// hands over.
#[test]
fn arguments_no_declaration_names_are_seen_at_the_call() {
    let hands_more = program("hands_more");
    assert_eq!(handed_more(&hands_more, &known(&[])), set(&["scan", "trace"]));
    let hands = |name: &str| {
        let name = known(&[]).tag.apply(name);
        hands_more.iter().find(|f| f.name == name).unwrap().hands_more_to.clone()
    };
    let int = Handed::Integer { bits: 32, signed: true };
    assert_eq!(hands("g__shipm_old"), BTreeSet::from([(Some("print".to_string()), vec![int])]));
    assert_eq!(hands("f__shipm_old"), BTreeSet::new(), "a format alone is a named argument");
    assert_eq!(handed_more(&program("honest_change"), &known(&[])), set(&[]));
}

/// Outside code can write what these lead to, so nothing may be left out: a
/// structure around the member that is handed over, a pointer under a cast.
#[test]
fn what_an_argument_leads_to_is_read_from_the_call() {
    let name = known(&[]).tag.apply("f__shipm_new");
    let f = program("hands_pointers").into_iter().find(|f| f.name == name).unwrap();
    // Which kinds there are among all calls to one function.
    let to = |callee: &str| -> BTreeSet<Vec<Leads>> {
        let of_it = f.passes.iter().filter(|p| p.callee.as_deref() == Some(callee));
        of_it.map(|p| p.leads.iter().cloned().collect()).collect()
    };
    let record = |tag: &str| Leads::Record(tag.to_string());
    let expected = [vec![], vec![record("tag-plain")], vec![record("tag-leading")], vec![Leads::Pointer]];
    assert_eq!(to("take"), BTreeSet::from(expected), "numbers and text lead to nothing more");
    assert_eq!(to("call"), BTreeSet::new(), "a function is no memory");
    assert_eq!(to("take_color"), BTreeSet::new(), "an enum has a tag, and is a number");
    assert_eq!(to("take_number"), BTreeSet::from([vec![]]), "an address is one under a cast to a number too");
    let stream = f.passes.iter().find(|p| p.callee.as_deref() == Some("write_to")).unwrap();
    assert_eq!(stream.value_of.as_deref(), Some("stream"));
    assert_eq!(f.passes.iter().filter(|p| p.position != 0).count(), 0);
    assert!(f.casts.iter().any(|c| c.to.is_none()), "an address became a number: {:?}", f.casts);
    assert!(f.casts.iter().any(|c| c.from.contains(&record("tag-leading"))), "{:?}", f.casts);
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
fn only_the_old_version_may_hold_the_checks_own_assumptions() {
    let assumed = |name: &str| {
        let known = Known { old_assumes: true, ..known(&[]) };
        objection(&program(name), &known)
    };
    let new = "f contains an assumption in the new version, which hides paths from the model checker";
    assert_eq!(assumed("assume_false").as_deref(), Some(new));
    assert_eq!(assumed("escaped_label_to_assume").as_deref(), Some(new));
    // Only the old version holds one here.
    assert_eq!(assumed("verifier_assume"), None);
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
fn a_variable_only_the_new_version_defines_here_is_refused() {
    // The old version's own variable, a static one inside it, and one that
    // neither file defines are none of these.
    let program = program("constant_moved_in");
    let initialize = program.iter().find(|f| f.name == "__CPROVER_initialize").unwrap();
    assert!(initialize.sets.contains("rate") && initialize.sets.contains("shared_config"));
    assert!(initialize.sets_to_anything.contains("shared_config") && !initialize.sets_to_anything.contains("rate"));
    refused(
        "constant_moved_in",
        &[],
        "rate is defined in this file in the new version only, and the old version uses one from outside it",
    );
}

#[test]
fn a_function_that_says_const_and_changes_something_is_refused() {
    let program = program("const_that_writes");
    let without = |names: &[&str]| {
        let mut known = known(&["note"]);
        known.new_pure.retain(|n| !names.contains(&n.as_str()));
        objection(&program, &known)
    };
    let refusal = |name: &str, how: &str| {
        Some(format!(
            "{name} is declared const or pure in the new version {how}, so the compiler may leave out calls to it that \
             the model checker makes"
        ))
    };
    assert_eq!(without(&["count", "note"]), refusal("bump", "and may change something"), "it writes through p");
    assert_eq!(without(&["bump", "note"]), refusal("count", "and may change something"), "it counts its calls");
    // Outside code: what it does is not known, so the word must not be new.
    assert_eq!(without(&["bump", "count"]), refusal("note", "only"));
    assert_eq!(without(&["bump", "count", "note"]), None);
    // Nor does it matter when the old version makes no such call: then the
    // call itself is the difference.
    let mut alone = program.clone();
    alone.iter_mut().for_each(|f| assert!(!f.name.ends_with("_old") || f.calls.remove("note")));
    let mut known = known(&["note"]);
    known.new_pure = set(&["note"]);
    assert_eq!(objection(&alone, &known), None);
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

/// `a + a + a ...`: each sum is the first operand of the next.
#[test]
fn a_long_sum_is_read_part_by_part() {
    let depth = 200_000;
    let json = format!(
        r#"[{{"functions": [{{"instructions": [{{"code": {{"id": "code", "sub": [{}{{"id": "symbol"}}{}]}},
            "instructionId": "ASSUME"}}], "isBodyAvailable": true, "name": "f"}}]}}]"#,
        r#"{"id": "+", "namedSub": {"type": {"id": "signedbv", "namedSub": {"width": {"id": "32"}}}}, "sub": ["#
            .repeat(depth),
        r#", {"id": "symbol", "namedSub": {"identifier": {"id": "a"}}}]}"#.repeat(depth)
    );
    assert_eq!(read(&json).unwrap()[0].statements, [Statement::Assume]);
}

/// The same with what a listing has at each level, in the second operand.
#[test]
fn deep_expressions_are_read_part_by_part() {
    let depth = 200_000;
    let json = format!(
        r#"[{{"functions": [{{"instructions": [{{"code": {{"sub": [{{"id": "symbol"}}, {}{{"id": "symbol"}}{}]}},
            "instructionId": "ASSUME"}}], "isBodyAvailable": true, "name": "f"}}]}}]"#,
        r#"{"id": "+", "namedSub": {"type": {"id": "signedbv"}}, "sub": [{"id": "symbol"}, "#.repeat(depth),
        "]}".repeat(depth)
    );
    assert_eq!(read(&json).unwrap()[0].misreads, BTreeSet::new());
}

/// The same in an argument, where casts stand in casts, and in a type.
#[test]
fn deep_arguments_and_types_are_read_part_by_part() {
    let depth = 200_000;
    let read_argument = |open: &str, end: &str, close: &str| {
        let argument = format!("{}{end}{}", open.repeat(depth), close.repeat(depth));
        let json = format!(
            r#"[{{"functions": [{{"instructions": [{{"code": {{"id": "code", "sub": [{{"id": "nil"}},
                {{"id": "symbol", "namedSub": {{"identifier": {{"id": "take"}}}}}},
                {{"id": "arguments", "sub": [{argument}]}}]}},
                "instructionId": "FUNCTION_CALL"}}], "isBodyAvailable": true, "name": "f"}}]}}]"#
        );
        read(&json).unwrap().remove(0)
    };
    let number = r#"{"id": "signedbv"}"#;
    let to_number = format!(r#""namedSub": {{"type": {{"id": "pointer", "sub": [{number}]}}}}"#);
    let variable = format!(r#"{{"id": "symbol", {to_number}}}"#);
    for kind in ["typecast", "+"] {
        let f = read_argument(&format!(r#"{{"id": "{kind}", {to_number}, "sub": ["#), &variable, "]}");
        assert_eq!(f.passes.len(), 1, "{kind}");
        assert_eq!((f.passes.first().unwrap().leads.len(), f.casts.len()), (0, 0), "{kind}");
    }
    // Too deep to be followed, so it counts as one that leads to a pointer.
    let pointers = format!("{}{number}{}", r#"{"id": "pointer", "sub": ["#.repeat(depth), "]}".repeat(depth));
    let json = format!(
        r#"[{{"functions": [{{"instructions": [{{"code": {{"id": "code", "sub": [{{"id": "nil"}}, {{"id": "symbol",
            "namedSub": {{"identifier": {{"id": "take"}}}}}}, {{"id": "arguments", "sub": [{{"id": "symbol",
            "namedSub": {{"type": {pointers}}}}}]}}]}}, "instructionId": "FUNCTION_CALL"}}], "isBodyAvailable": true,
            "name": "f"}}]}}]"#
    );
    assert!(read(&json).unwrap()[0].passes.first().unwrap().leads.contains(&Leads::Pointer));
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
fn a_directive_in_preprocessed_code_is_refused() {
    let reason = |word: &str| {
        format!("a macro in the code prints a #{word} line, which the compiler and the model checker read differently")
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
    let spliced = "the preprocessed code holds a backslash outside a string, which the compiler and the model checker \
                   read differently";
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
    let says = |unit: &str| links("", unit, &["f", "a", "hook"], &["f"]);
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
        // Written so that a reader of declarations could look past the name.
        "__attribute__((weak)) extern int b[] = { 1 }, hook;",
        "__attribute__((weak)) extern int *b = (int[]){ 1 }, hook;",
        "extern int z = 1 ? 2 : 3, hook __attribute__((weak));",
        "extern int (hook[sizeof(int)]) __attribute__((weak));",
        "extern thing_t (hook[sizeof(int)]) __attribute__((weak));",
        "extern struct s (hook[sizeof(int)]) __attribute__((weak));",
        "extern int b, (hook[sizeof(int)]) __attribute__((weak));",
        "extern __typeof__(b) (hook[sizeof(int)]) __attribute__((weak));",
        "alignas(8) extern int (hook[sizeof(int)]) __attribute__((weak));",
        "fn_t (hook) __attribute__((weak));",
        "void (hook)(void) __attribute__((weak));",
        "<:<:gnu::weak:>:> void hook(void);",
        "int f(int a) <% extern int hook __attribute__((weak)); return &hook ? a : 0; }",
        "int f(int a) { if (a) { extern int hook __attribute__((weak)); return !&hook; %> return a; }",
    ] {
        assert_eq!(says(unit).as_deref(), Some(reason), "{unit}");
    }
    for unit in [
        "extern int other __attribute__((weak)); int hook(void);",
        "int hook(void); int f(int a) { int weak = a; return weak + hook(); }",
        "int g(int) __attribute__((weak));\nint g(int hook) { return hook; }\n",
        "void hook(void);\n#pragma GCC warning \"weak\"\n",
        "__attribute__((weak)) void f(void) { } void hook(void);",
        // A parameter that shares a name with one of the function's.
        "extern int other(int a, char *hook) __attribute__((weak));",
        "struct s *make(int hook) { return 0; } extern int other __attribute__((weak));",
    ] {
        assert_eq!(says(unit), None, "{unit}");
    }
    let weak = "void hook(void) __attribute__((weak));";
    assert_eq!(links("", weak, &["f", "hook"], &["f", "hook"]), None, "defined in this file");
    assert_eq!(links(weak, "", &["f", "hook"], &["f"]).as_deref(), Some(reason), "in the old version");
}

#[test]
fn a_name_that_links_to_something_else_is_refused() {
    let used = ["f", "a", "fee"];
    let says = |unit: &str| links("int fee(int);", unit, &used, &["f"]);
    let alias = "fee is an alias of something else in this file, and shipm does not follow what that uses";
    assert_eq!(says("int fee(int) __attribute__((alias(\"cheap\")));").as_deref(), Some(alias));
    assert_eq!(says("[[gnu::alias(\"cheap\")]] int fee(int);").as_deref(), Some(alias));
    let redefined = "#pragma redefine_extname gives fee another name when the program is linked, which the model \
                     checker does not read";
    assert_eq!(says("int fee(int);\n#pragma redefine_extname fee fee_v2\n").as_deref(), Some(redefined));
    assert_eq!(says("#pragma redefine_extname my_fee fee\n").as_deref(), Some(redefined));
    let versioned = "a .symver line in assembly picks the version of fee the program links to, which the model \
                     checker does not read";
    assert_eq!(says("__asm__(\".symver fee, fee@OLD_1.0\");").as_deref(), Some(versioned));
    assert_eq!(says("__asm__(\".sym\" \"ver x,x@@V2; .symver fee,fee@V1\");").as_deref(), Some(versioned));
    let label = "the two versions link fee by different names (an assembler label)";
    assert_eq!(says("int fee(int) asm(\"fee_v2\");").as_deref(), Some(label));
    assert_eq!(
        says("int f(int a) { extern int fee(int) __asm__(\"fee_v2\"); return fee(a); }").as_deref(),
        Some(label)
    );
    let two = |first: &str| format!("extern int fee asm(\"{first}\"), other asm(\"b\");");
    assert_eq!(links(&two("a"), &two("c"), &used, &["f"]).as_deref(), Some(label));
    assert_eq!(links(&two("a"), &two("a"), &used, &["f"]), None);
    // The same label in both versions sends both to one place, as glibc does
    // with sscanf.
    let both = "extern int fee(const char *a, ...) __asm__(\"\" \"__isoc99_fee\") __attribute__((__nothrow__));";
    assert_eq!(links(both, both, &used, &["f"]), None);
    // About other names.
    for unit in [
        "int f_v1(int a) __attribute__((alias(\"f\")));",
        "__asm__(\".symver f,f@V1\"); int f(int a) { return a; }",
        "int f(int a) { if (a) __asm__(\"nop\"); again: __asm__(\"nop\"); return a; }",
        "int f(int a) { register int r __asm__(\"eax\") = a; return r; }",
    ] {
        assert_eq!(says(unit), None, "{unit}");
    }
}

#[test]
fn what_runs_before_main_is_refused() {
    let section = |name: &str| {
        format!(
            "the code puts something in the section {name}, which runs before main, and the model checker does not \
             run it"
        )
    };
    for (unit, name) in [
        ("__attribute__((section(\".init_array\"), used)) static void (*const p)(void) = g;", "init_array"),
        ("static void (*p)(void) __attribute__((__section__(\".in\" \"it\\x5f\" \"array.5\"))) = g;", "init_array.5"),
        ("[[gnu::section(\".preinit_array\")]] void (*p)(void) = g;", "preinit_array"),
        ("void (*p)(void) __attribute__((section(\".ctors.00100\"))) = g;", "ctors.00100"),
        ("void g(void) __attribute__((section(\".init\")));", "init"),
        ("int p __attribute__((section(\".data,\\\"aw\\\"#.init_array\")));", "init_array"),
    ] {
        assert_eq!(source_objection(unit), Some(section(name)), "{unit}");
    }
    let ifunc = "the code picks a function when the program starts (ifunc), which the model checker does not do";
    assert_eq!(source_objection("int g(int) __attribute__((ifunc(\"pick\")));").as_deref(), Some(ifunc));
    let outside = "the file holds assembly outside its functions, which the model checker leaves out";
    for unit in [
        "__asm__(\".globl g\\ng: ret\");",
        "int a; asm (\"nop\");",
        "int g(void) { return 0; } __extension__ __asm__ volatile (\"nop\");",
        "struct s { int a; }; __asm(\".symver a,a@V1\\n.globl g\");",
    ] {
        assert_eq!(source_objection(unit).as_deref(), Some(outside), "{unit}");
    }
}

#[test]
fn assembly_that_acts_where_it_never_runs_is_refused() {
    let reason = "assembly in the code defines a symbol or changes the section, which acts even where it never runs, \
                  and the model checker leaves it out";
    for text in [
        r#".pushsection .init_array,\"aw\"\n.quad g\n.popsection"#,
        "nop; .globl g",
        r"nop\n\t.set g, h",
        "g: ret",
        "g = 5",
        "1: g: ret",
        "/* 1 */ .globl g",
        r"# /*\n.globl g\n# */",
        "{.globl g|nop}",
        "%c0: ret",
        ".sec\" \"tion .init",
        r#"\"a b\": .globl g"#,
        ".include \\\"x.s\\\"",
        ".macro nop\\n.endm",
    ] {
        let unit = format!("void h(void) {{ __asm__ volatile (\"{text}\" : : \"i\"(0)); }}");
        assert_eq!(source_objection(&unit).as_deref(), Some(reason), "{unit}");
    }
    // A label's text goes into the assembly as it is, too.
    assert_eq!(source_objection(r#"int x __asm__("x\n.globl g");"#).as_deref(), Some(reason));
    let writes = "the text of the attribute section in the code can write assembly";
    let unit = r#"int x __attribute__((section(".data\n.globl g")));"#;
    assert_eq!(source_objection(unit).as_deref(), Some(writes));
    let ident = "a #ident line in the code holds an escape, which can write assembly";
    assert_eq!(source_objection("#ident \"x\\\"\\n.globl g\"\n").as_deref(), Some(ident));
    // In place, or in a loop of its own: only the functions it stands in are
    // concerned, and the linked program shows those.
    for text in [
        "",
        "bswap %0",
        r"1: lock; cmpxchg %2, %1\n\tjne 1b",
        r".Lagain%=: dec %0\njnz .Lagain%=",
        ".byte 0x0f, 0x01, 0xd0",
        "movl %%fs:0, %0",
        "rep; stosb",
        "xchgl %%ebx, %1; cpuid; xchgl %%ebx, %1",
        ".p2align 4,,15",
    ] {
        let unit = format!("void h(int a) {{ __asm__ volatile (\"{text}\" : \"=r\"(a) : \"0\"(a)); }}");
        assert_eq!(source_objection(&unit), None, "{unit}");
    }
}

#[test]
fn what_changes_a_computation_is_refused() {
    let order = "the code sets a structure's byte order (scalar_storage_order), which the model checker does not read";
    for unit in [
        "struct __attribute__((scalar_storage_order(\"big-endian\"))) s { int a; };",
        "struct s { int a; } __attribute__((packed, __scalar_storage_order__(\"big-endian\")));",
        "#pragma scalar_storage_order big-endian\n",
    ] {
        assert_eq!(source_objection(unit).as_deref(), Some(order), "{unit}");
    }
    let layout =
        "the code lays a structure out as another compiler does (ms_struct), which the model checker does not \
                  read";
    assert_eq!(source_objection("struct __attribute__((ms_struct)) s { int a; };").as_deref(), Some(layout));
    let decimal = "#pragma STDC FLOAT_CONST_DECIMAL64 is in the code, which the model checker does not read";
    assert_eq!(source_objection("#pragma STDC FLOAT_CONST_DECIMAL64 ON\n").as_deref(), Some(decimal));
    let option = |name: &str| {
        format!(
            "the code sets the compiler option {name}, which can change what it computes, and the model checker does \
             not read it"
        )
    };
    for (unit, name) in [
        ("#pragma GCC optimize(\"O2,fast-math\")\n", "fast-math"),
        ("#pragma GCC optimize \"Ofast\"\n", "Ofast"),
        (
            "__attribute__((optimize(\"O3\", \"-ffinite-math-only\"))) int g(double x) { return x != x; }",
            "-ffinite-math-only",
        ),
    ] {
        assert_eq!(source_objection(unit), Some(option(name)), "{unit}");
    }
    for unit in [
        "#pragma GCC optimize(\"O3\")\n#pragma GCC optimize 2\n#pragma GCC push_options\n",
        "__attribute__((optimize(\"O0\", \"no-tree-vectorize\", \"-fno-inline\"))) void g(void) { }",
        "__attribute__((optimize(3))) void g(void) { }",
        "#pragma scalar_storage_order default\n#pragma pack(push, 1)\n#pragma STDC FP_CONTRACT OFF\n",
        "__attribute__((section(\".text.hot\"), visibility(\"hidden\"))) void g(void) { }",
    ] {
        assert_eq!(source_objection(unit), None, "{unit}");
    }
}

#[test]
fn const_and_pure_are_read_as_attributes_only() {
    let pure = |unit: &str| Source::read(unit).pure();
    assert_eq!(pure("int twice(const int *a) __attribute__((__pure__));"), set(&["int", "twice"]));
    assert_eq!(pure("[[gnu::const]] static int twice(int a) { return a; }"), set(&["static", "int", "twice"]));
    assert_eq!(
        pure("const int *twice(const int a); int pure(int) __attribute__((aligned(sizeof(const int))));"),
        set(&[])
    );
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

#[test]
fn a_machine_option_in_the_code_is_judged_as_the_flag_is() {
    let says = |option: &str| {
        let unit = format!("__attribute__((__target__(\"{option}\"))) int f(int x) {{ return x; }}");
        let (source, used) = (Source::read(&unit), set(&["f", "x"]));
        let names = Names { source: &source, used: &used, defined: &used };
        link_objection(&names, &names)
    };
    for harmless in ["avx2", "avx2,no-fma,sse4.2", "arch=x86-64-v3", "tune=haswell", "fpmath=sse", "default", ""] {
        assert_eq!(says(harmless), None, "{harmless}");
    }
    for (options, named, why) in [
        ("fpmath=387", "fpmath=387", "can change what it computes"),
        ("avx2,no-sse2", "no-sse2", "can change what it computes"),
        ("general-regs-only", "general-regs-only", "can change what it computes"),
        ("tune=native", "tune=native", "stands for the machine"),
        ("no-ieee-fp", "no-ieee-fp", "does not know"),
        (" fma`", "?fma?", "does not know"),
    ] {
        let said = says(options).unwrap_or_default();
        assert!(
            said.starts_with(&format!("the code sets the machine option {named}, ")) && said.contains(why),
            "{said}"
        );
    }
}

#[test]
fn a_pragma_reaches_what_is_declared_while_it_is_in_force() {
    let reaches = |before: &str| {
        let source = Source::read(&format!("{before}\nint f(int x) {{ return x; }}\n"));
        let used = set(&["f"]);
        let names = Names { source: &source, used: &used, defined: &used };
        link_objection(&names, &names).is_some()
    };
    let x87 = "#pragma GCC target(\"fpmath=387\")\n";
    let in_force = |after: &str| reaches(&format!("#pragma GCC push_options\n{x87}{after}"));
    assert!(in_force("") && !in_force("#pragma GCC pop_options") && !in_force("#pragma GCC reset_options"));
    assert!(!in_force("int g(void);\n#pragma GCC pop_options"));
    // Any declaration of it counts, one inside a function too.
    assert!(in_force("int f(int);\n#pragma GCC pop_options"));
    assert!(in_force("void g(void) { int f(int); }\n#pragma GCC pop_options"));
    // gcc ignores a pragma with something behind it, an empty string too.
    for junk in ["pop_options x", "pop_options ;", "pop_options \"\"", "reset_options 1"] {
        assert!(in_force(&format!("#pragma GCC {junk}")), "{junk}");
    }
    assert!(in_force("#pragma GCC push_options x\n#pragma GCC pop_options"), "in doubt it stays");
    // Nothing was pushed, and another option does not end the first.
    assert!(reaches(&format!("{x87}#pragma GCC pop_options")));
    assert!(reaches(&format!("{x87}#pragma GCC target(\"avx2\")")));
    assert!(!reaches("#pragma GCC target(\"avx2\")"));
}
