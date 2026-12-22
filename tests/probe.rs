//! Which functions depend on a value only a check has, read from the two
//! texts of a unit. No tools needed: the texts are written out here as gcc
//! would print them.

use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;
use shipm::probe::{depends, same_code, Probe};

/// The unit `code` stands for: `$L` is `__LINE__`, `$F` is `__FILE__`, `$D`
/// is `__DATE__`, each as it is in a check; the probe compares it with the
/// same code under the other values.
fn unit(code: &str) -> ParsedUnit {
    let checked = code.replace("$L", "0").replace("$F", "\"src/a.c\"").replace("$D", "\"Jan  1 1970\"");
    let mut other = String::new();
    for (i, line) in code.lines().enumerate() {
        let line = line.replace("$L", &(i + 1).to_string());
        other.push_str(&line.replace("$F", "\"/w/src/a.c\"").replace("$D", "@1"));
        other.push('\n');
    }
    pair(&checked, &other)
}

fn pair(checked: &str, other: &str) -> ParsedUnit {
    let (mut unit, tree) = ParsedUnit::with_tree(checked.to_string(), Origins::default()).unwrap();
    unit.probe = Probe::read(&unit, &tree, other, &mut || Ok("__LINE__")).unwrap();
    unit
}

fn why(code: &str) -> Option<String> {
    let unit = unit(code);
    depends("f", &unit, &unit)
}

const HEAD: &str = "typedef unsigned long line_t;\n\
                    void put(const char *file, int line, const char *msg, ...);\n\
                    void send(int n);\nvoid emit(const void *p);\n\
                    char *strrchr(const char *s, int c);\nunsigned long strlen(const char *s);\n\
                    int strcmp(const char *a, const char *b);\n";

/// Real ways to log a position; each stays comparable.
#[test]
fn values_only_handed_on_are_no_dependence() {
    for body in [
        "put($F, $L, \"x\");",
        "put((const char *)($F), (int)($L), $F \":\" \"x\");",
        "put(\"x\", (line_t)($L), \"x\");",
        "put(\"x\", (line_t)(line_t)($L), \"x\");",
        "put(strrchr($F, '/') ? strrchr($F, '/') + 1 : $F, $L, \"x\");",
        "put(&$F[4], $L, \"x\");",
        "put(\"%s %d\", 1, \"x\", $F, $L);",
        "put($F, sizeof($F) - 1, \"x\");",
        "put($F, strlen($F) - 1, \"x\");",
        "const char *file = $F; int line = $L; if (a) put(file, line, \"x\");",
        "static const struct site { const char *f; int l; } here = { $F, .l = $L }; emit(&here);",
        "emit(&(struct site){ $F, $L });",
        "({ if (a) ; else __assert_fail(\"a\", $F, $L, \"f\"); });",
        "_Static_assert(sizeof(int) == 4, \"at \" $F);",
        "(void)$L;",
        "helper($F, $L);",
        "again(3, $L);",
        "va($F, $L);",
        "put(a > 3 ? $D : \"x\", 1, \"x\");",
        "const char *file = $F; put(file != ((void *)0) && a ? file : \"?\", $L, \"x\");",
        "put(name, $L, \"x\");",
    ] {
        let code = format!(
            "{HEAD}static const char name[] = $F;\nextern const char name[];\n\
             static void helper(const char *file, int line) {{ if (file) put(file, line, \"y\"); }}\n\
             static void again(int n, int line) {{ if (n) again(n - 1, line); else send(line); }}\n\
             static void va(const char *fmt, ...) {{ put(fmt, 1, \"y\"); }}\n\
             int f(int a) {{ {body} return a; }}\n"
        );
        assert_eq!(why(&code), None, "{body}");
    }
}

