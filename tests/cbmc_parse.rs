use std::path::Path;

use shipm::cbmc::{parse_json, type_conflict, InputValue, Property, Status};

#[test]
fn a_type_conflict_reads_as_what_changed() {
    // goto-cc's own words, from a struct that gained a member and a global
    // that went from int to long between the versions.
    let function = "goto-cc failed:   signed int y;\n}\nold.c:2:1: error: conflicting function declarations \
                    'sum__shipm_old'\nold definition in module 'new' file new.c line 11";
    assert_eq!(
        type_conflict(function, "sum").as_deref(),
        Some("signature changed: a type it uses is defined differently in each version")
    );
    let global = "goto-cc failed: old.c:1:1: error: conflicting types for variable 'total__shipm_old'\nold \
                  definition in module 'new' file new.c line 13";
    assert_eq!(type_conflict(global, "add").as_deref(), Some("global total has a different type in each version"));
    assert_eq!(type_conflict("goto-cc failed: new.c:3:1: error: syntax error", "add"), None);
}

fn fixture(name: &str) -> Vec<Property> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cbmc").join(name);
    parse_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn by_description<'a>(props: &'a [Property], description: &str) -> &'a Property {
    props.iter().find(|p| p.description == description).unwrap_or_else(|| panic!("no {description}"))
}

fn input(name: &str, hex: &str) -> InputValue {
    InputValue { name: name.into(), bytes_hex: hex.into() }
}

#[test]
fn parse_same_fixture_no_failures() {
    let props = fixture("same.json");
    let shipm: Vec<&Property> = props.iter().filter(|p| p.description.starts_with("shipm.")).collect();
    assert_eq!(shipm.len(), 4);
    assert!(shipm.iter().all(|p| p.status == Status::Success), "{shipm:?}");
    assert!(shipm.iter().all(|p| p.inputs.is_empty()), "only failures carry inputs");
    // The same overflow fails in both copies: a finding about the old code too.
    let overflow = props.iter().find(|p| p.id == "f__shipm_old.overflow.3").unwrap();
    assert_eq!(overflow.status, Status::Failure);
    assert_eq!(overflow.function, "f__shipm_old");
}

#[test]
fn parse_changed_fixture_return_fails_with_inputs() {
    let props = fixture("changed.json");
    let ret = by_description(&props, "shipm.return");
    assert_eq!(ret.status, Status::Failure);
    assert!(ret.failed());
    assert_eq!(ret.id, "shipm_harness.assertion.1");
    assert_eq!(ret.function, "shipm_harness");
    assert_eq!(
        ret.inputs,
        vec![
            input("shipm_in_0", "05000000"),
            input("shipm_buf_1", "0c80800180010910"),
            input("shipm_init_g", "7e88ffc3"),
            input("shipm_rets_ext", &"00".repeat(32)),
        ],
        "the first value of each input, little-endian; copies and later writes left out"
    );
    assert_eq!(by_description(&props, "shipm.calls").status, Status::Success);
}

#[test]
fn parse_crash_fixture_failure_in_f() {
    let props = fixture("crash.json");
    let crash = props.iter().find(|p| p.id == "f.pointer_dereference.5").unwrap();
    assert_eq!(crash.status, Status::Failure);
    assert_eq!(crash.function, "f");
    assert!(crash.description.contains("pointer outside object bounds"));
    assert!(crash.inputs.iter().any(|i| i.name == "shipm_in_0"));
    let undecided = props.iter().find(|p| p.id == "f.pointer_dereference.6").unwrap();
    assert_eq!(undecided.status, Status::Unknown, "UNKNOWN must never read as SUCCESS");
    assert!(!undecided.failed());
}

fn one_property(id: &str, description: &str, status: &str, trace: &str) -> Property {
    let text = format!(
        r#"[{{"program": "CBMC 6.11.0"}},
            {{"result": [{{"description": "{description}", "property": "{id}",
              "sourceLocation": {{"file": "new.c", "function": "f", "line": "3"}},
              "status": "{status}", "trace": {trace}}}]}},
            {{"cProverStatus": "failure"}}]"#
    );
    parse_json(&text).unwrap().remove(0)
}

#[test]
fn unwinding_property_recognised() {
    let p = one_property("f.unwind.0", "unwinding assertion loop 0", "FAILURE", "[]");
    assert!(p.is_unwinding());
    assert!(p.is_bound());
    let calls = one_property("ext.assertion.1", "shipm.bound.calls", "FAILURE", "[]");
    assert!(!calls.is_unwinding());
    assert!(calls.is_bound());
    let plain = one_property("shipm_harness.assertion.1", "shipm.return", "FAILURE", "[]");
    assert!(!plain.is_bound());
}

#[test]
fn floating_point_and_short_values_become_bytes() {
    let trace = r#"[
        {"stepType": "assignment", "lhs": "shipm_in_0", "hidden": false,
         "value": {"binary": "0011111111110000000000000000000000000000000000000000000000000000",
                   "data": "1.0", "name": "float", "type": "double", "width": 64}},
        {"stepType": "assignment", "lhs": "shipm_in_1", "hidden": false,
         "value": {"binary": "1", "data": "TRUE", "name": "integer", "type": "_Bool", "width": 1}},
        {"stepType": "assignment", "lhs": "shipm_in_0", "hidden": false,
         "value": {"binary": "0000000000000000000000000000000000000000000000000000000000000000",
                   "data": "0.0", "name": "float", "type": "double", "width": 64}}
    ]"#;
    let p = one_property("shipm_harness.assertion.1", "shipm.return", "FAILURE", trace);
    assert_eq!(p.inputs, vec![input("shipm_in_0", "000000000000f03f"), input("shipm_in_1", "01")]);
}

#[test]
fn values_without_bits_are_left_out() {
    let trace = r#"[
        {"stepType": "assignment", "lhs": "shipm_init_p", "hidden": false,
         "value": {"data": "&x", "name": "pointer", "type": "int *"}}
    ]"#;
    let p = one_property("shipm_harness.assertion.1", "shipm.return", "FAILURE", trace);
    assert!(p.inputs.is_empty());
}

#[test]
fn output_without_results_is_an_error() {
    let text = r#"[{"program": "CBMC 6.11.0"},
        {"messageText": "conversion error: out of memory", "messageType": "ERROR"},
        {"cProverStatus": "error"}]"#;
    let err = parse_json(text).unwrap_err().to_string();
    assert!(err.contains("out of memory"), "{err}");
}
