//! A thin wrapper over the `git` command line.
//!
//! git reads the commits of a stranger here, outside the sandbox, and a
//! user's configuration can have it start programs while it does: hooks,
//! filters, a file system monitor. Where such a setting names a path inside
//! the repository (`core.hooksPath=.husky`), the program is the pull
//! request's own. So every git command goes through [`Git`], which turns
//! them all off.
//!
//! The commits themselves can keep git busy: twelve nested trees of ten
//! entries each are a few kilobytes, and stand for 10^12 files. So every
//! command also has a time cap, what is left of the run's, and a memory cap.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::model::ChangeStatus;
use crate::tools::{self, run_with_input};

/// Settings every git command gets, whatever the user's configuration says.
const SETTINGS: &[&str] = &[
    // The same output everywhere: prefixes, quoting, colour.
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "core.quotePath=false",
    "color.ui=false",
    // Lines end as git stores them, unless an attributes file says otherwise.
    "core.autocrlf=false",
    "core.eol=lf",
    // No program started: writing an index runs `post-index-change`, moving
    // a ref `reference-transaction`, and reading an index asks the monitor.
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    // A file is taken for unchanged only when nothing of it differs: a
    // `configure` can write one with `cp -p`.
    "core.trustctime=true",
    "core.checkStat=default",
    // A checkout stays out of the submodules a pull request names.
    "submodule.recurse=false",
];

/// What every `git diff` that lists changed paths is given. A project's
/// `.gitmodules` can tell git's diff to pass over a submodule (`ignore =
/// all`), and its changed pointer would then be no changed path at all.
const LISTING: &[&str] = &["--no-ext-diff", "--ignore-submodules=none"];

/// Environment variables that hold the values `--config-env` reads.
const EMPTY: (&str, &str) = ("SHIPM_GIT_EMPTY", "");
const FALSE: (&str, &str) = ("SHIPM_GIT_FALSE", "false");

/// The most that is read of the commit of a checkout, to tell which of its
/// files were changed. A file past it counts as changed.
const COMPARED_BYTES: u64 = 64 << 20;

/// The longest name of a file or folder a Linux file system takes, and the
/// longest path, in bytes.
const NAME_BYTES: usize = 255;
const PATH_BYTES: usize = 4096;

/// The run cap of `shipm check` when nobody names another.
const DEFAULT_CAP: Duration = Duration::from_secs(600);

/// What a command that reads one file, lists the checkout or makes one gets when less of
/// the run cap is left. Files are still read after it, to name the functions
/// that were not compared, and that is no reason to end without a receipt.
const LEAST: Duration = Duration::from_secs(10);

/// What git may take to forget a checkout, whatever is left.
const CLEANUP_CAP: Duration = Duration::from_secs(10);

/// The most git may print. A path is some hundred bytes, so this is a list
/// of more than a million files.
const OUTPUT_BYTES: usize = 256 << 20;

/// git's memory cap. It keeps every changed path in memory, and a list
/// without end would use up the machine's long before the time cap. Files
/// git maps, such as its packs, do not count.
#[cfg(target_os = "linux")]
const MEMORY_BYTES: u64 = 2 << 30;

/// The most the index file of a revision may take, which is read for its
/// attributes: that of a million files is some 100 MB.
const INDEX_BYTES: u64 = 256 << 20;

/// The time a run gives git, shared by all its commands.
#[derive(Debug, Clone)]
struct Clock {
    started: Instant,
    cap: Duration,
    /// Says which command was stopped at its cap, once one was.
    stopped: Arc<OnceLock<String>>,
}

impl Clock {
    fn new(cap: Duration) -> Clock {
        Clock { started: Instant::now(), cap, stopped: Arc::default() }
    }

    fn left(&self) -> Duration {
        self.cap.saturating_sub(self.started.elapsed())
    }
}

/// Runs git in one folder, with nothing the configuration there names
/// started.
#[derive(Debug, Clone)]
struct Git {
    dir: PathBuf,
    clock: Clock,
    /// The least time a command gets.
    least: Duration,
    /// Options that turn off what is configured by a name of its own.
    off: Vec<String>,
}

