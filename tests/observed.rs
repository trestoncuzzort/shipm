use shipm::observed::unseen;
use shipm::rename::Unit;

/// Why a `same` for `f` does not hold when both versions read so.
fn why(text: &str) -> Option<String> {
    let unit = Unit::parse(text.into()).unwrap();
    unseen("f", &unit, &unit).unwrap()
}

#[test]
fn a_volatile_object_is_seen_however_it_is_reached() {
    for (what, text) in [
        ("pin", "extern volatile unsigned pin;\nvoid f(void) { pin = 0; }"),
        ("limit", "const volatile int limit = 5;\nint f(int x) { return x ^ limit; }"),
        ("volatile", "void f(void) { *(volatile unsigned *)0x4000 = 1; }"),
        ("volatile", "void f(volatile unsigned char *p) { *p = 1; }"),
        ("__volatile__", "void f(void) { extern __volatile__ int pin; pin = 0; }"),
        ("control", "typedef volatile unsigned reg32;\nreg32 control;\nvoid f(void) { control = 0; }"),
        ("reg32", "typedef volatile unsigned reg32;\nvoid f(reg32 *r) { *r = 0; }"),
        ("port", "struct port { int a; volatile int b; };\nvoid f(struct port *p) { p->b = 0; }"),
        ("port_t", "typedef struct { volatile int b; } port_t;\nvoid f(port_t *p) { p->b = 0; }"),
        ("board", "struct board { struct port *p; };\nstruct port { volatile int b; };\nvoid f(struct board *b) { b->p->b = 0; }"),
        ("regs", "volatile int *regs(void);\nvoid f(void) { regs()[1] = 0; }"),
        ("pin", "volatile int pin;\nstatic void set(void) { pin = 1; }\nvoid f(void) { set(); }"),
        ("count", "_Atomic int count;\nvoid f(void) { count++; }"),
        ("__sync_lock_release", "int l;\nvoid f(void) { __sync_lock_release(&l); }"),
        ("__atomic_thread_fence", "void f(void) { __atomic_thread_fence(5); }"),
    ] {
        let said = why(text).unwrap_or_else(|| panic!("nothing said of {text}"));
        assert!(said.starts_with(&format!("the code uses {what}: ")), "{text}\n{said}");
    }
}

#[test]
fn code_that_reaches_none_is_left_alone() {
    for text in [
        "volatile int pin;\nvoid g(void) { pin = 1; }\nint f(int x) { return x; }",
        "int f(int x) { __asm__ __volatile__(\"\" : : \"r\"(x) : \"cc\"); return x; }",
        "int f(int x) { asm inline volatile(\"\"); return x; }",
        "volatile int pin;\nstruct s { int pin; };\nint f(struct s *a, struct s b) { return a->pin + b.pin; }",
        "struct port { volatile int b; };\nint f(int port) { return port; }",
        "typedef int number;\ntypedef volatile int reg;\nnumber f(number x) { return x; }",
        "int f(int x) { return x ? 'v' : \"volatile\"[0]; }",
    ] {
        assert_eq!(why(text), None, "{text}");
    }
}

#[test]
fn a_barrier_for_the_compiler_is_named() {
    for clobber in [r#""memory""#, r#""cc", "memory""#, r#""mem" "ory""#, r#""\x6demory""#] {
        let said = why(&format!("void f(void) {{ __asm__ volatile(\"\" : : : {clobber}); }}"));
        assert!(said.is_some_and(|s| s.contains("a memory clobber")), "{clobber}");
    }
    assert_eq!(why("int memory; void f(int x) { __asm__(\"\" : \"+r\"(x)); memory = x; }"), None);
}

#[test]
fn a_built_in_function_that_cbmc_works_out_otherwise_is_named() {
    let said = why("int f(float x) { return __builtin_signbit(x); }").unwrap();
    assert!(said.starts_with("the code calls __builtin_signbit, "), "{said}");
    assert!(why("void f(char *p) { __builtin___memcpy_chk(p, \"a\", 2, 1); }").is_some());
    assert_eq!(why("int f(double x) { return __builtin_isnan(x); }"), None);
}
