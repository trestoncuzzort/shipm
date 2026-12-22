//! Whether the model checker takes the types a function uses for what gcc
//! takes them for.
//!
//! A `same` rests on CBMC reading the code as gcc compiles it, and for some
//! types it does not: `mode(DI)` makes a type 8 bytes long for gcc and says
//! nothing to CBMC, a bit-field that does not fit begins in the next word for
//! gcc and right behind the one before for CBMC, a `long double` has 64 digits
//! on x86-64 and 113 in the model. A list of such cases would lack the one
//! nobody has found yet, so shipm measures instead. For what the compared
//! function reaches it writes down questions whose answers are constants
//! (how large the type is, where a member lies, what `sizeof` gives here).
//! gcc answers them as data in the assembly it prints; then goto-cc, which
//! builds the model, gets the same questions with gcc's answers as
//! `_Static_assert`s, and refuses the first that does not hold for it. Where a
//! bit-field lies no constant expression tells, so gcc prints a structure in
//! which all bits of that member are set, and CBMC is asked for its bytes.
//!
//! The questions stand among the declarations the function uses, so what
//! asks them is code from the pull request: both compilers run in the
//! sandbox, and nothing they build is run at all.
//!
//! What this says can only turn a `same` into `unknown`. A question that
//! cannot be asked, or an answer that cannot be read, does so too.

mod body;
mod dwarf;
mod enums;
pub mod outside;
pub mod promises;
mod read;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::cbmc::{crashed, parse_json, said, Status, MEMORY_CAP_BYTES};
use crate::endings;
use crate::names::Tag;
use crate::sandbox::{self, Folder, Job};
use crate::tools::{self, Finished, Toolchain};

use body::{question, write, Question, Spot};
use read::{
    declaration, enumerators, lex, mates, members, records, spelled, Declared, Item, Kind, Record, Shape, Token,
    ALIGNAS, ATTRIBUTE,
};

pub use enums::Enums;
pub use read::{members_named_by_offsetof, Index};

/// Built-in types that not every compiler has, or not every one alike.
/// `long double` is the other one.
#[rustfmt::skip]
const ODD_TYPES: &[&str] = &[
    "__int128", "__int128_t", "__uint128_t", "_Float16", "_Float32", "_Float64", "_Float128", "_Float32x",
    "_Float64x", "__float80", "__float128", "__bf16", "__ibm128", "_Decimal32", "_Decimal64", "_Decimal128",
    "_BitInt",
];

/// One question: what it is about, and the constant that answers it.
#[derive(Debug, Clone)]
struct Ask {
    about: String,
    value: String,
}

/// Questions about one thing, asked in one place.
#[derive(Debug, Clone)]
struct Fact {
    /// What a reason calls it.
    what: String,
    spot: Place,
    /// Declarations the questions are asked behind.
    setup: String,
    asks: Vec<Ask>,
    /// The bit-fields of a structure whose place is asked for, by the way to
    /// each from the structure.
    bits: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// In a function of shipm's behind all the code.
    Behind,
    /// In the body of the function that is this item of the unit. Nothing
    /// that CBMC has to run may stand there: only `shipm_types` is run.
    Inside(u32, Spot),
    /// In a function of shipm's right behind this item, where the packing is
    /// the item's.
    After(u32),
}

/// What gcc answered: a number for each question, and for each bit-field the
/// bytes that hold it, by their offsets.
type Answers = BTreeMap<usize, (Vec<u64>, Vec<Vec<u8>>)>;

/// One version of the code, for [`differ`].
#[derive(Clone, Copy)]
pub struct Version<'a> {
    pub unit: &'a str,
    pub index: &'a Index,
}

impl Version<'_> {
    /// The items of the unit that `function` uses, by the names in them, or
    /// `None` when the unit does not define it.
    fn reached(&self, function: &str) -> Option<BTreeSet<u32>> {
        let Version { unit, index } = *self;
        let mut queue: Vec<u32> = index.named(function).to_vec();
        queue.iter().find(|id| index.items[**id as usize].body.is_some())?;
        let mut reached: BTreeSet<u32> = BTreeSet::new();
        let mut seen: HashSet<&str> = HashSet::new();
        while let Some(id) = queue.pop() {
            if !reached.insert(id) {
                continue;
            }
            for word in lex(&unit[index.items[id as usize].span.clone()]).iter().filter(|t| t.kind == Kind::Word) {
                if seen.insert(word.text) {
                    queue.extend(index.named(word.text));
                }
            }
        }
        Some(reached)
    }
}

/// What the model checker is given of one version: the same code, where names
/// that both versions have are told apart.
#[derive(Debug, Clone)]
pub struct Model {
    text: String,
    function: String,
    /// What the renamed names end with.
    suffix: String,
    /// The names of shipm's that stand in for others, each with the one in the
    /// source. The longest come first.
    stand_ins: Vec<(String, String)>,
    /// How many declarations of these are added (see [`endings::front`]).
    added: usize,
    enums: Enums,
}

impl Model {
    /// `function` and `suffix` as they are in `text`.
    pub fn of(text: &str, function: &str, suffix: &str, tag: &Tag) -> Model {
        let enums = Enums::of(text, tag);
        let (text, function, suffix) = (text.into(), function.into(), suffix.into());
        Model { text, function, suffix, stand_ins: Vec::new(), added: 0, enums }
    }

    /// The same where names stand in for others and the first `added` of them
    /// are declared in front.
    pub fn with_stand_ins(self, mut stand_ins: Vec<(String, String)>, added: usize) -> Model {
        stand_ins.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        Model { stand_ins, added, ..self }
    }

    /// See [`Enums::tell`].
    pub fn tell(&self, text: &str) -> Result<String> {
        self.enums.tell(text)
    }

    /// `text`, a part of the model's, by the names in the source.
    fn in_source(&self, text: &str) -> String {
        let text = self.ending(text, "");
        self.stand_ins.iter().fold(text, |text, (name, source)| text.replace(name, source))
    }

    /// `text` with `with` in place of the suffix.
    fn ending(&self, text: &str, with: &str) -> String {
        if self.suffix.is_empty() {
            return text.to_string();
        }
        text.replace(&self.suffix, with)
    }
}