impl Git {
    /// Reads which filters and hooks are configured for `dir`. A pull
    /// request's `.gitattributes` chooses the files that go through a filter,
    /// and Git LFS's asks the server the pull request's `.lfsconfig` names.
    /// Hooks can have names too (`hook.<name>.command`, since git 2.54), and
    /// `core.hooksPath` says nothing about those.
    fn at(dir: &Path, clock: &Clock, least: Duration) -> Result<Git> {
        let mut git = Git { dir: dir.to_path_buf(), clock: clock.clone(), least, off: Vec::new() };
        let keys = git.bytes(&["config", "--list", "--name-only", "-z"])?;
        let mut off = Vec::new();
        for key in keys.split(|b| *b == 0) {
            let of = |section: &[u8]| key.starts_with(section);
            let values: &[(&str, &str)] = if of(b"filter.") {
                &[("smudge", EMPTY.0), ("clean", EMPTY.0), ("process", EMPTY.0), ("required", FALSE.0)]
            } else if of(b"hook.") {
                &[("enabled", FALSE.0)]
            } else {
                continue;
            };
            let key =
                std::str::from_utf8(key).context("a filter or hook in git's configuration is not named in UTF-8")?;
            let Some((named, _)) = key.rsplit_once('.').filter(|(named, _)| named.contains('.')) else { continue };
            // Not `-c`: that takes a name up to its first `=`, and a filter
            // can be named `a=b`.
            off.extend(values.iter().map(|(what, value)| format!("--config-env={named}.{what}={value}")));
        }
        off.sort();
        off.dedup();
        git.off = off;
        Ok(git)
    }

    fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, Stdio::null())
    }

    /// Runs git, with `index` in place of the repository's own index.
    fn run(&self, args: &[&str], index: Option<&Path>, stdin: Stdio) -> Result<Vec<u8>> {
        Ok(self.unless_silent(args, index, stdin)?.unwrap_or_default())
    }

    /// The same, or `None` when git ends with status 1 and says nothing:
    /// `git grep` found nothing.
    fn unless_silent(&self, args: &[&str], index: Option<&Path>, stdin: Stdio) -> Result<Option<Vec<u8>>> {
        let mut cmd = capped_git(index.map(|_| INDEX_BYTES));
        cmd.arg("-C")
            .arg(&self.dir)
            .args(SETTINGS.iter().flat_map(|setting| ["-c", setting]))
            .args(&self.off)
            .args(args)
            // A partial clone may have to log in to fetch. In a process group
            // of its own git cannot ask at the terminal, and would wait.
            .envs([EMPTY, FALSE, ("GIT_TERMINAL_PROMPT", "0")])
            .envs(index.map(|index| ("GIT_INDEX_FILE", index)));
        // The command's own name: settings given with `-c` stand before it.
        let what = args.iter().find(|a| !a.starts_with('-') && !a.contains('=')).unwrap_or(&"");
        let done = run_with_input(&mut cmd, stdin, self.clock.left().max(self.least), OUTPUT_BYTES)
            .context("running git (is it installed?)")?;
        if done.timed_out {
            let why = format!(
                "git {what} did not finish within the run cap ({} seconds) and was stopped, so there is no result: \
                 the commits may hold more files than git can go through",
                self.clock.cap.as_secs()
            );
            let _ = self.clock.stopped.set(why.clone());
            bail!(why);
        }
        if args.contains(&"grep") && done.output.status.code() == Some(1) && done.output.stderr.is_empty() {
            return Ok(None);
        }
        if !done.output.status.success() {
            let said = String::from_utf8_lossy(&done.output.stderr);
            let cap = match said.to_lowercase().contains("out of memory") {
                true => " (shipm caps git's memory: the commits may hold more files than git can go through)",
                false => "",
            };
            bail!("git {} failed: {}{cap}", args.join(" "), said.trim());
        }
        if done.truncated {
            bail!("git {what} printed more than {} MB", OUTPUT_BYTES >> 20);
        }
        Ok(Some(done.output.stdout))
    }

    /// For what is still done when the run cap has passed.
    /// Drops git's record of the checkouts whose folders are gone.
    fn forget_worktrees(&self) {
        let clock = Clock::new(CLEANUP_CAP);
        let _ = Git { clock, ..self.clone() }.text(&["worktree", "prune"]);
    }

    fn at_least(&self, least: Duration) -> Git {
        Git { least, ..self.clone() }
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(args)?).into_owned())
    }

    /// Writes the files of the checked-out commit whose names a file system
    /// takes, when it holds one that does not. `git reset` ends at a folder
    /// with such a name and writes none of the files after it.
    fn write_what_fits(&self) -> Result<()> {
        let listed = self.bytes(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", "HEAD"])?;
        let fits = |path: &[u8]| path.len() < PATH_BYTES && path.split(|b| *b == b'/').all(|n| n.len() <= NAME_BYTES);
        let paths = listed.split(|b| *b == 0).filter(|path| !path.is_empty());
        if paths.clone().all(fits) {
            return Ok(());
        }
        let mut list = tempfile::tempfile().context("making a list of files")?;
        for path in paths.filter(|path| fits(path)) {
            list.write_all(path)?;
            list.write_all(&[0])?;
        }
        list.rewind()?;
        self.bytes(&["read-tree", "HEAD"])?;
        self.run(&["checkout-index", "--force", "-z", "--stdin"], None, list.into())?;
        Ok(())
    }
}

