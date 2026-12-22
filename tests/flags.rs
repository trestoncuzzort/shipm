//! What each flag of a build means for a check. No tools needed.

use std::path::Path;

use shipm::flags::{another_compiler, split_compiler, Flags, Source};

fn read(command: &str) -> Flags {
    let words: Vec<String> = command.split_whitespace().map(String::from).collect();
    Flags::read(&words, Source::Build, &str::to_string)
}

/// What CMake, Meson and Autotools write by default, and common hardening.
#[test]
fn ordinary_builds_are_not_refused() {
    for command in [
        "-O2 -g -DNDEBUG -std=gnu11 -Wall -Wextra -fPIC -MD -MT a.o -MF a.o.d -o a.o -c a.c",
        "-fdiagnostics-color=always -D_FILE_OFFSET_BITS=64 -Wall -Winvalid-pch -O0 -g -fPIC -pthread -MQ a.o -c a.c",
        "-g -O2 -MT a.lo -MD -MP -MF .deps/a.Tpo -c a.c -fPIC -DPIC -o .libs/a.o",
        "-Os -flto=auto -ffat-lto-objects -ffunction-sections -fdata-sections -fvisibility=hidden -Wl,--gc-sections",
        "-fstack-protector-strong -fstack-clash-protection -fcf-protection -Wp,-D_FORTIFY_SOURCE=2 -Wa,--noexecstack",
        "-fno-strict-aliasing -fno-omit-frame-pointer -fno-common -fno-lto -fsanitize=address,undefined --coverage",
        "-O3 -march=x86-64-v3 -mtune=generic -mno-avx512f -mavx2 --param max-inline-insns-single=200 -funroll-loops",
        "-fno-unsigned-char -fsigned-char -fno-fast-math -fno-wrapv -m64 -pipe -x c -ffile-prefix-map=/a=/b",
    ] {
        assert_eq!(read(command).refused, None, "{command}");
    }
}

/// As gcc 13.3 defines `__GNUC_GNU_INLINE__` or `__GNUC_STDC_INLINE__`.
#[test]
fn which_flags_give_inline_its_old_meaning() {
    for (command, old) in [
        ("-O2", false),
        ("-std=gnu11", false),
        ("-std=c99", false),
        ("-std=gnu89", true),
        ("-std=c90", true),
        ("-ansi", true),
        ("-std=iso9899:199409", true),
        ("-std=gnu89 -std=gnu17", false),
        ("-std=gnu17 -std=gnu90", true),
        ("-fgnu89-inline -std=gnu11", true),
        ("-std=c11 -fgnu89-inline -fno-gnu89-inline", false),
    ] {
        assert_eq!(read(command).gnu89_inline(), old, "{command}");
    }
}

#[test]
fn flags_that_change_the_code_are_refused_by_name() {
    for flag in [
        "-funsigned-char",
        "-fno-signed-char",
        "-fshort-enums",
        "-fpack-struct",
        "-fpack-struct=1",
        "-fshort-wchar",
        "-fwrapv",
        "-ftrapv",
        "-fno-strict-overflow",
        "-ffast-math",
        "-Ofast",
        "-fopenmp",
        "-fno-builtin",
        "-fno-builtin-memcpy",
        "-ffreestanding",
        "-finstrument-functions",
        "-fms-extensions",
        "-m32",
        "-mfpmath=387",
        "-mno-sse2",
        "-march=native",
        "-include-pch",
        "-Wp,-fopenmp",
        "-Wa,--defsym,REAL=1",
        "-traditional-cpp",
        "-fexec-charset=IBM1047",
        "-mcpu=cortex-m4",
        "-mthumb",
        "--target=arm-none-eabi",
        "-fnew-in-gcc-99",
        "-mnew-in-gcc-99",
        "--new",
        "@flags.rsp",
    ] {
        let why = read(&format!("-O2 {flag} -c a.c")).refused.unwrap_or_else(|| panic!("{flag} is passed over"));
        assert!(why.contains(flag), "{flag}: {why}");
    }
    // A path is another one on every machine.
    let why = read("-specs=/opt/board/a.specs").refused.unwrap();
    assert!(why.contains("-specs=...") && !why.contains("board"), "{why}");
}

#[test]
fn macros_inside_other_flags_are_applied() {
    let flags = read("-Wp,-DA=1,-MD,a.d,-U,B -Xpreprocessor -DC -ansi -trigraphs -pthread --std=gnu99 -O2 -fPIC");
    assert_eq!(flags.refused, None);
    let applied = "-Wp,-DA=1,-UB -Xpreprocessor -DC -ansi -trigraphs -pthread -std=gnu99";
    assert_eq!(flags.applied, applied.split(' ').collect::<Vec<_>>());
    assert_eq!(flags.compared, ["-O2", "-fPIC"]);
    assert!(!flags.iso_c() && read("-std=gnu11 -ansi").iso_c() && read("-std=iso9899:1999").iso_c());
    assert!(flags.contracts() && !read("-std=c11").contracts() && !read("-ffp-contract=off").contracts());
}

#[test]
fn the_compiler_is_found_behind_a_launcher() {
    let split = |command: &str| {
        let words: Vec<String> = command.split(' ').map(String::from).collect();
        let (compiler, rest) = split_compiler(&words, "/r/build");
        (compiler.unwrap().display().to_string(), rest.len())
    };
    assert_eq!(split("gcc -c a.c"), ("gcc".into(), 2));
    assert_eq!(split("/usr/bin/ccache /usr/bin/cc -c a.c"), ("/usr/bin/cc".into(), 2));
    assert_eq!(split("../gcc -c a.c"), ("/r/build/../gcc".into(), 2));
}

#[test]
fn only_gcc_for_this_machine_is_the_compiler_of_a_check() {
    // None of these is on the machine, so the name decides.
    let ours = tempfile::tempdir().unwrap();
    let cc = ours.path().join("x86_64-linux-gnu-gcc-93");
    std::fs::write(&cc, "").unwrap();
    let same = |name: &str| another_compiler(Path::new(name), &cc).is_none();
    assert!(same("x86_64-pc-linux-gnu-gcc") && same("/usr/local/bin/gcc-93"));
    for other in ["gcc-92", "arm-none-eabi-gcc", "clang-93", "c++-93", "/r/tools/gcc", "/opt/new/bin/gcc-93"] {
        assert!(!same(other), "{other}");
    }
    let why = another_compiler(Path::new("/opt/arm-none-eabi-gcc"), &cc).unwrap();
    assert!(why.contains("arm-none-eabi-gcc") && !why.contains("/opt"), "{why}");
}
