use std::path::Path;

use shipm::cfuncs::functions;
use shipm::ctypes::{classify, global_kind, GlobalKind, Kind, Typedefs};
use shipm::harness::{generate, signature_change, Bounds, Global};
use shipm::model::{CFunction, Unsupported};

fn int(t: &str) -> Kind {
    Kind::Int { c_type: t.into() }
}

fn ptr(elem: &str) -> Kind {
    Kind::Ptr { elem: elem.into() }
}

fn unsupported(t: &str) -> Kind {
    Kind::Unsupported(t.into())
}

#[test]
fn classify_integer_types() {
    for t in [
        "int",
        "unsigned",
        "unsigned int",
        "long long unsigned int",
        "signed char",
        "char",
        "short",
        "_Bool",
        "bool",
        "size_t",
        "ssize_t",
        "uint8_t",
        "int64_t",
        "uint_fast16_t",
        "uintptr_t",
    ] {
        assert_eq!(classify(t), int(t), "{t}");
    }
    assert_eq!(classify("const volatile unsigned long"), int("unsigned long"));
    assert_eq!(classify("enum color"), int("enum color"));
}

#[test]
fn classify_floating_types() {
    assert_eq!(classify("float"), Kind::Float { c_type: "float".into() });
    assert_eq!(classify("const double"), Kind::Float { c_type: "double".into() });
    assert_eq!(classify("long double"), unsupported("long double"));
}

#[test]
fn classify_void() {
    assert_eq!(classify("void"), Kind::Void);
}

#[test]
fn classify_pointers() {
    assert_eq!(classify("const unsigned char *"), ptr("unsigned char"));
    assert_eq!(classify("int *"), ptr("int"));
    assert_eq!(classify("double*"), ptr("double"));
    assert_eq!(classify("const void *"), ptr("void"));
    assert_eq!(classify("struct s *"), unsupported("struct s *"));
    assert_eq!(classify("char ***"), unsupported("char ***"));
}

#[test]
fn classify_cursors() {
    assert_eq!(classify("char **"), Kind::Cursor { elem: "char".into() });
    assert_eq!(classify("const char **"), Kind::Cursor { elem: "char".into() });
    assert_eq!(classify("const uint8_t **"), Kind::Cursor { elem: "uint8_t".into() });
    assert_eq!(classify("struct s **"), unsupported("struct s **"));
}

#[test]
fn classify_struct_by_value_is_a_record() {
    assert_eq!(classify("struct s"), Kind::Record { c_type: "struct s".into() });
    assert_eq!(classify("const union u"), Kind::Record { c_type: "union u".into() });
    assert_eq!(classify("int (*)(int)"), unsupported("int (*)(int)"));
    assert_eq!(classify("my_handle"), unsupported("my_handle"), "unknown names stay unsupported");
}

#[test]
fn typedefs_resolve_through_chains() {
    let types = Typedefs::from_unit(
        "typedef unsigned char __u8;\n\
         typedef __u8 u8;\n\
         typedef struct s s_t;\n\
         typedef enum { RED, GREEN } color_t;\n\
         typedef float real;\n\
         typedef u8 *bytes;\n\
         typedef int (*callback)(int);\n\
         typedef int quad[4];\n",
    )
    .unwrap();
    assert_eq!(types.classify("u8"), int("u8"));
    assert_eq!(types.classify("const u8"), int("u8"));
    assert_eq!(types.classify("color_t"), int("color_t"));
    assert_eq!(types.classify("real"), Kind::Float { c_type: "real".into() });
    assert_eq!(types.classify("u8 *"), ptr("u8"));
    assert_eq!(types.classify("bytes"), ptr("u8"), "the pointer comes from the typedef");
    assert_eq!(types.classify("bytes *"), Kind::Cursor { elem: "u8".into() });
    assert_eq!(types.classify("s_t"), Kind::Record { c_type: "s_t".into() });
    assert_eq!(types.classify("callback"), unsupported("callback"));
    assert_eq!(types.classify("quad"), unsupported("quad"));
}

