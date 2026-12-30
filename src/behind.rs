//! What a crash both versions share would hide.
//!
//! Most C functions fail on some input the harness may choose: an old
//! overflow, an index no caller passes. The search ends at the first
//! finding, so behind such an input a change would never be looked for. This
//! asks the model checker again, with every safety check of the *old*
//! version's own code turned into an assumption: only inputs on which the old
//! version is well-behaved are left. The new version keeps its checks, so a
//! crash that only it has is still found, at any depth.
//!
//! As everywhere, CBMC only proposes: what it finds counts once the replay
//! shows it. When nothing is found `both_misbehave` stands, with a sentence
//! about what the search came to. Each program linked for this is audited as
//! the first one was, and one that the audit refuses is asked nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;

use crate::audit::{self, Known};
use crate::cbmc;
use crate::check::NEVER_STARTED;
use crate::endings;
use crate::harness::Bounds;
use crate::model::Outcome;
use crate::names::{Tag, OLD_SUFFIX};
use crate::numbers::Numbers;
use crate::reach::Questions;
use crate::rename::Unit;
use crate::tools::Toolchain;
use crate::verdict::{deepen, settle, unwind_schedule, Replay};

/// How the names in [`LIBRARY`] start; the rest is the function's own name.
pub const ASSUMING: &str = "shipm_assume_";

/// C library functions that read or write through their arguments, or that
/// have no result for one. CBMC checks that inside its own library, which
/// both versions share, so those checks cannot become assumptions for one of
/// them. The old version calls stand-ins instead, which assume the same and
/// then call the real one. Each function has its name, its declaration and
/// its stand-in here. The texts are not preprocessed, so they can use no
/// macro, not even `__INT_MAX__`.
const LIBRARY: &[(&str, &str, &str)] = &[
    (
        "memcpy",
        "void *memcpy(void *, const void *, shipm_size);",
        "\
void *shipm_assume_memcpy(void *to, const void *from, shipm_size n)
{
  __CPROVER_assume(__CPROVER_r_ok(from, n) && __CPROVER_w_ok(to, n));
  __CPROVER_assume(!__CPROVER_same_object(to, from) || (const char *)from >= (const char *)to + n ||
                   (const char *)to >= (const char *)from + n);
  return memcpy(to, from, n);
}
",
    ),
    (
        "memmove",
        "void *memmove(void *, const void *, shipm_size);",
        "\
void *shipm_assume_memmove(void *to, const void *from, shipm_size n)
{
  __CPROVER_assume(__CPROVER_r_ok(from, n) && __CPROVER_w_ok(to, n));
  return memmove(to, from, n);
}
",
    ),
    (
        "memset",
        "void *memset(void *, int, shipm_size);",
        "\
void *shipm_assume_memset(void *to, int byte, shipm_size n)
{
  __CPROVER_assume(__CPROVER_w_ok(to, n));
  return memset(to, byte, n);
}
",
    ),
    (
        "memcmp",
        "int memcmp(const void *, const void *, shipm_size);",
        "\
int shipm_assume_memcmp(const void *a, const void *b, shipm_size n)
{
  __CPROVER_assume(__CPROVER_r_ok(a, n) && __CPROVER_r_ok(b, n));
  return memcmp(a, b, n);
}
",
    ),
    (
        "strlen",
        "shipm_size strlen(const char *);",
        "\
shipm_size shipm_assume_strlen(const char *s)
{
  shipm_text(s, ~(shipm_size)0);
  return strlen(s);
}
",
    ),
    (
        "strcpy",
        "char *strcpy(char *, const char *);",
        "\
char *shipm_assume_strcpy(char *to, const char *from)
{
  shipm_size n = shipm_text(from, ~(shipm_size)0) + 1;
  __CPROVER_assume(__CPROVER_w_ok(to, n));
  __CPROVER_assume(!__CPROVER_same_object(to, from) || from >= to + n || to >= from + n);
  return strcpy(to, from);
}
",
    ),
    (
        "strncpy",
        "char *strncpy(char *, const char *, shipm_size);",
        "\
char *shipm_assume_strncpy(char *to, const char *from, shipm_size n)
{
  shipm_size read = shipm_text(from, n);
  __CPROVER_assume(__CPROVER_w_ok(to, n));
  __CPROVER_assume(!__CPROVER_same_object(to, from) || from >= to + n || to >= from + read + 1);
  return strncpy(to, from, n);
}
",
    ),
    (
        "strcat",
        "char *strcat(char *, const char *);",
        "\
char *shipm_assume_strcat(char *to, const char *from)
{
  shipm_size had = shipm_text(to, ~(shipm_size)0), n = had + shipm_text(from, ~(shipm_size)0) + 1;
  __CPROVER_assume(__CPROVER_w_ok(to, n));
  __CPROVER_assume(!__CPROVER_same_object(to, from) || from >= to + n || to >= from + (n - had));
  return strcat(to, from);
}
",
    ),
    (
        "strncat",
        "char *strncat(char *, const char *, shipm_size);",
        "\
char *shipm_assume_strncat(char *to, const char *from, shipm_size most)
{
  shipm_size had = shipm_text(to, ~(shipm_size)0), n = had + shipm_text(from, most) + 1;
  __CPROVER_assume(__CPROVER_w_ok(to, n));
  __CPROVER_assume(!__CPROVER_same_object(to, from) || from >= to + n || to >= from + (n - had));
  return strncat(to, from, most);
}
",
    ),
    (
        "strcmp",
        "int strcmp(const char *, const char *);",
        "\
int shipm_assume_strcmp(const char *a, const char *b)
{
  shipm_texts(a, b, ~(shipm_size)0);
  return strcmp(a, b);
}
",
    ),
    (
        "strncmp",
        "int strncmp(const char *, const char *, shipm_size);",
        "\
int shipm_assume_strncmp(const char *a, const char *b, shipm_size most)
{
  shipm_texts(a, b, most);
  return strncmp(a, b, most);
}
",
    ),
    (
        "strchr",
        "char *strchr(const char *, int);",
        "\
char *shipm_assume_strchr(const char *s, int c)
{
  shipm_text(s, ~(shipm_size)0);
  return strchr(s, c);
}
",
    ),
    (
        "strrchr",
        "char *strrchr(const char *, int);",
        "\
char *shipm_assume_strrchr(const char *s, int c)
{
  shipm_text(s, ~(shipm_size)0);
  return strrchr(s, c);
}
",
    ),
    (
        "abs",
        "int abs(int);",
        "\
int shipm_assume_abs(int i)
{
  __CPROVER_assume(i >= -(int)(~0u >> 1));
  return abs(i);
}
",
    ),
    (
        "labs",
        "long labs(long);",
        "\
long shipm_assume_labs(long i)
{
  __CPROVER_assume(i >= -(long)(~0ul >> 1));
  return labs(i);
}
",
    ),
    (
        "llabs",
        "long long llabs(long long);",
        "\
long long shipm_assume_llabs(long long i)
{
  __CPROVER_assume(i >= -(long long)(~0ull >> 1));
  return llabs(i);
}
",
    ),
];

