//! What each flag of a build means for a check.
//!
//! A check does not compile a file the way its build does: it reads the code
//! as gcc for this machine does at `-O0`, for the model checker and for the
//! replay. A pull request controls the build files, so any flag passed over
//! in silence is a way to be unchanged only while it is checked. Every word
//! of a compile command is therefore one of these:
//!
//! - **applied:** both versions are preprocessed with it (`-I`, `-D`, `-std=`);
//! - **compared:** it can define macros and changes nothing else that correct
//!   code can notice (`-O2`, `-fPIC`, `-mavx2`). The unit is preprocessed once
//!   more with it, and code that comes out different is `unknown` (see
//!   [`crate::asbuilt`]);
//! - **without effect:** warnings, debug information, output, linking;
//! - **refused:** it changes what the code means or does (`-funsigned-char`,
//!   `-fwrapv`), or shipm does not know it. The file's functions are
//!   `unknown`, and the reason names the flag.
//!
//! The classes follow the option summary of gcc 13's manual and the lists
//! gcc prints itself (`gcc --help=common,optimizers,target,c`).

use std::env;
use std::path::{Path, PathBuf};

/// Flags whose value is a directory searched for headers.
pub const DIR_FLAGS: &[&str] = &["-I", "-iquote", "-isystem", "-idirafter"];
/// Flags whose value is a file read before the source file.
pub const FILE_FLAGS: &[&str] = &["-include", "-imacros"];
/// Flags whose value is a macro definition or name.
const MACRO_FLAGS: &[&str] = &["-D", "-U"];

/// The flags of one file's build, sorted by what a check does with them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flags {
    /// Applied to both versions. `-I` is written joined (`-Idir`), the
    /// longer header flags as two words.
    pub applied: Vec<String>,
    /// Only compared: see the module's text.
    pub compared: Vec<String>,
    /// Why no function of the file can be checked: the first flag refused.
    pub refused: Option<String>,
    /// The compiler the build names, launchers (`ccache`) left out; `None`
    /// when the flags came without one.
    pub compiler: Option<PathBuf>,
}

/// Where a list of flags comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A compile command: words that are no flags are its input files.
    Build,
    /// `--cflags`, which holds nothing but flags.
    User,
}

enum Class {
    Applied,
    Compared,
    NoEffect,
    /// It changes what the code means or does.
    Meaning,
    /// It stands for the machine the compiler runs on.
    Machine,
    Unknown,
}

