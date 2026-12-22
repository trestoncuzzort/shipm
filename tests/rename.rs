use std::collections::BTreeSet;

use shipm::rename::{Unit, OLD_SUFFIX};

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn unit(src: &str) -> Unit {
    Unit::parse(src.to_string()).unwrap()
}

#[test]
fn names_used_covers_only_reachable_bodies() {
    let u = unit(
        "int ext(int);\n\
         static int helper(int a) { return ext(a) + limit; }\n\
         int f(int b) { return helper(b) + other(); }\n\
         int g(void) { return rand(); }\n",
    );
    let used = u.names_used("f");
    for name in ["ext", "helper", "other", "a", "b", "limit", "f"] {
        assert!(used.contains(name), "{name} in {used:?}");
    }
    assert!(!used.contains("rand"), "g is not reachable from f");
    assert!(u.names_used("missing").is_empty());
}

#[test]
fn renames_calls_and_definitions() {
    let src = "static int helper(int x);\n\
               static int helper(int x) { return x + 1; }\n\
               int f(int a) { return helper(a) + helper(1); }\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&[])),
        "static int helper__shipm_old(int x);\n\
         static int helper__shipm_old(int x) { return x + 1; }\n\
         int f__shipm_old(int a) { return helper__shipm_old(a) + helper__shipm_old(1); }\n"
    );
}

#[test]
fn leaves_struct_fields_and_types() {
    let src = "struct f { int f; };\n\
               typedef struct f f_t;\n\
               int f(struct f *p) { f_t v = { .f = p->f }; return v.f; }\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&[])),
        "struct f { int f; };\n\
         typedef struct f f_t;\n\
         int f__shipm_old(struct f *p) { f_t v = { .f = p->f }; return v.f; }\n"
    );
}

#[test]
fn renames_only_tracked_globals() {
    let src = "int g;\nint h = 2;\nint f(void) { g++; return g + h; }\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&["g"])),
        "int g__shipm_old;\nint h = 2;\nint f__shipm_old(void) { g__shipm_old++; return g__shipm_old + h; }\n"
    );
}

#[test]
fn extern_functions_not_renamed() {
    let src = "extern int ext(int);\nint f(int a) { return ext(a); }\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&[])),
        "extern int ext(int);\nint f__shipm_old(int a) { return ext(a); }\n"
    );
}

#[test]
fn func_name_keeps_the_original_name() {
    let src = "extern void log_name(const char *);\n\
               int f(void) { log_name(__func__); return sizeof __FUNCTION__; }\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&[])),
        "extern void log_name(const char *);\n\
         int f__shipm_old(void) { log_name(\"f\"); return sizeof \"f\"; }\n"
    );
}

#[test]
fn reachable_follows_static_helpers() {
    let src = "\
static int counter;
static int unused;
extern int shared;
int table[4];
static int leaf(void) { return table[0] + shared; }
static int helper(void) { counter++; return leaf(); }
static int other(void) { return unused; }
int (*hook)(void) = other;
int f(void) { return helper(); }
";
    let reach = unit(src).reachable("f");
    assert_eq!(reach.functions, set(&["f", "helper", "leaf"]));
    assert_eq!(reach.globals, set(&["counter", "shared", "table"]));
}

#[test]
fn reachable_includes_functions_used_as_values() {
    let src = "static int cb(int x) { return x; }\n\
               extern int apply(int (*)(int), int);\n\
               int f(int a) { return apply(cb, a); }\n";
    assert_eq!(unit(src).reachable("f").functions, set(&["cb", "f"]));
}

#[test]
fn reachable_of_unknown_function_is_empty() {
    let reach = unit("int f(void) { return 0; }\n").reachable("nothere");
    assert!(reach.functions.is_empty() && reach.globals.is_empty());
}

