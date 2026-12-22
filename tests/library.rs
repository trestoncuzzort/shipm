use std::collections::BTreeSet;

use shipm::library::{definitions, open, Open, Uses};
use shipm::rename::Unit;

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

/// `names`, each with any number.
fn all_of(names: &[&str]) -> Open {
    Open { names: set(names), numbers: set(names) }
}

const ALL: &[&str] = &[
    "isalnum",
    "isalpha",
    "isblank",
    "iscntrl",
    "isdigit",
    "isgraph",
    "islower",
    "isprint",
    "ispunct",
    "isspace",
    "isupper",
    "isxdigit",
    "tolower",
    "toupper",
    "strcmp",
    "strncmp",
    "strcasecmp",
    "strncasecmp",
    "memcmp",
];

#[test]
fn only_what_the_code_calls_is_defined() {
    let uses = Uses { numbers: set(&["memcmp", "isdigit"]), any_character: set(&["isalpha", "tolower"]) };
    let opened = open(&set(&["isalpha", "isspace", "memcmp", "strcmp", "strlen", "malloc"]), uses);
    assert_eq!(opened.names, set(&["isalpha", "memcmp"]));
    assert_eq!(definitions(&all_of(&[]), true), "");
    let one = definitions(&all_of(&["strcmp"]), false);
    assert!(one.contains("int strcmp(") && !one.contains("int memcmp(") && !one.contains("shipm_look_up"), "{one}");
}

#[test]
fn a_character_test_gives_1_where_no_code_can_tell() {
    let open = |numbers| definitions(&Open { names: set(&["isalpha"]), numbers }, false);
    assert!(open(set(&["isalpha"])).contains("? 0 : any ? any : 1;"));
    assert!(open(set(&[])).contains("? 0 : 1;"));
}

#[test]
fn a_number_is_seen_unless_the_code_only_asks_about_zero() {
    let seen = |body: &str| {
        let text = format!(
            "int isalpha(int c);\nint strcmp(const char *a, const char *b);\nint g(int c) {{ return isalpha(c); }}\n\
             int f(int c, const char *a, const char *b)\n{{\n  {body}\n}}\n"
        );
        Uses::of(&Unit::parse(text).unwrap(), "f").unwrap().numbers
    };
    for body in [
        "if (isalpha(c)) return 1; return 0;",
        "while (!(isalpha(c))) c++; return c;",
        "do c++; while (isalpha(c)); return c;",
        "for (; isalpha(c); c++) ; return c;",
        "return isalpha(c) ? 1 : 2;",
        "return isalpha(c) && c > 3;",
        "return !!isalpha(c) + (isalpha(c) != 0) + (0 == isalpha(c));",
        "return strcmp(a, b) < 0 || strcmp(b, a) >= 0;",
        "return 0 < strcmp(a, b);",
    ] {
        assert_eq!(seen(body), set(&[]), "{body}");
    }
    for body in [
        "return isalpha(c);",
        "return (isalpha)(c);",
        "return (isalpha(c));",
        "return isalpha(c) ?: 2;",
        "return isalpha(c) > 0;",
        "return isalpha(c) == 1024;",
        "return isalpha(c) & 1;",
        "return isalpha(c) + 1;",
        "switch (isalpha(c)) { case 1: return 1; } return 0;",
        "return ({ isalpha(c); });",
        "int (*test)(int) = isalpha; return test(c);",
        "return c ? isalpha(c) : 0;",
        "return g(c);",
        "c = isalpha(c); return !c;",
    ] {
        assert_eq!(seen(body), set(&["isalpha"]), "{body}");
    }
    for body in ["return strcmp(a, b);", "return strcmp(a, b) == -1;", "return strcmp(a, b) > 1;"] {
        assert_eq!(seen(body), set(&["strcmp"]), "{body}");
    }
    // A table holds the function for whoever reads it.
    let table = "int isalpha(int c);\nint (*const tests[])(int) = {isalpha};\nint f(int c) { return tests[0](c); }\n";
    assert_eq!(Uses::of(&Unit::parse(table.into()).unwrap(), "f").unwrap().numbers, set(&["isalpha"]));
}

