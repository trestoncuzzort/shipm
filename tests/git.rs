use std::fs;
use std::path::Path;
use std::process::Command;

use shipm::git::Repo;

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
fn checkout_files_tell_tracked_from_untracked() {
    let dir = two_commit_repo();
    let p = dir.path();
    fs::create_dir_all(p.join("build")).unwrap();
    fs::write(p.join("build/config.h"), "#define X 1\n").unwrap();
    fs::write(p.join(".gitignore"), "build/\n").unwrap();
    fs::write(p.join(".env"), "KEY=1\n").unwrap();
    let files = Repo::open(p).unwrap().checkout_files().unwrap();
    assert_eq!(files.tracked, vec!["a.c".to_string(), "notes.txt".to_string()]);
    // Ignored files count: a build's generated headers usually are.
    let mut untracked = files.untracked.clone();
    untracked.sort();
    assert_eq!(untracked, vec![".env".to_string(), ".gitignore".to_string(), "build/config.h".to_string()]);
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
fn diff_u0_covers_only_c_files() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    let diff = repo.diff_u0("HEAD~1", "HEAD").unwrap();
    assert!(diff.contains("a.c"));
    assert!(!diff.contains("notes.txt"));
    assert!(diff.contains("@@ -2 +2 @@"));
}

#[test]
fn show_reads_a_file_at_a_revision() {
    let dir = two_commit_repo();
    let repo = Repo::open(dir.path()).unwrap();
    assert!(repo.show("HEAD~1", "a.c").unwrap().contains("return 1;"));
    assert!(repo.show("HEAD", "a.c").unwrap().contains("return 2;"));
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
