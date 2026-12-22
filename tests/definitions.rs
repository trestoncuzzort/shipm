use shipm::definitions::definitions;

fn names(unit: &str) -> Vec<String> {
    definitions(unit).unwrap().into_iter().map(|d| d.name).collect()
}

#[test]
fn every_shape_of_a_definition() {
    for (unit, name) in [
        ("static inline int f(int a) { return a; }", "f"),
        ("int f(int a) <% return a; %>", "f"),
        ("char * __attribute__ ((cold)) f(void) { return 0; }", "f"),
        ("__attribute__((noinline)) int f(void) { return 0; }", "f"),
        ("int (f)(int a) { return a; }", "f"),
        ("int (*const f(int a))(int) { return 0; }", "f"),
        ("int (*f(void))[3] { return 0; }", "f"),
        ("int (__attribute__((cold)) f)(int a) { return a; }", "f"),
        ("struct s { int x; } f(void) { struct s v = { 1 }; return v; }", "f"),
        ("struct s f(struct t { int x; } *p) { return *p; }", "f"),
        ("int f(a, b) int a; struct s { int x; } *b; { return a; }", "f"),
        ("int f(a, g) int a; int (*g)(int); { return a; }", "f"),
        ("f(a) { return a; }", "f"),
    ] {
        assert_eq!(names(unit), [name], "{unit}");
        let span = definitions(unit).unwrap()[0].span.clone();
        assert_eq!(span, 0..unit.len(), "{unit}");
    }
}

#[test]
fn what_is_no_definition() {
    for unit in [
        "int f(int a);",
        "int a[] = { 1, 2 };",
        "struct s { int (*f)(int); };",
        "struct __attribute__((packed)) s { int x; } v = { 1 };",
        "enum e : unsigned { A = (1), B };",
        "typeof(int) x; _Static_assert(1, \"{\"); int (*g)(int) = 0;",
        "__asm__(\"f: {\");",
        "# pragma GCC diagnostic ignored \"x\" ( {\nint x;",
    ] {
        assert_eq!(names(unit), [""; 0], "{unit}");
    }
}

#[test]
fn text_that_holds_braces() {
    let unit = "const char *s = \"}{\"; int c = '{'; int n = 1'000;\nconst char *r = R\"x( } \" )x\";\n\
                int f(int a) { return a << 1 <: s :> + '}'; }\n# pragma it's\nint g(void) { return 0; }\n";
    assert_eq!(names(unit), ["f", "g"]);
    assert_eq!(definitions("int f(void) { return (1; }"), None);
    assert_eq!(definitions("int f(void) { return 1; }}"), None);
}
