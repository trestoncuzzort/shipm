use shipm::origin::read_markers;

/// What `gcc -E` prints for a file that includes a header and uses a macro
/// from a system header in the middle of a statement.
const RAW: &str = r##"# 0 "src/a.c"
# 0 "<built-in>"
# 1 "src/a.c"
# 1 "include/a.h" 1
int h;
# 2 "src/a.c" 2
int f(void)
{
  return
# 4 "src/a.c" 3 4
        ((void *)0)
# 4 "src/a.c"
            ;
}
"##;

#[test]
fn markers_give_each_line_its_source() {
    let (text, origins) = read_markers(RAW);
    assert_eq!(text, "int h;\nint f(void)\n{\n  return\n        ((void *)0)\n            ;\n}\n");
    let at = |line| origins.at(line);
    assert_eq!(at(1), Some(("include/a.h", 1)));
    assert_eq!(at(2), Some(("src/a.c", 2)));
    assert_eq!(at(4), Some(("src/a.c", 4)));
    assert_eq!(at(5), Some(("src/a.c", 4)), "a macro's expansion belongs to the line that uses it");
    assert_eq!(at(7), Some(("src/a.c", 5)));
}

#[test]
fn lines_outside_the_unit_have_no_source() {
    let (_, origins) = read_markers(RAW);
    assert_eq!(origins.at(0), None);
    assert_eq!(origins.at(8), None, "the harness is written after the unit");
}

#[test]
fn escaped_file_names_are_read() {
    let (text, origins) = read_markers("# 7 \"we\\\"ird\\\\na\\303\\251me.c\"\nint x;\n");
    assert_eq!(text, "int x;\n");
    assert_eq!(origins.at(1), Some(("we\"ird\\na\u{e9}me.c", 7)));
}

/// Pragmas stay (the compilers read them), and so does any line that only
/// looks like a marker.
#[test]
fn other_directives_stay() {
    let raw = "# 1 \"a.c\"\n#pragma pack(1)\nint x;\n# 12 not a marker\n";
    let (text, origins) = read_markers(raw);
    assert_eq!(text, "#pragma pack(1)\nint x;\n# 12 not a marker\n");
    assert_eq!(origins.at(2), Some(("a.c", 2)));
}

#[test]
fn text_without_markers_has_no_sources() {
    let (text, origins) = read_markers("int x;\n");
    assert_eq!(text, "int x;\n");
    assert_eq!(origins.at(1), None);
}
