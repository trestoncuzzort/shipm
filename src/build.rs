//! Build information for a source file, and preprocessing it at a revision.
//!
//! Paths in `compile_commands.json` are absolute in the user's own checkout
//! (or relative to a build directory). A check preprocesses each revision in
//! a temporary worktree instead, so paths inside the repository are
//! rewritten relative to the repository root, which the preprocessor then
//! resolves inside the worktree; paths outside the repository stay as they
//! are.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;

use crate::checkouts::{Checkouts, Found};
use crate::flags::{match_flag, split_compiler, Flags, Source, DIR_FLAGS, FILE_FLAGS};
use crate::git::{CheckoutFiles, Repo};
use crate::origin::{read_markers_with, Alias, Origins};
use crate::sandbox::{self, Folder, Job};
use crate::text::{self, without_backtrace};
use crate::tools::Toolchain;

/// How a file is compiled, as far as a check needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildInfo {
    Flags(Flags),
    Missing,
}

/// Flags for `repo_relative`: the database's flags (if it has the file)
/// followed by `cflags`; `Missing` when neither says anything.
pub fn build_info(db: Option<&CompileDb>, cflags: Option<&Cflags>, repo_relative: &str) -> BuildInfo {
    let from_db = db.and_then(|d| d.build_of(repo_relative));
    let extra = cflags.map(|cflags| cflags.0.clone());
    match (from_db, extra) {
        (None, None) => BuildInfo::Missing,
        (Some(mut flags), extra) => {
            flags.extend(extra.unwrap_or_default());
            BuildInfo::Flags(flags)
        }
        (None, Some(extra)) => BuildInfo::Flags(extra),
    }
}

/// The other ways the database compiles a file whose first one is
/// [`build_info`]'s: those that do not come to the same flags.
pub fn other_builds(db: Option<&CompileDb>, cflags: Option<&Cflags>, repo_relative: &str) -> Vec<Flags> {
    let mut builds = db.map(|d| d.builds_of(repo_relative)).unwrap_or_default();
    if let Some(Cflags(extra)) = cflags {
        builds.iter_mut().for_each(|flags| flags.extend(extra.clone()));
    }
    builds.into_iter().skip(1).collect()
}

/// The flags of `--cflags`.
#[derive(Debug, Clone)]
pub struct Cflags(Flags);

impl Cflags {
    /// Reads them as the shell that ran shipm would, with each `@file`
    /// replaced by the words in it, from the current folder. `repo` is the
    /// checkout that is checked.
    pub fn read(cflags: &str, repo: &Path) -> Cflags {
        let words = Words::expand(split_command(cflags), Path::new("."), &Checkouts::beside(repo), None);
        Cflags(words.flags(&words.all, Source::User, repo, &str::to_string))
    }
}

/// The most a compile database may hold. Chromium's has some 500 MB.
const DATABASE_BYTES: u64 = 1 << 30;

/// The most the response files of one command may hold together, and how many
/// may be read. They can name each other, and themselves.
const RESPONSE_BYTES: u64 = 1 << 20;
const RESPONSE_FILES: u32 = 100;

/// The words of a command, each `@file` replaced by the words in that file.
#[derive(Default)]
struct Words {
    all: Vec<String>,
    /// Those from a file that git tracks, with its repository. A pull request
    /// can have written them.
    tracked: Vec<(String, Repo)>,
}

impl Words {
    /// Reads the files relative to `dir`, as gcc reads a response file
    /// (nested ones too, eight deep). A file that cannot be read stays a
    /// word, which is refused as a flag. `within` is the repository that
    /// tracks the file `args` are from.
    fn expand(args: Vec<String>, dir: &Path, checkouts: &Checkouts, within: Option<&Repo>) -> Words {
        let mut reading = Reading { dir, checkouts, bytes: RESPONSE_BYTES, files: RESPONSE_FILES };
        let mut out = Words::default();
        reading.expand(args, 0, within, &mut out);
        out
    }

    /// Reads `words`, some of these, as flags, their paths rewritten by
    /// `rewrite`. gcc reads the folders and headers they name, in the
    /// sandbox, and quotes them in its errors. So a file git tracks can name
    /// only what git tracks too, not a private file beside the sources or
    /// elsewhere on this machine. Relative paths start at `root`.
    fn flags(&self, words: &[String], source: Source, root: &Path, rewrite: &dyn Fn(&str) -> String) -> Flags {
        let refused = OnceCell::new();
        let mut flags = Flags::read(words, source, &|path| {
            let rewritten = rewrite(path);
            let named = self.tracked.iter().find(|(word, _)| word.ends_with(path));
            if named.is_some_and(|(_, repo)| !may_name(repo, root, &rewritten)) {
                let _ = refused.set(format!(
                    "a file of flags that git tracks names {path}, which git does not track, and shipm does not read it"
                ));
            }
            rewritten
        });
        flags.refused = flags.refused.or(refused.into_inner());
        flags
    }
}

