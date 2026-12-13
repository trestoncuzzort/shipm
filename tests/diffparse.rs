use shipm::diffparse::parse_unified_zero;
use shipm::model::{ChangeStatus, LineRange};

fn r(start: u32, end: u32) -> LineRange {
    LineRange { start, end }
}

const MODIFIED: &str = "\
diff --git a/src/a.c b/src/a.c
index 1234567..89abcde 100644
--- a/src/a.c
+++ b/src/a.c
@@ -10,3 +12,4 @@ int f(void)
-one
-two
-three
+uno
+dos
+tres
+cuatro
";

#[test]
fn hunk_with_counts() {
    let changes = parse_unified_zero(MODIFIED);
    assert_eq!(changes.len(), 1);
    let c = &changes[0];
    assert_eq!(c.path, "src/a.c");
    assert_eq!(c.old_path, "src/a.c");
    assert_eq!(c.status, ChangeStatus::Modified);
    assert_eq!(c.old_ranges, vec![r(10, 12)]);
    assert_eq!(c.new_ranges, vec![r(12, 15)]);
}

#[test]
fn pure_deletion() {
    let diff = "\
diff --git a/a.c b/a.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/a.c
@@ -5,2 +4,0 @@ int g(void)
-x
-y
";
    let c = &parse_unified_zero(diff)[0];
    assert_eq!(c.old_ranges, vec![r(5, 6)]);
    assert!(c.new_ranges.is_empty());
}

#[test]
fn pure_insertion() {
    let diff = "\
diff --git a/a.c b/a.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/a.c
@@ -7,0 +8,2 @@ int g(void)
+x
+y
";
    let c = &parse_unified_zero(diff)[0];
    assert!(c.old_ranges.is_empty());
    assert_eq!(c.new_ranges, vec![r(8, 9)]);
}

#[test]
fn single_line_no_count() {
    let diff = "\
diff --git a/a.c b/a.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/a.c
@@ -3 +3 @@
-x
+y
";
    let c = &parse_unified_zero(diff)[0];
    assert_eq!(c.old_ranges, vec![r(3, 3)]);
    assert_eq!(c.new_ranges, vec![r(3, 3)]);
}

#[test]
fn rename_detected() {
    let diff = "\
diff --git a/a.c b/b.c
similarity index 90%
rename from a.c
rename to b.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/b.c
@@ -3 +3 @@
-x
+y
";
    let c = &parse_unified_zero(diff)[0];
    assert_eq!(c.status, ChangeStatus::Renamed);
    assert_eq!(c.old_path, "a.c");
    assert_eq!(c.path, "b.c");
}

#[test]
fn pure_rename_without_hunks() {
    let diff = "\
diff --git a/a.c b/b.c
similarity index 100%
rename from a.c
rename to b.c
";
    let changes = parse_unified_zero(diff);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].status, ChangeStatus::Renamed);
    assert_eq!(changes[0].old_path, "a.c");
    assert_eq!(changes[0].path, "b.c");
    assert!(changes[0].old_ranges.is_empty() && changes[0].new_ranges.is_empty());
}

#[test]
fn added_file() {
    let diff = "\
diff --git a/new.c b/new.c
new file mode 100644
index 0000000..e69de29
--- /dev/null
+++ b/new.c
@@ -0,0 +1,3 @@
+a
+b
+c
";
    let c = &parse_unified_zero(diff)[0];
    assert_eq!(c.status, ChangeStatus::Added);
    assert_eq!(c.path, "new.c");
    assert_eq!(c.new_ranges, vec![r(1, 3)]);
    assert!(c.old_ranges.is_empty());
}

#[test]
fn deleted_file() {
    let diff = "\
diff --git a/old.c b/old.c
deleted file mode 100644
index 1234567..0000000
--- a/old.c
+++ /dev/null
@@ -1,2 +0,0 @@
-a
-b
";
    let c = &parse_unified_zero(diff)[0];
    assert_eq!(c.status, ChangeStatus::Deleted);
    assert_eq!(c.path, "old.c");
    assert_eq!(c.old_path, "old.c");
    assert_eq!(c.old_ranges, vec![r(1, 2)]);
}

#[test]
fn removed_line_that_looks_like_a_header() {
    // A removed line whose text starts with "-- a/x" shows as "--- a/x" in
    // the diff. The parser must count hunk lines, not guess from prefixes.
    let diff = "\
diff --git a/a.c b/a.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/a.c
@@ -4,2 +4,1 @@
--- a/other.c
-+++ b/other.c
+kept
@@ -9 +8 @@
-p
+q
";
    let changes = parse_unified_zero(diff);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "a.c");
    assert_eq!(changes[0].old_ranges, vec![r(4, 5), r(9, 9)]);
    assert_eq!(changes[0].new_ranges, vec![r(4, 4), r(8, 8)]);
}

#[test]
fn several_files_and_no_newline_marker() {
    let diff = "\
diff --git a/a.c b/a.c
index 1234567..89abcde 100644
--- a/a.c
+++ b/a.c
@@ -1 +1 @@
-x
\\ No newline at end of file
+y
\\ No newline at end of file
diff --git a/b.c b/b.c
index 1234567..89abcde 100644
--- a/b.c
+++ b/b.c
@@ -2 +2 @@
-x
+y
";
    let changes = parse_unified_zero(diff);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].path, "a.c");
    assert_eq!(changes[1].path, "b.c");
    assert_eq!(changes[1].new_ranges, vec![r(2, 2)]);
}