/// What the stand-ins in [`LIBRARY`] share.
const LIBRARY_HEAD: &str = "\
typedef __typeof__(sizeof 0) shipm_size;

/* The length of a text of at most `most` characters, each of them readable. */
static shipm_size shipm_text(const char *s, shipm_size most)
{
  shipm_size k = 0;
  while (k < most) {
    __CPROVER_assume(__CPROVER_r_ok(s + k, 1));
    if (s[k] == 0)
      break;
    k++;
  }
  return k;
}

/* Two texts are read as far as they are equal. */
static void shipm_texts(const char *a, const char *b, shipm_size most)
{
  shipm_size k = 0;
  while (k < most) {
    __CPROVER_assume(__CPROVER_r_ok(a + k, 1) && __CPROVER_r_ok(b + k, 1));
    if (a[k] != b[k] || a[k] == 0)
      break;
    k++;
  }
}
";

/// No other difference within the bounds.
pub const NOTHING_ELSE: &str =
    "no other difference was found within the bounds on inputs where the old version fails no check";
/// No input was left to look at.
pub const NOTHING_LEFT: &str =
    "nothing was compared: no input within the bounds gets through both versions without failing a check";
/// The function's time cap came first.
pub const OUT_OF_TIME: &str = "the search for another difference ran out of time";
/// Stands before why the search has no answer.
pub const UNSETTLED: &str = "the search for another difference settled nothing: ";
/// The inputs left still make both versions fail, so a crash only one of them
/// has may be behind that.
const FAIL_AGAIN: &str = "both versions fail on the inputs left too";

/// The reason a search ends for when the function's time is over.
const TIME_CAP: &str = "time cap";

