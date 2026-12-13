use shipm::changed::changed_functions;
use shipm::model::{ChangeStatus, FileChange, FunctionChange, LineRange};

fn fc(old: &[(u32, u32)], new: &[(u32, u32)]) -> FileChange {
    FileChange {
        path: "a.c".into(),
        old_path: "a.c".into(),
        old_ranges: old.iter().map(|&(start, end)| LineRange { start, end }).collect(),
        new_ranges: new.iter().map(|&(start, end)| LineRange { start, end }).collect(),
        status: ChangeStatus::Modified,
    }
}

const OLD: &str = "\
int keep(int x)
{
  return x;
}

int edit(int x)
{
  return x + 1;
}
";

#[test]
fn modified_when_hunk_inside_body() {
    let new = OLD.replace("x + 1", "x + 2");
    let got = changed_functions(&fc(&[(8, 8)], &[(8, 8)]), Some(OLD), Some(&new)).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "edit");
    assert_eq!(got[0].path, "a.c");
    assert_eq!(got[0].change, FunctionChange::Modified);
}

#[test]
fn added_and_removed() {
    let new = OLD.replace("int edit(int x)", "int fresh(int x)");
    let got = changed_functions(&fc(&[(6, 6)], &[(6, 6)]), Some(OLD), Some(&new)).unwrap();
    let pairs: Vec<(&str, FunctionChange)> = got.iter().map(|c| (c.name.as_str(), c.change)).collect();
    assert_eq!(pairs, vec![("edit", FunctionChange::Removed), ("fresh", FunctionChange::Added)]);
}

#[test]
fn no_token_change_for_comment_edit() {
    let new = OLD.replace("  return x + 1;", "  /* one more */\n  return x + 1;");
    let got = changed_functions(&fc(&[], &[(8, 8)]), Some(OLD), Some(&new)).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].change, FunctionChange::NoTokenChange);
}

#[test]
fn hunk_between_functions_ignored() {
    let new = OLD.replace("}\n\nint edit", "}\n\n\nint edit");
    let got = changed_functions(&fc(&[], &[(6, 6)]), Some(OLD), Some(&new)).unwrap();
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn pure_insertion_inside_body_is_modified() {
    let new = OLD.replace("  return x + 1;", "  x = x * 2;\n  return x + 1;");
    let got = changed_functions(&fc(&[], &[(8, 8)]), Some(OLD), Some(&new)).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].name.as_str(), got[0].change), ("edit", FunctionChange::Modified));
}

#[test]
fn deleted_file_removes_every_function() {
    let mut change = fc(&[(1, 9)], &[]);
    change.status = ChangeStatus::Deleted;
    let got = changed_functions(&change, Some(OLD), None).unwrap();
    let names: Vec<&str> = got.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["edit", "keep"]);
    assert!(got.iter().all(|c| c.change == FunctionChange::Removed));
}