/// Why nothing the model checker says of `function` holds for the program gcc
/// builds, or `None`: it takes some type for something else. gcc is asked
/// about each version as it is, and the model checker about the text of its
/// [`Model`], which is what it compares: a type that only the one or only the
/// other has is seen like that. `dir` is a folder for this alone.
pub fn differ(
    tc: &Toolchain,
    dir: &Path,
    function: &str,
    versions: [Version; 2],
    models: &[Model; 2],
    left: Duration,
) -> Option<String> {
    let deadline = Instant::now() + left;
    let tag = Tag::of(&versions.map(|v| v.unit));
    let indexes = [0, 1].map(|k| Index::read(&models[k].text));
    let side = |k: usize| Side { real: versions[k], model: &models[k], index: &indexes[k] };
    let ask = |k: usize| -> Result<Measured> {
        let dir = dir.join(["old", "new"][k]);
        fs::create_dir_all(&dir)?;
        Asking { tc, dir: &dir, tag: &tag, deadline }.differ(function, side(k))
    };
    // Most changes leave every declaration alone, and then one version's
    // answers are the other's.
    let texts = [0, 1].map(|k| side(k).texts(function, &tag));
    let alike = matches!(&texts, [Some(old), Some(new)] if old == new);
    let mut found = std::thread::scope(|scope| {
        let old = (!alike).then(|| tools::spawn(scope, || ask(0)));
        let new = ask(1);
        let old = old.map(|old| old.join().unwrap_or_else(|_| bail!("reading the types stopped")));
        [old, Some(new)]
    });
    // They were compared without the declarations that had to be added.
    if found[0].is_none() && !matches!(found[1], Some(Ok(Measured { whole: false, .. }))) {
        found[0] = Some(ask(0));
    }
    found.into_iter().flatten().find_map(|found| {
        found.map(|found| found.differs).unwrap_or_else(|e| {
            Some(format!("the types it uses could not be measured: {}", tag.remove(&format!("{e:#}"))))
        })
    })
}

/// What was found for one version.
struct Measured {
    differs: Option<String>,
    /// All declarations of the file were needed.
    whole: bool,
}

/// One version as gcc and as the model checker are asked about it.
#[derive(Clone, Copy)]
struct Side<'a> {
    real: Version<'a>,
    model: &'a Model,
    index: &'a Index,
}

impl<'a> Side<'a> {
    /// The questions in the code that gcc reads, and the same in that of the
    /// model. A name leads to different declarations in the two (a member can
    /// be called like a function), so both have what either of them leads to.
    fn probes(&self, function: &str, whole: bool) -> Result<[Probe<'a>; 2]> {
        let given = Version { unit: &self.model.text, index: self.index };
        // The declarations that only the model has are kept there, and nothing
        // is asked about them.
        let front = endings::front(given.unit);
        let first = given.index.items.partition_point(|item| item.span.start < front) as u32;
        let added = first..first + self.model.added as u32;
        if given.index.items.len() != self.real.index.items.len() + self.model.added {
            bail!("the model checker is given other code");
        }
        let mut reached = self.real.reached(function).context("the function was not found")?;
        let in_model = given.reached(&self.model.function).context("the function was not found in the model")?;
        let in_model = in_model.into_iter().filter(|id| !added.contains(id));
        reached.extend(in_model.map(|id| if id < first { id } else { id - added.len() as u32 }));
        let real = Probe::of(self.real, &reached, whole);
        let reached = reached.into_iter().map(|id| if id < first { id } else { id + added.len() as u32 }).collect();
        let mut model = Probe::of(given, &reached, whole);
        model.kept.extend(added);
        Ok([real, model])
    }

    /// Both texts without answers. They are the same for two versions when all
    /// that is asked is: the suffixes, which nothing else can end with, become
    /// one, and a name that only one of the versions renames stays different.
    fn texts(&self, function: &str, tag: &Tag) -> Option<[String; 2]> {
        let [real, model] = self.probes(function, false).ok()?;
        let model = self.model.tell(&model.text(tag, None)).ok()?;
        Some([real.text(tag, None), self.model.ending(&model, "__shipm")])
    }
}

struct Asking<'a> {
    tc: &'a Toolchain,
    dir: &'a Path,
    tag: &'a Tag,
    deadline: Instant,
}

impl Asking<'_> {
    fn differ(&self, function: &str, side: Side) -> Result<Measured> {
        let mut whole = false;
        let [mut probe, mut model] = side.probes(function, whole)?;
        if let Some(why) = probe.refused {
            return Ok(Measured { differs: Some(why), whole });
        }
        let (answers, split) = match self.gcc(&mut probe)? {
            Some(answered) => answered,
            // Something the declarations need was left out.
            None => {
                whole = true;
                [probe, model] = side.probes(function, whole)?;
                self.gcc(&mut probe)?.context("gcc does not compile them")?
            }
        };
        if let Some(why) = probe.complex(&answers) {
            return Ok(Measured { differs: Some(why), whole });
        }
        split.into_iter().for_each(|id| model.split(id));
        if !model.asks_the_same(&probe, side.model) {
            bail!("the model checker is given other code");
        }
        Ok(Measured { differs: self.model(&model, &probe, &answers, side.model)?, whole })
    }

    /// gcc's answers. A question about a type that has no size (it is
    /// declared and never defined) is taken out of `probe`; with the answers
    /// come the facts that [`Probe::split`] was called for. `None` when the
    /// code around the questions does not compile.
    fn gcc(&self, probe: &mut Probe) -> Result<Option<(Answers, Vec<usize>)>> {
        let mut split = Vec::new();
        let file = format!("{}:", self.tag.apply(FACT));
        // Each round splits or takes out what the one before complained about.
        for _ in 0..5 {
            fs::write(self.dir.join("types.i"), probe.text(self.tag, None))?;
            let cc = self.tc.cc.to_string_lossy();
            let argv = [&cc, "-w", "-O0", "-S", "-fmax-errors=0", "-fno-diagnostics-show-caret", "-x", "cpp-output"];
            let done = self.run(&[&argv[..], &["types.i", "-o", "types.s"]].concat())?;
            if done.output.status.success() {
                let printed = fs::read(self.dir.join("types.s"))?;
                let answers = answers(&String::from_utf8_lossy(&printed), self.tag, probe)?;
                return Ok(Some((answers, split)));
            }
            let said = String::from_utf8_lossy(&done.output.stderr).into_owned();
            let mut sizeless = BTreeSet::new();
            for line in said.lines().filter(|l| l.contains(" error: ")) {
                let Some(id) = line.strip_prefix(&file).and_then(|l| l.split(':').next()?.parse::<usize>().ok()) else {
                    return Ok(None);
                };
                let without_size = ["incomplete type", "incomplete element type", "void expression", "‘void’"]
                    .iter()
                    .any(|w| line.contains(w));
                if !without_size {
                    let fact = probe.facts.get(id).map_or("", |f| f.what.as_str());
                    bail!("{} ({})", line.split(" error: ").nth(1).unwrap_or_default(), shown(fact));
                }
                sizeless.insert(id);
            }
            if sizeless.is_empty() {
                return Ok(None);
            }
            for id in sizeless {
                probe.split(id);
                split.push(id);
            }
        }
        bail!("gcc does not compile the questions")
    }

    /// Asks CBMC's tools whether they agree with gcc: the questions of `asked`
    /// about the model's text. `probe` has them as the source spells them.
    fn model(&self, asked: &Probe, probe: &Probe, answers: &Answers, model: &Model) -> Result<Option<String>> {
        fs::write(self.dir.join("types.i"), model.tell(&asked.text(self.tag, Some(answers)))?)?;
        let entry = self.tag.apply(ENTRY);
        let goto_cc = self.tc.goto_cc.to_string_lossy();
        let done = self.run(&[&goto_cc, "-c", "types.i", "-o", "types.goto"])?;
        if !done.output.status.success() {
            let printed = String::from_utf8_lossy(&done.output.stderr).into_owned();
            let line = printed.lines().find(|l| l.contains("error: ")).unwrap_or_default();
            let failed = line
                .split("static assertion failed: ")
                .nth(1)
                .and_then(|id| probe.reason(&self.tag.remove(id), answers));
            return match failed {
                Some(why) => Ok(Some(why)),
                None => {
                    let error = printed.lines().rfind(|l| l.contains("error: ")).map(String::from);
                    bail!("goto-cc failed: {}", error.unwrap_or_else(|| said(&done)))
                }
            };
        }
        if probe.facts.iter().all(|f| f.bits.is_empty()) {
            return Ok(None);
        }
        let cbmc = self.tc.cbmc.to_string_lossy();
        let done = self.run(&[&cbmc, "types.goto", "--function", &entry, "--no-standard-checks", "--json-ui"])?;
        if crashed(&done) {
            bail!("cbmc failed: {}", said(&done));
        }
        let checks = parse_json(&self.tag.remove(&String::from_utf8_lossy(&done.output.stdout)))?;
        let (reached, checks): (Vec<_>, Vec<_>) = checks.iter().partition(|c| c.description.starts_with(REACHED));
        let asking = || probe.facts.iter().filter(|f| !f.bits.is_empty());
        let asked: usize = asking().map(|f| f.bits.len()).sum();
        let answered = reached.iter().filter(|c| c.status == Status::Failure).count();
        if checks.len() != asked || answered != asking().count() {
            bail!("cbmc did not answer every question");
        }
        match checks.iter().find(|c| c.status != Status::Success) {
            Some(check) => probe.reason(&check.description, answers).context("cbmc answered something else").map(Some),
            None => Ok(None),
        }
    }

    fn run(&self, argv: &[&str]) -> Result<Finished> {
        let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
        let timeout = self.deadline.saturating_duration_since(Instant::now());
        let folder = Folder::Writable(self.dir);
        let job = Job { argv: &argv, folder, timeout, memory_bytes: Some(MEMORY_CAP_BYTES), ..Job::default() };
        let done = sandbox::run(self.tc, &job)?;
        if done.timed_out {
            bail!("time cap");
        }
        Ok(done)
    }
}

