use std::path::{Path, PathBuf};

use shipm::build::{build_info, repo_relative, BuildInfo, Cflags, CompileDb};
use shipm::flags::Flags;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/compile_commands").join(name)
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// What a build only applies.
fn applied(flags: &[&str]) -> BuildInfo {
    BuildInfo::Flags(Flags { applied: strings(flags), ..Flags::default() })
}

/// `--cflags`, read from this folder.
fn cflags(text: &str) -> Cflags {
    Cflags::read(text, Path::new("."))
}

#[test]
fn command_form_flags() {
    let db = CompileDb::load(&fixture("basic.json"), Path::new("/home/u/proj")).unwrap();
    let flags = db.flags_for("src/a.c").unwrap();
    assert_eq!(
        flags,
        strings(&[
            "-Iinclude",
            "-Isrc/inc",
            "-I/usr/include/glib-2.0",
            "-DHAVE_CONFIG_H",
            "-DNAME=\"x\"",
            "-UNDEBUG",
            "-std=gnu99",
            "-include",
            "build/config.h",
            "-isystem",
            "/opt/sys",
        ])
    );
    // A check reads the code for x86-64, whatever the headers were told.
    let refused = db.build_of("src/a.c").unwrap().refused.unwrap();
    assert!(refused.contains("-m32"), "{refused}");
    assert_eq!(db.flags_for("lib/b.c").unwrap(), Vec::<String>::new());
}

#[test]
fn arguments_form_flags() {
    let db = CompileDb::load(&fixture("arguments_form.json"), Path::new("/home/u/proj")).unwrap();
    assert_eq!(db.flags_for("src/a.c").unwrap(), strings(&["-Iinclude", "-DFOO=1", "-std=c11"]));
}

#[test]
fn relative_include_rewritten() {
    // "-I../src/inc" was relative to the build directory /home/u/proj/build.
    let db = CompileDb::load(&fixture("basic.json"), Path::new("/home/u/proj")).unwrap();
    let flags = db.flags_for("src/a.c").unwrap();
    assert!(flags.contains(&"-Isrc/inc".to_string()), "{flags:?}");
    assert!(!flags.iter().any(|f| f.contains("..")), "{flags:?}");
}

#[test]
fn unknown_file_is_none() {
    let db = CompileDb::load(&fixture("basic.json"), Path::new("/home/u/proj")).unwrap();
    assert_eq!(db.flags_for("src/nothere.c"), None);
}

#[test]
fn cflags_override_used_when_no_db() {
    assert_eq!(build_info(None, Some(&cflags("-DX=1 -Iinc")), "a.c"), applied(&["-DX=1", "-Iinc"]));
    assert_eq!(build_info(None, None, "a.c"), BuildInfo::Missing);

    let db = CompileDb::load(&fixture("basic.json"), Path::new("/home/u/proj")).unwrap();
    assert_eq!(build_info(Some(&db), None, "src/nothere.c"), BuildInfo::Missing);
    assert_eq!(
        build_info(Some(&db), Some(&cflags("-DEXTRA")), "lib/b.c"),
        BuildInfo::Flags(Flags { applied: strings(&["-DEXTRA"]), compiler: Some("cc".into()), ..Flags::default() }),
        "--cflags are added after the database's flags"
    );
}

#[test]
fn joined_and_separate_forms_of_every_path_flag() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("compile_commands.json");
    std::fs::write(
        &db_path,
        r#"[{"directory": "/r", "file": "a.c", "arguments": ["cc",
            "-isystem/r/sys", "-iquote", "q", "-idirafter/late", "-imacros", "m.h",
            "-c", "a.c"]}]"#,
    )
    .unwrap();
    let db = CompileDb::load(&db_path, Path::new("/r")).unwrap();
    assert_eq!(
        db.flags_for("a.c").unwrap(),
        strings(&["-isystem", "sys", "-iquote", "q", "-idirafter", "/late", "-imacros", "m.h"])
    );
}

#[test]
fn flags_into_the_repository_become_repository_relative() {
    // --cflags may name the user's checkout by absolute path; the check reads
    // each revision's own files in its worktree instead.
    let flags = strings(&[
        "-I/r/include",
        "-isystem",
        "/r/sys",
        "-iquote/r/q",
        "-I/opt/lib",
        "-I/r",
        "-include",
        "/r/build/config.h",
        "-Isrc",
        "-DX=/r/y",
    ]);
    assert_eq!(
        repo_relative(&flags, Path::new("/r")),
        strings(&[
            "-Iinclude",
            "-isystem",
            "sys",
            "-iquote",
            "q",
            "-I/opt/lib",
            "-I.",
            "-include",
            "build/config.h",
            "-Isrc",
            "-DX=/r/y"
        ])
    );
}

