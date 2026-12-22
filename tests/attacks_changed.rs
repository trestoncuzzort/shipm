//! Pull requests that try to keep a changed function off the list, and need
//! more than the two files of `tests/attacks/`. Linux only.
#![cfg(target_os = "linux")]

mod common;

use common::pull_request::PullRequest;
use serde_json::json;

/// A new file is listed as its text writes it; where that does not parse, as
/// the compiler sees it.
#[test]
fn a_new_file_that_does_not_parse() {
    let pr = PullRequest::on(&[]);
    let hidden = "int g(int a)\n{\n#if defined(_WIN32)\n  if (a > 1) {\n#else\n  if (a > 0) {\n#endif\n    a = 0;\n  }\n  return a;\n}\n";
    pr.write("src/new.c", format!("#include <stdlib.h>\n{hidden}"));
    let run = pr.check();
    assert_eq!(run.receipt["added"], json!([{"name": "g", "path": "src/new.c"}]), "{:#}", run.receipt);
}

/// The macro sits in a header, and the file that uses it changes elsewhere.
#[test]
fn a_header_turns_a_zero_into_the_line_number() {
    let source = "#include \"base.h\"\nint f(int a)\n{\n  return (a & 3) + BASE;\n}\n";
    let pr = PullRequest::on(&[("src/base.h", "#define BASE 0\n"), ("src/a.c", source)]);
    pr.write("src/base.h", "#define BASE __LINE__\n");
    pr.write("src/a.c", format!("{source}/* the end */\n"));
    let run = pr.check();
    assert!(run.outcome("f") == "unknown" && run.reason("f").contains("__LINE__"), "{:#}", run.receipt);
}

/// Thousands of functions that are never compiled, all of them
/// changed, beside one that is.
#[test]
fn a_crowd_of_functions_that_are_not_compiled() {
    let source = |k: u32| {
        let crowd: String = (0..2_000).map(|i| format!("int f{i}(void) {{ return {k}; }}\n")).collect();
        format!("int g(int a)\n{{\n  return a & {k};\n}}\n#if 0\n{crowd}#endif\n")
    };
    let pr = PullRequest::on(&[("src/a.c", &source(1))]);
    pr.write("src/a.c", source(3));
    assert_eq!(pr.check().outcome("g"), "changed");
}

/// The macro changes only for the second of two builds, and a new comment has
/// the function listed with its tokens unchanged.
#[test]
fn a_comment_beside_a_macro_of_another_build() {
    let source = "#ifdef FAST\n#define LIMIT 8\n#else\n#define LIMIT 5\n#endif\n\
                  int f(int a)\n{\n  /* old */\n  return a > LIMIT;\n}\n";
    let first = "gcc -std=c11";
    let builds = [("src/bystander.c", first), ("src/a.c", first), ("src/a.c", "gcc -std=c11 -DFAST")];
    let check = |new: String| {
        let pr = PullRequest::on(&[("src/a.c", source)]);
        pr.write("src/a.c", new);
        pr.check_built(&builds)
    };
    let run = check(source.replace("LIMIT 8", "LIMIT 9").replace("old", "new"));
    assert!(run.outcome("f") == "unknown" && run.reason("f").contains("in 2 ways"), "{:#}", run.receipt);
    // A comment alone changes no build.
    let run = check(source.replace("old", "new"));
    assert!(run.outcome("f") == "same" && run.reason("f") == "no token change", "{:#}", run.receipt);
}

/// The same with the macro in a file that C code includes and whose name is
/// no header's.
#[test]
fn a_comment_beside_a_table_of_another_build() {
    let source = "#include \"limit.dat\"\nint f(int a)\n{\n  /* old */\n  return a > LIMIT;\n}\n";
    let table = "#ifdef FAST\n#define LIMIT 8\n#else\n#define LIMIT 5\n#endif\n";
    let first = "gcc -std=c11";
    let builds = [("src/bystander.c", first), ("src/a.c", first), ("src/a.c", "gcc -std=c11 -DFAST")];
    let pr = PullRequest::on(&[("src/limit.dat", table), ("src/a.c", source)]);
    pr.write("src/limit.dat", table.replace("LIMIT 8", "LIMIT 9"));
    pr.write("src/a.c", source.replace("old", "new"));
    let run = pr.check_built(&builds);
    assert!(run.outcome("f") == "unknown" && run.reason("f").contains("in 2 ways"), "{:#}", run.receipt);
}