impl Flags {
    /// Sorts `words`. `path` rewrites a header folder or a forced include.
    pub fn read(words: &[String], source: Source, path: &dyn Fn(&str) -> String) -> Flags {
        let mut out = Flags::default();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let w = word.as_str();
            // Clang's spelling of a precompiled header would read as -include.
            if w == "-include-pch" {
                out.refuse(w, Class::Meaning);
            } else if let Some((flag, value)) = match_flag(w, DIR_FLAGS, &mut words) {
                match value.as_str() {
                    // `-I-` and clang's `-isystem-after` are other flags.
                    v if v.is_empty() || v.starts_with('-') => out.refuse(w, Class::Unknown),
                    v if flag == "-I" => out.applied.push(format!("-I{}", path(v))),
                    v => out.applied.extend([flag.to_string(), path(v)]),
                }
            } else if let Some((flag, value)) = match_flag(w, FILE_FLAGS, &mut words) {
                out.applied.extend([flag.to_string(), path(&value)]);
            } else if let Some((flag, value)) = match_flag(w, MACRO_FLAGS, &mut words) {
                out.applied.push(format!("{flag}{value}"));
            } else if let Some(list) = w.strip_prefix("-Wp,") {
                out.preprocessor(list);
            } else if w == "-Xpreprocessor" {
                match words.next() {
                    Some(v) if is_macro_flag(v) => out.applied.extend([w.to_string(), v.clone()]),
                    v => out.refuse(&format!("{w} {}", v.map_or("", String::as_str)), Class::Unknown),
                }
            } else if w == "-x" {
                match words.next().map(String::as_str) {
                    Some("c" | "none") => {}
                    v => out.refuse(&format!("-x {}", v.unwrap_or_default()), Class::Meaning),
                }
            } else if w == "--param" {
                out.compared.push(w.to_string());
                out.compared.extend(words.next().cloned());
            } else if VALUE_FLAGS.contains(&w) {
                words.next();
            } else if !w.starts_with('-') || w == "-" {
                // A response file that could not be read may hold any flag.
                if source == Source::User || w.starts_with('@') {
                    out.refuse(w, Class::Unknown);
                }
            } else {
                // Two dashes are gcc's other spelling of these.
                let one_dash = ["--std=", "--ansi", "--pedantic"].iter().any(|f| w.starts_with(f));
                let w = if one_dash { &w[1..] } else { w };
                match class(w) {
                    Class::Applied => out.applied.push(w.to_string()),
                    Class::Compared => out.compared.push(w.to_string()),
                    Class::NoEffect => {}
                    refused => out.refuse(w, refused),
                }
            }
        }
        out
    }

    /// The words of `-Wp,`, which go to the preprocessor as they are: macros
    /// are applied, dependency output is left out, anything else is refused.
    fn preprocessor(&mut self, list: &str) {
        let mut macros = Vec::new();
        let mut parts = list.split(',');
        while let Some(part) = parts.next() {
            match part {
                "-D" | "-U" => macros.push(format!("{part}{}", parts.next().unwrap_or_default())),
                "-MD" | "-MMD" | "-MF" | "-MT" | "-MQ" => {
                    parts.next();
                }
                "-MP" | "-MG" => {}
                part if is_macro_flag(part) => macros.push(part.to_string()),
                part => self.refuse(&format!("-Wp,{part}"), Class::Unknown),
            }
        }
        if !macros.is_empty() {
            self.applied.push(format!("-Wp,{}", macros.join(",")));
        }
    }

    fn refuse(&mut self, flag: &str, class: Class) {
        let why = match class {
            Class::Meaning => "changes what the code means or does, and a check works without it",
            Class::Machine => "stands for the machine the build runs on, so what it compiles is not fixed",
            _ => "shipm does not know, so what the build compiles may not be what a check sees",
        };
        self.refused.get_or_insert_with(|| format!("the build uses {}, which {why}", shown(flag)));
    }

    /// `other`, given after these flags.
    pub fn extend(&mut self, other: Flags) {
        self.applied.extend(other.applied);
        self.compared.extend(other.compared);
        self.refused = self.refused.take().or(other.refused);
        self.compiler = self.compiler.take().or(other.compiler);
    }

    /// What tells this build from `first`, for a reason: up to three flags
    /// that only one of them has. `None` when it is something else (header
    /// folders, a flag refused, the compiler).
    pub fn told_from(&self, first: &Flags) -> Option<String> {
        let paths = || DIR_FLAGS.iter().chain(FILE_FLAGS);
        let only = |a: &Flags, b: &Flags| -> Vec<String> {
            let words = a.applied.iter().chain(&a.compared);
            let named = words.filter(|w| w.starts_with('-') && !paths().any(|f| w.starts_with(f)));
            named.filter(|w| !b.applied.contains(w) && !b.compared.contains(w)).take(3).map(|w| shown(w)).collect()
        };
        let (mine, firsts) = (only(self, first), only(first, self));
        match (mine.is_empty(), firsts.is_empty()) {
            (false, _) => Some(format!("with {}", mine.join(" "))),
            (true, false) => Some(format!("without {}", firsts.join(" "))),
            (true, true) => None,
        }
    }

    /// Whether `inline` has the meaning it had in gcc before C99: `extern
    /// inline` is then the one that leaves no definition in the object file.
    pub fn gnu89_inline(&self) -> bool {
        const BEFORE_C99: &[&str] = &["c89", "c90", "gnu89", "gnu90", "iso9899:1990", "iso9899:199409"];
        let said = self.compared.iter().rfind(|f| f.ends_with("gnu89-inline"));
        let standard = self.applied.iter().rfind(|f| f.starts_with("-std=") || *f == "-ansi");
        match said {
            Some(flag) => flag == "-fgnu89-inline",
            None => standard.is_some_and(|f| f.strip_prefix("-std=").is_none_or(|std| BEFORE_C99.contains(&std))),
        }
    }

    /// The flags among those applied that say which C this is, for a text
    /// that is preprocessed already.
    pub fn dialect(&self) -> Vec<String> {
        let says = |f: &&String| f.starts_with("-std=") || matches!(f.as_str(), "-ansi" | "-m64" | "-pthread");
        self.applied.iter().filter(says).cloned().collect()
    }

    /// Whether the language is ISO C and not gcc's dialect of it.
    pub fn iso_c(&self) -> bool {
        let last = self.applied.iter().rfind(|f| f.starts_with("-std=") || *f == "-ansi");
        last.is_some_and(|f| !f.starts_with("-std=gnu"))
    }

    /// Whether gcc may round `a * b + c` once instead of twice where the
    /// processor can: its default outside ISO C.
    pub fn contracts(&self) -> bool {
        match self.compared.iter().rfind(|f| f.starts_with("-ffp-contract=")) {
            Some(f) => f != "-ffp-contract=off",
            None => !self.iso_c(),
        }
    }
}