/// One function whose best finding is a crash both versions share.
pub struct Behind<'a> {
    pub tc: &'a Toolchain,
    /// The model checker's folder.
    pub dir: &'a Path,
    /// What the check put into the program the first search ran on, which the
    /// audit has passed.
    pub known: &'a Known,
    /// The old unit as the first search had it.
    pub old_model: &'a str,
    /// The new unit with the harness and the stand-ins; each one compares more
    /// than the one before it.
    pub models: Vec<String>,
    /// The one that compares how both versions end the run, where both can.
    /// It always runs the old version first, on whose checks the inputs left
    /// depend, so it can settle what the others cannot.
    pub ends: Option<String>,
    /// The same with questions in place of the checks, and those questions.
    pub asks: (String, &'a Questions),
    /// The models start with the check that the harness is reached.
    pub has_constructors: bool,
    /// Where the first search ended. No smaller unwind bound had a
    /// difference, so this one starts there.
    pub bounds: Bounds,
    pub full_unwind: u32,
    pub replays: &'a [Replay<'a>],
    pub numbers: &'a Numbers,
    /// What is left of the function's time cap.
    pub left: &'a dyn Fn() -> Duration,
}

impl Behind<'_> {
    /// `both`, or the difference it would have hidden; and which of the
    /// models showed that.
    pub fn look(&self, both: Outcome) -> (Outcome, usize) {
        let mut last = 0;
        let mut open = self.prepare().unwrap_or_else(|e| Err(format!("{e:#}"))).err();
        for (k, model) in self.models.iter().enumerate() {
            if open.is_some() {
                break;
            }
            last = k;
            match self.search(model) {
                Outcome::Same { .. } => {}
                Outcome::Unknown { reason } => open = Some(reason),
                found => return (found, k),
            }
        }
        if let (Some(model), false) = (&self.ends, open.as_ref().is_some_and(|why| why.starts_with(TIME_CAP))) {
            match self.search(model) {
                Outcome::Same { .. } => {}
                Outcome::Unknown { reason } => open = open.or(Some(reason)),
                found => return (found, last),
            }
        }
        let is_any_left = if open.is_none() { self.is_any_left() } else { Ok(None) };
        let why = match (open, is_any_left) {
            (Some(reason), _) | (None, Err(reason)) => match reason.strip_prefix(TIME_CAP) {
                Some(up_to) => format!("{OUT_OF_TIME}{up_to}"),
                None => format!("{UNSETTLED}{reason}"),
            },
            (None, Ok(Some(false))) => NOTHING_LEFT.into(),
            (None, Ok(_)) => NOTHING_ELSE.into(),
        };
        let both = match both {
            Outcome::BothMisbehave { inputs, sanitizer, differences, .. } => {
                Outcome::BothMisbehave { inputs, sanitizer, differences, reason: Some(why) }
            }
            other => other,
        };
        (both, last)
    }

    fn search(&self, model: &str) -> Outcome {
        match self.link(model) {
            Ok(Ok(())) => {}
            Ok(Err(reason)) => return Outcome::Unknown { reason },
            Err(e) => return Outcome::Unknown { reason: format!("{e:#}") },
        }
        let mut schedule = unwind_schedule(self.full_unwind);
        schedule.retain(|unwind| *unwind >= self.bounds.unwind);
        deepen(&schedule, |unwind| {
            let time_cap = || Ok(Outcome::Unknown { reason: TIME_CAP.into() });
            let bounds = Bounds { unwind, ..self.bounds };
            let ask = |run: Run| -> Result<Option<Outcome>> {
                if (self.left)().is_zero() {
                    return Ok(None);
                }
                let mut found = run(self.tc, self.dir, &self.known.tag, &bounds, (self.left)())?;
                if self.has_constructors && !found.timed_out && !found.take_started() {
                    return Ok(Some(Outcome::Unknown { reason: NEVER_STARTED.into() }));
                }
                self.numbers.store(&mut found);
                let shown = settle(&found, self.replays, None, unwind == self.full_unwind);
                // A replay the cap cut short says nothing more than that.
                let is_cut = matches!(shown, Outcome::Unknown { .. }) && (self.left)().is_zero();
                Ok((!found.timed_out && !is_cut).then_some(shown))
            };
            let why = match ask(cbmc::run)? {
                None => return time_cap(),
                Some(Outcome::BothMisbehave { .. }) => FAIL_AGAIN.to_string(),
                Some(Outcome::Unknown { reason }) => reason,
                Some(shown) => return Ok(shown),
            };
            // CBMC and the sanitizers do not see every fault alike, and not
            // every check of the C library's can be assumed for one version.
            // Then only inputs on which the new version fails no check
            // either. A difference there counts. That there is none does not:
            // the first question is still open.
            match ask(cbmc::run_unharmed)? {
                None => time_cap(),
                Some(Outcome::Same { .. } | Outcome::BothMisbehave { .. } | Outcome::Unknown { .. }) => {
                    Ok(Outcome::Unknown { reason: why })
                }
                Some(shown) => Ok(shown),
            }
        })
    }

    /// Whether any input gets to the comparison with no check failing on its
    /// way; `None` when that is not known, and an error when the audit
    /// refuses the program. An end both versions share is a comparison too.
    fn is_any_left(&self) -> Result<Option<bool>, String> {
        let (text, questions) = &self.asks;
        match self.link(text) {
            Ok(Ok(())) => {}
            Ok(Err(reason)) if reason != TIME_CAP => return Err(reason),
            _ => return Ok(None),
        }
        let bounds = Bounds { unwind: self.full_unwind, ..self.bounds };
        let found = cbmc::reached_unharmed(self.tc, self.dir, &self.known.tag, &bounds, (self.left)());
        let answer = found.ok().and_then(|found| questions.read(&found));
        Ok(answer.map(|answer| answer.compared || answer.ended))
    }

    /// The files every program here is linked from but for the new version's:
    /// the old version with its checks assumed, and the library's stand-ins.
    /// The inner error says why there is nothing to ask.
    fn prepare(&self) -> Result<Result<(), String>> {
        let tag = &self.known.tag;
        let (old, library) = assuming(self.old_model, &self.known.target, tag)?;
        fs::write(self.dir.join("behind-old.i"), old)?;
        fs::write(self.dir.join(LIBRARY_FILE), library)?;
        let done =
            cbmc::assume_checks(self.tc, self.dir, Path::new("behind-old.i"), Path::new(OLD_FILE), tag, (self.left)())?;
        Ok(if done { Ok(()) } else { Err(TIME_CAP.into()) })
    }

    /// Links `model` with what [`Behind::prepare`] left and audits the
    /// program. The inner error says why there is nothing to ask.
    fn link(&self, model: &str) -> Result<Result<(), String>> {
        fs::write(self.dir.join("behind-new.i"), model)?;
        let files = ["behind-new.i", OLD_FILE, LIBRARY_FILE].map(PathBuf::from);
        let Some(program) = cbmc::link(self.tc, self.dir, &files, &self.known.tag, (self.left)())? else {
            return Ok(Err(TIME_CAP.into()));
        };
        Ok(audit::objection(&program, &with_assumptions(self.known)).map_or(Ok(()), Err))
    }
}