/// git, with its memory cap, and stopped when shipm is: it runs in a process
/// group of its own, which an interrupt at the terminal does not reach. No
/// file it writes may pass `file_bytes`.
#[cfg(target_os = "linux")]
fn capped_git(file_bytes: Option<u64>) -> Command {
    let mut cmd = Command::new("setpriv");
    cmd.args(["--pdeathsig", "KILL", "--", "prlimit", &format!("--data={MEMORY_BYTES}")]);
    cmd.args(file_bytes.map(|bytes| format!("--fsize={bytes}")));
    cmd.args(["--", "git"]);
    cmd
}

#[cfg(not(target_os = "linux"))]
fn capped_git(_: Option<u64>) -> Command {
    Command::new("git")
}

#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
    git: Git,
}

impl Repo {
    pub fn open(path: &Path) -> Result<Repo> {
        Repo::open_within(path, DEFAULT_CAP)
    }

    /// Opens the repository for a run that may take `cap`, from now.
    pub fn open_within(path: &Path, cap: Duration) -> Result<Repo> {
        let clock = Clock::new(cap);
        let out = Git::at(path, &clock, Duration::ZERO)
            .and_then(|git| git.text(&["rev-parse", "--show-toplevel"]))
            .with_context(|| format!("{} is not inside a git repository", path.display()))?;
        let root = PathBuf::from(out.trim());
        Ok(Repo { git: Git::at(&root, &clock, Duration::ZERO)?, root })
    }

