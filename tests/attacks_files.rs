//! What a pull request has shipm itself read and write, outside the sandbox.
//! Every check here is stopped when it takes much memory or disk, so a hole
//! cannot fill the machine's.
#![cfg(target_os = "linux")]

mod common;

use std::ffi::OsStr;
use std::fs;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::pull_request::PullRequest;
use serde_json::{json, Value};
use shipm::checkouts::Checkouts;
use shipm::disk;
use shipm::git::Repo;
use shipm::outdir::OutDir;

const OLD: &str = "int pick(int v)\n{\n  return v & 15;\n}\n";
/// Not the same code with the build's `-O2`, so shipm looks in its source
/// files for the macro to name.
const NEW: &str = "int pick(int v)\n{\n#ifndef __OPTIMIZE__\n  return v & 15;\n#else\n  return v & 31;\n#endif\n}\n";

/// The most memory shipm itself may take: an ordinary check takes some 10 MB.
const ENOUGH_KB: u64 = 256 << 10;

/// The same for its temporary files, where the checkouts are.
const ENOUGH_DISK_KB: u64 = 128 << 10;

/// Checks `pr`, and asserts that `pick` is unknown and that shipm stayed small.
fn assert_stays_small(pr: &PullRequest) {
    assert_eq!(pick_built(pr, "gcc -std=c11 -O2")["outcome"], "unknown");
}

/// The outcome of `pick` when the build compiles it with `build`.
fn pick_built(pr: &PullRequest, build: &str) -> Value {
    pr.commit();
    let repo = pr.repo().canonicalize().unwrap();
    let entry = json!([{"directory": repo, "file": "src/a.c", "command": format!("{build} -o a.o -c src/a.c")}]);
    let db = pr.dir.path().join("db.json");
    fs::write(&db, entry.to_string()).unwrap();
    let (ended, said) = check_small(pr, &db);
    let receipt = common::receipt_of(pr.dir.path()).unwrap_or_else(|| panic!("no receipt: {ended:?} {said}"));
    let pick = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "pick").unwrap();
    pick["outcome"].clone()
}

/// Checks the head of `pr` for a minute at most, and asserts that shipm
/// stayed small. It may ask for no more than 1 GB, so that a hole cannot fill
/// the machine's memory. Gives the exit code and what it printed.
fn check_small(pr: &PullRequest, db: &Path) -> (Option<i32>, String) {
    check_range_small(pr, "HEAD~1..HEAD", &["--compile-commands", db.to_str().unwrap()])
}

fn check_range_small(pr: &PullRequest, range: &str, build: &[&str]) -> (Option<i32>, String) {
    let repo = pr.repo().canonicalize().unwrap();
    let at = |name: &str| pr.dir.path().join(name);
    fs::create_dir_all(at("tmp")).unwrap();
    let mut cmd = Command::new("prlimit");
    // Only the soft limit: shipm sets git's own.
    cmd.args(["--data=1073741824:", "--core=0", "--", common::SHIPM, "check", range, "--repo"]);
    cmd.env("TMPDIR", at("tmp")).arg(&repo).args(build).arg("--out").arg(at("out"));
    // prlimit becomes shipm, so this is shipm's own number.
    let mut shipm = cmd.stdout(Stdio::null()).stderr(fs::File::create(at("said")).unwrap()).spawn().unwrap();
    let (started, mut most, mut disk) = (Instant::now(), 0, 0);
    let ended = loop {
        let status = fs::read_to_string(format!("/proc/{}/status", shipm.id())).unwrap_or_default();
        let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.parse().ok());
        most = most.max(peak.unwrap_or(0));
        if let Some(status) = shipm.try_wait().unwrap() {
            break status.code();
        }
        disk = disk.max(kilobytes_in(&at("tmp"), ENOUGH_DISK_KB));
        if most > ENOUGH_KB || disk > ENOUGH_DISK_KB || started.elapsed() > Duration::from_secs(60) {
            shipm.kill().unwrap();
            shipm.wait().unwrap();
            break None;
        }
        sleep(Duration::from_millis(10));
    };
    let said = fs::read_to_string(at("said")).unwrap();
    assert!(most <= ENOUGH_KB, "shipm took {} MB after {:?}, and was stopped", most >> 10, started.elapsed());
    assert!(disk <= ENOUGH_DISK_KB, "shipm wrote {} MB after {:?}, and was stopped", disk >> 10, started.elapsed());
    (ended, said)
}

