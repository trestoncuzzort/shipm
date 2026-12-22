//! Code that is not the same in the project's build as in a check.
//!
//! A check reads a unit without the flags that [`crate::flags`] calls
//! compared: `-O2`, `-fPIC`, `-march=`. Each defines macros, and new code can
//! return the old answer wherever `__OPTIMIZE__` is missing. So the unit is
//! preprocessed once more with those flags, and the two texts are compared,
//! file-scope item by item:
//!
//! - **The project's own code** must come out the same. Whatever does not, or
//!   uses what it declares, is `unknown`.
//! - **The system's headers** may differ, and do: under `-O2` glibc adds
//!   inline bodies and checked variants of its functions. A pull request
//!   cannot change them. It can still reach into them, with a macro or a
//!   function of its own that they use, and then they count as its code.
//! - **The system's function-like macros** may differ too (`htons`, the one
//!   inside `FD_SET`), and show up in the project's code. When something of
//!   the project differs, both texts are made again with those macros left
//!   unexpanded, and that comparison decides.
//!
//! "The system" is what gcc read from a folder under `/usr`, known by a name
//! the code cannot guess (see [`Alias`](crate::origin::Alias)), not what a
//! line marker or `-isystem` says.

use std::cell::OnceCell;
use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tree_sitter::{Node, Tree};

use crate::build::{first_lines, join_norm, Preprocessed, Preprocessor, Printed};
use crate::cfuncs::{function_name, parse};
use crate::flags::Flags;
use crate::floats;
use crate::git::Sources;
use crate::origin::Origins;
use crate::parsed::ParsedUnit;
use crate::probe::{declared, tokens, tokens_with_marks, How, Mark, Probe, Token, TokenKind};
use crate::sandbox::{self, Job};
use crate::tools::{self, Toolchain};

/// The macros the build's compared flags define, change or take away before
/// the first line of code is read.
#[derive(Debug, Clone, Default)]
pub struct BuildMacros {
    changed: BTreeSet<String>,
    /// For each flag that changes any on its own, which.
    by_flag: Vec<(String, BTreeSet<String>)>,
}

impl BuildMacros {
    /// Asks the compiler, in the sandbox: the flags come from the project.
    pub fn ask(tc: &Toolchain, flags: &Flags) -> Result<BuildMacros> {
        let dialect = |f: &&String| f.starts_with("-std=") || matches!(f.as_str(), "-ansi" | "-m64" | "-pthread");
        let applied: Vec<String> = flags.applied.iter().filter(dialect).cloned().collect();
        let plain = predefined(tc, &applied)?;
        let changed_by = |extra: &[String]| -> Result<BTreeSet<String>> {
            let there = predefined(tc, &[&applied, extra].concat())?;
            let one_way = |a: &BTreeMap<String, String>, b: &BTreeMap<String, String>| {
                a.iter().filter(|(name, text)| b.get(*name) != Some(text)).map(|(n, _)| n.clone()).collect::<Vec<_>>()
            };
            Ok(one_way(&plain, &there).into_iter().chain(one_way(&there, &plain)).collect())
        };
        let changed = changed_by(&flags.compared)?;
        let mut by_flag = Vec::new();
        if !changed.is_empty() {
            let alone: BTreeSet<&String> =
                flags.compared.iter().filter(|f| f.starts_with(['-']) && *f != "--param").collect();
            for flag in alone {
                let macros = changed_by(std::slice::from_ref(flag))?;
                if !macros.is_empty() {
                    by_flag.push((flag.clone(), macros));
                }
            }
        }
        Ok(BuildMacros { changed, by_flag })
    }

    /// Whether the preprocessor cannot tell the build from a check.
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    /// The flags that change one of `macros`, or any macro.
    fn flags_of(&self, macros: Option<&BTreeSet<&str>>) -> String {
        let matters = |set: &BTreeSet<String>| macros.is_none_or(|m| m.iter().any(|m| set.contains(*m)));
        let flags: Vec<&str> =
            self.by_flag.iter().filter(|(_, set)| matters(set)).map(|(f, _)| f.as_str()).take(4).collect();
        if flags.is_empty() {
            "the build's flags together".into()
        } else {
            format!("the build's {}", flags.join(" "))
        }
    }

    /// The flags that let the processor round `a * b + c` once.
    fn fuses(&self) -> Option<String> {
        let macros = BTreeSet::from(["__FP_FAST_FMA", "__FMA__", "__FMA4__", "__AVX512F__"]);
        macros.iter().any(|m| self.changed.contains(*m)).then(|| self.flags_of(Some(&macros)))
    }
}

