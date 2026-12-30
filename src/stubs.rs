//! Stand-ins for code outside both versions.
//!
//! A function the unit calls but does not define (code in another file, a
//! library) gets a stand-in. The stand-in hands both copies the same answer
//! for their k-th call, chosen by the model checker, so a difference can
//! only come from the changed code. It also compares the calls themselves:
//! which outside functions each copy calls, in what order, with which
//! integer, floating-point and `const char *` arguments, and what the compared
//! global variables hold at that moment, which the outside code can read.
//!
//! Text is compared by its first [`TEXT_CHARS`] characters, and read only as
//! far as it is known to be readable: up to its zero byte, the end of its
//! object, or the length that is the next argument. Where nothing can be read
//! (a null pointer) there is no text.
//!
//! As with the harness, there are two texts: for the model checker, where
//! one set of stand-ins serves both copies and compares their calls, and for
//! a replay program, where the stand-ins report the one version's calls and
//! [`differences`](crate::replay::differences) compares them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use crate::audit::Written;
use crate::ctypes::{declare, global_type, is_length_name, is_unsigned, Kind, Typedefs};
use crate::endings::{self, Ending, ENDINGS};
use crate::harness::{equal_floats, Bounds, Global};
use crate::library;
use crate::model::{CFunction, CParam, Unsupported};
use crate::names::OLD_SUFFIX;
use crate::receipt::{StandInTypes, TEXT};
use crate::replay::Side;
use crate::variadic::With;
use crate::writes::{self, Extent, Slot, Target, Writes};

/// C library functions left to CBMC's own models. They read or write
/// memory through their arguments, or allocate it, so a stand-in that only
/// returns a number would get them wrong. CBMC models them; where it settles a
/// result that C leaves open, [`library`] has the definition.
const LIBRARY_MODELS: &[&str] = &[
    "memcpy",
    "memmove",
    "memset",
    "memcmp",
    "memchr",
    "strlen",
    "strnlen",
    "strcmp",
    "strncmp",
    "strcasecmp",
    "strncasecmp",
    "strcpy",
    "strncpy",
    "strcat",
    "strncat",
    "strchr",
    "strrchr",
    "strstr",
    "strdup",
    "malloc",
    "calloc",
    "realloc",
    "free",
    "abs",
    "labs",
    "llabs",
    "isalnum",
    "isalpha",
    "isblank",
    "iscntrl",
    "isdigit",
    "isgraph",
    "islower",
    "isprint",
    "ispunct",
    "isspace",
    "isupper",
    "isxdigit",
    "tolower",
    "toupper",
    ERRNO,
];

/// What `errno` is a call to, in glibc and in musl.
pub const ERRNO: &str = "__errno_location";

/// How many characters of a text argument are compared (`TEXT_CHARS` in
/// `replay_runtime.c`).
pub const TEXT_CHARS: usize = 16;

/// C library functions that write a buffer they are given: which argument it
/// is, which one is its size, and how much of it they write. Their stand-ins write nothing, so to the
/// model that buffer still holds whatever it held, which in a fresh local is
/// any value: text there is not compared until the version writes over it.
/// The call that writes it is compared, as any call is.
///
/// Only functions known to write belong here. A buffer handed to any other
/// function may come back untouched, and is compared as it is.
const WRITERS: &[(&str, usize, Option<usize>, Extent)] = &[
    ("snprintf", 0, Some(1), Extent::Text),
    ("vsnprintf", 0, Some(1), Extent::Text),
    ("sprintf", 0, None, Extent::Text),
    ("vsprintf", 0, None, Extent::Text),
    ("__snprintf_chk", 0, Some(1), Extent::Text),
    ("__vsnprintf_chk", 0, Some(1), Extent::Text),
    ("__sprintf_chk", 0, None, Extent::Text),
    ("__vsprintf_chk", 0, None, Extent::Text),
    ("strftime", 0, Some(1), Extent::Text),
    ("gethostname", 0, Some(1), Extent::Text),
    ("read", 1, Some(2), Extent::Answer),
    ("pread", 1, Some(2), Extent::Answer),
    ("recv", 1, Some(2), Extent::Answer),
    ("readlink", 1, Some(2), Extent::Answer),
];

/// What glibc's and musl's `assert` call when the assertion fails.
pub const ASSERT_FAIL: &str = "__assert_fail";

/// What the check renames [`ASSERT_FAIL`] to, in both units of a function
/// that reaches `assert`: CBMC would turn a call to the real name into an
/// assertion of its own and run on past it. The stand-in with this name ends
/// the run, as the abort it stands for ends the program.
pub const ASSERT_STAND_IN: &str = "shipm_assert_fail";

/// The undefined functions that need a stand-in: those the compared
/// functions use, minus CBMC's internals, compiler builtins, the harness's
/// own hooks (the renamed [endings](crate::endings) among them), `assert`'s
/// failure and the library functions CBMC models.
pub fn outside_functions(undefined: &BTreeSet<String>, used: &BTreeSet<String>) -> Vec<String> {
    undefined
        .iter()
        .filter(|name| used.contains(*name) && !LIBRARY_MODELS.contains(&name.as_str()) && *name != ASSERT_FAIL)
        .filter(|name| {
            !["__CPROVER", "__builtin_", "__atomic_", "__sync_", "shipm_"].iter().any(|p| name.starts_with(p))
        })
        .cloned()
        .collect()
}

