//! `__has_include` in the files a check reads.

use std::fs;

use shipm::asks::{objection, Folders};
use shipm::origin::read_markers;
use tempfile::TempDir;

/// What is said about a `src/case.c` of this text, in a tree that also holds
/// `src/near.h` and `include/far.h`, with `-Iinclude` among the flags.
fn says(text: &str) -> Option<String> {
    with_flags(text, &[])
}

fn with_flags(text: &str, more: &[&str]) -> Option<String> {
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("secret"), "").unwrap();
    let tree = outside.path().join("tree");
    for (name, text) in [("src/case.c", text), ("src/near.h", ""), ("include/far.h", ""), (".git/HEAD", "ref")] {
        fs::create_dir_all(tree.join(name).parent().unwrap()).unwrap();
        fs::write(tree.join(name), text).unwrap();
    }
    std::os::unix::fs::symlink(outside.path().join("secret"), tree.join("src/away.h")).unwrap();
    std::os::unix::fs::symlink(outside.path(), tree.join("src/up")).unwrap();
    let flags: Vec<String> = ["-Iinclude"].iter().chain(more).map(|f| f.to_string()).collect();
    let folders = Folders::new(&tree, &flags, vec!["/usr/include".into()], &|_| false);
    let markers =
        "# 1 \"src/case.c\"\n# 1 \"/usr/include/x86_64-linux-gnu/sys/cdefs.h\" 1 3 4\n# 2 \"src/case.c\" 2\nint x;\n";
    let (_, origins) = read_markers(markers);
    objection(&origins, "src/case.c", &flags, &folders, |paths| {
        paths.iter().map(|path| (path.clone(), fs::read(tree.join(path)).unwrap())).collect()
    })
}

/// A file past the size limit, and one git does not have, are not read.
#[test]
fn a_file_that_is_not_read_is_refused() {
    let tree = TempDir::new().unwrap();
    fs::write(tree.path().join("case.c"), "int x;\n").unwrap();
    let folders = Folders::new(tree.path(), &[], Vec::new(), &|_| false);
    let (_, origins) = read_markers("# 1 \"case.c\"\nint x;\n");
    assert!(objection(&origins, "case.c", &[], &folders, |_| Default::default()).is_some());
}

/// A header read through a link is git's under the name the link leads to.
#[test]
fn a_question_behind_a_link_is_found() {
    let tree = TempDir::new().unwrap();
    fs::write(tree.path().join("case.c"), "#include \"link.h\"\n").unwrap();
    fs::write(tree.path().join("real.h"), "#if __has_include(\"nothing.h\")\n#endif\n").unwrap();
    std::os::unix::fs::symlink("real.h", tree.path().join("link.h")).unwrap();
    let folders = Folders::new(tree.path(), &[], Vec::new(), &|_| false);
    let (_, origins) = read_markers("# 1 \"case.c\"\n# 1 \"link.h\" 1\nint x;\n# 2 \"case.c\" 2\n");
    let why = objection(&origins, "case.c", &[], &folders, |paths| {
        assert!(paths.contains("real.h") && !paths.contains("link.h"));
        paths.iter().map(|path| (path.clone(), fs::read(tree.path().join(path)).unwrap())).collect()
    });
    assert!(why.is_some_and(|why| why.contains("nothing.h")));
}

#[track_caller]
fn refused(condition: &str) {
    assert!(
        says(&format!("#if {condition}\n#endif\n")).is_some_and(|why| why.contains("__has_include")),
        "{condition}"
    );
}

#[track_caller]
fn accepted(condition: &str) {
    assert_eq!(says(&format!("#if {condition}\n#endif\n")), None, "{condition}");
}

#[test]
fn a_question_with_the_same_answer_everywhere_is_accepted() {
    accepted("__has_include(\"near.h\")");
    accepted("__has_include(\"../include/far.h\")");
    accepted("__has_include(\"far.h\") && __has_include( <far.h> )");
    accepted("__has_include(<stdio.h>)");
    accepted("defined __has_include");
    accepted("defined(__has_include)");
    assert_eq!(says("#ifndef __has_include\n#define __has_include(x) 0\n#endif\n"), None);
    assert_eq!(says("/* __has_include(\"nothing.h\") */\n// #if __has_include(\"nothing.h\")\nint x;\n"), None);
}