#[test]
fn typedef_names_give_the_number_type_they_stand_for() {
    // The report reads a value's bytes by this type: u32 is unsigned.
    let types = Typedefs::from_unit(
        "typedef unsigned int __u32;\n\
         typedef __u32 u32;\n\
         typedef long ssz;\n\
         typedef double real;\n\
         typedef u32 *words;\n\
         typedef enum { RED } color_t;\n",
    )
    .unwrap();
    assert_eq!(types.base_type("u32").as_deref(), Some("unsigned int"));
    assert_eq!(types.base_type("const u32").as_deref(), Some("unsigned int"));
    assert_eq!(types.base_type("ssz").as_deref(), Some("long"));
    assert_eq!(types.base_type("real").as_deref(), Some("double"));
    assert_eq!(types.base_type("color_t").as_deref(), Some("enum"));
    assert_eq!(types.base_type("unsigned int"), None, "a built-in type stands for itself");
    assert_eq!(types.base_type("words"), None, "a pointer is no number");
    assert_eq!(types.base_type("u32 *"), None);
}

#[test]
fn global_kinds() {
    let t = Typedefs::default();
    assert_eq!(global_kind("static int counter;", &t), GlobalKind::Tracked);
    assert_eq!(global_kind("int table[4];", &t), GlobalKind::Tracked);
    assert_eq!(global_kind("volatile uint32_t ticks;", &t), GlobalKind::Tracked);
    assert_eq!(global_kind("static const int limit;", &t), GlobalKind::Constant);
    assert_eq!(global_kind("static const char *const names[];", &t), GlobalKind::Constant);
    assert_eq!(global_kind("char *const cursor;", &t), GlobalKind::Constant);
    assert_eq!(global_kind("extern FILE *stderr;", &t), GlobalKind::Unsupported("pointer".into()));
    assert_eq!(global_kind("const char *p;", &t), GlobalKind::Unsupported("pointer".into()));
    assert_eq!(global_kind("int (*hook)(int);", &t), GlobalKind::Unsupported("pointer".into()));
    assert_eq!(global_kind("static struct { int x; } s;", &t), GlobalKind::Unsupported("struct { int x; }".into()));
}

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    std::fs::read_to_string(path).unwrap()
}

fn only_function(src: &str) -> CFunction {
    functions(src).unwrap().remove(0)
}

fn gen(src: &str, globals: &[Global]) -> Result<String, Unsupported> {
    generate(&only_function(src), globals, &Bounds::default(), &Typedefs::default())
}

#[test]
fn records_that_hold_pointers() {
    let t = Typedefs::from_unit(
        "typedef unsigned int u32;\n\
         struct point { int x; int y; };\n\
         struct view { const char *p; u32 n; };\n\
         typedef struct { struct view name; int id; } entry;\n\
         typedef struct { u32 size; struct point corners[4]; } shape;\n\
         typedef char *str_t;\n\
         struct holder { str_t s; };\n\
         struct callback { void (*fn)(int); };\n\
         union either { long n; struct view v; };\n\
         typedef unsigned char mac_t[6];\n\
         struct nic { mac_t addr; };\n\
         struct outer { struct { int a; char *b; } inner; };\n",
    )
    .unwrap();
    assert!(!t.holds_pointer("struct point"));
    assert!(t.holds_pointer("struct view"));
    assert!(t.holds_pointer("entry"), "through a member structure");
    assert!(!t.holds_pointer("shape"), "an array of plain structures");
    assert!(t.holds_pointer("struct holder"), "through a pointer typedef");
    assert!(t.holds_pointer("struct callback"), "a function pointer");
    assert!(t.holds_pointer("union either"));
    assert!(!t.holds_pointer("struct nic"), "an array typedef of bytes");
    assert!(t.holds_pointer("struct outer"), "a structure defined inside another");
    assert!(t.holds_pointer("struct nowhere"), "not defined in the unit: assume it does");
}