#[test]
fn any_other_use_is_a_dependence() {
    for (body, name) in [
        ("if ($L == 0) return 1;", "__LINE__"),
        ("return $L;", "__LINE__"),
        ("send(a * $L);", "__LINE__"),
        ("send($L == 0 ? 1 : 2);", "__LINE__"),
        ("send($F[0] == 's' ? 1 : 2);", "__FILE__"),
        ("send($F[0]);", "__FILE__"),
        ("put(strrchr($F, '/') ? \"x\" : (a++, \"y\"), 1, \"x\");", "__FILE__"),
        ("put(\"abc\" + $L, 1, \"x\");", "__LINE__"),
        ("return strcmp($D, \"Jan  1 1970\");", "__DATE__"),
        ("return strlen($F);", "__FILE__"),
        ("const char *d = $D; return d[7] == '1';", "__DATE__"),
        ("int l = $L; l++; send(l);", "__LINE__"),
        ("int l[2] = { $L }; return l[0];", "__LINE__"),
        ("extern int put2(int); return put2($L);", "__LINE__"),
        ("void (*send)(int) = keep; send($L);", "__LINE__"),
        ("void (*p)(int) = send; p($L);", "__LINE__"),
        ("void (*line_t)(int) = keep; (line_t)($L);", "__LINE__"),
        ("keep($L); return seen;", "__LINE__"),
        ("read_va(1, $L);", "__LINE__"),
        ("char pad[$L + 1]; return sizeof(pad);", "__LINE__"),
        ("return name[0];", "__FILE__"),
        ("const char *cut = strrchr($F, '/'); if (cut) return 1;", "__FILE__"),
        ("char *(*strrchr)(const char *, int) = look; put(strrchr($F, '/'), 1, \"x\");", "__FILE__"),
        ("cut(strrchr($F, '/')); cut($F);", "__FILE__"),
        ("cut($F); cut(strrchr($F, '/'));", "__FILE__"),
        ("return g();", "__LINE__"),
        ("return ((((($L)))));", "__LINE__"),
    ] {
        let code = format!(
            "{HEAD}static const char name[] = $F;\nstatic int seen;\nstatic void keep(int l) {{ seen = l; }}\n\
             static void read_va(int n, ...) {{ __builtin_va_list ap; __builtin_va_start(ap, n); \
             seen = __builtin_va_arg(ap, int); }}\n\
             static char *look(const char *s, int c) {{ seen = s[c]; return 0; }}\n\
             static void cut(const char *s) {{ if (s) put(s, 1, \"y\"); }}\n\
             static int g(void) {{ return $L; }}\nint f(int a) {{ {body} return a; }}\n"
        );
        let said = why(&code).unwrap_or_else(|| panic!("no dependence seen: {body}"));
        assert!(said.contains(name), "{body}: {said}");
    }
}

/// A function nobody asked about may do what it likes.
#[test]
fn only_what_a_function_reaches_counts() {
    let code = "static int late = $L;\nstatic int g(void) { return late; }\n\
                int f(int a) { return a; }\nint h(void) { return g(); }\n";
    let unit = unit(code);
    assert_eq!(depends("f", &unit, &unit), None);
    let said = depends("h", &unit, &unit).unwrap();
    assert!(said.contains("__LINE__") && said.contains("through"), "{said}");
}

/// In a check `send(0)` and `send(__LINE__)` are the same call.
#[test]
fn a_value_must_not_stand_in_for_another() {
    let version = |arg: &str| unit(&format!("{HEAD}int f(int a) {{\n send({arg}); return a; }}\n"));
    let (zero, line) = (version("0"), version("$L"));
    assert_eq!(depends("f", &line, &line), None);
    assert_eq!(depends("f", &zero, &zero), None);
    for (old, new) in [(&zero, &line), (&line, &zero)] {
        let said = depends("f", old, new).unwrap();
        assert!(said.contains("send gets __LINE__"), "{said}");
    }
    let (size, length) = (version("sizeof($F)"), version("strlen($D)"));
    assert!(depends("f", &size, &length).is_some(), "8 and 11 in a check, anything in a real build");
    // A call that is new altogether shows in the comparison itself.
    let none = unit(&format!("{HEAD}int f(int a) {{ return a; }}\n"));
    assert_eq!(depends("f", &none, &line), None);
}

