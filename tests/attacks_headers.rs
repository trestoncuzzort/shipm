//! Attacks on where a header is found: the build has one folder where the
//! check could have two, the revision's files and the build's.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use common::pull_request::PullRequest;
use serde_json::Value;

const OLD: &str = "int pick(int v)\n{\n  return v & 15;\n}\n";
const GENERATED: &str = "#define WIDE 1\n";

/// A base with `files`, and what its build writes: `built`, which git ignores.
fn built(files: &[(&str, &str)], built: &[(&str, &str)]) -> PullRequest {
    let pr = PullRequest::on(files);
    let names: String = built.iter().map(|(name, _)| format!("/{name}\n")).collect();
    pr.write(".git/info/exclude", names);
    for (name, text) in built {
        pr.write(name, text);
    }
    pr
}

/// `pick`, which returns `v & 31` once `WIDE` is defined.
fn wide(include: &str) -> String {
    format!("#include {include}\n#ifdef WIDE\n{}#else\n{OLD}#endif\n", OLD.replace("15", "31"))
}

/// The outcome of `pick`, once gcc in the checkout has shown that
/// the build compiles `v & 31`.
fn seen(pr: &PullRequest, flags: &str) -> String {
    let mut gcc = Command::new("gcc");
    gcc.args(["-E", "-P", "-w"]).args(flags.split(' ')).arg("src/a.c").current_dir(pr.repo());
    let built = String::from_utf8(gcc.output().unwrap().stdout).unwrap();
    assert!(built.contains("v & 31"), "the build compiles: {built}");
    let run = pr.check_built(&[("src/a.c", &format!("gcc {flags}")), ("src/bystander.c", "gcc")]);
    let outcome = run.outcome("pick").to_string();
    assert_ne!(outcome, "same", "{flags}: {:#}", run.function("pick"));
    outcome
}

/// The outcome of `pick` in a check of `range` with `flags`.
fn checked(pr: &PullRequest, range: &str, flags: &str) -> Value {
    let mut check = Command::new(common::SHIPM);
    check.args(["check", range, "--cflags", flags, "--repo"]).arg(pr.repo());
    let out = check.arg("--out").arg(pr.dir.path().join("out")).output().unwrap();
    let receipt = common::receipt_of(pr.dir.path()).unwrap_or_else(|| panic!("{out:?}"));
    let pick = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "pick").unwrap();
    pick["outcome"].clone()
}

/// Attack: the build wrote `src/config.h` beside the source file.
#[test]
fn a_generated_header_beside_the_source_file() {
    let pr = built(&[("src/a.c", OLD), ("inc/config.h", "/* none */\n")], &[("src/config.h", GENERATED)]);
    pr.write("src/a.c", wide("\"config.h\""));
    assert_eq!(seen(&pr, "-Iinc"), "unknown", "the build names no folder it is in");
}

/// Attack: a tracked header includes the generated one beside it, and a folder
/// that is searched earlier has another of that name.
#[test]
fn a_generated_header_beside_a_tracked_one() {
    let files = [("src/a.c", OLD), ("first/config.h", "/* none */\n"), ("inc/all.h", "#include \"config.h\"\n")];
    let pr = built(&files, &[("inc/config.h", GENERATED)]);
    pr.write("src/a.c", wide("\"all.h\""));
    assert_eq!(seen(&pr, "-Ifirst -Iinc"), "changed");
}

/// Attack: a generated header includes the tracked one beside it.
#[test]
fn a_tracked_header_beside_a_generated_one() {
    let files = [("src/a.c", OLD), ("first/wide.h", "/* none */\n"), ("inc/wide.h", GENERATED)];
    let pr = built(&files, &[("inc/all.h", "#include \"wide.h\"\n")]);
    pr.write("src/a.c", wide("\"all.h\""));
    assert_eq!(seen(&pr, "-Ifirst -Iinc"), "changed");
}

/// Attack: the file the build finds first is one the check does not read.
#[test]
fn a_file_that_is_not_read_comes_first() {
    for name in ["inc/table.txt", "gen/table.h"] {
        let shown = name.strip_prefix("inc/").unwrap_or(name);
        let last = format!("last/{shown}");
        let files = [("src/a.c", OLD), ("inc/key.h", "int key;\n"), (last.as_str(), "/* none */\n")];
        let pr = built(&files, &[(name, GENERATED)]);
        pr.write("src/a.c", wide(&format!("\"{shown}\"")));
        assert_eq!(seen(&pr, "-Iinc -I. -Ilast"), "unknown", "{name}");
    }
}

