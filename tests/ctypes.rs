use shipm::ctypes::{global_type, number_text, size_of, Typedefs};

#[test]
fn a_pointer_or_an_array_has_the_type_of_its_elements() {
    let types = Typedefs::from_unit(
        "typedef unsigned char u8;\ntypedef u8 *bytes;\ntypedef enum { A } mode;\nstruct s { int a; };",
    )
    .unwrap();
    for (c_type, number) in [
        ("u8 *", Some("unsigned char")),
        ("const u8 **", Some("unsigned char")),
        ("u8 [][]", Some("unsigned char")),
        ("bytes", Some("unsigned char")),
        ("u8", Some("unsigned char")),
        ("mode", Some("enum")),
        // These say it themselves, or have none.
        ("const char *", None),
        ("int []", None),
        ("int", None),
        ("struct s", None),
    ] {
        assert_eq!(types.number_type(c_type).as_deref(), number, "{c_type}");
    }
    for (c_type, number) in
        [("const char *", Some("char")), ("int []", Some("int")), ("double", Some("double")), ("struct s", None)]
    {
        assert_eq!(number_text(c_type).as_deref(), number, "{c_type}");
    }
}

#[test]
fn a_global_is_written_by_its_type() {
    for (decl, c_type) in [
        ("static volatile unsigned int head;", "unsigned int"),
        ("u8 table[4] = { 1, 2 };", "u8 []"),
        ("extern int grid[2][3];", "int [][]"),
        ("int (row)[3];", "int []"),
        ("", ""),
    ] {
        assert_eq!(global_type(decl), c_type, "{decl}");
    }
}

#[test]
fn the_size_of_a_number_is_known_or_not_said() {
    for (c_type, size) in [
        ("char", Some(1)),
        ("_Bool", Some(1)),
        ("unsigned short int", Some(2)),
        ("signed", Some(4)),
        ("float", Some(4)),
        ("long long unsigned int", Some(8)),
        ("double", Some(8)),
        ("unsigned __int128", Some(16)),
        ("enum mode", None),
        ("struct s", None),
        ("void", None),
        ("", None),
    ] {
        assert_eq!(size_of(c_type), size, "{c_type}");
    }
}

#[test]
fn a_kernel_header_renames_no_built_in_type() {
    // The parser takes `__signed__` for the type and `char` for the name.
    let types = Typedefs::from_unit(
        "typedef __signed__ char __s8;\ntypedef __signed__ short __s16;\n__extension__ typedef __signed__ long long __s64;\n\
         typedef __signed__ int __s32;\n",
    )
    .unwrap();
    for c_type in ["const char *", "char", "short", "int", "long long"] {
        assert_eq!(types.number_type(c_type), None, "{c_type}");
        assert_eq!(types.base_type(c_type), None, "{c_type}");
    }
}

#[test]
fn an_argument_list_is_one_by_any_name() {
    let unit = "typedef __builtin_va_list __gnuc_va_list;\ntypedef __gnuc_va_list va_list;\ntypedef int list;\n";
    let types = Typedefs::from_unit(unit).unwrap();
    for c_type in ["__builtin_va_list", "__gnuc_va_list", "va_list", "const va_list"] {
        assert!(types.is_argument_list(c_type), "{c_type}");
    }
    for c_type in ["list", "int", "void **", "const char *", "..."] {
        assert!(!types.is_argument_list(c_type), "{c_type}");
    }
}

/// What outside code may write is decided by these. A `const` that only a
/// typedef says is not seen, which leaves the parameter one that is written.
#[test]
fn what_a_pointer_leads_to_is_told_by_its_type() {
    let unit = "typedef struct { int a; } plain_t;\nstruct deep { struct inner { char *p; } in; };\n\
                typedef struct deep *deep_p;\ntypedef const int cint;\ntypedef _Bool flag;\ntypedef int *ints;\n";
    let types = Typedefs::from_unit(unit).unwrap();
    let to = |text: &str| types.pointed(text).map(|p| (p.constant, p.holds_pointer, p.is_bool));
    for number in ["int", "struct deep", "plain_t", "void (*)(int)", "double"] {
        assert_eq!(to(number), None, "{number}");
    }
    for written in
        ["int *", "void *", "plain_t *", "ints", "cint *", "long double *", "int *const", "unsigned char *restrict"]
    {
        assert_eq!(to(written), Some((false, false, false)), "{written}");
    }
    for constant in ["const int *", "int const *", "const void *restrict", "const plain_t *"] {
        assert_eq!(to(constant), Some((true, false, false)), "{constant}");
    }
    for deep in ["char **", "struct deep *", "deep_p", "struct unknown *", "ints *"] {
        assert_eq!(to(deep).map(|p| p.1), Some(true), "{deep}");
    }
    assert_eq!(to("flag *"), Some((false, false, true)));
}