/// The macros gcc defines on its own with `flags`.
fn predefined(tc: &Toolchain, flags: &[String]) -> Result<BTreeMap<String, String>> {
    let mut argv = vec![tc.cc.to_string_lossy().into_owned()];
    argv.extend(["-E", "-dM", "-w"].map(String::from));
    argv.extend(flags.iter().cloned());
    argv.extend(["-x", "c", "/dev/null"].map(String::from));
    let job = Job {
        argv: &argv,
        timeout: Duration::from_secs(60),
        memory_bytes: Some(sandbox::PREPROCESSOR_MEMORY_CAP_BYTES),
        ..Job::default()
    };
    let done = sandbox::run(tc, &job)?;
    if done.timed_out || !done.output.status.success() {
        bail!("the build's flags {} do not work here: {}", flags.join(" "), first_lines(&done.output.stderr));
    }
    let text = String::from_utf8_lossy(&done.output.stdout).into_owned();
    Ok(text.lines().filter_map(|l| Definition::read(l, Place::Compiler)).map(|d| (d.name, d.text)).collect())
}

/// The texts of a unit that only this comparison needs, with the macro
/// definitions in them. Both have the other values of [`crate::probe`],
/// which has compared them with the check's: code can ask for `__OPTIMIZE__`
/// and for a `__LINE__` of 0 at once, and then neither alone shows.
pub struct Texts {
    /// As the build preprocesses it.
    built: Printed,
    /// Without the build's flags.
    plain: Printed,
}

impl Texts {
    pub fn read(unit: &Preprocessor, flags: &Flags) -> Result<Texts> {
        let (built, plain) = std::thread::scope(|scope| {
            let built = tools::spawn(scope, || unit.with_definitions(&flags.compared));
            (built.join(), unit.with_definitions(&[]))
        });
        let built = built.map_err(|_| anyhow::anyhow!("preprocessing stopped"))?;
        Ok(Texts {
            built: built.with_context(|| format!("with the build's flags {}", flags.compared.join(" ")))?,
            plain: plain?,
        })
    }
}

/// Marks in `probe` what of `unit`, whose parse is `tree`, is not the same in
/// the build. `texts` is `None` when no macro differs; beside them stand the
/// text the probe compared the unit with, and the revision's files.
pub fn compare(
    probe: &mut Probe,
    unit: &ParsedUnit,
    tree: &Tree,
    flags: &Flags,
    macros: &BuildMacros,
    texts: Option<(&Texts, &str, &Preprocessor, &Sources)>,
) -> Result<()> {
    let mut marks = words_that_differ(unit, tree, flags, macros);
    if let Some((texts, other, preprocessor, sources)) = texts {
        let (comparison, [plain, built]) = Comparison::new(texts, other, preprocessor, sources, flags, macros)?;
        comparison.marks(&plain, &built, &mut marks)?;
    }
    probe.mark(unit, tree, marks);
    Ok(())
}

/// What the compiler answers differently when it optimizes: it has worked
/// more out by then.
const BUILTINS: &[&str] = &["__builtin_constant_p", "__builtin_object_size", "__builtin_dynamic_object_size"];

/// What means something else in the build without any macro.
fn words_that_differ(unit: &ParsedUnit, tree: &Tree, flags: &Flags, macros: &BuildMacros) -> Vec<Mark> {
    let text = unit.unit.text();
    let mark = |names: &[&str], value: String| Mark {
        names: Some(names.iter().map(|n| n.to_string()).collect()),
        how: How::Used,
        value,
        code: None,
    };
    let mut marks = Vec::new();
    if flags.iso_c() {
        // Later stages read gcc's dialect, where these are keywords. Code
        // that means the keyword cannot write it this way in ISO C.
        for word in ["asm", "typeof"] {
            if text.contains(word) {
                marks.push(mark(&[word], format!("the word {word} (a name, not a keyword, in the build's ISO C)")));
            }
        }
    }
    let optimizes = macros.changed.contains("__OPTIMIZE__");
    let fuses = macros.fuses().or_else(|| {
        let by = || if optimizes { macros.flags_of(None) } else { "the code's own optimize and target options".into() };
        ((optimizes || optimizes_itself(unit)) && picks_a_target(unit)).then(by)
    });
    if let Some(by) = fuses.filter(|_| flags.contracts()) {
        let value = format!("how a * b + c is rounded ({by} can do it in one step)");
        let types = ["float", "double", "_Float32", "_Float64", "_Float32x", "_Float16", "__bf16", "_Complex"];
        // A type can stand in the code without its name.
        for names in floats::unnamed(unit, tree) {
            marks.push(Mark { names, ..mark(&[], value.clone()) });
        }
        marks.push(mark(&types, value));
    }
    for (names, what) in floats::of_another_precision(unit, tree) {
        marks.push(Mark { names, ..mark(&[], what.to_string()) });
    }
    marks
}