    /// An error once a git command was stopped at its time cap. What it was
    /// to say is missing, so the run has no result, even where the command
    /// was about one file only.
    pub fn finished(&self) -> Result<()> {
        self.git.clock.stopped.get().map_or(Ok(()), |why| bail!(why.clone()))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The full commit SHA a revision names.
    pub fn resolve(&self, rev: &str) -> Result<String> {
        let spec = format!("{rev}^{{commit}}");
        let out = self
            .git
            .text(&["rev-parse", "--verify", "--quiet", &spec])
            .with_context(|| format!("unknown revision {rev}"))?;
        Ok(out.trim().to_string())
    }

    /// Every `*.c` file the range changes, as git lists them (`--raw -z`):
    /// names whole, whatever they hold, and contents by object id, so that
    /// nothing after this asks git for a file by a name a pull request chose.
    pub fn changed_c_files(&self, base: &str, head: &str) -> Result<Vec<ChangedFile>> {
        self.changes(&["-M", base, head, "--", "*.c"])
    }

    /// Every path the range touches, sorted: files, links and submodules. A
    /// renamed one is there by both names, gone and added.
    pub fn changed_entries(&self, base: &str, head: &str) -> Result<Vec<ChangedFile>> {
        let mut entries = self.changes(&["--no-renames", base, head])?;
        entries.sort_by(|a, b| a.new.path.cmp(&b.new.path));
        Ok(entries)
    }

    fn changes(&self, what: &[&str]) -> Result<Vec<ChangedFile>> {
        Self::changes_of(&self.git, what)
    }

    fn changes_of(git: &Git, what: &[&str]) -> Result<Vec<ChangedFile>> {
        let out = git.bytes(&[&[&["diff", "--raw", "-z", "--no-abbrev"], LISTING].concat(), what].concat())?;
        let mut fields = out.split(|b| *b == 0);
        let mut files = Vec::new();
        while let Some(meta) = fields.next().filter(|f| !f.is_empty()) {
            // ":100644 100644 <old id> <new id> M", or R087 with two paths.
            let meta = String::from_utf8_lossy(meta).into_owned();
            let words: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let [old_mode, new_mode, old_id, new_id, letter] = words[..] else {
                bail!("git diff --raw gave a line shipm cannot read: {meta}");
            };
            let old_path = fields.next().context("git diff --raw ended inside an entry")?;
            let (status, path) = match letter.as_bytes().first() {
                Some(b'A') => (ChangeStatus::Added, old_path),
                Some(b'D') => (ChangeStatus::Deleted, old_path),
                Some(b'R' | b'C') => {
                    (ChangeStatus::Renamed, fields.next().context("git diff --raw ended inside an entry")?)
                }
                _ => (ChangeStatus::Modified, old_path),
            };
            let side = |mode: &str, id: &str, path: &[u8]| Side {
                path: String::from_utf8_lossy(path).into_owned(),
                utf8_path: std::str::from_utf8(path).is_ok(),
                mode: mode.to_string(),
                id: id.to_string(),
            };
            files.push(ChangedFile {
                status,
                old: side(old_mode, old_id, old_path),
                new: side(new_mode, new_id, path),
            });
        }
        Ok(files)
    }

    /// `git diff -U0` between two blobs. As text, whatever the bytes and the
    /// attributes say: a zero byte in a comment, or `*.c -diff`, would
    /// otherwise give "Binary files differ" and hide every changed line.
    pub fn diff_blobs(&self, old_id: &str, new_id: &str) -> Result<String> {
        let args = ["diff", "-U0", "--inter-hunk-context=0", "--text", "--no-color", "--no-ext-diff", "--no-textconv"];
        self.git.at_least(LEAST).text(&[&args[..], &[old_id, new_id]].concat())
    }

    /// The bytes of a blob, or an error when there are more than `cap`.
    pub fn blob(&self, id: &str, cap: u64) -> Result<Vec<u8>> {
        let git = self.git.at_least(LEAST);
        let size: u64 = git.text(&["cat-file", "-s", id])?.trim().parse().context("the size of a blob")?;
        if size > cap {
            bail!("larger than {} MB", cap >> 20);
        }
        git.bytes(&["cat-file", "blob", id])
    }

    /// What each blob in `ids` holds, in their order; `None` for one that
    /// would take all of them together past `cap` bytes.
    pub fn blobs(&self, ids: &[&str], cap: u64) -> Result<Vec<Option<Vec<u8>>>> {
        let mut left = cap;
        let mut takes = |size: Option<u64>| {
            left = left.checked_sub(size?)?;
            Some(())
        };
        let taken: Vec<bool> = self.sizes(ids)?.into_iter().map(|size| takes(size).is_some()).collect();
        let wanted: Vec<&str> = ids.iter().zip(&taken).filter(|(_, taken)| **taken).map(|(id, _)| *id).collect();
        let out = self.ask_about(&["cat-file", "--batch=%(objectsize)"], &wanted)?;
        let mut rest = out.as_slice();
        let mut next = || -> Option<Vec<u8>> {
            // "<size>\n<contents>\n" for each.
            let line = rest.iter().position(|b| *b == b'\n')?;
            let size: usize = std::str::from_utf8(&rest[..line]).ok()?.parse().ok()?;
            let bytes = rest.get(line + 1..line + 1 + size)?.to_vec();
            rest = rest.get(line + size + 2..)?;
            Some(bytes)
        };
        taken.iter().map(|taken| taken.then(|| next().context("git cat-file ended early")).transpose()).collect()
    }

    /// The size of each object in `ids`; `None` for one that is not there. A
    /// partial clone fetches each it lacks, one by one.
    pub fn sizes(&self, ids: &[&str]) -> Result<Vec<Option<u64>>> {
        let out = self.ask_about(&["cat-file", "--batch-check=%(objectsize)"], ids)?;
        let sizes: Vec<Option<u64>> = String::from_utf8_lossy(&out).lines().map(|size| size.parse().ok()).collect();
        if sizes.len() != ids.len() {
            bail!("git cat-file gave {} sizes, not {}", sizes.len(), ids.len());
        }
        Ok(sizes)
    }

    /// Runs git with `ids`, one to a line, as its input.
    fn ask_about(&self, args: &[&str], ids: &[&str]) -> Result<Vec<u8>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut list = tempfile::tempfile().context("making a list of objects")?;
        list.write_all(format!("{}\n", ids.join("\n")).as_bytes())?;
        list.rewind()?;
        self.git.at_least(LEAST).run(args, None, list.into())
    }