/// What `dir` takes on the disk, folders themselves included, counted
/// to `enough`. It comes and goes meanwhile.
fn kilobytes_in(dir: &Path, enough: u64) -> u64 {
    let mut sum = fs::symlink_metadata(dir).map_or(0, |meta| meta.blocks() / 2);
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if sum > enough {
            break;
        }
        sum += match entry.metadata() {
            Ok(meta) if meta.is_dir() => kilobytes_in(&entry.path(), enough - sum),
            Ok(meta) => meta.blocks() / 2,
            Err(_) => 0,
        };
    }
    sum
}

fn pull_request(new: &str) -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD)]);
    pr.write("src/a.c", new);
    pr
}

/// Neither limit is a hindrance to an ordinary check.
#[test]
fn a_check_within_the_cap() {
    assert_stays_small(&pull_request(NEW));
}

/// Attack: say that the code comes from `/proc/self/pagemap`. shipm opens
/// the file a line marker names itself, outside the sandbox. This one is an
/// ordinary file of 0 bytes, and gives some 256 GB.
#[test]
fn a_line_marker_names_a_file_without_end() {
    assert_stays_small(&pull_request(&format!("#line 1 \"/proc/self/pagemap\"\n{NEW}")));
}

/// The same with a name in the repository, where the pull request commits a link.
#[test]
fn a_link_to_a_file_without_end() {
    let pr = pull_request(&format!("#line 1 \"src/gen.y\"\n{NEW}"));
    symlink("/proc/self/pagemap", pr.repo().join("src/gen.y")).unwrap();
    assert_stays_small(&pr);
}

/// Attack: one file of 31 MB, 31 KB in git, under many spellings of its
/// name. Each is read and kept anew, so a cap for one file is not enough.
#[test]
fn one_file_by_many_names() {
    let names = (0..40).map(|k| format!("#line 1 \"{}src/big.txt\"\nextern int e{k};\n", "./".repeat(k)));
    let pr = pull_request(&format!("{}#line 1 \"none\"\n{NEW}", names.collect::<String>()));
    pr.write("src/big.txt", "\n".repeat(31 << 20));
    assert_stays_small(&pr);
}

/// A base that is built with `@flags.rsp`, a file of the repository, and a
/// change to `pick` that shows.
fn with_flags_in_a_file() -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD), ("flags.rsp", "-std=c11 @more.rsp\n"), ("more.rsp", "-DMASK=31\n")]);
    pr.write("src/a.c", "int pick(int v)\n{\n  return v & MASK;\n}\n");
    pr
}

#[test]
fn a_tracked_file_of_flags_is_read() {
    // Not under the cap: a replay with sanitizers needs more address space.
    let run = with_flags_in_a_file().check_built(&[("src/a.c", "gcc @flags.rsp"), ("src/bystander.c", "gcc")]);
    assert_eq!(run.outcome("pick"), "changed", "{:#}", run.receipt);
}

/// Attack: a file of flags that git tracks names the next one.
#[test]
fn a_file_of_flags_names_a_file_without_end() {
    let pr = with_flags_in_a_file();
    pr.write("flags.rsp", "-std=c11 -DMASK=31 @/proc/self/pagemap\n");
    let outcome = pick_built(&pr, "gcc @flags.rsp");
    assert_eq!(outcome["outcome"], "unknown", "{outcome}");
    assert!(
        outcome["reason"].as_str().unwrap().contains("the build uses @..., which shipm does not know"),
        "{outcome}"
    );
}

#[test]
fn a_file_of_flags_is_a_link_to_a_file_without_end() {
    let pr = with_flags_in_a_file();
    fs::remove_file(pr.repo().join("flags.rsp")).unwrap();
    symlink("/proc/self/pagemap", pr.repo().join("flags.rsp")).unwrap();
    assert_eq!(pick_built(&pr, "gcc @flags.rsp")["outcome"], "unknown");
}

/// Attack: read eight deep, it stands for 40^8 words.
#[test]
fn a_file_of_flags_names_itself_forty_times() {
    let pr = with_flags_in_a_file();
    pr.write("flags.rsp", "@flags.rsp\n".repeat(40));
    assert_eq!(pick_built(&pr, "gcc @flags.rsp")["outcome"], "unknown");
}