/// Begins what an assertion that must fail says. CBMC calls one that is never
/// reached a success, and with it all that stand beside it.
const REACHED: &str = "shipm_reached_";

/// The file that the lines of a fact are said to be from.
const FACT: &str = "shipm_fact";

/// How long the text that asks may get, and how deep structures may nest.
const LONGEST_PROBE: usize = 1 << 24;
const LONGEST_PATH: usize = 1 << 12;

/// The function of shipm's that the questions stand in, by its untagged name.
const ENTRY: &str = "shipm_types";

/// The code a function uses, and the questions about it.
struct Probe<'a> {
    unit: &'a str,
    index: &'a Index,
    /// The items of the unit that stay.
    kept: BTreeSet<u32>,
    facts: Vec<Fact>,
    /// What rules out any `same` before anything is measured.
    refused: Option<String>,
}

/// An item of the unit, as tokens.
struct Read<'a> {
    id: u32,
    all: Vec<Token<'a>>,
    mates: Vec<usize>,
    /// The tokens in front of a function's body, or of the last semicolon.
    head: Range<usize>,
    body: Option<usize>,
}

impl<'a> Read<'a> {
    fn of(unit: &'a str, id: u32, item: &Item) -> Read<'a> {
        let all = lex(&unit[item.span.clone()]);
        let mates = mates(&all);
        let body = item.body.and_then(|b| all.iter().position(|t| t.start == b - item.span.start));
        let end = all.len() - usize::from(all.last().is_some_and(|t| t.is(b';')));
        Read { id, head: 0..body.unwrap_or(end), all, mates, body }
    }

    fn is_directive(&self) -> bool {
        self.all.first().is_none_or(|t| t.kind == Kind::Directive)
    }
}

/// What a question can find: see [`Ask::about`]. `{n}` is gcc's answer.
const SIZE: &str = "its size is {n} to the compiler";
const ALIGNMENT: &str = "its alignment is {n} to the compiler";
const KIND: &str = "it is another kind of type";
const SIGN: &str = "only one of them takes it for signed";
const RANGE: &str = "it does not hold the same numbers";
const DIGITS: &str = "it does not have the same number of digits";
const COMPUTED: &str = "it is not computed in the same type";
const VALUE: &str = "it is {n} to the compiler";
const COMPLEX: &str = "the code computes with complex numbers, which the model checker does in another way";

/// `__builtin_classify_type` of a complex number, and of a vector: CBMC has
/// no number for the second.
const COMPLEX_KIND: u64 = 9;
const VECTOR_KIND: u64 = u64::MAX;

impl Fact {
    fn new(what: impl Into<String>, setup: String, asks: Vec<Ask>) -> Fact {
        Fact { what: what.into(), spot: Place::Behind, setup, asks, bits: Vec::new() }
    }

    /// Everything about the type that `name` stands for in a declaration.
    fn of_type(what: impl Into<String>, name: &str, before: &str) -> Fact {
        let class = "__builtin_classify_type(*(shipm_t *)0)";
        // A number of that type, or an `int` where it is no number.
        let number = format!("__builtin_choose_expr({class} == 1 || {class} == 8, *(shipm_t *)0, 0)");
        let setup = format!(
            "{before}typedef {name} shipm_t; typedef __typeof__({number}) shipm_v; \
             typedef __typeof__((shipm_v)0 + 0) shipm_p; \
             typedef __typeof__(__builtin_choose_expr({class} == 8, *(shipm_t *)0, 0.0f)) shipm_d; "
        );
        let digits = ["0x1p-8", "0x1p-11", "0x1p-24", "0x1p-53", "0x1p-64", "0x1p-106", "0x1p-113"];
        let digits = digits.iter().enumerate().map(|(k, d)| format!("((shipm_d)1 + (shipm_d){d} == 1) << {k}"));
        let asks = [
            (SIZE, constant("sizeof(shipm_t)")),
            (ALIGNMENT, "__alignof__(shipm_t)".to_string()),
            (KIND, class.to_string()),
            (SIGN, "(shipm_v)-1 < 0".to_string()),
            (RANGE, "(shipm_v)0x7fffffffffffffff".to_string()),
            (DIGITS, digits.collect::<Vec<_>>().join(" | ")),
            (COMPUTED, promoted("shipm_p")),
        ];
        // The type of a variable or a member may or may not keep an alignment
        // of its own. What that does to a structure is asked for there, and
        // an `_Alignof` in the code by itself.
        let asks = asks.into_iter().filter(|(about, _)| *about != ALIGNMENT || !name.starts_with("__typeof__"));
        Fact::new(what, setup, asks.map(|(about, value)| Ask { about: about.into(), value }).collect())
    }