#[test]
fn strip_static_only_target() {
    let src = "static int helper(void);\n\
               static inline int f(void);\n\
               static int helper(void) { return 1; }\n\
               static inline int f(void) { return helper(); }\n";
    assert_eq!(
        unit(src).strip_static(&["f"]),
        "static int helper(void);\n\
         int f(void);\n\
         static int helper(void) { return 1; }\n\
         int f(void) { return helper(); }\n"
    );
}

#[test]
fn strip_static_also_for_variables() {
    let src = "static int counter = 1;\nstatic int other;\n";
    assert_eq!(unit(src).strip_static(&["counter"]), "int counter = 1;\nstatic int other;\n");
}

#[test]
fn defined_functions_lists_definitions_only() {
    let src = "int proto(int);\nstatic int s(void) { return 0; }\nint f(void) { return s(); }\n";
    assert_eq!(unit(src).defined_functions(), set(&["f", "s"]));
}

#[test]
fn defined_variables_leaves_out_extern_only_ones() {
    let src = "extern int a;\nint a = 3;\nextern int b;\nstatic int c;\nint d;\nextern int e = 1;\nint f(void) { return b; }\n";
    assert_eq!(unit(src).defined_variables(), set(&["a", "c", "d", "e"]));
}

#[test]
fn file_scope_variables_lists_extern_and_defined() {
    let src = "\
extern int a;
int a = 3;
extern const char *names[], *last;
static struct { int x; } s;
int proto(int);
int (*fp)(int);
typedef int t;
int f(void) { int local = 0; return local; }
";
    let vars = unit(src).file_scope_variables();
    let names: Vec<&str> = vars.keys().map(|s| s.as_str()).collect();
    assert_eq!(names, vec!["a", "fp", "last", "names", "s"]);
    assert_eq!(vars["a"], "int a;", "the definition wins, without its initializer");
    assert_eq!(vars["names"], "extern const char *names[];");
    assert_eq!(vars["last"], "extern const char *last;");
    assert_eq!(vars["fp"], "int (*fp)(int);");
    assert_eq!(vars["s"], "static struct { int x; } s;");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::process::Command;

    use shipm::build::preprocess;
    use shipm::rename::{Unit, OLD_SUFFIX};
    use shipm::tools::Toolchain;

    const OLD: &str = r#"#include <stdio.h>
#include <string.h>
#include <errno.h>
static int counter = 1;
int table[4] = {1, 2, 3, 4};
static int helper(int x) { return x + counter; }
static inline int target(int a) { counter++; return helper(a) + table[a & 3] + (int)strlen(__func__); }
int other(void) { return errno + (stderr != NULL); }
"#;

    /// The old copy of a real preprocessed unit (glibc headers, a static
    /// inline target, static state, `__func__`) links beside the new unit
    /// and both copies run.
    #[test]
    fn renamed_unit_links_beside_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("old.c"), OLD).unwrap();
        fs::write(dir.path().join("new.c"), OLD.replace("helper(a) +", "helper(a) * 2 +")).unwrap();
        let tc = Toolchain::detect().unwrap();
        let cap = std::time::Duration::from_secs(120);
        let old_pp = preprocess(&tc, dir.path(), "old.c", &[], None, cap).unwrap().text;
        let new_pp = preprocess(&tc, dir.path(), "new.c", &[], None, cap).unwrap().text;

        let stripped = Unit::parse(old_pp).unwrap().strip_static(&["target", "counter"]);
        let old_unit = Unit::parse(stripped).unwrap();
        // What the old unit defines, plus what the target reaches.
        let mut rename = old_unit.defined_variables();
        rename.extend(old_unit.reachable("target").globals);
        assert!(!rename.contains("stderr"), "used only by other(), defined by libc");
        let renamed = old_unit.with_suffix(OLD_SUFFIX, &rename);
        assert!(renamed.contains("int target__shipm_old(int a)"));
        assert!(renamed.contains("strlen(\"target\")"));

        fs::write(dir.path().join("old_renamed.c"), &renamed).unwrap();
        let main = "\nint target__shipm_old(int);\n\
                    int main(void) { return target(1) == 14 && target__shipm_old(1) == 11 ? 0 : 1; }\n";
        fs::write(dir.path().join("new_main.c"), new_pp + main).unwrap();

        let build = Command::new("cc")
            .args(["-o", "both", "old_renamed.c", "new_main.c"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
        let run = Command::new(dir.path().join("both")).status().unwrap();
        assert!(run.success(), "old copy should give 11 and new copy 14");
    }
}