#[test]
fn response_files_are_read_where_the_build_wrote_them() {
    // CMake and others put long flag lists in an @file, which gcc reads
    // (nested ones too); so does shipm, or their header folders are lost.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("flags.rsp"), "-Iinc -DX=1 '-DY=a b' @more.rsp\n").unwrap();
    std::fs::write(dir.path().join("more.rsp"), "-std=c11\n").unwrap();
    let db_path = dir.path().join("compile_commands.json");
    let entry = serde_json::json!([{
        "directory": dir.path().display().to_string(),
        "file": "a.c",
        "command": "cc @flags.rsp -c a.c",
    }]);
    std::fs::write(&db_path, entry.to_string()).unwrap();
    let db = CompileDb::load(&db_path, dir.path()).unwrap();
    assert_eq!(db.flags_for("a.c").unwrap(), strings(&["-Iinc", "-DX=1", "-DY=a b", "-std=c11"]));
}

#[test]
fn cflags_read_response_files() {
    let dir = tempfile::tempdir().unwrap();
    let rsp = dir.path().join("cflags.rsp");
    std::fs::write(&rsp, "-DFROM_FILE -Iinc\n").unwrap();
    let read = cflags(&format!("-DZ '@{}'", rsp.display()));
    assert_eq!(build_info(None, Some(&read), "a.c"), applied(&["-DZ", "-DFROM_FILE", "-Iinc"]));
}

#[test]
fn a_plugin_and_a_file_of_flags_that_is_not_there_are_refused() {
    // A gcc plugin is a program inside the compiler, and can change any code.
    let refused = |text: &str| match build_info(None, Some(&cflags(text)), "a.c") {
        BuildInfo::Flags(flags) => flags.refused.unwrap(),
        BuildInfo::Missing => panic!("no flags"),
    };
    let plugin = refused("-DZ -fplugin=/opt/p.so -fplugin-arg-p-key=v");
    assert!(plugin.contains("-fplugin=...") && !plugin.contains("/opt"), "{plugin}");
    assert!(refused("-DZ @no-such-file").contains("@no-such-file"));
}