/// Whether a file that `repo` tracks may have gcc read `path`.
fn may_name(repo: &Repo, root: &Path, path: &str) -> bool {
    let whole = join_norm(&root.to_string_lossy(), path);
    let climbs = Path::new(path).components().any(|c| c == Component::ParentDir);
    Path::new(&whole).starts_with("/usr") || !climbs && repo.tracks(Path::new(&whole))
}

struct Reading<'a> {
    dir: &'a Path,
    checkouts: &'a Checkouts,
    /// What may still be read.
    bytes: u64,
    files: u32,
}

impl Reading<'_> {
    fn file(&mut self, name: &str, within: Option<&Repo>) -> Option<(String, Option<Repo>)> {
        self.files = self.files.checked_sub(1)?;
        let Found { bytes, repo } = self.checkouts.read(&self.dir.join(name), self.bytes, within).ok()?;
        self.bytes -= bytes.len() as u64;
        Some((String::from_utf8(bytes).ok()?, repo))
    }

    fn expand(&mut self, args: Vec<String>, depth: u32, within: Option<&Repo>, out: &mut Words) {
        for arg in args {
            match arg.strip_prefix('@').filter(|_| depth < 8).and_then(|name| self.file(name, within)) {
                Some((text, repo)) => self.expand(split_command(&text), depth + 1, repo.as_ref(), out),
                None => {
                    out.tracked.extend(within.map(|repo| (arg.clone(), repo.clone())));
                    out.all.push(arg);
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct RawEntry {
    directory: String,
    file: String,
    command: Option<String>,
    arguments: Option<Vec<String>>,
}

#[derive(Debug)]
struct Entry {
    /// Repository-relative path of the source file, `/`-separated.
    file: String,
    directory: String,
    args: Vec<String>,
    /// [`CompileDb::flags_of`], once it was asked for.
    flags: OnceCell<Flags>,
}

#[derive(Debug)]
pub struct CompileDb {
    root: String,
    entries: Vec<Entry>,
    checkouts: Checkouts,
    /// The repository that tracks the database itself.
    repo: Option<Repo>,
}

impl CompileDb {
    /// Reads a `compile_commands.json`. `repo_root` is the checkout its paths
    /// refer to.
    pub fn load(path: &Path, repo_root: &Path) -> Result<CompileDb> {
        let checkouts = Checkouts::beside(repo_root);
        let Found { bytes, repo } = checkouts.read(path, DATABASE_BYTES, None)?;
        let raw: Vec<RawEntry> =
            serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
        let root = posix(&repo_root.to_string_lossy());
        let entries = raw
            .into_iter()
            .map(|e| {
                let args = match (e.arguments, e.command) {
                    (Some(a), _) => a,
                    (None, Some(c)) => split_command(&c),
                    (None, None) => Vec::new(),
                };
                let directory = posix(&e.directory);
                let abs = join_norm(&directory, &posix(&e.file));
                Entry { file: relative_to(&root, &abs).unwrap_or(abs), directory, args, flags: OnceCell::new() }
            })
            .collect();
        Ok(CompileDb { root, entries, checkouts, repo })
    }

    /// The flags both versions of a file are preprocessed with, or `None` if
    /// the database does not compile it: [`Flags::applied`].
    pub fn flags_for(&self, repo_relative: &str) -> Option<Vec<String>> {
        self.build_of(repo_relative).map(|flags| flags.applied)
    }

    /// How the database compiles a file, or `None` if it does not. When it
    /// lists a file more than once, this is the first entry.
    pub fn build_of(&self, repo_relative: &str) -> Option<Flags> {
        self.entries.iter().find(|e| e.file == repo_relative).map(|e| self.flags_of(e))
    }

    /// Every way the database compiles a file, in its order: a program and a
    /// library can hold the same file, each with flags of its own.
    fn builds_of(&self, repo_relative: &str) -> Vec<Flags> {
        let mut builds: Vec<Flags> = Vec::new();
        for flags in self.entries.iter().filter(|e| e.file == repo_relative).map(|e| self.flags_of(e)) {
            if !builds.contains(&flags) {
                builds.push(flags);
            }
        }
        builds
    }

    fn flags_of(&self, entry: &Entry) -> Flags {
        let read = || {
            // A response file is read from the folder the build ran in.
            let dir = Path::new(&entry.directory);
            let all = Words::expand(entry.args.clone(), dir, &self.checkouts, self.repo.as_ref());
            let (compiler, words) = split_compiler(&all.all, &entry.directory);
            let rewrite = |path: &str| self.rewrite(&entry.directory, path);
            Flags { compiler, ..all.flags(words, Source::Build, Path::new(&self.root), &rewrite) }
        };
        entry.flags.get_or_init(read).clone()
    }

    /// A path from the database, made repository-relative when it lies
    /// inside the repository.
    fn rewrite(&self, directory: &str, path: &str) -> String {
        let abs = join_norm(directory, &posix(path));
        relative_to(&self.root, &abs).unwrap_or(abs)
    }
}

/// The user's checkout, as preprocessing may read from it: headers the
/// build generated, which a fresh worktree lacks (see [`crate::generated`]).
#[derive(Debug, Clone, Copy)]
pub struct Checkout<'a> {
    pub root: &'a Path,
    pub files: &'a CheckoutFiles,
    /// The folders the base revision has files in: see [`folders_of`]. Which
    /// ones the checkout has can be the pull request's choice.
    pub base_folders: &'a BTreeSet<String>,
    /// Asked whose the links on the way to a folder are.
    pub checkouts: &'a Checkouts,
}

/// A unit after preprocessing: its code, and where each line of it came
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preprocessed {
    pub text: String,
    pub origins: Origins,
}

/// How much a preprocessed unit may print. The largest real ones are a few
/// megabytes; a macro that expands to itself many times over is not.
const PREPROCESSED_CAP: usize = 64 << 20;

/// The values that are not the same in a check and in a real build, and
/// which of them a preprocessing run uses. The check reads
/// [`Values::Checked`]; the others exist to be compared with it (see
/// [`crate::probe`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Values {
    /// `__LINE__` is 0 and the date and time are fixed, in both versions: a
    /// pull request that moves a logging call (`log(__FILE__, __LINE__)`), or
    /// a check that reaches the second version a second later, changes no
    /// behaviour.
    Checked,
    /// Every one of them different: the real `__LINE__`, `@1`, `@2` and `@3`
    /// for the date and time, the full path for `__FILE__`, and `__NO_CTYPE`
    /// defined everywhere but in `ctype.h`, where the check defines it.
    Other,
    /// As checked, but for `__FILE__`.
    OtherPath,
    /// As checked, but for `ctype.h`.
    OtherCtype,
}

/// The date and time macros, with the value each has in a check and the one
/// it has in [`Values::Other`]. No macro can be named `@1`, so the code
/// cannot turn it back into the first value, and it is an error wherever a
/// directive reads it (`#if __has_include(__DATE__)`).
pub const TIME_MACROS: [(&str, &str, &str); 3] = [
    ("__DATE__", "\"Jan  1 1970\"", "@1"),
    ("__TIME__", "\"00:00:00\"", "@2"),
    ("__TIMESTAMP__", "\"Thu Jan  1 00:00:00 1970\"", "@3"),
];

/// Runs the preprocessor (`<cc> -E`) on `file` inside the sandbox, under the
/// tools' memory cap, with the worktree (read only) as the working
/// directory, so repository-relative paths in `flags` resolve inside it. The
/// sandbox holds the worktree, the folders and files the flags name outside
/// the repository, and a copy of the headers in `checkout` that the build
/// generated: every relative header directory is also
/// searched there, after all others, and a relative forced include missing
/// from the worktree is read from there. A header the code under check
/// names anywhere else is not there to read.
pub fn preprocess(
    tc: &Toolchain,
    worktree: &Path,
    file: &str,
    flags: &[String],
    checkout: Option<Checkout>,
    timeout: Duration,
) -> Result<Preprocessed> {
    preprocess_with(tc, worktree, file, flags, checkout, timeout, Values::Checked)
}

/// [`preprocess`], with `values` for what a check and a real build disagree on.
pub fn preprocess_with(
    tc: &Toolchain,
    worktree: &Path,
    file: &str,
    flags: &[String],
    checkout: Option<Checkout>,
    timeout: Duration,
    values: Values,
) -> Result<Preprocessed> {
    Preprocessor { tc, worktree, file, flags, checkout, timeout }.read(values)
}

/// One file to preprocess, as [`preprocess`] takes it.
#[derive(Debug, Clone, Copy)]
pub struct Preprocessor<'a> {
    pub tc: &'a Toolchain,
    pub worktree: &'a Path,
    pub file: &'a str,
    pub flags: &'a [String],
    pub checkout: Option<Checkout<'a>>,
    pub timeout: Duration,
}

/// Compiles instead of preprocessing, and prints the assembly with every
/// function in it, and each function as the parser read it: gcc leaves an
/// inline function out of the assembly.
const COMPILE: &[&str] = &[
    "-S",
    "-o",
    "-",
    "-fdump-tree-original-nouid=stdout",
    "-fkeep-static-functions",
    "-fkeep-inline-functions",
    "-fno-lto",
    "-frandom-seed=0",
];

/// What a run of the preprocessor printed, line markers included.
#[derive(Debug, Clone)]
pub struct Printed {
    pub text: String,
    pub aliases: Vec<Alias>,
    /// The flags that give `__FILE__` its value.
    file_names: Vec<String>,
}

impl Printed {
    pub fn unit(&self) -> Preprocessed {
        let (text, origins) = read_markers_with(&self.text, &self.aliases);
        Preprocessed { text, origins }
    }

    /// Another text from the same files.
    pub fn with_text(&self, text: String) -> Printed {
        Printed { text, ..self.clone() }
    }
}

impl Preprocessor<'_> {
    pub fn read(&self, values: Values) -> Result<Preprocessed> {
        Ok(self.run(values, &[])?.unit())
    }

    /// The unit under [`Values::Other`] and with `extra` flags too, and every
    /// macro definition where it is made (`-dD`).
    pub fn with_definitions(&self, extra: &[String]) -> Result<Printed> {
        self.run(Values::Other, &[extra, &["-dD".to_string()]].concat())
    }

    /// The same unit as `-fdirectives-only` leaves it: the
    /// directives are done and no macro is expanded. [`Preprocessor::expand`]
    /// does the rest.
    pub fn directives_only(&self, extra: &[String]) -> Result<Printed> {
        self.run(Values::Other, &[extra, &["-fdirectives-only".to_string()]].concat())
    }

    /// Expands the macros in what [`Preprocessor::directives_only`] printed.
    pub fn expand(&self, printed: &Printed) -> Result<Preprocessed> {
        let folder = tempfile::Builder::new().prefix("shipm-expand-").tempdir().context("making a folder")?;
        std::fs::write(folder.path().join("unit.c"), &printed.text).context("writing a unit")?;
        let mut argv = vec![self.tc.cc.to_string_lossy().into_owned()];
        argv.extend(["-E", "-w", "-fpreprocessed", "-fdirectives-only"].map(String::from));
        let dialect = |f: &&String| f.starts_with("-std=") || matches!(f.as_str(), "-ansi" | "-trigraphs");
        argv.extend(self.flags.iter().filter(dialect).chain(&printed.file_names).cloned());
        argv.extend(["-x", "c", "unit.c"].map(String::from));
        let text = self.output(&argv, folder.path(), [&[], &[]], &|said| said)?;
        Ok(printed.with_text(text).unit())
    }

    /// Whether the unit, preprocessed and then compiled, is the program that
    /// gcc makes of it in one go with the build's `compared` flags. A pragma
    /// that sets options tells them apart: it changes gcc's macros in one go,
    /// and not when gcc only preprocesses.
    pub fn is_what_is_compiled(&self, compared: &[String]) -> Result<bool> {
        let folder = tempfile::Builder::new().prefix("shipm-compile-").tempdir().context("making a folder")?;
        let in_steps = || -> Result<String> {
            let printed = self.run(Values::Checked, compared)?;
            std::fs::write(folder.path().join("unit.c"), &printed.text).context("writing a unit")?;
            let mut argv = vec![self.tc.cc.to_string_lossy().into_owned()];
            argv.extend(compared.iter().cloned());
            argv.extend(COMPILE.iter().map(|a| a.to_string()));
            argv.push("-fpreprocessed".into());
            let dialect = |f: &&String| f.starts_with("-std=") || matches!(f.as_str(), "-ansi" | "-trigraphs");
            argv.extend(self.flags.iter().filter(dialect).cloned());
            argv.extend(["-x", "c", "unit.c"].map(String::from));
            self.output(&argv, folder.path(), [&[], &[]], &|said| said)
        };
        let (at_once, in_steps) = std::thread::scope(|scope| {
            let at_once = scope.spawn(|| self.run_as(COMPILE, Values::Checked, compared));
            let in_steps = in_steps();
            (at_once.join(), in_steps)
        });
        let at_once = at_once.map_err(|_| anyhow!("preprocessing stopped"))?;
        // Code that only one of the two ways compiles is not the same code.
        let (Ok(at_once), Ok(in_steps)) = (at_once, in_steps) else { return Ok(false) };
        // Each names the file it was given.
        let program = |text: &str| -> Vec<String> {
            text.lines().filter(|l| !l.trim_start().starts_with(".file")).map(String::from).collect()
        };
        Ok(program(&at_once.text) == program(&in_steps))
    }

    fn run(&self, values: Values, extra: &[String]) -> Result<Printed> {
        self.run_as(&["-E"], values, extra)
    }

    /// Runs gcc on the file with the arguments that say what to do with it.
    fn run_as(&self, task: &[&str], values: Values, extra: &[String]) -> Result<Printed> {
        let Preprocessor { worktree, file, flags, checkout, .. } = *self;
        // Its name is random and long: see [`Alias`].
        let own = tempfile::Builder::new()
            .prefix("shipm-headers-")
            .rand_bytes(20)
            .tempdir()
            .context("making a folder for header folders")?;
        let other_ctype = matches!(values, Values::Other | Values::OtherCtype);
        let wrapper = own.path().join("shipm");
        std::fs::create_dir(&wrapper).context("making a folder for ctype.h")?;
        std::fs::write(wrapper.join("ctype.h"), ctype_wrapper(other_ctype)).context("writing ctype.h")?;

        let flags = checkout.map_or(Ok(flags.to_vec()), |c| checkout_relative(flags, &c))?;
        let headers = checkout.map(|c| c.checkouts.generated.copy(&named_in_checkout(&flags, worktree), &c));
        let headers = headers.transpose()?;
        let mut args = extra.to_vec();
        args.extend(preprocess_args(worktree, file, &flags, headers.as_deref(), values));
        let root = checkout.map_or(worktree, |c| c.root);
        let own_checkouts = Checkouts::beside(worktree);
        let checkouts = checkout.map_or(&own_checkouts, |c| c.checkouts);
        let mut reads: Vec<PathBuf> = sandbox_reads(&args, worktree, root, checkouts)?;
        reads.retain(|read| headers.as_ref().is_none_or(|headers| !read.starts_with(headers)));
        let closed = checkouts.clones.in_folders(&reads, root)?;
        reads.push(own.path().to_path_buf());
        reads.extend(headers.clone());
        let mut aliases = alias_system_folders(&mut args, system_folders(&self.tc.cc)?, own.path(), root, values)?;
        args.insert(0, format!("-I{}", wrapper.display()));
        aliases.push(Alias { name: wrapper.display().to_string(), real: "<shipm>".into() });

        // gcc is to name the copied headers as the checkout does.
        let copied = headers.as_ref().map(|headers| (headers.display().to_string(), root.display().to_string()));
        if let Some((copy, root)) = &copied {
            let slash = if matches!(values, Values::Other | Values::OtherPath) { "/" } else { "" };
            args.insert(args.len() - 1, format!("-fmacro-prefix-map={copy}={slash}{root}"));
        }
        let uncopied = |text: String| match &copied {
            Some((copy, root)) if text.contains(copy.as_str()) => text.replace(copy, root),
            _ => text,
        };

        let mut argv = vec![self.tc.cc.to_string_lossy().into_owned()];
        if let Some(at) = args.iter().position(|a| a == "-E") {
            args.splice(at..=at, task.iter().map(|a| a.to_string()));
        }
        let file_names = args.iter().filter(|a| a.starts_with("-fmacro-prefix-map=")).cloned().collect();
        argv.extend(args);
        let text = self.output(&argv, worktree, [&reads, &closed], &|mut said| {
            for alias in &aliases {
                said = said.replace(&alias.name, &alias.real);
            }
            uncopied(said)
        })?;
        Ok(Printed { text: uncopied(text), aliases, file_names })
    }

    /// What `argv` prints in the sandbox, which is given `reads` but for what
    /// is `closed` in them; `names` puts the real names into an error message.
    fn output(
        &self,
        argv: &[String],
        folder: &Path,
        [reads, closed]: [&[PathBuf]; 2],
        names: &dyn Fn(String) -> String,
    ) -> Result<String> {
        let (file, timeout) = (self.file, self.timeout);
        let done = sandbox::run(
            self.tc,
            &Job {
                argv,
                folder: Folder::ReadOnly(folder),
                read_only: reads,
                closed,
                timeout,
                memory_bytes: Some(sandbox::TOOL_MEMORY_CAP_BYTES),
                output_bytes: PREPROCESSED_CAP,
                ..Job::default()
            },
        )?;
        if done.timed_out {
            bail!("preprocessing {file} took longer than {} s", timeout.as_secs());
        }
        if !done.output.status.success() {
            let said = names(first_lines(&done.output.stderr));
            // A file the flags name comes without the headers beside it.
            let alone = reads.iter().any(|read| read.is_file());
            let hint = if alone && said.contains("No such file or directory") {
                "\n(of a header the build names by its file, the folder is not there to read unless -I names it)"
            } else {
                ""
            };
            bail!("preprocessing {file} failed: {said}{hint}");
        }
        if done.truncated {
            bail!("preprocessing {file} gave more than {} MB", PREPROCESSED_CAP >> 20);
        }
        text::unit(&done.output.stdout).with_context(|| format!("preprocessing {file}"))
    }
}