    /// The value and the type of a constant that is an integer.
    fn of_constant(what: &str) -> Fact {
        let asks = [(VALUE, format!("({what})")), (COMPUTED, promoted(&format!("__typeof__({what})")))];
        Fact::new(what, String::new(), asks.map(|(about, value)| Ask { about: about.into(), value }).into())
    }

    fn of(question: Question, before: &str) -> Fact {
        match question {
            Question::Type { shown, name } => Fact::of_type(shown, &name, before),
            Question::Value { shown, expression } => {
                Fact::new(shown, before.into(), vec![Ask { about: VALUE.into(), value: constant(&expression) }])
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.asks.is_empty() && self.bits.is_empty()
    }
}

/// `expression`, or 0 where it is no constant: the size of an array whose
/// length is a variable.
fn constant(expression: &str) -> String {
    format!("__builtin_choose_expr(__builtin_constant_p({expression}), {expression}, 0)")
}

/// A number type's size and sign in one number.
fn promoted(name: &str) -> String {
    format!("sizeof({name}) * 2 + (({name})-1 < 0)")
}

/// A typedef, as far as its size goes.
struct Alias<'a> {
    declared: Declared<'a>,
    base: Option<(bool, &'a str)>,
    is_void: bool,
    has_record: bool,
}

impl<'a> Probe<'a> {
    /// The items `reached` and what to ask about them. `whole`: keep every
    /// declaration of the unit.
    fn of(version: Version<'a>, reached: &BTreeSet<u32>, whole: bool) -> Probe<'a> {
        let Version { unit, index } = version;
        let read = |id: &u32| (*id, Read::of(unit, *id, &index.items[*id as usize]));
        let reads: BTreeMap<u32, Read> = reached.iter().map(read).collect();
        let mut kept = reached.clone();
        for (id, item) in index.items.iter().enumerate() {
            if whole || unit[item.span.start..].starts_with(['#', '%']) {
                kept.insert(id as u32);
            }
        }
        let mut probe = Probe { unit, index, kept, facts: Vec::new(), refused: None };
        probe.ask(&reads);
        probe
    }

    /// Asks each question of a fact by itself, since one of them has no
    /// answer: the others must not go with it. One alone is taken out.
    fn split(&mut self, id: usize) {
        let Some(fact) = self.facts.get_mut(id) else { return };
        let asks = std::mem::take(&mut fact.asks);
        let bits = std::mem::take(&mut fact.bits);
        if asks.len() + bits.len() < 2 {
            return;
        }
        let empty = fact.clone();
        self.facts.extend(asks.into_iter().map(|ask| Fact { asks: vec![ask], ..empty.clone() }));
        self.facts.extend(bits.into_iter().map(|path| Fact { bits: vec![path], ..empty.clone() }));
    }

    /// Whether each question is the one that `real` asks in its place, about
    /// the same names.
    fn asks_the_same(&self, real: &Probe, model: &Model) -> bool {
        let same = |a: &str, b: &str| model.in_source(a) == b;
        let alike = |(a, b): (&Fact, &Fact)| {
            a.asks.len() == b.asks.len()
                && a.asks.iter().zip(&b.asks).all(|(a, b)| same(&a.about, &b.about) && same(&a.value, &b.value))
                && a.bits.len() == b.bits.len()
                && a.bits.iter().zip(&b.bits).all(|(a, b)| same(a, b))
                && same(&a.setup, &b.setup)
        };
        self.refused.is_none() && self.facts.len() == real.facts.len() && self.facts.iter().zip(&real.facts).all(alike)
    }

    fn refuse(&mut self, why: impl Into<String>) {
        self.refused.get_or_insert(why.into());
    }

    fn unread(&mut self, what: &str) {
        self.refuse(format!("the types it uses could not be measured: {} could not be read", shown(what)));
    }

    fn ask(&mut self, reads: &BTreeMap<u32, Read<'a>>) {
        let computed = computed_members(reads.values());
        let mut aliases: HashMap<&str, Alias> = HashMap::new();
        let mut defined: HashSet<&str> = HashSet::new();
        let mut heads = Vec::new();
        for read in reads.values().filter(|r| !r.is_directive()) {
            let head = declaration(&read.all, &read.mates, read.head.clone());
            let (base, is_void, has_record) = (head.base, head.is_void, head.record.is_some());
            for declared in head.declared.iter().filter(|_| head.is_typedef).cloned() {
                aliases.entry(declared.name).or_insert(Alias { declared, base, is_void, has_record });
            }
            let written = records(&read.all, &read.mates, read.head.clone());
            defined.extend(written.iter().filter_map(|r| r.tag));
            heads.push((read, head, written));
        }

        for (read, head, written) in &heads {
            if head.is_unread {
                self.unread(&write(&read.all, read.head.clone()));
            }
            for name in head.declared.iter().filter(|_| head.is_typedef).map(|d| d.name) {
                if has_size(name, &aliases, &defined) {
                    self.facts.push(Fact::of_type(name, name, ""));
                }
            }
            for d in head.declared.iter().filter(|d| !head.is_typedef && d.shape == Shape::Value && !d.open_ended) {
                let is_enum = head.record.as_ref().is_some_and(|r| r.word == "enum" && r.tag.is_none());
                if d.has_attribute || head.is_auto || is_enum {
                    self.facts.push(Fact::of_type(d.name, &format!("__typeof__({})", d.name), ""));
                }
            }
            let mut inside = 0;
            for record in written {
                let is_within = record.body.end < inside;
                inside = inside.max(record.body.end);
                let is_outer = head.record.as_ref().is_some_and(|r| r.body == record.body);
                let mut before = String::new();
                let name = match record.tag {
                    Some(tag) => Some(format!("{} {tag}", record.word)),
                    None if is_outer => head.declared.first().and_then(|d| nameless(d, head.is_typedef)),
                    // Its place is asked for with the one it is in.
                    None if is_within => continue,
                    None => {
                        before =
                            format!("typedef {} shipm_r; ", write(&read.all, spelled(&read.all, &read.mates, record)));
                        Some("shipm_r".to_string())
                    }
                };
                let Some(name) = name else {
                    if !head.declared.is_empty() {
                        self.unread(&write(&read.all, read.head.clone()));
                    }
                    continue;
                };
                let what = match (record.tag, head.declared.first()) {
                    (None, Some(d)) => d.name.to_string(),
                    (None, None) => write(&read.all, record.body.clone()),
                    _ => name.clone(),
                };
                let first = self.facts.len();
                self.facts.push(Fact::of_type(&what, &name, &before));
                self.members(&read.all, &read.mates, record, (&what, &name, &before), &computed);
                if !before.is_empty() {
                    self.facts[first..].iter_mut().for_each(|f| f.spot = Place::After(read.id));
                }
            }
        }
        self.constants(reads.values());
        for read in reads.values() {
            self.questions(read, &computed);
        }
        let mut seen = HashSet::new();
        self.facts.retain(|f| seen.insert(format!("{:?} {} {:?} {:?}", f.spot, f.setup, f.asks, f.bits)));
    }

    /// Asks where the members of a structure lie. `named`: what a reason
    /// calls it, how a declaration does, and the declarations that takes.
    fn members(
        &mut self,
        all: &[Token],
        mates: &[usize],
        record: &Record,
        named: (&str, &str, &str),
        computed: &HashSet<&str>,
    ) {
        if record.word == "enum" {
            return;
        }
        let (what, name, before) = named;
        let mut open = vec![(name.to_string(), String::new(), record.body.clone())];
        while let Some((name, prefix, body)) = open.pop() {
            if name.len() + prefix.len() > LONGEST_PATH {
                return self.unread(what);
            }
            let mut fact = Fact::new(what, format!("{before}typedef {name} shipm_t; "), Vec::new());
            for range in members(all, mates, &body) {
                let member = declaration(all, mates, range.clone());
                if member.is_unread {
                    self.unread(&write(all, range));
                    continue;
                }
                let inner = member.record.as_ref().filter(|r| r.word != "enum");
                if member.declared.is_empty() {
                    // The members of a nameless one are this one's.
                    open.extend(
                        inner.filter(|r| r.tag.is_none()).map(|r| (name.clone(), prefix.clone(), r.body.clone())),
                    );
                }
                for d in &member.declared {
                    let path = format!("{prefix}{}", d.name);
                    let first = format!("{path}{}", "[0]".repeat(d.arrays));
                    let here = format!("((shipm_t *)0)->{path}");
                    let mut ask = |about: String, value: String| fact.asks.push(Ask { about, value });
                    if d.is_bits {
                        if computed.contains(d.name) {
                            let number = format!("__typeof__({here} + 0)");
                            let about = format!("its member {path} is not computed in the same type");
                            ask(about.clone(), promoted(&number));
                            ask(about, format!("({number})0x7fffffffffffffff"));
                        }
                        // Nothing but its own text names an enum written there.
                        if let Some(within) = member.record.as_ref().filter(|r| r.word == "enum" && r.tag.is_none()) {
                            let text = write(all, spelled(all, mates, within));
                            let before = format!("{before}typedef {text} shipm_e; ");
                            self.facts.push(Fact::of_type(format!("{what}.{path}"), "shipm_e", &before));
                        }
                        fact.bits.push(path);
                        continue;
                    }
                    ask(
                        format!("its member {path} is at byte {{n}} to the compiler"),
                        format!("__builtin_offsetof(shipm_t, {path})"),
                    );
                    if !d.open_ended {
                        ask(
                            format!("the size of its member {path} is {{n}} to the compiler"),
                            format!("sizeof({here})"),
                        );
                    }
                    let is_enum = member.record.as_ref().is_some_and(|r| r.word == "enum");
                    let points = is_enum && d.shape == Shape::Pointer;
                    let is_asked = (d.shape == Shape::Value || points) && (d.has_attribute || is_enum);
                    if is_asked && !d.open_ended {
                        let star = if points { "*" } else { "" };
                        let number = format!("__typeof__({star}(({name} *)0)->{first})");
                        self.facts.push(Fact::of_type(format!("{what}.{path}"), &number, before));
                    }
                    if let Some(inner) = inner {
                        match d.shape {
                            Shape::Value => open.push((name.clone(), format!("{first}."), inner.body.clone())),
                            _ => open.push((
                                format!("__typeof__(*(({name} *)0)->{first})"),
                                String::new(),
                                inner.body.clone(),
                            )),
                        }
                    }
                }
            }
            self.facts.push(fact);
        }
    }

    /// Asks about the built-in types, the constants and the enumerators that
    /// are written anywhere in what is reached.
    fn constants<'r>(&mut self, reads: impl Iterator<Item = &'r Read<'a>>)
    where
        'a: 'r,
    {
        let mut odd: BTreeSet<&str> = BTreeSet::new();
        let mut numbers: BTreeMap<String, &str> = BTreeMap::new();
        let mut names: BTreeSet<&str> = BTreeSet::new();
        let mut used: HashSet<&str> = HashSet::new();
        for read in reads.filter(|r| !r.is_directive()) {
            let enums: Vec<Range<usize>> = records(&read.all, &read.mates, 0..read.all.len())
                .into_iter()
                .filter(|r| r.word == "enum")
                .map(|r| r.body)
                .collect();
            for body in enums.iter().filter(|b| b.start < read.head.end) {
                names.extend(enumerators(&read.all, &read.mates, body).into_iter().map(|(name, _)| name));
            }
            let mut long = [false; 2];
            // An attribute may stand between `long` and `double`.
            let mut attribute = 0;
            let mut within = enums.iter().peekable();
            let mut enum_end = 0;
            for (i, t) in read.all.iter().enumerate() {
                while let Some(body) = within.next_if(|body| body.start <= i) {
                    enum_end = enum_end.max(body.end);
                }
                if let Some(next) = read.all.get(i + 1) {
                    if next.is(b'(') && (t.is_word(ATTRIBUTE) || t.is_word(ALIGNAS)) || next.is(b'[') && t.is(b'[') {
                        attribute = attribute.max(read.mates[i + 1] + 2);
                    }
                }
                match t.kind {
                    Kind::Word if ODD_TYPES.contains(&t.text) => _ = odd.insert(t.text),
                    Kind::Word
                        if t.text.trim_matches('_').eq_ignore_ascii_case("complex") && t.text.starts_with('_') =>
                    {
                        self.refuse(COMPLEX);
                    }
                    Kind::Word if i >= enum_end => _ = used.insert(t.text),
                    Kind::Number | Kind::Text => {
                        if let Some(like) = unlike_others(t) {
                            numbers.entry(like).or_insert(t.text);
                        }
                    }
                    _ => {}
                }
                // `long double`, in either order and with words between.
                if t.kind == Kind::Word {
                    long[0] |= t.text == "long";
                    long[1] |= t.text == "double";
                } else if i >= attribute {
                    long = [false; 2];
                }
                if long == [true; 2] {
                    odd.insert("long double");
                }
            }
        }
        for name in odd {
            self.facts.push(Fact::of_type(name, name, ""));
        }
        for text in numbers.into_values() {
            let is_number = !text.ends_with(['"', '\'']);
            let is_hex = text.starts_with("0x") || text.starts_with("0X");
            let is_float = is_number && (text.contains(['.', 'p', 'P']) || !is_hex && text.contains(['e', 'E']));
            if is_number && !is_hex && text.contains(['i', 'j', 'I', 'J']) {
                self.refuse(COMPLEX);
            } else if is_float {
                self.facts.push(Fact::of_type(text, &format!("__typeof__({text})"), ""));
            } else if text.ends_with('"') {
                self.facts.push(Fact::of_type(text, &format!("__typeof__({text}[0])"), ""));
            } else {
                self.facts.push(Fact::of_constant(text));
            }
        }
        for name in names.into_iter().filter(|name| used.contains(name)) {
            self.facts.push(Fact::of_constant(name));
        }
    }

    /// Asks what `sizeof` and the like give where they stand.
    fn questions(&mut self, read: &Read<'a>, computed: &HashSet<&str>) {
        let Read { all, mates, .. } = read;
        let stray = |measured: &[Range<usize>]| read::stray(all, mates, measured).map(|range| write(all, range));
        let Some(body) = read.body else {
            if let Some(attribute) = stray(&[]) {
                self.unread(&attribute);
            }
            let mut asking = 0;
            for (question, _) in (0..all.len()).filter_map(|i| question(all, mates, i, self.index)) {
                asking += body::length(&question);
                if asking > LONGEST_PROBE {
                    return self.unread("a declaration");
                }
                self.facts.push(Fact::of(question, ""));
            }
            return;
        };
        let Some(asked) = body::read(all, mates, body, self.index) else { return self.unread("a function's body") };
        if let Some(attribute) = stray(&asked.measured) {
            self.unread(&attribute);
        }
        // They are asked about where the body opens: behind the parameters,
        // and with the packing that holds there.
        let first = self.facts.len();
        let mut before = String::new();
        let mut asking = 0;
        for (k, range) in asked.types.into_iter().enumerate() {
            let local = declaration(all, mates, range.clone());
            let mut written = write(all, range.clone());
            // One without a tag gets a name.
            let given = format!("shipm_r{k}");
            let untagged = !local.is_typedef && local.record.as_ref().is_some_and(|r| r.tag.is_none());
            if untagged {
                written = format!("typedef {written} {given}");
            }
            let _ = write!(before, "{written}; ");
            asking += before.len() * (8 + all[range.clone()].iter().filter(|t| t.is(b'{') || t.is(b',')).count());
            if asking > LONGEST_PROBE {
                return self.unread("the types in a function's body");
            }
            for name in local.declared.iter().filter(|d| local.is_typedef && d.shape != Shape::Function).map(|d| d.name)
            {
                self.facts.push(Fact::of_type(name, name, &before));
            }
            for record in records(all, mates, range.clone()) {
                if record.word == "enum" {
                    let names = enumerators(all, mates, &record.body).into_iter().map(|(name, _)| name);
                    self.facts.extend(names.map(|name| Fact { setup: before.clone(), ..Fact::of_constant(name) }));
                }
                let is_outer = local.record.as_ref().is_some_and(|r| r.body == record.body);
                let name = match record.tag {
                    Some(tag) => format!("{} {tag}", record.word),
                    // Its place is asked for with the one it is in.
                    None if !is_outer => continue,
                    None if untagged => given.clone(),
                    None => match local.declared.first().and_then(|d| nameless(d, true)) {
                        Some(name) => name,
                        None => {
                            self.unread(&write(all, range.clone()));
                            continue;
                        }
                    },
                };
                let what = if record.tag.is_some() { name.clone() } else { write(all, range.clone()) };
                self.facts.push(Fact::of_type(&what, &name, &before));
                self.members(all, mates, &record, (&what, &name, &before), computed);
            }
        }
        for mut fact in self.facts.split_off(first) {
            let bits = std::mem::take(&mut fact.bits);
            if !bits.is_empty() {
                let (what, setup) = (fact.what.clone(), fact.setup.clone());
                self.facts.push(Fact { what, spot: Place::After(read.id), setup, asks: Vec::new(), bits });
            }
            fact.spot = Place::Inside(read.id, Spot::Between(all[body].end()));
            self.facts.push(fact);
        }
        for (spot, question) in asked.questions {
            self.facts.push(Fact { spot: Place::Inside(read.id, spot), ..Fact::of(question, "") });
        }
    }

    /// The code with the questions in it: for gcc, or with gcc's answers for
    /// the model checker.
    fn text(&self, tag: &Tag, answers: Option<&Answers>) -> String {
        // A question about the model's text has names in it that are tagged.
        let tagged = |text: &str| tag.apply(&tag.remove(text));
        let mut inside: BTreeMap<(u32, usize), (bool, Vec<usize>)> = BTreeMap::new();
        let mut behind = String::new();
        let mut after: BTreeMap<u32, String> = BTreeMap::new();
        for (id, fact) in self.facts.iter().enumerate() {
            match fact.spot {
                Place::Behind => behind.push_str(&self.block(id, answers)),
                Place::After(item) => after.entry(item).or_default().push_str(&self.block(id, answers)),
                Place::Inside(item, Spot::Between(at)) => inside.entry((item, at)).or_default().1.push(id),
                Place::Inside(item, Spot::InFor(at)) => {
                    let spot = inside.entry((item, at)).or_default();
                    spot.0 = true;
                    spot.1.push(id);
                }
            }
        }
        // gcc has to put the body of a function that is always inlined in its
        // place, so bodies may not be left out then.
        let is_inlined = |t: &Token| t.kind == Kind::Word && t.text.trim_matches('_') == "always_inline";
        let texts = || self.kept.iter().map(|id| &self.unit[self.index.items[*id as usize].span.clone()]);
        let inlines = texts().any(|text| text.contains("always_inline") && lex(text).iter().any(is_inlined));
        let mut out = String::new();
        for id in &self.kept {
            let item = &self.index.items[*id as usize];
            let spots: Vec<_> = inside.range((*id, 0)..=(*id, usize::MAX)).collect();
            match item.body {
                Some(body) if spots.is_empty() && !inlines => {
                    out.push_str(&self.unit[item.span.start..body]);
                    out.push(';');
                }
                body => {
                    let mut last = item.span.start;
                    if let Some(body) = body {
                        out.push_str(&emitted(&self.unit[last..body]));
                        last = body;
                    }
                    for ((_, at), (in_for, ids)) in spots {
                        let at = item.span.start + at;
                        out.push_str(&self.unit[last..at]);
                        last = at;
                        let blocks: String = ids.iter().map(|id| self.block(*id, answers)).collect();
                        let blocks = tagged(&blocks);
                        out.push_str(&if *in_for { format!(" if (1) {{ {blocks} }} else ") } else { blocks });
                    }
                    out.push_str(&self.unit[last..item.span.end]);
                }
            }
            out.push('\n');
            if let Some(blocks) = after.get(id) {
                let _ = writeln!(out, "{}", tagged(&format!("void shipm_types_{id}(void) {{{blocks}}}")));
                let _ = write!(behind, "shipm_types_{id}(); ");
            }
        }
        let _ = writeln!(out, "void {}(void) {{{}}}", tag.apply(ENTRY), tagged(&behind));
        out
    }

    /// One fact's questions as a block of C, on a line of a file of its own
    /// that has the fact's number: an error there is about this fact.
    fn block(&self, id: usize, answers: Option<&Answers>) -> String {
        let fact = &self.facts[id];
        if fact.is_empty() {
            return String::new();
        }
        let mut s = format!("\n# {id} \"{FACT}\"\n{{ {}", fact.setup);
        let nothing = (Vec::new(), Vec::new());
        match answers.map(|answers| answers.get(&id).unwrap_or(&nothing)) {
            None => {
                let values: Vec<String> = fact.asks.iter().map(|a| format!("(unsigned long)({})", a.value)).collect();
                if !values.is_empty() {
                    let values = values.join(", ");
                    let _ = write!(s, "static const unsigned long shipm_f{id}[] {USED} = {{ {values} }}; ");
                }
                for (k, path) in fact.bits.iter().enumerate() {
                    let _ = write!(s, "static const shipm_t shipm_b{id}_{k} {USED} = {{ .{path} = -1 }}; ");
                }
            }
            Some((numbers, places)) => {
                for (k, (ask, number)) in fact.asks.iter().zip(numbers).enumerate() {
                    if ask.about != KIND || *number != VECTOR_KIND {
                        let value = &ask.value;
                        let _ =
                            write!(s, "_Static_assert((unsigned long)({value}) == {number}ul, \"shipm_f{id}_{k}\"); ");
                    }
                }
                for (k, (path, bytes)) in fact.bits.iter().zip(places).enumerate() {
                    let holds: Vec<String> = bytes
                        .iter()
                        .enumerate()
                        .filter(|(_, byte)| **byte != 0)
                        .map(|(at, byte)| format!("((const unsigned char *)&shipm_b{id}_{k})[{at}] == {byte}"))
                        .collect();
                    let holds = holds.join(" && ");
                    let _ = write!(
                        s,
                        "static const shipm_t shipm_b{id}_{k} = {{ .{path} = -1 }}; \
                         __CPROVER_assert({holds}, \"shipm_b{id}_{k}\"); "
                    );
                }
                if !fact.bits.is_empty() {
                    let _ = write!(s, "__CPROVER_assert(0, \"{REACHED}{id}\"); ");
                }
            }
        }
        s.push_str("}\n# 1 \"unit\"\n");
        s
    }

    /// What a question that has another answer in the model says, by the name
    /// [`Probe::block`] gave it.
    fn reason(&self, name: &str, answers: &Answers) -> Option<String> {
        let name: String = name.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        let (is_bits, rest) = match name.strip_prefix("shipm_f") {
            Some(rest) => (false, rest),
            None => (true, name.strip_prefix("shipm_b")?),
        };
        let (id, k) = rest.split_once('_')?;
        let (id, k): (usize, usize) = (id.parse().ok()?, k.parse().ok()?);
        let fact = self.facts.get(id)?;
        let about = match is_bits {
            true => format!("its bit-field {} is not in the same place", fact.bits.get(k)?),
            false => {
                let answer = answers.get(&id)?.0.get(k)?;
                fact.asks.get(k)?.about.replace("{n}", &answer.to_string())
            }
        };
        Some(format!("the compiler and the model checker read {} differently: {about}", shown(&fact.what)))
    }

    /// The one kind of number that every fact fits and CBMC computes wrongly.
    fn complex(&self, answers: &Answers) -> Option<String> {
        let is_complex = |(id, fact): (usize, &Fact)| {
            let kind = fact.asks.iter().position(|a| a.about == KIND)?;
            (*answers.get(&id)?.0.get(kind)? == COMPLEX_KIND).then(|| COMPLEX.to_string())
        };
        self.facts.iter().enumerate().find_map(is_complex)
    }
}

const USED: &str = "__attribute__((__used__))";

/// The front of a function's definition, changed so that gcc prints the
/// function whether or not anything calls it: the answers stand in it.
fn emitted(head: &str) -> String {
    const LINKAGE: &[&str] = &["inline", "__inline", "__inline__", "extern"];
    let all = lex(head);
    // `__extension__` stands in front of everything else.
    let mut last = all.iter().take_while(|t| t.is_word(&["__extension__"])).last().map_or(0, |t| t.end());
    let mut out = format!("{} {USED} ", &head[..last]);
    for t in all.iter().filter(|t| t.is_word(LINKAGE)) {
        out.push_str(&head[last..t.start]);
        last = t.end();
    }
    out + &head[last..]
}

/// A short piece of code as a reason may show it.
fn shown(code: &str) -> String {
    const LONGEST: usize = 80;
    let mut out: String = code.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST).collect();
    if code.chars().nth(LONGEST).is_some() {
        out.push_str("...");
    }
    out
}

/// How a declaration can name the type of a structure without a tag, by the
/// first thing declared with it.
fn nameless(d: &Declared, is_typedef: bool) -> Option<String> {
    let object = if is_typedef { format!("(*({} *)0)", d.name) } else { d.name.to_string() };
    let first = format!("{object}{}", "[0]".repeat(d.arrays));
    match d.shape {
        Shape::Value => Some(format!("__typeof__({first})")),
        Shape::Pointer => Some(format!("__typeof__(*{first})")),
        Shape::Function => None,
    }
}

/// Whether a typedef's name stands for something that has a size: not for a
/// function, `void`, or a structure nobody defines. A `va_list` does not
/// count: each compiler has its own, and code can only hand it on.
fn has_size(name: &str, aliases: &HashMap<&str, Alias>, defined: &HashSet<&str>) -> bool {
    let mut name = name;
    for _ in 0..64 {
        let Some(alias) = aliases.get(name) else { return name != "__builtin_va_list" };
        match alias.declared.shape {
            Shape::Pointer => return true,
            Shape::Function => return false,
            Shape::Value if alias.declared.open_ended || alias.is_void => return false,
            Shape::Value => {}
        }
        match alias.base {
            _ if alias.has_record => return true,
            Some((true, tag)) => return defined.contains(tag),
            Some((false, base)) => name = base,
            None => return true,
        }
    }
    false
}

/// A constant that is not a plain `int` or `char`, by what decides its type:
/// those with the same key need asking about once.
fn unlike_others(t: &Token) -> Option<String> {
    let text = t.text;
    if t.kind == Kind::Text {
        let quote = text.find(['"', '\''])?;
        let is_string = text[quote..].starts_with('"');
        if is_string {
            return (quote > 0).then(|| text[..quote].to_string());
        }
        let inside = &text[quote + 1..text.len().max(quote + 2) - 1];
        let plain = match inside.strip_prefix('\\') {
            Some(escape) => escape.len() == 1 && "ntr0abfv\\'\"".contains(escape),
            None => inside.len() == 1,
        };
        return (quote > 0 || !plain).then(|| text.to_string());
    }
    let lower = text.to_ascii_lowercase();
    let (digits, radix) = match lower.strip_prefix("0x") {
        Some(hex) => (hex, 16),
        None => (lower.as_str(), 10),
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    let suffix = &digits[end..];
    if suffix.contains(['.', 'p']) || radix == 10 && suffix.contains('e') {
        // Of a floating-point number the letters at its end tell.
        let end = lower.rfind(|c: char| c.is_ascii_digit() || c == '.').map_or(0, |at| at + 1);
        let letters = if radix == 16 && !suffix.contains('p') { "" } else { &lower[end..] };
        return Some(format!("float {letters}"));
    }
    match u64::from_str_radix(&digits[..end], radix) {
        Ok(n) if suffix.is_empty() && n <= i32::MAX as u64 => None,
        Ok(n) => Some(format!("{radix} {} {suffix}", 64 - n.leading_zeros())),
        Err(_) => Some(text.to_string()),
    }
}

/// The names of the bit-fields that are more than read, set or tested: what
/// `x.bits << 8` gives depends on the type it is computed in.
fn computed_members<'r, 'a: 'r>(reads: impl Iterator<Item = &'r Read<'a>>) -> HashSet<&'a str> {
    let mut out = HashSet::new();
    for Read { all, mates, body, .. } in reads {
        let Some(body) = body else { continue };
        for i in *body + 2..all.len() {
            let arrow = all[i - 1].is(b'>') && all[i - 2].is(b'-');
            if all[i].kind == Kind::Word && (arrow || all[i - 1].is(b'.')) && !only_moved(all, mates, i) {
                out.insert(all[i].text);
            }
        }
    }
    out
}

/// Whether the member named at `i` is only stored to, tested, or converted
/// to the type of what it is stored in.
fn only_moved(all: &[Token], mates: &[usize], i: usize) -> bool {
    let is_set = all.get(i + 1).is_some_and(|t| t.is(b'=')) && !all.get(i + 2).is_some_and(|t| t.is(b'='));
    if is_set && i > 1 && all[i - 1].is(b'.') && matches!(all[i - 2].kind, Kind::Mark(b'{' | b',')) {
        return true; // `{ .member = 1 }`
    }
    // Back to where the expression begins: `(*p).in[2].member`.
    let mut start = i;
    loop {
        let back = match start.checked_sub(1).map(|k| all[k].kind) {
            Some(Kind::Mark(b'.')) => start - 1,
            Some(Kind::Mark(b'>')) if start > 1 && all[start - 2].is(b'-') => start - 2,
            _ => break,
        };
        let mut k = back;
        loop {
            let Some(before) = k.checked_sub(1) else { return false };
            k = before;
            match all[k].kind {
                Kind::Mark(b']' | b')') => k = mates[k],
                Kind::Word => break,
                _ => return false,
            }
            // What is in front of a parenthesis belongs to it if it is a name.
            let named = k > 0 && (all[k - 1].kind == Kind::Word || matches!(all[k - 1].kind, Kind::Mark(b']' | b')')));
            if all[k].is(b'(') && !named {
                break;
            }
        }
        start = k;
    }
    let mut end = i + 1;
    loop {
        let (Some(before), Some(after)) = (start.checked_sub(1).map(|k| all[k]), all.get(end)) else { return false };
        let twice = |k: usize, mark: u8| all[k].is(mark) && all.get(k + 1).is_some_and(|t| t.is(mark));
        let stored = after.is(b'=') && !all.get(end + 1).is_some_and(|t| t.is(b'='));
        if stored && matches!(before.kind, Kind::Mark(b';' | b'{' | b'}' | b')')) {
            return true;
        }
        let ends = after.is(b';') || after.is(b')') || after.is(b'?') || twice(end, b'&') || twice(end, b'|');
        if !ends {
            return false;
        }
        let set = before.is(b'=')
            && !(start > 1 && matches!(all[start - 2].kind, Kind::Mark(mark) if b"=!<>+-*/%&|^".contains(&mark)));
        let tested = before.is(b'!') || start > 1 && (twice(start - 2, b'&') || twice(start - 2, b'|'));
        if set || tested || before.is_word(&["return"]) || before.is(b')') {
            return true;
        }
        if !(before.is(b'(') && after.is(b')')) {
            return false;
        }
        start -= 1;
        end += 1;
        if start > 0 && all[start - 1].is_word(&["if", "while", "switch"]) {
            return true;
        }
    }
}

/// Reads gcc's answers out of the assembly it printed.
fn answers(assembly: &str, tag: &Tag, probe: &Probe) -> Result<Answers> {
    let start = tag.apply("shipm_");
    let mut data: HashMap<&str, Vec<u8>> = HashMap::new();
    let mut now: Option<&str> = None;
    for line in assembly.lines() {
        if let Some(label) = line.strip_suffix(':').filter(|l| !l.starts_with(char::is_whitespace)) {
            // A variable in a function gets a number: `shipm_f3.12`.
            now = label.strip_prefix(&start).map(|l| l.split('.').next().unwrap_or(l));
            if let Some(name) = now {
                if data.insert(name, Vec::new()).is_some() {
                    bail!("gcc printed {name} twice");
                }
            }
            continue;
        }
        let Some(bytes) = now.and_then(|name| data.get_mut(name)) else { continue };
        let mut words = line.split_whitespace();
        let (Some(what), Some(value)) = (words.next(), words.next()) else { continue };
        let size = match what {
            ".byte" => 1,
            ".value" => 2,
            ".long" => 4,
            ".quad" => 8,
            ".zero" => {
                bytes.resize(bytes.len() + value.parse::<usize>()?.min(1 << 24), 0);
                continue;
            }
            _ => {
                now = None;
                continue;
            }
        };
        let number = value.parse::<i128>().with_context(|| format!("gcc printed {value}"))?;
        bytes.extend(&number.to_le_bytes()[..size]);
    }
    let mut out = Answers::new();
    for (id, fact) in probe.facts.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
        let numbers = match fact.asks.is_empty() {
            true => Vec::new(),
            false => {
                let bytes = data.get(format!("f{id}").as_str()).context("gcc left an answer out")?;
                bytes.as_chunks().0.iter().map(|c| u64::from_le_bytes(*c)).collect()
            }
        };
        let places: Vec<Vec<u8>> =
            (0..fact.bits.len()).filter_map(|k| data.get(format!("b{id}_{k}").as_str()).cloned()).collect();
        let empty = places.iter().any(|bytes| bytes.iter().all(|b| *b == 0));
        if numbers.len() != fact.asks.len() || places.len() != fact.bits.len() || empty {
            bail!("gcc left an answer out");
        }
        out.insert(id, (numbers, places));
    }
    Ok(out)
}