    /// What git tracks at `path` (absolute, without links) in the user's
    /// checkout. An error where the name is not UTF-8: git is not asked then.
    pub fn staged(&self, path: &Path) -> Result<Option<Side>> {
        let Some(inside) = path.strip_prefix(&self.root).ok().filter(|p| !p.as_os_str().is_empty()) else {
            return Ok(None);
        };
        let inside = inside.to_str().context("its name is not UTF-8, so shipm cannot tell whether git tracks it")?;
        let out = self.git.at_least(LEAST).text(&["--literal-pathspecs", "ls-files", "-s", "-z", "--", inside])?;
        // "<mode> <object> <stage>\t<path>"
        Ok(out.split('\0').find_map(|entry| {
            let (meta, path) = entry.split_once('\t').filter(|(_, path)| *path == inside)?;
            let (mode, rest) = meta.split_once(' ')?;
            let id = rest.split(' ').next()?.to_string();
            Some(Side { path: path.to_string(), utf8_path: true, mode: mode.to_string(), id })
        }))
    }

    /// Whether git tracks a file at `path` (absolute, without `..`) in the
    /// user's checkout, or any below it.
    pub fn tracks(&self, path: &Path) -> bool {
        let Some(inside) = path.strip_prefix(&self.root).ok().and_then(Path::to_str) else { return false };
        let inside = if inside.is_empty() { "." } else { inside };
        let args = ["--literal-pathspecs", "ls-files", "-z", "--", inside];
        self.git.at_least(LEAST).bytes(&args).is_ok_and(|listed| !listed.is_empty())
    }

    /// Whether `path` (absolute, without links) lies below a submodule of the
    /// user's checkout. git lists nothing there, tracked or not.
    pub fn in_submodule(&self, path: &Path) -> Result<bool> {
        let Ok(inside) = path.strip_prefix(&self.root) else { return Ok(false) };
        let staged = self.git.at_least(LEAST).text(&["ls-files", "-s", "-z"])?;
        let mut submodules = staged.split('\0').filter(|entry| entry.starts_with("160000 "));
        Ok(submodules.any(|entry| entry.split_once('\t').is_some_and(|(_, at)| inside.starts_with(at))))
    }

    /// Every file git tracks in a revision, links and submodules left out,
    /// with its object id.
    pub fn blobs_at(&self, rev: &str) -> Result<HashMap<Vec<u8>, String>> {
        let out = self.git.at_least(LEAST).bytes(&["ls-tree", "-r", "-z", "--full-tree", rev])?;
        // "<mode> <type> <object>\t<path>"
        let file = |entry: &[u8]| {
            let tab = entry.iter().position(|b| *b == b'\t')?;
            let id = std::str::from_utf8(&entry[..tab]).ok()?.strip_prefix("100")?.split(' ').nth(2)?;
            Some((entry[tab + 1..].to_vec(), id.to_string()))
        };
        Ok(out.split(|b| *b == 0).filter_map(file).collect())
    }