#[test]
fn only_a_cast_to_unsigned_char_keeps_a_character_in_the_table() {
    let any = |call: &str| {
        let text = format!("int tolower(int c);\nint f(int c, const char *s) {{ return {call}; }}\n");
        !Uses::of(&Unit::parse(text).unwrap(), "f").unwrap().any_character.is_empty()
    };
    assert!(!any("tolower((unsigned char)c)") && !any("tolower((unsigned  char)*s) + tolower((unsigned char)s[1])"));
    for call in [
        "tolower(c)",
        "tolower(*s)",
        "tolower((char)c)",
        "tolower((unsigned)c)",
        "tolower((unsigned char)c - 1)",
        "tolower(((unsigned char)c, c))",
        "tolower(*(unsigned char *)s)",
        "tolower((unsigned char)c) + tolower(c)",
        "(tolower)((unsigned char)c)",
    ] {
        assert!(any(call), "{call}");
    }
}

/// Versions that run in either order are compared only once both have run.
#[test]
fn how_far_out_a_character_may_be_is_asked_of_the_new_version_after_the_old_one() {
    assert!(definitions(&all_of(&["isalpha"]), true).contains("else if (shipm_side == 1 && shipm_second) {"));
    assert!(definitions(&all_of(&["isalpha"]), false).contains("else if (shipm_side == 1) {"));
}

/// Each definition beside glibc's function: the same truth for every
/// character, the same sign for every pair of texts, whatever number is taken.
#[cfg(target_os = "linux")]
#[test]
fn definitions_agree_with_glibc_but_for_the_number() {
    let mut text = definitions(&all_of(ALL), false);
    for name in ALL {
        text = text.replace(&format!("int {name}("), &format!("int our_{name}("));
    }
    let tests: String = ALL[..12]
        .iter()
        .map(|n| format!("  for (int c = -128; c < 256; c++)\n    if (!(our_{n})(c) != !({n})(c)) bad(\"{n}\", c);\n"))
        .collect();
    let program = format!(
        r#"#define _GNU_SOURCE
#include <ctype.h>
#include <stdio.h>
#include <string.h>
#include <strings.h>
#define __CPROVER_assert(holds, what) ((void)0)
#define __CPROVER_precondition(holds, what) ((void)0)
int shipm_side, number;
int __CPROVER_uninterpreted_shipm_character(int which, int c) {{ return number; }}
{text}
int __CPROVER_uninterpreted_shipm_order(int w, unsigned long n, shipm_bytes a, shipm_bytes b, int m) {{ return number; }}
static int failed;
static void bad(const char *what, int k) {{ printf("%s %d (any number: %d)\n", what, k, number); failed = 1; }}
static int sign(int x) {{ return (x > 0) - (x < 0); }}
static void compare(void)
{{
{tests}  for (int c = -1; c < 256; c++)
    if ((our_tolower)(c) != (tolower)(c) || (our_toupper)(c) != (toupper)(c)) bad("case", c);
  for (int c = -128; c < -1; c++)
    if (number && ((our_tolower)(c) != (tolower)(c) || (our_toupper)(c) != (toupper)(c))) bad("negative case", c);
  static const char *const s[] = {{"", "a", "A", "ab", "aB", "b", "a\xff", "a\x7f", "[", "_", "abcdefghijklmnopqrs", "abcdefghijklmnopqrz"}};
  for (int i = 0; i < 12; i++)
    for (int j = 0; j < 12; j++) {{
      char a[32] = "", b[32] = "";
      strcpy(a, s[i]);
      strcpy(b, s[j]);
      if (sign(our_strcmp(a, b)) != sign(strcmp(a, b))) bad("strcmp", i * 100 + j);
      if (sign(our_strcasecmp(a, b)) != sign(strcasecmp(a, b))) bad("strcasecmp", i * 100 + j);
      for (unsigned long n = 0; n < 21; n++) {{
        if (sign(our_strncmp(a, b, n)) != sign(strncmp(a, b, n))) bad("strncmp", i * 100 + j);
        if (sign(our_strncasecmp(a, b, n)) != sign(strncasecmp(a, b, n))) bad("strncasecmp", i * 100 + j);
        if (sign(our_memcmp(a, b, n)) != sign(memcmp(a, b, n))) bad("memcmp", i * 100 + j);
      }}
    }}
}}
int main(void)
{{
  static const int numbers[] = {{0, 1, -1, 1024, 2147483647, -2147483647 - 1}};
  for (int k = 0; k < 6; k++) {{
    number = numbers[k];
    compare();
  }}
  return failed;
}}
"#
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.c"), program).unwrap();
    let built = std::process::Command::new("gcc")
        .args(["-w", "-fno-builtin", "-o", "t", "t.c"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = std::process::Command::new(dir.path().join("t")).output().unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stdout));
}
