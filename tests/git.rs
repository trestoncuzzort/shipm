use std::fs;
use std::path::Path;
use std::process::Command;

use shipm::git::Repo;
use shipm::model::ChangeStatus;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=shipm-test", "-c", "user.email=test@example.invalid"])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {:?} failed", args);
}

/// A repository with two commits: the second changes a.c and notes.txt.
fn two_commit_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    git(p, &["init", "-q", "-b", "main"]);
    fs::write(p.join("a.c"), "int f(void) {\n  return 1;\n}\n").unwrap();
    fs::write(p.join("notes.txt"), "one\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", "first"]);
    fs::write(p.join("a.c"), "int f(void) {\n  return 2;\n}\n").unwrap();
    fs::write(p.join("notes.txt"), "two\n").unwrap();
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", "second"]);
    dir
}

#[test]
fn changed_files_lists_every_file_a_range_changes() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    assert_eq!(repo.changed_files("HEAD~1", "HEAD").unwrap(), vec!["a.c".to_string(), "notes.txt".to_string()]);
}

#[test]
fn checkout_files_tell_tracked_from_untracked_and_changed_from_unchanged() {
    let dir = two_commit_repo();
    let p = dir.path();
    fs::create_dir_all(p.join("build")).unwrap();
    fs::write(p.join("build/config.h"), "#define X 1\n").unwrap();
    fs::write(p.join(".gitignore"), "build/\n").unwrap();
    fs::write(p.join(".env"), "KEY=1\n").unwrap();
    let files = Repo::open(p).unwrap().checkout_files().unwrap();
    assert_eq!(files.tracked, vec!["a.c".to_string(), "notes.txt".to_string()]);
    assert!(files.changed.is_empty(), "{files:?}");
    // Written again with the same text, or with other line ends, it is the
    // same file. Told to git as one not to look at, it can still be another.
    let changed = || Repo::open(p).unwrap().checkout_files().unwrap().changed;
    let text = fs::read_to_string(p.join("a.c")).unwrap();
    fs::remove_file(p.join("a.c")).unwrap();
    fs::write(p.join("a.c"), text.replace('\n', "\r\n")).unwrap();
    assert!(changed().is_empty());
    git(p, &["update-index", "--assume-unchanged", "a.c"]);
    assert!(changed().is_empty());
    fs::write(p.join("a.c"), "int other;\n").unwrap();
    fs::remove_file(p.join("notes.txt")).unwrap();
    let id = Repo::open(p).unwrap().blobs_at("HEAD").unwrap()[&b"a.c"[..]].clone();
    assert_eq!(changed(), [("a.c".to_string(), Some(id)), ("notes.txt".to_string(), None)].into());
}

#[test]
fn resolve_gives_full_sha() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let sha = repo.resolve("HEAD").unwrap();
    assert_eq!(sha.len(), 40);
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(sha, repo.resolve("HEAD~1").unwrap());
}

#[test]
fn resolve_unknown_revision_is_an_error_naming_it() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let err = repo.resolve("nosuchrev").unwrap_err();
    assert!(format!("{err:#}").contains("nosuchrev"));
}

#[test]
fn open_rejects_a_directory_that_is_not_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Repo::open(dir.path()).is_err());
}

#[test]
fn changed_c_files_covers_only_c_files() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let files = repo.changed_c_files("HEAD~1", "HEAD").unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].status, files[0].new.path.as_str()), (ChangeStatus::Modified, "a.c"));
    let diff = repo.diff_blobs(&files[0].old.id, &files[0].new.id).unwrap();
    assert!(diff.contains("@@ -2 +2 @@"));
}

#[test]
fn a_renamed_file_keeps_both_names() {
    let dir = two_commit_repo();
    git(dir.path(), &["mv", "a.c", "b \"b.c"]);
    git(dir.path(), &["commit", "-q", "-m", "third"]);
    let files = Repo::open(dir.path()).unwrap().changed_c_files("HEAD~1", "HEAD").unwrap();
    assert_eq!(files.len(), 1);
    let names = (files[0].old.path.as_str(), files[0].new.path.as_str());
    assert_eq!((files[0].status, names), (ChangeStatus::Renamed, ("a.c", "b \"b.c")));
}

#[test]
fn blob_reads_a_file_at_each_revision() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let file = repo.changed_c_files("HEAD~1", "HEAD").unwrap().remove(0);
    let text = |id: &str| String::from_utf8(repo.blob(id, 1 << 20).unwrap()).unwrap();
    assert!(text(&file.old.id).contains("return 1;"));
    assert!(text(&file.new.id).contains("return 2;"));
    assert!(repo.blob(&file.new.id, 8).is_err());
}

#[test]
fn worktree_is_checked_out_and_removed_on_drop() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let path = {
        let wt = repo.worktree("HEAD~1").unwrap();
        let text = fs::read_to_string(wt.path().join("a.c")).unwrap();
        assert!(text.contains("return 1;"));
        wt.path().to_path_buf()
    };
    assert!(!path.exists());
    let out = Command::new("git").arg("-C").arg(dir.path()).args(["worktree", "list", "--porcelain"]).output().unwrap();
    let listing = String::from_utf8_lossy(&out.stdout);
    assert_eq!(listing.matches("worktree ").count(), 1, "{listing}");
}