    /// Every file the range changes, by its path in `head`, sorted.
    pub fn changed_files(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let out = self.git.text(&[&["diff", "--name-only", "-M", "-z"], LISTING, &[base, head]].concat())?;
        let mut files: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
        files.sort();
        Ok(files)
    }

    /// Every path the range touches, sorted, a renamed file by both names.
    pub fn changed_paths(&self, base: &str, head: &str) -> Result<Vec<String>> {
        let out = self.git.text(&[&["diff", "--name-only", "--no-renames", "-z"], LISTING, &[base, head]].concat())?;
        let mut paths: Vec<String> = out.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
        paths.sort();
        Ok(paths)
    }

    /// Which of `names` a file of the revision holds as a whole word, each
    /// with the first such file. The file at `except` does not count.
    pub fn naming(&self, rev: &str, names: &BTreeSet<&str>, except: &str) -> Result<BTreeMap<String, String>> {
        let mut found = BTreeMap::new();
        if names.is_empty() {
            return Ok(found);
        }
        // Only what matches is printed, of a file that is not text as well.
        let mut args = vec!["grep", "--no-color", "--no-line-number", "--no-column", "--full-name", "--no-textconv"];
        args.extend(["-o", "-a", "-w", "-F", "-z"]);
        args.extend(names.iter().flat_map(|name| ["-e", name]));
        args.extend([rev, "--"]);
        let out = self.git.bytes(&args)?;
        // "<rev>:<path>\0<name>\n"
        for line in out.split(|b| *b == b'\n') {
            let Some(at) = line.iter().position(|b| *b == 0) else { continue };
            let path = String::from_utf8_lossy(&line[..at]).into_owned();
            let path = path.strip_prefix(rev).and_then(|p| p.strip_prefix(':')).unwrap_or(&path);
            if path != except {
                let name = String::from_utf8_lossy(&line[at + 1..]).into_owned();
                found.entry(name).or_insert_with(|| path.to_string());
            }
        }
        Ok(found)
    }

