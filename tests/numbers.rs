//! Bytes that are one value to the model checker and several to a program.

use shipm::cbmc::{CbmcResult, Property, Status};
use shipm::model::InputValue;
use shipm::numbers::Numbers;
use shipm::replay::{End, ReplayRun};

fn value(name: &str, hex: &str) -> InputValue {
    InputValue { name: name.into(), bytes_hex: hex.into() }
}

fn run(values: &[(&str, &str)]) -> ReplayRun {
    let values = values.iter().map(|(name, hex)| (name.to_string(), hex.to_string())).collect();
    ReplayRun { end: End::Returned, values, calls: vec![], problems: vec![] }
}

#[test]
fn a_boolean_that_is_true_is_stored_as_one() {
    let mut numbers = Numbers::default();
    numbers.add("shipm_buf_0", "param.p", "_Bool");
    numbers.add("shipm_in_1", "", "bool");
    numbers.add("shipm_in_2", "", "unsigned char");
    let input = |p: &str, b: &str| vec![value("shipm_buf_0", p), value("shipm_in_1", b), value("shipm_in_2", "67")];
    let inputs = [input("00670001", "ff"), input("00020003", "01"), input("00000000", "00")];
    // The first two are one now.
    assert_eq!(numbers.stored(&inputs), [input("00010001", "01"), input("00000000", "00")]);
}

/// Those the model checker proposes, too: the receipt has the bytes that the
/// programs ran on.
#[test]
fn a_proposal_holds_such_booleans_only() {
    let mut numbers = Numbers::default();
    numbers.add("shipm_in_0", "", "_Bool");
    let found = |hex: &str| {
        let property = Property {
            id: "shipm_harness.assertion.1".into(),
            description: "shipm.return".into(),
            function: "shipm_harness".into(),
            status: Status::Failure,
            inputs: vec![value("shipm_in_0", hex), value("shipm_in_1", hex)],
            wrote: Vec::new(),
        };
        CbmcResult { properties: vec![property], timed_out: false }
    };
    let mut stored = found("80");
    numbers.store(&mut stored);
    assert_eq!(stored.properties[0].inputs, [value("shipm_in_0", "01"), value("shipm_in_1", "80")]);
}

#[test]
fn every_nan_is_the_same_one() {
    let mut numbers = Numbers::default();
    numbers.add("shipm_init_g", "global.g", "float");
    numbers.add("shipm_buf_0", "param.p", "double");
    let one = |g: &str, p: &str| numbers.one_nan(run(&[("global.g", g), ("param.p", p), ("global.k", "0100c07f")]));
    let nan = one("0100c07f", "020000000000f8ff000000000000f03f");
    assert_eq!(nan, one("0200c0ff", "000000000000f87f000000000000f03f"));
    assert_eq!(nan.value("global.k"), Some("0100c07f"), "an integer stays");
    // Also what outside code sees in the global during a call.
    let during = |hex: &str| numbers.one_nan(run(&[("during.ext.g", hex), ("during.ext.k", "0100c07f")]));
    assert_eq!(during("0100c07f"), during("0200c0ff"));
    assert_eq!(during("0100c07f").value("during.ext.k"), Some("0100c07f"));
    // Infinity, zero with a sign, and the numbers beside a NaN are what they are.
    for (g, p) in [("0000807f", "000000000000f07f"), ("00000080", "0000000000000080")] {
        assert_eq!(one(g, p), run(&[("global.g", g), ("param.p", p), ("global.k", "0100c07f")]));
    }
    assert_ne!(nan, one("0100c07f", "020000000000f8ff000000000000f0bf"));
}

/// The new version's program chooses what it reports.
#[test]
fn bytes_that_are_no_whole_numbers_stay() {
    let mut numbers = Numbers::default();
    numbers.add("", "global.g", "float");
    for hex in ["", "ff", "ffffff", "zzzzzzzz", "\u{e9}\u{e9}\u{e9}\u{e9}"] {
        assert_eq!(numbers.one_nan(run(&[("global.g", hex)])).value("global.g"), Some(hex));
    }
}