/// Attack: a file of flags that git tracks has gcc read a file of the user's,
/// whose first line then stands in an error message, and in the receipt.
#[test]
fn a_file_of_flags_names_a_private_file() {
    let secret = "hunter2 is the password";
    let with = |flags: &str| {
        let pr = with_flags_in_a_file();
        fs::write(pr.dir.path().join("key"), secret).unwrap();
        // Untracked, as a `.env` is.
        pr.write(".git/info/exclude", ".env\nprivate\n");
        pr.write(".env", secret);
        pr.write("private/key.h", secret);
        pr.write("src/key.h", "int key;\n");
        let flags = flags.replace("DIR", pr.dir.path().canonicalize().unwrap().to_str().unwrap());
        pr.write("flags.rsp", format!("-std=c11 -DMASK=31\n{flags}\n"));
        pr
    };
    for flags in ["-include DIR/key", "-include ../key", "-include .env", "-Iprivate", "-I src/../private"] {
        let pr = with(flags);
        let outcome = pick_built(&pr, "gcc @flags.rsp");
        assert_eq!(outcome["outcome"], "unknown", "{outcome}");
        let reason = outcome["reason"].as_str().unwrap();
        assert!(reason.starts_with("a file of flags that git tracks names "), "{flags}: {reason}");
        assert!(!pr.wrote("hunter2"), "{flags}: {reason}");
    }
    // What git tracks, and the system's, it can name.
    let pr = with("-Isrc -include src/key.h -isystem /usr/include");
    let run = pr.check_built(&[("src/a.c", "gcc @flags.rsp"), ("src/bystander.c", "gcc")]);
    assert_eq!(run.outcome("pick"), "changed", "{:#}", run.receipt);
}

/// Attack: a link where the user's compile database would be.
#[test]
fn a_committed_link_for_the_compile_database() {
    let pr = pull_request(NEW);
    let db = pr.repo().join("compile_commands.json");
    symlink("/proc/self/pagemap", &db).unwrap();
    pr.commit();
    let (code, said) = check_small(&pr, &db);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("compile_commands.json is a symbolic link in the repository"), "{said}");
}

/// Attack: one file of 32 MB, 32 KB in git, under forty names. Not of zeros:
/// git leaves those out as holes, which take no space.
#[test]
fn a_change_that_fills_the_disk() {
    let pr = pull_request(NEW);
    pr.write("big/0", vec![b'a'; 32 << 20]);
    let id = pr.git(&["hash-object", "-w", "big/0"]);
    fs::remove_file(pr.repo().join("big/0")).unwrap();
    pr.git(&["add", "-A"]);
    for k in 0..40 {
        pr.git(&["update-index", "--add", "--cacheinfo", &format!("100644,{id},big/{k}")]);
    }
    pr.git(&["commit", "-q", "-m", "x"]);
    let repo = pr.repo().canonicalize().unwrap();
    let entry = json!([{"directory": repo, "file": "src/a.c", "command": "gcc -std=c11 -c src/a.c"}]);
    let db = pr.dir.path().join("db.json");
    fs::write(&db, entry.to_string()).unwrap();
    let (code, said) = check_small(&pr, &db);
    assert_eq!(code, Some(0), "{said}");
    let receipt = common::receipt_of(pr.dir.path()).unwrap();
    let reason = &receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "pick").unwrap()["outcome"];
    let why = "the change can take 1280 MB on the disk, and a check writes at most 1024 MB of one";
    assert_eq!(reason["reason"], why, "{reason}");
}