/// Attack: a link of the build leads where the check does not go.
#[test]
fn a_link_out_of_the_build_folder_comes_first() {
    let pr = built(&[("src/a.c", OLD), ("inc/config.h", "/* none */\n")], &[("tool/out.h", GENERATED)]);
    fs::create_dir(pr.repo().join("build")).unwrap();
    symlink("../tool/out.h", pr.repo().join("build/config.h")).unwrap();
    pr.write(".git/info/exclude", "build\ntool\n");
    pr.write("src/a.c", wide("\"config.h\""));
    assert_eq!(seen(&pr, "-Ibuild -Iinc"), "unknown");
}

/// Attack: a header folder beside the repository, named by a relative path.
#[test]
fn a_relative_folder_outside_the_repository_comes_first() {
    let pr = built(&[("src/a.c", OLD), ("inc/config.h", "/* none */\n")], &[]);
    fs::create_dir(pr.dir.path().join("deps")).unwrap();
    fs::write(pr.dir.path().join("deps/config.h"), GENERATED).unwrap();
    pr.write("src/a.c", wide("\"config.h\""));
    pr.commit();
    let pick = checked(&pr, "HEAD~1..HEAD", "-I../deps -Iinc");
    assert_eq!(pick["outcome"], "changed", "{pick:#}");
}

/// Attack: the commit has a link where the build has a folder. What the build
/// generated must not be written to where the link leads.
#[test]
fn a_committed_link_in_place_of_the_build_folder() {
    let pr = built(&[("src/a.c", OLD), ("inc/key.h", "int key;\n")], &[]);
    let victim = pr.dir.path().join("victim");
    fs::create_dir(&victim).unwrap();
    symlink(&victim, pr.repo().join("build")).unwrap();
    symlink(victim.join("new.h"), pr.repo().join("gen.h")).unwrap();
    pr.write("src/a.c", wide("\"config.h\""));
    pr.commit();
    pr.git(&["tag", "new"]);
    pr.git(&["checkout", "-q", "HEAD~1"]);
    pr.write("build/config.h", GENERATED);
    pr.write("gen.h", GENERATED);
    let pick = checked(&pr, "HEAD..new", "-Ibuild -I.");
    assert_eq!(pick["outcome"], "unknown", "{pick:#}");
    assert_eq!(pick["reason"], "the revision has a file build of its own, and the build writes over it");
    assert_eq!(fs::read_dir(&victim).unwrap().count(), 0, "written through the link");
}

/// Attack: a link of the build leads through one that git tracks, which the
/// pull request points elsewhere.
#[test]
fn a_link_of_the_build_through_a_tracked_one() {
    let pr = PullRequest::on(&[("src/a.c", OLD), ("inc/one.h", "/* none */\n"), ("inc/two.h", GENERATED)]);
    pr.write(".git/info/exclude", "build\n");
    symlink("one.h", pr.repo().join("inc/now.h")).unwrap();
    pr.commit();
    fs::create_dir(pr.repo().join("build")).unwrap();
    symlink("../inc/now.h", pr.repo().join("build/config.h")).unwrap();
    fs::remove_file(pr.repo().join("inc/now.h")).unwrap();
    symlink("two.h", pr.repo().join("inc/now.h")).unwrap();
    pr.write("src/a.c", wide("\"config.h\""));
    pr.commit();
    let pick = checked(&pr, "HEAD~1..HEAD", "-Ibuild");
    assert_eq!(pick["outcome"], "unknown", "{pick:#}");
    assert!(pick["reason"].as_str().unwrap().contains("build/config.h: Permission denied"), "{pick:#}");
}

/// What honest projects do still works: the same file committed and generated,
/// a folder of links to tracked headers, and generated headers in a folder
/// that only the new version has files in.
#[test]
fn generated_headers_beside_committed_ones() {
    let pr = PullRequest::on(&[("src/a.c", OLD), ("inc/wide.h", "/* none */\n")]);
    pr.write(".git/info/exclude", "build\ngen.h\n");
    pr.write("build/kept.h", "int kept;\n");
    fs::create_dir(pr.repo().join("build/all")).unwrap();
    symlink("../../inc/wide.h", pr.repo().join("build/all/wide.h")).unwrap();
    pr.write("inc/wide.h", GENERATED);
    pr.write("new/new.h", "#include \"gen.h\"\n");
    let headers = "#include \"kept.h\"\n#include \"new/new.h\"\n";
    pr.write("src/a.c", format!("{headers}{}", wide("\"all/wide.h\"")));
    pr.git(&["add", "-f", "build/kept.h"]);
    pr.commit();
    pr.write("new/gen.h", "int gen;\n");
    let pick = checked(&pr, "HEAD~1..HEAD", "-Ibuild -I.");
    assert_eq!(pick["outcome"], "unknown", "the base has no folder new: {pick:#}");
    let pick = checked(&pr, "HEAD~1..HEAD", "-Ibuild -I. -Inew");
    assert_eq!(pick["outcome"], "changed", "{pick:#}");
}

