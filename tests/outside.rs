//! What other files see of a file's names, asked of gcc. Linux only: gcc runs
//! in the sandbox.
#![cfg(target_os = "linux")]

use std::time::Duration;

use shipm::facts::outside::Outside;
use shipm::facts::{promises, Index, Version};
use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;
use shipm::tools::Toolchain;

fn unit(text: &str) -> ParsedUnit {
    ParsedUnit::new(text.to_string(), Origins::default()).unwrap()
}

/// What differs between two units, each as a reason says it.
fn between(old: &str, new: &str) -> Vec<String> {
    built(old, new, None)
}

/// The same in a build that says `-fvisibility=`.
fn built(old: &str, new: &str, visibility: Option<&str>) -> Vec<String> {
    let tc = Toolchain::detect().unwrap();
    let outside = Outside::compare(&tc, [&unit(old), &unit(new)], visibility, Duration::from_secs(60));
    assert_eq!(outside.unknown(), None, "{new}");
    outside.iter().flat_map(|(name, found)| found.iter().map(|d| d.sentence(name))).collect()
}

/// Old, new, and what is said of it.
#[rustfmt::skip]
const SEEN: &[(&str, &str, &str)] = &[
    ("int f(int a) { return a; }", "static int f(int a) { return a; }", "f is static in the new version only"),
    ("static int f(int a) { return a; }", "int f(int a) { return a; }", "f is static in the old version only"),
    ("int v;", "static int v;", "v is static in the new version only"),
    ("int v = 1;", "static int v = 1;", "v is static in the new version only"),
    ("static int v[3];", "int v[3];", "v is static in the old version only"),
    ("int v;", "__thread int v;", "each thread has its own v in the new version only"),
    ("extern int v;", "extern _Thread_local int v;", "each thread has its own v in the new version only"),
    ("int f(void) { extern int v; return v; }", "int f(void) { extern __thread int v; return v; }",
     "each thread has its own v in the new version only"),
    ("static __thread int v;", "static int v;", "each thread has its own v in the old version only"),
    ("int f(void) { return 1; }", "int f(void) __asm__(\"g\"); int f(void) { return 1; }",
     "the linker knows f as f in the old version and as g in the new version"),
    ("extern int v;", "extern int v __asm__(\"w\");",
     "the linker knows v as v in the old version and as w in the new version"),
    ("int f(void) { return 1; }", "\n#pragma GCC visibility push(protected)\nint f(void) { return 1; }",
     "to other libraries f has the visibility default in the old version and protected in the new version"),
    ("int v;", "__attribute__((visibility(\"internal\"))) int v;",
     "to other libraries v has the visibility default in the old version and internal in the new version"),
    ("int f(void) { return 1; }", "\n#pragma weak f\nint f(void) { return 1; }",
     "another definition of f can take its place in the new version only"),
    ("int f(void) { return 1; }", "inline int f(void) { return 1; }",
     "the object file holds a definition of f in the old version only"),
    // Types.
    ("typedef unsigned n; n f(void) { return 1; }", "typedef int n; n f(void) { return 1; }",
     "to other files what f returns is unsigned int in the old version and int in the new version"),
    ("typedef short n; void f(int a, n b) { }", "typedef int n; void f(int a, n b) { }",
     "to other files parameter 2 of f is short int in the old version and int in the new version"),
    ("typedef double n; n v;", "typedef _Float64 n; n v;",
     "to other files v is double in the old version and _Float64 in the new version"),
    ("typedef long double n; n v;", "typedef _Float128 n; n v;",
     "to other files v is long double in the old version and _Float128 in the new version"),
    ("typedef _Bool n; n f(void) { return 1; }", "typedef unsigned char n; n f(void) { return 1; }",
     "to other files what f returns is _Bool in the old version and unsigned char in the new version"),
    ("enum e { A }; enum e f(void) { return A; }", "enum e { A, B = -1 }; enum e f(void) { return A; }",
     "to other files what f returns is unsigned int (enum e) in the old version and int (enum e) in the new version"),
    ("enum e { A, B }; int f(enum e a) { return a == B; }", "enum e { B, A }; int f(enum e a) { return a == A; }",
     "to other files parameter 1 of f is A = 0 in the old version and A = 1 in the new version"),
    ("enum e { A = -5 }; enum e v;", "enum e { A = -6 }; enum e v;",
     "to other files v is A = -5 in the old version and A = -6 in the new version"),
    ("typedef unsigned char n; int f(n **a) { return 1; }", "typedef char n; int f(n **a) { return 1; }",
     "to other files parameter 1 of f is unsigned char at [0][0] in the old version and char at [0][0] in the new version"),
    ("struct s { int a; int b; }; struct s v;", "struct s { int b; int a; }; struct s v;",
     "to other files v is a at byte 0 in the old version and b at byte 0 in the new version"),
    ("struct s { int a:3; int b:4; }; struct s v;", "struct s { int a:4; int b:3; }; struct s v;", "to other files v is a at bit 0, 3 bits in"),
    ("struct s { int a; }; struct s v;", "struct s { int a; int b; }; struct s v;",
     "to other files v is no such member in the old version and b at byte 4 in the new version"),
    ("struct s { int a; }; struct s v;", "struct s { int a; } __attribute__((aligned(16))); struct s v;",
     "to other files v is 4 bytes in the old version and 16 bytes in the new version"),
    ("struct s { struct s *next; struct { int x; } in; }; struct s v;", "struct s { struct s *next; struct { unsigned x; } in; }; struct s v;",
     "to other files v is int at .in.x in the old version and unsigned int at .in.x in the new version"),
    ("int v[2][3];", "int v[2][4];", "to other files v is an array up to [1][2] in the old version and an array up to [1][3] in"),
    ("typedef float n; n v;", "typedef float n __attribute__((vector_size(16))); n v;",
     "to other files v is float in the old version and a vector in the new version"),
    ("int (*v)(int);", "int (*v)(char);", "to other files v is int at [0]() in the old version and char at [0]() in the new version"),
    ("_Atomic int v;", "int v;", "to other files v is _Atomic int in the old version and int in the new version"),
    ("typedef unsigned char n; void g(n); void f(void) { g(1); }", "typedef signed char n; void g(n); void f(void) { g(1); }",
     "to other files parameter 1 of g is unsigned char in the old version and signed char in the new version"),
    ("void g(); void f(void) { g(1.0f); }", "void g(float); void f(void) { g(1.0f); }",
     "to other files parameter 1 of g is float, passed without a prototype in the old version and float in the new version"),
    // What an `asm` prints is not gcc's answer.
    ("typedef unsigned n; n f(void) { __asm__(\"\\n\\t.section\\t.debug_info,\\\"\\\"\\n\\t.text\"); return 1; }",
     "typedef int n; n f(void) { __asm__(\"\\n\\t.section\\t.debug_info,\\\"\\\"\\n\\t.text\"); return 1; }",
     "to other files what f returns is unsigned int in the old version and int in the new version"),
];

