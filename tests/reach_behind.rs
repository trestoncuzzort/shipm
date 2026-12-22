//! Which changed lines count for a function that is compared because of
//! something it reaches: a helper's, an entry of a table. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;

use serde_json::{json, Value};

/// The receipt's entry for `f` between the two versions of a file.
fn check(old: &str, new: &str) -> Value {
    let case = tempfile::tempdir().unwrap();
    fs::write(case.path().join("old.c"), old).unwrap();
    fs::write(case.path().join("new.c"), new).unwrap();
    let work = common::pair_repo(case.path());
    let out = common::check_pair(work.path(), &["--cflags", "-std=gnu11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(work.path()).unwrap();
    let f = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "f");
    f.unwrap_or_else(|| panic!("{receipt:#}")).clone()
}

/// Writes `new` in place of `old` in `source`, checks that `f` is the same,
/// and gives the lines its receipt names as unreached.
fn unreached(source: &str, old: &str, new: &str) -> Value {
    assert_eq!(source.matches(old).count(), 1, "{old}");
    let f = check(source, &source.replace(old, new));
    assert_eq!(f["outcome"]["outcome"], "same", "{f:#}");
    f["unreached_lines"].clone()
}

const HELPERS: &str = "static int far(int n)
{
  if (n > 100)
    return n + 1;
  return n;
}
static int near(int n)
{
  return far(n) + 1;
}
int f(int n)
{
  return near(n & 15);
}
";

#[test]
fn a_helper_line_past_what_the_callers_hand_it() {
    assert_eq!(unreached(HELPERS, "return n + 1;", "return n + 2;"), json!([4]));
    assert_eq!(unreached(HELPERS, "n > 100", "100 < n"), json!([]));
    // Two helpers changed, and what is named is a line of the farther one.
    let both = HELPERS.replace("return far(n) + 1", "return 1 + far(n)").replace("n + 1;", "n + 3;");
    let f = check(HELPERS, &both);
    assert_eq!((&f["outcome"]["outcome"], &f["unreached_lines"]), (&json!("same"), &json!([4])), "{f:#}");
}

#[test]
fn a_new_helper_is_asked_about() {
    let new = HELPERS.replace("return far(n) + 1;", "return far(n) + one(n);").replace(
        "static int near",
        "static int one(int n)\n{\n  if (n == 77)\n    return 2;\n  return 1;\n}\nstatic int near",
    );
    let f = check(HELPERS, &new);
    assert_eq!((&f["outcome"]["outcome"], &f["unreached_lines"]), (&json!("same"), &json!([10])), "{f:#}");
}

#[test]
fn a_helper_line_no_build_compiles() {
    let source = HELPERS.replace("  return n;\n", "#ifdef NEVER\n  n = 1;\n#endif\n  return n;\n");
    let new = source.replace("n = 1;", "n = 2;").replace("return n + 1;", "return 1 + n;");
    let f = check(&source, &new);
    assert_eq!((&f["outcome"]["outcome"], &f["unreached_lines"]), (&json!("same"), &json!([4, 6])), "{f:#}");
}

/// What changed has no line of its own in a definition of the file.
#[test]
fn what_no_line_shows_is_not_known() {
    let source = "#define FAR 100
enum { STEP = 1 };
typedef int number;
static int far(int n)
{
  if (n > FAR)
    return n + STEP;
  return (number)n;
}
int f(int n)
{
  return far(n & 15);
}
";
    for (old, new) in [("FAR 100", "FAR 101"), ("STEP = 1", "STEP = 2"), ("typedef int", "typedef signed")] {
        assert_eq!(unreached(source, old, new), Value::Null, "{new}");
        // Nor is it when the function's own lines are, all of them.
        let both = source.replace(old, new).replace("far(n & 15)", "far(15 & n)");
        let f = check(source, &both);
        assert_eq!((&f["outcome"]["outcome"], &f["unreached_lines"]), (&json!("same"), &Value::Null), "{f:#}");
    }
}

const TABLE: &str = "static const int table[6] = {
  10,
  20,
  30, 40,
  50,
  60,
};
int f(unsigned i)
{
  return table[i & 3];
}
";