/// `arg` as one of `flags`, with its value joined (`-Ifoo`, `-isystemfoo`)
/// or in the next word (`-I foo`).
pub fn match_flag<'a>(
    arg: &str,
    flags: &[&'static str],
    rest: &mut impl Iterator<Item = &'a String>,
) -> Option<(&'static str, String)> {
    for &flag in flags {
        if arg == flag {
            return rest.next().map(|v| (flag, v.clone()));
        }
        if let Some(value) = arg.strip_prefix(flag) {
            return Some((flag, value.to_string()));
        }
    }
    None
}

fn is_macro_flag(word: &str) -> bool {
    MACRO_FLAGS.iter().any(|f| word.strip_prefix(f).is_some_and(|v| !v.is_empty()))
}

/// A flag as a reason names it: without a value that is a path, which is
/// another one on every machine.
fn shown(flag: &str) -> String {
    let end = flag.find('/').map(|slash| flag[..slash].find('=').map_or(slash, |eq| eq + 1));
    let text: String = flag[..end.unwrap_or(flag.len())].chars().take(60).collect();
    let cut = if text.len() < flag.len() { "..." } else { "" };
    format!("{}{cut}", text.trim_end())
}

/// Flags without effect whose value is the next word.
const VALUE_FLAGS: &[&str] = &[
    "-o",
    "-MF",
    "-MT",
    "-MQ",
    "-L",
    "-l",
    "-T",
    "-u",
    "-z",
    "-e",
    "-Xlinker",
    "-aux-info",
    "-dumpbase",
    "-dumpbase-ext",
    "-dumpdir",
];

/// Flags without effect, written in full: which stages run, what is written
/// where, warnings, and linking.
const NO_EFFECT: &[&str] = &[
    "-c",
    "-S",
    "-E",
    "-v",
    "-w",
    "-pipe",
    "-pedantic",
    "-pedantic-errors",
    "-P",
    "-C",
    "-CC",
    "-H",
    "-M",
    "-MM",
    "-MD",
    "-MMD",
    "-MP",
    "-MG",
    "-s",
    "-r",
    "-rdynamic",
    "-shared",
    "-static",
    "-static-pie",
    "-static-libgcc",
    "-shared-libgcc",
    "-pie",
    "-no-pie",
    "-nostdlib",
    "-nodefaultlibs",
    "-nostartfiles",
    "-nolibc",
    "-time",
    "-Qunused-arguments",
];

/// The same, by how they begin.
const NO_EFFECT_STARTS: &[&str] = &["-o", "-MF", "-MT", "-MQ", "-L", "-l", "-Wl,", "-save-temps", "-g"];

/// Options for the assembler that change nothing inline assembly can test.
const ASSEMBLER: &[&str] = &[
    "--noexecstack",
    "--execstack",
    "--warn",
    "--no-warn",
    "--fatal-warnings",
    "--compress-debug-sections",
    "--nocompress-debug-sections",
    "-mbranches-within-32B-boundaries",
    "-mrelax-relocations=no",
    "-mrelax-relocations=yes",
];