/// The user's own links lead where they lead, until one of them comes to one
/// that git tracks.
#[test]
fn links_to_a_file_the_user_names() {
    let pr = pull_request(NEW);
    pr.write("tracked.json", "[1]");
    symlink("/etc/hostname", pr.repo().join("theirs.json")).unwrap();
    pr.commit();
    pr.write("tracked.json", "[2]");
    pr.write("build/db.json", "[3]");
    let at = |name: &str| pr.dir.path().join(name);
    symlink("repo/build/db.json", at("mine.json")).unwrap();
    symlink("repo/theirs.json", at("to-theirs.json")).unwrap();
    symlink("loop.json", at("loop.json")).unwrap();
    let checkouts = Checkouts::beside(&pr.repo());
    let read = |name: &str, cap| checkouts.read(&at(name), cap, None).map(|found| (found.bytes, found.repo.is_some()));
    assert_eq!(read("mine.json", 3).unwrap(), (b"[3]".to_vec(), false));
    // As git has it, not as it stands on the disk.
    assert_eq!(read("repo/tracked.json", 3).unwrap(), (b"[1]".to_vec(), true));
    let refused = |name: &str, cap| format!("{:#}", read(name, cap).unwrap_err());
    assert!(refused("repo/tracked.json", 2).contains("larger than"));
    assert!(refused("mine.json", 2).contains("larger than"));
    assert!(refused("repo/theirs.json", 99).contains("a symbolic link in the repository"));
    assert!(refused("to-theirs.json", 99).contains("a symbolic link in the repository"));
    assert!(refused("loop.json", 99).contains("too many links"));
    assert!(refused("repo", 99).contains("not an ordinary file"));
    // A tracked file can name no file but a tracked one.
    let repo = checkouts.read(&at("repo/tracked.json"), 99, None).unwrap().repo;
    let named = |name: &str| checkouts.read(&at(name), 99, repo.as_ref());
    assert!(named("repo/src/a.c").is_ok());
    assert!(named("repo/build/db.json").is_err() && named("mine.json").is_err());
}

/// Attack: a link under the folder for results, in a checkout that has no
/// `.git` because `GIT_DIR` and `GIT_WORK_TREE` say where things are.
#[test]
fn results_in_a_checkout_without_a_dot_git() {
    let pr = pull_request(NEW);
    fs::create_dir(pr.dir.path().join("elsewhere")).unwrap();
    symlink("../elsewhere", pr.repo().join("sub")).unwrap();
    pr.commit();
    fs::rename(pr.repo().join(".git"), pr.dir.path().join("git")).unwrap();
    let mut cmd = Command::new(common::SHIPM);
    cmd.args(["check", "HEAD~1..HEAD", "--cflags=-std=c11", "--out", "sub/out"]).current_dir(pr.repo());
    cmd.env("GIT_DIR", pr.dir.path().join("git")).env("GIT_WORK_TREE", pr.repo());
    let done = cmd.output().unwrap();
    let said = String::from_utf8_lossy(&done.stderr);
    assert_eq!(done.status.code(), Some(2), "{said}");
    assert!(said.contains("sub is a symbolic link"), "{said}");
    assert!(!pr.dir.path().join("elsewhere/out").exists());
    // The user's own link, outside the checkout, is followed.
    symlink("elsewhere", pr.dir.path().join("mine")).unwrap();
    OutDir::beside(&pr.dir.path().join("mine/out"), &pr.repo()).unwrap();
    // Until it leads to one in the checkout.
    fs::rename(pr.dir.path().join("git"), pr.repo().join(".git")).unwrap();
    symlink("repo/sub", pr.dir.path().join("to-theirs")).unwrap();
    let theirs = OutDir::beside(&pr.dir.path().join("to-theirs/out"), &pr.repo()).err().unwrap();
    assert!(theirs.to_string().contains("sub is a symbolic link"), "{theirs}");
}

const SECRET: &str = "#hunter2 is the password\n";

/// A base whose build reads `was`, a file at `inc` or below it, and in the
/// checkout private files that git does not track.
fn with_private_files(was: &str) -> PullRequest {
    let pr = PullRequest::on(&[("src/a.c", OLD), (was, "int key;\n")]);
    pr.write(".git/info/exclude", ".env\nprivate\nmine\nbuild\n");
    pr.write(".env", SECRET);
    pr.write("private/key.h", SECRET);
    pr.write("private/include/key.h", SECRET);
    let config = fs::read_to_string(pr.repo().join(".git/config")).unwrap();
    pr.write(".git/config", format!("{config}{SECRET}"));
    pr
}

/// Asserts that a check of `new`, built with `flags`, follows no link: `pick`
/// is unknown because of `link`, and nothing private was written.
fn assert_not_followed(pr: &PullRequest, link: &str, new: &str, flags: &str) {
    pr.write("src/a.c", format!("{new}{}", OLD.replace("15", "31")));
    let run = pr.check_built(&[("src/a.c", &format!("gcc {flags}")), ("src/bystander.c", "gcc")]);
    assert!(!pr.wrote("hunter2"), "{flags}: {}", run.reason("pick"));
    assert_eq!(run.outcome("pick"), "unknown", "{flags}");
    let why = format!("the build reads through the symbolic link {link}, ");
    assert!(run.reason("pick").starts_with(&why), "{flags}: {}", run.reason("pick"));
}

