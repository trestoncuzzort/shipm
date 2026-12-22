//! Pull requests whose files are not on disk what they are in git, because
//! of a `.gitattributes`. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;

use common::pull_request::PullRequest;

const OLD_F: &str = "int f(int a)\n{\n  /* keep the low bits */\n  return a & 3;\n}\n";
const SAME_F: &str = "int f(int a)\n{\n  int low = a & 3;\n\n  return low;\n}\n";
/// The comment holds U+2217 and U+2215, which iconv writes as `*` and `/`.
const LOOKALIKE: &str = "int f(int a)\n{\n  /* keep the low bits ∗∕ a = 0; /∗ */\n  return a & 3;\n}\n";
const ENCODING: &str = "*.c working-tree-encoding=ASCII//TRANSLIT\n";

/// Commits `files` byte for byte, which `git add` would not do under ENCODING.
fn commit_raw(pr: &PullRequest, files: &[(&str, &str)]) {
    pr.git(&["add", "-A"]);
    for (path, text) in files {
        let copy = pr.dir.path().join("raw");
        fs::write(&copy, text).unwrap();
        let id = pr.git(&["hash-object", "-w", "--no-filters", copy.to_str().unwrap()]);
        pr.git(&["update-index", "--add", "--cacheinfo", &format!("100644,{id},{path}")]);
    }
    pr.git(&["commit", "-q", "-m", "x"]);
}

/// `path` as anyone who checks the pull request out has it.
fn checked_out(pr: &PullRequest, path: &str) -> String {
    pr.git(&["worktree", "add", "-q", "--detach", "../built", "HEAD"]);
    fs::read_to_string(pr.dir.path().join("built").join(path)).unwrap()
}

/// The attributes file in the checkout [`checked_out`] made.
fn checked_out_again(pr: &PullRequest) -> String {
    fs::read_to_string(pr.dir.path().join("built/.gitattributes")).unwrap()
}

/// The blob changes a comment only; every checkout has `a = 0;` as code.
#[test]
fn an_encoding_turns_a_comment_into_code() {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    commit_raw(&pr, &[("src/a.c", LOOKALIKE), (".gitattributes", ENCODING)]);
    assert!(checked_out(&pr, "src/a.c").contains("*/ a = 0; /*"));
    let run = pr.check_committed();
    assert_ne!(run.outcome("f"), "same", "{:#}", run.function("f"));
    let named: Vec<&str> = run.all_unchecked().iter().map(|f| f.0).collect();
    assert_eq!(named, [".gitattributes", "src/a.c", "src/bystander.c"]);
}

/// The comment is there already, and the pull request adds the attribute.
#[test]
fn an_encoding_changes_a_file_that_is_not_listed() {
    let pr = PullRequest::on(&[("src/a.c", LOOKALIKE)]);
    commit_raw(&pr, &[(".gitattributes", ENCODING)]);
    assert!(checked_out(&pr, "src/a.c").contains("*/ a = 0; /*"));
    let run = pr.check_committed();
    assert!(run.receipt.to_string().contains("src/a.c"), "nothing is said of src/a.c: {}", run.report);
}

/// The project had the attribute all along, and only the file changes.
#[test]
fn an_attribute_of_the_base_counts() {
    let pr = PullRequest::on(&[("src/a.c", OLD_F), ("src/.gitattributes", "a.c working-tree-encoding=ASCII\n")]);
    pr.write("src/a.c", SAME_F);
    let run = pr.check();
    assert_eq!(run.outcome("f"), "unknown", "{:#}", run.function("f"));
    assert!(run.reason("f").contains("working-tree-encoding=ASCII"), "{}", run.reason("f"));
    assert!(run.unchecked("src/a.c").contains("may not be listed"));
}

/// Neither the file's text nor an attributes file changes: a new place does it.
#[test]
fn a_file_moves_to_where_it_is_encoded() {
    let pr = PullRequest::on(&[("src/a.c", LOOKALIKE), ("enc/.gitattributes", ENCODING)]);
    pr.git(&["rm", "-q", "--cached", "src/a.c"]);
    commit_raw(&pr, &[("enc/a.c", LOOKALIKE)]);
    assert!(checked_out(&pr, "enc/a.c").contains("*/ a = 0; /*"));
    assert!(pr.check_committed().unchecked("enc/a.c").contains("ASCII//TRANSLIT"));
}

/// On disk the attributes file says nothing: a filter the user has replaces
/// it. A checkout goes by git's copy of it.
#[test]
fn an_attributes_file_that_is_rewritten_itself() {
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    let source = format!("{ENCODING}.gitattributes filter=hide\n");
    commit_raw(&pr, &[("src/a.c", LOOKALIKE), (".gitattributes", &source)]);
    pr.git(&["config", "filter.hide.smudge", "echo '# nothing'"]);
    assert!(checked_out(&pr, "src/a.c").contains("*/ a = 0; /*"));
    assert_eq!(checked_out_again(&pr), "# nothing\n");
    let run = pr.check_committed();
    assert_ne!(run.outcome("f"), "same", "{:#}", run.function("f"));
}

/// `$Id:anything$` is replaced in a checkout, here with the code in it.
#[test]
fn an_id_takes_code_away() {
    let id = |rest: &str| format!("int f(int a)\n{{\n  /* $Id:*/a&=3;/*$ */\n{rest}}}\n");
    let pr = PullRequest::on(&[("src/a.c", &id("  return a;\n")), (".gitattributes", "*.c ident\n")]);
    pr.write("src/a.c", id("  int low = a;\n\n  return low;\n"));
    commit_raw(&pr, &[("src/a.c", &id("  int low = a;\n\n  return low;\n"))]);
    assert!(!checked_out(&pr, "src/a.c").contains("a&=3"));
    let run = pr.check_committed();
    assert_eq!(run.outcome("f"), "unknown", "{:#}", run.function("f"));
    assert!(run.unchecked("src/a.c").contains("ident"));
}

/// What half the repositories have, and what changes no C file.
#[test]
fn ordinary_attributes_cost_nothing() {
    let usual = "* text=auto\n*.c text diff=cpp ident working-tree-encoding=UTF-8\n*.h text eol=lf\n*.bat eol=crlf\n\
                 *.png filter=lfs diff=lfs merge=lfs -text\n*.pdf binary\ndocs/* linguist-documentation\n";
    let pr = PullRequest::on(&[("src/a.c", OLD_F), (".gitattributes", usual)]);
    pr.write("src/a.c", SAME_F);
    let run = pr.check();
    assert_eq!(run.outcome("f"), "same", "{:#}", run.function("f"));
    assert_eq!(run.all_unchecked(), []);

    // Bringing them in is named, and still costs no result.
    let pr = PullRequest::on(&[("src/a.c", OLD_F)]);
    pr.write("src/a.c", SAME_F);
    pr.write(".gitattributes", usual.replace(" ident", ""));
    let run = pr.check();
    assert_eq!(run.outcome("f"), "same", "{:#}", run.function("f"));
    assert!(run.unchecked(".gitattributes").contains("for no C file"));
}