fn class(w: &str) -> Class {
    if let Some(list) = w.strip_prefix("-Wa,") {
        let known = |o: &str| ASSEMBLER.contains(&o) || o.starts_with("-g") || o.starts_with("--compress-debug");
        return if list.split(',').all(known) { Class::NoEffect } else { Class::Unknown };
    }
    match w {
        "-ansi" | "-trigraphs" | "-pthread" | "-nostdinc" | "-m64" => return Class::Applied,
        "-coverage" | "--coverage" => return Class::NoEffect,
        // Other headers, another compiler proper, another preprocessor; and
        // calls to code of the project's own at each function's start.
        "-undef" | "-traditional-cpp" | "-traditional" | "-isysroot" | "--sysroot" | "-B" | "-p" | "-pg" => {
            return Class::Meaning
        }
        _ => {}
    }
    if NO_EFFECT.contains(&w) || NO_EFFECT_STARTS.iter().any(|s| w.starts_with(s)) {
        return Class::NoEffect;
    }
    if w.starts_with("-std=") {
        return Class::Applied;
    }
    if w.starts_with("--param=") {
        return Class::Compared;
    }
    if ["--sysroot=", "-specs=", "--specs=", "-B"].iter().any(|s| w.starts_with(s)) {
        return Class::Meaning;
    }
    if let Some(level) = w.strip_prefix("-O") {
        return match level {
            "" | "s" | "z" | "g" => Class::Compared,
            // -Ofast is -O3 with -ffast-math.
            "fast" => Class::Meaning,
            n if n.bytes().all(|b| b.is_ascii_digit()) => Class::Compared,
            _ => Class::Unknown,
        };
    }
    if let Some(name) = w.strip_prefix("-f") {
        return feature(name);
    }
    if let Some(name) = w.strip_prefix("-m") {
        return machine(name);
    }
    if w.starts_with("-W") {
        return Class::NoEffect;
    }
    Class::Unknown
}

/// `-f` flags without effect, by how they begin: messages, dumps, link-time
/// and profile data, paths written into the object file.
const F_NO_EFFECT: &[&str] = &[
    "analyzer",
    "ansi-escape-codes",
    "auto-profile",
    "branch-probabilities",
    "callgraph-info",
    "canon-prefix-map",
    "checking",
    "color-diagnostics",
    "compare-debug",
    "debug-prefix-map=",
    "debug-types-section",
    "diagnostics-",
    "dump-",
    "eliminate-unused-debug-",
    "fat-lto-objects",
    "file-prefix-map=",
    "ident",
    "lto",
    "macro-prefix-map=",
    "max-errors=",
    "max-include-depth=",
    "mem-report",
    "merge-debug-strings",
    "message-length=",
    "opt-info",
    "profile-",
    "random-seed",
    "record-gcc-switches",
    "report-bug",
    "save-optimization-record",
    "show-column",
    "stack-usage",
    "syntax-only",
    "tabstop=",
    "test-coverage",
    "time-report",
    "track-macro-expansion",
    "use-ld=",
    "use-linker-plugin",
    "var-tracking",
    "verbose-asm",
    "working-directory",
];

/// `-f` flags that change what the code means or does when given as written
/// here, and nothing when given the other way (`-funsigned-char`, but not
/// `-fno-unsigned-char`).
const F_MEANING: &[&str] = &[
    "associative-math",
    "cx-fortran-rules",
    "cx-limited-range",
    "fast-math",
    "finite-loops",
    "finite-math-only",
    "freestanding",
    "gnu-tm",
    "instrument-functions",
    "instrument-functions-once",
    "merge-all-constants",
    "ms-extensions",
    "no-asm",
    "no-builtin",
    "no-hosted",
    "no-math-errno",
    "no-signed-bitfields",
    "no-signed-char",
    "no-signed-zeros",
    "no-strict-overflow",
    "no-trapping-math",
    "openacc",
    "openmp",
    "openmp-simd",
    "pack-struct",
    "plan9-extensions",
    "reciprocal-math",
    "rounding-math",
    "short-enums",
    "short-wchar",
    "signaling-nans",
    "single-precision-constant",
    "trapv",
    "unsafe-math-optimizations",
    "unsigned-bitfields",
    "unsigned-char",
    "wrapv",
    "wrapv-pointer",
];