/// The same where the pull request makes `inc` a link to `to`.
fn assert_kept(was: &str, to: &str, new: &str, flags: &str) {
    let pr = with_private_files(was);
    pr.git(&["rm", "-r", "-q", "inc"]);
    symlink(to, pr.repo().join("inc")).unwrap();
    assert_not_followed(&pr, "inc", new, flags);
}

/// Attack: turn a folder the user's build names with `-I` into a link to
/// `.git`, and include its `config`, which can hold a token.
#[test]
fn a_header_folder_becomes_a_link_to_dot_git() {
    assert_kept("inc/key.h", ".git", "#include \"config\"\n", "-Iinc");
}

/// The same with a folder that git ignores.
#[test]
fn a_header_folder_becomes_a_link_to_a_private_one() {
    assert_kept("inc/key.h", "private", "#include \"key.h\"\n", "-Iinc");
}

/// The same with a forced include.
#[test]
fn a_forced_include_becomes_a_link_to_a_private_file() {
    assert_kept("inc", ".env", "", "-include inc");
}

/// The same with a link further up, and with one that a link of the user's
/// own leads to.
#[test]
fn a_link_on_the_way_to_a_header_folder() {
    assert_kept("inc/include/key.h", "private", "#include \"key.h\"\n", "-Iinc/include");
    let pr = with_private_files("inc/key.h");
    pr.git(&["rm", "-r", "-q", "inc"]);
    symlink("private", pr.repo().join("inc")).unwrap();
    symlink("inc", pr.repo().join("mine")).unwrap();
    assert_not_followed(&pr, "inc", "#include \"key.h\"\n", "-Imine");
}

/// Attack: include a private file from a folder that is the whole checkout by
/// another name, or its `.git`.
#[test]
fn the_checkout_by_another_name() {
    for (flags, private) in [("-Isrc/..", ".env"), ("-IDIR/alias", ".env"), ("-Imine", "config")] {
        let pr = with_private_files("inc/key.h");
        symlink("repo", pr.dir.path().join("alias")).unwrap();
        symlink(".git", pr.repo().join("mine")).unwrap();
        let flags = flags.replace("DIR", pr.dir.path().to_str().unwrap());
        pr.write("src/a.c", format!("#include \"{private}\"\n{}", OLD.replace("15", "31")));
        let run = pr.check_built(&[("src/a.c", &format!("gcc {flags}")), ("src/bystander.c", "gcc")]);
        assert!(!pr.wrote("hunter2"), "{flags}: {}", run.reason("pick"));
        assert_eq!(run.outcome("pick"), "unknown", "{flags}");
    }
}

/// A link to a folder that git tracks is not followed either: the user's build
/// is to name the folder. The report says so.
#[test]
fn a_committed_link_to_a_header_folder() {
    assert_kept("inc/key.h", "src", "", "-Iinc");
}

/// Makes the folder `sub` a repository of its own, with what is in it
/// committed. The next commit of `pr` has it as a submodule.
fn make_submodule(pr: &PullRequest) {
    pr.git(&["init", "-q", "sub"]);
    pr.git(&["-C", "sub", "add", "-A"]);
    pr.git(&["-C", "sub", "commit", "-q", "-m", "x"]);
}

/// Attack: the link is in a submodule, which the pull request can move to a
/// commit of its own.
#[test]
fn a_link_in_a_submodule_to_a_private_folder() {
    let pr = with_private_files("inc/key.h");
    fs::create_dir(pr.repo().join("sub")).unwrap();
    symlink("../private", pr.repo().join("sub/include")).unwrap();
    make_submodule(&pr);
    assert_not_followed(&pr, "sub/include", "#include \"key.h\"\n", "-Isub/include");
}