/// The folders `cc` searches for `#include <...>` when no flag names one, in
/// order. Asked once for each compiler.
pub(crate) fn system_folders(cc: &Path) -> Result<Vec<String>> {
    static KNOWN: Mutex<BTreeMap<PathBuf, Vec<String>>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(folders) = known.get(cc) {
        return Ok(folders.clone());
    }
    let out = Command::new(cc)
        .args(["-E", "-v", "-x", "c", "/dev/null"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("asking {} for its header folders", cc.display()))?;
    let said = String::from_utf8_lossy(&out.stderr);
    let folders: Vec<String> = said
        .lines()
        .skip_while(|l| !l.starts_with("#include <...>"))
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .map(|l| posix(l.trim()))
        .collect();
    known.insert(cc.to_path_buf(), folders.clone());
    Ok(folders)
}

#[cfg(unix)]
pub(crate) fn link(real: &Path, name: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(real, name)
}

/// The sandbox only runs on Linux.
#[cfg(not(unix))]
pub(crate) fn link(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Makes gcc reach the compiler's own header folders, and the folders under
/// `/usr` that `args` name, through links in `own`: a file read through one
/// is certain to lie outside the repository, whatever its line markers say
/// and whether or not `-isystem` calls it a system header. Any other folder
/// keeps its name and counts as the repository's; one beside it may hold
/// what its build generated.
fn alias_system_folders(
    args: &mut Vec<String>,
    folders: Vec<String>,
    own: &Path,
    root: &Path,
    values: Values,
) -> Result<Vec<Alias>> {
    let mut aliases: Vec<Alias> = Vec::new();
    let mut alias = |real: &str| -> Result<String> {
        if let Some(known) = aliases.iter().find(|a| a.real == real) {
            return Ok(known.name.clone());
        }
        let name = own.join(aliases.len().to_string());
        link(Path::new(real), &name).context("linking a header folder")?;
        let name = name.display().to_string();
        aliases.push(Alias { name: name.clone(), real: real.to_string() });
        Ok(name)
    };
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let is_system = |dir: &str| {
        dir.starts_with('/')
            && Path::new(dir).canonicalize().is_ok_and(|real| real.starts_with("/usr") && !real.starts_with(&root))
    };
    let mut takes_folder = false;
    for arg in args.iter_mut() {
        if std::mem::replace(&mut takes_folder, DIR_FLAGS.contains(&arg.as_str())) {
            if is_system(arg) {
                *arg = alias(arg)?;
            }
        } else if let Some(dir) = arg.strip_prefix("-I").filter(|dir| is_system(dir)) {
            *arg = format!("-I{}", alias(dir)?);
        }
    }
    let mut first = vec!["-fno-canonical-system-headers".to_string()];
    if !folders.is_empty() && !args.iter().any(|a| a == "-nostdinc") {
        first.push("-nostdinc".into());
        // gcc searches them after every -isystem, in this order.
        let file = args.pop();
        for folder in folders.iter().filter(|f| Path::new(f).is_dir()) {
            args.extend(["-isystem".to_string(), alias(folder)?]);
        }
        args.extend(file);
    }
    // The later of two maps is tried first, so these win over the others.
    let slash = if matches!(values, Values::Other | Values::OtherPath) { "/" } else { "" };
    let file = args.pop();
    args.extend(aliases.iter().map(|a| format!("-fmacro-prefix-map={}={slash}{}", a.name, a.real)));
    args.extend(file);
    args.splice(0..0, first);
    Ok(aliases)
}

/// The `ctype.h` that is found before the system's, and includes it.
///
/// glibc's ctype macros (`isprint`, `tolower`...) read a locale table through
/// a pointer that `__ctype_b_loc()` returns, which no stand-in can answer; as
/// calls, CBMC models them and the replay links the C library's own, with the
/// same results. `__NO_CTYPE` turns the macros off. It is defined only while
/// the system's header is read, and each macro glibc would have defined is
/// defined again as a call to the function it names, so code that asks for
/// either finds what a real build has.
///
/// With `other`, everything code could notice is the other way round:
/// `__NO_CTYPE` is defined everywhere else but not in the system's header
/// (nor in a header of the pull request that it includes), and the macros
/// expand to a text with an `@` in it.
fn ctype_wrapper(other: bool) -> String {
    // The condition under which glibc defines each group of macros.
    const MACROS: [(&str, &[&str]); 5] = [
        (
            "1",
            &[
                "isalnum", "isalpha", "iscntrl", "isdigit", "islower", "isgraph", "isprint", "ispunct", "isspace",
                "isupper", "isxdigit",
            ],
        ),
        ("defined __USE_ISOC99", &["isblank"]),
        ("defined __OPTIMIZE__", &["tolower", "toupper"]),
        ("defined __USE_MISC || defined __USE_XOPEN", &["isascii", "toascii", "_tolower", "_toupper"]),
        (
            "defined __USE_XOPEN2K8",
            &[
                "isalnum_l",
                "isalpha_l",
                "iscntrl_l",
                "isdigit_l",
                "islower_l",
                "isgraph_l",
                "isprint_l",
                "ispunct_l",
                "isspace_l",
                "isupper_l",
                "isxdigit_l",
                "isblank_l",
            ],
        ),
    ];
    let mut macros = String::from("#ifdef __isctype\n");
    for (condition, names) in MACROS {
        macros.push_str(&format!("#if {condition}\n"));
        for name in names {
            let (params, mark) = (if name.ends_with("_l") { "c, l" } else { "c" }, if other { "@" } else { "" });
            macros.push_str(&format!("#undef {name}\n#define {name}({params}) {name}{mark}({params})\n"));
        }
        macros.push_str("#endif\n");
    }
    macros.push_str("#endif\n");
    // Read a second time, the system's header does nothing, and must not
    // bring back a macro the code has replaced since.
    let first = if other {
        // Without __NO_CTYPE an optimizing build gets inline bodies too.
        format!(
            "#undef __NO_CTYPE\n#if __has_include(<features.h>)\n#include <features.h>\n#endif\n\
             #ifdef __USE_EXTERN_INLINES\n#undef __USE_EXTERN_INLINES\n#include_next <ctype.h>\n\
             #define __USE_EXTERN_INLINES 1\n#else\n#include_next <ctype.h>\n#endif\n\
             #define __NO_CTYPE 1\n{macros}"
        )
    } else {
        format!(
            "#ifdef __NO_CTYPE\n#include_next <ctype.h>\n#else\n#define __NO_CTYPE 1\n#include_next <ctype.h>\n\
             #undef __NO_CTYPE\n{macros}#endif\n"
        )
    };
    format!("#ifdef _CTYPE_H\n#include_next <ctype.h>\n#else\n{first}#endif\n")
}

/// The first lines of a compiler's error output.
pub fn first_lines(stderr: &[u8]) -> String {
    let stderr = without_backtrace(&String::from_utf8_lossy(stderr));
    stderr.lines().take(8).collect::<Vec<_>>().join("\n")
}

/// The compiler arguments (after the compiler itself) that preprocess
/// `file` with `flags` and `values`, to be run with `worktree` as the current
/// folder.
pub fn preprocess_args(
    worktree: &Path,
    file: &str,
    flags: &[String],
    fallback_root: Option<&Path>,
    values: Values,
) -> Vec<String> {
    // `-w` keeps the warning gcc gives for redefining its own macros out of
    // error messages.
    let mut args: Vec<String> = vec!["-E".into(), "-w".into()];
    if values != Values::Other {
        args.push("-D__LINE__=0".into());
    }
    for (name, checked, other) in TIME_MACROS {
        args.push(format!("-D{name}={}", if values == Values::Other { other } else { checked }));
    }
    if matches!(values, Values::Other | Values::OtherCtype) {
        args.push("-D__NO_CTYPE=1".into());
    }
    let mut late_dirs: Vec<String> = Vec::new();
    let mut iter = flags.iter();
    while let Some(flag) = iter.next() {
        if let Some(dir) = flag.strip_prefix("-I") {
            args.push(flag.clone());
            late_dirs.push(dir.to_string());
        } else if DIR_FLAGS.contains(&flag.as_str()) {
            let Some(dir) = iter.next() else { break };
            args.push(flag.clone());
            args.push(dir.clone());
            late_dirs.push(dir.clone());
        } else if FILE_FLAGS.contains(&flag.as_str()) {
            let Some(path) = iter.next() else { break };
            args.push(flag.clone());
            args.push(match fallback_root {
                Some(root) if is_relative(path) && !worktree.join(path).exists() => {
                    root.join(path).display().to_string()
                }
                _ => path.clone(),
            });
        } else {
            args.push(flag.clone());
        }
    }
    if let Some(root) = fallback_root {
        for dir in late_dirs.iter().filter(|d| is_relative(d)) {
            args.push("-idirafter".into());
            args.push(root.join(dir).display().to_string());
        }
    }
    if matches!(values, Values::Other | Values::OtherPath) {
        // The later of two maps is tried first: `/usr/x.h` becomes
        // `//usr/x.h`, the same file, and `inc/x.h` gets the worktree's path.
        args.push(format!("-fmacro-prefix-map=={}/", worktree.display()));
        args.push("-fmacro-prefix-map=/=//".into());
        args.push(worktree.join(file).display().to_string());
    } else {
        // gcc reads `-Dx.c` as an option and `@x.c` as a file of options, and
        // a pull request names its files.
        args.push(if file.starts_with(['-', '@']) { format!("./{file}") } else { file.to_string() });
    }
    args
}

/// `flags` with each header folder and forced include inside the repository
/// at `root` written repository-relative, as the database's paths are, so it
/// is read in the worktree of the revision being checked rather than in the
/// user's checkout as it stands. `-I` comes out joined, the longer flags as
/// two words.
pub fn repo_relative(flags: &[String], root: &Path) -> Vec<String> {
    let root = posix(&root.to_string_lossy());
    let mut out = Vec::new();
    let mut args = flags.iter();
    while let Some(arg) = args.next() {
        match match_flag(arg, DIR_FLAGS, &mut args).or_else(|| match_flag(arg, FILE_FLAGS, &mut args)) {
            Some((flag, value)) => {
                let path = if is_relative(&value) {
                    value
                } else {
                    let abs = join_norm("", &posix(&value));
                    relative_to(&root, &abs).unwrap_or(abs)
                };
                if flag == "-I" {
                    out.push(format!("-I{path}"));
                } else {
                    out.push(flag.to_string());
                    out.push(path);
                }
            }
            None => out.push(arg.clone()),
        }
    }
    out
}

/// Endings of C and C++ header files.
const HEADER_ENDINGS: &[&str] = &[".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".def", ".ipp", ".tcc", ".tpp"];

/// Whether a path names a header file by its ending (dot files aside).
pub fn is_header(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    !name.starts_with('.') && HEADER_ENDINGS.iter().any(|e| name.ends_with(e))
}

/// Every folder that holds one of `files` (`/`-separated), at any depth, the
/// outermost one as "".
pub fn folders_of<'a>(files: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let mut folders = BTreeSet::new();
    for file in files {
        let mut at = file;
        while let Some((parent, _)) = at.rsplit_once('/') {
            if !folders.insert(parent.to_string()) {
                break;
            }
            at = parent;
        }
        folders.insert(String::new());
    }
    folders
}

/// `flags`, from [`repo_relative`], with what lies in the checkout under
/// another name (a link outside it leads there) named as in the checkout.
/// A link that git tracks on the way is an error, wherever it leads (see
/// [`Checkouts::lead`]).
fn checkout_relative(flags: &[String], checkout: &Checkout) -> Result<Vec<String>> {
    let real_root = checkout.root.canonicalize().unwrap_or_else(|_| checkout.root.to_path_buf());
    let mut out = Vec::new();
    let mut is_path = false;
    for flag in flags {
        let named = std::mem::replace(&mut is_path, takes_path(flag));
        let (option, path) = match flag.strip_prefix("-I") {
            Some(path) if !named => ("-I", path),
            _ => ("", flag.as_str()),
        };
        let is_ours = (named || option == "-I") && path.starts_with('/') && !path.starts_with("/usr");
        if !is_ours || !Path::new(path).exists() {
            out.push(flag.clone());
            continue;
        }
        let real = checkout.checkouts.lead(Path::new(path), &real_root)?;
        out.push(match real.strip_prefix(&real_root) {
            Ok(inside) if inside.as_os_str().is_empty() => format!("{option}."),
            Ok(inside) => format!("{option}{}", inside.display()),
            Err(_) => flag.clone(),
        });
    }
    Ok(out)
}

/// Whether the word after `flag` is a folder or a file gcc reads.
fn takes_path(flag: &str) -> bool {
    DIR_FLAGS.contains(&flag) || FILE_FLAGS.contains(&flag)
}

/// The paths `flags` name in the checkout, for headers that are not in the
/// `worktree`: every folder, and each file that is missing there.
fn named_in_checkout(flags: &[String], worktree: &Path) -> Vec<String> {
    let mut named = Vec::new();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        let path = match flag.strip_prefix("-I") {
            Some(path) => Some(path),
            None if takes_path(flag) => flags.next().map(String::as_str),
            None => None,
        };
        let is_missing = |path: &&str| !FILE_FLAGS.contains(&flag.as_str()) || !worktree.join(path).exists();
        named.extend(path.filter(|path| is_relative(path)).filter(is_missing).map(str::to_string));
    }
    named
}

/// What the preprocessing sandbox reads besides the system's folders, the
/// worktree and the headers copied from the user's checkout (see
/// [`crate::generated`]), for the arguments [`preprocess_args`] gave: the
/// folders and files they name outside the repository (a library's headers; a
/// file comes alone, without its folder). Never a folder of the checkout at
/// `root`, or one that holds it. A `.git` in a folder is closed (see
/// [`crate::clones`]), and a link that git tracks on the way to one is an
/// error, wherever it leads (see [`Checkouts::lead`]).
pub fn sandbox_reads(args: &[String], worktree: &Path, root: &Path, checkouts: &Checkouts) -> Result<Vec<PathBuf>> {
    let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut reads = BTreeSet::new();
    for arg in args {
        let text = ["-I", "-isystem", "-iquote", "-idirafter", "-specs=", "--specs="]
            .iter()
            .find_map(|flag| arg.strip_prefix(flag).filter(|rest| rest.starts_with('/')))
            .unwrap_or(arg);
        let path = Path::new(text);
        if !text.starts_with('/')
            || !path.exists()
            || path == Path::new("/")
            || path.starts_with("/usr")
            || path.starts_with(worktree)
        {
            continue;
        }
        let real = checkouts.lead(path, &real_root)?;
        let is_outside = !root.starts_with(path) && !real_root.starts_with(&real) && !real.starts_with(&real_root);
        // Of the checkout, only a file the user's flags name, such as `-specs=`.
        let is_named_file = path.is_file() && !real.components().any(|c| c.as_os_str() == ".git");
        if is_outside || is_named_file {
            reads.insert(path.to_path_buf());
        }
    }
    Ok(reads.into_iter().collect())
}

/// Splits a shell command line into words, reading quotes and backslashes
/// as a POSIX shell does (no expansion).
pub fn split_command(cmd: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => cur.push(e),
                            Some(other) => {
                                cur.push('\\');
                                cur.push(other);
                            }
                            None => cur.push('\\'),
                        },
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(e) = chars.next() {
                    cur.push(e);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            _ => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

fn posix(p: &str) -> String {
    p.replace('\\', "/")
}

fn is_relative(p: &str) -> bool {
    !(p.starts_with('/') || p.as_bytes().get(1) == Some(&b':'))
}

/// Joins `p` onto `dir` (unless `p` is absolute) and removes `.` and `..`
/// segments, without looking at the file system.
pub(crate) fn join_norm(dir: &str, p: &str) -> String {
    let joined = if is_relative(p) { format!("{dir}/{p}") } else { p.to_string() };
    let absolute = joined.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let body = parts.join("/");
    if absolute {
        format!("/{body}")
    } else {
        body
    }
}

fn relative_to(root: &str, abs: &str) -> Option<String> {
    let root = root.trim_end_matches('/');
    let rest = abs.strip_prefix(root)?;
    if rest.is_empty() {
        Some(".".into())
    } else {
        rest.strip_prefix('/').map(str::to_string)
    }
}