#[test]
fn a_changed_parameter_list_is_a_signature_change() {
    // The old copy would be called with the new list: a new parameter, or a
    // wider one, means nothing to it.
    let old = only_function("int scale(int v) { return v * 3; }");
    let added = only_function("int scale(int v, int k) { return v * k; }");
    assert_eq!(
        signature_change(&old, &added).as_deref(),
        Some("signature changed: int scale(int v) became int scale(int v, int k)")
    );
    let widened = only_function("long scale(long v) { return v * 3; }");
    assert_eq!(
        signature_change(&old, &widened).as_deref(),
        Some("signature changed: int scale(int v) became long scale(long v)")
    );
    let none = only_function("int tick() { return 1; }");
    let some = only_function("int tick(int step) { return step; }");
    assert_eq!(
        signature_change(&none, &some).as_deref(),
        Some("signature changed: int tick(void) became int tick(int step)")
    );
}

#[test]
fn names_spacing_and_qualifiers_are_not_a_signature_change() {
    let old = only_function("int count(char *s, unsigned n) { return 0; }");
    let new = only_function("int count(const char* text, unsigned  limit) { return 0; }");
    assert_eq!(signature_change(&old, &new), None);
}

#[test]
fn bounds_defaults() {
    assert_eq!(Bounds::default(), Bounds { unwind: 17, buf_len: 8, max_calls: 8 });
}

#[test]
fn golden_scalar() {
    let out = gen("int add(int a, unsigned b) { return a + b; }", &[]).unwrap();
    assert_eq!(out, golden("harness_scalar.c"));
}

#[test]
fn golden_pointer() {
    let out = gen("int fill(uint8_t *buf, const char *name) { return 0; }", &[]).unwrap();
    assert_eq!(out, golden("harness_pointer.c"));
}

#[test]
fn golden_float() {
    let out = gen("double scale(double x, float k) { return x * k; }", &[]).unwrap();
    assert_eq!(out, golden("harness_float.c"));
}

fn global(name: &str, decl: &str, defined_in_old: bool, defined_in_new: bool) -> Global {
    Global { name: name.into(), decl: decl.into(), defined_in_old, defined_in_new }
}

#[test]
fn golden_global() {
    let globals = [
        global("counter", "static int counter;", true, true),
        global("table", "int table[4];", true, true),
        global("verbose", "extern int verbose;", false, false),
        global("limit", "static const int limit;", true, true),
    ];
    let out = gen("int bump(int a) { return a; }", &globals).unwrap();
    assert_eq!(out, golden("harness_global.c"));
}

#[test]
fn struct_param_is_an_opaque_input() {
    let out = gen("int f(struct s v) { return 0; }", &[]).unwrap();
    // Bytes in, so a counterexample names them as bytes too.
    assert!(out.contains("  SHIPM_INPUT_BUF(unsigned char, shipm_in_0, sizeof(struct s));\n"), "{out}");
    assert!(out.contains("  struct s shipm_rec_0;\n"), "{out}");
    assert!(out.contains("  memcpy(&shipm_rec_0, shipm_in_0, sizeof shipm_rec_0);\n"), "{out}");
    assert!(out.contains("shipm_out_old = f__shipm_old(shipm_rec_0);"), "{out}");
    assert!(out.contains("shipm_out_new = f(shipm_rec_0);"), "{out}");
    assert!(!out.contains("shipm.param."), "a copy passed by value is not an output: {out}");
}

#[test]
fn struct_pointer_and_struct_return_unsupported() {
    assert_eq!(gen("int f(struct s *v) { return 0; }", &[]), Err(Unsupported("parameter v: struct s *".into())));
    assert_eq!(
        gen("struct s f(int a) { struct s v; return v; }", &[]),
        Err(Unsupported("return type struct s".into()))
    );
}

#[test]
fn cursor_with_end_pointer_shares_one_buffer() {
    let out = gen("unsigned dec(const char **p, const char *pe, unsigned a) { return a; }", &[]).unwrap();
    for line in [
        "  SHIPM_INPUT_BUF(char, shipm_buf_0, 8);\n",
        "  const char *shipm_cur_0_old = shipm_buf_0_old;\n",
        "  const char *shipm_cur_0 = shipm_buf_0;\n",
        "  SHIPM_INPUT(unsigned int, shipm_end_1);\n",
        "  SHIPM_ASSUME(shipm_end_1 <= 8);\n",
        "    shipm_out_old = dec__shipm_old(&shipm_cur_0_old, shipm_buf_0_old + shipm_end_1, shipm_in_2);\n",
        "    shipm_out_new = dec(&shipm_cur_0, shipm_buf_0 + shipm_end_1, shipm_in_2);\n",
        "    shipm_at_0_old = SHIPM_OFFSET(shipm_cur_0_old, shipm_buf_0_old, sizeof shipm_buf_0_old);\n",
        "  SHIPM_CHECK(shipm_at_0_old == shipm_at_0, \"shipm.cursor.p\");\n",
        "  SHIPM_CHECK(memcmp(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0) == 0, \"shipm.param.p\");\n",
    ] {
        assert!(out.contains(line), "missing {line:?} in:\n{out}");
    }
    assert!(!out.contains("SHIPM_ASSUME(shipm_buf_0[7] == 0)"), "an end pointer bounds the string: {out}");
}