/// Review Focus 4: a preprocessed unit of 50,000 lines.
#[test]
#[ignore = "timing: run with cargo test --release --test rename -- --ignored large_unit"]
fn large_unit_under_two_seconds() {
    let n = 5_000;
    let mut src = String::new();
    for i in 0..n {
        let call = if i == 0 { "0".to_string() } else { format!("fn{}(x)", i - 1) };
        // Ten lines per block.
        src.push_str(&format!(
            "typedef struct s{i} {{\n  int a;\n  int f{i};\n}} s{i}_t;\n\
             extern int ext{i}(int, const char *);\nstatic int g{i};\n\
             static int fn{i}(int x)\n{{\n  return x + g{i} + ext{i}(x, \"s\") + {call};\n}}\n"
        ));
    }
    src.push_str(&format!("int root(int x) {{ return fn{}(x); }}\n", n - 1));
    assert!(src.lines().count() > 50_000);

    let start = std::time::Instant::now();
    let unit = Unit::parse(src).unwrap();
    let reach = unit.reachable("root");
    let all_vars: BTreeSet<String> = unit.file_scope_variables().into_keys().collect();
    let out = unit.with_suffix(OLD_SUFFIX, &all_vars);
    let took = start.elapsed();

    assert_eq!(reach.functions.len(), n + 1);
    assert_eq!(reach.globals.len(), n);
    assert!(out.contains("static int fn4999__shipm_old(int x)"));
    assert!(out.contains("g4999__shipm_old + ext4999(x"));
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
}

#[test]
fn a_main_that_ends_without_a_return_is_known() {
    let ends_open = |src: &str| Unit::parse(src.to_string()).unwrap().main_ends_open();
    for open in [
        "int main(void) { step(); }",
        "int main(void) { }",
        "int main(void) { if (step()) return 1; }",
        "int main(void) { do return 1; while (0); }",
        "void *main(void) { step(); }",
    ] {
        assert!(ends_open(open), "{open}");
    }
    for closed in [
        "int main(void) { step(); return 0; }",
        "int main(void) { return step(); /* done */ }",
        "void main(void) { step(); }",
        "int step(void) { }",
        "int main(void);",
    ] {
        assert!(!ends_open(closed), "{closed}");
    }
}

#[test]
fn an_alias_follows_the_function_it_names() {
    // Without this the compiler refuses the unit: the target it names is gone.
    let src = "int f(int a) { return a; }\nint f_v1(int) __attribute__((alias(\"f\")));\n\
               extern int g_v1 __attribute__((__alias__(\"g\"), unused));\n\
               int other(int) __attribute__((section(\"f\"))); const char *s = \"f\";\n";
    assert_eq!(
        unit(src).with_suffix(OLD_SUFFIX, &set(&["g"])),
        "int f__shipm_old(int a) { return a; }\nint f_v1(int) __attribute__((alias(\"f__shipm_old\")));\n\
         extern int g_v1 __attribute__((__alias__(\"g__shipm_old\"), unused));\n\
         int other(int) __attribute__((section(\"f\"))); const char *s = \"f\";\n"
    );
}

#[test]
fn rename_changes_identifiers_and_nothing_else() {
    let unit = "void fail(const char *s);\nint f(int a) { if (!a) fail(\"fail\"); return failed(a); }\n";
    assert_eq!(
        Unit::parse(unit.to_string()).unwrap().rename("fail", "stand_in"),
        "void stand_in(const char *s);\nint f(int a) { if (!a) stand_in(\"fail\"); return failed(a); }\n"
    );
}

