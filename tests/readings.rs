//! Expressions that gcc and the model checker read differently, found in a
//! unit's text. That the two do differ is shown by `tests/attacks/`, which
//! runs both.

use std::time::{Duration, Instant};

use shipm::audit::Readings;
use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;
use shipm::tools::Toolchain;

fn objection(unit: &str) -> Option<String> {
    Readings::read(unit).objection(|| std::iter::once(0..unit.len()).collect())
}

/// `expression` inside a function.
fn says(expression: &str) -> Option<String> {
    objection(&format!("int f(int n)\n{{\n  return {expression};\n}}\n"))
}

#[track_caller]
fn refused(reason: &str, expressions: &[&str]) {
    for expression in expressions {
        let why = says(expression).unwrap_or_else(|| panic!("nothing said about {expression}"));
        assert!(why.contains(reason), "{expression}: {why}");
    }
}

#[track_caller]
fn accepted(expressions: &[&str]) {
    for expression in expressions {
        assert_eq!(says(expression), None, "{expression}");
    }
}

#[test]
fn escapes_beyond_iso_c_are_refused() {
    refused(
        "escape",
        &[r"'\e'", r#""a\Eb"[0]"#, r#""\1234"[0]"#, r#""\18"[0]"#, r"'\08'", r#""\x{41}"[0]"#, r#""\o{101}"[0]"#],
    );
    refused("escape", &[r"L'\e'", r#""\\\e"[1]"#, r#""\u{e9}"[0]"#]);
    accepted(&[r"'\033'", r#""\033[0m"[0]"#, r"'\0'", r#""\0a"[1]"#, r#""\x1b[0m"[0]"#, r#""\\e"[1]"#]);
    accepted(&[r#""\1" "2""#, r"'\''", r#""\"\?\a\b\f\n\r\t\v"[2]"#, r#""\u00e9"[0]"#, "\"\u{e9}\"[0]"]);
}

#[test]
fn wide_characters_are_read_only_where_both_agree() {
    refused("wide or Unicode", &["u'a'", "U'a'", "L'ab'", "L\"\u{e9}\"[0]", "u8\"\u{e9}\"[1]"]);
    refused("wide or Unicode", &["(L\"a\" \"\u{e9}\")[1]", "(\"\u{e9}\" L\"a\")[1]", r#"u"\U0001F600"[0]"#]);
    accepted(&["L'a'", r"L'\n'", r"L'\u00e9'", r"L'\x41'", r"L'\101'", "L\"ab\"[0]", "u\"ab\"[0]", "u8\"ab\"[0]"]);
    // Two strings that are not side by side.
    accepted(&["g(L\"a\", \"\u{e9}\")", "g(L\"a\",g(\"\u{e9}\"))"]);
}

#[test]
fn numbers_are_read_with_their_suffix() {
    refused("a number", &["1.0f32x", "1.0f64x", "1.0w", "1.5f16", "1.0dd", "1'000", "0xff'ff", "1.0bf16"]);
    refused("complex", &["2i", "1.5j", "2.0fi"]);
    accepted(&["0xffdd", "0x1.8p3", "0x1p-70L", "1e+5", "1.5e-3f", "0b101u", "10ULL", "10llu", "0x10UL", "1.0Q"]);
    accepted(&["1.f", ".5", "1.0f32", "017", "0", "1-'0'", "x1.i", "0xeUL"]);
}

#[test]
fn ranges_of_elements_are_refused_and_other_dots_are_not() {
    refused("a range of elements", &["((int[4]){ [0 ... 3] = 6 })[n]", "((int[4]){[0 ...3]=6})[n]"]);
    let unit = "static int t[2][3] = { [0 ... 1] = { 1 } };\nint f(void) { return t[1][0]; }\n";
    assert!(objection(unit).is_some_and(|why| why.contains("a range of elements")));
    let unit = "int g(int n, ...);\nint f(int n) { switch (n) { case 1 ... 3: return g(n, 1); } return 0; }\n";
    assert_eq!(objection(unit), None);
    accepted(&["((int[4]){ [2] = 6, 7 })[n]", "((struct p){ .x = 1, .y = 2 }).x"]);
}

/// `assert` of glibc in GNU C.
#[test]
fn a_choice_between_two_plain_numbers_has_their_type() {
    accepted(&["sizeof ((n > 0) ? 1 : 0)", "sizeof ((n ? c : c) ? 1 : 0)", "sizeof (n ? 1L : 0L)"]);
    accepted(&["sizeof ((g(n, 1), n) ? 1 : 0)", "sizeof ((n = 2) ? 1 : 0)", "({ __typeof__(n ? 2L : 0L) x = 1; x; })"]);
    accepted(&["sizeof(!(n ? c : c))", "sizeof(!((n ? 0 : n - 1) >= 2))", "sizeof(!(0, a))"]);
    refused("?:", &["sizeof (n ? 1 : 0L)", "sizeof (n ? 1 : c)", "sizeof (n ? c : 1)", "sizeof (n ? 'a' : 1)"]);
    refused("?:", &["sizeof (n ? n ? 1 : 0 : c)", "sizeof (n ? c : c ? 1 : 0)", "sizeof (0, n ? 1 : 0)"]);
    refused("?:", &["sizeof (n ? 1 : 0, c)", "sizeof ((n ? 1 : 0) + (n ? c : c))", "sizeof (n ? 1 : 0 ? c : c)"]);
    refused("?:", &["sizeof (!n ? c : c)", "sizeof (n != (n ? c : c) ? c : c)", "sizeof (n ? 1.0 : 2.0)"]);
    refused("?:", &["sizeof (n ? 4294967295 : 4294967295)", "sizeof (n ? 0x1 : 0x0)", "sizeof *(n ? 0 : p)"]);
    refused("?:", &["sizeof(int[(n = 4) ? 2 : 1])", "sizeof ((n) ? 1 : 0)[a[n++]]"]);
}

#[test]
fn what_is_not_evaluated_may_hold_no_choice_and_no_effect() {
    refused("?:", &["sizeof(n ? c : c)", "sizeof(0, a)", "sizeof (n ?: c)", "sizeof *(8 ? (void *)0 : p)"]);
    refused("?:", &["sizeof(a[n++])", "sizeof a[n++]", "sizeof *p++", "sizeof(int[g()])", "sizeof(n = 2)"]);
    refused("?:", &["sizeof a[n <<= 1]", "sizeof a[({ n; })]", "_Alignof(int[n--])", "sizeof(__extension__ (0, a))"]);
    refused("?:", &["({ __typeof__(n ? c : c) x = 1; x; })", "({ __auto_type x = n ? c : c; x; })"]);
    refused("?:", &["sizeof(__builtin_choose_expr(1, n ? c : c, 0))", "({ typeof((0, a)) x = a; x; })"]);
    accepted(&["sizeof(int) ? n++ : 2", "sizeof n + (n ? 1 : 2)", "sizeof(a) / sizeof((a)[0])", "sizeof(struct s)"]);
    accepted(&["sizeof *p", "sizeof p->x.y[1]", "sizeof(g(1, n))", "sizeof(n <= 2)", "sizeof(n == 2) - 1"]);
    accepted(&["g(sizeof n, n++)", "sizeof(int (*)(int, int))", "sizeof((struct p){ 1, 2 })", "sizeof \"a\" \"b\""]);
    accepted(&["({ __typeof__(n++) x = 1; x; })", "({ typeof(g(n ? 1 : 2, 3)) x = 1; x; })"]);
    accepted(&["({ __auto_type x = g(n ? 1 : 2, 3); x; })", "({ auto int x = n ? 1 : 2; x; })"]);
}

#[test]
fn questions_to_the_compiler_are_refused() {
    refused("_Generic", &["_Generic(n, int: 1, default: 2)"]);
    refused("__builtin_constant_p", &["__builtin_constant_p(n)", "__builtin_constant_p(\"a\")"]);
    refused("__builtin_types_compatible_p", &["__builtin_types_compatible_p(int (int), int (const int))"]);
    refused("__builtin_types_compatible_p", &["__builtin_types_compatible_p(typeof(b.x + 0), unsigned long)"]);
    accepted(&["__builtin_constant_p(5 + 1)", "__builtin_types_compatible_p(typeof(a), typeof(&(a)[0]))"]);
    accepted(&["__builtin_types_compatible_p(struct s *, typeof(p->next))"]);
    refused("complex", &["__real__ z", "(int)(double _Complex)n"]);
}

#[test]
fn a_length_that_changes_something_is_refused_in_a_parameter() {
    for length in ["n++", "n = 2", "g()", "(n += 1)", "({ n; })"] {
        let unit = format!("int f(int n, int a[{length}])\n{{\n  return n;\n}}\n");
        assert!(objection(&unit).is_some_and(|why| why.contains("array parameter")), "{length}");
    }
    for length in ["n", "static 4", "n + 1", "sizeof(int)", "", "restrict"] {
        assert_eq!(objection(&format!("int f(int n, int a[{length}])\n{{\n  return a[n++];\n}}\n")), None, "{length}");
    }
}

#[test]
fn only_what_a_function_reaches_counts() {
    let unit = "#define UNUSED\nenum { ESCAPE = '\\e' };\nstatic const char table[] = { [0 ... 3] = 1 };\n\
                static int choose(int n) { return _Generic(n, int: 1); }\nint plain(int n) { return n; }\n\
                int by_table(int n) { return table[n]; }\nint by_call(int n) { return choose(n); }\n\
                int by_enumerator(int n) { return n == ESCAPE; }\n";
    let unit = ParsedUnit::new(unit.into(), Origins::default()).unwrap();
    assert_eq!(unit.read_otherwise("plain"), None);
    for (name, reason) in [("by_table", "a range"), ("by_call", "_Generic"), ("by_enumerator", "escape")] {
        assert!(unit.read_otherwise(name).is_some_and(|why| why.contains(reason)), "{name}");
    }
}

#[test]
fn a_constructor_counts_for_every_function() {
    let unit = "static int mark;\nstatic void __attribute__((constructor)) start(void) { mark = '\\e'; }\n\
                int plain(int n) { return n; }\n";
    let unit = ParsedUnit::new(unit.into(), Origins::default()).unwrap();
    assert!(unit.read_otherwise("plain").is_some_and(|why| why.contains("escape")));
}

/// Text written to keep the reader busy ends in a refusal, and soon.
#[test]
fn nesting_without_end_is_refused_in_time() {
    let started = Instant::now();
    for word in [
        "sizeof ",
        "sizeof -",
        "__auto_type x ",
        "sizeof x.",
        "sizeof(",
        "typeof(",
        "__builtin_constant_p(",
        "[",
        "sizeof(a[",
        "__auto_type x = (",
        "({",
        "}",
        "]",
    ] {
        let _ = objection(&word.repeat(200_000));
    }
    let deep = format!("int f(void) {{ return {}1{}; }}", "sizeof(".repeat(100_000), ")".repeat(100_000));
    assert!(objection(&deep).is_some_and(|why| why.contains("deeper than shipm reads")));
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// An integer constant expression is a constant to both, and gcc is asked
/// which one is: a name can stand for an enumerator or for a variable that
/// hides it.
#[test]
fn what_iso_c_calls_a_constant_may_be_asked_about() {
    let tc = Toolchain::detect().unwrap();
    let says = |body: &str| {
        let unit =
            format!("enum e {{ A = 5 }}; static int g; static const int k = 3;\nint f(int n)\n{{\n  {body}\n}}\n");
        let mut readings = Readings::read(&unit);
        readings.ask(&tc, &unit, &["-std=c11".to_string()], Duration::from_secs(60));
        readings.objection(|| std::iter::once(0..unit.len()).collect())
    };
    for asked in ["A", "A + 1", "(long)A << 3", "sizeof(long)", "sizeof n", "A ? 2 : 3", "__builtin_constant_p(A)"] {
        assert_eq!(says(&format!("return __builtin_constant_p({asked});")), None, "{asked}");
    }
    for asked in ["n", "k", "\"a\"", "A && g", "A * 0 * g", "sizeof(int[n])", "0, A", "1.5 + A", "({ A; })"] {
        let why = says(&format!("return __builtin_constant_p(A) + __builtin_constant_p({asked});"));
        assert!(why.is_some_and(|why| why.contains("__builtin_constant_p")), "{asked}");
    }
    assert!(says("int A = n; return __builtin_constant_p(A);").is_some());
    assert!(says("return __extension__ __builtin_constant_p(A && g);").is_some());
    assert!(says("return __builtin_constant_p(__builtin_constant_p(n));").is_some());
}