#[test]
fn cursor_without_end_reads_a_string() {
    let out = gen("int skip(char **s) { return 0; }", &[]).unwrap();
    assert!(out.contains("  SHIPM_ASSUME(shipm_buf_0[7] == 0);\n"), "{out}");
    assert!(out.contains("  char *shipm_cur_0 = shipm_buf_0;\n"), "{out}");
}

#[test]
fn length_parameters_stay_within_their_buffer() {
    let out = gen("int put(char *buffer, unsigned long buffer_size, int v) { return v; }", &[]).unwrap();
    assert!(out.contains("  SHIPM_ASSUME(shipm_in_1 <= 8);\n"), "{out}");
    assert!(!out.contains("SHIPM_ASSUME(shipm_in_2"), "v is not a length: {out}");
    let out = gen("int sum(int n, const int *xs) { return n; }", &[]).unwrap();
    assert!(out.contains("  SHIPM_ASSUME(shipm_in_0 >= 0 && shipm_in_0 <= 8);\n"), "{out}");
    let out = gen("int fib(int n) { return n; }", &[]).unwrap();
    assert!(!out.contains("SHIPM_ASSUME"), "no buffer, so n is not a length: {out}");
}

#[test]
fn pointer_return_unsupported() {
    assert_eq!(gen("char *f(int a) { return 0; }", &[]), Err(Unsupported("return type char *".into())));
}

#[test]
fn variadic_unsupported() {
    assert_eq!(gen("int f(int a, ...) { return a; }", &[]), Err(Unsupported("variadic parameters".into())));
}

#[test]
fn pointer_global_unsupported() {
    let globals = [global("name", "const char *name;", true, true)];
    assert_eq!(gen("int f(int a) { return a; }", &globals), Err(Unsupported("global name: pointer".into())));
}

#[test]
fn void_return_and_void_pointer() {
    let out = gen("void wipe(void *p) { }", &[]).unwrap();
    assert!(out.contains("void wipe__shipm_old(void *p);"));
    assert!(out.contains("SHIPM_INPUT_BUF(unsigned char, shipm_buf_0, 8);"));
    assert!(out.contains("    wipe__shipm_old(shipm_buf_0_old);\n"));
    assert!(!out.contains("shipm_out_old"));
    assert!(!out.contains("\"shipm.return\""));
}