/// Whether the code itself has a function compiled for another processor
/// (`__attribute__((target("fma")))`, `#pragma GCC target "fma"`).
fn picks_a_target(unit: &ParsedUnit) -> bool {
    let text = unit.unit.text();
    let mut last = ["", ""];
    text.contains("target")
        && project_tokens(text, &unit.origins).any(|t| {
            let word = if last[1] == "(" { last[0] } else { last[1] };
            let picks = t.kind == TokenKind::Text
                && matches!(word, "target" | "__target__" | "target_clones" | "__target_clones__");
            last = [last[1], t.text];
            picks
        })
}

/// Whether the code asks for optimization whatever the build does
/// (`__attribute__((optimize("O2")))`, `#pragma GCC optimize 2`).
fn optimizes_itself(unit: &ParsedUnit) -> bool {
    let text = unit.unit.text();
    text.contains("optimize")
        && project_tokens(text, &unit.origins).any(|t| matches!(t.text, "optimize" | "__optimize__"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Compiler,
    System,
    Project,
}

/// A `#define` or `#undef` line as gcc prints it.
#[derive(Debug, Clone)]
struct Definition {
    name: String,
    /// What it takes, for a function-like macro.
    params: Option<String>,
    /// All of it after the name.
    text: String,
    place: Place,
}

impl Definition {
    fn read(line: &str, place: Place) -> Option<Definition> {
        let (rest, defines) = match line.strip_prefix("#define ") {
            Some(rest) => (rest, true),
            None => (line.strip_prefix("#undef ")?, false),
        };
        let end = rest.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(rest.len());
        let (name, text) = rest.split_at(end);
        let params = text.strip_prefix('(').and_then(|t| t.split_once(')')).map(|(params, _)| params.to_string());
        let text = if defines { text.trim_end().to_string() } else { "#undef".into() };
        Some(Definition { name: name.to_string(), params, text, place })
    }

    /// `#define inline __inline`: older projects do that, and it changes
    /// nothing in a header that uses the word.
    fn respells_a_keyword(&self) -> bool {
        const WORDS: &[&str] = &[
            "inline",
            "__inline",
            "__inline__",
            "const",
            "__const",
            "volatile",
            "restrict",
            "__restrict",
            "__restrict__",
        ];
        WORDS.contains(&self.name.as_str()) && tokens(&self.text).all(|t| WORDS.contains(&t.text) || t.text == "#undef")
    }
}

/// Takes the definitions out of a unit, and leaves empty lines for them.
fn take_definitions(unit: Preprocessed) -> (Preprocessed, Vec<Definition>) {
    let mut text = String::with_capacity(unit.text.len());
    let mut found = Vec::new();
    // gcc prints its own first; code can name a file as it likes later on.
    let mut compiler = true;
    for (line, number) in unit.text.split_inclusive('\n').zip(1..) {
        let place = if unit.origins.is_outside(number, number) { Place::System } else { Place::Project };
        let Some(mut definition) = Definition::read(line, place) else {
            text.push_str(line);
            continue;
        };
        compiler = compiler && unit.origins.at(number).is_some_and(|(file, _)| file == "<built-in>");
        if compiler {
            definition.place = Place::Compiler;
        }
        found.push(definition);
        text.push('\n');
    }
    (Preprocessed { text, ..unit }, found)
}

/// An item at file scope.
struct Item<'t> {
    node: Node<'t>,
    /// Its tokens, as a number.
    key: u64,
    /// All of it stands in the system's headers.
    system: bool,
    /// Some of it does.
    touches_system: bool,
}

/// One text of the unit.
struct Side<'a> {
    text: &'a str,
    marked: &'a str,
    origins: &'a Origins,
    items: Vec<Item<'a>>,
}

