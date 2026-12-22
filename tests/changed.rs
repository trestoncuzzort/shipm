use shipm::cfuncs::functions;
use shipm::changed::{changed_in_text, changed_in_units, Version};
use shipm::model::{ChangeStatus, ChangedFunction, FileChange, FunctionChange, LineRange};
use shipm::origin::Origins;
use shipm::parsed::ParsedUnit;

fn changed_functions(fc: &FileChange, old: Option<&str>, new: Option<&str>) -> anyhow::Result<Vec<ChangedFunction>> {
    let read = |src: Option<&str>| functions(src.unwrap_or_default());
    Ok(changed_in_text(fc, &read(old)?, &read(new)?))
}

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

/// The changes between two preprocessed units whose text is also the file's.
fn between(old: &str, new: &str, ranges: &[(u32, u32)]) -> Vec<(String, FunctionChange)> {
    let change = fc(ranges, ranges);
    let unit = |text: &str| ParsedUnit::new(text.to_string(), Origins::default()).unwrap();
    let (before, after) = (unit(old), unit(new));
    let (was, is) = (functions(old).unwrap(), functions(new).unwrap());
    let text = changed_in_text(&change, &was, &is);
    let old = Version { path: "a.c", written: &was, unit: Some(&before) };
    let new = Version { path: "a.c", written: &is, unit: Some(&after) };
    changed_in_units(&change, &text, &old, &new).functions.into_iter().map(|c| (c.name, c.change)).collect()
}

#[test]
fn what_a_function_reaches_decides_no_token_change() {
    // `f` is touched and its tokens stay; each pair differs elsewhere.
    let unit = |before: &str| format!("{before}int f(int x)\n{{\n  return use(x);\n}}\n");
    let same = |old: &str, new: &str| {
        let line = old.matches('\n').count() as u32 + 3;
        between(&unit(old), &unit(new), &[(line, line)]).contains(&("f".into(), FunctionChange::NoTokenChange))
    };
    let helper = |t: &str| format!("{t}static int use(int x) {{ return sizeof(struct s) + LIMIT + x; }}\n");
    let types = "struct s { int a; };\nenum { LIMIT = 4 };\nstatic int unrelated(int x) { return x; }\n";
    let old = helper(types);
    assert!(same(&old, &old));
    assert!(same(&old, &old.replace("return x;", "return -x;")), "nothing f reaches");
    assert!(!same(&old, &old.replace("int a;", "char a;")), "a structure");
    assert!(!same(&old, &old.replace("= 4", "= 5")), "an enumeration constant");
    assert!(!same(&old, &old.replace("+ x;", "- x;")), "a function");
    let packed =
        |at: &str| old.replace(at, &format!("#pragma pack(1)\n{at}")).replace("\nstatic int unr", " static int unr");
    assert!(!same(&packed("enum"), &packed("struct s {")), "a pragma that moved");
}

#[test]
fn functions_the_diff_touches_come_first() {
    let old = "int a(int x) { return x + 1; }\nint b(int x) { return x + 1; }\n";
    let got = between(old, &old.replace("+ 1", "+ 2"), &[(2, 2)]);
    assert_eq!(got, [("b".into(), FunctionChange::Modified), ("a".into(), FunctionChange::Modified)]);
}
