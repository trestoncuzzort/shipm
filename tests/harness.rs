use std::path::{Path, PathBuf};

use shipm::cfuncs::functions;
use shipm::ctypes::{classify, global_kind, GlobalKind, Kind, Typedefs};
use shipm::harness::{signature_change, with_names_of, Bounds, Global, Plan};
use shipm::model::{CFunction, Unsupported};
use shipm::replay::Side;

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

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name)
}

/// Compares `text` with a golden file. With SHIPM_UPDATE_GOLDEN set, writes
/// the file instead: read the diff before you commit it.
fn assert_golden(name: &str, text: &str) {
    if std::env::var_os("SHIPM_UPDATE_GOLDEN").is_some() {
        std::fs::write(golden_path(name), text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(golden_path(name)).unwrap(), "{name}");
}

fn only_function(src: &str) -> CFunction {
    functions(src).unwrap().remove(0)
}

fn plan(src: &str, globals: &[Global]) -> Result<Plan, Unsupported> {
    Plan::new(&only_function(src), globals, &Bounds::default(), &Typedefs::default())
}

/// The model checker's text for a function that always returns.
fn gen(src: &str, globals: &[Global]) -> Result<String, Unsupported> {
    plan(src, globals).map(|p| p.model(false))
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

const SCALAR: &str = "int add(int a, unsigned b) { return a + b; }";
const POINTER: &str = "int fill(uint8_t *buf, const char *name) { return 0; }";
const FLOAT: &str = "double scale(double x, float k) { return x * k; }";

#[test]
fn golden_model() {
    for (name, src) in [("scalar", SCALAR), ("pointer", POINTER), ("float", FLOAT)] {
        assert_golden(&format!("harness_{name}.c"), &gen(src, &[]).unwrap());
    }
}

#[test]
fn golden_replay() {
    for (name, src) in [("scalar", SCALAR), ("pointer", POINTER), ("float", FLOAT)] {
        assert_golden(&format!("replay_{name}.c"), &plan(src, &[]).unwrap().replay(Side::New));
    }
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
    let plan = plan("int bump(int a) { return a; }", &globals).unwrap();
    assert_golden("harness_global.c", &plan.model(false));
    assert_golden("replay_global_old.c", &plan.replay(Side::Old));
    assert_golden("replay_global_new.c", &plan.replay(Side::New));
}

#[test]
fn golden_ends() {
    // A function that can end its run: the model runs the copies in either
    // order.
    assert_golden("harness_ends.c", &plan(SCALAR, &[]).unwrap().model(true));
}

#[test]
fn a_replay_runs_one_version() {
    let plan = plan(SCALAR, &[]).unwrap();
    let (old, new) = (plan.replay(Side::Old), plan.replay(Side::New));
    assert!(old.contains(" = add__shipm_old(shipm_in_0, shipm_in_1);\n"), "{old}");
    assert!(!old.contains("__shipm_new"), "the old program never names the new version: {old}");
    assert!(new.contains(" = add__shipm_new(shipm_in_0, shipm_in_1);\n") && !new.contains("__shipm_old"), "{new}");
}

#[test]
fn a_renamed_parameter_goes_by_one_name_in_both_programs() {
    let old = only_function("int count(const char *s, int n) { return 0; }");
    let new = only_function("int count(char *text, int limit) { return 0; }");
    let old = with_names_of(&old, &new);
    assert_eq!(old.params[0].type_text, "const char *", "its types stay its own");
    let text = |f: &CFunction, side| Plan::new(f, &[], &Bounds::default(), &Typedefs::default()).unwrap().replay(side);
    for text in [text(&old, Side::Old), text(&new, Side::New)] {
        assert!(text.contains("shipm_report_value(\"param.text\", "), "{text}");
    }
}

#[test]
fn generated_text_needs_no_preprocessor() {
    // It is appended to a unit that is never preprocessed again.
    let globals = [global("counter", "static int counter;", true, true)];
    let plan =
        plan("int f(struct s v, const char **p, const char *pe, double *d, int n) { return 0; }", &globals).unwrap();
    for text in [plan.model(false), plan.model(true), plan.replay(Side::Old), plan.replay(Side::New)] {
        // What CBMC reads itself, behind the preprocessor.
        let text: String = text.lines().filter(|line| !line.starts_with("#pragma CPROVER ")).collect();
        assert!(!text.contains('#') && !text.contains("NULL") && !text.contains("SHIPM_"), "{text}");
    }
}

#[test]
fn struct_param_is_an_opaque_input() {
    let out = gen("int f(struct s v) { return 0; }", &[]).unwrap();
    // Bytes in, so a counterexample names them as bytes too.
    assert!(out.contains("  unsigned char shipm_in_0[sizeof(struct s)];\n"), "{out}");
    assert!(out.contains("  struct s shipm_rec_0;\n"), "{out}");
    assert!(out.contains("  memcpy(&shipm_rec_0, shipm_in_0, sizeof shipm_rec_0);\n"), "{out}");
    assert!(out.contains("shipm_out_old = f__shipm_old(shipm_rec_0);"), "{out}");
    assert!(out.contains("shipm_out_new = f__shipm_new(shipm_rec_0);"), "{out}");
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
        "  char shipm_buf_0[8];\n",
        "  const char *shipm_cur_0_old = shipm_buf_0_old;\n",
        "  const char *shipm_cur_0 = shipm_buf_0;\n",
        "  unsigned int shipm_end_1;\n",
        "  __CPROVER_assume(shipm_end_1 <= 8);\n",
        "  shipm_out_old = dec__shipm_old(&shipm_cur_0_old, shipm_buf_0_old + shipm_end_1, shipm_in_2);\n",
        "  shipm_out_new = dec__shipm_new(&shipm_cur_0, shipm_buf_0 + shipm_end_1, shipm_in_2);\n",
        "  shipm_at_0_old = __CPROVER_same_object(shipm_cur_0_old, shipm_buf_0_old) ",
        "  __CPROVER_assert(shipm_at_0_old == shipm_at_0, \"shipm.cursor.p\");\n",
        "  __CPROVER_assert(memcmp(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0) == 0, \"shipm.param.p\");\n",
    ] {
        assert!(out.contains(line), "missing {line:?} in:\n{out}");
    }
    assert!(!out.contains("__CPROVER_assume(shipm_buf_0[7] == 0)"), "an end pointer bounds the string: {out}");
}

#[test]
fn cursor_without_end_reads_a_string() {
    let out = gen("int skip(char **s) { return 0; }", &[]).unwrap();
    assert!(out.contains("  __CPROVER_assume(shipm_buf_0[7] == 0);\n"), "{out}");
    assert!(out.contains("  char *shipm_cur_0 = shipm_buf_0;\n"), "{out}");
}

#[test]
fn length_parameters_stay_within_their_buffer() {
    let out = gen("int put(char *buffer, unsigned long buffer_size, int v) { return v; }", &[]).unwrap();
    assert!(out.contains("  __CPROVER_assume(shipm_in_1 <= 8);\n"), "{out}");
    assert!(!out.contains("__CPROVER_assume(shipm_in_2"), "v is not a length: {out}");
    let out = gen("int sum(int n, const int *xs) { return n; }", &[]).unwrap();
    assert!(out.contains("  __CPROVER_assume(shipm_in_0 >= 0 && shipm_in_0 <= 8);\n"), "{out}");
    let out = gen("int fib(int n) { return n; }", &[]).unwrap();
    assert!(!out.contains("__CPROVER_assume"), "no buffer, so n is not a length: {out}");
}

#[test]
fn only_what_both_versions_lead_to_narrows_the_inputs() {
    let models = |old: (&str, &str), new: (&str, &str)| {
        let read = |(types, f): (&str, &str)| (only_function(f), Typedefs::from_unit(types).unwrap());
        let ((old, old_types), (new, new_types)) = (read(old), read(new));
        let (old, new) = Plan::pair((&old, &old_types), (&new, &new_types), &[], &Bounds::default()).unwrap();
        [old.replay(Side::Old), new.replay(Side::New), new.model(false)]
    };
    let pay = |name: &str| format!("int pay(const int *who, int {name}) {{ return 0; }}");
    for (old, new, is_length) in
        [("len", "count", true), ("amount", "amount_size", false), ("size", "amount", false), ("a", "b", false)]
    {
        for text in models(("", &pay(old)), ("", &pay(new))) {
            assert_eq!(text.contains("shipm_in_1 <= 8"), is_length, "{old} becomes {new}: {text}");
        }
    }
    let f = "int f(text s) { return 0; }";
    let (string, bytes) = ("typedef char *text;", "typedef signed char *text;");
    for (old, new, is_string) in [(string, string, true), (bytes, string, false), (string, bytes, false)] {
        for text in models((old, f), (new, f)) {
            assert_eq!(text.contains("shipm_buf_0[7] == 0"), is_string, "{old} becomes {new}: {text}");
        }
    }
}

#[test]
fn a_cursor_outside_its_buffer_is_told_apart() {
    let model = gen("int f(const char *s, const char **end) { return 0; }", &[]).unwrap();
    for line in [
        // In the other parameter's buffer, null, or anywhere else.
        "(long)sizeof shipm_buf_0 ? 4294967296L + (long)__CPROVER_POINTER_OFFSET(shipm_cur_1) : ",
        "shipm_cur_1 == 0 ? -2L : -1L;\n",
        "\"shipm.cursor.end\");\n",
        "\"shipm.text.end\");\n",
        "\"shipm.unseen.end\");\n",
    ] {
        assert!(model.contains(line), "missing {line:?} in:\n{model}");
    }
    // Numbers have no end to read up to.
    let model = gen("int f(const int **out) { return 0; }", &[]).unwrap();
    assert!(!model.contains("shipm.text.") && model.contains("\"shipm.unseen.out\""), "{model}");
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
    assert!(out.contains("  unsigned char shipm_buf_0[8];\n"));
    assert!(out.contains("  wipe__shipm_old(shipm_buf_0_old);\n"));
    assert!(!out.contains("shipm_out_old"));
    assert!(!out.contains("\"shipm.return\""));
}

#[test]
fn text_is_a_const_char_pointer() {
    let types =
        Typedefs::from_unit("typedef char gchar;\ntypedef const char *cstr;\ntypedef unsigned char u8;\n").unwrap();
    for text in ["const char *", "char const *", "const char *restrict", "const char *const", "const gchar *"] {
        assert!(types.is_text(text), "{text}");
    }
    for other in ["char *", "char *const", "const char", "const char **", "const u8 *", "const void *", "cstr", "int"] {
        assert!(!types.is_text(other), "{other}");
    }
}

#[test]
fn golden_errno() {
    let src = "int set_level(int level) { return level; }\n";
    let plan = || plan(src, &[]).unwrap().with_errno(true);
    assert_golden("harness_errno.c", &plan().model(false));
    assert_golden("replay_errno.c", &plan().replay(Side::New));
}

/// Every kind of argument is handed to the new version from the old one's end.
#[test]
fn golden_both_end() {
    let src =
        "int take(const char **at, const char *end, unsigned char *out, int level, double by) { return level; }\n";
    let globals =
        [Global { name: "count".into(), decl: "int count;".into(), defined_in_old: true, defined_in_new: true }];
    assert_golden("harness_both_end.c", &plan(src, &globals).unwrap().with_errno(true).ends());
}

#[test]
fn typedef_parameters_use_their_own_names() {
    let types = Typedefs::from_unit("typedef unsigned char u8;\ntypedef u8 *bytes;\n").unwrap();
    let f = only_function("u8 first(bytes b, u8 n) { return b[0] + n; }");
    let out = Plan::new(&f, &[], &Bounds::default(), &types).unwrap().model(false);
    assert!(out.contains("u8 first__shipm_old(bytes b, u8 n);"));
    assert!(out.contains("  u8 shipm_buf_0[8];\n"));
    assert!(out.contains("  u8 shipm_in_1;\n"));
    assert!(out.contains("  u8 shipm_out_old;\n"));
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use shipm::stubs::StandIns;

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
        model: &'static str,
        replays: [&'static str; 2],
        new_unit: &'static str,
        old_unit: &'static str,
    }

    const GLOBAL_NEW: &str = "static int counter;\nint table[4];\nextern int verbose;\n\
        static const int limit = 3;\n\
        int bump__shipm_new(int a) { counter = (counter & 255) + (a & 7); table[a & 3] = verbose; \
        return (counter & 1023) + limit; }\n";
    const GLOBAL_OLD: &str = "int counter__shipm_old;\nint table__shipm_old[4];\n\
        extern int verbose__shipm_old;\nstatic const int limit__shipm_old = 3;\n\
        int bump__shipm_old(int a) { counter__shipm_old = (counter__shipm_old & 255) + (a & 7); \
        table__shipm_old[a & 3] = verbose__shipm_old; return (counter__shipm_old & 1023) + limit__shipm_old; }\n";

    const CASES: &[Case] = &[
        Case {
            model: "harness_scalar.c",
            replays: ["", "replay_scalar.c"],
            new_unit: "int add__shipm_new(int a, unsigned b) { return (a & 255) + (int)(b & 255); }\n",
            old_unit: "int add__shipm_old(int a, unsigned b) { return (a & 255) + (int)(b & 255); }\n",
        },
        Case {
            model: "harness_pointer.c",
            replays: ["", "replay_pointer.c"],
            new_unit: "typedef unsigned char uint8_t;\nint fill__shipm_new(uint8_t *buf, const char *name) { buf[0] = (uint8_t)name[0]; return name[1]; }\n",
            old_unit: "typedef unsigned char uint8_t;\nint fill__shipm_old(uint8_t *buf, const char *name) { buf[0] = (uint8_t)name[0]; return name[1]; }\n",
        },
        Case {
            model: "harness_float.c",
            replays: ["", "replay_float.c"],
            new_unit: "double scale__shipm_new(double x, float k) { return x * k; }\n",
            old_unit: "double scale__shipm_old(double x, float k) { return x * k; }\n",
        },
        Case {
            model: "harness_global.c",
            replays: ["replay_global_old.c", "replay_global_new.c"],
            new_unit: GLOBAL_NEW,
            old_unit: GLOBAL_OLD,
        },
    ];

    fn golden(name: &str) -> String {
        fs::read_to_string(super::golden_path(name)).unwrap()
    }

    /// Writes both units for the model checker into `dir`, the new one with
    /// `model` and no stand-ins behind it.
    fn lay_out(dir: &Path, new_unit: &str, old_unit: &str, model: &str) {
        fs::write(dir.join("new.i"), format!("{new_unit}{model}{}", StandIns::none().model())).unwrap();
        fs::write(dir.join("old.i"), old_unit).unwrap();
    }

    /// Builds the program that is `unit` with the golden `replay` text behind
    /// it, and gives its folder.
    fn replay_program(unit: &str, replay: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("unit.i"), format!("{unit}{}{}", golden(replay), StandIns::none().replay())).unwrap();
        let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/replay_runtime.c");
        run(
            dir.path(),
            "gcc",
            &["-Wall", "-Werror", "-fsanitize=address", "-o", "replay", "unit.i", runtime.to_str().unwrap()],
        );
        dir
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
            lay_out(dir.path(), case.new_unit, case.old_unit, &golden(case.model));
            run(dir.path(), "goto-cc", &["new.i", "old.i", "-o", "h.goto"]);
            for (unit, replay) in [case.old_unit, case.new_unit].into_iter().zip(case.replays) {
                if !replay.is_empty() {
                    replay_program(unit, replay);
                }
            }
        }
    }

    /// Status of each `shipm.*` property CBMC reports for the global case.
    fn cbmc_statuses(new_unit: &str) -> Vec<(String, String)> {
        let dir = tempfile::tempdir().unwrap();
        lay_out(dir.path(), new_unit, GLOBAL_OLD, &golden("harness_global.c"));
        run(dir.path(), "goto-cc", &["new.i", "old.i", "-o", "h.goto"]);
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

    fn replay(unit: &str, golden: &str, args: &[&str]) -> String {
        let dir = replay_program(unit, golden);
        String::from_utf8(run(dir.path(), "./replay", args).stdout).unwrap()
    }

    const INPUTS: &[&str] = &[
        "shipm_in_0=03000000",
        "shipm_init_counter=05000000",
        "shipm_init_table=00000000000000000000000000000000",
        "shipm_init_verbose=09000000",
    ];

    #[test]
    fn each_program_prints_its_version_s_results() {
        // counter = 5 + 3 = 8; return 8 + 3 = 11; table[3] = verbose = 9.
        let want = "{\"started\":true}\n\
                    {\"value\":\"return\",\"hex\":\"0b000000\"}\n\
                    {\"value\":\"global.counter\",\"hex\":\"08000000\"}\n\
                    {\"value\":\"global.table\",\"hex\":\"00000000000000000000000009000000\"}\n\
                    {\"value\":\"global.verbose\",\"hex\":\"09000000\"}\n\
                    {\"done\":true}\n";
        assert_eq!(replay(GLOBAL_OLD, "replay_global_old.c", INPUTS), want);
        assert_eq!(replay(GLOBAL_NEW, "replay_global_new.c", INPUTS), want);
        let changed = GLOBAL_NEW.replace("(a & 7);", "(a & 7) + 1;");
        let out = replay(&changed, "replay_global_new.c", INPUTS);
        assert!(out.contains("}\n{\"value\":\"return\",\"hex\":\"0c000000\"}\n"), "{out}");
    }

    #[test]
    fn a_missing_input_is_reported() {
        let out = replay(GLOBAL_NEW, "replay_global_new.c", &INPUTS[..1]);
        assert!(out.contains("}\n{\"problem\":\"input shipm_init_counter missing\"}\n"), "{out}");
    }
}
