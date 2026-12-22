//! Which attributes a comparison can stand beside, by place and spelling.

use shipm::audit::{attribute_objection, inline_definitions};
use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;

fn unit(text: &str) -> ParsedUnit {
    ParsedUnit::new(text.to_string(), Origins::default()).unwrap()
}

/// Why `f` cannot be compared when both versions are `text`.
fn says(text: &str) -> Option<String> {
    attribute_objection("f", &unit(text), &unit(text))
}

#[track_caller]
fn refused(text: &str, attribute: &str) {
    let said = says(text).unwrap_or_else(|| panic!("let through: {text}"));
    assert!(said.contains(&format!("carries the attribute {attribute},")), "{text}: {said}");
}

#[track_caller]
fn passes(text: &str) {
    assert_eq!(says(text), None, "{text}");
}

const F: &str = "int f(int x) { return x; }\n";

#[test]
fn an_attribute_is_found_wherever_it_stands() {
    refused(&format!("__attribute__((naked)) {F}"), "naked");
    refused("int __attribute__((naked)) f(int x) { return x; }", "naked");
    refused("int f(int x __attribute__((strange))) { return x; }", "strange");
    refused("int f(int x) { __attribute__((strange)) int y = x; return y; }", "strange");
    refused("int f(int x) { if (x) { __attribute__((assume(x > 1))); } return x; }", "assume");
    refused("int f(int x) { goto out; out: __attribute__((strange)); return x; }", "strange");
    // On a declaration before or behind the definition, or in another body.
    refused(&format!("int f(int) __attribute__((naked));\n{F}"), "naked");
    refused(&format!("{F}int f(int) __attribute__((naked));"), "naked");
    refused(&format!("{F}void g(void) {{ extern int f(int) __attribute__((naked)); }}"), "naked");
    refused(&format!("int g(int), f(int) __attribute__((naked));\n{F}"), "naked");
}

#[test]
fn what_a_function_reaches_counts() {
    let through = |head: &str| format!("{head}\nint f(int x) {{ return g(x); }}");
    refused(&through("__attribute__((naked)) static int g(int x) { return x; }"), "naked");
    refused(&through("static int h(int) __attribute__((ms_abi)); static int g(int x) { return h(x); }"), "ms_abi");
    refused("static int n __attribute__((common)); int f(void) { return n; }", "common");
    refused("typedef float t __attribute__((mode(XF))); int f(void) { t x = 1; return x; }", "mode");
    refused(
        "struct a { float n __attribute__((mode(XF))); }; struct b { struct a a; }; int f(struct b b) { return 1; }",
        "mode",
    );
    // The model checker reads a mode in gcc's own spelling of it, which it is
    // given for the short one too, and nowhere between `[[` and `]]`.
    passes("typedef int t __attribute__((__mode__(__DI__))); int f(void) { t x = 1; return x; }");
    passes("typedef int t __attribute__((mode(__word__))); int f(void) { t x = 1; return x; }");
    passes("typedef int t __attribute__((__mode__(DI))); int f(void) { t x = 1; return x; }");
    refused("typedef int t [[gnu::mode(__DI__)]]; int f(void) { t x = 1; return x; }", "mode");
    refused("union __attribute__((strange)) u { int n; }; int f(void) { return sizeof(union u); }", "strange");
    refused("enum __attribute__((strange)) e { ONE = 1 }; int f(void) { return ONE; }", "strange");
    // A constructor's part too: it leaves the function the variables it set.
    let constructor = |body: &str| {
        format!(
            "static int n; static void set(int x) {{ {body} n = x; }}\n\
             __attribute__((constructor)) static void start(void) {{ set(1); }}\nint f(void) {{ return n; }}"
        )
    };
    passes(&constructor(""));
    refused(&constructor("__attribute__((assume(x > 1)));"), "assume");
    // And what it does not reach does not.
    passes(&format!("__attribute__((constructor)) static void start(void) {{ }}\n{F}"));
    passes(&format!("typedef int t __attribute__((mode(DI)));\n__attribute__((naked)) t g(void) {{ return 1; }}\n{F}"));
    // A type is not the function that returns it.
    passes("typedef int t; t g(void) __attribute__((naked)); int f(void) { t x = 1; return x + sizeof(t); }");
}

#[test]
fn an_attribute_is_found_however_it_is_written() {
    refused(&format!("__attribute__((__naked__)) {F}"), "naked");
    refused(&format!("__attribute((naked)) {F}"), "naked");
    refused(&format!("__attribute__(()) __attribute__((,unused,,naked)) {F}"), "naked");
    refused(&format!("[[gnu::naked]] {F}"), "naked");
    refused(&format!("[[ __gnu__ :: __naked__ ]] {F}"), "naked");
    refused(&format!("[[maybe_unused, gnu::naked]] {F}"), "naked");
    refused("_Noreturn int f(int x) { return x; }", "noreturn");
    // gcc knows none of these.
    refused(&format!("__attribute__((__naked)) {F}"), "__naked");
    refused(&format!("__attribute__((__unused)) {F}"), "__unused");
    refused(&format!("[[clang::unused]] {F}"), "clang::unused");
    refused(&format!("[[unused]] {F}"), "unused");
}

