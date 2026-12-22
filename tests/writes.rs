//! What outside code writes in the last try, and what is said about it.

use shipm::cfuncs::prototypes;
use shipm::ctypes::Typedefs;
use shipm::harness::{Bounds, Global};
use shipm::stubs::StandIns;
use shipm::writes::{needed, parameters, refused, Reader, Writes, MOST_BYTES};

const UNIT: &str =
    "int stat_it(const char *path, int *to);\nvoid list(char **all);\nlong read(int, void *, unsigned long);\n";

fn stand_ins(outside: &[&str]) -> (StandIns, shipm::audit::Written) {
    let (types, declared) = (Typedefs::from_unit(UNIT).unwrap(), prototypes(UNIT).unwrap());
    let outside: Vec<String> = outside.iter().map(|s| s.to_string()).collect();
    let all = StandIns::new(&outside, &declared, &Bounds::default(), &types, [&Default::default(); 2]).unwrap();
    (all, parameters(&outside, [(&declared, &types); 2]))
}

/// The pull request writes the new version's declarations.
#[test]
fn a_const_that_one_version_says_protects_nothing() {
    let written = |old: &str, new: &str| {
        let types = Typedefs::default();
        let (old, new) = (prototypes(old).unwrap(), prototypes(new).unwrap());
        let all = parameters(&["get".to_string()], [(&old, &types), (&new, &types)]);
        (all.modelled.len(), all.constant.len())
    };
    assert_eq!(written("void get(int *to);", "void get(int *to);"), (1, 0));
    assert_eq!(written("void get(const int *to);", "void get(const int *to);"), (0, 1));
    assert_eq!(written("void get(int *to);", "void get(const int *to);"), (1, 0));
    assert_eq!(written("void get(const int *to);", "void get(int *to);"), (1, 0));
    assert_eq!(written("", "void get(int *to);"), (1, 0), "only the new version calls it");
    assert_eq!(written("void get(int *to);", "void get(int **to);"), (0, 0), "neither, so the audit refuses it");
}

#[test]
fn only_what_can_be_written_is() {
    let (all, written) = stand_ins(&["stat_it"]);
    let model = all.writing(Writes::default(), &written).model();
    assert!(model.contains("shipm_to16_stat_it_1[2][8]") && !model.contains("shipm_to16_stat_it_0"), "{model}");
    assert!(model.contains("  shipm_outside(shipm_order[shipm_side], -1);\n"), "{model}");
    assert!(!all.model().contains("shipm_outside"), "the other tries write nothing");
    // Nothing to write, so there is nothing the last try would add.
    let (all, written) = stand_ins(&["list"]);
    assert!(!all.writing(Writes::default(), &written).is_writing());
}

/// Its answer says how much of the buffer `read` wrote.
#[test]
fn read_writes_as_much_as_it_answers() {
    let (all, written) = stand_ins(&["read"]);
    let model = all.writing(Writes::default(), &written).model();
    assert!(model.contains("room = (unsigned long)shipm_a2"), "{model}");
    assert!(model.contains("shipm_ret_read[shipm_calls_read[shipm_side]]) <= 0 ? 0"), "{model}");
    assert!(model.contains("shipm_outside(shipm_order[shipm_side], 0 + shipm_calls_read[shipm_side]);"), "{model}");
}

#[test]
fn a_trace_names_only_what_changed() {
    let bits = |n: u128| format!("{n:0128b}");
    let mut reader = Reader::default();
    let mut put = |to: &str, was: u128, is: u128, size: u32| {
        reader.take(to, "1");
        reader.take("shipm_was", &bits(was));
        reader.take("shipm_is", &bits(is));
        reader.take("shipm_put_size", &format!("{size:064b}"));
    };
    put("shipm_writes_by_get_len", 0, 0, 4);
    put("shipm_writes_to_1_get_len", 7, 9, 4);
    put("shipm_writes_by_tick", 0, 0, 4);
    put("shipm_writes_to_2_get_len", 7, 9, 4);
    put("shipm_writes_to_3_get_len", 5, 5 | 1 << 32, 4);
    reader.take("shipm_writes_to_global_level", "1");
    reader.take("shipm_was", "0011");
    reader.take("shipm_is", "0100");
    let wrote = reader.finish();
    assert_eq!(wrote, ["get_len to argument 1", "tick to argument 2 of get_len", "tick to level"]);
    assert!(needed(&wrote).contains("(get_len to argument 1, tick to argument 2 of get_len, tick to level)"));
    let many: Vec<String> = (0..5).map(|n| format!("f to g{n}")).collect();
    assert!(needed(&many).contains("f to g2 and 2 more"));
}

#[test]
fn a_check_of_the_model_itself_has_its_own_words() {
    assert_eq!(refused("shipm.return"), None);
    assert_eq!(refused("shipm.bound.calls"), None);
    let says = |id: &str| refused(id).unwrap();
    assert!(says("shipm.handed.fill.1").starts_with("argument 1 of fill leads to another place"));
    assert!(
        says("shipm.past.fill.2").contains(&format!("argument 2 of fill leads to more than the {MOST_BYTES} bytes"))
    );
    assert!(says("shipm.past.table").starts_with("table has more than"));
}

/// What CBMC says about the last try's stand-in for `refresh()`, called once
/// by each side, when `table` has `size` bytes: the checks that fail.
#[cfg(target_os = "linux")]
fn fails_with_a_table_of(size: usize) -> Vec<String> {
    let unit = "void refresh(void);\n";
    let (types, declared) = (Typedefs::from_unit(unit).unwrap(), prototypes(unit).unwrap());
    let outside = vec!["refresh".to_string()];
    let all = StandIns::new(&outside, &declared, &Bounds::default(), &types, [&Default::default(); 2]).unwrap();
    let decl = format!("char table[{size}];");
    let table = Global { name: "table".into(), decl: decl.clone(), defined_in_old: true, defined_in_new: true };
    let written = parameters(&outside, [(&declared, &types); 2]);
    let model = all.writing(Writes::new([&table].into_iter(), false), &written).model();
    let last = size - 1;
    let text = format!(
        "int shipm_side;\nchar table__shipm_old[{size}];\n{decl}\n{model}\nvoid check(void)\n{{\n  \
         shipm_side = 0;\n  refresh();\n  shipm_side = 1;\n  refresh();\n  \
         __CPROVER_assert(table__shipm_old[{last}] == table[{last}], \"both alike\");\n  \
         __CPROVER_assert(table[{last}] == 0, \"unwritten\");\n}}\n"
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.c"), text).unwrap();
    let out = std::process::Command::new("cbmc")
        .args(["t.c", "--function", "check", "--verbosity", "4"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(10), "{said}{}", String::from_utf8_lossy(&out.stderr));
    let failed = said.lines().filter(|l| l.ends_with(": FAILURE"));
    let names = ["both alike", "unwritten", "shipm.past.table"];
    let mut all: Vec<String> =
        failed.map(|l| names.iter().find(|n| l.contains(*n)).unwrap_or(&l).to_string()).collect();
    all.dedup();
    all
}

/// Up to the limit every byte may change, alike in both; past it the model
/// says that it does not know. The whole check of such a table is in
/// `tests/attacks_last_try.rs`.
#[cfg(target_os = "linux")]
#[test]
fn a_table_is_written_to_its_last_byte_or_the_model_says_so() {
    assert_eq!(fails_with_a_table_of(MOST_BYTES), ["unwritten"]);
    assert_eq!(fails_with_a_table_of(MOST_BYTES + 1), ["shipm.past.table"]);
}
