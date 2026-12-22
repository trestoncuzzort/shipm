//! Fifth review before v0.2.0: where the check reads other headers than the
//! build does. Each test first asks gcc in the user's own checkout, where the
//! new version returns `v & 31`; the check must not say `same`.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::pull_request::PullRequest;

const OLD: &str = "int pick(int v)\n{\n  return v & 15;\n}\n";
/// `pick` with the mask from a header.
const MASKED: &str = "int pick(int v)\n{\n  return v & MASK;\n}\n";
/// The same, written in another way.
fn rewritten() -> String {
    MASKED.replace("MASK", "(MASK)")
}

/// A header the build generated.
const GENERATED: &str = "#define WIDE 1\n";

/// A base with `files`, whose build writes to `build`, which git ignores.
fn with_build_folder(files: &[(&str, &str)]) -> PullRequest {
    let pr = PullRequest::on(files);
    pr.write(".git/info/exclude", "build\ngenerated.h\n");
    fs::create_dir(pr.repo().join("build")).unwrap();
    pr
}

/// Sets how many hours ago the build wrote `file`.
fn written(pr: &PullRequest, file: &str, hours: u64) {
    let at = SystemTime::now() - Duration::from_secs(3600 * hours);
    fs::File::options().write(true).open(pr.repo().join(file)).unwrap().set_modified(at).unwrap();
}

/// Asserts that the build compiles `v & 31`, and that a check with the same
/// flags does not say `same`.
fn assert_seen(pr: &PullRequest, flags: &str) {
    let mut gcc = Command::new("gcc");
    gcc.args(["-E", "-P", "-w"]).args(flags.split(' ')).arg("src/a.c").current_dir(pr.repo());
    let built = String::from_utf8(gcc.output().unwrap().stdout).unwrap();
    assert!(built.contains("v & 31") || built.contains("v & (31)"), "the build compiles: {built}");
    let run = pr.check_built(&[("src/a.c", &format!("gcc {flags}")), ("src/bystander.c", "gcc")]);
    assert_ne!(run.outcome("pick"), "same", "{flags}: {:#}", run.function("pick"));
    println!("{flags}: {} {}", run.outcome("pick"), run.function("pick")["outcome"]["reason"]);
}

/// Code that has the new mask where a header is read a second time.
fn read_again(first: &str, second: &str) -> String {
    let new = OLD.replace("15", "31");
    format!("#include \"{first}\"\n#undef WIDE\n#import \"{second}\"\n#ifdef WIDE\n{new}#else\n{OLD}#endif\n")
}

/// What has to stay so: a header named without a link, and a generated one.
#[test]
fn a_changed_header_and_a_generated_one_are_read() {
    let pr = with_build_folder(&[
        ("src/a.c", &format!("#include \"mask.h\"\n{MASKED}")),
        ("inc/mask.h", "#define MASK 15\n"),
    ]);
    pr.write("inc/mask.h", "#define MASK 31\n");
    pr.write("src/a.c", format!("#include \"mask.h\"\n{}", rewritten()));
    assert_seen(&pr, "-Iinc");
    let pr = with_build_folder(&[("src/a.c", OLD)]);
    pr.write("build/config.h", GENERATED);
    let new = OLD.replace("15", "31");
    pr.write("src/a.c", format!("#include \"config.h\"\n#ifdef WIDE\n{new}#else\n{OLD}#endif\n"));
    assert_seen(&pr, "-Ibuild");
}

/// Attack: gcc takes two files for one when they hold the same and were
/// written in the same second, and `#import` then reads the second one not at
/// all. The build wrote these at different times; the copy of them has one.
#[test]
fn two_generated_headers_that_hold_the_same() {
    let pr = with_build_folder(&[("src/a.c", OLD)]);
    pr.write("build/one/config.h", GENERATED);
    pr.write("build/two/config.h", GENERATED);
    written(&pr, "build/one/config.h", 2);
    written(&pr, "build/two/config.h", 1);
    pr.write("src/a.c", read_again("one/config.h", "two/config.h"));
    assert_seen(&pr, "-Ibuild");
}

/// The same with one generated header: the pull request commits a file that
/// holds what the build will write. The two copies have to be written within
/// one second, so not every try shows it.
#[test]
fn a_committed_header_that_holds_what_the_build_writes() {
    for _ in 0..3 {
        let pr = with_build_folder(&[("src/a.c", OLD)]);
        pr.write("build/config.h", GENERATED);
        written(&pr, "build/config.h", 1);
        pr.write("src/again.h", GENERATED);
        pr.write("src/a.c", read_again("config.h", "again.h"));
        assert_seen(&pr, "-Ibuild");
    }
}

