use shipm::cfuncs::{functions, no_return_names, prototypes};

#[test]
fn functions_declared_not_to_return() {
    let src = "void die(const char *why) __attribute__((noreturn));\n\
               extern void bail(int) __attribute__ ((__noreturn__));\n\
               _Noreturn void fatal(void);\n\
               [[noreturn]] void stop(void);\n\
               static void quit(void) __attribute__((noreturn)) { for (;;) {} }\n\
               int noreturn_count(int noreturn_flag);\n\
               int add(int a, int b) { int noreturn = a; return noreturn + b; }\n";
    let names: Vec<String> = no_return_names(src).unwrap().into_iter().collect();
    assert_eq!(names, ["bail", "die", "fatal", "quit", "stop"]);
}

#[test]
fn prototypes_are_declarations_of_functions() {
    let src = "int ext(int a, const char *s);\n\
               static char *name(void);\n\
               extern void log_it(int, ...);\n\
               int defined(void) { return 0; }\n\
               int (*fp)(int);\n\
               int x, twice(int), y;\n\
               #ifdef X\nunsigned long hidden(void) __attribute__((pure));\n#endif\n";
    let found = prototypes(src).unwrap();
    let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["ext", "name", "log_it", "twice", "hidden"], "no definitions, no function pointers");
    assert_eq!(found[0].return_type, "int");
    assert_eq!(found[0].params.len(), 2);
    assert_eq!(found[0].params[1].type_text, "const char *");
    assert_eq!(found[1].return_type, "char *");
    assert!(found[1].is_static);
    assert!(found[1].params.is_empty());
    assert_eq!(found[2].params[1].type_text, "...");
    assert_eq!(found[2].params[0].name, "");
    assert_eq!(found[4].return_type, "unsigned long");
}

#[test]
fn finds_static_and_params() {
    let fns = functions("static int add(int a, unsigned b) { return a + b; }\n").unwrap();
    assert_eq!(fns.len(), 1);
    let f = &fns[0];
    assert_eq!(f.name, "add");
    assert!(f.is_static);
    assert_eq!(f.return_type, "int");
    assert_eq!(f.params.len(), 2);
    assert_eq!((f.params[0].name.as_str(), f.params[0].type_text.as_str()), ("a", "int"));
    assert_eq!((f.params[1].name.as_str(), f.params[1].type_text.as_str()), ("b", "unsigned"));
    assert_eq!((f.start_line, f.end_line), (1, 1));
}

#[test]
fn ignores_prototypes() {
    let src = "int add(int a, int b);\nextern int sub(int, int);\nint one(void)\n{\n  return 1;\n}\n";
    let fns = functions(src).unwrap();
    let names: Vec<&str> = fns.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["one"]);
    assert_eq!((fns[0].start_line, fns[0].end_line), (3, 6));
    assert!(!fns[0].is_static);
    assert!(fns[0].params.is_empty(), "(void) means no parameters");
}

#[test]
fn comment_does_not_change_token_hash() {
    let a = &functions("int f(void) { return 1; }").unwrap()[0];
    let b = &functions("int f(void)\n{\n  /* note */\n  return 1; // why\n}\n").unwrap()[0];
    let c = &functions("int f(void) { return 2; }").unwrap()[0];
    assert_eq!(a.token_hash, b.token_hash);
    assert_ne!(a.token_hash, c.token_hash);
    assert_eq!(a.token_hash.len(), 64);
}

#[test]
fn signature_change_changes_token_hash() {
    let a = &functions("int f(int x) { return x; }").unwrap()[0];
    let b = &functions("int f(long x) { return x; }").unwrap()[0];
    assert_ne!(a.token_hash, b.token_hash);
}

#[test]
fn pointer_return_and_pointer_params() {
    let src = "static const char *name(const unsigned char *buf, int n[]) { return 0; }";
    let f = &functions(src).unwrap()[0];
    assert_eq!(f.name, "name");
    assert_eq!(f.return_type, "const char *");
    assert_eq!(f.params[0].type_text, "const unsigned char *");
    assert_eq!(f.params[0].name, "buf");
    assert_eq!(f.params[1].type_text, "int *", "array parameters decay to pointers");
    assert_eq!(f.params[1].name, "n");
}

#[test]
fn functions_inside_preprocessor_conditionals_are_found() {
    let src = "#ifdef HAVE_X\nint x(void) { return 1; }\n#else\nint y(void) { return 2; }\n#endif\n";
    let names: Vec<String> = functions(src).unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(names, vec!["x", "y"]);
}
