//! What a file asks about other files while it is preprocessed.
//!
//! `#if __has_include("../.git/HEAD")` is true in a clone and false in the
//! folder a check reads, which holds the commit's files and nothing else. So
//! a pull request can have a check read other code than a build compiles.
//! Nothing gcc prints shows that the question was put, so the files it read
//! are gone over again here, and every question must have an answer that is
//! the same everywhere: the file is in the commit, or it is a system header.
//!
//! Those files are named by line markers, which a pull request can write, so
//! none is opened by its name: their contents come from git's objects.
//!
//! A name can be put together (`P(__has_, include)`) or stand behind a macro.
//! Where that is possible the answer is a refusal, not a guess. It takes an
//! `#if` that uses, itself or through other macros, one that pastes. That one
//! may be the system's (`__CONCAT`), so the headers that lie in the system's
//! folders are read as well, for their macros only.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use crate::flags::DIR_FLAGS;
use crate::origin::Origins;

const QUESTIONS: &[&str] = &["__has_include", "__has_include_next", "__has_embed"];

const HIDDEN: &str =
    "the code asks with __has_include for a file by a name shipm cannot read, so a real build may find \
                      what the check does not";

/// How many parts of macro names are looked up before the rest is taken for
/// names that can be put together.
const LOOKS: usize = 20_000_000;

/// Where a question is looked up.
pub struct Folders<'a> {
    /// The checkout of the revision, which holds what git tracks.
    pub tree: &'a Path,
    /// Header folders of the build's flags, relative ones inside the tree.
    pub flags: Vec<String>,
    /// The compiler's own.
    pub system: Vec<String>,
    /// Whether shipm put the file at a path into the tree: git has none there.
    pub is_put: &'a dyn Fn(&Path) -> bool,
}