/// `-f` flags that are only compared, with or without `no-`: optimizations
/// that keep the meaning of code without undefined behaviour, position
/// independence, hardening, layout of the object file.
const F_COMPARED: &[&str] = &[
    "PIC",
    "PIE",
    "aggressive-loop-optimizations",
    "align-functions",
    "align-jumps",
    "align-labels",
    "align-loops",
    "allocation-dce",
    "allow-store-data-races",
    "asynchronous-unwind-tables",
    "auto-inc-dec",
    "bit-tests",
    "branch-count-reg",
    "caller-saves",
    "cf-protection",
    "code-hoisting",
    "combine-stack-adjustments",
    "common",
    "compare-elim",
    "conserve-stack",
    "cprop-registers",
    "crossjumping",
    "cse-follow-jumps",
    "data-sections",
    "dce",
    "defer-pop",
    "delayed-branch",
    "delete-dead-exceptions",
    "delete-null-pointer-checks",
    "devirtualize",
    "devirtualize-speculatively",
    "dse",
    "dwarf2-cfi-asm",
    "early-inlining",
    "exceptions",
    "expensive-optimizations",
    "float-store",
    "forward-propagate",
    "function-cse",
    "function-sections",
    "gcse",
    "gcse-after-reload",
    "gcse-las",
    "gcse-lm",
    "gcse-sm",
    "gnu-unique",
    "gnu89-inline",
    "graphite",
    "graphite-identity",
    "guess-branch-probability",
    "harden-compares",
    "harden-conditional-branches",
    "hoist-adjacent-loads",
    "if-conversion",
    "if-conversion2",
    "indirect-inlining",
    "inline",
    "inline-atomics",
    "inline-functions",
    "inline-functions-called-once",
    "inline-limit",
    "inline-small-functions",
    "ipa-bit-cp",
    "ipa-cp",
    "ipa-cp-clone",
    "ipa-icf",
    "ipa-icf-functions",
    "ipa-icf-variables",
    "ipa-modref",
    "ipa-profile",
    "ipa-pta",
    "ipa-pure-const",
    "ipa-ra",
    "ipa-reference",
    "ipa-reference-addressable",
    "ipa-sra",
    "ipa-stack-alignment",
    "ipa-strict-aliasing",
    "ipa-vrp",
    "ira-algorithm",
    "ira-hoist-pressure",
    "ira-loop-pressure",
    "ira-region",
    "ira-share-save-slots",
    "ira-share-spill-slots",
    "isolate-erroneous-paths-attribute",
    "isolate-erroneous-paths-dereference",
    "ivopts",
    "jump-tables",
    "keep-inline-functions",
    "keep-static-consts",
    "keep-static-functions",
    "lax-vector-conversions",
    "lifetime-dse",
    "limit-function-alignment",
    "live-patching",
    "live-range-shrinkage",
    "loop-block",
    "loop-interchange",
    "loop-nest-optimize",
    "loop-parallelize-all",
    "loop-strip-mine",
    "loop-unroll-and-jam",
    "lra-remat",
    "merge-constants",
    "modulo-sched",
    "modulo-sched-allow-regmoves",
    "move-loop-invariants",
    "move-loop-stores",
    "omit-frame-pointer",
    "optimize-sibling-calls",
    "optimize-strlen",
    "partial-inlining",
    "patchable-function-entry",
    "peel-loops",
    "peephole",
    "peephole2",
    "pic",
    "pie",
    "plt",
    "predictive-commoning",
    "prefetch-loop-arrays",
    "printf-return-value",
    "ree",
    "rename-registers",
    "reorder-blocks",
    "reorder-blocks-algorithm",
    "reorder-blocks-and-partition",
    "reorder-functions",
    "rerun-cse-after-loop",
    "reschedule-modulo-scheduled-loops",
    "sanitize-address-use-after-scope",
    "sanitize-undefined-trap-on-error",
    "sched-critical-path-heuristic",
    "sched-dep-count-heuristic",
    "sched-group-heuristic",
    "sched-interblock",
    "sched-last-insn-heuristic",
    "sched-pressure",
    "sched-rank-heuristic",
    "sched-spec",
    "sched-spec-insn-heuristic",
    "sched-spec-load",
    "sched-spec-load-dangerous",
    "sched-stalled-insns",
    "sched-stalled-insns-dep",
    "sched2-use-superblocks",
    "schedule-fusion",
    "schedule-insns",
    "schedule-insns2",
    "section-anchors",
    "sel-sched-pipelining",
    "sel-sched-pipelining-outer-loops",
    "sel-sched-reschedule-pipelined",
    "selective-scheduling",
    "selective-scheduling2",
    "semantic-interposition",
    "shrink-wrap",
    "shrink-wrap-separate",
    "simd-cost-model",
    "split-ivs-in-unroller",
    "split-loops",
    "split-paths",
    "split-wide-types",
    "split-wide-types-early",
    "ssa-backprop",
    "ssa-phiopt",
    "stack-check",
    "stack-clash-protection",
    "stack-protector",
    "stack-protector-all",
    "stack-protector-explicit",
    "stack-protector-strong",
    "stack-reuse",
    "stdarg-opt",
    "store-merging",
    "strict-aliasing",
    "strict-flex-arrays",
    "strict-volatile-bitfields",
    "thread-jumps",
    "tls-model",
    "toplevel-reorder",
    "tracer",
    "trampolines",
    "tree-bit-ccp",
    "tree-builtin-call-dce",
    "tree-ccp",
    "tree-ch",
    "tree-coalesce-vars",
    "tree-copy-prop",
    "tree-cselim",
    "tree-dce",
    "tree-dominator-opts",
    "tree-dse",
    "tree-forwprop",
    "tree-fre",
    "tree-loop-distribute-patterns",
    "tree-loop-distribution",
    "tree-loop-if-convert",
    "tree-loop-im",
    "tree-loop-ivcanon",
    "tree-loop-linear",
    "tree-loop-optimize",
    "tree-loop-vectorize",
    "tree-lrs",
    "tree-parallelize-loops",
    "tree-partial-pre",
    "tree-phiprop",
    "tree-pre",
    "tree-pta",
    "tree-reassoc",
    "tree-scev-cprop",
    "tree-sink",
    "tree-slp-vectorize",
    "tree-slsr",
    "tree-sra",
    "tree-switch-conversion",
    "tree-tail-merge",
    "tree-ter",
    "tree-vectorize",
    "tree-vrp",
    "trivial-auto-var-init",
    "unconstrained-commons",
    "unit-at-a-time",
    "unreachable-traps",
    "unroll-all-loops",
    "unroll-loops",
    "unswitch-loops",
    "unwind-tables",
    "variable-expansion-in-unroller",
    "vect-cost-model",
    "version-loops-for-strides",
    "visibility",
    "vpt",
    "web",
    "whole-program",
    "zero-call-used-regs",
    "zero-initialized-in-bss",
];