    /// Every path in a revision, in git's order.
    pub fn files_at(&self, rev: &str) -> Result<Vec<Vec<u8>>> {
        let out = self.git.at_least(LEAST).bytes(&["ls-tree", "-r", "-z", "--name-only", "--full-tree", rev])?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(<[u8]>::to_vec).collect())
    }

    /// The values of the attributes `names` for each of `paths`, as a
    /// checkout of `rev` applies them. They are read from an index of that
    /// revision, as a checkout does: an attributes file on disk can itself
    /// have been rewritten. (`check-attr --source` would need git 2.40.)
    pub fn attributes(&self, rev: &str, paths: &[Vec<u8>], names: &[&str]) -> Result<Vec<Vec<String>>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let dir = tools::folder(tempfile::Builder::new().prefix("shipm-ix-"))?;
        let (index, list) = (dir.path().join("index"), dir.path().join("paths"));
        // The whole tree, and all of it in that one file.
        let whole = ["core.splitIndex=false", "core.sparseCheckout=false", "index.sparse=false"];
        let mut args: Vec<&str> = whole.iter().flat_map(|setting| ["-c", setting]).collect();
        args.extend(["read-tree", rev]);
        self.git.run(&args, Some(&index), Stdio::null())?;
        fs::write(&list, paths.join(&0))?;
        let args = [&["check-attr", "--cached", "--stdin", "-z"], names].concat();
        let out = self.git.run(&args, Some(&index), File::open(&list)?.into())?;
        // "<path> <name> <value>" for each, in the order asked.
        let fields: Vec<&[u8]> = out.split(|b| *b == 0).collect();
        let values: Vec<String> =
            fields.as_chunks::<3>().0.iter().map(|[_, _, value]| String::from_utf8_lossy(value).into_owned()).collect();
        if values.len() != paths.len() * names.len() {
            bail!("git check-attr gave {} values, not {}", values.len(), paths.len() * names.len());
        }
        Ok(values.chunks(names.len()).map(<[String]>::to_vec).collect())
    }

    /// What the user's checkout holds: the files git tracks (submodules
    /// left out), and which of them are not what its commit has.
    pub fn checkout_files(&self) -> Result<CheckoutFiles> {
        // "<tag> <mode> <object> <stage>\t<path>". Submodules (mode 160000)
        // are left out: their files are not the superproject's.
        let git = self.git.at_least(LEAST);
        let staged = git.text(&["ls-files", "-s", "-v", "-z"])?;
        let entries = staged.split('\0').filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            let [tag, mode, id, _] = meta.split(' ').collect::<Vec<_>>()[..] else { return None };
            (mode != "160000").then_some((tag, mode, id, path))
        });
        let mut tracked = Vec::new();
        // By path: the object the commit has there, for an ordinary file.
        let mut differ: BTreeMap<String, Option<String>> = BTreeMap::new();
        for (tag, mode, id, path) in entries {
            tracked.push(path.to_string());
            // `--assume-unchanged` and `--skip-worktree`: git does not look at
            // the file, and a project can have set that because its build
            // writes over it. A sparse checkout has none there.
            let is_passed_over = tag != "H" && tag != "M";
            if is_passed_over && self.root.join(path).symlink_metadata().is_ok() {
                differ.insert(path.to_string(), mode.starts_with("100").then(|| id.to_string()));
            }
        }
        for file in Self::changes_of(&git, &["--no-renames", "--ignore-submodules=all", "HEAD"])? {
            let is_file = |side: &Side| side.mode.starts_with("100");
            let id = (is_file(&file.old) && is_file(&file.new)).then_some(file.old.id);
            differ.insert(file.old.path, id);
        }
        let ids: Vec<&str> = differ.values().flatten().map(String::as_str).collect();
        let committed: HashMap<&str, Vec<u8>> =
            ids.iter().zip(self.blobs(&ids, COMPARED_BYTES)?).filter_map(|(id, bytes)| Some((*id, bytes?))).collect();
        // git writes and compares lines as the user's configuration has them,
        // which no command here follows.
        let is_same = |path: &str, id: &Option<String>| {
            let committed = id.as_deref().and_then(|id| committed.get(id));
            let at = self.root.join(path);
            let is_file = at.symlink_metadata().is_ok_and(|meta| meta.is_file());
            is_file && committed.is_some_and(|c| fs::read(&at).is_ok_and(|b| without_cr(&b) == without_cr(c)))
        };
        let same: Vec<String> =
            differ.iter().filter(|(path, id)| is_same(path, id)).map(|(path, _)| path.clone()).collect();
        same.iter().for_each(|path| drop(differ.remove(path)));
        Ok(CheckoutFiles { tracked, changed: differ })
    }

    /// Drops git's record of the checkouts whose folders are gone.
    pub fn forget_worktrees(&self) {
        self.git.forget_worktrees();
    }

    /// A detached checkout of `rev` in a temporary directory, with no filter
    /// run. A file the disk does not take (a name longer than a file name may
    /// be, of the file or of a folder on the way) is left out and the others
    /// are there: what needs it then fails by itself, and says so.
    pub fn worktree(&self, rev: &str) -> Result<TempWorktree> {
        let dir = tools::folder(tempfile::Builder::new().prefix("shipm-wt-"))?;
        let path = dir.path().join("tree");
        let path_str = path.to_string_lossy().into_owned();
        let git = self.git.at_least(LEAST);
        git.text(&["worktree", "add", "--no-checkout", "--detach", "--quiet", &path_str, rev])
            .with_context(|| format!("checking out {rev}"))?;
        let tree = TempWorktree { repo: git, path, _dir: dir };
        // Asked again there: a configuration can include a file for some
        // folders only.
        let there = Git::at(&tree.path, &self.git.clock, LEAST)?;
        if let Err(e) = there.text(&["reset", "--hard", "--quiet"]) {
            self.finished()?;
            there.write_what_fits().with_context(|| format!("checking out {rev}"))?;
            // git goes on past a file it cannot write and fails at the end.
            // With nothing written, the checkout itself is what failed.
            let wrote = fs::read_dir(&tree.path)?.flatten().any(|f| f.file_name() != ".git");
            if !wrote {
                return Err(e.context(format!("checking out {rev}")));
            }
        }
        Ok(tree)
    }
}

