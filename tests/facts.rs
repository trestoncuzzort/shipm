//! Whether the types a function uses are measured wherever they are written.
//! The whole check on such code is in `tests/attacks/`; here the measurement
//! runs alone, which is much faster. Linux only: it needs the sandbox.
#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use shipm::facts::{differ, Enums, Index, Model, Version};
use shipm::names::Tag;
use shipm::tools::Toolchain;

const CAP: Duration = Duration::from_secs(120);

/// What the measurement says of `f` in `unit`, which is both versions.
fn measured(tc: &Toolchain, unit: &str) -> Option<String> {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::read(unit);
    let version = Version { unit, index: &index };
    differ(tc, dir.path(), "f", [version, version], &[model(unit), model(unit)], CAP)
}

/// The model of `unit` where nothing is renamed.
fn model(unit: &str) -> Model {
    Model::of(unit, "f", "", &tag())
}

fn tag() -> Tag {
    Tag::of(&["a unit"])
}

/// `unit` as the model checker is told it, with shipm's names as they are
/// before the tag goes in.
fn told(unit: &str) -> String {
    tag().remove(&Enums::of(unit, &tag()).tell(unit).unwrap())
}

/// Runs every unit of `cases`, some at a time, and returns what is wrong.
fn wrong(cases: &[(&str, &str)], is_right: impl Fn(&str, Option<&str>) -> bool + Sync) -> Vec<String> {
    let tc = Toolchain::detect().unwrap();
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((unit, expected)) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let found = measured(&tc, unit);
                    if !is_right(expected, found.as_deref()) {
                        wrong.lock().unwrap().push(format!("{unit}\n  expected {expected:?}, found {found:?}"));
                    }
                }
            });
        }
    });
    wrong.into_inner().unwrap()
}

/// `struct h` is 5 bytes long to gcc and 8 to CBMC.
macro_rules! h {
    ($rest:literal) => {
        concat!("struct h { char a; int : 0; char b; };\n", $rest)
    };
}