/// Sanitizers that stay silent on code without undefined behaviour. Not
/// among them: `float-divide-by-zero`, which IEEE arithmetic defines.
const SANITIZERS: &[&str] = &[
    "address",
    "alignment",
    "all",
    "bool",
    "bounds",
    "bounds-strict",
    "builtin",
    "enum",
    "float-cast-overflow",
    "integer-divide-by-zero",
    "kernel-address",
    "leak",
    "nonnull-attribute",
    "null",
    "object-size",
    "pointer-compare",
    "pointer-overflow",
    "pointer-subtract",
    "return",
    "returns-nonnull-attribute",
    "shift",
    "shift-base",
    "shift-exponent",
    "signed-integer-overflow",
    "thread",
    "undefined",
    "unreachable",
    "vla-bound",
];

/// The class of `-f<name>`.
fn feature(name: &str) -> Class {
    let (stem, value) = name.split_once('=').map_or((name, None), |(stem, value)| (stem, Some(value)));
    let bare = stem.strip_prefix("no-").unwrap_or(stem);
    let opposite = if bare == stem { format!("no-{stem}") } else { bare.to_string() };
    match (stem, value) {
        ("fp-contract", Some("off" | "on" | "fast")) => return Class::Compared,
        // This machine never keeps a float or a double wider than it is.
        ("excess-precision", Some("fast" | "standard")) => return Class::NoEffect,
        ("input-charset" | "exec-charset", Some(set)) if set.eq_ignore_ascii_case("utf-8") => return Class::NoEffect,
        ("input-charset" | "exec-charset" | "wide-exec-charset" | "sso-struct" | "excess-precision", _) => {
            return Class::Meaning
        }
        ("sanitize", Some(list)) if list.split(',').all(|s| SANITIZERS.contains(&s)) => return Class::Compared,
        ("no-sanitize" | "sanitize-recover" | "no-sanitize-recover" | "sanitize-trap" | "no-sanitize-trap", _) => {
            return Class::Compared
        }
        // A plugin is a program inside the compiler and can do anything;
        // coverage calls functions that the project defines.
        ("sanitize-coverage" | "plugin", _) => return Class::Meaning,
        _ if stem.starts_with("plugin-arg-") || stem.starts_with("no-builtin-") => return Class::Meaning,
        _ => {}
    }
    if F_MEANING.contains(&stem) {
        Class::Meaning
    } else if F_COMPARED.contains(&bare) {
        Class::Compared
    } else if F_MEANING.contains(&opposite.as_str()) || F_NO_EFFECT.iter().any(|s| bare_starts(name, s)) {
        Class::NoEffect
    } else {
        Class::Unknown
    }
}

