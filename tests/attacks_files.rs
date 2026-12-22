//! What a pull request has shipm itself read and write, outside the sandbox.
//! Every check here is stopped when it takes much memory or disk, so a hole
//! cannot fill the machine's.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::pull_request::PullRequest;
use serde_json::{json, Value};
use shipm::checkouts::Checkouts;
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
    let repo = pr.repo().canonicalize().unwrap();
    let at = |name: &str| pr.dir.path().join(name);
    fs::create_dir_all(at("tmp")).unwrap();
    let mut cmd = Command::new("prlimit");
    // Only the soft limit: shipm sets git's own.
    cmd.args(["--data=1073741824:", "--core=0", "--", common::SHIPM, "check", "HEAD~1..HEAD", "--repo"]);
    cmd.env("TMPDIR", at("tmp")).arg(&repo).arg("--compile-commands").arg(db).arg("--out").arg(at("out"));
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
        disk = disk.max(kilobytes_in(&at("tmp")));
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

/// What the files under `dir` take on the disk. They come and go meanwhile.
fn kilobytes_in(dir: &Path) -> u64 {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let size = |entry: fs::DirEntry| match entry.metadata() {
        Ok(meta) if meta.is_dir() => kilobytes_in(&entry.path()),
        Ok(meta) => meta.blocks() / 2,
        Err(_) => 0,
    };
    entries.map(size).sum()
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
    let why = "the change brings 1280 MB of files, and a check writes at most 1024 MB of them to the disk";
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
