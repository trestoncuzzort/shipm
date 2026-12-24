//! What a change does where the search has no inputs (`src/blind.rs`).

use shipm::blind::unseen;
use shipm::harness::Bounds;
use shipm::origin::read_markers;
use shipm::parsed::ParsedUnit;

/// `f`'s parameters, and what stands in front of it.
const HEAD: &str = "extern void sort(char *, int (*)(char, char));\nextern int index(const char *, int);\n\
                    extern void die(const char *) __attribute__((__noreturn__));\nextern int say(const char *);\n\
                    extern void __assert_fail(const char *, const char *, unsigned, const char *);\n\
                    static int up(char a, char b) { return a - b; }\nstatic int down(char a, char b) { return b - a; }\n";

fn unit(params: &str, body: &str) -> ParsedUnit {
    let (text, origins) = read_markers(&format!("{HEAD}int f({params}) {{ {body} }}\n"));
    ParsedUnit::new(text, origins).unwrap()
}

fn between(params: &str, old: &str, new: &str, hit_bound: bool) -> Option<String> {
    unseen("f", &unit(params, old), &unit(params, new), &Bounds::default(), hit_bound)
}

const PARAMS: &str = "char *p, int n, int x";

#[track_caller]
fn told_apart(old: &str, new: &str, why: &str) {
    for (old, new) in [(old, new), (new, old)] {
        let said = between(PARAMS, old, new, false);
        assert!(said.as_ref().is_some_and(|said| said.contains(why)), "{old} | {new}: {said:?}");
    }
}

#[track_caller]
fn alike(old: &str, new: &str) {
    assert_eq!(between(PARAMS, old, new, false), None, "{old} | {new}");
}

#[test]
fn every_way_to_test_for_null() {
    for test in [
        "if (!p) return 1;",
        "if (!(p)) return 1;",
        "if (p == ((void *)0)) return 1;",
        "if (((void *)0) != p) x++;",
        "if (0 == p) return 1;",
        "if ((p) == 0) return 1;",
        "if (p) x++;",
        "while (p) x++;",
        "if (p && *p) x++;",
        "if (x && p) x++;",
        "if (x || p || n) x++;",
        "x = p ? *p : 0;",
        "x = p && *p;",
        "return p && *p;",
    ] {
        told_apart(&format!("{test} return x;"), "return x;", "parameter 1 is a null pointer");
        alike(&format!("{test} return x;"), "if (!p) return 2; return x;");
    }
}

#[test]
fn other_uses_of_a_pointer_test_nothing() {
    for code in [
        "if (!p[0]) return 1;",
        "if (!*p) return 1;",
        "if (*p == 0) return 1;",
        "if (*p && x) x++;",
        "if (p == q) return 1;",
        "say(p);",
        "say((p));",
        "while (*p) p++;",
        "x = a.p ? 1 : 0;",
        "x = p - q;",
    ] {
        alike(code, "return x;");
    }
}

#[test]
fn a_test_for_a_negative_length() {
    told_apart("if (n < 0) return 1; return x;", "return x;", "parameter 2 is negative");
    told_apart("if (n <= 0) return 1; return x;", "if (n == 0) return 1; return x;", "parameter 2 is negative");
    alike("if (n <= 0) return 1; return x;", "if (n < 1) return 1; return x;");
    alike("if (n <= 0) return 1; return x;", "if (!(n > 0)) return 1; return x;");
    // Any other number has all its values, and so has a length on its own.
    alike("if (x < 0) return 1; return x;", "return x;");
    assert_eq!(between("int n", "if (n < 0) return 1; return n;", "return n;", false), None);
    assert_eq!(between("char *p, unsigned n", "if (n < 0) return 1; return n;", "return n;", false), None);
}

#[test]
fn one_limit_written_in_several_ways() {
    for limit in
        ["n > 64", "n >= 65", "64 < n", "65 <= n", "!(n <= 64)", "!(n < 65)", "n > (64)", "n > (unsigned long)0x40UL"]
    {
        alike("return n > 64;", &format!("return {limit};"));
        told_apart("return n > 65;", &format!("return {limit};"), "is past the bounds");
    }
    // Within the bounds, or no comparison.
    alike("return n > 4;", "return n > 5;");
    alike("return x * 16;", "return x << 4;");
    // Without a pointer it takes a loop that is cut short.
    assert_eq!(between("int x", "return x > 64;", "return x >= 66;", false), None);
    assert!(between("int x", "return x > 64;", "return x >= 66;", true).is_some());
}

#[test]
fn texts_no_buffer_holds() {
    told_apart("return say(\"maintainer\");", "return say(\"maintained\");", "texts of 8 characters or more");
    alike("return say(\"maintainer\");", "return say(\"main\" \"tainer\");");
    alike("return say(\"a\");", "return say(\"b\");");
    told_apart("die(\"a\");", "die(\"b\");", "before the program ends");
    let assert = |what: &str| format!("x ? 0 : __assert_fail(\"{what}\", \"src/case.c\", 3, \"f\"); return x;");
    alike(&assert("n > 0 && x"), &assert("x && n > 0"));
    alike(&assert("x"), "return x;");
}

#[test]
fn a_function_that_is_handed_on() {
    told_apart("sort(p, up);", "sort(p, down);", "different functions");
    told_apart("sort(p, up);", "sort(p, &down);", "different functions");
    alike("return up(p[0], p[1]);", "return down(p[1], p[0]);");
    // A variable with the name of a function declared somewhere.
    alike("int index = x; return index;", "return x;");
}

#[test]
fn a_function_of_the_compilers_own() {
    let with = |name: &str| {
        let (text, origins) =
            read_markers(&format!("int {name}(long x) {{ return 0; }}\nint f(int x) {{ return x; }}\n"));
        ParsedUnit::new(text, origins).unwrap()
    };
    let says = |name: &str| unseen("f", &with("other"), &with(name), &Bounds::default(), false);
    for name in ["__popcountdi2", "__divti3", "__fixdfdi", "__mulsc3", "__bswapsi2"] {
        assert!(says(name).is_some_and(|why| why.contains(name)), "{name}");
    }
    for name in ["popcountdi2", "__init", "__read_di2", "__di2"] {
        assert_eq!(says(name), None, "{name}");
    }
}