#[test]
fn a_question_only_a_clone_can_answer_is_refused() {
    refused("__has_include(\"../.git/HEAD\")");
    refused("__has_include(\"nothing.h\")");
    refused("__has_include(\"/etc/hostname\")");
    refused("__has_include(</etc/hostname>)");
    refused("__has_include(<../include/stdio.h>)");
    refused("__has_include(<nothing.h>)");
    refused("__has_include(\"away.h\")");
    refused("__has_include(\"up/secret\")");
    refused("__has_include(\"../../secret\")");
    // Out of the checkout, and back in by the name its folder has here.
    refused("__has_include(\"../../tree/src/near.h\")");
    refused("0 || !__has_include(\"near.h\") || __has_include(\"nothing.h\")");
}

/// The system's headers have macros that paste, too.
#[test]
fn a_name_that_a_system_macro_pastes_is_refused() {
    refused("__CONCAT(__has_,include)(\"near.h\")");
    refused("__CONCAT (__has_inc, lude)(<stdio.h>)");
    let through = "#define Q(x) __CONCAT(__has_, x)\n#define R Q(include)(\"near.h\")\n#if R\n#endif\n";
    assert!(says(through).is_some());
    // The header's own `#if`s read this one.
    let theirs = "#define P(a, b) a##b\n#define __STDC_VERSION__ P(__has_, include)(\"near.h\")\n";
    assert!(says(theirs).is_some());
}

/// A project may well have macros with names of one letter, or `##` in a
/// macro that no `#if` uses.
#[test]
fn pasting_outside_a_condition_asks_nothing() {
    let letters = "#define _ 1\n#define h 1\n#define a 1\n#define s 1\n#define include 1\n#define VERSION 3\n";
    let accepts = |rest: &str| assert_eq!(says(&format!("{letters}{rest}")), None, "{rest}");
    accepts("#define JOIN(x, y) x##y\n#if VERSION > 2\n#endif\nint JOIN(k, l);\n");
    accepts("#define JOIN(x, y) x##y\n#ifdef JOIN\n#endif\n");
    accepts("#if VERSION > 2 && defined(__GNUC__)\n#endif\n");
    let asks = |rest: &str| assert!(says(&format!("{letters}{rest}")).is_some(), "{rest}");
    asks("#define JOIN(x, y) x##y\n#if JOIN(1, 2)\n#endif\n");
    asks("#define JOIN(x, y) x##y\n#define TWICE JOIN(1, 2)\n#if 0\n#elif VERSION > 2 && TWICE\n#endif\n");
}

#[test]
fn a_question_shipm_cannot_read_is_refused() {
    refused("__has_include(WHERE)");
    refused("__has_include_next(<stdio.h>)");
    refused("__has_in\\\nclude(\"nothing.h\")");
    refused("__has_in\\  \nclude(\"nothing.h\")");
    refused("__has_in??/\nclude(\"nothing.h\")");
    refused("1 /* */ && __has_include /**/ (\"nothing.h\")");
    for text in [
        "#define ASK __has_include\n#if ASK(\"near.h\")\n#endif\n",
        "%:if __has_include(\"nothing.h\")\n%:endif\n",
        "??=if __has_include(\"nothing.h\")\n??=endif\n",
        "#define P(a, b) a##b\n#if P(__has_, include)(\"near.h\")\n#endif\n",
        "#define P(a, b) a%:%:b\n#if P(__has_, include)(\"near.h\")\n#endif\n",
        "#define P(a, b) a##b\n#define Q P(_, _has_)\n#define R P(inc, lude)\n#if P(Q, R)(\"near.h\")\n#endif\n",
        "char *s = R\"(/*)\";\n#if __has_include(\"nothing.h\")\n#endif\n",
        "#error don't\n#if __has_include(\"nothing.h\")\n#endif\n",
    ] {
        assert!(says(text).is_some(), "{text}");
    }
    // Pasting that cannot make the word.
    assert_eq!(says("#define P(a, b) a##b\n#define include_all P(has_, x)\nint P(a, b);\n"), None);
}

#[test]
fn a_flag_can_name_the_question() {
    let text = "#if ASK(\"near.h\")\n#endif\n";
    assert!(with_flags(text, &["-DASK=__has_include"]).is_some());
    assert!(with_flags(text, &["-DP(a,b)=a##b", "-DASK=P(__has_,include)"]).is_some());
    assert_eq!(with_flags(text, &["-DASK(x)=1"]), None);
}

/// Names without end cost no time without end.
#[test]
fn long_names_are_read_in_time() {
    let start = std::time::Instant::now();
    let long: String = (0..40).map(|k| format!("#define {}{k} 1\n", "_".repeat(50_000))).collect();
    let many: String = (0..50_000).map(|k| format!("#define __GLIBC_USE_long_name_{k} 1\n")).collect();
    for text in [long, many] {
        assert_eq!(says(&format!("{text}#if 1\n#endif\n")), None);
    }
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}
