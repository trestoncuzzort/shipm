//! Which functions a difference between two units reaches.

use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;
use shipm::uses::{spread, Spread};

fn between(old: &str, new: &str) -> Spread {
    let unit = |text: &str| ParsedUnit::new(text.to_string(), Origins::default()).unwrap();
    spread((&unit(old), "a.c"), (&unit(new), "a.c"))
}

/// The functions reached when `from` is written as `to` in `unit`, by name.
fn reached(unit: &str, from: &str, to: &str) -> Vec<String> {
    assert!(unit.contains(from), "{from}");
    let mut names: Vec<String> = between(unit, &unit.replacen(from, to, 1)).functions.into_keys().collect();
    names.sort();
    names
}

#[test]
fn nothing_differs() {
    let unit = "static int a = 1;\nint f(void) { return a; }\n";
    let got = between(unit, &unit.replace(" = ", "  =\n"));
    assert!(got.functions.is_empty() && got.starts.is_empty() && got.unused.is_empty(), "{got:?}");
}

#[test]
fn every_kind_of_declaration_is_followed() {
    let unit = "typedef int number;\nstruct in { number n; };\nunion mix { struct in s; char c[4]; };\n\
                enum size { SMALL = 1, LARGE = SMALL + 1 };\nstatic const int table[2] = { LARGE, 3 };\n\
                int by_type(union mix *m) { return sizeof *m; }\nint by_value(int i) { return table[i]; }\n\
                int by_tag(enum size s) { return s; }\nint by_cast(int i) { return (number)i; }\nint apart(int i) { return i; }\n";
    assert_eq!(reached(unit, "typedef int", "typedef long"), ["by_cast", "by_type"]);
    assert_eq!(reached(unit, "number n;", "number n, m;"), ["by_type"]);
    assert_eq!(reached(unit, "SMALL = 1", "SMALL = 2"), ["by_tag", "by_value"]);
    assert_eq!(reached(unit, ", 3 }", ", 4 }"), ["by_value"]);
}

#[test]
fn a_name_is_what_its_place_says() {
    // A field, a tag, a label, a parameter or a local variable of the same
    // name is another thing.
    let unit = "static const int size = 1;\nstruct size { int a; };\nstruct box { int size; };\n\
                int field(struct box *b) { return b->size; }\nint tag(void) { return sizeof(struct size); }\n\
                int label(int i) { if (i) goto size; i++; size: return i; }\nint parameter(int size) { return size; }\n\
                int local(int i) { int size = i; return size; }\nint inner(int i) { { int size = i; i = size; } return size + i; }\n\
                int late(int i) { int n = size; int size = i; return size + n; }\nint plain(void) { return size; }\n";
    assert_eq!(reached(unit, "size = 1", "size = 2"), ["inner", "late", "plain"]);
    assert_eq!(reached(unit, "{ int a; }", "{ long a; }"), ["tag"]);
}

#[test]
fn a_declaration_in_a_body_can_be_of_the_files_own() {
    let unit = "typedef int fn(int);\nint low(int i) { return i; }\nint a(int i) { int low(int); return low(i); }\n\
                int b(int i) { fn low; return low(i); }\nint c(int i) { int extern low(int); return low(i); }\n\
                int d(int i) { fn *low = 0; return low ? i : 0; }\nint e(int i) { int low; low = i; return low; }\n";
    assert_eq!(reached(unit, "return i", "return -i"), ["a", "b", "c"]);
}

#[test]
fn assembler_code_outside_functions_is_followed() {
    let unit =
        "int g(int);\nasm(\".globl g\\ng: call low\");\nint low(int i) { return i; }\nint f(int i) { return g(i); }\n\
                int apart(int i) { return i; }\n";
    assert_eq!(reached(unit, "call low", "jmp low"), ["f"]);
    assert!(between(unit, &unit.replace("call low", "jmp low")).assembly.contains("g"));
    assert_eq!(reached(unit, "return i", "return -i"), ["f"]);
}

#[test]
fn what_cannot_be_read_hides_nothing() {
    // The parser does not know `_Atomic(char *)`.
    let unit = "typedef unsigned key;\nstruct session { _Atomic(char *)name; key id; };\nstruct user { struct session *s; };\n\
                int f(struct user *u) { return u->s->id; }\nint apart(int i) { return i; }\n";
    assert_eq!(reached(unit, "typedef unsigned", "typedef unsigned char"), ["f"]);
    assert_eq!(reached(unit, "key id;", "int more; key id;"), ["f"]);
}