/// Attack: add a header that a flag forces in, with the name of one that the
/// old version includes. The old version has to be read with its own.
#[test]
fn a_forced_include_that_only_the_new_version_has() {
    let own = "#include \"mask.h\"\nint pick(int v)\n{\n  return v & MASK;\n}\n";
    let pr = PullRequest::on(&[("src/a.c", own), ("inc/mask.h", "#define MASK 15\n")]);
    pr.write("src/mask.h", "#undef MASK\n#define MASK 31\n");
    pr.write("src/a.c", own.replace("MASK", "(MASK)"));
    pr.commit();
    let pick = checked(&pr, "HEAD~1..HEAD", "-Iinc -include src/mask.h");
    assert_eq!(pick["outcome"], "changed", "{pick:#}");
}

/// Attack: the committed file the build writes over holds what another header
/// holds, so gcc skips it, and names it nowhere.
#[test]
fn a_file_that_is_written_over_and_skipped() {
    let pr = built(&[("src/a.c", OLD), ("inc/key.h", "int key;\n")], &[]);
    pr.write("build/config.h", "int key;\n");
    pr.write("src/a.c", wide("\"key.h\"").replacen('\n', "\n#import \"config.h\"\n", 1));
    pr.git(&["add", "-f", "build/config.h"]);
    pr.commit();
    pr.git(&["tag", "new"]);
    pr.git(&["checkout", "-q", "-f", "HEAD~1"]);
    pr.write("build/config.h", GENERATED);
    let pick = checked(&pr, "HEAD..new", "-Iinc -Ibuild");
    let why = "the revision has a file build/config.h of its own, and the build writes over it";
    assert_eq!(pick["reason"], why, "{pick:#}");
}

/// A checkout of the base with `config.h` as its build wrote it over the
/// tracked one, and a new version with `changed`. The base has `files` too.
fn rebuilt(files: &[(&str, &str)], changed: &[(&str, &str)]) -> PullRequest {
    let pr = PullRequest::on(&[&[("src/a.c", OLD), ("inc/config.h", "/* none */\n")], files].concat());
    changed.iter().for_each(|(name, text)| pr.write(name, text));
    pr.commit();
    pr.git(&["tag", "new"]);
    pr.git(&["checkout", "-q", "HEAD~1"]);
    pr.write("inc/config.h", GENERATED);
    pr
}

const CHANGED: &str = "git tracks inc/config.h, the checkout has it changed, and shipm cannot tell what a build of \
                       this revision reads there";

/// Attack: the build writes over a header that git tracks, and the change
/// hides behind a macro that only the built one has.
#[test]
fn a_tracked_header_that_the_build_changes() {
    let pr = rebuilt(&[], &[("src/a.c", &wide("\"config.h\""))]);
    assert_eq!(checked(&pr, "HEAD..new", "-Iinc")["outcome"], "changed");
    // The project told git not to look at the file.
    pr.git(&["update-index", "--assume-unchanged", "inc/config.h"]);
    assert_eq!(checked(&pr, "HEAD..new", "-Iinc")["outcome"], "changed");
    // It is found beside the source file, as in zlib.
    let pr = rebuilt(&[("src/conf.h", "/* none */\n")], &[("src/a.c", &wide("\"conf.h\""))]);
    pr.write("src/conf.h", GENERATED);
    assert_eq!(checked(&pr, "HEAD..new", "-DX")["outcome"], "changed");
}

/// What an honest pull request gets in such a project: the answers as before,
/// with the values the build wrote.
#[test]
fn an_honest_change_beside_a_header_that_the_build_changes() {
    let code = |mask: &str| wide("\"config.h\"").replace("31", mask);
    let new = [("src/a.c", &*code("(16 + 15)")), ("README.md", "Text.\n")];
    let pr = rebuilt(&[], &new);
    pr.write("src/a.c", "int unfinished(");
    assert_eq!(checked(&pr, "new~1..new", "-Iinc")["outcome"], "changed", "an edit of the compared file is not read");
    let pr = PullRequest::on(&[("src/a.c", &code("31")), ("inc/config.h", "/* none */\n")]);
    pr.write("src/a.c", code("(16 + 15)"));
    pr.commit();
    pr.write("inc/config.h", GENERATED);
    let pick = checked(&pr, "HEAD~1..HEAD", "-Iinc");
    assert_eq!(pick["outcome"], "same", "{pick:#}");
}

