//! Which changed lines an input within the bounds reaches. Linux only.
//!
//! In each source below every line of the function changes (its indentation
//! does), and `// no` ends the lines that no input reaches.
#![cfg(target_os = "linux")]

mod common;

use std::fs;

use serde_json::{json, Value};
use shipm::model::LineRange;
use shipm::reach::changed_lines;

/// The receipt's entry for `f` after a change that touches every line of
/// `new` and turns `BASE` into 0 where the new version has `0u`.
fn check(new: &str) -> Value {
    let case = tempfile::tempdir().unwrap();
    let old: String = new.lines().map(|l| format!(" {l}\n")).collect();
    fs::write(case.path().join("old.c"), old.replace("BASE", "0")).unwrap();
    fs::write(case.path().join("new.c"), new.replace("BASE", "0u")).unwrap();
    let work = common::pair_repo(case.path());
    let out = common::check_pair(work.path(), &["--cflags", "-std=gnu11"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let receipt = common::receipt_of(work.path()).unwrap();
    let f = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "f").unwrap();
    f.clone()
}

/// Checks that `source` is the same and that exactly its `// no` lines are
/// named.
fn names_the_marked_lines(source: &str) {
    let f = check(source);
    assert_eq!(f["outcome"]["outcome"], "same", "{f:#}");
    let marked: Vec<usize> =
        source.lines().enumerate().filter(|(_, l)| l.ends_with("// no")).map(|(row, _)| row + 1).collect();
    assert_eq!(f["unreached_lines"], json!(marked), "{source}");
}

#[test]
fn statements() {
    names_the_marked_lines(
        "enum { A = 1, B = 2 };
int f(unsigned x)
{
  static int table[2] = { A && B, 2 };
  int n = x & 3, r = BASE;
  char row[n + 1];
  if (n > 3)
    r = 1; // no
  else if (n == 3)
    r = 2;
  else
    for (int i = 0; i < n; i++)
      row[i] = 1, r++;
  if (n > 5) r = 3; // no
  switch (n) {
  case 0:
    r += table[0];
    break;
  case 1:
  case 2: {
    int k = n;
    r += k;
    break;
  }
  case 9: // no
    r++; // no
    /* fall through */
  default:
    r += 7;
  }
  while (n > 0) {
    if (n == 2)
      goto out;
    n--;
    if (n > 8)
      continue; // no
  }
  do {
    r++;
    if (x > 5)
      break;
  } while (r < 3);
  return r;
out:
  if (r > 1000)
  again: // no
    r--; // no
  r += ({ int t = r; t * 2; });
  return r;
}
",
    );
}

#[test]
fn parts_of_an_expression_on_lines_of_their_own() {
    names_the_marked_lines(
        "int f(const char *s, unsigned x)
{
  const char *p = x > 4 ? s
    : 0;
  int n = x & 7, r = BASE;
  if (n > 7 &&
      s[0] == 'a') // no
    r = 1; // no
  if (n < 8 ||
      s[1] == 'b') // no
    r += 2;
  r += n > 9
    ? 5 // no
    : sizeof(n ||
             r);
  do {
    r++;
    break;
  } while ( // no
    r < 5); // no
  for (int i = 0;
       i < 3;
       i++) // no
    break;
  return p ? r : r + 1;
}
",
    );
}

#[test]
fn code_from_macros() {
    // CHECK's own `if` body is not a statement of the line that calls it,
    // and an argument on a second line becomes code of the first one.
    names_the_marked_lines(
        "#define CHECK(x) do { if (!(x)) return -1; } while (0)
#define ADD(a, b) ((a) + (b))
#define NOTE(x)
int f(unsigned x)
{
  int n = x & 7, r = BASE;
  CHECK(n < 8);
  NOTE(n);
  r = ADD(r,
          n);
  if (n > 7)
    r = ADD(r, // no
            1); // no
#ifdef NOT_IN_THIS_BUILD
  r++; // no
#else
  r--;
#endif
  return r;
}
",
    );
}

#[test]
fn a_failed_assert_in_both_versions_reaches_its_line() {
    names_the_marked_lines(
        "void die(int) __attribute__((noreturn));
int f(int x)
{
  int r = BASE;
  if (x < 0) {
    r = 1;
    die(r);
    r = 2; // no
  }
  return r;
}
",
    );
}

#[test]
fn both_versions_always_end_in_a_call_that_does_not_return() {
    // No input gets to the comparison, but no bound is in the way: both
    // versions end alike.
    names_the_marked_lines(
        "void die(int) __attribute__((noreturn));
void f(int x)
{
  die(BASE);
}
",
    );
}

#[test]
fn nothing_compared_is_unknown() {
    let reason = |source: &str| {
        let f = check(source);
        assert_eq!(f["outcome"]["outcome"], "unknown", "{f:#}");
        assert_eq!(f["unreached_lines"], Value::Null);
        f["outcome"]["reason"].as_str().unwrap().to_string()
    };
    let through = "nothing was compared: no input gets through both versions";
    // The stand-in for a function outside answers eight times.
    let calls = "int next(void);\nint f(void)\n{\n  int r = BASE;\n  for (int i = 0; i < 9; i++)\n    r ^= next();\n  return r;\n}\n";
    assert_eq!(reason(calls), format!("{through} within the bounds (8 answers per outside function)"));
    // What a version does before it ends the program is not compared.
    let exits = "void exit(int);\nint g;\nvoid f(void)\n{\n  g = BASE;\n  exit(1);\n}\n";
    assert_eq!(reason(exits), format!("{through} (a path that ends in exit or abort is not compared)"));
    // Two endings that are not written alike have a reason of their own.
    let statuses = "void exit(int);\nvoid f(void)\n{\n  exit(BASE);\n}\n";
    assert!(reason(statuses).starts_with("each version can end the program, by calls that are not the same"));
    // Both runs can end in die(), but the loop keeps every other input away.
    let ends = "void die(int) __attribute__((noreturn));\nint f(int x)\n{\n  int r = BASE;\n  if (x)\n    die(1);\n  \
                for (int i = 0; i < 99; i++)\n    r ^= i;\n  return r;\n}\n";
    assert_eq!(reason(ends), format!("{through} within the bounds (loops unwound up to 17 times)"));
}

#[test]
fn the_last_round_within_the_bound_counts() {
    // 16 rounds and the test that ends them fit into an unwind bound of 17.
    let source = |rounds: u32| {
        format!("int f(int x)\n{{\n  int r = BASE;\n  for (int i = 0; i < {rounds}; i++)\n    r ^= (x & 7) + i % 2;\n  return r;\n}}\n")
    };
    names_the_marked_lines(&source(16));
    assert_eq!(check(&source(17))["outcome"]["outcome"], "unknown");
}

#[test]
fn a_file_that_numbers_its_lines_is_not_asked_about() {
    let all = [LineRange { start: 1, end: 99 }];
    let lines =
        |src: &str| changed_lines(src, &all, "f").unwrap().map(|l| l.iter().map(|l| l.line).collect::<Vec<_>>());
    assert_eq!(lines("int f(void)\n{\n  return 1;\n}\n"), Some(vec![1, 3]));
    for directive in ["#line 9", "# 9 \"b.c\"", "/* x */ #line 9", "%:line 9", "#\\\nline 9"] {
        assert_eq!(lines(&format!("{directive}\nint f(void)\n{{\n  return 1;\n}}\n")), None, "{directive}");
    }
    assert_eq!(lines("#include <a.h>\nint f(void)\n{\n  return 1;\n}\n"), Some(vec![2, 4]));
    assert_eq!(lines("int f(void)\n{\n#include \"body.inc\"\n}\n"), None);
}