#[test]
fn what_other_files_see_differently_is_said() {
    for (old, new, said) in SEEN {
        let found = between(old, new);
        assert!(found.iter().any(|s| s.starts_with(said)), "{old}\n{new}\nsaid: {found:?}");
    }
}

#[test]
fn the_builds_own_visibility_counts() {
    let (open, plain) = ("__attribute__((visibility(\"default\"))) int v;", "int v;");
    assert_eq!(between(open, plain), [""; 0]);
    let said = "to other libraries v has the visibility default in the old version and hidden in the new version";
    assert_eq!(built(open, plain, Some("hidden")), [said]);
}

/// Pairs that no other file can tell apart.
#[rustfmt::skip]
const ALIKE: &[(&str, &str)] = &[
    ("int f(int a) { return a; }", "int f(int b); int f(int b) { return b; }"),
    ("static int f(int a) { return a; }", "static int f(int a); int f(int a) { return a; }"),
    ("extern int f(int); int f(int a) { return a; }", "int f(int a) { return a; }"),
    ("typedef unsigned n; n f(n a) { return a; }", "typedef unsigned int m; typedef m n; m f(n a) { return a; }"),
    ("typedef long n; n v;", "typedef long long n; n v;"),
    ("enum e { A }; enum e f(void) { return A; }", "enum e { A, B }; enum e f(void) { return A; }"),
    ("typedef unsigned n; n f(void) { return 1; }", "typedef enum { A } n; n f(void) { return 1; }"),
    ("int f(char *a) { return 1; }", "int f(char const *restrict a) { return 1; }"),
    ("int v;", "int v = 0; int w;"),
    ("int v[] = { 1, 2 };", "int v[] = { 1, 2, 3 };"),
    ("static struct { int a; } v; int f(void) { return v.a; }", "static struct { int a, b; } v; int f(void) { return v.a; }"),
    ("struct s; void f(struct s *a) { }", "struct s { int a; }; void f(struct s *a) { }"),
    ("struct s { int a; struct s *next; }; struct s v;", "typedef struct s t; struct s { int a; t *next; }; t v;"),
    ("int f() { return 1; }", "int f(void) { return 1; }"),
    ("void g(); void f(void) { g(1); }", "void g(int); void f(void) { g(1); }"),
    ("int f(void) { return 1; }", "int f(void) { return 2; }"),
    ("register long top __asm__(\"r15\"); int f(void) { return 1; }", "register long top __asm__(\"r15\"); int f(void); int f(void) { return 1; }"),
];