fn bare_starts(name: &str, start: &str) -> bool {
    name.strip_prefix("no-").unwrap_or(name).starts_with(start)
}

/// Instructions a processor has or lacks (`-mavx2`, `-mno-avx2`).
const M_INSTRUCTIONS: &[&str] = &[
    "3dnow",
    "3dnowa",
    "abm",
    "adx",
    "aes",
    "amx-bf16",
    "amx-complex",
    "amx-fp16",
    "amx-int8",
    "amx-tile",
    "avx",
    "avx2",
    "avx512bf16",
    "avx512bitalg",
    "avx512bw",
    "avx512cd",
    "avx512dq",
    "avx512er",
    "avx512f",
    "avx512fp16",
    "avx512ifma",
    "avx512pf",
    "avx512vbmi",
    "avx512vbmi2",
    "avx512vl",
    "avx512vnni",
    "avx512vp2intersect",
    "avx512vpopcntdq",
    "avxifma",
    "avxneconvert",
    "avxvnni",
    "avxvnniint8",
    "bmi",
    "bmi2",
    "cldemote",
    "clflushopt",
    "clwb",
    "clzero",
    "cmpccxadd",
    "crc32",
    "cx16",
    "enqcmd",
    "f16c",
    "fma",
    "fma4",
    "fsgsbase",
    "fxsr",
    "gfni",
    "hle",
    "hreset",
    "kl",
    "lwp",
    "lzcnt",
    "mmx",
    "movbe",
    "movdir64b",
    "movdiri",
    "mwait",
    "mwaitx",
    "pclmul",
    "pconfig",
    "pku",
    "popcnt",
    "prefetchi",
    "prefetchwt1",
    "prfchw",
    "ptwrite",
    "raoint",
    "rdpid",
    "rdrnd",
    "rdseed",
    "rtm",
    "sahf",
    "serialize",
    "sgx",
    "sha",
    "shstk",
    "sse",
    "sse2",
    "sse3",
    "sse4",
    "sse4.1",
    "sse4.2",
    "sse4a",
    "ssse3",
    "tbm",
    "tsxldtrk",
    "uintr",
    "vaes",
    "vpclmulqdq",
    "waitpkg",
    "wbnoinvd",
    "widekl",
    "xop",
    "xsave",
    "xsavec",
    "xsaveopt",
    "xsaves",
];

/// Other `-m` flags that are only compared: which instructions gcc picks,
/// how the stack is kept, hardening.
const M_COMPARED: &[&str] = &[
    "128bit-long-double",
    "80387",
    "accumulate-outgoing-args",
    "align-stringops",
    "avx256-split-unaligned-load",
    "avx256-split-unaligned-store",
    "branch-cost",
    "cmodel",
    "function-return",
    "hard-float",
    "harden-sls",
    "incoming-stack-boundary",
    "indirect-branch",
    "indirect-branch-cs-prefix",
    "indirect-branch-register",
    "inline-all-stringops",
    "inline-stringops-dynamically",
    "long-double-80",
    "memcpy-strategy",
    "memset-strategy",
    "move-max",
    "omit-leaf-frame-pointer",
    "prefer-vector-width",
    "preferred-stack-boundary",
    "push-args",
    "red-zone",
    "stackrealign",
    "store-max",
    "stringop-strategy",
    "tls-dialect",
    "tls-direct-seg-refs",
    "vzeroupper",
];

/// `-m` flags that make another machine of this one: sizes, alignment,
/// calling conventions, how floating-point numbers are computed.
const M_MEANING: &[&str] = &[
    "16",
    "32",
    "96bit-long-double",
    "align-double",
    "daz-ftz",
    "fentry",
    "general-regs-only",
    "iamcu",
    "long-double-128",
    "long-double-64",
    "ms-bitfields",
    "no-80387",
    "no-fancy-math-387",
    "no-hard-float",
    "no-sse",
    "no-sse2",
    "pc32",
    "pc64",
    "recip",
    "regparm",
    "rtd",
    "soft-float",
    "sseregparm",
    "x32",
];