/// Code that reaches a type the two take for something else, each in another
/// place, with words the reason must hold.
#[rustfmt::skip]
const ODD: &[(&str, &str)] = &[
    // Where an attribute can stand. CBMC knows the usual machine modes, not
    // this one, which is 8 bytes long.
    ("typedef unsigned q __attribute__((mode(unwind_word))); q f(q v) { return v; }", "q differently: its size is 8"),
    ("typedef unsigned a, q __attribute__((mode(unwind_word))); int f(int v) { return (q)v; }", "q differently"),
    ("typedef unsigned a __attribute__((mode(unwind_word))); typedef a b; typedef b c; int f(int v) { return (c)v; }", "differently"),
    ("unsigned typedef __attribute__((__mode__(__unwind_word__))) q; int f(int v) { q x = v; return x; }", "q differently"),
    ("static unsigned x __attribute__((unused, mode(unwind_word))); int f(int v) { x = v; return x; }", "x differently"),
    ("static int a, b __attribute__((mode(unwind_word))); int f(void) { return a + b; }", "b differently: its size is 8"),
    ("int f(int v) { unsigned x __attribute__((unused)) __attribute__((mode(unwind_word))) = v; return x; }", "x differently"),
    ("int f(int v) { __attribute__((mode(unwind_word))) unsigned x = v; return x; }", "x differently"),
    ("int f(int v) { [[gnu::mode(unwind_word)]] unsigned x = v; return x; }", "x differently"),
    ("int f(int v) { if (v) v++; else v--; unsigned x __attribute__((mode(unwind_word))) = v; return x; }", "x differently"),
    ("int f(int v) { do ; while (v--); unsigned x __attribute__((mode(unwind_word))) = v; return x; }", "x differently"),
    ("int f(int v) { switch (v) { unsigned x __attribute__((mode(unwind_word))); case 1: x = v; return x; } return 0; }", "x differently"),
    ("int f(int v) { for (unsigned x __attribute__((mode(unwind_word))) = v; ; x++) if (x > 9) return x; }", "x differently"),
    ("int f(int v) { return ({ unsigned x __attribute__((mode(unwind_word))) = v; x; }); }", "x differently"),
    ("static int g(unsigned x __attribute__((mode(unwind_word)))) { return x; } int f(int v) { return g(v); }", "x differently"),
    ("struct s { unsigned a, b __attribute__((mode(unwind_word))); }; int f(struct s *p) { return p->b; }", "struct s"),
    ("int f(int v) { typedef unsigned gr\\U000000fc __attribute__((mode(unwind_word))); gr\\U000000fc x = v; return x; }", "differently"),
    // Where nothing measures it, it is not read.
    ("int f(int v) { return (unsigned __attribute__((mode(QI))))v; }", "could not be read"),
    ("int f(int v) { return (unsigned [[gnu::mode(QI)]])v; }", "could not be read"),
    ("static long x = (unsigned __attribute__((mode(QI))))300; long f(void) { return x; }", "could not be read"),
    ("long g(unsigned __attribute__((mode(DI)))); long f(long v) { return g(v); }", "could not be read"),
    ("typedef long fn(unsigned __attribute__((mode(DI)))); long f(fn *p) { return p(1); }", "could not be read"),
    // Where a structure can stand.
    (h!("long f(struct h *p) { return (char *)(p + 1) - (char *)p; }"), "struct h differently: its size is 5"),
    (h!("static char room[sizeof(struct h)]; int f(void) { return sizeof room; }"), "differently"),
    (h!("enum { N = sizeof(struct h) }; int f(void) { return N; }"), "differently"),
    (h!("struct o { char c; struct h i; }; long f(struct o *p) { return (char *)&p->i.b - (char *)p; }"), "differently"),
    (h!("struct nope; int f(struct nope *p) { __auto_type q = p; return q == 0 && sizeof(struct h) == 5; }"), "struct h"),
    ("int f(void) { return sizeof(struct { char a; int : 0; char b; }); }", "differently"),
    ("typedef struct { char a; int : 0; char b; } two[]; int f(void) { static two x = {{1, 2}, {3, 4}}; return sizeof x; }", "differently"),
    // Where a bit-field lies.
    ("struct s { unsigned a : 20, b : 20; }; int f(struct s *p) { return p->b; }", "bit-field b"),
    ("typedef int rest[]; struct s { unsigned a : 20, b : 20; int n; rest r; }; int f(struct s *p) { return p->b; }", "bit-field b"),
    ("struct s { int *c, d[1], (e); unsigned v : 20, : 5, w : 20; }; int f(struct s *p) { return p->w; }", "bit-field w"),
    ("struct s { int n; struct { unsigned a : 20, b : 20; } item[]; }; int f(struct s *p) { return p->item[0].b; }", "bit-field"),
    ("struct s { struct { struct { unsigned a : 20, b : 20; } in[1][2]; } o[1]; }; int f(struct s *p) { return p->o[0].in[0][1].b; }", "bit-field"),
    ("struct s { struct { unsigned a : 20, b : 20; } *q; }; int f(struct s *p) { return p->q->b; }", "bit-field b"),
    ("int f(long v) { union { long all; struct { unsigned a : 20, b : 20; }; } u = {v}; return u.b; }", "bit-field b"),
    // What a wide one is computed in.
    ("struct s { unsigned long a : 33; }; long f(struct s *p) { return p->a * 2; }", "member a is not computed in the same type"),
    ("struct s { unsigned long a : 33; }; long f(struct s *p) { return ((*(p)).a) * 2; }", "member a"),
    ("struct s { unsigned long a : 33; }; long f(struct s *p) { return p->a = 0, (p[1].a ? p->a : 1) << 1; }", "member a"),
    ("long f(long v) { return (struct { unsigned long a : 33; }){v}.a * 2; }", "member a"),
    // Numbers and constants.
    ("static int g(long double d) { return 1 + d > 1; } int f(void) { return g(0x1p-70); }", "long double differently: it does not have"),
    ("int f(void) { double __attribute__((unused)) long d = 0x1p-70; return 1 + d > 1; }", "differently"),
    ("int f(void) { return 1 + 0x1p-70L > 1; }", "0x1p-70L differently"),
    ("int f(_Float16 *p) { return *p > 1; }", "_Float16 differently"),
    ("int f(_Float32x *p) { return sizeof *p; }", "differently"),
    ("static _Complex double z; int f(void) { z = z * z; return __imag__ z; }", "complex numbers"),
    ("int f(void) { return sizeof(1 ? (char)1 : (char)2); }", "it is 4 to the compiler"),
    ("int f(int n) { __typeof__(1 ? (char)1 : (char)2) a[n]; return sizeof a; }", "differently"),
    ("int f(void) { return _Generic(\"a\", char *: 1, default: 2); }", "it is 1 to the compiler"),
];