#[test]
fn what_nobody_can_tell_apart_is_not_said() {
    for (old, new) in ALIKE {
        let mut found = between(old, new);
        found.retain(|s| !s.starts_with("what other files see of top"));
        assert!(found.is_empty(), "{old}\n{new}\nsaid: {found:?}");
    }
}

#[test]
fn declarations_that_do_not_compile_are_unknown() {
    let tc = Toolchain::detect().unwrap();
    let new = unit("int f(void) { return 1; } int v = nothing;");
    let outside = Outside::compare(&tc, [&unit("int f(void) { return 1; }"), &new], None, Duration::from_secs(60));
    assert!(outside.unknown().unwrap().contains("undeclared"), "{:?}", outside.unknown());
}

/// What is said of the promises in what `f` uses.
fn promised(old: &str, new: &str) -> Option<String> {
    let indexes = [old, new].map(Index::read);
    promises::differ("f", [Version { unit: old, index: &indexes[0] }, Version { unit: new, index: &indexes[1] }])
}

#[test]
fn a_promise_only_one_version_makes_is_said() {
    let both_ways = [
        ("void f(int *a, int *b) { }", "void f(int *restrict a, int *b) { }"),
        ("void f(int *restrict a, int *b) { }", "void f(int *a, int *restrict b) { }"),
        ("void f(int *a) { int *p = a; }", "void f(int *a) { int *__restrict p = a; }"),
        ("struct s { int *p; }; void f(struct s a) { }", "struct s { int *__restrict__ p; }; void f(struct s a) { }"),
        ("typedef int t; void f(t *a) { }", "typedef int t __attribute__((__may_alias__)); void f(t *a) { }"),
        ("void g(int *a) { } void f(int *a) { g(a); }", "void g(int *restrict a) { } void f(int *a) { g(a); }"),
        ("static int *p; void f(int *a) { p = a; }", "static int *restrict p; void f(int *a) { p = a; }"),
        (
            "typedef int t __attribute__((may_alias)); void f(char *a) { *(t *)a = 1; *(int *)a = 2; }",
            "typedef int t __attribute__((may_alias)); void f(char *a) { *(int *)a = 1; *(t *)a = 2; }",
        ),
    ];
    for (old, new) in both_ways {
        for (old, new) in [(old, new), (new, old)] {
            let said = promised(old, new).unwrap_or_else(|| panic!("nothing said:\n{old}\n{new}"));
            assert!(said.contains("a promise about pointers"), "{said}");
        }
    }
}

#[test]
fn a_promise_both_versions_make_is_not_said() {
    for (old, new) in [
        ("void f(int *restrict a, int n) { a[0] = n; }", "void f(int *restrict to, int n) { to[0] = n + 0; }"),
        // A prototype promises nothing about the code that calls it.
        (
            "void f(char *a) { a[0] = 0; }",
            "void *memset(void *restrict, int, long); void f(char *a) { memset(a, 0, 1); }",
        ),
        // Nothing `f` uses.
        ("void f(int *a) { }", "void g(int *restrict a) { } void f(int *a) { }"),
        (
            "typedef int t __attribute__((may_alias)); void f(t *a) { a[0] = 1; }",
            "typedef int t __attribute__((may_alias)); void f(t *a) { a[0] = 1 + 0; }",
        ),
    ] {
        assert_eq!(promised(old, new), None, "{old}\n{new}");
    }
}