/// The class of `-m<name>`.
fn machine(name: &str) -> Class {
    let (stem, value) = name.split_once('=').map_or((name, None), |(stem, value)| (stem, Some(value)));
    let bare = stem.strip_prefix("no-").unwrap_or(stem);
    match (stem, value) {
        ("arch" | "tune" | "cpu", Some("native")) => Class::Machine,
        ("arch" | "tune", Some(_)) => Class::Compared,
        ("fpmath", Some("sse")) | ("abi", Some("sysv")) | ("asm", Some("att")) => Class::NoEffect,
        ("fpmath" | "abi" | "asm", _) => Class::Meaning,
        _ if M_MEANING.contains(&stem) => Class::Meaning,
        (_, None) if M_INSTRUCTIONS.contains(&bare) => Class::Compared,
        _ if M_COMPARED.contains(&bare) => Class::Compared,
        _ => Class::Unknown,
    }
}

/// What is wrong with a machine option that the code itself gives a function,
/// as in `target("fpmath=387")`: it is judged as `-m<option>` is.
pub fn machine_objection(option: &str) -> Option<&'static str> {
    match machine(option) {
        Class::Applied | Class::Compared | Class::NoEffect => None,
        Class::Meaning => Some("which can change what it computes, and the model checker does not read it"),
        Class::Machine => Some("which stands for the machine the build runs on, so what it compiles is not fixed"),
        Class::Unknown => Some("which shipm does not know, so what is compiled may not be what a check sees"),
    }
}

/// Programs that run the compiler named after them.
const LAUNCHERS: &[&str] = &["ccache", "sccache", "distcc", "icecc", "buildcache"];

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}

/// The compiler of a compile command and the words after it. A relative path
/// is one in `directory`.
pub fn split_compiler<'a>(words: &'a [String], directory: &str) -> (Option<PathBuf>, &'a [String]) {
    let launched =
        words.len() > 1 && LAUNCHERS.contains(&file_name(Path::new(&words[0]))) && !words[1].starts_with('-');
    let words = &words[usize::from(launched)..];
    let Some((compiler, rest)) = words.split_first() else { return (None, words) };
    let path = Path::new(compiler);
    let path = if compiler.contains('/') { Path::new(directory).join(path) } else { path.to_path_buf() };
    (Some(path), rest)
}

/// Why a check with `cc` says nothing certain about what `compiler` builds,
/// or `None` when they are the same program. One that is not on this machine
/// goes by its name, when it is named without a folder or in one of the
/// system's: a `cc` is taken for gcc then.
pub fn another_compiler(compiler: &Path, cc: &Path) -> Option<String> {
    let Ok(ours) = cc.canonicalize() else { return Some(not_ours(compiler)) };
    let on_path = |name: &Path| {
        let path = env::var_os("PATH")?;
        let mut found = env::split_paths(&path).map(|dir| dir.join(name)).filter(|p| p.is_file());
        found.find_map(|p| p.canonicalize().ok().filter(|real| !LAUNCHERS.contains(&file_name(real))))
    };
    let real = if compiler.is_absolute() {
        // `/usr/lib/ccache/gcc` is a link to ccache, which looks for gcc.
        let real = compiler.canonicalize().ok();
        match real {
            Some(real) if LAUNCHERS.contains(&file_name(&real)) => on_path(Path::new(file_name(compiler))),
            real => real,
        }
    } else {
        on_path(compiler)
    };
    let same = match real {
        Some(real) => real == ours,
        None => {
            let folder = compiler.parent().unwrap_or(Path::new(""));
            let of_system = ["", "/bin", "/usr/bin", "/usr/local/bin", "/usr/lib/ccache"].map(Path::new);
            of_system.contains(&folder) && named_like_gcc(file_name(compiler), file_name(&ours))
        }
    };
    (!same).then(|| not_ours(compiler))
}

/// Whether `name` is what gcc is called on x86-64 Linux, of the version in
/// `ours` (`x86_64-linux-gnu-gcc-13`) when it names one.
fn named_like_gcc(name: &str, ours: &str) -> bool {
    let short = ["x86_64-linux-gnu-", "x86_64-pc-linux-gnu-"].iter().find_map(|p| name.strip_prefix(p));
    match short.unwrap_or(name) {
        "gcc" => true,
        "cc" => short.is_none(),
        other => other.strip_prefix("gcc-").is_some_and(|v| ours.rsplit_once("gcc-").is_some_and(|(_, own)| own == v)),
    }
}

fn not_ours(compiler: &Path) -> String {
    let name: String = file_name(compiler).chars().take(60).collect();
    format!(
        "the build compiles with {name}, which is not the gcc shipm reads the code as: macros, type sizes and the \
         sign of char can differ"
    )
}