#[test]
fn an_entry_of_a_table() {
    assert_eq!(unreached(TABLE, "  50,", "  51,"), json!([5]));
    assert_eq!(unreached(TABLE, "  20,", "  0x14,"), json!([]));
    // Only the entry that changed counts, not the one beside it.
    let six = TABLE.replace("i & 3", "i & 1");
    assert_eq!(unreached(&six, "30, 40", "30, 41"), json!([4]));
    let three = TABLE.replace("i & 3", "i % 3");
    assert_eq!(unreached(&three, "30, 40", "30, 41"), json!([4]));
    assert_eq!(unreached(&three, "30, 40", "0x1e, 40"), json!([]));
    // An index that does more than say which entry.
    let step = "int entry = table[i > 3 ? i++, 0 : (i && i < 3)];\n  return entry + i;";
    let step = TABLE.replace("return table[i & 3];", step);
    assert_eq!(unreached(&step, "  30, 40", "  31, 40"), json!([4]));
    assert_eq!(unreached(&step, "  20,", "  0x14,"), json!([]));
}

#[test]
fn an_entry_of_a_table_of_functions() {
    let source = "static int add(int n) { return n + 1; }
static int low(int n) { return n & 1; }
static int bit(int n) { return n & 1; }
static int (*const ops[])(int) = {
  add, low,
  add,
};
int f(unsigned i, int n)
{
  return ops[1 + i % 1](n & 7);
}
";
    // `add` beside it is the same entry as before, and is not read.
    assert_eq!(unreached(source, "  add, low,", "  add, bit,"), json!([]));
    assert_eq!(unreached(source, "  add,\n}", "  bit,\n}"), json!([6]));
}

#[test]
fn a_table_read_in_a_way_that_is_not_followed() {
    let sources = [
        TABLE.replace("return table[i & 3];", "const int *p = table;\n  return p[i & 3];"),
        TABLE.replace("return table[i & 3];", "return i < sizeof table / sizeof *table - 2;"),
        TABLE.replace("  10,", "  [0] = 10,"),
        TABLE.replace("table[6]", "table[3][2]").replace("table[i & 3]", "table[i & 1][0]"),
    ];
    for source in sources {
        assert_eq!(unreached(&source, "  50,", "  51,"), Value::Null, "{source}");
    }
    // Where no input reads it at all, no entry of it is reached.
    let never = TABLE.replace("return table[i & 3];", "const int *p = table;\n  return i % 4 > 3 ? p[i] : 0;");
    let never = never.replace("const int *p = table;\n  return", "return").replace("p[i]", "*table");
    assert_eq!(unreached(&never, "  50,", "  51,"), json!([5]));
}

#[test]
fn a_table_that_a_declaration_reads() {
    let source = TABLE.replace("int f(", "enum { COUNT = sizeof table / sizeof *table };\nint f(");
    let source = source.replace("table[i & 3]", "(i & 3) < COUNT").replace("table[6]", "table[]");
    assert_eq!(unreached(&source, "  60,", "  60, 70,"), Value::Null);
}

#[test]
fn a_constant() {
    let source = "static const int limit = 100;
int f(unsigned i)
{
  if ((i & 15) > 20)
    return limit;
  return 0;
}
";
    assert_eq!(unreached(source, "= 100", "= 101"), json!([1]));
    assert_eq!(unreached(&source.replace("> 20", "> 200 && i < limit"), "= 100", "= 101"), json!([1]));
    assert_eq!(unreached(&source.replace("> 20", "> limit"), "= 100", "= 101"), json!([]));
    assert_eq!(unreached(&source.replace("> 20", "> *&limit"), "= 100", "= 101"), Value::Null);
}