#[test]
fn what_an_attribute_is_given_hides_nothing_behind_it() {
    for given in [
        "sizeof(struct { int a[(2)]; })",
        "sizeof(struct { int a; int b __attribute__((unused)); })",
        "__alignof__(int __attribute__((aligned(4))))",
        "(((8)))",
        "sizeof(\"))\")",
        "')' - 33",
    ] {
        refused(&format!("__attribute__((aligned({given}), naked)) {F}"), "naked");
        refused(&format!("[[gnu::aligned({given})]] {F}"), "aligned");
        refused(&format!("[[gnu::cold, gnu::alloc_size({given}), gnu::naked]] {F}"), "naked");
    }
    refused(&format!("__attribute__((aligned(sizeof(struct {{ int a __attribute__((strange)); }})))) {F}"), "strange");
    // The same for a rule that refuses the whole unit.
    let hidden = "__attribute__((aligned(__alignof__(int __attribute__((aligned(4))))), optimize(\"fast-math\")))";
    assert!(unit(&format!("{hidden} {F}")).source.objection().unwrap().contains("fast-math"));
}

#[test]
fn a_promise_is_let_through_where_it_is_known_to_hold() {
    let calls = |head: &str| format!("{head}\nint f(int x) {{ g(x); return x; }}");
    // A function that cannot come back, as its text shows.
    let exits = "void exit(int) __attribute__((__noreturn__)); void puts(const char *);\n";
    let dies = |body: &str| calls(&format!("{exits}__attribute__((noreturn)) static void g(int x) {{ {body} }}"));
    passes(&dies("exit(x);"));
    passes(&dies("if (x) { puts(\"a\"); } exit(1);"));
    passes(&calls(&format!(
        "{exits}_Noreturn static void h(void) {{ exit(1); }} _Noreturn static void g(int x) {{ h(); }}"
    )));
    for body in [
        "",
        "puts(\"a\");",
        "if (x) exit(1);",
        "if (x) return; exit(1);",
        "if (x) goto out; exit(1); out:;",
        "switch (x) case 1: exit(1);",
        "void (*exit)(int) = (void (*)(int))puts; exit(1);",
        "struct s { int a; } exit(1);",
        "g(x);",
    ] {
        refused(&dies(body), "noreturn");
    }
    refused("extern void (*g)(int) __attribute__((noreturn)); int f(int x) { g(x); return x; }", "noreturn");

    // The library's own results.
    passes("void *malloc(unsigned long) __attribute__((__malloc__)); int f(void) { return malloc(1) != 0; }");
    refused(
        "char *strchr(const char *, int) __attribute__((malloc)); int f(char *s) { return strchr(s, 1) != 0; }",
        "malloc",
    );
    refused(
        "__attribute__((malloc)) static void *malloc(int n) { return 0; } int f(void) { return malloc(1) != 0; }",
        "malloc",
    );

    let outside = "void note(const char *) __attribute__((nonnull(1)));\nint f(const char *p) { note(p); return !p; }";
    passes(outside);
    refused("__attribute__((nonnull)) static int g(char *p) { return !p; } int f(char *p) { return g(p); }", "nonnull");
    refused(
        "typedef void fn(char *) __attribute__((nonnull)); int f(char *p) { extern fn g; g(p); return !p; }",
        "nonnull",
    );
    // One version promises more than the other.
    for other in ["nonnull(1, 2)", "nonnull", "unused"] {
        let said = attribute_objection("f", &unit(outside), &unit(&outside.replace("nonnull(1)", other)));
        assert!(said.is_some_and(|why| why.contains("note carries the attribute nonnull, a promise")), "{other}");
    }

    passes("int abs(int) __attribute__((__const__)); int f(int x) { return abs(x); }");
    passes(
        "extern int *__errno_location(void) __attribute__((__const__)); int f(void) { return *__errno_location(); }",
    );
    refused("extern int (*g)(int) __attribute__((pure)); int f(int x) { return g(x); }", "pure");
    refused("typedef int fn(int) __attribute__((const)); int f(int x) { extern fn g; return g(x); }", "const");
}

#[test]
fn everyday_attributes_pass() {
    for attribute in [
        "visibility(\"default\")",
        "__nothrow__ , __leaf__",
        "unused",
        "cold, noinline",
        "always_inline",
        "warn_unused_result",
        "deprecated(\"use g, not f\")",
        "access(read_only, 1)",
        "aligned(16)",
        "no_sanitize(\"undefined\")",
    ] {
        passes(&format!("__attribute__(({attribute})) {F}"));
    }
    passes(&format!("[[nodiscard]] [[gnu::cold]] [[deprecated(\"old\")]] {F}"));
    passes("struct __attribute__((packed, aligned(4))) s { char a; int b; }; int f(struct s s) { return s.b; }");
    passes("static inline __attribute__((gnu_inline)) int f(int x) { return x; }");
    passes("extern inline __attribute__((gnu_inline, always_inline)) int g(int x) { return x; }\nint f(int x) { return g(x); }");
    refused("extern inline __attribute__((gnu_inline, always_inline)) int f(int x) { return x; }", "gnu_inline");
    refused(
        "extern inline __attribute__((gnu_inline)) int g(int x) { return x; }\nint f(int x) { return g(x); }",
        "gnu_inline",
    );
}