/// `#` marks the uses of the variable `N`, or of what hides it in a function:
/// those get the new name. Every other `N` is a tag, a member, a label or an
/// attribute, which C looks up elsewhere.
#[test]
fn every_ordinary_use_of_a_name_is_renamed_and_no_other() {
    let rows = [
        "int f(void) { typedef char N#[3]; N# x, *y; return sizeof(N#) + sizeof N# + _Alignof(N#); }",
        "int f(int a) { typedef char N#; N# x = (N#)a; return (N#)(a) + *(N# *)&x + _Generic(a, N#: 1, N# *: 2, default: 3); }",
        "int f(int a) { __typeof__(N#) x; for (N# i;;) return (N#) & a; }",
        "int f(int a) { return ((N#) - a) * ((N#) + a) + __builtin_types_compatible_p(N#, int); }",
        "struct N { int a; }; int f(struct N *p) { enum N *q; return sizeof(struct N) + p->a + N#; }",
        "struct __attribute__((packed)) N { int a; }; struct\n# 3 \"x.h\"\nN v;",
        "struct s { int N, *M; __typeof__(N#) N[N#]; int N : 3; }; int f(struct s *p) { return p->N + (*p).N + p[N#].N; }",
        "int f(void) { struct s j = { .N = N#, .N.x[N#].N = 2 }, k = { N: N#, id: 2 }; return N# ? N# : N#; }",
        "int f(void) { return __builtin_offsetof(struct s, N) + __builtin_offsetof(s_t, N[N#].N[N#]) + N#; }",
        "int f(void) { return __builtin_offsetof(__typeof__(g(N#, N#)), a.N) + __builtin_offsetof(__typeof__(*(struct N *)0), N); }",
        "int f(void) { return __builtin_offsetof(struct s, a[__builtin_offsetof(struct N, N) + N#].N) + g(1, N#); }",
        "int offsetof(int, int); int f(int a) { return offsetof(a, N#); }",
        "int f(int a) { if (a) goto N; return N#; N: switch (a) { case N#: return a ? N# : 2; } return 1; }",
        "int v __attribute__((N, N(1), aligned(N#))); struct __attribute__((__N, N)) s { int a; } w = { N# };",
        "int f(int a) { __asm__(\"%[N]\" : [N] \"=r\" (N#) : \"0\" (N#)); return a; }",
        "int f(int N#) { enum { M = N# }; return N#; } int g(int a) { enum { N# = 3 }; return a + N#; }",
    ];
    for row in rows {
        let src = format!("int N#;\n{row}\n");
        let renamed = unit(&src.replace('#', "").replace("\n 3 ", "\n# 3 ")).with_suffix("_old", &set(&["N"]));
        let renamed = renamed.replace("f_old", "f").replace("g_old", "g");
        assert_eq!(renamed, src.replace("N#", "N_old"), "{row}");
    }
}

#[test]
fn a_member_in_offsetof_is_no_use_of_the_variable() {
    let u = unit(
        "int wq, at;\n\
         int f(void) { return __builtin_offsetof(struct job, wq); }\n\
         int g(void) { return __builtin_offsetof(struct job, wq[at]); }\n\
         int h(void) { typedef int wq; return (wq)(1); }\n",
    );
    assert_eq!(u.reachable("f").globals, set(&[]));
    assert_eq!(u.reachable("g").globals, set(&["at"]));
    // A type could be the variable: it counts as one.
    assert_eq!(u.reachable("h").globals, set(&["wq"]));
    assert!(!u.names_used("f").contains("wq"));
}

#[test]
fn a_type_that_hides_a_function_is_renamed_with_it() {
    let src = "void exit(int); int f(void) { typedef char exit[3]; struct exit *p; exit x; return sizeof(exit); }";
    assert_eq!(
        unit(src).rename("exit", "bye"),
        "void bye(int); int f(void) { typedef char bye[3]; struct exit *p; bye x; return sizeof(bye); }"
    );
}