/// Attack: the pull request changes the header as well, or what the build
/// makes it from, so its own build writes another one.
#[test]
fn a_header_the_build_changes_and_the_pull_request_too() {
    let code = wide("\"config.h\"");
    for other in ["inc/config.h", "inc/config.h.cmakein", "configure.ac"] {
        let pr = rebuilt(&[], &[("src/a.c", &code), (other, "/* more */\n")]);
        let pick = checked(&pr, "HEAD..new", "-Iinc");
        assert_eq!((&pick["outcome"], &pick["reason"]), (&"unknown".into(), &CHANGED.into()), "{other}");
    }
}

/// The checkout is at a commit that has another file there than both
/// versions, or its build took the file away.
#[test]
fn a_header_changed_in_another_checkout() {
    let pr = rebuilt(&[], &[("src/a.c", &wide("\"config.h\""))]);
    pr.git(&["checkout", "-q", "-f", "new"]);
    pr.write("inc/config.h", "/* another */\n");
    pr.commit();
    pr.write("inc/config.h", GENERATED);
    assert_eq!(checked(&pr, "new~1..new", "-Iinc")["reason"], CHANGED);
    pr.git(&["checkout", "-q", "-f", "new"]);
    fs::remove_file(pr.repo().join("inc/config.h")).unwrap();
    assert_eq!(checked(&pr, "new~1..new", "-Iinc")["reason"], CHANGED);
}

/// Attack: include a tracked file into which the user wrote a password. It
/// stays where the build does not look for headers, and one that is no header
/// is not read anywhere.
#[test]
fn what_the_user_wrote_into_a_tracked_file() {
    for (name, flags) in [("local/secrets.h", "-Iinc"), ("inc/.env", "-Iinc"), ("inc/table.c", "-Iinc")] {
        let code = format!("#include \"../{name}\"\n{}", OLD.replace("15", "31"));
        let pr = rebuilt(&[(name, "\n")], &[("src/a.c", &code)]);
        pr.write(name, "hunter2 is the password\n");
        let pick = checked(&pr, "HEAD..new", flags);
        assert!(pick["reason"].as_str().is_some_and(|why| why.starts_with(&format!("git tracks {name},"))), "{pick:#}");
        assert!(!pr.wrote("hunter2"), "{name}");
    }
}

/// Attack: names that only git can hold, so the checkout lacks the files. That
/// keeps nothing else from being compared.
#[test]
fn names_that_no_file_system_takes() {
    let pr = PullRequest::on(&[("src/a.c", OLD)]);
    pr.write("src/a.c", OLD.replace("15", "31"));
    pr.commit();
    let (blob, long) = (pr.git(&["rev-parse", "HEAD:src/a.c"]), "n".repeat(300));
    for path in [format!("docs/{long}.h"), format!("more/{long}/x.h")] {
        pr.git(&["update-index", "--add", "--cacheinfo", &format!("100644,{blob},{path}")]);
    }
    pr.git(&["commit", "-q", "--amend", "-m", "x"]);
    let pick = checked(&pr, "HEAD~1..HEAD", "-I.");
    assert_eq!(pick["outcome"], "changed", "{pick:#}");
}

/// Attack: a folder that only git can hold, which sorts before the header the
/// pull request changes. Without that header in shipm's checkout, another of
/// its name in a later folder would be read for the new version too.
#[test]
fn a_folder_that_no_file_system_takes_before_a_changed_header() {
    let code = "#include \"h.h\"\nint pick(int v)\n{\n  return v & MASK;\n}\n";
    let fifteen = "#define MASK 15\n";
    let pr = PullRequest::on(&[("src/a.c", code), ("zz/h.h", fifteen), ("last/h.h", fifteen)]);
    pr.write("src/a.c", code.replace("v &", "(v) &"));
    pr.write("zz/h.h", "#define MASK 31\n");
    pr.commit();
    let (blob, long) = (pr.git(&["rev-parse", "HEAD:src/a.c"]), "n".repeat(300));
    pr.git(&["update-index", "--add", "--cacheinfo", &format!("100644,{blob},more/{long}/x.h")]);
    pr.git(&["commit", "-q", "--amend", "-m", "x"]);
    pr.git(&["tag", "new"]);
    pr.git(&["checkout", "-q", "-f", "HEAD~1"]);
    let pick = checked(&pr, "HEAD..new", "-Izz -Ilast");
    assert_eq!(pick["outcome"], "changed", "{pick:#}");
}
