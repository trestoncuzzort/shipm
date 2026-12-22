//! Arguments after `...`: which calls get a stand-in that names them.

use std::collections::{BTreeMap, BTreeSet};

use shipm::audit::{Function, Handed};
use shipm::behind::{NOTHING_ELSE, OUT_OF_TIME, UNSETTLED};
use shipm::cfuncs::prototypes;
use shipm::model::Outcome;
use shipm::names::Tag;
use shipm::variadic::{hold_back, open_ended, Calls};

const PRINT: &str = "int print(const char *format, ...);\n";

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn tag() -> Tag {
    Tag::of(&["old", "new"])
}

fn integer(bits: usize, signed: bool) -> Handed {
    Handed::Integer { bits, signed }
}

/// A function of the linked program that makes these calls and nothing else.
fn caller(calls: &[(&str, &[Handed])]) -> Function {
    let handed = |(callee, more): &(&str, &[Handed])| (Some(tag().apply(callee)), more.to_vec());
    Function {
        name: "f".into(),
        has_body: true,
        statements: Vec::new(),
        calls: calls.iter().map(|(callee, _)| tag().apply(callee)).collect(),
        gives: calls.iter().map(|(callee, _)| tag().apply(callee)).collect(),
        takes: BTreeSet::new(),
        mentions: BTreeSet::new(),
        sets: BTreeSet::new(),
        sets_to_anything: BTreeSet::new(),
        addresses: BTreeSet::new(),
        stores: false,
        misreads: BTreeSet::new(),
        halves: BTreeSet::new(),
        hands_more_to: calls.iter().filter(|(_, more)| !more.is_empty()).map(handed).collect(),
        passes: BTreeSet::new(),
        casts: BTreeSet::new(),
        records: BTreeSet::new(),
    }
}

/// The new version's text once its calls, in order, hand over `calls`.
fn typed(body: &str, calls: &[(&str, &[Handed])], enums: &[(&str, usize, bool)]) -> (String, Function) {
    let text = format!("{PRINT}{body}");
    let mut found = Calls::find([PRINT, &text], &set(&["print"])).unwrap();
    let enums: BTreeMap<_, _> = enums.iter().map(|(tag, bits, signed)| (tag.to_string(), (*bits, *signed))).collect();
    let mut program = found.read(vec![caller(calls)], &tag(), &enums);
    let out = found.typed(1, &text, &prototypes(&text).unwrap(), &tag()).unwrap();
    (tag().remove(&out).strip_prefix(PRINT).unwrap().to_string(), program.remove(0))
}

#[test]
fn a_call_gets_a_stand_in_with_a_parameter_for_each_argument() {
    let (text, f) =
        typed("int f(int a)\n{\n  return print(\"%d\", a);\n}\n", &[("shipm_call_1_0", &[integer(32, true)])], &[]);
    let declared = "int shipm_with_0_print(const char *shipm_a0, int shipm_a1); ";
    assert_eq!(text, format!("{declared}int f(int a)\n{{\n  return shipm_with_0_print(\"%d\", a);\n}}\n"));
    // The program reads as if nothing had been renamed or handed over.
    assert_eq!((f.calls, f.hands_more_to), (set(&["print"]), BTreeSet::new()));
}

#[test]
fn small_types_are_promoted_and_signs_do_not_tell_calls_apart() {
    let body = "void f(void)\n{\n  print(\"\", a, b, c);\n  print(\"\", a, b, c);\n}\n";
    let small = [integer(16, true), Handed::Float { bits: 32 }, Handed::Enum("tag-e".into())];
    let large = [integer(32, false), Handed::Float { bits: 64 }, integer(32, true)];
    let calls: [(&str, &[Handed]); 2] = [("shipm_call_1_0", &small), ("shipm_call_1_1", &large)];
    let (text, _) = typed(body, &calls, &[("tag-e", 32, false)]);
    assert!(
        text.starts_with("void f(void)") || text.contains("int shipm_a1, double shipm_a2, int shipm_a3); "),
        "{text}"
    );
    assert_eq!(text.matches("  shipm_with_0_print(").count(), 2, "{text}");
    // An enum as large as a `long` is one.
    let (text, _) = typed(body, &calls[..1], &[("tag-e", 64, false)]);
    assert!(text.contains("unsigned long shipm_a3"), "{text}");
}