/// The files of one revision, read as git objects: the names they are asked
/// for by can be a pull request's, and none is opened on this machine.
pub struct Sources<'a> {
    repo: &'a Repo,
    rev: String,
    files: OnceCell<HashMap<Vec<u8>, String>>,
}

impl<'a> Sources<'a> {
    pub fn at(repo: &'a Repo, rev: &str) -> Sources<'a> {
        Sources { repo, rev: rev.to_string(), files: OnceCell::new() }
    }

    /// The object at `path`, for an ordinary file.
    pub fn id(&self, path: &str) -> Option<&str> {
        self.listed().get(path.as_bytes()).map(String::as_str)
    }

    fn listed(&self) -> &HashMap<Vec<u8>, String> {
        self.files.get_or_init(|| self.repo.blobs_at(&self.rev).unwrap_or_default())
    }

    /// The contents of those of `paths` (repository-relative) that git
    /// tracks, in their order, as many as `cap` bytes hold. Nothing when git
    /// fails.
    pub fn read<'p>(&self, paths: impl IntoIterator<Item = &'p String>, cap: u64) -> Vec<(&'p String, Vec<u8>)> {
        let files = self.listed();
        let (names, ids): (Vec<&String>, Vec<&str>) =
            paths.into_iter().filter_map(|path| Some((path, files.get(path.as_bytes())?.as_str()))).unzip();
        let read = self.repo.blobs(&ids, cap).unwrap_or_default();
        names.into_iter().zip(read).filter_map(|(path, bytes)| Some((path, bytes?))).collect()
    }
}

/// A changed file, as [`Repo::changed_c_files`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: ChangeStatus,
    /// For an added file, `old` holds the new path and no object; for a
    /// deleted one, `new` holds the old path and no object.
    pub old: Side,
    pub new: Side,
}

/// One version of a changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    /// The path, with U+FFFD for what is not UTF-8 in it.
    pub path: String,
    pub utf8_path: bool,
    mode: String,
    pub id: String,
}

impl Side {
    /// Whether the revision has anything at the path.
    pub fn is_there(&self) -> bool {
        self.id.bytes().any(|b| b != b'0')
    }

    pub fn is_link(&self) -> bool {
        self.mode == "120000"
    }

    pub fn is_submodule(&self) -> bool {
        self.mode == "160000"
    }

    /// What the entry is when it is no ordinary file.
    pub fn special(&self) -> Option<&'static str> {
        match (self.is_link(), self.is_submodule()) {
            (true, _) => Some("a symbolic link"),
            (_, true) => Some("a submodule"),
            _ => None,
        }
    }
}

/// The files of the user's checkout, as [`Repo::checkout_files`] lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutFiles {
    pub tracked: Vec<String>,
    /// The tracked files that do not hold what the checkout's commit has: by
    /// path, the object the commit has there. `None` when one of the two is no
    /// ordinary file, or is not there.
    pub changed: BTreeMap<String, Option<String>>,
}

/// `\n` for each `\r\n`.
fn without_cr(text: &[u8]) -> Vec<u8> {
    let is_kept = |at: usize| text[at] != b'\r' || text.get(at + 1) != Some(&b'\n');
    (0..text.len()).filter(|at| is_kept(*at)).map(|at| text[at]).collect()
}

/// A checkout made by [`Repo::worktree`]; git forgets it when this is dropped.
pub struct TempWorktree {
    repo: Git,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl TempWorktree {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorktree {
    fn drop(&mut self) {
        // Not `git worktree remove`: stopped at a cap, it would leave both the
        // files and git's record of them.
        let _ = fs::remove_dir_all(&self.path);
        self.repo.forget_worktrees();
    }
}