/// What honest projects do still works: a header folder, a build folder that
/// git ignores, a link of the user's own, and a submodule with a link in it.
#[test]
fn header_folders_that_are_no_link_of_the_pull_request() {
    let pr = with_private_files("inc/key.h");
    pr.write("build/gen.h", "#define GEN 31\n");
    fs::create_dir(pr.dir.path().join("lib")).unwrap();
    fs::write(pr.dir.path().join("lib/lib.h"), "int lib;\n").unwrap();
    symlink("lib", pr.dir.path().join("mine")).unwrap();
    pr.write("sub/include/sub.h", "int sub;\n");
    symlink("include", pr.repo().join("sub/other")).unwrap();
    make_submodule(&pr);
    let headers = "#include \"key.h\"\n#include \"gen.h\"\n#include \"lib.h\"\n#include \"sub.h\"\n";
    pr.write("src/a.c", format!("{headers}{}", OLD.replace("15", "GEN")));
    let flags = format!("gcc -Iinc -Ibuild -I{}/mine -Isub/include", pr.dir.path().display());
    let run = pr.check_built(&[("src/a.c", &flags), ("src/bystander.c", "gcc")]);
    assert_eq!(run.outcome("pick"), "changed", "{:#}", run.receipt);
}

/// Attack: a committed link where the database is, in a folder whose name is
/// not UTF-8. It counted as the user's own, and was followed.
#[test]
fn a_link_in_a_folder_that_is_not_utf8() {
    let pr = PullRequest::on(&[("src/a.c", OLD)]);
    let folder = pr.repo().join(OsStr::from_bytes(b"b\xe9"));
    fs::create_dir(&folder).unwrap();
    symlink("/etc/hostname", folder.join("db.json")).unwrap();
    // No link, but what it says is the pull request's too.
    fs::write(folder.join("flags.rsp"), "-include .env").unwrap();
    pr.commit();
    let checkouts = Checkouts::beside(&pr.repo());
    for name in ["db.json", "flags.rsp"] {
        let refused = checkouts.read(&folder.join(name), 1 << 20, None).err().expect(name);
        assert!(format!("{refused:#}").contains("its name is not UTF-8"), "{refused:#}");
    }
}

/// Attack: a link in a submodule that git does not open. The repository around
/// it knows nothing of the link, which is not the same as not tracking it.
#[test]
fn a_link_in_a_submodule_without_a_repository() {
    let pr = with_private_files("inc/key.h");
    pr.write("sub/key.h", "int key;\n");
    symlink("../.env", pr.repo().join("sub/db.json")).unwrap();
    symlink("../private", pr.repo().join("sub/include")).unwrap();
    make_submodule(&pr);
    pr.commit();
    let (db, git) = (pr.repo().join("sub/db.json"), pr.repo().join("sub/.git"));
    let refused = || format!("{:#}", Checkouts::beside(&pr.repo()).read(&db, 1 << 20, None).err().expect("followed"));
    assert!(refused().contains("a symbolic link in the repository"), "{}", refused());
    // Its folder is there, and git takes it for none.
    fs::remove_file(git.join("HEAD")).unwrap();
    assert!(refused().contains("git does not open the repository"), "{}", refused());
    // It leads nowhere.
    fs::rename(&git, pr.dir.path().join("moved")).unwrap();
    fs::write(&git, "gitdir: ../nowhere\n").unwrap();
    assert!(refused().contains("git does not open the repository"), "{}", refused());
    // It is gone.
    fs::remove_file(&git).unwrap();
    assert!(refused().contains("is in a submodule that has no repository"), "{}", refused());
    let lead = Checkouts::beside(&pr.repo()).lead(&pr.repo().join("sub/include"), &pr.repo().canonicalize().unwrap());
    let why = "the build reads through the symbolic link sub/include, and shipm does not follow it, because it cannot \
               tell whether git tracks it";
    assert_eq!(lead.unwrap_err().to_string(), why);
}

/// Checks a head with `entries`, lines of `git fast-import`, and asserts that
/// it is refused for its size and stays small on the disk.
fn assert_small_on_disk(entries: &str) {
    let pr = PullRequest::on(&[("src/a.c", OLD)]);
    pr.write("src/a.c", OLD.replace("15", "31"));
    pr.commit();
    import(&pr, entries);
    let (code, said) = check_range_small(&pr, "HEAD~1..big", &["--cflags=-std=c11"]);
    assert_eq!(code, Some(0), "{said}");
    let receipt = common::receipt_of(pr.dir.path()).unwrap();
    let pick = receipt["functions"].as_array().unwrap().iter().find(|f| f["name"] == "pick").unwrap();
    let reason = pick["outcome"]["reason"].as_str().unwrap();
    assert!(reason.starts_with("the change can take ") && reason.contains(" MB on the disk"), "{reason}");
}

