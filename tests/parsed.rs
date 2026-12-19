use shipm::cfuncs::{functions, no_return_names, prototypes};
use shipm::ctypes::{Kind, Typedefs};
use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;
use shipm::rename::Unit;

const UNIT: &str = "typedef unsigned int u32;\n\
                    void die(const char *why) __attribute__((noreturn));\n\
                    int ext(int a);\n\
                    static int counter;\n\
                    extern int shared;\n\
                    static u32 step(u32 x) { counter++; return x - 1; }\n\
                    int f(int a) { if (a < 0) die(\"negative\"); return ext(a) + (int)step((u32)a) + shared; }\n";

#[test]
fn one_parse_reads_what_each_reader_reads() {
    // A unit is parsed once and read for everything the check needs; each
    // part must match what the reader that parses on its own gives.
    let parsed = ParsedUnit::new(UNIT.to_string(), Origins::default()).unwrap();
    assert_eq!(parsed.functions, functions(UNIT).unwrap());
    assert_eq!(parsed.prototypes, prototypes(UNIT).unwrap());
    assert_eq!(parsed.no_return, no_return_names(UNIT).unwrap());
    let types = Typedefs::from_unit(UNIT).unwrap();
    assert_eq!(parsed.types.classify("u32"), types.classify("u32"));
    assert_eq!(parsed.types.classify("u32"), Kind::Int { c_type: "u32".into() });
    assert_eq!(parsed.types.base_type("u32").as_deref(), Some("unsigned int"));
    let unit = Unit::parse(UNIT.to_string()).unwrap();
    assert_eq!(parsed.unit.defined_functions(), unit.defined_functions());
    assert_eq!(parsed.unit.file_scope_variables(), unit.file_scope_variables());
    assert_eq!(parsed.unit.names_used("f"), unit.names_used("f"));
    assert_eq!(parsed.unit.strip_static(&["step"]), unit.strip_static(&["step"]));
}