#[test]
fn a_declaration_the_parser_cannot_read_counts_by_its_own_name() {
    // glibc's `scandir`, whose label stands before its attributes. The parser
    // takes every word of it for a name.
    let unit = "struct dirent { int n; };\nextern int scandir(const char *__restrict d, struct dirent ***__restrict l, int \
                (*s)(const struct dirent *)) __asm__(\"\" \"scandir64\") __attribute__((__nonnull__(1, 2)));\nint f(struct \
                dirent d) { return d.n; }\n";
    passes(unit);
}

/// Each function of the chain ends by calling the one before it. To follow
/// them by one call each would need a stack as deep as the chain is long.
#[test]
fn a_long_chain_of_functions_that_never_return() {
    let n = 8_000;
    let chain: String = (1..=n).map(|i| format!("void g{i}(void) {{ g{}(); }}\n", i - 1)).collect();
    let unit = format!(
        "_Noreturn void exit(int);\nvoid g0(void) {{ exit(1); }}\n{chain}\
         void g{n}(void) __attribute__((noreturn));\nint f(int x) {{ if (x) g{n}(); return x; }}\n"
    );
    passes(&unit);
    // Now the first one comes back.
    refused(&unit.replacen("{ exit(1); }", "{ }", 1), "noreturn");
}

/// The functions of `text` that leave no definition in the object file, in
/// C and in what gcc had before C99.
fn inline_in(text: &str) -> [Vec<String>; 2] {
    let mut unit = unit(text);
    [false, true].map(|before_c99| {
        unit.gnu89_inline = before_c99;
        inline_definitions(&unit).into_iter().collect()
    })
}

/// Each line was compiled with gcc 13.3, `-std=gnu11` and `-std=gnu89`, and
/// its symbols read with nm A static one nothing calls is left out too, but
/// no other file's can take its place.
#[test]
fn an_inline_definition_is_one_that_gcc_leaves_out() {
    const G: &str = "int g(int x) { return x; }";
    for (before, says, behind, in_c, before_c99) in [
        ("", "", "", false, false),
        ("", "inline", "", true, false),
        ("", "__inline__", "", true, false),
        ("", "__inline", "inline int g(int);", true, false),
        ("", "inline", "int g(int);", false, false),
        ("", "inline", "extern int g(int);", false, false),
        ("", "inline", "extern inline int g(int);", false, false),
        ("extern int g(int);", "inline", "", false, false),
        ("typedef int t; t g(t);", "inline", "", false, false),
        ("inline int g(int);", "", "", false, false),
        ("static int g(int);", "inline", "", false, false),
        ("", "static inline", "", false, false),
        ("", "extern inline", "", false, true),
        ("", "extern __inline", "int g(int);", false, true),
        ("", "extern inline", "inline int g(int);", false, false),
        // A declaration in a body does not count, nor one of something else.
        ("", "inline", "int h(int x) { extern int g(int); return g(x); }", true, false),
        ("struct g;", "inline", "struct g *h(int); int i(int (*g)(int));", true, false),
        ("", "inline", "int h(int); __typeof__(g(1)) __h(int);", true, false),
    ] {
        let text = format!("{before}\n{says} {G}\n{behind}\n");
        let found = inline_in(&text).map(|names| names == ["g"]);
        assert_eq!(found, [in_c, before_c99], "{text}");
    }
}

#[test]
fn a_function_only_there_to_be_inlined_is_no_value() {
    let marks = "__attribute__((__gnu_inline__, __always_inline__))";
    let g = format!("extern __inline __m {marks} g(__m x) {{ return x; }}");
    let text = |f: &str| format!("typedef int __m;\n#pragma GCC push_options\n{g}\n{f}\n");
    let call = text("int f(int x) { return g(x); }");
    passes(&call);
    assert_eq!(inline_in(&call), [Vec::<String>::new(), Vec::new()]);
    // A parameter or a variable can have the name of another one's.
    passes(&text("int f(int x) { return g(x) + x; }"));
    refused(&text("int f(int x) { int (*p)(int) = g; return p(x); }"), "gnu_inline");
    refused(&text("static int (*const p)(int) = g; int f(int x) { return p(x); }"), "gnu_inline");
    let elsewhere =
        "extern inline __attribute__((gnu_inline)) int g(int x __attribute__((always_inline))) { return x; }";
    refused(&format!("{elsewhere} int f(int x) {{ return g(x); }}"), "gnu_inline");
}