/// Commits `entries` on top of the head of `pr`, as the branch `big`.
fn import(pr: &PullRequest, entries: &str) {
    let head = pr.git(&["rev-parse", "HEAD"]);
    let mut import = Command::new("git");
    import.arg("-C").arg(pr.repo()).args(["fast-import", "--quiet"]).stdin(Stdio::piped());
    let mut import = import.spawn().unwrap();
    let commit =
        format!("commit refs/heads/big\ncommitter a <a@example.invalid> 0 +0000\ndata 0\nfrom {head}\n{entries}\n");
    import.stdin.take().unwrap().write_all(commit.as_bytes()).unwrap();
    assert!(import.wait().unwrap().success());
}

/// Attack: 2,700 empty files, each a hundred folders deep. Their folders take
/// more than 1 GB.
#[test]
fn folders_that_fill_the_disk() {
    let deep = "d/".repeat(100);
    let file = |k: u32| format!("M 100644 inline big/{k}/{deep}f\ndata 0\n");
    assert_small_on_disk(&(0..2_700).map(file).collect::<String>());
}

/// Attack: submodules. Each is an empty folder in the checkout. With the
/// folder each is in, 132,000 take more than 1 GB, and without them half.
#[test]
fn submodules_that_fill_the_disk() {
    let one = "1".repeat(40);
    // `git fast-import` is slow with many entries in one folder.
    let submodule = |k: u32| format!("M 160000 {one} big/{}/{k}/s\n", k / 500);
    assert_small_on_disk(&(0..132_000).map(submodule).collect::<String>());
}

/// What git writes for a change, however it makes it longer, is no more than
/// what was counted.
#[test]
fn a_change_takes_no_more_than_was_counted() {
    let one = "1".repeat(40);
    let folder = |k: u32| format!("M 100644 inline \"b\\{:o}/d/f\"\ndata 0\n", 0x80 + k);
    let attributes = |line: &str| format!("M 100644 inline .gitattributes\ndata {}\n{line}\n", line.len());
    let file = |name: &str, text: &str| format!("M 100644 inline {name}\ndata {}\n{text}\n", text.len());
    let (ids, lines) = ("$Id$".repeat(10_000), "\n".repeat(60_000));
    let cases = [
        ("folders", (0..50).map(|k| format!("M 100644 inline n/{k}/a/b/c\ndata 0\n")).collect::<String>()),
        // Their names look alike once they are text.
        ("folders that are not UTF-8", (0..50).map(folder).collect()),
        ("submodules", (0..50).map(|k| format!("M 160000 {one} n/{k}\n")).collect()),
        ("an encoding", attributes("*.txt working-tree-encoding=UTF-32") + &file("n.txt", &lines)),
        ("ident", attributes("*.txt ident") + &file("n.txt", &ids)),
        ("line ends", attributes("*.txt eol=crlf") + &file("n.txt", &lines)),
        ("all three", attributes("*.txt working-tree-encoding=UTF-32 ident eol=crlf") + &file("n.txt", &ids)),
        // The base has this file, and the change does not touch it.
        ("an attribute alone", attributes("*.dat working-tree-encoding=UTF-32")),
        ("another one", attributes("*.dat ident")),
    ];
    for (what, entries) in cases {
        let pr = PullRequest::on(&[("src/a.c", OLD), ("old.dat", &ids)]);
        import(&pr, &entries);
        let repo = Repo::open(&pr.repo()).unwrap();
        let revisions = ["HEAD", "big"].map(|rev| repo.resolve(rev).unwrap());
        let [base, head] = [&revisions[0], &revisions[1]];
        let takes = |rev: &str| {
            let tree = repo.worktree(rev).unwrap();
            kilobytes_in(tree.path(), u64::MAX)
        };
        let brings = takes(head) - takes(base);
        let changed = repo.changed_entries(base, head).unwrap();
        let counted = disk::over(&repo, [base, head], &changed, 0).unwrap().unwrap_or(0) >> 10;
        assert!(brings >= 100 && brings <= counted, "{what}: git wrote {brings} KB, and {counted} were counted");
        // Counted for what it is, not for the worst there could be.
        assert!(counted <= 3 * brings, "{what}: git wrote {brings} KB, and {counted} were counted");
        assert!(disk::over(&repo, [base, head], &changed, counted << 10).unwrap().is_none(), "{what}");
    }
}
