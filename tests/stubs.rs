use std::collections::BTreeSet;

use shipm::cfuncs::prototypes;
use shipm::ctypes::Typedefs;
use shipm::endings::ENDINGS;
use shipm::handed::Buffer;
use shipm::harness::{Bounds, Global};
use shipm::model::Unsupported;
use shipm::names::Tag;
use shipm::receipt::{MEMORY, TEXT};
use shipm::replay::Side;
use shipm::stubs::{outside_functions, with_own_names, StandIns};
use shipm::variadic::With;

fn stand_ins(outside: &[&str], unit: &str) -> Result<StandIns, Unsupported> {
    let outside: Vec<String> = outside.iter().map(|s| s.to_string()).collect();
    let types = Typedefs::from_unit(unit).unwrap();
    StandIns::new(&outside, &prototypes(unit).unwrap(), &Bounds::default(), &types, [&BTreeSet::new(); 2])
}

/// The model checker's text.
fn stubs(outside: &[&str], unit: &str) -> Result<String, Unsupported> {
    stand_ins(outside, unit).map(|s| s.model())
}

/// The text of a replay program.
fn replay(outside: &[&str], unit: &str) -> String {
    stand_ins(outside, unit).unwrap().replay()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

#[test]
fn stub_shares_return_array() {
    let out = stubs(&["ext"], "int ext(int a, const char *s);\nint f(int a) { return ext(a, \"x\"); }\n").unwrap();
    assert!(out.contains("int ext(int shipm_a0, const char *shipm_a1)\n{"), "{out}");
    assert!(out.contains("  return shipm_ret_ext[shipm_calls_ext[shipm_side]++];\n"), "{out}");
    assert!(out.contains("  int shipm_rets_ext[8];\n"), "{out}");
    assert!(out.contains("memcpy(shipm_ret_ext, shipm_rets_ext, sizeof shipm_ret_ext);"), "{out}");
    assert!(out.contains("__CPROVER_assert(shipm_calls_ext[shipm_side] < 8, \"shipm.bound.calls\");"), "{out}");
    assert!(out.contains("__CPROVER_assume(shipm_calls_ext[shipm_side] < 8);"), "{out}");
    // The integer is compared by value, the text by what it says and how much of it can be read.
    assert!(out.contains("shipm_args_ext_0[shipm_calls_ext[1]] == shipm_a0"), "{out}");
    let same_text = "shipm_args_ext_1[shipm_calls_ext[1]] == shipm_t1 && \
                     shipm_args_ext_1_size[shipm_calls_ext[1]] == shipm_s1";
    assert!(out.contains(same_text), "{out}");
}

/// The report reads a call's arguments by these.
#[test]
fn text_is_told_apart_however_its_type_is_written() {
    let unit = "typedef char gchar;\ntypedef unsigned int u32;\n\
                u32 say(const gchar *a, u32 level, char const *b, const char c[], void *to);\n";
    let types = Typedefs::from_unit(unit).unwrap();
    let read = &stand_ins(&["say"], unit).unwrap().number_types(&types)["say"];
    assert_eq!(read.answer, "unsigned int");
    assert_eq!(read.arguments, [TEXT, "unsigned int", TEXT, TEXT, MEMORY]);
}

#[test]
fn a_program_without_text_arguments_has_no_text_reader() {
    let out = stubs(&["put"], "int put(int a, char *to, const void *from);\n").unwrap();
    assert!(!out.contains("shipm_read_text") && !out.contains("shipm_args_put_1"), "{out}");
}

#[test]
fn text_is_read_up_to_the_length_after_it() {
    let most = |proto: &str| {
        let out = replay(&["put"], &format!("{proto}\n"));
        let line = out.lines().find(|l| l.contains("shipm_report_text_arg")).unwrap_or_else(|| panic!("{out}"));
        line.split_once("shipm_a0, ").unwrap().1.trim_end_matches(");").to_string()
    };
    assert_eq!(most("void put(const char *s);"), "128");
    assert_eq!(most("void put(const char *s, int level);"), "128");
    assert_eq!(most("void put(const char *s, unsigned long);"), "128", "no name says what it is");
    assert_eq!(
        most("typedef unsigned long size_t;\nvoid put(const char *, size_t);"),
        "shipm_a1 > 128 ? 128 : (int)shipm_a1"
    );
    // A negative length asks for the whole text where a library allows one.
    assert_eq!(most("void put(const char *__s, int __len);"), "shipm_a1 < 0 || shipm_a1 > 128 ? 128 : (int)shipm_a1");
}

#[test]
fn a_buffer_a_library_function_writes_is_kept_track_of() {
    let unit = "int snprintf(char *to, unsigned long size, const char *format, ...);\nint fill(char *to, const char *format);\n";
    let out = stubs(&["snprintf"], unit).unwrap();
    assert!(out.contains("  shipm_note_written((const char *)shipm_a0, (unsigned long)shipm_a1);\n"), "{out}");
    assert!(out.contains("const char *shipm_written[2][8];"), "{out}");
    let out = stubs(&["fill"], unit).unwrap();
    assert!(!out.contains("shipm_note_written"), "it may write nothing: {out}");
}

#[test]
fn a_declaration_that_changes_what_is_compared_is_named() {
    let differs = |old: &str, new: &str| {
        let types = Typedefs::default();
        let (old, new) = (prototypes(old).unwrap(), prototypes(new).unwrap());
        shipm::stubs::declared_differently(&["put".to_string()], (&old, &types), (&new, &types))
    };
    let put = Some("put".to_string());
    assert_eq!(differs("void put(const char *s, int level);", "void put(const char *s, int len);"), put);
    assert_eq!(differs("void put(const char *s, int level);", "void put(char *s, int level);"), put);
    assert_eq!(differs("void put(const char *s, int n);", "void put(const char *text, int length);"), None);
    assert_eq!(differs("", "void put(const char *s);"), None, "only the new version calls it");
}

#[test]
fn a_replay_stand_in_reports_its_call() {
    let unit = "int ext(int a, const char *s, const double d);\nvoid log_it(void);\n";
    let out = replay(&["ext", "log_it"], unit);
    let want = "int ext(int shipm_a0, const char *shipm_a1, const double shipm_a2)\n{\n  \
                if (shipm_calls_ext >= 8)\n    shipm_report_bound(\"shipm.bound.calls\");\n  \
                shipm_report_call(\"ext\");\n  \
                shipm_report_arg((const void *)&shipm_a0, sizeof shipm_a0);\n  \
                shipm_report_text_arg((const char *)shipm_a1, 128);\n  \
                shipm_report_float_arg((const void *)&shipm_a2, sizeof shipm_a2);\n  \
                shipm_report_call_end();\n  return shipm_ret_ext[shipm_calls_ext++];\n}\n";
    assert!(out.contains(want), "{out}");
    assert!(out.contains("  shipm_read_input(\"shipm_rets_ext\", shipm_ret_ext, sizeof shipm_ret_ext);\n"), "{out}");
    assert!(out.contains("  shipm_calls_log_it++;\n}"), "{out}");
    assert!(!out.contains("shipm_rets_log_it") && !out.contains("shipm_side"), "{out}");
}

#[test]
fn a_function_that_does_not_return_ends_the_run() {
    let unit = "void die(const char *why);\n";
    let no_return = set(&["die"]);
    let declared = prototypes(unit).unwrap();
    let made =
        StandIns::new(&["die".to_string()], &declared, &Bounds::default(), &Typedefs::default(), [&no_return; 2])
            .unwrap();
    assert!(made.model().contains("  __CPROVER_assume(0);\n}"), "{}", made.model());
    assert!(!made.model().contains("shipm_side == 0) {\n  __CPROVER_assert"), "either version: {}", made.model());
    assert!(
        made.replay().contains(
            "{\n  shipm_report_text_of(\"during.die.1\", (const char *)shipm_a0, 128);\n  \
             shipm_report_no_return(\"die\");\n}"
        ),
        "{}",
        made.replay()
    );
}

#[test]
fn a_function_only_one_version_declares_noreturn_ends_only_that_version() {
    let (nobody, new) = (set(&[]), set(&["ask"]));
    let declared = prototypes("int ask(int code);\n").unwrap();
    let made = |no_return| {
        StandIns::new(&["ask".to_string()], &declared, &Bounds::default(), &Typedefs::default(), no_return).unwrap()
    };
    let model = made([&nobody, &new]).model();
    let ends = model.find("  if (shipm_side == 1) {\n  __CPROVER_assert(").expect(&model);
    assert!(ends < model.find("  return shipm_ret_ask[").expect(&model), "the other version gets an answer: {model}");
    assert!(made([&nobody; 2]).replay().contains("  return shipm_ret_ask["));
    assert!(made([&new; 2]).replay().contains("  shipm_report_no_return(\"ask\");"));
}

#[test]
fn an_ending_stands_in_for_the_real_one() {
    let endings = ENDINGS.iter().collect::<Vec<_>>();
    let made = StandIns::none().with_endings(endings);
    let (model, replay) = (made.model(), made.replay());
    assert!(model.contains("void shipm_exit(int shipm_status)\n{\n  __CPROVER_assert("), "{model}");
    assert!(model.contains("void shipm_builtin_unreachable(void)\n{\n  __CPROVER_assert("), "{model}");
    assert!(replay.contains("{\n  shipm_report_exit(\"exit\", shipm_status);\n}"), "{replay}");
    assert!(replay.contains("{\n  shipm_report_no_return(\"__builtin_trap\");\n}"), "{replay}");
    assert!(!replay.contains("unreachable"), "the sanitizer reports the real one: {replay}");
}

#[test]
fn the_assert_stand_in_is_there_when_asked_for() {
    let named = |text: String| text.contains("void shipm_assert_fail(const char *shipm_assertion,");
    assert!(!named(StandIns::none().model()) && !named(StandIns::none().replay()));
    let with = StandIns::none().with_assert(true);
    assert!(named(with.model()) && named(with.replay()));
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
    assert!(out.contains("memcmp(&shipm_args_scale_0[shipm_calls_scale[1]], &shipm_a0, "), "{out}");
    assert!(out.contains("shipm_a0 != shipm_a0"), "any NaN equals any NaN: {out}");
    assert!(out.contains("double shipm_ret_scale[8];"), "{out}");
}

#[test]
fn qualifiers_stay_on_parameters_but_not_on_logs() {
    let out = stubs(&["put"], "typedef unsigned char u8;\nu8 put(const u8 c);\n").unwrap();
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

/// The check links first without stand-ins, to see which are missing, and
/// links again only for another text.
#[test]
fn where_nothing_is_missing_the_first_text_is_the_last() {
    let endings: Vec<_> = ENDINGS.iter().take(2).collect();
    let complete =
        |stand_ins: StandIns| stand_ins.with_assert(true).with_endings(endings.clone()).without_text().model();
    assert_eq!(complete(StandIns::none()), complete(stand_ins(&[], "int x;\n").unwrap()));
}

fn global(decl: &str, name: &str) -> Global {
    Global { name: name.into(), decl: decl.into(), defined_in_old: true, defined_in_new: true }
}

/// Outside code can read a global variable while it runs.
#[test]
fn a_call_shows_the_global_variables() {
    let globals = [global("int unlocked;", "unlocked"), global("double rates[4];", "rates")];
    let made = stand_ins(&["flash"], "void flash(int page);\n").unwrap().showing(&globals, true, &Typedefs::default());
    let model = made.model();
    assert!(model.contains("  shipm_look();\n  shipm_order[shipm_side]++;\n"), "{model}");
    assert!(model.contains("shipm_shown_unlocked = unlocked__shipm_old;"), "{model}");
    assert!(model.contains("shipm_shown_unlocked == unlocked "), "{model}");
    assert!(model.contains("memcmp(&shipm_shown_rates, &rates, sizeof rates) == 0"), "{model}");
    assert!(model.contains("shipm_shown_errno == *__errno_location()"), "{model}");
    // Any one call, so all of them.
    assert!(model.contains("  int shipm_any_call;\n  shipm_watched = shipm_any_call;\n"), "{model}");
    let old = made.clone().in_program_of(Side::Old).replay();
    assert!(old.contains("shipm_report_value(\"during.flash.unlocked\", (void *)&unlocked__shipm_old, "), "{old}");
    assert!(made.replay().contains("(\"during.flash.unlocked\", (void *)&unlocked, "));
    // Without a call there is none to watch.
    assert!(!StandIns::none().showing(&globals, true, &Typedefs::default()).model().contains("shipm_watched"));
    // What is asked about reach needs none of it.
    assert!(!made.asking("shipm_ended").model().contains("shipm_look"));
}

/// The old version's end runs the new version, whose end is compared.
#[test]
fn ends_are_compared_by_function_and_status() {
    let ending = |name: &str| ENDINGS.iter().find(|e| e.name == name).unwrap();
    let endings = vec![ending("exit"), ending("_exit"), ending("abort")];
    let globals = [global("int unlocked;", "unlocked")];
    let made = StandIns::none().with_endings(endings).showing(&globals, false, &Typedefs::default()).comparing_ends();
    let model = made.model();
    let body = |head: &str| {
        let from = model.find(&format!("void {head}\n{{")).unwrap_or_else(|| panic!("no {head} in {model}"));
        model[from..].split("\n}\n").next().unwrap().to_string()
    };
    let exit = body("shipm_exit(int shipm_status)");
    assert!(exit.contains("shipm_look();") && exit.contains("shipm_run_new();"), "{exit}");
    assert!(exit.contains("shipm_was_0 == shipm_status && shipm_calls_equal(), \"shipm.end\""), "{exit}");
    assert!(!body("shipm__exit(int shipm_status)").contains("shipm_look"), "nothing runs after _exit");
    assert!(!body("shipm_abort(void)").contains("shipm_was"), "{model}");
}

#[test]
fn a_call_that_does_not_return_ends_with_its_integers() {
    let no_return = set(&["quit"]);
    let declared = prototypes("void quit(int status, const char *why);\n").unwrap();
    let (bounds, types) = (Bounds::default(), Typedefs::default());
    let made = StandIns::new(&["quit".to_string()], &declared, &bounds, &types, [&no_return; 2]).unwrap();
    assert!(made.replay().contains("  shipm_report_number((long long)shipm_a0);\n  shipm_report_no_return(\"quit\");"));
    assert!(made.comparing_ends().model().contains("shipm_was_0 == shipm_a0"));
}

#[test]
fn a_call_that_does_not_return_ends_with_its_fractions() {
    let no_return = set(&["quit"]);
    let declared = prototypes("void quit(double load);\n").unwrap();
    let (bounds, types) = (Bounds::default(), Typedefs::default());
    let made = StandIns::new(&["quit".to_string()], &declared, &bounds, &types, [&no_return; 2]).unwrap();
    assert!(made.replay().contains("  shipm_report_float(\"during.quit.1d\", (const void *)&shipm_a0, "));
    let model = made.comparing_ends().model();
    assert!(model.contains("memcmp(&shipm_was_0, &shipm_a0, sizeof shipm_was_0) == 0"), "{model}");
}

/// What a call is handed through a pointer has a check of its own, by name.
#[test]
fn a_pointer_argument_has_a_check_that_names_it() {
    let unit = "struct s { int a; };\nvoid put(int n, const struct s *from, struct s by_value, const char *text);\n";
    let types = Typedefs::from_unit(unit).unwrap();
    let declared = prototypes(unit).unwrap();
    let none = set(&[]);
    let made = StandIns::new(&["put".to_string()], &declared, &Bounds::default(), &types, [&none; 2]).unwrap();
    let model = made.model();
    for j in 2..=4 {
        assert!(model.contains(&format!("\"shipm.argument.argument {j} of put\");")), "{model}");
    }
    assert!(!model.contains("argument 1 of put"), "a number is compared with the call: {model}");
    let plain = made.without_text();
    assert!(!plain.are_handed_more() && !plain.model().contains("shipm_see"), "{}", plain.model());
}

/// What outside code sees behind a parameter while it runs.
#[test]
fn a_call_shows_the_buffers_behind_the_parameters() {
    let buffer = |parameter: usize, label: &str, cursor| Buffer { parameter, label: label.into(), cursor };
    let made = stand_ins(&["run"], "void run(void);\n").unwrap();
    assert!(!made.need_buffers() && !made.model().contains("shipm_look"));
    let made = made.showing_buffers(vec![buffer(0, "busy", false), buffer(2, "at", true)]);
    assert!(made.need_buffers());
    let model = made.model();
    assert!(model.contains("  shipm_look();\n"), "{model}");
    assert!(model.contains("shipm_shown_byte_0 == ") && model.contains("shipm_shown_at_1 == "), "{model}");
    assert!(!model.contains("shipm_shown_at_0"), "it is no cursor: {model}");
    let replay = made.replay();
    for line in [
        "buffer(\"during.run.behind$busy\", 0)",
        "buffer(\"during.run.behind$at\", 1)",
        "place(\"during.run.at$at\", 1)",
    ] {
        assert!(replay.contains(&format!("  shipm_report_{line};\n")), "{line}: {replay}");
    }
    // What is asked about reach needs none of it.
    assert!(!made.asking("shipm_ended").model().contains("shipm_places"));
}

/// The program that reports a run calls `write` for itself.
#[test]
fn an_outside_function_has_a_name_of_its_own_in_a_replay() {
    let unit =
        "long write(int fd, const void *p, unsigned long n);\nint f(int fd) { return write(fd, \"write\", 5); }\n";
    let tag = Tag::of(&[unit]);
    let text = with_own_names(unit.to_string(), &["write"], &tag).unwrap();
    let want = "long shipm_outside_write(int fd, const void *p, unsigned long n);\n\
                int f(int fd) { return shipm_outside_write(fd, \"write\", 5); }\n";
    assert_eq!(tag.remove(&text), want);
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

    use shipm::audit;
    use shipm::cbmc::{self, Status};
    use shipm::cfuncs::functions;
    use shipm::ctypes::Typedefs;
    use shipm::harness::{Bounds, Plan};
    use shipm::model::CFunction;
    use shipm::names::Tag;
    use shipm::rename::Unit;
    use shipm::stubs::outside_functions;
    use shipm::tools::Toolchain;

    const CAP: Duration = Duration::from_secs(300);

    /// Lays out one check of `f` and links it: the new unit with its harness
    /// and stand-ins, and the old unit (both renamed already).
    fn lay_out(dir: &std::path::Path, new_body: &str, old_body: &str) -> (Vec<PathBuf>, Tag) {
        let tc = Toolchain::detect().unwrap();
        let new_unit = format!("int ext(int a);\nint f__shipm_new(int a) {{ {new_body} }}\n");
        let old_unit = format!("int ext(int a);\nint f__shipm_old(int a) {{ {old_body} }}\n");
        let tag = Tag::of(&[&old_unit, &new_unit]);
        let f = CFunction { name: "f".into(), ..functions(&new_unit).unwrap().remove(0) };
        let harness = Plan::new(&f, &[], &Bounds::default(), &Typedefs::default()).unwrap().model(false);
        fs::write(dir.join("new.i"), tag.apply(&format!("{new_unit}{harness}"))).unwrap();
        fs::write(dir.join("old.i"), tag.apply(&old_unit)).unwrap();
        let files = vec![PathBuf::from("new.i"), PathBuf::from("old.i")];

        let undefined = audit::undefined(&cbmc::link(&tc, dir, &files, &tag, CAP).unwrap().unwrap());
        let mut used = Unit::parse(new_unit.clone()).unwrap().names_used("f__shipm_new");
        used.extend(Unit::parse(old_unit).unwrap().names_used("f__shipm_old"));
        let outside = outside_functions(&undefined, &used);
        assert_eq!(outside, vec!["ext".to_string()]);
        let stubs = super::stubs(&["ext"], &new_unit).unwrap();
        fs::write(dir.join("new.i"), tag.apply(&format!("{new_unit}{harness}{stubs}"))).unwrap();
        assert!(cbmc::link(&tc, dir, &files, &tag, CAP).unwrap().is_some());
        (files, tag)
    }

    #[test]
    fn a_link_stops_at_its_time_limit() {
        // It counts against the function's time cap: past it, it stops and
        // says so.
        let dir = tempfile::tempdir().unwrap();
        let (files, tag) = lay_out(dir.path(), "return ext(a);", "return ext(a);");
        let tc = Toolchain::detect().unwrap();
        assert_eq!(cbmc::link(&tc, dir.path(), &files, &tag, Duration::from_millis(1)).unwrap(), None);
    }

    fn statuses(new_body: &str, old_body: &str) -> Vec<(String, Status)> {
        let dir = tempfile::tempdir().unwrap();
        let (_, tag) = lay_out(dir.path(), new_body, old_body);
        let tc = Toolchain::detect().unwrap();
        let result = cbmc::run(&tc, dir.path(), &tag, &Bounds::default(), CAP).unwrap();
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
        let (_, tag) = lay_out(dir.path(), SAME, SAME);
        let tc = Toolchain::detect().unwrap();
        let result = cbmc::run(&tc, dir.path(), &tag, &Bounds::default(), Duration::from_millis(1)).unwrap();
        assert!(result.timed_out);
        assert!(result.properties.is_empty());
    }
}

/// A stand-in for each set of types, and one count and one list of answers for
/// the function: the k-th call gets the k-th answer whatever it hands over.
#[test]
fn calls_with_more_arguments_share_the_answers_of_their_function() {
    let unit = "int print(const char *format, ...);\n";
    let with = |k: usize, types: &[&'static str]| With {
        function: "print".into(),
        name: format!("shipm_with_{k}_print"),
        types: types.to_vec(),
    };
    let with = [with(0, &["int"]), with(1, &["int", "const char *", "double"]), with(2, &["const char *"])];
    let types = Typedefs::from_unit(unit).unwrap();
    let all = stand_ins(&["print"], unit).unwrap().with_more(&with, &prototypes(unit).unwrap(), &types).unwrap();
    for (text, count) in [(all.model(), "int shipm_calls_print[2];\n"), (all.replay(), "int shipm_calls_print;\n")] {
        assert_eq!(text.matches(count).count(), 1, "{text}");
        assert_eq!(text.matches("int shipm_ret_print[8];\n").count(), 1, "{text}");
        assert_eq!(text.matches("  return shipm_ret_print[shipm_calls_print").count(), 4, "{text}");
        assert!(text.contains("int shipm_with_0_print(const char *shipm_a0, int shipm_a1)\n{"), "{text}");
        assert!(!text.contains("shipm_calls_shipm") && !text.contains("shipm_ret_shipm"), "{text}");
    }
    let model = all.model();
    assert!(model.contains("shipm_args_shipm_with_0_print_1[shipm_calls_print[1]] == shipm_a1"), "{model}");
    // Another set of types is another call, whatever the values are.
    for id in 0..4 {
        assert_eq!(model.matches(&format!("shipm_order_fn[shipm_order[1]] != {id})")).count(), 1, "{model}");
    }
    assert_eq!(all.replay().matches("shipm_report_call(\"print\")").count(), 4, "the report knows one print");
    // Where two calls hand over something else, no type is right for both.
    assert_eq!(all.number_types(&types)["print"].arguments, [TEXT, "", TEXT, "double"]);
}

/// The first tries leave out what stands after `...`, whatever its type; the
/// call itself is still compared and answered as any other.
#[test]
fn what_follows_the_named_arguments_can_be_left_out() {
    let unit = "int printf(const char *format, ...);\n";
    let with = With {
        function: "printf".into(),
        name: "shipm_with_0_printf".into(),
        types: vec!["int", "const char *", "double"],
    };
    let declared = prototypes(unit).unwrap();
    let all = stand_ins(&["printf"], unit).unwrap().with_more(&[with], &declared, &Typedefs::default()).unwrap();
    let arguments = |s: &StandIns| {
        let model = s.model();
        [0, 1, 2, 3].map(|j| model.contains(&format!("shipm_args_shipm_with_0_printf_{j}[")))
    };
    assert_eq!(arguments(&all), [true; 4]);
    assert_eq!(arguments(&all.without_more()), [true, false, false, false]);
    assert_eq!(arguments(&all.without_more().without_text()), [false; 4]);
    assert!(all.without_more().model().contains("return shipm_ret_printf[shipm_calls_printf[shipm_side]++];"));
}