/// The undefined functions the compared functions use that are left to
/// CBMC's own models of the C library.
pub fn library_models(undefined: &BTreeSet<String>, used: &BTreeSet<String>) -> Vec<String> {
    undefined.iter().filter(|name| used.contains(*name) && LIBRARY_MODELS.contains(&name.as_str())).cloned().collect()
}

/// An argument of an outside call that is compared.
#[derive(Debug, Clone)]
struct Argument {
    position: usize,
    /// Its type; for text, as the parameter is written.
    c_type: String,
    how: How,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum How {
    Integer,
    Float,
    /// A `const char *`, and whether the next argument is its length.
    Text {
        length: Option<Length>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Length {
    signed: bool,
}

impl Argument {
    fn is_text(&self) -> bool {
        matches!(self.how, How::Text { .. })
    }

    /// For text: the most characters to read, as an expression. A negative
    /// length says "up to the zero byte" where a library allows one.
    fn most(&self) -> String {
        let n = format!("shipm_a{}", self.position + 1);
        match self.how {
            How::Text { length: Some(Length { signed: true }) } => {
                format!("{n} < 0 || {n} > {TEXT_CHARS} ? {TEXT_CHARS} : (int){n}")
            }
            How::Text { length: Some(Length { signed: false }) } => {
                format!("{n} > {TEXT_CHARS} ? {TEXT_CHARS} : (int){n}")
            }
            _ => TEXT_CHARS.to_string(),
        }
    }
}

/// One function outside both versions.
#[derive(Debug, Clone)]
struct StandIn {
    name: String,
    /// The function it stands for, which has more than one stand-in when its
    /// calls hand over something after `...` (see [`crate::variadic`]). They
    /// count their calls and take their answers together.
    function: String,
    return_type: String,
    /// Its parameters as its definition lists them, named `shipm_a<j>`.
    params: String,
    /// The type of its answers; `None` when it returns nothing.
    answer: Option<String>,
    compared: Vec<Argument>,
    /// How many parameters its function's declaration names. What a call hands
    /// over after them comes behind.
    named: usize,
    /// The argument it writes to and the one that is its size, for one of
    /// [`WRITERS`].
    writes: Option<(usize, Option<usize>, Extent)>,
    /// The parameters that lead to something without a pointer in it, and
    /// which of these is `const`.
    pointers: Vec<(Target, bool)>,
    /// The ones among them that it writes through, in the last try.
    targets: Vec<Target>,
    /// Whether the old and the new version declare it never to return
    /// (`die()`, `fatal()`): a call from one that does ends its run, as a
    /// failed assert does, rather than answer.
    no_return: [bool; 2],
}

impl StandIn {
    /// The one that holds what all stand-ins of its function share.
    fn is_first(&self) -> bool {
        self.name == self.function
    }

    fn never_returns(&self) -> bool {
        self.no_return == [true, true]
    }

    fn takes_text(&self) -> bool {
        self.compared.iter().any(Argument::is_text)
    }

    /// The integers it is given: of a call that ends the run, these say how
    /// it ends (`quit(1)`), as the status of `exit` does.
    fn integers(&self) -> impl Iterator<Item = &Argument> {
        self.compared.iter().filter(|a| a.how == How::Integer)
    }
}

/// A global variable that code outside both versions can see during a call.
#[derive(Debug, Clone)]
struct Shown {
    name: String,
    /// One integer, which needs no loop to be compared.
    is_integer: bool,
}

/// The stand-ins one program needs.
#[derive(Debug, Clone)]
pub struct StandIns {
    functions: Vec<StandIn>,
    max_calls: u32,
    asserts: bool,
    /// What the model calls where the new version's run ends (see
    /// [`crate::reach`]).
    ended: Option<String>,
    endings: Vec<&'static Ending>,
    /// What the stand-ins write; `None` where they write nothing.
    writes: Option<Writes>,
    shown: Vec<Shown>,
    /// `errno` is shown too.
    errno: bool,
    /// Library functions the model defines (see [`library`]).
    open: library::Open,
    /// The harness has `shipm_second`.
    either_order: bool,
    /// The old version's end runs the new version, whose end is compared
    /// with it (see [`Plan::ends`](crate::harness::Plan::ends)).
    comparing_ends: bool,
    /// Whose program a replay text is for.
    side: Side,
}

impl StandIns {
    /// Stand-ins for `outside`, whose prototypes are in `declared` (read
    /// from the unit the text is appended to). `no_return` holds what the old
    /// and what the new version declares never to return; a replay program
    /// holds one version, and gets that version's twice.
    pub fn new(
        outside: &[String],
        declared: &[CFunction],
        bounds: &Bounds,
        types: &Typedefs,
        no_return: [&BTreeSet<String>; 2],
    ) -> Result<StandIns, Unsupported> {
        let mut by_name: HashMap<&str, &CFunction> = HashMap::new();
        for p in declared {
            by_name.entry(p.name.as_str()).or_insert(p);
        }
        let mut functions = Vec::new();
        for name in outside {
            let proto = by_name
                .get(name.as_str())
                .ok_or_else(|| Unsupported(format!("outside function {name} has no prototype")))?;
            functions.push(stand_in(proto, types, no_return.map(|names| names.contains(name)))?);
        }
        Ok(StandIns { functions, max_calls: bounds.max_calls, ..StandIns::none() })
    }

    /// The same, and a stand-in for each of `with` whose function has one. Its
    /// function's prototype is in `declared`, as in [`StandIns::new`].
    pub fn with_more(
        mut self,
        with: &[With],
        declared: &[CFunction],
        types: &Typedefs,
    ) -> Result<StandIns, Unsupported> {
        for with in with {
            let first = self.functions.iter().find(|f| f.name == with.function);
            let prototype = declared.iter().find(|p| p.name == with.function);
            let (Some(first), Some(prototype)) = (first, prototype) else { continue };
            let own = stand_in(&with.prototype(prototype), types, first.no_return)?;
            let (function, named, writes) = (with.function.clone(), first.named, first.writes);
            self.functions.push(StandIn { function, named, writes, ..own });
        }
        Ok(self)
    }

    /// No stand-ins, for a program that calls the real C library.
    pub fn none() -> StandIns {
        StandIns {
            functions: Vec::new(),
            max_calls: 0,
            asserts: false,
            ended: None,
            endings: Vec::new(),
            shown: Vec::new(),
            errno: false,
            open: library::Open::default(),
            either_order: false,
            comparing_ends: false,
            side: Side::New,
            writes: None,
        }
    }

    /// The same, and with `globals`, and `errno` when `errno`, compared at
    /// every call as its arguments are.
    pub fn showing(self, globals: &[Global], errno: bool, types: &Typedefs) -> StandIns {
        let is_integer = |g: &Global| matches!(types.classify(&global_type(&g.decl)), Kind::Int { .. });
        let shown = globals.iter().map(|g| Shown { name: g.name.clone(), is_integer: is_integer(g) }).collect();
        StandIns { shown, errno, ..self }
    }

    /// The same, for the replay program of `side`.
    pub fn in_program_of(self, side: Side) -> StandIns {
        StandIns { side, ..self }
    }

    /// The same, and with definitions of the library functions `open`.
    /// `either_order`: the harness runs the versions in either order.
    pub fn with_library(self, open: library::Open, either_order: bool) -> StandIns {
        StandIns { open, either_order, ..self }
    }

    /// The same, for the harness that compares how both versions end.
    pub fn comparing_ends(self) -> StandIns {
        StandIns { comparing_ends: true, ..self }
    }

    /// The same, and with the stand-in for a failed `assert` when `asserts`.
    pub fn with_assert(self, asserts: bool) -> StandIns {
        StandIns { asserts, ..self }
    }

    /// The same, and where a stand-in ends the new version's run, on an input
    /// the old version has not returned from, the model calls `ended`.
    pub fn asking(self, ended: &str) -> StandIns {
        StandIns { ended: Some(ended.to_string()), shown: Vec::new(), errno: false, ..self }
    }

    /// The same, and with the stand-ins for `endings`, which the unit calls
    /// by their stand-ins' names.
    pub fn with_endings(self, endings: Vec<&'static Ending>) -> StandIns {
        StandIns { endings, ..self }
    }

    /// Whether a call hands text to outside code.
    pub fn take_text(&self) -> bool {
        self.answering().any(StandIn::takes_text)
    }

    /// Whether some text these are given was written by one of [`WRITERS`]:
    /// the model compares none there, and a replay's stand-ins cannot tell.
    pub fn take_written_text(&self) -> bool {
        self.written_slots() > 0
    }

    /// The same, with no text compared.
    pub fn without_text(&self) -> StandIns {
        let mut plain = self.clone();
        for f in &mut plain.functions {
            f.compared.retain(|a| !a.is_text());
        }
        plain
    }

    /// The same, with nothing compared that a call hands over after `...`.
    pub fn without_more(&self) -> StandIns {
        let mut named = self.clone();
        for f in &mut named.functions {
            f.compared.retain(|a| a.position < f.named);
        }
        named
    }

    /// The same, and each call writes what it can reach: the variables of
    /// `writes`, and what the parameters `written` says so of lead to. What a
    /// call hands over after `...` counts, whatever its type: `scanf` writes
    /// text there.
    pub fn writing(&self, writes: Writes, written: &Written) -> StandIns {
        let mut all = self.clone();
        for f in all.functions.iter_mut().filter(|f| !f.never_returns()) {
            let is_written = |(t, _): &&(Target, bool)| {
                t.position >= f.named || written.modelled.contains(&(f.function.clone(), t.position))
            };
            f.targets = f.pointers.iter().filter(is_written).map(|(target, _)| target.clone()).collect();
        }
        let is_any = !writes.is_empty() || all.functions.iter().any(|f| !f.targets.is_empty());
        StandIns { writes: (is_any && !all.functions.is_empty()).then_some(writes), ..all }
    }

    /// The parameters after the named ones that lead to something, by function
    /// and position: the last try writes there.
    pub fn pointers_after_the_named(&self) -> impl Iterator<Item = (String, usize)> + '_ {
        let after = |f: &StandIn| f.pointers.iter().map(|(t, _)| t.position).filter(|p| *p >= f.named).collect();
        self.functions.iter().flat_map(move |f| {
            let positions: Vec<usize> = after(f);
            positions.into_iter().map(|position| (f.function.clone(), position))
        })
    }

    pub fn is_writing(&self) -> bool {
        self.writes.is_some()
    }

    /// Where the pointers the stand-ins are handed are kept, and which are
    /// those of `f`.
    fn slots(&self) -> Vec<Slot<'_>> {
        let pairs = self.answering().flat_map(|f| f.targets.iter().map(move |target| (f, target)));
        pairs.map(|(f, target)| Slot { stand_in: &f.name, function: &f.function, target }).collect()
    }

    /// The writes of `f`, as the last thing it does before it answers.
    fn write(&self, f: &StandIn, slots: &[Slot]) -> String {
        let calls = format!("shipm_calls_{}[shipm_side]", f.function);
        let mut s = writes::by(&f.function);
        let mut own = "-1".to_string();
        let hand: String = slots.iter().filter(|slot| slot.stand_in == f.name).map(|slot| slot.hand(&calls)).collect();
        s.push_str(&writes::unchecked(&hand));
        let known = f.writes.and_then(|(j, size, extent)| {
            let k = slots.iter().position(|slot| slot.stand_in == f.name && slot.target.position == j)?;
            Some((k, size, extent))
        });
        if let Some((k, size, extent)) = known {
            let room = size.map_or("~0ul".to_string(), |k| format!("(unsigned long)shipm_a{k}"));
            let answer = format!("shipm_ret_{}[{calls}]", f.function);
            let notes = self.written_slots() > 0;
            s.push_str(&writes::unchecked(&writes::exact(&slots[k], &calls, &room, &answer, extent, notes)));
            own = format!("{} + {calls}", k * self.max_calls as usize);
        }
        let _ = writeln!(s, "  shipm_outside(shipm_order[shipm_side], {own});");
        s
    }

    fn answering(&self) -> impl Iterator<Item = &StandIn> {
        self.functions.iter().filter(|f| !f.never_returns())
    }

    /// Whether anything but its arguments is compared at a call.
    fn shows(&self) -> bool {
        self.errno || !self.shown.is_empty()
    }

    /// The function that each stand-in calls to compare the globals. A call
    /// has the number it has among all calls of its copy; the end of a run is
    /// one more. Only one call is watched, any one: the model checker tries
    /// them all, in a quarter of the time that keeping a list of what every
    /// call saw takes it.
    fn model_look(&self) -> String {
        let mut s = String::from(
            "/* What the global variables hold when a copy calls outside code, which can read them. The\n   \
             model checker picks the call to look at. */\nint shipm_watched;\n",
        );
        for g in &self.shown {
            let _ = writeln!(s, "__typeof__({0}) shipm_shown_{0};", g.name);
        }
        if self.errno {
            s.push_str("int shipm_shown_errno;\n");
        }
        s.push_str(
            "void shipm_look(void)\n{\n  if (shipm_order[shipm_side] != shipm_watched)\n    return;\n  \
             if (shipm_side == 0) {\n",
        );
        for g in &self.shown {
            let _ = match g.is_integer {
                true => writeln!(s, "    shipm_shown_{0} = {0}{OLD_SUFFIX};", g.name),
                false => writeln!(s, "    memcpy(&shipm_shown_{0}, &{0}{OLD_SUFFIX}, sizeof {0});", g.name),
            };
        }
        if self.errno {
            let _ = writeln!(s, "    shipm_shown_errno = *{ERRNO}();");
        }
        let mut same: Vec<String> = self
            .shown
            .iter()
            .map(|g| match g.is_integer {
                true => format!("shipm_shown_{0} == {0}", g.name),
                false => format!("memcmp(&shipm_shown_{0}, &{0}, sizeof {0}) == 0", g.name),
            })
            .collect();
        if self.errno {
            same.push(format!("shipm_shown_errno == *{ERRNO}()"));
        }
        let _ = writeln!(
            s,
            "  }} else if (shipm_watched <= shipm_order[0] && !({})) {{\n    shipm_calls_differ = 1;\n  }}\n}}",
            same.join(" &&\n      ")
        );
        s
    }

    /// The body of a stand-in that ends a run, in the harness that compares
    /// how both versions end: the old version's end runs the new version, and
    /// that one's end is compared with it. `how` is a number for the function
    /// that ends it, and `values` are the numbers that function is given, each
    /// with its type; `seen` when code that can read the global variables
    /// still runs then.
    fn model_both_end(&self, how: usize, values: &[(&str, String)], seen: bool) -> String {
        let look = if seen && self.shows() { "  shipm_look();\n" } else { "" };
        let mut s = String::new();
        for (k, (c_type, _)) in values.iter().enumerate() {
            let _ = writeln!(s, "  static {c_type} shipm_was_{k};");
        }
        let _ = writeln!(s, "{look}  if (shipm_side == 0) {{\n    shipm_end = {how};");
        let mut same = format!("shipm_end == {how}");
        for (k, (_, value)) in values.iter().enumerate() {
            let _ = writeln!(s, "    shipm_was_{k} = {value};");
            let _ = write!(same, " && shipm_was_{k} == {value}");
        }
        let _ = writeln!(
            s,
            "    shipm_run_new();\n  }} else {{\n    __CPROVER_assert({same} && shipm_calls_equal(), \"shipm.end\");\n  }}\n  \
             __CPROVER_assume(0);"
        );
        s
    }

    /// How many buffers written by [`WRITERS`] the model keeps: every one a
    /// copy can have, or none when no text is compared.
    fn written_slots(&self) -> usize {
        if !self.take_text() {
            return 0;
        }
        self.answering().filter(|f| f.is_first() && f.writes.is_some()).count() * self.max_calls as usize
    }

    /// What the values a stand-in gives and is given are read as, by its
    /// name, with typedefs followed: for the report.
    pub fn number_types(&self, types: &Typedefs) -> BTreeMap<String, StandInTypes> {
        let number = |c_type: &String| types.number_type(c_type).unwrap_or_else(|| c_type.clone());
        let argument = |a: &Argument| if a.is_text() { TEXT.to_string() } else { number(&a.c_type) };
        let of = |f: &StandIn| StandInTypes {
            answer: f.answer.as_ref().map(number).unwrap_or_default(),
            arguments: f.compared.iter().map(argument).collect(),
        };
        let mut all: BTreeMap<String, StandInTypes> = BTreeMap::new();
        for f in &self.functions {
            let own = of(f);
            match all.get_mut(&f.function) {
                None => _ = all.insert(f.function.clone(), own),
                Some(seen) => join(&mut seen.arguments, own.arguments),
            }
        }
        all
    }

    /// The text for the model checker: each stand-in, then the two functions
    /// the harness calls. `shipm_stubs_begin` fills the shared answers with
    /// any value, and `shipm_calls_equal` says whether both copies made the
    /// same calls.
    pub fn model(&self) -> String {
        let n = self.max_calls;
        let logs = !self.functions.is_empty() || self.comparing_ends;
        let looks = self.shows() && (self.comparing_ends || self.answering().next().is_some());
        let end = match &self.ended {
            Some(ended) => format!("  if (!shipm_second && shipm_side == 1)\n    {ended}();\n{MODEL_END}"),
            None => MODEL_END.to_string(),
        };
        let compared = if self.take_text() { "integer, floating-point and text" } else { "integer and floating-point" };
        let mut s = format!(
            "\n/* shipm: stand-ins for code outside both versions (generated). Both copies get\n   \
             the same answer for their k-th call to a function; their calls are compared\n   \
             in order, with their {compared} arguments. */\n",
        );
        if self.take_text() {
            s.push_str(&model_text_reader(self.written_slots()));
        }
        if logs {
            let calls = n as usize * self.functions.len();
            let _ = writeln!(s, "int shipm_calls_differ;\nint shipm_order[2];\nint shipm_order_fn[{}];", calls.max(1));
            if looks {
                s.push_str(&self.model_look());
            }
        }
        if self.comparing_ends {
            s.push_str("/* What ended the old copy's run. */\nint shipm_end;\n");
        }
        let slots = self.slots();
        if self.writes.is_some() {
            s.push_str(&writes::head(&slots, n));
            for f in self.answering() {
                if f.is_first() {
                    s.push_str(&writes::declare_by(&f.function));
                }
                if let Some((j, ..)) = f.writes {
                    let own = slots.iter().filter(|slot| slot.stand_in == f.name && slot.target.position == j);
                    s.extend(own.map(writes::declare_exact));
                }
            }
        }
        for (id, f) in self.functions.iter().enumerate() {
            let name = &f.name;
            let ends = |plain: &str| match self.comparing_ends {
                true => {
                    let values: Vec<_> =
                        f.integers().map(|a| (a.c_type.as_str(), format!("shipm_a{}", a.position))).collect();
                    self.model_both_end(ENDINGS.len() + 1 + id, &values, true)
                }
                false => plain.to_string(),
            };
            if f.never_returns() {
                let _ = writeln!(s, "{} {name}({})\n{{\n{}}}", f.return_type, f.params, ends(&end));
                continue;
            }
            let function = &f.function;
            let calls = format!("shipm_calls_{function}");
            if f.is_first() {
                let _ = writeln!(s, "int {calls}[2];");
            }
            if let Some(t) = f.answer.as_ref().filter(|_| f.is_first()) {
                let _ = writeln!(s, "{t} shipm_ret_{function}[{n}];");
            }
            for Argument { position: j, c_type, how } in &f.compared {
                let log = format!("shipm_args_{name}_{j}");
                let _ = match how {
                    How::Text { .. } => {
                        writeln!(s, "shipm_chars {log}[{n}];\nint {log}_size[{n}];")
                    }
                    _ => writeln!(s, "{c_type} {log}[{n}];"),
                };
            }
            let _ = writeln!(s, "{} {name}({})\n{{", f.return_type, f.params);
            // One version declares that it never returns, the other uses
            // what it answers.
            if let Some(side) = f.no_return.iter().position(|ends| *ends) {
                let _ = writeln!(s, "  if (shipm_side == {side}) {{\n{}  }}", ends(MODEL_END));
            }
            // A bound of the check: reaching it is a property of its own, and
            // paths past it are not explored.
            let _ = writeln!(s, "  __CPROVER_assert({calls}[shipm_side] < {n}, \"shipm.bound.calls\");");
            let _ = writeln!(s, "  __CPROVER_assume({calls}[shipm_side] < {n});");
            // Each text is read before the call is looked at: one reading
            // serves the side that records it and the side that compares.
            for a in f.compared.iter().filter(|a| a.is_text()) {
                let j = a.position;
                let _ = writeln!(
                    s,
                    "  shipm_read_text((const char *)shipm_a{j}, {});\n  shipm_chars shipm_t{j} = shipm_text;\n  \
                     int shipm_s{j} = shipm_text_size;",
                    a.most()
                );
            }
            let _ = writeln!(s, "  if (shipm_side == 0) {{\n    shipm_order_fn[shipm_order[0]] = {id};");
            let mut same_args = Vec::new();
            for a in &f.compared {
                let j = a.position;
                let log = format!("shipm_args_{name}_{j}");
                let (was, is) = (format!("{log}[{calls}[1]]"), format!("shipm_a{j}"));
                // By what it says, never by where it is: both copies can
                // write to a variable of another file.
                let kept = if a.is_text() { format!("shipm_t{j}") } else { is.clone() };
                let _ = writeln!(s, "    {log}[{calls}[0]] = {kept};");
                same_args.push(match a.how {
                    How::Integer => format!("{was} == {is}"),
                    How::Float => format!("({})", equal_floats(&was, &is)),
                    How::Text { .. } => {
                        let _ = writeln!(s, "    {log}_size[{calls}[0]] = shipm_s{j};");
                        format!("{was} == {kept} && {log}_size[{calls}[1]] == shipm_s{j}")
                    }
                });
            }
            let _ = writeln!(
                s,
                "  }} else if (shipm_order[1] >= shipm_order[0] || shipm_order_fn[shipm_order[1]] != {id}) {{\n    shipm_calls_differ = 1;"
            );
            if !same_args.is_empty() {
                let _ = writeln!(s, "  }} else if (!({})) {{\n    shipm_calls_differ = 1;", same_args.join(" && "));
            }
            s.push_str("  }\n");
            if looks {
                s.push_str("  shipm_look();\n");
            }
            s.push_str("  shipm_order[shipm_side]++;\n");
            if self.writes.is_some() {
                s.push_str(&self.write(f, &slots));
            } else if let (Some((j, size, _)), true) = (f.writes, self.written_slots() > 0) {
                let size = size.map_or("-1".to_string(), |k| format!("shipm_a{k}"));
                let _ = writeln!(s, "  shipm_note_written((const char *)shipm_a{j}, (unsigned long){size});");
            }
            if f.answer.is_some() {
                let _ = writeln!(s, "  return shipm_ret_{function}[{calls}[shipm_side]++];\n}}");
            } else {
                let _ = writeln!(s, "  {calls}[shipm_side]++;\n}}");
            }
        }
        if self.asserts {
            let end = if self.comparing_ends { self.model_both_end(ENDINGS.len(), &[], false) } else { end.clone() };
            let _ = writeln!(s, "{ASSERT_SIGNATURE}\n{{\n{end}}}");
        }
        for e in &self.endings {
            let end = match self.comparing_ends {
                true => {
                    let how = ENDINGS.iter().position(|other| other.kind() == e.kind()).unwrap_or_default();
                    let status = [("int", "shipm_status".to_string())];
                    self.model_both_end(how, if e.status { &status } else { &[] }, e.runs_handlers())
                }
                false => end.clone(),
            };
            let _ = writeln!(s, "{}\n{{\n{end}}}", endings::signature(e));
        }
        if let Some(writes) = &self.writes {
            s.push_str(&writes::outside(writes, &slots, n));
        }
        s.push_str(&library::definitions(&self.open, self.either_order));

        s.push_str("\nvoid shipm_stubs_begin(void)\n{\n");
        if looks {
            s.push_str("  int shipm_any_call;\n  shipm_watched = shipm_any_call;\n");
        }
        for f in self.answering().filter(|f| f.is_first()) {
            if let Some(t) = &f.answer {
                let name = &f.name;
                let _ = writeln!(s, "  {t} shipm_rets_{name}[{n}];");
                let _ = writeln!(s, "  memcpy(shipm_ret_{name}, shipm_rets_{name}, sizeof shipm_ret_{name});");
            }
        }
        s.push_str("}\n\nint shipm_calls_equal(void)\n{\n");
        if logs {
            s.push_str("  return !shipm_calls_differ && shipm_order[0] == shipm_order[1];\n}\n");
        } else {
            s.push_str("  return 1;\n}\n");
        }
        s
    }

    /// Reports what the globals hold while `name` is called, by the names
    /// [`differences`](crate::replay::differences) looks for.
    fn replay_look(&self, name: &str) -> String {
        let suffix = if self.side == Side::Old { OLD_SUFFIX } else { "" };
        let mut s = String::new();
        if self.errno {
            let _ = writeln!(s, "  int shipm_errno_now = shipm_get_errno();");
        }
        for Shown { name: g, .. } in &self.shown {
            let _ =
                writeln!(s, "  shipm_report_value(\"during.{name}.{g}\", (void *)&{g}{suffix}, sizeof {g}{suffix});");
        }
        if self.errno {
            let _ = writeln!(
                s,
                "  shipm_report_value(\"during.{name}.errno\", &shipm_errno_now, sizeof shipm_errno_now);\n  \
                 shipm_set_errno(shipm_errno_now);"
            );
        }
        s
    }

    /// The text for one version's replay program: each stand-in reports the
    /// call and gives the answer the counterexample holds for it.
    pub fn replay(&self) -> String {
        let n = self.max_calls;
        let mut s = String::from(
            "\n/* shipm: stand-ins for code outside this version (generated): each reports its\n   \
             call and gives the counterexample's answer. */\n",
        );
        for f in &self.functions {
            let name = &f.name;
            if f.never_returns() {
                let numbers: String = f
                    .integers()
                    .map(|a| format!("  shipm_report_number((long long)shipm_a{});\n", a.position))
                    .collect();
                let _ = writeln!(
                    s,
                    "{} {name}({})\n{{\n{}{numbers}  shipm_report_no_return(\"{name}\");\n}}",
                    f.return_type,
                    f.params,
                    self.replay_look(name)
                );
                continue;
            }
            let function = &f.function;
            let calls = format!("shipm_calls_{function}");
            if f.is_first() {
                let _ = writeln!(s, "int {calls};");
            }
            if let Some(t) = f.answer.as_ref().filter(|_| f.is_first()) {
                let _ = writeln!(s, "{t} shipm_ret_{function}[{n}];");
            }
            let _ = writeln!(s, "{} {name}({})\n{{", f.return_type, f.params);
            let _ = writeln!(s, "  if ({calls} >= {n})\n    shipm_report_bound(\"shipm.bound.calls\");");
            let _ = writeln!(s, "  shipm_report_call(\"{function}\");");
            for a in &f.compared {
                let j = a.position;
                let _ = match a.how {
                    How::Integer => writeln!(s, "  shipm_report_arg((const void *)&shipm_a{j}, sizeof shipm_a{j});"),
                    How::Float => {
                        writeln!(s, "  shipm_report_float_arg((const void *)&shipm_a{j}, sizeof shipm_a{j});")
                    }
                    How::Text { .. } => {
                        writeln!(s, "  shipm_report_text_arg((const char *)shipm_a{j}, {});", a.most())
                    }
                };
            }
            s.push_str("  shipm_report_call_end();\n");
            s.push_str(&self.replay_look(function));
            if f.answer.is_some() {
                let _ = writeln!(s, "  return shipm_ret_{function}[{calls}++];\n}}");
            } else {
                let _ = writeln!(s, "  {calls}++;\n}}");
            }
        }
        if self.asserts {
            let _ = writeln!(s, "{ASSERT_SIGNATURE}\n{{\n  shipm_report_assert(shipm_assertion);\n}}");
        }
        for e in self.endings.iter().filter(|e| !e.sanitized) {
            let report = match e.status {
                true => format!("shipm_report_exit(\"{}\", shipm_status)", e.name),
                false => format!("shipm_report_no_return(\"{}\")", e.name),
            };
            let look = if e.runs_handlers() { self.replay_look(e.name) } else { String::new() };
            let _ = writeln!(s, "{}\n{{\n{look}  {report};\n}}", endings::signature(e));
        }

        s.push_str("\nvoid shipm_stubs_begin(void)\n{\n");
        for f in self.answering().filter(|f| f.is_first() && f.answer.is_some()) {
            let name = &f.name;
            let _ =
                writeln!(s, "  shipm_read_input(\"shipm_rets_{name}\", shipm_ret_{name}, sizeof shipm_ret_{name});");
        }
        s.push_str("}\n");
        s
    }
}

/// The head of the stand-in for a failed `assert`.
const ASSERT_SIGNATURE: &str =
    "void shipm_assert_fail(const char *shipm_assertion, const char *shipm_file, unsigned int shipm_line,\n\
     \x20                      const char *shipm_function)";

/// How the model ends a copy's run. When the copy that runs second ends and
/// the first one returned on the same input, that is worth a replay.
const MODEL_END: &str = "  __CPROVER_assert(!(shipm_second && shipm_side == 1), \"shipm.assert.new\");\n  \
     __CPROVER_assert(!(shipm_second && shipm_side == 0), \"shipm.assert.old\");\n  \
     __CPROVER_assume(0);\n";

fn stand_in(proto: &CFunction, types: &Typedefs, no_return: [bool; 2]) -> Result<StandIn, Unsupported> {
    let answer = match types.classify(&proto.return_type) {
        _ if no_return == [true, true] => None,
        Kind::Int { c_type } | Kind::Float { c_type } => Some(c_type),
        Kind::Void => None,
        _ => return Err(Unsupported(format!("outside function {} returns {}", proto.name, proto.return_type))),
    };
    let has = |j: usize| j < proto.params.len();
    let writes = WRITERS
        .iter()
        .find(|(name, j, size, _)| *name == proto.name && has(*j) && size.is_none_or(has))
        .map(|(_, j, size, extent)| (*j, *size, *extent));
    Ok(StandIn {
        name: proto.name.clone(),
        function: proto.name.clone(),
        return_type: proto.return_type.clone(),
        params: parameters(proto),
        answer,
        compared: compared(proto, types),
        named: proto.params.iter().filter(|p| p.type_text != "...").count(),
        writes,
        pointers: writes::pointers(proto, types),
        targets: Vec::new(),
        no_return,
    })
}

/// Adds what a function's next stand-in is given to what the others are. Where
/// two calls hand over something else at one place, no type is right for both.
fn join(seen: &mut Vec<String>, more: Vec<String>) {
    for (k, t) in more.into_iter().enumerate() {
        match seen.get_mut(k) {
            None => seen.push(t),
            Some(seen) if *seen == t => {}
            Some(seen) => seen.clear(),
        }
    }
}

/// How a function that is declared like `proto` starts.
pub fn head(proto: &CFunction) -> String {
    format!("{} {}({})", proto.return_type, proto.name, parameters(proto))
}

/// The parameters of `proto`, named `shipm_a<j>`.
fn parameters(proto: &CFunction) -> String {
    let named = |(j, p): (usize, &CParam)| match p.type_text.as_str() {
        "..." => "...".to_string(),
        t => declare(t, &format!("shipm_a{j}")),
    };
    let params: Vec<String> = proto.params.iter().enumerate().map(named).collect();
    if params.is_empty() {
        "void".to_string()
    } else {
        params.join(", ")
    }
}

/// The arguments of a call to `proto` that are compared.
fn compared(proto: &CFunction, types: &Typedefs) -> Vec<Argument> {
    let argument = |(position, p): (usize, &CParam)| {
        let (c_type, how) = match types.classify(&p.type_text) {
            Kind::Int { c_type } => (c_type, How::Integer),
            Kind::Float { c_type } => (c_type, How::Float),
            _ if types.is_text(&p.type_text) => {
                let length = proto.params.get(position + 1).and_then(|next| length(next, types));
                (p.type_text.clone(), How::Text { length })
            }
            _ => return None,
        };
        Some(Argument { position, c_type, how })
    };
    proto.params.iter().enumerate().filter_map(argument).collect()
}

/// Whether `p`, right after a text, is that text's length: an integer named
/// like one, or a `size_t`.
fn length(p: &CParam, types: &Typedefs) -> Option<Length> {
    let Kind::Int { c_type } = types.classify(&p.type_text) else { return None };
    let is_length = is_length_name(p.name.trim_matches('_')) || matches!(c_type.as_str(), "size_t" | "ssize_t");
    is_length.then(|| Length { signed: !is_unsigned(&c_type) })
}

/// A function of `outside` whose arguments would be compared in one way for
/// the old version and in another for the new, because each declares it its
/// own way. A pull request could otherwise switch a comparison off: `level`
/// renamed to `len` makes it the length of the message before it.
pub fn declared_differently(
    outside: &[String],
    old: (&[CFunction], &Typedefs),
    new: (&[CFunction], &Typedefs),
) -> Option<String> {
    let how = |(declared, types): (&[CFunction], &Typedefs), name: &str| {
        let proto = declared.iter().find(|p| p.name == name)?;
        Some(compared(proto, types).into_iter().map(|a| (a.position, a.how)).collect::<Vec<_>>())
    };
    outside.iter().find(|name| matches!((how(old, name), how(new, name)), (Some(a), Some(b)) if a != b)).cloned()
}

/// What the model reads and compares text with. `slots` is how many buffers
/// written by outside code it keeps track of; none leaves that part out.
///
/// A text is one number, its characters side by side, so that a message the
/// source spells out is a constant to the model checker and costs what an
/// integer argument does. The reads are written out one by one: a loop would
/// need unwinding, and reach the smaller bounds the check tries first.
fn model_text_reader(slots: usize) -> String {
    let mut s = String::from(
        "/* The text an argument points to: its characters as one number, 0 after the last,\n   \
            and how many were read, the zero byte that ends it among them. */\n\
         typedef unsigned __int128 shipm_chars;\n\
         shipm_chars shipm_text;\nint shipm_text_size;\n",
    );
    // Asking whether a stray pointer can be read is not a fault of the code
    // that is checked.
    s.push_str("#pragma CPROVER check push\n#pragma CPROVER check disable \"pointer-primitive\"\n");
    if slots > 0 {
        // One character stands for the buffer: while its first one is as the
        // library function found it, the version has not written over it.
        let _ = writeln!(
            s,
            "/* Buffers that a library function wrote: where, how large, and the first character\n   \
                each held then. */\n\
             const char *shipm_written[2][{slots}];\nunsigned long shipm_written_size[2][{slots}];\n\
             char shipm_written_first[2][{slots}];\nint shipm_written_count[2];\n\
             void shipm_note_written(const char *p, unsigned long size)\n{{\n  \
             int i = shipm_written_count[shipm_side];\n  \
             if (size == 0 || p == 0 || !__CPROVER_r_ok(p, 1))\n    return;\n  \
             shipm_written[shipm_side][i] = p;\n  shipm_written_size[shipm_side][i] = size;\n  \
             shipm_written_first[shipm_side][i] = *p;\n  shipm_written_count[shipm_side]++;\n}}\n\
             /* How many characters from p on stand before such a buffer: at most `most`. */\n\
             int shipm_unwritten(const char *p, int most)\n{{\n  const char *w;\n  long at;"
        );
        for i in 0..slots {
            let _ = writeln!(
                s,
                "  w = shipm_written[shipm_side][{i}];\n  \
                 if ({i} < shipm_written_count[shipm_side] && __CPROVER_same_object(p, w)) {{\n    \
                 at = (long)__CPROVER_POINTER_OFFSET(w) - (long)__CPROVER_POINTER_OFFSET(p);\n    \
                 if (at < most && (at >= 0 || (unsigned long)-at < shipm_written_size[shipm_side][{i}]) &&\n        \
                 __CPROVER_r_ok(w, 1) && *w == shipm_written_first[shipm_side][{i}])\n      most = at < 0 ? 0 : (int)at;\n  }}"
            );
        }
        s.push_str("  return most;\n}\n");
    }
    s.push_str(
        "void shipm_read_text(const char *p, int most)\n{\n  _Bool on = p != 0;\n  unsigned char c;\n  \
         shipm_text = 0;\n  shipm_text_size = 0;\n",
    );
    if slots > 0 {
        s.push_str("  most = shipm_unwritten(p, most);\n");
    }
    for k in 0..TEXT_CHARS {
        let _ = writeln!(
            s,
            "  on = on && {k} < most && __CPROVER_r_ok(p + {k}, 1);\n  c = on ? p[{k}] : 0;\n  \
             shipm_text |= (shipm_chars)c << {};\n  shipm_text_size += on;\n  on = on && c != 0;",
            8 * k
        );
    }
    s.push_str("}\n#pragma CPROVER check pop\n");
    s
}