#[test]
fn a_type_the_two_disagree_on_is_found_wherever_it_stands() {
    let wrong = wrong(ODD, |expected, found| found.is_some_and(|why| why.contains(expected)));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Ordinary code: nothing may be said about it.
#[rustfmt::skip]
const PLAIN: &[(&str, &str)] = &[
    ("typedef unsigned q __attribute__((mode(QI))); static int a, b __attribute__((unused, __mode__(DI))); int f(q v) { q x = v; return x + b; }", ""),
    ("static int g(unsigned x __attribute__((mode(HI)))) { return x; } int f(int mode) { typedef float d __attribute__((mode(DF))); return g(mode) + (d)1 > 2; }", ""),
    ("int f(int v) { return v + 1; }", ""),
    ("typedef enum { NONE, SOME = 4, ALL } level; int f(level v) { level *p = &v; return *p < SOME; }", ""),
    ("enum sign { MINUS = -1, ZERO, PLUS }; enum sign f(int v) { return v < 0 ? MINUS : v ? PLUS : ZERO; }", ""),
    ("enum a { ONE = 1, TOP = 65536 }; enum b { X = (ONE * 100) + 1, Y = TOP << 3 | ONE, Z }; int f(enum b v) { return v == Z ? X : Y; }", ""),
    ("enum a { NEAR, FAR = 1ul << 40 }; enum b { LOW = -1, HIGH = 0x80000000 }; enum c { TOP = 0xffffffff }; long f(enum a v, enum b w, enum c x) { return v + w + x; }", ""),
    ("static inline int g(int) __attribute__((always_inline)); static inline int g(int v) { return v; } int f(int v) { struct { int a; } s = {v}; return g(v) + sizeof s; }", ""),
    ("enum e { LOW = 1, HIGH = 1u << 31 }; struct s { int LOW; }; int f(int v, struct s *p) { return v > LOW ? HIGH : p->LOW; }", ""),
    ("int f(int v) { enum e { A = 0u, B } x = v; enum e y = x; { enum e z = y; v += sizeof(z) == 4; } return y == B; }", ""),
    ("int f(void) { enum { BIG = 0x100000000, LOW = 1 }; return sizeof(LOW) + _Generic(LOW, unsigned long: 1, default: 2); }", ""),
    ("enum late; int f(enum late *p); enum late { A, B }; int f(enum late *p) { return *p == B; }", ""),
    ("struct s { unsigned a : 3, : 2, b : 9; int c : 7; _Bool d : 1; } ; int f(struct s *p) { return p->a + p->b * p->c - p->d; }", ""),
    ("struct s { unsigned long a : 40, b : 24; }; unsigned long f(struct s *p, unsigned long v) { struct s t = {.a = v}; if (p->b) p->a = v; v = t.a; return p->a; }", ""),
    ("struct __attribute__((packed)) s { char a; int b; short c; } __attribute__((aligned(4))); int f(struct s *p) { return p->b + sizeof *p; }", ""),
    ("struct s { char a; _Alignas(16) int b; struct { short x, y; } c[2]; union { double d; void *p; }; }; int f(struct s *p) { return p->c[1].y + (p->p != 0); }", ""),
    ("struct list { struct list *next; struct nope *data; void (*drop)(void *); int n; char text[]; }; int f(struct list *p) { return p->next ? p->next->text[0] : p->n; }", ""),
    ("typedef void nothing; typedef int hook(nothing *, ...); typedef struct nope nope; int f(hook *h, nope *n) { return h(n, 1, 2ul, 3.0f); }", ""),
    ("typedef __builtin_va_list list; static int g(int n, ...) { list a; __builtin_va_start(a, n); n = __builtin_va_arg(a, int); __builtin_va_end(a); return n; } int f(int v) { return g(1, v); }", ""),
    ("typedef int row[4]; int f(int n, row *p) { int here[n]; here[0] = p[1][2]; return here[0] + sizeof here / sizeof here[0]; }", ""),
    ("extern __inline __attribute__((__gnu_inline__)) int g(int v) { return v + sizeof v; } int f(int v) { return g(v); }", ""),
    ("__extension__ static __inline unsigned long g(unsigned long v) { return sizeof(v) + __builtin_bswap64(v); } long f(long v) { return g(v); }", ""),
    ("int f(int v) { switch (v) { case sizeof(int): return 1; default: ; } goto out; out: __attribute__((unused)); return '\\n' + '\\x41' + 0xffffffffu + 3ull; }", ""),
    ("int f(int v) { for (struct { int a, b; } p = {v, 1}; p.b--; ) { typedef short t; if (sizeof(t) == 2) v += p.a; else v--; } return v; }", ""),
    ("int f(const char *s) { static const char *const names[] = {\"a\", \"bc\"}; return s[0] == names[1][0] && sizeof names == 16 && sizeof \"abc\" == 4; }", ""),
    ("float f(float v) { return v * 0.5f + 1e3 - (float)0x1p3; }", ""),
];

#[test]
fn ordinary_types_are_read_alike() {
    let wrong = wrong(PLAIN, |_, found| found.is_none());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_enum_is_told_as_the_number_gcc_takes_it_for() {
    assert_eq!(told("enum e { A, B = 4, C }; enum e x;"), "enum e { A, B = 4, C }; unsigned int x;");
    // One that may be negative is left to the model checker to work out, once
    // and where the constants mean what they do in the enum.
    let asked = told("enum e { A = -1, B }; enum e x; void g(int A) { enum e y; }");
    let named = "enum e { A = -1, B }; typedef __typeof__(__builtin_choose_expr((A) < 0 || (B) < 0, ";
    assert!(asked.starts_with(named), "{asked}");
    assert!(asked.ends_with(" shipm_enum_e; shipm_enum_e x; void g(int A) { shipm_enum_e y; }"), "{asked}");
    let declared = "typedef __typeof__((enum { A, B })0, (unsigned int)0) e;";
    assert_eq!(told("typedef enum { A, B } e;"), declared);
    // Constants of another enum, and what is not surely small.
    assert!(told("enum a { N = 9 }; enum b { M = (N * 100) + 1 }; enum b x;").ends_with("unsigned int x;"));
    for wide in ["enum a { N = 9 }; enum b { M = 1 << N + 22 }; enum b x;", "enum b { M = 1 << 31 }; enum b x;"] {
        assert!(told(wide).ends_with("0ul, 0u))) shipm_enum_b; shipm_enum_b x;"), "{}", told(wide));
    }
    // A constant beside one that is no `int` is none either. That is told in
    // the enum, and no use of the name is touched: it may be another's.
    let uses = "long f(struct s *p, int A) { goto B; B: return p->A + A; }";
    let cast = told(&format!("enum e {{ A, B = 1u << 31 }}; {uses}"));
    assert!(cast.starts_with("enum e { shipm_least_A = ") && cast.contains(", A = 0, B = 1u << 31 };"), "{cast}");
    assert!(cast.ends_with(uses), "{cast}");
    assert_eq!(told("enum e { A = -2, B }; int f(void) { return A; }").matches("shipm_least").count(), 0);
    // No name can stand behind these: not in the same scope, or not yet.
    for left in ["void g(enum e { A = -1 } x, enum e y);", "enum e { A = -1 } g(enum e x) { return x; }"] {
        assert!(!told(left).contains("shipm_enum") && told(left).contains("enum e "), "{}", told(left));
    }
    let member = told("struct s { struct { enum e { A = -1 } x; } in; } v; enum e y;");
    assert!(member.contains(" in; } v; typedef ") && member.ends_with("shipm_enum_e y;"), "{member}");
    // An attribute may make it smaller, and a tag may have two meanings.
    let small = "enum e { A } __attribute__((packed)); enum e x;";
    assert_eq!(told(small), small);
    let twice = "void g(void) { enum e { A }; } void h(void) { enum e { B = -1 }; enum e x; }";
    assert_eq!(told(twice), twice);
    let mode = "int mode(int QI) { return mode(QI); } typedef int t __attribute__((unused, mode (QI)));";
    assert_eq!(told(mode), mode.replace("mode (QI)", "mode (__QI__)"));
    assert_eq!(told("enum e;\nenum e\n{ A };\n").lines().count(), 3);
    let marked = "enum e {\n# 9 \"a.h\"\n A = 1u << 31,\n B };\nenum e x;\n";
    assert_eq!(told(marked).lines().count(), marked.lines().count());
}

/// What is measured is a part of what is compared. It is told alike only if
/// a declaration is told by its own text and what the whole file's enums are.
#[test]
fn a_part_of_a_file_is_told_as_in_the_whole() {
    let parts = [
        "enum a { A = -1, B, C = 1ul << 40 };",
        "typedef enum b { D, E = 0x80000000, F } b_t;",
        "enum late *p;",
        "enum late { G = -5, H };",
        "struct s { enum c { I = -1 } x; enum late y; int A : 3; } v[H + 6];",
        "enum d { J = B } g(int A, enum a D) { enum { A1 = 1, J = 7 }; enum a x = A; return x; }",
        "void h(enum a A) { enum e { K = -1, B = 3u } x; { enum e y = K; } for (enum a D = A; ; ) ; }",
        "typedef int q __attribute__((mode(QI)));",
        "extern enum c w; enum b z[sizeof(enum late)];",
    ];
    let enums = Enums::of(&parts.join("\n"), &tag());
    let alone: Vec<String> = parts.iter().map(|part| enums.tell(part).unwrap()).collect();
    let whole = enums.tell(&parts.join("\n")).unwrap();
    // A name that is declared in another part is not there for this one, and
    // then it does not compile or stays as it is; it is never told otherwise.
    for (k, (part, line)) in alone.iter().zip(whole.lines()).enumerate() {
        let known = ["enum a", "enum b", "enum late", "enum c", "enum e"];
        let plain = |text: &str| {
            known
                .iter()
                .fold(tag().remove(text), |text, tag| text.replace(&format!("shipm_{}", tag.replace(' ', "_")), tag))
        };
        assert_eq!(plain(part), plain(line), "part {k}");
    }
}

/// The text is never left as it is because it is too long.
#[test]
fn a_file_too_long_to_tell_is_an_error() {
    let many = |uses: usize| format!("enum e {{ A = -1 }}; void f({}enum e x);", "enum e, ".repeat(uses));
    assert!(told(&many(50_000)).matches("shipm_enum_e").count() == 50_002);
    // Used often beside constants with long names, it stays short.
    let long: String = (0..38).map(|k| format!(", {}{k} = {k}u", "a".repeat(200))).collect();
    let uses = format!("enum level {{ LOW = 0u{long} }}; void f({}int x);", "enum level, ".repeat(1400));
    assert!(told(&uses).len() < 300_000, "{}", told(&uses).len());
    let error = Enums::of(&many(1_500_000), &tag()).tell(&many(1_500_000)).unwrap_err();
    assert!(error.to_string().contains("too many to write out"), "{error}");
}

/// The text that is compared has other names, and one of them can change what
/// a type is: `n` in it is the variable once and the type once.
#[test]
fn what_only_the_compared_text_says_is_measured() {
    let tc = Toolchain::detect().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let real = "int n; int f(int a) { typedef char n[3]; return a + sizeof(n); }";
    let tag = Tag::of(&[real, real]);
    let suffix = tag.apply("__shipm_old");
    let renamed = |uses: &str| {
        real.replace("int n;", &format!("int n{suffix};")).replace(" f(", &format!(" f{suffix}(")).replace("(n)", uses)
    };
    let index = Index::read(real);
    let version = Version { unit: real, index: &index };
    let asked = |text: &str| {
        let models = [text, text].map(|text| Model::of(text, &format!("f{suffix}"), &suffix, &tag));
        differ(&tc, dir.path(), "f", [version, version], &models, CAP)
    };
    assert_eq!(asked(&renamed("(n)")), None);
    let why = asked(&renamed(&format!("(n{suffix})"))).unwrap();
    assert!(why.contains("differently: it is 3 to the compiler"), "{why}");
    let why = asked(&renamed("(a)")).unwrap();
    assert!(why.contains("the model checker is given other code"), "{why}");
}

/// A pull request can nest anything as deep as it likes.
#[test]
fn deep_nesting_neither_ends_nor_stalls_the_reading() {
    let tc = Toolchain::detect().unwrap();
    let deep = |open: &str, middle: &str, close: &str| {
        format!("int f(int v) {{ {}{middle}{}; return v; }}", open.repeat(60_000), close.repeat(60_000))
    };
    for unit in [
        deep("(", "v", ")"),
        deep("{", "v++", ";}"),
        deep("struct {", "int a;", "} x;"),
        deep("sizeof(enum { A = ", "1", "})"),
        format!("typedef int {}t{}; int f(t v) {{ return v; }}", "(".repeat(60_000), ")".repeat(60_000)),
    ] {
        let start = Instant::now();
        let index = Index::read(&unit);
        // Enums inside the values of others would be copied again and again.
        let long = Enums::of(&unit, &tag()).tell(&unit);
        assert_eq!(long.is_err(), unit.contains("enum"), "{}", &unit[..60]);
        let dir = tempfile::tempdir().unwrap();
        let version = Version { unit: &unit, index: &index };
        let why =
            differ(&tc, dir.path(), "f", [version, version], &[model(&unit), model(&unit)], Duration::from_secs(20));
        println!("{:?} {:?}", start.elapsed(), why.map(|w| w.chars().take(120).collect::<String>()));
        assert!(start.elapsed() < Duration::from_secs(90), "{}", &unit[..60]);
    }
}

/// `exit` and the like have stand-ins in the compared text, declared in front.
#[test]
fn a_stand_in_is_known_for_what_it_stands_for() {
    let tc = Toolchain::detect().unwrap();
    let real = "#pragma GCC diagnostic push\nvoid exit(int); int f(int a) { if (a) exit(sizeof(a)); return sizeof(exit(a), a); }";
    let tag = Tag::of(&[real, real]);
    let bye = tag.apply("shipm_bye");
    let front = |added: &str, size: &str| {
        let text = real.replace("exit(", &format!("{bye}(")).replace("sizeof(a)", size);
        text.replacen("\nvoid", &format!("\n{added}void"), 1)
    };
    let index = Index::read(real);
    let version = Version { unit: real, index: &index };
    let asked = |text: &str, added: usize| {
        let dir = tempfile::tempdir().unwrap();
        let model = || Model::of(text, "f", "", &tag).with_stand_ins(vec![(bye.clone(), "exit".into())], added);
        differ(&tc, dir.path(), "f", [version, version], &[model(), model()], CAP)
    };
    let declared = format!("void {bye}(int shipm_status) __attribute__((__noreturn__)); ");
    assert_eq!(asked(&front("", "sizeof(a)"), 0), None);
    assert_eq!(asked(&front(&declared, "sizeof(a)"), 1), None);
    for (text, added) in [(front(&declared, "sizeof(a)"), 0), (front(&declared, "sizeof(a + 1L)"), 1)] {
        let why = asked(&text, added).unwrap();
        assert!(why.contains("the model checker is given other code"), "{why}");
    }
}

/// `_Static_assert` declares nothing by itself. A type written out inside one
/// is a declaration, and what cannot be read of it is said.
#[test]
fn an_assertion_declares_only_what_is_written_out_in_it() {
    let tc = Toolchain::detect().unwrap();
    let odd = "{ char a; int : 0; char b; }";
    let f = "int f(int v) { _Static_assert(1, \"x\"); return v";
    let fine = [
        format!("_Static_assert(sizeof(int) == 4, \"a;b\"); _Static_assert(4 == sizeof(long[2]) / 4); {f}; }}"),
        format!("struct s {{ int a; }}; __extension__ _Static_assert(sizeof(struct s) == 4, \"x\"); {f}; }}"),
        // What `f` does not use is not asked for.
        format!("_Static_assert(sizeof(struct s {odd}) > 0, \"x\"); {f}; }}"),
    ];
    for unit in fine {
        assert_eq!(measured(&tc, &unit), None, "{unit}");
    }
    let said = [
        (format!("_Static_assert(sizeof(struct s {odd}) > 0, \"x\"); {f} + sizeof(struct s); }}"), "could not be read"),
        (format!("_Static_assert(sizeof(struct s {odd})); {f} + sizeof(struct s); }}"), "struct s"),
        (format!("_Static_assert(1, \"x\"); struct s {odd}; {f} + sizeof(struct s); }}"), "struct s"),
        (format!("struct s {odd}; _Static_assert(1, \"x\"); {f} + sizeof(struct s); }}"), "struct s"),
        (format!("_Static_assert(sizeof(enum {{ A = 1ul << 40 }}) > 0, \"x\"); {f} + A; }}"), "could not be read"),
        // Before C23 this is a function without a type.
        (format!("static_assert(1, \"x\"); {}; }}", f.replace("_Static", "static")), "could not be read"),
    ];
    for (unit, expected) in said {
        let found = measured(&tc, &unit);
        assert!(found.as_ref().is_some_and(|why| why.contains(expected)), "{unit}: {found:?}");
    }
}