#[test]
fn a_function_nothing_can_call_is_left_out() {
    let unit = "static const int size = 1;\nstatic int unused(void) { return size; }\n\
                static inline int used(void) { return size; }\nint f(void) { return used(); }\n\
                static int hooked(void) { return size; }\nint (*hook)(void) = hooked;\n\
                static __attribute__((constructor)) void at_start(void) { f(); }\n";
    assert_eq!(reached(unit, "= 1", "= 2"), ["at_start", "f", "hooked", "used"]);
}

#[test]
fn one_more_declaration_changes_nothing() {
    let unit = "int f(int i) { return i; }\nint g(int i) { return f(i); }\n";
    let with = |line: &str| between(unit, &format!("{line}\n{unit}")).functions;
    assert!(with("int f(int i);\nextern int errno_like;\nint puts(const char *);").is_empty());
    // This one says that no code comes after a call.
    assert!(with("int f(int i) __attribute__((noreturn));").contains_key("g"));
    // Called before it is declared, a function returns int.
    let early = "long low(int);\nint g(int i) { return low(i) > 0; }\n";
    let late = "int g(int i) { return low(i) > 0; }\nlong low(int);\n";
    assert_eq!(between(early, late).functions["g"].why, "uses a name before one of the versions declares it");
}

#[test]
fn a_pragma_counts_where_it_holds() {
    let unit =
        "\nstruct s { char c; int i; };\n\nint f(void) { return sizeof(struct s); }\nint g(void) { return 1; }\n";
    let at = |line: usize, pragma: &str| {
        let mut lines: Vec<&str> = unit.split('\n').collect();
        lines[line] = pragma;
        let mut names: Vec<String> = between(unit, &lines.join("\n")).functions.into_keys().collect();
        names.sort();
        names
    };
    assert_eq!(at(0, "#pragma pack(1)"), ["f"]);
    assert!(at(2, "#pragma pack(1)").is_empty(), "no structure comes after it");
    assert!(at(0, "#pragma GCC diagnostic ignored \"-Wall\"").is_empty());
    assert_eq!(at(2, "#pragma GCC optimize(\"fast-math\")"), ["f", "g"]);
    assert_eq!(at(0, "#pragma something new"), ["f", "g"]);

    // In a function, one about a loop holds for that function.
    let unit = "int f(int *p) {\n#pragma omp parallel for\n  for (int i = 0; i < 4; i++) p[i] = i;\n  return 0; }\nint g(int i) { return i; }\n";
    assert!(reached(unit, "parallel for", "simd").is_empty());
}

#[test]
fn the_nearest_change_says_why() {
    let unit = "static int a(int i) { return i; }\nstatic int b(int i) { return a(i); }\n\
                static int c(int i) { return b(i); }\nint d(int i) { return c(i) + b(i); }\n";
    let got = between(unit, &unit.replacen("return i", "return -i", 1)).functions;
    let way = |name: &str| (got[name].distance, got[name].why.as_str());
    assert_eq!(way("b"), (1, "uses a, which changed"));
    assert_eq!(way("c"), (2, "reaches a, which changed, through b"));
    assert_eq!(way("d"), (2, "reaches a, which changed, through b"));
}

#[test]
fn starts_and_unused_variables() {
    let unit =
        "enum { N = 1 };\nstatic int a = N;\nstatic int b;\nint shown = 1;\nextern int other;\nstatic int mine = 1;\n\
                int f(void) { return a + b + other + mine; }\n";
    let starts =
        |from: &str, to: &str| between(unit, &unit.replacen(from, to, 1)).starts.into_iter().collect::<Vec<_>>();
    assert_eq!(starts("N = 1", "N = 2"), ["a"]);
    assert_eq!(starts("b;", "b = 3;"), ["b"]);
    assert!(starts("b;", "b = 0;").is_empty());
    assert_eq!(starts("extern int other;", "int other = 2;"), ["other"]);
    let unused =
        |from: &str, to: &str| between(unit, &unit.replacen(from, to, 1)).unused.into_iter().collect::<Vec<_>>();
    assert_eq!(unused("shown = 1", "shown = 2"), ["shown"]);
    assert!(unused("mine = 1", "mine = 2").is_empty());
}
