use std::collections::BTreeSet;

use shipm::endings::{anywhere, hidden, reached, rewrite, unseen, Ending, Version};
use shipm::names::Tag;
use shipm::rename::Unit;

fn unit(text: &str) -> Unit {
    Unit::parse(text.into()).unwrap()
}

fn names(endings: &[&Ending]) -> Vec<&'static str> {
    endings.iter().map(|e| e.name).collect()
}

/// [`unseen`] for `f` in two units that declare `die` not to return.
fn unseen_in(old: &str, new: &str) -> Option<String> {
    let (old, new) = (unit(old), unit(new));
    let no_return = BTreeSet::from(["die".to_string()]);
    let (old_endings, new_endings) = (reached(&old, "f"), reached(&new, "f"));
    unseen(
        "f",
        &Version { unit: &old, endings: &old_endings, no_return: &no_return },
        &Version { unit: &new, endings: &new_endings, no_return: &no_return },
    )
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
fn two_versions_that_end_by_different_calls_are_not_the_same() {
    let f = |body: &str| {
        format!("void exit(int);\nvoid abort(void);\nvoid die(const char *);\nint f(int x) {{ {body} return x; }}")
    };
    let differ = |old: &str, new: &str| unseen_in(&f(old), &f(new)).is_some();
    assert!(differ("if (x) exit(1);", "if (x) exit(0);"));
    assert!(differ("if (x) exit(1);", "if (x) abort();"));
    assert!(differ("if (x) die(\"no\");", "if (x) exit(1);"));
    assert!(!differ("if (x) exit( 1 );", "if (x != 0) { exit(1); }"), "spacing");
    assert!(!differ("if (x) die(\"no\");", "if (x) die(\"not this\");"), "a message");
    // With an ending in one version only, the model compares it with the
    // other version's return.
    assert!(!differ("", "if (x) exit(1);") && !differ("if (x) exit(1);", ""));
}