#[test]
fn typedef_parameters_use_their_own_names() {
    let types = Typedefs::from_unit("typedef unsigned char u8;\ntypedef u8 *bytes;\n").unwrap();
    let f = only_function("u8 first(bytes b, u8 n) { return b[0] + n; }");
    let out = generate(&f, &[], &Bounds::default(), &types).unwrap();
    assert!(out.contains("u8 first__shipm_old(bytes b, u8 n);"));
    assert!(out.contains("SHIPM_INPUT_BUF(u8, shipm_buf_0, 8);"));
    assert!(out.contains("SHIPM_INPUT(u8, shipm_in_1);"));
    assert!(out.contains("  u8 shipm_out_old;\n"));
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use shipm::harness::RUNTIME_H;

    const STUBS: &str = "void shipm_stubs_begin(void) {}\nint shipm_calls_equal(void) { return 1; }\n";
    const REPLAY_MAIN: &str = "#define SHIPM_REPLAY_MAIN\n#include \"harness_runtime.h\"\n";
    /// The CBMC flags pinned by the Task 0 spike.
    const CBMC_FLAGS: &[&str] = &[
        "--function",
        "shipm_harness",
        "--unwind",
        "17",
        "--unwinding-assertions",
        "--unwindset",
        "memcmp.0:1025",
        "--bounds-check",
        "--pointer-check",
        "--div-by-zero-check",
        "--signed-overflow-check",
        "--json-ui",
        "--trace",
    ];

    struct Case {
        golden: &'static str,
        new_unit: &'static str,
        old_unit: &'static str,
    }

    const GLOBAL_NEW: &str = "static int counter;\nint table[4];\nextern int verbose;\n\
        static const int limit = 3;\n\
        int bump(int a) { counter = (counter & 255) + (a & 7); table[a & 3] = verbose; \
        return (counter & 1023) + limit; }\n";
    const GLOBAL_OLD: &str = "int counter__shipm_old;\nint table__shipm_old[4];\n\
        extern int verbose__shipm_old;\nstatic const int limit__shipm_old = 3;\n\
        int bump__shipm_old(int a) { counter__shipm_old = (counter__shipm_old & 255) + (a & 7); \
        table__shipm_old[a & 3] = verbose__shipm_old; return (counter__shipm_old & 1023) + limit__shipm_old; }\n";

    const CASES: &[Case] = &[
        Case {
            golden: "harness_scalar.c",
            new_unit: "int add(int a, unsigned b) { return (a & 255) + (int)(b & 255); }\n",
            old_unit: "int add__shipm_old(int a, unsigned b) { return (a & 255) + (int)(b & 255); }\n",
        },
        Case {
            golden: "harness_pointer.c",
            new_unit: "#include <stdint.h>\nint fill(uint8_t *buf, const char *name) { buf[0] = (uint8_t)name[0]; return name[1]; }\n",
            old_unit: "#include <stdint.h>\nint fill__shipm_old(uint8_t *buf, const char *name) { buf[0] = (uint8_t)name[0]; return name[1]; }\n",
        },
        Case {
            golden: "harness_float.c",
            new_unit: "double scale(double x, float k) { return x * k; }\n",
            old_unit: "double scale__shipm_old(double x, float k) { return x * k; }\n",
        },
        Case { golden: "harness_global.c", new_unit: GLOBAL_NEW, old_unit: GLOBAL_OLD },
    ];

    fn golden(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
        fs::read_to_string(path).unwrap()
    }

    /// Writes the runtime, both units (the new one with the harness
    /// appended), the stand-in hooks and the replay driver into `dir`.
    fn lay_out(dir: &Path, new_unit: &str, old_unit: &str, harness: &str) {
        fs::write(dir.join("harness_runtime.h"), RUNTIME_H).unwrap();
        fs::write(dir.join("new.c"), format!("{new_unit}{harness}")).unwrap();
        fs::write(dir.join("old.c"), old_unit).unwrap();
        fs::write(dir.join("stubs.c"), STUBS).unwrap();
        fs::write(dir.join("replay_main.c"), REPLAY_MAIN).unwrap();
    }

    fn run(dir: &Path, program: &str, args: &[&str]) -> std::process::Output {
        let out = Command::new(program).args(args).current_dir(dir).output().unwrap();
        assert!(
            out.status.success(),
            "{program} {args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    #[test]
    fn golden_compiles() {
        for case in CASES {
            let dir = tempfile::tempdir().unwrap();
            lay_out(dir.path(), case.new_unit, case.old_unit, &golden(case.golden));
            // C compilers only ever build the harness for replay.
            run(dir.path(), "cc", &["-fsyntax-only", "-DSHIPM_REPLAY", "new.c"]);
            run(dir.path(), "goto-cc", &["new.c", "old.c", "stubs.c", "-o", "h.goto"]);
        }
    }

    /// Status of each `shipm.*` property CBMC reports for the global case.
    fn cbmc_statuses(new_unit: &str) -> Vec<(String, String)> {
        let dir = tempfile::tempdir().unwrap();
        lay_out(dir.path(), new_unit, GLOBAL_OLD, &golden("harness_global.c"));
        run(dir.path(), "goto-cc", &["new.c", "old.c", "stubs.c", "-o", "h.goto"]);
        let out = Command::new("cbmc").arg("h.goto").args(CBMC_FLAGS).current_dir(dir.path()).output().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let results = json
            .as_array()
            .unwrap()
            .iter()
            .find_map(|m| m.get("result"))
            .expect("cbmc printed no result")
            .as_array()
            .unwrap();
        let mut statuses: Vec<(String, String)> = results
            .iter()
            .filter_map(|r| {
                let d = r["description"].as_str()?;
                d.starts_with("shipm.").then(|| (d.to_string(), r["status"].as_str().unwrap().to_string()))
            })
            .collect();
        statuses.sort();
        statuses
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn identical_copies_hold_every_check() {
        assert_eq!(
            cbmc_statuses(GLOBAL_NEW),
            pairs(&[
                ("shipm.calls", "SUCCESS"),
                ("shipm.global.counter", "SUCCESS"),
                ("shipm.global.table", "SUCCESS"),
                ("shipm.global.verbose", "SUCCESS"),
                ("shipm.return", "SUCCESS"),
            ])
        );
    }

    #[test]
    fn a_changed_global_is_found() {
        let changed = GLOBAL_NEW.replace("(a & 7);", "(a & 7) + 1;");
        assert_eq!(
            cbmc_statuses(&changed),
            pairs(&[
                ("shipm.calls", "SUCCESS"),
                ("shipm.global.counter", "FAILURE"),
                ("shipm.global.table", "SUCCESS"),
                ("shipm.global.verbose", "SUCCESS"),
                ("shipm.return", "FAILURE"),
            ])
        );
    }

    fn replay(new_unit: &str, args: &[&str]) -> String {
        let dir = tempfile::tempdir().unwrap();
        lay_out(dir.path(), new_unit, GLOBAL_OLD, &golden("harness_global.c"));
        run(dir.path(), "cc", &["-DSHIPM_REPLAY", "-o", "replay", "new.c", "old.c", "stubs.c", "replay_main.c"]);
        let out = run(dir.path(), "./replay", args);
        String::from_utf8(out.stdout).unwrap()
    }

    const INPUTS: &[&str] = &[
        "shipm_in_0=03000000",
        "shipm_init_counter=05000000",
        "shipm_init_table=00000000000000000000000000000000",
        "shipm_init_verbose=09000000",
    ];

    fn with_side(side: &str) -> Vec<&str> {
        let mut args = vec![side];
        args.extend_from_slice(INPUTS);
        args
    }

    #[test]
    fn replay_prints_checks_and_values() {
        let out = replay(GLOBAL_NEW, &with_side("both"));
        // counter = 5 + 3 = 8; return 8 + 3 = 11; table[3] = verbose = 9.
        assert!(out.contains("{\"value\":\"return.old\",\"hex\":\"0b000000\"}\n"), "{out}");
        assert!(
            out.contains("{\"value\":\"global.table.new\",\"hex\":\"00000000000000000000000009000000\"}\n"),
            "{out}"
        );
        assert!(out.contains("{\"check\":\"shipm.return\",\"ok\":true}\n"), "{out}");
        assert!(out.contains("{\"check\":\"shipm.global.counter\",\"ok\":true}\n"), "{out}");
        assert!(out.ends_with("{\"stub_used\":false}\n{\"done\":true}\n"), "{out}");

        let changed = replay(&GLOBAL_NEW.replace("(a & 7);", "(a & 7) + 1;"), &with_side("both"));
        assert!(changed.contains("{\"check\":\"shipm.return\",\"ok\":false}\n"), "{changed}");
        assert!(changed.contains("{\"check\":\"shipm.global.counter\",\"ok\":false}\n"), "{changed}");
    }

    #[test]
    fn replay_of_one_side_runs_only_that_copy() {
        let out = replay(GLOBAL_NEW, &with_side("new"));
        assert!(out.contains("\"return.new\""), "{out}");
        assert!(!out.contains("\"return.old\""), "{out}");
        assert!(!out.contains("\"check\""), "checks need both copies: {out}");
    }

    #[test]
    fn replay_reports_a_missing_input() {
        let out = replay(GLOBAL_NEW, &["both", "shipm_in_0=03000000"]);
        assert!(out.contains("{\"missing_input\":\"shipm_init_counter\"}\n"), "{out}");
    }
}