/// How a program is run: [`cbmc::run`] or [`cbmc::run_unharmed`].
type Run = fn(&Toolchain, &Path, &Tag, &Bounds, Duration) -> Result<cbmc::CbmcResult>;

const OLD_FILE: &str = "behind-old.goto";
const LIBRARY_FILE: &str = "behind-library.i";

/// The old unit, calling stand-ins for the functions of [`LIBRARY`], and the
/// unit that holds those. Only for the ones `target` can reach: a definition
/// of any other could clash with what the new version says of that name, and
/// a pull request could keep the question from being asked that way.
pub fn assuming(old_model: &str, target: &str, tag: &Tag) -> Result<(String, String)> {
    let used = Unit::parse(old_model.to_string())?.names_used(&format!("{target}{}", tag.apply(OLD_SUFFIX)));
    let mut renames = Vec::new();
    let mut library = LIBRARY_HEAD.to_string();
    for (name, declaration, stand_in) in LIBRARY.iter().filter(|(name, ..)| used.contains(*name)) {
        renames.push((*name, format!("{ASSUMING}{name}")));
        library.push_str(&format!("\n{declaration}\n{stand_in}"));
    }
    let renames: Vec<(&str, &str)> = renames.iter().map(|(from, to)| (*from, to.as_str())).collect();
    Ok((endings::rewrite(old_model.to_string(), &renames, &[], tag)?, tag.apply(&library)))
}

/// What the audit has to know of a program linked here.
pub fn with_assumptions(known: &Known) -> Known {
    let mut known = known.clone();
    known.old_assumes = true;
    known.harness_calls.extend(LIBRARY.iter().map(|(name, ..)| name.to_string()));
    known
}