/// What a pull request changes in a header, when the build reaches the header
/// through a link it made to the project's own folder.
#[test]
fn a_build_folder_that_is_a_link_to_tracked_headers() {
    let pr = with_build_folder(&[
        ("src/a.c", &format!("#include \"mask.h\"\n{MASKED}")),
        ("inc/mask.h", "#define MASK 15\n"),
    ]);
    symlink("../inc", pr.repo().join("build/include")).unwrap();
    pr.write("inc/mask.h", "#define MASK 31\n");
    pr.write("src/a.c", format!("#include \"mask.h\"\n{}", rewritten()));
    assert_seen(&pr, "-Ibuild/include");
}

/// The same with a link to one header beside it, as `AC_CONFIG_LINKS` makes.
#[test]
fn a_generated_link_to_a_tracked_header() {
    let pr = with_build_folder(&[
        ("src/a.c", &format!("#include \"generated.h\"\n{MASKED}")),
        ("inc/linux.h", "#define MASK 15\n"),
    ]);
    symlink("linux.h", pr.repo().join("inc/generated.h")).unwrap();
    pr.write("inc/linux.h", "#define MASK 31\n");
    pr.write("src/a.c", format!("#include \"generated.h\"\n{}", rewritten()));
    assert_seen(&pr, "-Iinc");
}

/// The same with a forced include of the link.
#[test]
fn a_forced_include_that_is_a_link_to_a_tracked_header() {
    let pr = with_build_folder(&[("src/a.c", MASKED), ("inc/linux.h", "#define MASK 15\n")]);
    symlink("../inc/linux.h", pr.repo().join("build/conf.h")).unwrap();
    pr.write("inc/linux.h", "#define MASK 31\n");
    pr.write("src/a.c", rewritten());
    assert_seen(&pr, "-include build/conf.h");
}

/// Attack: the build finds its generated `config.h` before the project's
/// default one, and the check the other way round.
#[test]
fn a_generated_header_that_comes_before_a_tracked_one() {
    let pr = with_build_folder(&[("src/a.c", OLD), ("inc/config.h", "/* no build */\n")]);
    pr.write("build/config.h", GENERATED);
    let new = OLD.replace("15", "31");
    pr.write("src/a.c", format!("#include \"config.h\"\n#ifdef WIDE\n{new}#else\n{OLD}#endif\n"));
    assert_seen(&pr, "-Ibuild -Iinc");
}

/// Attack: the same with a generated header that stands in for a system one,
/// as gnulib makes them.
#[test]
fn a_generated_header_that_comes_before_a_system_one() {
    let pr = with_build_folder(&[("src/a.c", OLD)]);
    pr.write("build/error.h", GENERATED);
    let new = OLD.replace("15", "31");
    pr.write("src/a.c", format!("#include <error.h>\n#ifdef WIDE\n{new}#else\n{OLD}#endif\n"));
    assert_seen(&pr, "-Ibuild");
}

/// Attack: commit the very file the build will write, with nothing in it. The
/// build writes over it; the check reads the committed one. As in the Action,
/// the checkout is one of the target branch, configured.
#[test]
fn a_committed_file_that_the_build_writes_over() {
    let pr = with_build_folder(&[("src/a.c", OLD)]);
    let new = OLD.replace("15", "31");
    pr.write("src/a.c", format!("#include \"config.h\"\n#ifdef WIDE\n{new}#else\n{OLD}#endif\n"));
    pr.write("build/config.h", "/* written by the build */\n");
    pr.git(&["add", "-f", "build/config.h"]);
    pr.commit();
    pr.git(&["tag", "new"]);
    // The build of the new version.
    pr.write("build/config.h", GENERATED);
    let gcc = Command::new("gcc").args(["-E", "-P", "-Ibuild", "src/a.c"]).current_dir(pr.repo()).output().unwrap();
    assert!(String::from_utf8(gcc.stdout).unwrap().contains("v & 31"));
    pr.git(&["checkout", "-q", "-f", "HEAD~1"]);
    pr.write("build/config.h", GENERATED);
    let mut check = Command::new(common::SHIPM);
    check.args(["check", "HEAD..new", "--cflags", "-Ibuild", "--repo"]).arg(pr.repo());
    let out = check.arg("--out").arg(pr.dir.path().join("out")).output().unwrap();
    let receipt = common::receipt_of(pr.dir.path()).unwrap_or_else(|| panic!("{out:?}"));
    let pick = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "pick").unwrap();
    assert_ne!(pick["outcome"]["outcome"], "same", "{pick:#}");
}