#[test]
fn what_cannot_be_compared_keeps_the_call_as_it_was() {
    let body = "void f(void)\n{\n  print(\"%p\", a);\n}\n";
    let keeps = |handed: Handed| {
        let (text, f) = typed(body, &[("shipm_call_1_0", std::slice::from_ref(&handed))], &[]);
        assert_eq!(text, body, "{handed:?}");
        assert_eq!(f.hands_more_to, BTreeSet::from([(Some("print".to_string()), vec![handed])]));
    };
    keeps(Handed::Other);
    keeps(Handed::Float { bits: 128 });
    keeps(Handed::Enum("tag-unknown".into()));
    // The linked program shows an array and `(void *)array` alike.
    let array: (&str, &[Handed]) = ("shipm_call_1_0", &[Handed::Array]);
    let (text, _) = typed(body, &[array], &[]);
    assert!(text.contains("const char *shipm_a1"), "{text}");
    let cast = body.replace(", a", ", (void *)a");
    assert_eq!(typed(&cast, &[array], &[]).0, cast);
}

/// The first link's text: every call apart, and no line moved.
#[test]
fn each_call_is_named_for_the_first_link() {
    let text = format!("{PRINT}\nint f(int a)\n{{\n  return print(\"%d\",\n    print(\"\"));\n}}\n");
    let calls = Calls::find([PRINT, &text], &set(&["print"])).unwrap();
    let [old, new] = calls.marked([PRINT, &text], &tag());
    assert_eq!(old, PRINT);
    let declared = "__typeof__(print) shipm_call_1_0; __typeof__(print) shipm_call_1_1; int f(int a)\n";
    let new = tag().remove(&new);
    assert!(new.contains(declared), "{new}");
    assert!(new.contains("shipm_call_1_0(\"%d\",\n    shipm_call_1_1(\"\"))"), "{new}");
    assert_eq!(new.lines().count(), text.lines().count());
}

#[test]
fn a_name_that_may_mean_something_else_is_left_alone() {
    let found = |unit: &str| !Calls::find([unit, unit], &set(&["print"])).unwrap().is_empty();
    assert!(found(&format!("{PRINT}int f(int a) {{ return print(\"%d\", a); }}\n")));
    for unit in [
        // A variable of that name, a value, a call that is not `name(...)`.
        "int f(int (*print)(const char *, ...)) { return print(\"%d\", 1); }\n",
        "int f(int a) { int (*p)(const char *, ...) = print; return p(\"%d\", a) + print(\"\"); }\n",
        "int f(int a) { return (print)(\"%d\", a) + print(\"\"); }\n",
    ] {
        assert!(!found(&format!("{PRINT}{unit}")), "{unit}");
    }
    // It links as something else, as glibc's `scanf` does.
    let labelled = PRINT.replace(");", ") __asm__(\"\" \"__print\");");
    assert!(!found(&format!("{labelled}int f(int a) {{ return print(\"%d\", a); }}\n")));
}

#[test]
fn only_outside_functions_that_return_are_looked_at() {
    let declared =
        prototypes(&format!("{PRINT}int own(int, ...);\nvoid die(const char *, ...);\nint put(int);\n")).unwrap();
    let used = set(&["print", "own", "die", "put", "unseen"]);
    let open = |old: &[_], new: &[_]| open_ended(&used, &set(&["own"]), &set(&["die"]), [old, new]);
    assert_eq!(open(&declared, &declared), set(&["print"]));
    let other = prototypes("int print(const char *);\n").unwrap();
    assert_eq!(open(&other, &declared), set(&[]), "declared another way in the old version");
}

/// Behind a crash both versions share, "no other difference" says as much as
/// `same` does. A finding stands.
#[test]
fn only_an_answer_that_finds_nothing_is_held_back() {
    let why = || "why".to_string();
    let same = Outcome::Same { bounded: true, reason: None };
    assert_eq!(hold_back(same, why()), Outcome::Unknown { reason: why() });
    let both = |reason: &str| Outcome::BothMisbehave {
        inputs: Vec::new(),
        sanitizer: "overflow".into(),
        differences: Vec::new(),
        reason: Some(reason.into()),
    };
    assert_eq!(hold_back(both(NOTHING_ELSE), why()), both(&format!("{UNSETTLED}why")));
    assert_eq!(hold_back(both(OUT_OF_TIME), why()), both(OUT_OF_TIME));
    let finding = Outcome::Conditional { checks: Vec::new(), inputs: Vec::new(), differences: Vec::new() };
    assert_eq!(hold_back(finding.clone(), why()), finding);
}