impl<'a> Folders<'a> {
    pub fn new(
        tree: &'a Path,
        flags: &[String],
        system: Vec<String>,
        is_put: &'a dyn Fn(&Path) -> bool,
    ) -> Folders<'a> {
        let mut folders = Vec::new();
        let mut args = flags.iter();
        while let Some(arg) = args.next() {
            if DIR_FLAGS.contains(&arg.as_str()) {
                folders.extend(args.next().cloned());
            } else if let Some(folder) = arg.strip_prefix("-I") {
                folders.push(folder.to_string());
            }
        }
        Folders { tree, flags: folders, system, is_put }
    }

    /// The path in the repository of the commit's file `name`, once links are
    /// followed. It is not opened. Git's own folder holds none, and neither
    /// does what a link leads to outside.
    fn tracked(&self, name: &str) -> Option<PathBuf> {
        let relative = Path::new(name);
        let relative = relative.strip_prefix(self.tree).unwrap_or(relative);
        if relative.is_absolute() {
            return None;
        }
        // `../../tree/a.h` leaves the tree and comes back by the name the
        // folder has here.
        if climbs_out(relative) {
            return None;
        }
        let (root, path) = (self.tree.canonicalize().ok()?, self.tree.join(relative).canonicalize().ok()?);
        let inside = path.strip_prefix(root).ok()?.to_path_buf();
        let is_git = inside.components().any(|part| part.as_os_str().eq_ignore_ascii_case(".git"));
        (path.is_file() && !is_git && !(self.is_put)(&inside)).then_some(inside)
    }

    /// The text of `name` if it lies in one of the system's folders. A line
    /// marker can name any file, and there is nothing secret in those.
    fn system_header(&self, name: &str) -> Option<String> {
        let path = Path::new(name).canonicalize().ok()?;
        let is_there = |folder: &String| Path::new(folder).canonicalize().is_ok_and(|folder| path.starts_with(folder));
        let found = path.is_file() && self.system.iter().any(is_there);
        found.then(|| std::fs::read(&path).ok()).flatten().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Whether `path`, relative to a folder, leaves that folder on the way.
fn climbs_out(path: &Path) -> bool {
    let mut depth = 0usize;
    for part in path.components() {
        match part {
            Component::ParentDir if depth == 0 => return true,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            _ => {}
        }
    }
    false
}

/// Why the preprocessed code may not be the code of a real build, or `None`.
/// `origins` names the files that were read, `flags` can hold `-D`. `read`
/// gives what those of the paths hold that git tracks, as far as its size
/// limit goes.
pub fn objection(
    origins: &Origins,
    main: &str,
    flags: &[String],
    folders: &Folders,
    read: impl FnOnce(&BTreeSet<String>) -> BTreeMap<String, Vec<u8>>,
) -> Option<String> {
    let mut names: BTreeSet<&str> =
        origins.files().iter().map(String::as_str).filter(|f| !f.starts_with('<')).collect();
    names.insert(main);
    let mut words: BTreeSet<String> = BTreeSet::new();
    let (mut ours, mut systems) = (Macros::default(), Macros::default());
    for flag in flags.iter().filter(|f| f.starts_with("-D")) {
        if QUESTIONS.iter().any(|q| flag.contains(q)) {
            return Some(HIDDEN.into());
        }
        ours.define(&flag[2..]);
        words.extend(tokens(flag).into_iter().filter(|t| is_word(t)).map(String::from));
    }
    // Outside the tree are the system's headers. A name that a `#line` made
    // up is no file here. Links are followed: git has the contents under the
    // name at their end.
    let mut files: Vec<(&str, String)> = Vec::new();
    for name in names {
        let Some(path) = folders.tracked(name) else {
            if let Some(text) = folders.system_header(name) {
                directives(&text).iter().for_each(|line| systems.read(line));
            }
            continue;
        };
        let Some(path) = path.to_str() else { return Some(HIDDEN.into()) };
        files.push((name, path.to_string()));
    }
    let contents = read(&files.iter().map(|(_, path)| path.clone()).collect());
    for (name, path) in &files {
        let Some(bytes) = contents.get(path) else { return Some(HIDDEN.into()) };
        let text = String::from_utf8_lossy(bytes);
        for line in directives(&text) {
            let tokens = tokens(&line);
            ours.read(&line);
            words.extend(tokens.iter().skip(1).filter(|t| is_word(t)).map(|t| t.to_string()));
            for at in (0..tokens.len()).filter(|at| QUESTIONS.contains(&tokens[*at])) {
                if let Some(why) = question(&tokens, at, name, folders) {
                    return Some(why);
                }
            }
        }
    }
    let used = used_by_conditions(&ours, &systems);
    let asks = |name: &&str| systems.bodies.get(*name).is_some_and(|b| QUESTIONS.iter().any(|q| b.contains(*q)));
    let pastes = |name: &&str| ours.pasting.contains(*name) || systems.pasting.contains(*name);
    if used.iter().any(asks) {
        return Some(HIDDEN.into());
    }
    if !used.iter().any(pastes) {
        return None;
    }
    words.extend(used.iter().map(|word| word.to_string()));
    QUESTIONS.iter().find(|name| in_parts(name, &words)).map(|_| HIDDEN.into())
}

/// The macros of some files, and what their `#if`s use.
#[derive(Default)]
struct Macros {
    /// The words of every definition, by the macro's name.
    bodies: BTreeMap<String, BTreeSet<String>>,
    /// The macros that paste.
    pasting: BTreeSet<String>,
    asked: BTreeSet<String>,
}

impl Macros {
    /// Takes in a directive, given without its `#`.
    fn read(&mut self, line: &str) {
        let line = line.trim_start();
        if let Some(definition) = line.strip_prefix("define").filter(|rest| !rest.starts_with(is_word_char)) {
            self.define(definition);
        } else if ["if", "elif"].contains(&tokens(line).first().copied().unwrap_or_default()) {
            self.asked.extend(tokens(line).into_iter().skip(1).filter(|t| is_word(t)).map(String::from));
        }
    }

    /// `definition` begins with the name.
    fn define(&mut self, definition: &str) {
        let tokens = tokens(definition);
        let Some((name, body)) = tokens.split_first() else { return };
        if definition.contains("##") || definition.contains("%:%:") {
            self.pasting.insert(name.to_string());
        }
        let words = body.iter().filter(|t| is_word(t)).map(|t| t.to_string());
        self.bodies.entry(name.to_string()).or_default().extend(words);
    }
}

/// The words that the project's `#if`s use, themselves or through macros, and those
/// that the system's use through a macro the project defines.
fn used_by_conditions<'a>(ours: &'a Macros, systems: &'a Macros) -> BTreeSet<&'a str> {
    let by_system = reached(systems.asked.iter().map(String::as_str), [ours, systems]);
    // `__GLIBC_USE (X)` pastes a name that the project can define.
    let words: BTreeSet<String> = systems.bodies.values().flatten().chain(&systems.asked).cloned().collect();
    // One that would take too long to look at counts as used.
    let mut looks = LOOKS;
    let mut may_be_pasted = |name: &str| {
        looks = looks.saturating_sub(name.len().saturating_mul(name.len()));
        looks == 0 || in_parts(name, &words)
    };
    let theirs = ours.bodies.keys().filter(|name| by_system.contains(name.as_str()) || may_be_pasted(name));
    reached(ours.asked.iter().chain(theirs).map(String::as_str), [ours, systems])
}

/// `from`, and every word of the macros among them, and so on.
fn reached<'a>(from: impl Iterator<Item = &'a str>, macros: [&'a Macros; 2]) -> BTreeSet<&'a str> {
    let mut reached: BTreeSet<&str> = from.collect();
    let mut open: Vec<&str> = reached.iter().copied().collect();
    while let Some(name) = open.pop() {
        let bodies = macros.iter().filter_map(|m| m.bodies.get(name)).flatten();
        open.extend(bodies.map(String::as_str).filter(|word| reached.insert(word)));
    }
    reached
}

/// What is wrong with the question at `at` in a directive.
fn question(tokens: &[&str], at: usize, file: &str, folders: &Folders) -> Option<String> {
    let before = |n: usize| at.checked_sub(n).map_or("", |k| tokens[k]);
    // `#ifdef __has_include`, `defined(__has_include)`, and a definition for
    // compilers that have none, which gcc does not get to.
    if at == 1 && matches!(tokens[0], "ifdef" | "ifndef" | "elifdef" | "elifndef" | "undef" | "define")
        || before(1) == "defined"
        || before(1) == "(" && before(2) == "defined"
    {
        return None;
    }
    let asked = tokens.get(at + 2).filter(|_| tokens.get(at + 1) == Some(&"("));
    let quoted = asked.and_then(|a| a.strip_prefix('"')).and_then(|a| a.strip_suffix('"'));
    let angled = asked.and_then(|a| a.strip_prefix('<')).and_then(|a| a.strip_suffix('>'));
    let Some(path) = quoted.or(angled).filter(|_| tokens[at] == "__has_include" && tokens.get(at + 3) == Some(&")"))
    else {
        return Some(HIDDEN.into());
    };
    let beside = quoted.map(|_| file.rsplit_once('/').map_or("", |(dir, _)| dir).to_string());
    let has_steps = path.split('/').any(|part| part == "..");
    let in_tree = |dir: &String| {
        !path.starts_with('/') && !dir.starts_with('/') && folders.tracked(&format!("./{dir}/{path}")).is_some()
    };
    let in_system = |dir: &String| dir.starts_with('/') && Path::new(dir).join(path).is_file();
    let known = beside.iter().chain(&folders.flags).any(in_tree)
        || !path.starts_with('/') && !has_steps && folders.flags.iter().chain(&folders.system).any(in_system);
    (!known).then(|| {
        format!(
            "the code asks with __has_include for {path}, which is neither in the commit nor a system header here, so \
             a real build may find what the check does not"
        )
    })
}

/// Whether `name` is two or more of `words` in a row.
fn in_parts(name: &str, words: &BTreeSet<String>) -> bool {
    let mut ends = vec![false; name.len() + 1];
    ends[0] = true;
    for end in 1..=name.len() {
        ends[end] = (0..end)
            .any(|start| ends[start] && !(start == 0 && end == name.len()) && words.contains(&name[start..end]));
    }
    ends[name.len()]
}

/// The directives of a file, each on one line, without the `#`. Comments
/// are left out, but for a file with raw strings: in one, what looks like the
/// start of a comment is none.
fn directives(text: &str) -> Vec<String> {
    let mut joined = String::with_capacity(text.len());
    // gcc knows `??/` for a backslash in ISO C, and lets blanks stand
    // between a backslash and the end of its line.
    for line in text.replace("??/", "\\").replace("??=", "#").replace("\r\n", "\n").split('\n') {
        match line.trim_end().strip_suffix('\\') {
            Some(start) => joined.push_str(start),
            None => {
                joined.push_str(line);
                joined.push('\n');
            }
        }
    }
    let raw_strings = joined.match_indices("R\"").next().is_some();
    let plain = if raw_strings { joined } else { without_comments(&joined) };
    let directive = |line: &str| {
        let line = line.trim_start();
        line.strip_prefix('#').or_else(|| line.strip_prefix("%:")).map(|rest| rest.trim_start().to_string())
    };
    plain.split(['\n', '\r']).filter_map(directive).collect()
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['/', '"', '\'']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let len = if let Some(comment) = rest.strip_prefix("/*") {
            out.push(' ');
            comment.find("*/").map_or(rest.len(), |end| end + 4)
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else {
            let len = if rest.starts_with('/') { 1 } else { literal_len(rest) };
            out.push_str(&rest[..len]);
            len
        };
        rest = &rest[len..];
    }
    out + rest
}

/// The length of the literal at the start of `rest`; one that nothing closes
/// ends with its line.
fn literal_len(rest: &str) -> usize {
    let quote = rest.as_bytes()[0];
    let mut escaped = false;
    for (at, b) in rest.bytes().enumerate().skip(1) {
        match b {
            b'\n' => return at,
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            _ if b == quote => return at + 1,
            _ => {}
        }
    }
    rest.len()
}

/// Words, strings, `<...>` behind a parenthesis, and single characters.
fn tokens(line: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut rest = line.trim_start();
    while let Some(first) = rest.chars().next() {
        let len = if is_word_char(first) {
            rest.find(|c: char| !is_word_char(c)).unwrap_or(rest.len())
        } else if first == '"' {
            // A path in quotes knows no escapes.
            rest[1..].find('"').map_or(rest.len(), |end| end + 2)
        } else if first == '<' && out.last() == Some(&"(") {
            rest.find('>').map_or(rest.len(), |end| end + 1)
        } else {
            first.len_utf8()
        };
        out.push(&rest[..len]);
        rest = rest[len..].trim_start();
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_word(token: &str) -> bool {
    token.starts_with(is_word_char)
}
