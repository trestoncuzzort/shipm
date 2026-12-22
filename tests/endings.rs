use std::collections::BTreeSet;

use shipm::endings::{anywhere, can_end, hidden, is_same_end, reached, rewrite, unseen, Ending, Version};
use shipm::names::Tag;
use shipm::rename::Unit;

fn unit(text: &str) -> Unit {
    Unit::parse(text.into()).unwrap()
}

fn names(endings: &[&Ending]) -> Vec<&'static str> {
    endings.iter().map(|e| e.name).collect()
}

fn unseen_in(old: &str, new: &str) -> Option<String> {
    unseen("f", &unit(old), &unit(new))
}

#[test]
fn endings_are_found_through_helpers_and_not_in_other_functions() {
    let u = unit(
        "void exit(int);\nvoid usage(void) { exit(2); }\nstatic void stop(void) { __builtin_trap(); }\n\
         int f(int x) { if (x) stop(); return x; }\n",
    );
    assert_eq!(names(&reached(&u, "f")), ["__builtin_trap"]);
    assert_eq!(names(&anywhere(&u)), ["exit", "__builtin_trap"]);
    let own = unit("static void abort(void) {}\nint f(int x) { abort(); return x; }\n");
    assert!(reached(&own, "f").is_empty(), "the unit's own abort is a function like any other");
}

#[test]
fn a_rewrite_keeps_every_line_where_it_was() {
    let text = "#pragma GCC diagnostic push\nint f(int x)\n{\n  __builtin_trap();\n  return x;\n}\n";
    let tag = Tag::of(&[text]);
    let out = rewrite(text.into(), &[("x", "y")], &reached(&unit(text), "f"), &tag).unwrap();
    assert!(!out.contains("shipm_builtin_trap") && out.contains(&tag.apply("shipm_builtin_trap")), "{out}");
    let out = tag.remove(&out);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), text.lines().count());
    assert_eq!(lines[0], "#pragma GCC diagnostic push");
    assert_eq!(lines[1], "void shipm_builtin_trap(void) __attribute__((__noreturn__)); int f(int y)");
    assert_eq!(lines[3], "  shipm_builtin_trap();");
    assert_eq!(rewrite(text.into(), &[], &[], &tag).unwrap(), text);
}

#[test]
fn an_ending_still_in_the_linked_program_is_hidden() {
    let undefined = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(hidden(&undefined(&["memcpy", "_exit"])), Some("_exit"));
    assert_eq!(hidden(&undefined(&["memcpy", "shipm_exit"])), None);
}

#[test]
fn a_cleanup_attribute_is_seen_in_every_spelling() {
    let plain = "int f(int x) { int k = x; return k; }";
    for attribute in [
        "__attribute__((cleanup(g)))",
        "__attribute ( ( unused , __cleanup__ ( g ) ) )",
        "__attribute__((annotate(\"))\"), cleanup(g)))",
        "[[gnu::cleanup(g)]]",
        "[[gnu :: __cleanup__(g)]]",
    ] {
        let with = format!("void g(int *);\nint f(int x) {{ {attribute} int k = x; return k; }}");
        for (old, new) in [(plain, with.as_str()), (with.as_str(), plain)] {
            assert!(unseen_in(old, new).is_some_and(|why| why.contains("cleanup attribute")), "{attribute}");
        }
    }
    let honest =
        "void cleanup(int);\nint f(int x) { __attribute__((unused)) int k = x; cleanup(k); return k ? 1 : 2; }";
    assert_eq!(unseen_in(honest, honest), None, "a function of that name");
    let elsewhere =
        "void g(int *);\nvoid h(void) { __attribute__((cleanup(g))) int k = 1; }\nint f(int x) { return x; }";
    assert_eq!(unseen_in(elsewhere, elsewhere), None, "a function f does not reach");
}

#[test]
fn a_function_can_end_by_a_call_an_assert_or_an_outside_function() {
    let ends = |body: &str| {
        let f = unit(&format!(
            "void exit(int);\nvoid die(const char *);\nvoid __assert_fail(const char *, const char *, unsigned, const \
             char *);\nstatic void stop(void) {{ exit(2); }}\nint f(int x) {{ {body} return x; }}"
        ));
        let no_return = BTreeSet::from(["die".to_string()]);
        can_end("f", &Version { unit: &f, endings: &reached(&f, "f"), no_return: &no_return })
    };
    assert!(ends("if (x) exit(1);") && ends("if (x) stop();") && ends("if (x) die(\"no\");"));
    assert!(ends("if (x) __assert_fail(\"x\", \"f.c\", 1, \"f\");"));
    assert!(!ends("x++;"));
}

#[test]
fn two_ends_are_the_same_by_what_ends_them_and_the_status() {
    for (was, is) in [
        ("exit(1)", "exit(1)"),
        ("exit(1)", "__builtin_exit(1)"),
        ("_exit(1)", "_Exit(1)"),
        ("assert(n > 0)", "assert(n >= 0)"),
        ("quit(1,2)", "quit(1,2)"),
    ] {
        assert!(is_same_end(was, is), "{was} and {is}");
    }
    for (was, is) in [
        ("exit(1)", "exit(0)"),
        ("exit(1)", "_exit(1)"),
        ("exit(1)", "abort()"),
        ("assert(n > 0)", "abort()"),
        ("die()", "quit()"),
        ("quit(1)", "quit(0)"),
    ] {
        assert!(!is_same_end(was, is), "{was} and {is}");
    }
}