impl<'a> Side<'a> {
    /// `tree` is the parse of `text`; `marked` is the same text with the
    /// marks still in it.
    fn new(text: &'a str, marked: &'a str, origins: &'a Origins, tree: &'a Tree, keys: &RandomState) -> Side<'a> {
        let root = tree.root_node();
        let lines = |n: &Node| (n.start_position().row as u32 + 1, n.end_position().row as u32 + 1);
        let mut cursor = root.walk();
        let items = root.children(&mut cursor).map(|node| {
            let mut key = keys.build_hasher();
            for t in tokens_with_marks(&marked[node.byte_range()]) {
                key.write(t.text.as_bytes());
                key.write_u8(0xff);
            }
            let (first, mut last) = lines(&node);
            // A directive ends at the start of the line after it.
            if last > first && node.end_position().column == 0 {
                last -= 1;
            }
            let (system, touches_system) = (origins.is_outside(first, last), origins.touches_outside(first, last));
            Item { node, key: key.finish(), system, touches_system }
        });
        let items = items.collect();
        Side { text, marked, origins, items }
    }

    /// The tokens of an item.
    fn code(&self, item: &Item) -> String {
        tokens(&self.text[item.node.byte_range()]).map(|t| t.text).collect::<Vec<_>>().join(" ")
    }

    fn declared(&self, item: &Item) -> Option<BTreeSet<String>> {
        declared(item.node, self.text)
    }

    /// What an item of the system's headers declares, and whether that is
    /// certain. The parser does not understand each of glibc's
    /// declarations, but all have one form: the name of a function is the
    /// first word before a parenthesis, attributes aside.
    fn declared_by_system(&self, item: &Item) -> (Option<BTreeSet<String>>, bool) {
        const ASIDE: &[&str] = &["__attribute__", "__attribute", "__asm__", "__asm", "asm", "__typeof__", "_Alignas"];
        let names = self.declared(item);
        let misread =
            |names: &BTreeSet<String>| names.iter().any(|n| ASIDE.contains(&n.as_str()) || n == "__extension__");
        if DECLARATIONS.contains(&item.node.kind()) && !item.node.has_error() && !names.as_ref().is_some_and(misread) {
            return (names, true);
        }
        let (mut depth, mut before, mut aside) = (0usize, "", false);
        for t in tokens(&self.text[item.node.byte_range()]) {
            match t.text {
                "(" if depth == 0 && !aside && !before.is_empty() => {
                    return (Some(BTreeSet::from([before.to_string()])), true)
                }
                "(" => depth += 1,
                ")" => {
                    depth = depth.saturating_sub(1);
                    aside = aside && depth > 0;
                }
                word if depth == 0 => {
                    aside = ASIDE.contains(&word);
                    before = if t.kind == TokenKind::Word && !aside { word } else { "" };
                }
                _ => {}
            }
        }
        (names, false)
    }

    fn project_tokens(&self) -> impl Iterator<Item = &'a str> + 'a {
        project_tokens(self.marked, self.origins).map(|t| t.text)
    }

    fn project(&self) -> Vec<&Item<'a>> {
        self.items.iter().filter(|i| !i.system).collect()
    }
}

/// The tokens on the project's own lines, however the parser reads them.
fn project_tokens<'a>(text: &'a str, origins: &'a Origins) -> impl Iterator<Item = Token<'a>> + 'a {
    let (mut line, mut at) = (1, 0);
    tokens_with_marks(text).filter(move |t| {
        line += text.as_bytes()[at..t.start].iter().filter(|b| **b == b'\n').count() as u32;
        at = t.start;
        !origins.is_outside(line, line)
    })
}

/// How often each key is among `items`.
fn count<'i>(items: impl Iterator<Item = &'i Item<'i>>) -> HashMap<u64, usize> {
    let mut count = HashMap::new();
    for item in items {
        *count.entry(item.key).or_default() += 1;
    }
    count
}

/// The most cells the table of [`unmatched`] may have.
const MATCH_CELLS: usize = 1 << 24;

/// The project's items that are not the same in both, or `None` when that is
/// too much work to tell.
fn differing<'i, 't>(a: &'i Side<'t>, b: &'i Side<'t>) -> Option<[Vec<&'i Item<'t>>; 2]> {
    if a.project_tokens().eq(b.project_tokens()) {
        return Some(Default::default());
    }
    unmatched(&a.project(), &b.project())
}

