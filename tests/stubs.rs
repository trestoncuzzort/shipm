use std::collections::BTreeSet;

use shipm::ctypes::Typedefs;
use shipm::harness::Bounds;
use shipm::model::Unsupported;
use shipm::stubs::{generate, outside_functions};

fn stubs(outside: &[&str], unit: &str) -> Result<String, Unsupported> {
    let outside: Vec<String> = outside.iter().map(|s| s.to_string()).collect();
    generate(&outside, unit, &Bounds::default(), &Typedefs::default())
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn stub_shares_return_array() {
    let out = stubs(&["ext"], "int ext(int a, const char *s);\nint f(int a) { return ext(a, \"x\"); }\n").unwrap();
    assert!(out.contains("int ext(int shipm_a0, const char *shipm_a1)\n{"), "{out}");
    assert!(out.contains("  return shipm_ret_ext[shipm_calls_ext[shipm_side]++];\n"), "{out}");
    assert!(out.contains("SHIPM_INPUT_BUF(int, shipm_rets_ext, 8);"), "{out}");
    assert!(out.contains("memcpy(shipm_ret_ext, shipm_rets_ext, sizeof shipm_ret_ext);"), "{out}");
    assert!(out.contains("SHIPM_BOUND(shipm_calls_ext[shipm_side] < 8, \"shipm.bound.calls\");"), "{out}");
    assert!(out.contains("SHIPM_STUB_USED();"), "{out}");
    // Only the integer argument is compared; a pointer differs between copies by construction.
    assert!(out.contains("shipm_args_ext_0[shipm_calls_ext[1]] == shipm_a0"), "{out}");
    assert!(!out.contains("shipm_args_ext_1"), "{out}");
}

#[test]
fn calls_are_compared_in_order() {
    let out = stubs(&["a", "b"], "void a(int x);\nvoid b(int y);\n").unwrap();
    assert!(out.contains("int shipm_order_fn[16];"), "two stand-ins, eight calls each: {out}");
    assert!(out.contains("shipm_order_fn[shipm_order[0]] = 1;"), "b is stand-in 1: {out}");
    assert!(out.contains("shipm_order[1] >= shipm_order[0] || shipm_order_fn[shipm_order[1]] != 1"), "{out}");
    assert!(out.contains("return !shipm_calls_differ && shipm_order[0] == shipm_order[1];"), "{out}");
}

#[test]
fn void_stub_returns_nothing() {
    let out = stubs(&["log_it"], "void log_it(int level);\n").unwrap();
    assert!(out.contains("void log_it(int shipm_a0)\n{"), "{out}");
    assert!(out.contains("  shipm_calls_log_it[shipm_side]++;\n}"), "{out}");
    assert!(!out.contains("shipm_ret_log_it"), "{out}");
    assert!(!out.contains("shipm_rets_log_it"), "{out}");
}

#[test]
fn float_argument_compared_bitwise() {
    let out = stubs(&["scale"], "double scale(double x);\n").unwrap();
    assert!(out.contains("SHIPM_EQ_FP(shipm_args_scale_0[shipm_calls_scale[1]], shipm_a0)"), "{out}");
    assert!(out.contains("double shipm_ret_scale[8];"), "{out}");
}

#[test]
fn qualifiers_stay_on_parameters_but_not_on_logs() {
    let types = Typedefs::from_unit("typedef unsigned char u8;\n").unwrap();
    let out = generate(&["put".to_string()], "u8 put(const u8 c);\n", &Bounds::default(), &types).unwrap();
    assert!(out.contains("u8 put(const u8 shipm_a0)"), "{out}");
    assert!(out.contains("u8 shipm_args_put_0[8];"), "{out}");
    assert!(out.contains("u8 shipm_ret_put[8];"), "{out}");
}

#[test]
fn variadic_and_function_pointer_parameters() {
    // `restrict` on a parameter does not change the function's type.
    let out = stubs(&["printf"], "int printf(const char *restrict fmt, ...);\n").unwrap();
    assert!(out.contains("int printf(const char *shipm_a0, ...)\n{"), "{out}");
    let out = stubs(&["each"], "void each(void (*cb)(int), int n);\n").unwrap();
    assert!(out.contains("void each(void (*shipm_a0)(int), int shipm_a1)\n{"), "{out}");
    assert!(out.contains("shipm_args_each_1[shipm_calls_each[1]] == shipm_a1"), "{out}");
}

#[test]
fn pointer_returning_outside_function_unsupported() {
    assert_eq!(
        stubs(&["getenv"], "char *getenv(const char *name);\n"),
        Err(Unsupported("outside function getenv returns char *".into()))
    );
}

#[test]
fn missing_prototype_unsupported() {
    assert_eq!(
        stubs(&["ext"], "int f(int a) { return ext(a); }\n"),
        Err(Unsupported("outside function ext has no prototype".into()))
    );
}

#[test]
fn no_stand_ins_still_defines_hooks() {
    let out = stubs(&[], "int f(int a);\n").unwrap();
    assert!(out.contains("void shipm_stubs_begin(void)\n{\n}\n"), "{out}");
    assert!(out.contains("int shipm_calls_equal(void)\n{\n  return 1;\n}\n"), "{out}");
}

#[test]
fn outside_functions_keep_library_models_and_drop_unused() {
    let undefined = set(&[
        "ext",
        "memcpy",
        "strlen",
        "__CPROVER_assert",
        "shipm_stubs_begin",
        "rand",
        "__builtin_expect",
        "log_it",
    ]);
    let used = set(&["ext", "memcpy", "strlen", "a", "x", "log_it", "__builtin_expect"]);
    assert_eq!(outside_functions(&undefined, &used), vec!["ext".to_string(), "log_it".to_string()]);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use shipm::cbmc::{self, Status};
    use shipm::cfuncs::functions;
    use shipm::ctypes::Typedefs;
    use shipm::harness::{self, Bounds, RUNTIME_H};
    use shipm::rename::Unit;
    use shipm::stubs::{generate, outside_functions};
    use shipm::tools::Toolchain;

    /// Lays out one check of `f`: the new unit with its harness and
    /// stand-ins, and the old unit (already renamed).
    fn lay_out(dir: &std::path::Path, new_body: &str, old_body: &str) -> Vec<PathBuf> {
        let tc = Toolchain::detect().unwrap();
        let new_unit = format!("int ext(int a);\nint f(int a) {{ {new_body} }}\n");
        let old_unit = format!("int ext(int a);\nint f__shipm_old(int a) {{ {old_body} }}\n");
        let f = functions(&new_unit).unwrap().remove(0);
        let harness = harness::generate(&f, &[], &Bounds::default(), &Typedefs::default()).unwrap();
        fs::write(dir.join("harness_runtime.h"), RUNTIME_H).unwrap();
        fs::write(dir.join("new.c"), format!("{new_unit}{harness}")).unwrap();
        fs::write(dir.join("old.c"), &old_unit).unwrap();
        let files = vec![PathBuf::from("new.c"), PathBuf::from("old.c")];

        let undefined = cbmc::undefined_functions(&tc, dir, &files, Duration::from_secs(300)).unwrap().unwrap();
        let mut used = Unit::parse(new_unit.clone()).unwrap().names_used("f");
        used.extend(Unit::parse(old_unit).unwrap().names_used("f__shipm_old"));
        let outside = outside_functions(&undefined, &used);
        assert_eq!(outside, vec!["ext".to_string()]);
        let stubs = generate(&outside, &new_unit, &Bounds::default(), &Typedefs::default()).unwrap();
        fs::write(dir.join("new.c"), format!("{new_unit}{harness}{stubs}")).unwrap();
        files
    }

    #[test]
    fn the_first_link_stops_at_its_time_limit() {
        // The link that lists the outside functions counts against the
        // function's time cap: past it, it stops and says so.
        let dir = tempfile::tempdir().unwrap();
        let files = lay_out(dir.path(), "return ext(a);", "return ext(a);");
        let tc = Toolchain::detect().unwrap();
        assert_eq!(cbmc::undefined_functions(&tc, dir.path(), &files, Duration::from_millis(1)).unwrap(), None);
    }

    fn statuses(new_body: &str, old_body: &str) -> Vec<(String, Status)> {
        let dir = tempfile::tempdir().unwrap();
        let files = lay_out(dir.path(), new_body, old_body);
        let tc = Toolchain::detect().unwrap();
        let result = cbmc::run(&tc, dir.path(), &files, &Bounds::default(), Duration::from_secs(300)).unwrap();
        assert!(!result.timed_out);
        let mut out: Vec<(String, Status)> = result
            .properties
            .into_iter()
            .filter(|p| p.description.starts_with("shipm."))
            .map(|p| (p.description, p.status))
            .collect();
        out.sort();
        out
    }

    fn all(pairs: &[(&str, Status)]) -> Vec<(String, Status)> {
        pairs.iter().map(|(d, s)| (d.to_string(), *s)).collect()
    }

    const SAME: &str = "return ext(a & 255) & 255;";

    #[test]
    fn identical_outside_calls_get_the_same_answers() {
        assert_eq!(
            statuses(SAME, SAME),
            all(&[
                ("shipm.bound.calls", Status::Success),
                ("shipm.calls", Status::Success),
                ("shipm.return", Status::Success),
            ])
        );
    }

    #[test]
    fn a_changed_use_of_the_answer_changes_the_return() {
        assert_eq!(
            statuses("return (ext(a & 255) + 1) & 255;", SAME),
            all(&[
                ("shipm.bound.calls", Status::Success),
                ("shipm.calls", Status::Success),
                ("shipm.return", Status::Failure),
            ])
        );
    }

    #[test]
    fn a_changed_argument_changes_the_calls() {
        assert_eq!(
            statuses("return ext((a & 255) + 1) & 255;", SAME),
            all(&[
                ("shipm.bound.calls", Status::Success),
                ("shipm.calls", Status::Failure),
                ("shipm.return", Status::Success),
            ])
        );
    }

    #[test]
    fn an_extra_call_changes_the_calls() {
        let twice = "ext(0); return ext(a & 255) & 255;";
        assert_eq!(statuses(twice, SAME)[1], ("shipm.calls".to_string(), Status::Failure));
    }

    #[test]
    fn a_timeout_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let files = lay_out(dir.path(), SAME, SAME);
        let tc = Toolchain::detect().unwrap();
        let result = cbmc::run(&tc, dir.path(), &files, &Bounds::default(), Duration::from_millis(1)).unwrap();
        assert!(result.timed_out);
        assert!(result.properties.is_empty());
    }
}
