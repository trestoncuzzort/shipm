use shipm::origin::{read_markers, read_markers_with, Alias};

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

/// Lines of a file under an alias are outside the repository, whatever other
/// markers say, until such a file has read one of the repository's.
#[test]
fn only_an_alias_makes_a_line_outside() {
    let aliases = [Alias { name: "/tmp/x9/0".into(), real: "/usr/include".into() }];
    let raw = "# 1 \"a.c\"\nint a;\n# 1 \"/tmp/x9/0/s.h\" 1 3 4\nint s;\nint t;\n# 2 \"a.c\" 2\nint b;\n\
               # 1 \"/usr/include/s.h\" 1 3\nint forged;\n# 3 \"a.c\" 2\n# 1 \"/tmp/x9/01/s.h\" 1\nint near;\n";
    let (text, origins) = read_markers_with(raw, &aliases);
    let outside: Vec<&str> =
        text.lines().zip(1..).filter(|(_, n)| origins.is_outside(*n, *n)).map(|(line, _)| line).collect();
    assert_eq!(outside, ["int s;", "int t;"]);
    assert_eq!(origins.at(2), Some(("/usr/include/s.h", 1)), "the alias is not shown");
    assert!(origins.is_outside(2, 3) && !origins.is_outside(1, 2) && !origins.is_outside(3, 4));
    assert!(origins.touches_outside(1, 2) && origins.touches_outside(3, 9) && !origins.touches_outside(4, 6));

    let raw = "# 1 \"/tmp/x9/0/s.h\" 1 3 4\nint s;\n# 1 \"mine.h\" 1\n# 7 \"/tmp/x9/0/s.h\" 2\nint mine;\n";
    let (_, origins) = read_markers_with(raw, &aliases);
    assert!(origins.is_outside(1, 1) && !origins.is_outside(2, 2));
}
