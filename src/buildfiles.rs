//! Which changed files say how the project is built.
//!
//! A check compiles both versions with the flags it was given, and those
//! come from a build of the base, or of whatever the user had checked out.
//! A pull request that adds `-DFAST` to `CMakeLists.txt` changes them, and
//! shipm does not run a stranger's build to see how. So such a file is named
//! in the report. It is known by its name, which cannot cover every build:
//! any script can write a flag.

/// What the report says of a build file.
pub const NOTE: &str =
    "a changed build file; both versions were read with the flags and generated headers the check was \
                    given, and what this change does to those was not checked";

/// Names in lower case; case is not looked at.
const NAMES: &[&str] = &[
    // CMake, Meson, Ninja
    "cmakelists.txt",
    "cmakepresets.json",
    "cmakeuserpresets.json",
    "meson.build",
    "meson_options.txt",
    "meson.options",
    // Autotools and hand-written configure scripts
    "configure",
    "configure.ac",
    "configure.in",
    "configure.sh",
    "configure.py",
    "configure.pl",
    "autogen.sh",
    "bootstrap",
    "bootstrap.sh",
    "buildconf",
    "buildconf.sh",
    "auto.def",
    "build.info",
    // Make and Kconfig
    "kbuild",
    ".config",
    "defconfig",
    "config.in",
    "prj.conf",
    "sdkconfig",
    // Bazel, Buck, GN
    "build",
    "build.bazel",
    "workspace",
    "workspace.bazel",
    "module.bazel",
    ".bazelrc",
    "buck",
    ".buckconfig",
    // SCons, waf, xmake, tup, Jam, Zig, just
    "sconstruct",
    "sconscript",
    "wscript",
    "wscript_build",
    "xmake.lua",
    "tupfile",
    "tuprules.tup",
    "jamfile",
    "jamroot",
    "build.zig",
    "justfile",
    // C inside a package of another language, and package managers
    "build.rs",
    "setup.py",
    "setup.cfg",
    "pyproject.toml",
    "extconf.rb",
    "package.swift",
    "android.bp",
    "platformio.ini",
    "conanfile.txt",
    "conanfile.py",
    "vcpkg.json",
    // Scripts, and flags written down
    "build.sh",
    "build.bat",
    "build.cmd",
    "make.sh",
    "make.bat",
    "compile.sh",
    "compile_commands.json",
    "compile_flags.txt",
];

/// The first part of a name, before a `.`, `-` or `_`: `Makefile.am`,
/// `makefile-unix`, `Kconfig.debug`.
const STEMS: &[&str] = &["makefile", "gnumakefile", "kconfig", "premake4", "premake5", "sdkconfig"];

const ENDINGS: &[&str] = &[
    ".cmake",
    ".cmake.in",
    ".m4",
    ".mk",
    ".mk.in",
    ".mak",
    ".mak.in",
    ".make",
    ".ninja",
    "_defconfig",
    ".bzl",
    ".gn",
    ".gni",
    ".gyp",
    ".gypi",
    ".scons",
    ".jam",
    ".wrap",
    ".pro",
    ".pri",
    ".vcxproj",
    ".props",
    ".pbxproj",
    ".xcconfig",
    ".rsp",
    // Templates a configure step turns into C code
    ".h.in",
    ".h.cmake",
    ".h.cmake.in",
    ".h.in.cmake",
    ".h.meson",
    ".c.in",
];

/// Whether a build with another file at `path` can write another `made`, a
/// file of the repository: `path` says how the project is built, or is named
/// like a template of it (`zconf.h.cmakein`).
pub fn can_change(path: &str, made: &str) -> bool {
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    is_build_file(path) || name(path).strip_prefix(&name(made)).is_some_and(|rest| rest.starts_with(['.', '_', '-']))
}

/// Whether a path has the name of a file that says how a project is built.
pub fn is_build_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if [".c", ".h", ".md", ".rst"].iter().any(|e| name.ends_with(e)) {
        return false;
    }
    let stem =
        |s: &&str| name.strip_prefix(*s).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '-', '_']));
    // `config.mak.uname`, as git's own build has it.
    NAMES.contains(&name.as_str())
        || STEMS.iter().any(stem)
        || ENDINGS.iter().any(|e| name.ends_with(e))
        || name.contains(".mak.")
}