/// `JOIN(tmp_, __LINE__)` gives each line a name of its own, and in a check
/// every line the same one.
#[test]
fn names_made_from_the_line() {
    let fine = [
        "int t_$L = a;\n",
        "for (int t_$L = 0; t_$L < 2; t_$L++) a++;\n for (int t_$L = 0; t_$L < 3; t_$L++) a++;\n",
        "{ int t_$L = 1; }\n { int t_$L = 2; }\n",
    ];
    for body in fine {
        assert_eq!(why(&format!("int f(int a) {{\n {body} return a; }}\n")), None, "{body}");
    }
    let asks = [
        // Which of two variables it is depends on the line.
        "int t_0 = 1, t_3 = 2;\n return t_$L;\n",
        "int t_0 = 1;\n {{ int t_$L = 2;\n return t_0; }}\n",
        "int t_$L = 1; {\n int t_$L = 2; a = t_$L;\n a = t_$L; }\n",
        "return t_$L(a);\n",
        "extern int t_$L;\n",
        "int t_$L(int);\n",
    ];
    for body in asks {
        let said = why(&format!("int t_0(int); int t_4(int);\nint f(int a) {{\n {body} return a; }}\n"));
        assert!(said.is_some_and(|s| s.contains("__LINE__")), "{body}");
    }
    // The line at which a name is used can be set to that of another one.
    let checked = "int f(void) { int t_0 = 1; { int t_0 = 2; return t_0; } }";
    let other = "int f(void) { int t_12 = 1; { int t_13 = 2; return t_12; } }";
    let shadowed = pair(checked, other);
    assert!(depends("f", &shadowed, &shadowed).is_some());
}

/// The reason ends up in the receipt, which must be the same in every run.
#[test]
fn reasons_do_not_vary() {
    let other: String = (0..40).map(|i| format!("int b{i};\n")).collect();
    let uses: String = (0..40).map(|i| format!("extern int b{i};\n")).collect();
    let sum: String = (0..40).map(|i| format!(" + b{i}")).collect();
    let body = format!("int f(int a) {{ return a{sum}; }}\nconst char *g(void) {{ return \"#\"; }}\n");
    let say = || {
        let unit = pair(&format!("{uses}{body}"), &format!("{other}{body}"));
        assert_eq!(depends("g", &unit, &unit), None);
        depends("f", &unit, &unit).unwrap()
    };
    let first = say();
    assert!((0..10).all(|_| say() == first));
}

/// Where the preprocessor chose other code, what holds it or uses what it
/// declares cannot be compared; the rest can.
#[test]
fn other_code_marks_what_uses_it() {
    let rest = "int f(int a) { word w = a; return w; }\nint h(int a) { return a; }\n";
    let types = pair(&format!("typedef int word;\n{rest}"), &format!("typedef signed char word;\n{rest}"));
    let said = depends("f", &types, &types).unwrap();
    assert!(said.contains("which code is compiled") && said.contains("through word"), "{said}");
    assert_eq!(depends("h", &types, &types), None);

    let extra = pair(rest, &format!("int before;\n{rest}int a_new_one(void) {{ return 1; }}\n"));
    assert_eq!(depends("h", &extra, &extra), None);

    let body = pair(
        "int f(int a) { return a; }\nint h(int a) { return a; }\n",
        "int f(int a) { return a + 1; }\nint h(int a) { return a; }\n",
    );
    assert!(depends("f", &body, &body).is_some());
    assert_eq!(depends("h", &body, &body), None);

    // A pragma acts on everything after it.
    let packed = pair(rest, &format!("#pragma pack(1)\n{rest}"));
    assert!(depends("h", &packed, &packed).is_some());
}

/// Values far down, very many of them, or handed through a long row of
/// functions end the comparison and not the program.
#[test]
fn hostile_sizes_end() {
    let deep = format!("int f(int a) {{ return {}$L{}; }}\n", "(".repeat(3000), ")".repeat(3000));
    assert!(why(&deep).is_some());
    let wide = format!("int f(int a) {{ int t[] = {{ {} }}; return t[a]; }}\n", "$L, ".repeat(20_000));
    assert!(why(&wide).is_some());
    let mut row = String::from("void send(int n);\nstatic void c0(int l) { send(l); }\n");
    for i in 1..2000 {
        row.push_str(&format!("static void c{i}(int l) {{ c{}(l); }}\n", i - 1));
    }
    assert!(why(&format!("{row}int f(int a) {{ c1999($L); return a; }}\n")).is_some());
}

#[test]
fn marks_and_white_space_are_no_difference() {
    assert!(same_code("int x = isdigit(c);", "int\n x = isdigit@(c) ;"));
    assert!(!same_code("int x = isdigit(c);", "int x = isalpha@(c);"));
    assert!(!same_code("int x;", "int x; int y;"));
    assert!(!same_code("int x@;", "int x;"), "a mark in the checked text is the code's own");
}