#[test]
fn missing_database_file_is_an_error_naming_it() {
    let err = CompileDb::load(Path::new("/no/such/compile_commands.json"), Path::new("/x")).unwrap_err();
    assert!(format!("{err:#}").contains("compile_commands.json"));
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::BTreeSet;
    use std::fs;

    use std::path::Path;
    use std::time::Duration;

    use anyhow::Result;
    use shipm::build::{folders_of, preprocess, preprocess_with, sandbox_reads, Checkout, Values};
    use shipm::checkouts::Checkouts;
    use shipm::git::CheckoutFiles;
    use shipm::tools::Toolchain;

    /// Preprocesses inside the sandbox, as a check does, reading generated
    /// headers from `checkout` (where git tracks nothing).
    fn pp(worktree: &Path, file: &str, flags: &[String], checkout: Option<&Path>) -> anyhow::Result<String> {
        let tc = Toolchain::detect().unwrap();
        let files = CheckoutFiles::default();
        let checkouts = Checkouts::beside(worktree);
        let base_folders = folders_of([]);
        let (files, base_folders, as_built) = (&files, &base_folders, &BTreeSet::new());
        let checkout = checkout.map(|root| Checkout { root, files, base_folders, as_built, checkouts: &checkouts });
        Ok(preprocess(&tc, worktree, file, flags, checkout, Duration::from_secs(120))?.text)
    }

    #[test]
    fn preprocess_names_where_each_line_came_from() {
        let tc = Toolchain::detect().unwrap();
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("h.h"), "int from_header;\n").unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        let code = "#include <stddef.h>\n#include \"../h.h\"\nvoid *f(void)\n{\n  return NULL;\n}\n";
        fs::write(dir.path().join("src/a.c"), code).unwrap();
        let pp = preprocess(&tc, dir.path(), "src/a.c", &[], None, Duration::from_secs(120)).unwrap();
        let source = |part: &str| {
            let line = pp.text.lines().position(|l| l.contains(part)).unwrap() as u32 + 1;
            pp.origins.at(line).map(|(file, line)| format!("{file}:{line}")).unwrap()
        };
        assert_eq!(source("*f(void)"), "src/a.c:3");
        assert_eq!(source("((void *)0)"), "src/a.c:5");
        assert!(source("from_header").ends_with("h.h:1"), "{}", source("from_header"));
        assert!(!pp.text.contains("\n# "), "{}", pp.text);
    }

    #[test]
    fn the_sandbox_reads_generated_headers_never_the_checkout() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        for (path, text) in [
            ("src/a.c", "int a;\n"),
            ("src/gen.h", "#define G 1\n"),
            ("include/api.h", "int api(void);\n"),
            ("notes.txt", "notes\n"),
            ("config.h", "#define C 1\n"),
            (".env", "KEY=secret\n"),
            ("build/gen/version.h", "#define V 1\n"),
            (".git/config", "[core]\n"),
        ] {
            fs::create_dir_all(r.join(path).parent().unwrap()).unwrap();
            fs::write(r.join(path), text).unwrap();
        }
        let files = CheckoutFiles {
            tracked: ["src/a.c", "include/api.h", "notes.txt"].map(String::from).to_vec(),
            ..CheckoutFiles::default()
        };
        let outside = tempfile::tempdir().unwrap();
        let worktree = tempfile::tempdir().unwrap();
        let checkouts = Checkouts::beside(r);
        // A folder outside the repository; never the checkout, a folder of it
        // or one that holds it.
        let folders = [r.join("build/gen"), r.to_path_buf(), r.parent().unwrap().into(), outside.path().into()];
        let args: Vec<String> = folders.iter().map(|folder| format!("-I{}", folder.display())).collect();
        let reads = sandbox_reads(&args, worktree.path(), r, &checkouts).unwrap();
        assert_eq!(reads, [outside.path()]);
        // Of the checkout, the headers generated in the build folder and beside
        // the sources are laid into the worktree. What else git does not track
        // is there and holds nothing, and what it tracks is the revision's.
        fs::write(r.join("build/gen/key"), "KEY=secret\n").unwrap();
        fs::create_dir_all(worktree.path().join("src")).unwrap();
        fs::write(worktree.path().join("src/a.c"), "int b;\n").unwrap();
        let base_folders = folders_of(files.tracked.iter().map(String::as_str));
        let (files, base_folders, as_built) = (&files, &base_folders, &BTreeSet::new());
        let checkout = Checkout { root: r, files, base_folders, as_built, checkouts: &checkouts };
        let named = [".", "build/gen", "include", ".git"].map(String::from);
        checkouts.generated.lay(&named, worktree.path(), "src/a.c", &checkout).unwrap();
        let mut found = Vec::new();
        let mut open = vec![worktree.path().to_path_buf()];
        while let Some(folder) = open.pop() {
            for entry in fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
                let name = entry.strip_prefix(worktree.path()).unwrap().display().to_string();
                match entry.is_dir() {
                    true => open.push(entry),
                    false => found.push((name, fs::read_to_string(entry).unwrap_or_default())),
                }
            }
        }
        found.sort();
        let laid = [
            (".env", ""),
            ("build/gen/key", ""),
            ("build/gen/version.h", "#define V 1\n"),
            ("config.h", "#define C 1\n"),
            ("src/a.c", "int b;\n"),
            ("src/gen.h", "#define G 1\n"),
        ];
        assert_eq!(found, laid.map(|(name, text)| (name.to_string(), text.to_string())));
        assert_eq!(fs::metadata(worktree.path().join("build/gen/key")).unwrap().len(), 0);
    }

    #[test]
    fn preprocess_expands_macros_and_includes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("include")).unwrap();
        fs::write(dir.path().join("include/h.h"), "#define TWICE(x) ((x) * 2)\n").unwrap();
        fs::write(dir.path().join("a.c"), "#include \"h.h\"\nint f(int a) { return TWICE(a) + X; }\n").unwrap();
        let flags = vec!["-Iinclude".to_string(), "-DX=3".to_string()];
        let out = pp(dir.path(), "a.c", &flags, None).unwrap();
        assert!(out.contains("((a) * 2) + 3"), "{out}");
        assert!(!out.contains("#define"));
    }

    #[test]
    fn preprocess_falls_back_to_the_checkout_for_generated_headers() {
        let worktree = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        fs::create_dir(worktree.path().join("build")).unwrap();
        fs::create_dir(checkout.path().join("build")).unwrap();
        fs::write(checkout.path().join("build/config.h"), "#define GENERATED 7\n").unwrap();
        fs::write(worktree.path().join("a.c"), "#include \"config.h\"\nint g = GENERATED;\n").unwrap();
        let flags = vec!["-Ibuild".to_string()];
        let out = pp(worktree.path(), "a.c", &flags, Some(checkout.path())).unwrap();
        assert_eq!(out.trim(), "int g = 7;");
    }

    #[test]
    fn ctype_tests_stay_calls() {
        // glibc's isprint macro reads a locale table through the pointer
        // __ctype_b_loc() returns; a call is what CBMC models and the replay
        // links from the C library.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.c"), "#include <ctype.h>\nint f(int c) { return isprint(c) + tolower(c); }\n")
            .unwrap();
        let out = pp(dir.path(), "a.c", &[], None).unwrap();
        assert!(!out.contains("__ctype_b_loc ()") && !out.contains("__ctype_tolower_loc ()"), "{out}");
        assert!(out.contains("return isprint(c) + tolower(c);"), "{out}");
    }

    #[test]
    fn positions_and_times_are_the_same_for_both_versions() {
        // Moving code, or checking it a second later, is not a change.
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("a.c"),
            "\n\nint l = __LINE__;\nconst char *d = __DATE__, *t = __TIME__, *s = __TIMESTAMP__;\n",
        )
        .unwrap();
        let out = pp(dir.path(), "a.c", &[], None).unwrap();
        assert!(out.contains("int l = 0;"), "{out}");
        assert!(out.contains(r#"d = "Jan  1 1970", *t = "00:00:00", *s = "Thu Jan  1 00:00:00 1970";"#), "{out}");
    }

    fn pp_with(dir: &Path, flags: &[&str], values: Values) -> Result<String> {
        let tc = Toolchain::detect()?;
        let flags: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        Ok(preprocess_with(&tc, dir, "a.c", &flags, None, Duration::from_secs(120), values)?.text)
    }

    #[test]
    fn the_other_values_differ_in_every_macro_shipm_sets() {
        let dir = tempfile::tempdir().unwrap();
        let code = "#include <ctype.h>\nint l = __LINE__;\nconst char *v[] = { __DATE__, __TIME__, __TIMESTAMP__, __FILE__ };\n\
                    int f(int c) { return isdigit(c); }\n#ifdef __NO_CTYPE\nint no_ctype;\n#endif\n";
        fs::write(dir.path().join("a.c"), code).unwrap();
        let out = pp_with(dir.path(), &[], Values::Other).unwrap();
        let path = dir.path().join("a.c");
        assert!(out.contains("int l = 2;"), "{out}");
        // The full path, with one more slash: still the same file.
        assert!(out.contains(&format!("{{ @1, @2, @3, \"/{}\" }}", path.display())), "{out}");
        assert!(out.contains("return isdigit@(c);") && out.contains("int no_ctype;"), "{out}");
        let checked = pp_with(dir.path(), &[], Values::Checked).unwrap();
        assert!(checked.contains("return isdigit(c);") && !checked.contains("int no_ctype;"), "{checked}");
    }

    #[test]
    fn ctype_macros_are_there_as_in_glibc() {
        // Code can ask whether isdigit is a macro, and may replace it.
        let dir = tempfile::tempdir().unwrap();
        let code = "#include <ctype.h>\n#ifdef isdigit\nint is_macro;\n#endif\n#undef isdigit\n\
                    #define isdigit(c) mine(c)\n#include <ctype.h>\nint a = isdigit(1);\n";
        fs::write(dir.path().join("a.c"), code).unwrap();
        for flags in [&[][..], &["-O2"], &["-D_GNU_SOURCE", "-O2"], &["-D__NO_CTYPE"]] {
            for values in [Values::Checked, Values::Other] {
                let out = pp_with(dir.path(), flags, values).unwrap();
                assert!(out.contains("int a = mine(1);"), "{flags:?} {values:?}: {out}");
                assert!(!out.contains("__ctype_tolower_loc ())["), "an inline body, {flags:?} {values:?}: {out}");
                let macros = flags != ["-D__NO_CTYPE"] || values == Values::Other;
                assert_eq!(out.contains("int is_macro;"), macros, "{flags:?} {values:?}");
            }
        }
    }

    #[test]
    fn a_specs_file_outside_the_repository_is_read() {
        // -specs=/path names a file gcc reads; the sandbox must hold it.
        let root = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let specs = elsewhere.path().join("board.specs");
        fs::write(&specs, "").unwrap();
        let worktree = tempfile::tempdir().unwrap();
        let args = vec![format!("-specs={}", specs.display()), "a.c".into()];
        let reads = sandbox_reads(&args, worktree.path(), root.path(), &Checkouts::beside(root.path())).unwrap();
        assert_eq!(reads, vec![specs], "the file alone, not its folder");
    }

    #[test]
    fn preprocessing_reads_nothing_it_was_not_given() {
        // Preprocessing reads what the code under check names: a header
        // anywhere else on the machine must not be there to read.
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let secret = elsewhere.path().join("secret.h");
        fs::write(&secret, "int secret = 42;\n").unwrap();
        fs::write(dir.path().join("a.c"), format!("#include \"{}\"\n", secret.display())).unwrap();
        let err = pp(dir.path(), "a.c", &[], None).unwrap_err();
        assert!(format!("{err:#}").contains("No such file"), "{err:#}");
    }

    #[test]
    fn preprocess_reports_compiler_errors() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.c"), "#include \"missing.h\"\n").unwrap();
        let err = pp(dir.path(), "a.c", &[], None).unwrap_err();
        assert!(format!("{err:#}").contains("missing.h"), "{err:#}");
    }
}