/// The items of each list that are not in the longest common sequence of
/// both; `None` when that is too much work.
fn unmatched<'i, 't>(a: &[&'i Item<'t>], b: &[&'i Item<'t>]) -> Option<[Vec<&'i Item<'t>>; 2]> {
    let from = a.iter().zip(b).take_while(|(x, y)| x.key == y.key).count();
    let (a, b) = (&a[from..], &b[from..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x.key == y.key).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    if a.is_empty() || b.is_empty() {
        return Some([a.to_vec(), b.to_vec()]);
    }
    let width = b.len() + 1;
    if (a.len() + 1).checked_mul(width).is_none_or(|cells| cells > MATCH_CELLS) {
        return None;
    }
    // longest[i * width + j]: how much a[i..] and b[j..] share.
    let mut longest = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            longest[i * width + j] = if a[i].key == b[j].key {
                longest[(i + 1) * width + j + 1] + 1
            } else {
                longest[(i + 1) * width + j].max(longest[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut alone = [Vec::new(), Vec::new()];
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i].key == b[j].key {
            (i, j) = (i + 1, j + 1);
        } else if j == b.len() || i < a.len() && longest[(i + 1) * width + j] >= longest[i * width + j + 1] {
            alone[0].push(a[i]);
            i += 1;
        } else {
            alone[1].push(b[j]);
            j += 1;
        }
    }
    Some(alone)
}

/// The kinds of items whose declared names are read one by one.
const DECLARATIONS: &[&str] =
    &["function_definition", "declaration", "type_definition", "struct_specifier", "union_specifier", "enum_specifier"];

/// The most that is read of a unit's source files, all of them together, to
/// name a macro in them.
pub(crate) const SOURCE_BYTES: u64 = 16 << 20;

/// A source file without its comments.
struct Source {
    text: String,
    /// Where each line starts.
    lines: Vec<u32>,
}

impl Source {
    fn new(bytes: &[u8]) -> Source {
        let text = without_comments(&String::from_utf8_lossy(bytes));
        let mut lines = Vec::with_capacity(text.bytes().filter(|b| *b == b'\n').count() + 1);
        lines.push(0);
        lines.extend(text.bytes().zip(1..).filter(|(b, _)| *b == b'\n').map(|(_, next)| next));
        Source { text, lines }
    }

    /// The words of the lines `first` to `last`, counted from 1.
    fn words(&self, first: u32, last: u32) -> impl Iterator<Item = &str> {
        let start = |line: u32| self.lines.get(line as usize).map_or(self.text.len(), |at| *at as usize);
        let from = start(first.max(1) - 1);
        let text = &self.text[from..start(last).max(from)];
        text.lines().flat_map(tokens).filter(|t| t.kind == TokenKind::Word).map(|t| t.text)
    }
}

struct Comparison<'a> {
    preprocessor: &'a Preprocessor<'a>,
    /// The files of this revision.
    revision: &'a Sources<'a>,
    flags: &'a Flags,
    macros: &'a BuildMacros,
    /// The files the unit is made of, by the names the code gives them.
    files: Vec<String>,
    /// Every definition without the build's flags, and with them.
    definitions: [Vec<Definition>; 2],
    /// Macros and functions that are the project's.
    own: HashSet<String>,
    /// Those, and the system's macros that lead to one.
    leads: OnceCell<HashSet<String>>,
    keys: RandomState,
    /// Those of `files` that git tracks, by their paths in the repository.
    sources: OnceCell<HashMap<String, Source>>,
    /// The macros of the build that a file of the project in this unit names.
    words: OnceCell<BTreeSet<String>>,
}

impl<'a> Comparison<'a> {
    fn new(
        texts: &Texts,
        other: &str,
        preprocessor: &'a Preprocessor<'a>,
        revision: &'a Sources<'a>,
        flags: &'a Flags,
        macros: &'a BuildMacros,
    ) -> Result<(Comparison<'a>, [Preprocessed; 2])> {
        let (built, theirs) = take_definitions(texts.built.unit());
        let (plain, ours) = take_definitions(texts.plain.unit());
        // The definitions are only worth something if they are this unit's.
        if !same_tokens(&plain.text, other) {
            bail!("printing the macro definitions changes the code");
        }
        let own = ours.iter().chain(&theirs).filter(|d| d.place == Place::Project && !d.respells_a_keyword());
        let own = own.map(|d| d.name.clone()).collect();
        let comparison = Comparison {
            preprocessor,
            revision,
            flags,
            macros,
            files: plain.origins.files().to_vec(),
            definitions: [ours, theirs],
            own,
            leads: OnceCell::new(),
            keys: RandomState::new(),
            sources: OnceCell::new(),
            words: OnceCell::new(),
        };
        Ok((comparison, [plain, built]))
    }

    fn marks(mut self, plain: &Preprocessed, built: &Preprocessed, marks: &mut Vec<Mark>) -> Result<()> {
        // The parser does not read the marks.
        let texts = [plain.text.replace('@', " "), built.text.replace('@', " ")];
        let trees = std::thread::scope(|scope| {
            let theirs = tools::spawn(scope, || parse(&texts[1]));
            [parse(&texts[0]), theirs.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the parser stopped")))]
        });
        let [our_tree, their_tree] = trees;
        let (our_tree, their_tree) = (our_tree?, their_tree?);
        let ours = Side::new(&texts[0], &plain.text, &plain.origins, &our_tree, &self.keys);
        let theirs = Side::new(&texts[1], &built.text, &built.origins, &their_tree, &self.keys);
        for side in [&ours, &theirs] {
            let functions = side.items.iter().filter(|i| !i.system && i.node.kind() == "function_definition");
            self.own.extend(functions.filter_map(|i| function_name(i.node, side.text.as_bytes())));
        }
        self.system_items(&ours, &theirs, marks);

        let Some([a, b]) = differing(&ours, &theirs) else {
            marks.push(self.everything());
            return Ok(());
        };
        let asks = self.macros.changed.contains("__OPTIMIZE__") && ours.project_tokens().any(|t| BUILTINS.contains(&t));
        let differ = !(a.is_empty() && b.is_empty());
        if !differ && !asks {
            return Ok(());
        }
        match self.with_system_macros_left(plain, built, asks)? {
            Some(found) => marks.extend(found),
            None => {
                marks.extend(self.project_marks(&ours, &a));
                marks.extend(self.project_marks(&theirs, &b));
                let words = BUILTINS.iter().filter(|_| asks);
                marks.extend(words.map(|b| self.builtin(b, Some(BTreeSet::from([b.to_string()])))));
            }
        }
        Ok(())
    }

    fn builtin(&self, builtin: &str, names: Option<BTreeSet<String>>) -> Mark {
        let by = self.macros.flags_of(Some(&BTreeSet::from(["__OPTIMIZE__"])));
        Mark { names, how: How::Used, value: format!("{builtin} ({by})"), code: None }
    }

    fn everything(&self) -> Mark {
        let code = Some(String::new());
        Mark { names: None, how: How::Tested, value: self.value(&BTreeSet::new()), code }
    }

    fn project_marks(&self, side: &Side, alone: &[&Item]) -> Vec<Mark> {
        let mark = |item: &&Item| {
            // A pragma inside a function can act on what follows it too.
            let directive = tokens(&side.text[item.node.byte_range()]).any(|t| t.text == "#");
            let names = side.declared(item).filter(|_| !directive);
            let value = self.value(&self.source_words(side, item, 0));
            Mark { names, how: How::Tested, value, code: Some(side.code(item)) }
        };
        alone.iter().map(mark).collect()
    }

    /// Marks the items of the system's headers that the project could have
    /// had a hand in.
    fn system_items(&self, ours: &Side, theirs: &Side, marks: &mut Vec<Mark>) {
        let [in_ours, in_theirs] = [ours, theirs].map(|s| count(s.items.iter().filter(|i| i.touches_system)));
        let mut alone: [Vec<&Item>; 2] = Default::default();
        let mut shared: BTreeSet<String> = BTreeSet::new();
        for (k, (side, other)) in [(ours, &in_theirs), (theirs, &in_ours)].into_iter().enumerate() {
            let mut left = other.clone();
            for item in side.items.iter().filter(|i| i.touches_system) {
                match left.get_mut(&item.key).filter(|n| **n > 0) {
                    Some(n) => {
                        *n -= 1;
                        if k == 0 {
                            shared.extend(side.declared_by_system(item).0.into_iter().flatten());
                        }
                    }
                    None => alone[k].push(item),
                }
            }
        }
        let names = |k: usize, side: &Side| -> BTreeSet<String> {
            alone[k].iter().filter_map(|i| side.declared_by_system(i).0).flatten().collect()
        };
        let declared = [names(0, ours), names(1, theirs)];
        for (k, side) in [ours, theirs].into_iter().enumerate() {
            // Declared in one text and not in the other: a header is read
            // only there. From an item that is not understood come all its
            // words, so those must be nowhere in the other text.
            let mut missing: BTreeSet<String> = BTreeSet::new();
            let there: OnceCell<HashSet<&str>> = OnceCell::new();
            for item in &alone[k] {
                let (names, certain) = side.declared_by_system(item);
                missing.extend(names.into_iter().flatten().filter(|n| match certain {
                    true => !declared[1 - k].contains(n) && !shared.contains(n),
                    false => {
                        let other = [theirs, ours][k].text;
                        !there.get_or_init(|| tokens(other).map(|t| t.text).collect()).contains(n.as_str())
                    }
                }));
            }
            if !missing.is_empty() {
                let (value, code) = (self.value(&BTreeSet::new()), Some(String::new()));
                marks.push(Mark { names: Some(missing), how: How::Tested, value, code });
            }
            for item in &alone[k] {
                let text = tokens(&side.text[item.node.byte_range()]).map(|t| t.text.to_string());
                let words = self.source_words(side, item, 6).into_iter().chain(text).collect();
                if self.reaches_project(&words) {
                    let value = self.value(&BTreeSet::new());
                    let (names, code) = (side.declared_by_system(item).0, Some(side.code(item)));
                    marks.push(Mark { names, how: How::Used, value, code });
                }
            }
        }
        // A `#pragma pack` of the project acts on the headers read after it.
        let acts = |side: &Side, item: &Item| {
            let mut words = tokens(&side.text[item.node.byte_range()]).map(|t| t.text).skip(2);
            let word = words.next().unwrap_or_default();
            item.node.kind().starts_with("preproc")
                && !(matches!(word, "once" | "message" | "STDC") || word == "GCC" && words.next() == Some("diagnostic"))
        };
        let before = |side: &Side, other: &HashMap<u64, usize>| {
            let (mut sum, mut sums) = (0u64, Vec::new());
            for item in &side.items {
                if item.system && other.contains_key(&item.key) {
                    sum = sum.wrapping_add(item.key);
                } else if !item.system && acts(side, item) {
                    sums.push(sum);
                }
            }
            sums
        };
        if before(ours, &in_theirs) != before(theirs, &in_ours) {
            marks.push(self.everything());
        }
    }

    /// Whether code of the system's headers that holds `words` can come to
    /// use a macro or a function of the project, directly or through other
    /// macros.
    fn reaches_project(&self, words: &BTreeSet<String>) -> bool {
        let leads = self.leads.get_or_init(|| self.leading_to(self.own.clone()));
        words.iter().any(|w| leads.contains(w))
    }

    /// `words` and the macros, not the project's, that lead to one of them.
    fn leading_to(&self, words: HashSet<String>) -> HashSet<String> {
        let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
        for d in self.definitions.iter().flatten().filter(|d| d.place != Place::Project) {
            for t in tokens(&d.text).filter(|t| t.kind == TokenKind::Word) {
                users.entry(t.text).or_default().push(&d.name);
            }
        }
        let mut queue: Vec<String> = words.iter().cloned().collect();
        let mut leads = words;
        while let Some(word) = queue.pop() {
            for user in users.get(word.as_str()).into_iter().flatten() {
                if leads.insert(user.to_string()) {
                    queue.push(user.to_string());
                }
            }
        }
        leads
    }

    /// Compares both texts again with the system's function-like macros that
    /// differ left as they are written, and with `asks` also those that use
    /// one of [`BUILTINS`] (`roundup`), which give the same either way. `None` when there are none, or when
    /// gcc's two-step preprocessing does not give this unit's code
    /// (`_Pragma("pop_macro(...)")` acts too late in it).
    fn with_system_macros_left(
        &self,
        plain: &Preprocessed,
        built: &Preprocessed,
        asks: bool,
    ) -> Result<Option<Vec<Mark>>> {
        let texts = |k: usize| {
            let mut texts: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            for d in self.definitions[k].iter().filter(|d| d.place == Place::System && d.params.is_some()) {
                texts.entry(&d.name).or_default().insert(&d.text);
            }
            texts
        };
        let (ours, theirs) = (texts(0), texts(1));
        let asking =
            if asks { self.leading_to(BUILTINS.iter().map(|b| b.to_string()).collect()) } else { HashSet::new() };
        let left = |n: &&&str| ours.get(**n) != theirs.get(**n) || asking.contains(**n);
        let candidates = ours.keys().chain(theirs.keys()).filter(left);
        let names: BTreeSet<&str> =
            candidates.copied().filter(|n| !self.reaches_project(&BTreeSet::from([n.to_string()]))).collect();
        if names.is_empty() {
            return Ok(None);
        }
        let printed =
            [self.preprocessor.directives_only(&[])?, self.preprocessor.directives_only(&self.flags.compared)?];
        // Another mark in each text: a string made from the macro differs too.
        let left = [leave(&printed[0], &names, "@"), leave(&printed[1], &names, "@@")];
        let mut units = Vec::new();
        for text in printed.iter().chain(&left) {
            units.push(self.preprocessor.expand(text)?);
        }
        if !same_tokens(&units[0].text, &plain.text) || !same_tokens(&units[1].text, &built.text) {
            return Ok(None);
        }
        let texts = [units[2].text.replace('@', " "), units[3].text.replace('@', " ")];
        let trees = [parse(&texts[0])?, parse(&texts[1])?];
        let side = |k: usize| Side::new(&texts[k], &units[k + 2].text, &units[k + 2].origins, &trees[k], &self.keys);
        let (ours, theirs) = (side(0), side(1));
        let Some([a, b]) = differing(&ours, &theirs) else { return Ok(Some(vec![self.everything()])) };
        let mut marks = [self.project_marks(&ours, &a), self.project_marks(&theirs, &b)].concat();
        for item in ours.items.iter().filter(|i| asks && !i.system) {
            let mut words = tokens(&ours.text[item.node.byte_range()]).map(|t| t.text);
            if let Some(builtin) = words.find(|w| BUILTINS.contains(w)) {
                marks.push(self.builtin(builtin, ours.declared(item)));
            }
        }
        Ok(Some(marks))
    }

    /// What a reason says the code depends on: the macros of the build among
    /// `words`, else among the words of the project's files.
    fn value(&self, words: &BTreeSet<String>) -> String {
        let among = |words: &BTreeSet<String>| -> Vec<String> {
            self.macros.changed.iter().filter(|m| words.contains(*m)).take(3).cloned().collect()
        };
        let mut named = among(words);
        if named.is_empty() {
            named = among(self.words.get_or_init(|| self.project_words()));
        }
        if named.is_empty() {
            return format!("a macro that {} changes", self.macros.flags_of(None));
        }
        let by = self.macros.flags_of(Some(&named.iter().map(String::as_str).collect()));
        format!("{} ({by})", named.join(" or "))
    }

    fn project_words(&self) -> BTreeSet<String> {
        let words = self.sources().values().flat_map(|source| source.words(1, u32::MAX));
        words.filter(|word| self.macros.changed.contains(*word)).map(String::from).collect()
    }

    /// The words of the source lines `item` comes from, and of `more` lines
    /// after them.
    fn source_words(&self, side: &Side, item: &Item, more: u32) -> BTreeSet<String> {
        let row = |row: usize| side.origins.at(row as u32 + 1);
        let from = row(item.node.start_position().row);
        let to = row(item.node.end_position().row);
        match (from, to) {
            (Some((file, first)), Some((end, last))) if file == end => {
                self.words_in(file, first, last.max(first).saturating_add(more))
            }
            (Some((file, first)), _) => self.words_in(file, first, first.saturating_add(more)),
            _ => BTreeSet::new(),
        }
    }

    fn words_in(&self, file: &str, first: u32, last: u32) -> BTreeSet<String> {
        let source = self.sources().get(&self.path_of(file));
        source.into_iter().flat_map(|source| source.words(first, last)).map(String::from).collect()
    }

    /// The code names these files itself, in line markers, and can name any.
    /// So git is asked for them, and only those it tracks are read: a macro
    /// in another one is not named in a reason.
    fn sources(&self) -> &HashMap<String, Source> {
        self.sources.get_or_init(|| {
            let paths: BTreeSet<String> = self.files.iter().map(|file| self.path_of(file)).collect();
            let read = self.revision.read(&paths, SOURCE_BYTES);
            read.into_iter().map(|(path, bytes)| (path.clone(), Source::new(&bytes))).collect()
        })
    }

    /// `file` as a path in the repository, however it is spelled.
    fn path_of(&self, file: &str) -> String {
        // Another absolute name stays one, and is no file of the repository.
        let worktree = self.preprocessor.worktree.to_string_lossy();
        join_norm(".", file.strip_prefix(&*worktree).map_or(file, |inside| inside.trim_start_matches('/')))
    }
}

fn same_tokens(a: &str, b: &str) -> bool {
    tokens_with_marks(a).map(|t| t.text).eq(tokens_with_marks(b).map(|t| t.text))
}

/// Whether two builds of one file compile the same code: the same tokens, but
/// for `__attribute__((visibility("...")))`, which says what a shared library
/// exports and nothing about what a function does.
pub(crate) fn same_in_both_builds(a: &str, b: &str) -> bool {
    let read = |text| {
        let all: Vec<Token> = tokens_with_marks(text).collect();
        let mut kept = Vec::new();
        let mut at = 0;
        while at < all.len() {
            let words = all[at..].iter().take(9).map(|t| t.text).collect::<Vec<_>>();
            match words[..] {
                ["__attribute__", "(", "(", "visibility" | "__visibility__", "(", level, ")", ")", ")"]
                    if level.starts_with('"') =>
                {
                    at += words.len();
                }
                _ => {
                    kept.push(words[0]);
                    at += 1;
                }
            }
        }
        kept
    };
    read(a) == read(b)
}

/// `source` with its comments blanked, line for line.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match (quote, c, chars.peek()) {
            (None, '/', Some('*')) => {
                let mut last = ' ';
                chars.next();
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    if c == '\n' {
                        out.push(c);
                    }
                    last = c;
                }
                out.push(' ');
            }
            (None, '/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            (Some(_), '\\', Some(_)) => {
                out.push(c);
                out.extend(chars.next());
            }
            _ => {
                if quote == Some(c) || c == '\n' {
                    quote = None;
                } else if quote.is_none() && matches!(c, '"' | '\'') {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}

/// The text with each macro in `names` defined as itself and `mark`.
fn leave(printed: &Printed, names: &BTreeSet<&str>, mark: &str) -> Printed {
    let mut text = String::with_capacity(printed.text.len());
    for line in printed.text.split_inclusive('\n') {
        let definition = Definition::read(line, Place::System).filter(|d| names.contains(d.name.as_str()));
        match definition.and_then(|d| Some((d.name, d.params?))) {
            Some((name, params)) => {
                let given: Vec<&str> = params
                    .split(',')
                    .map(|p| match p.trim() {
                        "..." => "__VA_ARGS__",
                        named => named.trim_end_matches("..."),
                    })
                    .collect();
                text.push_str(&format!("#define {name}({params}) {name}{mark}({})\n", given.join(",")));
            }
            None => text.push_str(line),
        }
    }
    printed.with_text(text)
}
