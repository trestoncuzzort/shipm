//! Changes to what the search has no inputs for.
//!
//! The search tries pointers that are never NULL, lengths that are never
//! negative, buffers of a few elements and loops of a few rounds, and it does
//! not look at every value that goes to outside code. A version without
//! `if (!p) return -1;` then does the same as one with it, on every input
//! there is. Most functions have such code and most changes leave it alone, so
//! it is no reason against a `same` that it is there. That it is there in one
//! version only is: the change is where nobody looked.
//!
//! [`unseen`] names the first such difference, and a `same` is then
//! `unknown`. It reads words, not meaning: a test written in another way, or
//! moved into a helper, counts as a difference too.

use std::collections::BTreeSet;

use crate::ctypes::{is_length_name, is_unsigned, Kind};
use crate::endings::tokens;
use crate::harness::Bounds;
use crate::parsed::ParsedUnit;
use crate::stubs::ASSERT_FAIL;

/// The two-character operators that matter here. `endings::tokens` gives
/// single characters.
const PAIRS: &[&str] = &["==", "!=", "<=", ">=", "&&", "||", "->", "<<", ">>", "++", "--"];

/// Words in front of a name that do not declare it.
const NOT_TYPES: &[&str] = &["return", "sizeof", "else", "case", "goto", "do"];

/// How the names of gcc's own library end, by the types they work on.
const MODES: &[&str] = &["qi", "hi", "si", "di", "ti", "hf", "sf", "df", "xf", "tf", "hc", "sc", "dc", "xc", "tc"];

/// Why two versions of `function` that do the same on every input tried may
/// not do so on others. `hit_bound`: the search passed a bound.
pub fn unseen(function: &str, old: &ParsedUnit, new: &ParsedUnit, bounds: &Bounds, hit_bound: bool) -> Option<String> {
    if let Some(name) = own_library(old, new) {
        return Some(format!("the file defines {name}, which the compiler calls by itself, in another way"));
    }
    let [was, is] = [old, new].map(|unit| Seen::read(function, unit, bounds));
    let in_one = |was: &[bool], is: &[bool]| (0..was.len().max(is.len())).find(|&k| was.get(k) != is.get(k));
    if let Some(k) = in_one(&was.null_tests, &is.null_tests) {
        return Some(format!(
            "only one version tests whether parameter {} is a null pointer, and no input has one",
            k + 1
        ));
    }
    let signs = was.sign_tests.iter().zip(&is.sign_tests).position(|(was, is)| was != is);
    if let Some(k) = signs {
        return Some(format!(
            "the versions test in different ways whether parameter {} is negative, and no input has a negative length",
            k + 1
        ));
    }
    if was.texts != is.texts {
        return Some(format!(
            "the versions use different texts of {} characters or more, which no input holds and which outside code is \
             given in part",
            bounds.buf_len
        ));
    }
    if was.last_texts != is.last_texts {
        return Some(
            "the versions use different texts, and what is said before the program ends is not compared".into(),
        );
    }
    if was.functions != is.functions {
        return Some(
            "the versions hand on different functions, and which one outside code gets is not compared".into(),
        );
    }
    let differs = was.limits.symmetric_difference(&is.limits).next();
    if let Some(limit) = differs.filter(|_| hit_bound || was.is_bounded || is.is_bounded) {
        return Some(format!(
            "the versions compare with different numbers, and {limit} is past the bounds of the check"
        ));
    }
    None
}

/// What one version of a function says about what no input shows.
#[derive(Debug, Default)]
struct Seen {
    /// For each parameter, whether the function tests it for NULL.
    null_tests: Vec<bool>,
    /// For each parameter, the first number on the upper side of each
    /// comparison that only a negative length tells from others. `n <= 0` and
    /// `n < 1` both have 1.
    sign_tests: Vec<BTreeSet<i128>>,
    /// Texts too long for a buffer, those of an `assert` left out.
    texts: BTreeSet<String>,
    /// Every text, where the function can end the program.
    last_texts: BTreeSet<String>,
    /// Functions used as values in the code itself.
    functions: BTreeSet<String>,
    /// The numbers past the bounds that something is compared with, as
    /// `sign_tests` has them.
    limits: BTreeSet<i128>,
    /// The function takes a pointer, so not every length is tried.
    is_bounded: bool,
}

impl Seen {
    fn read(function: &str, unit: &ParsedUnit, bounds: &Bounds) -> Seen {
        let mut seen = Seen::default();
        let own: Vec<Vec<&str>> = unit.unit.definitions(function).map(words).collect();
        let params = unit.functions.iter().find(|f| f.name == function).map(|f| f.params.as_slice());
        for p in params.unwrap_or_default() {
            let kind = unit.types.classify(&p.type_text);
            let is_pointer = matches!(kind, Kind::Ptr { .. } | Kind::Cursor { .. });
            seen.is_bounded |= is_pointer;
            seen.null_tests.push(is_pointer && own.iter().any(|words| tests_null(words, &p.name)));
            let is_length = match &kind {
                Kind::Int { c_type } => is_length_name(&p.name) && !is_unsigned(c_type),
                _ => false,
            };
            let compared = own.iter().filter(|_| is_length).flat_map(|words| comparisons(words));
            seen.sign_tests.push(compared.filter(|c| c.with == p.name && c.at <= 1).map(|c| c.at).collect());
        }
        // A length has all its values where nothing has a buffer.
        if !seen.is_bounded {
            seen.sign_tests.iter_mut().for_each(BTreeSet::clear);
        }

        let text = unit.unit.text();
        let values = unit.unit.reachable(function).globals;
        let values = values.iter().filter_map(|g| unit.unit.initial_value(g)).map(|span| &text[span]);
        let reached: Vec<Vec<&str>> = unit.unit.bodies(function).chain(values).map(words).collect();
        let used = unit.unit.names_used(function);
        let defined = unit.unit.defined_functions();
        let ends =
            used.iter().any(|name| unit.no_return.contains(name) && !defined.contains(name) && name != ASSERT_FAIL);
        let declared: BTreeSet<&str> = unit.prototypes.iter().map(|f| f.name.as_str()).collect();
        // One in the first value of a table is called through it, and compared.
        let bodies = unit.unit.bodies(function).count();
        for (at, words) in reached.iter().enumerate() {
            for text in texts(words) {
                if text.len() >= bounds.buf_len as usize {
                    seen.texts.insert(text.clone());
                }
                if ends {
                    seen.last_texts.insert(text);
                }
            }
            let limits = comparisons(words).into_iter().map(|c| c.at).filter(|at| *at > i128::from(bounds.buf_len));
            seen.limits.extend(limits);
            let is_function = |name: &str| {
                defined.contains(name) || (declared.contains(name) && !reached.iter().any(|w| declares(w, name)))
            };
            let not_called = words.iter().enumerate().filter(|_| at < bodies).filter(|(k, word)| {
                let before = k.checked_sub(1).map_or("", |k| words[k]);
                words.get(k + 1) != Some(&"(") && !matches!(before, "." | "->") && is_function(word)
            });
            seen.functions.extend(not_called.map(|(_, name)| name.to_string()));
        }
        seen
    }
}

/// A function one version defines in another way than the other, or alone,
/// under a name gcc calls without being told to: `__popcountdi2` stands for
/// `__builtin_popcountl` where the processor has no instruction for it.
fn own_library(old: &ParsedUnit, new: &ParsedUnit) -> Option<String> {
    let names: BTreeSet<String> = [old, new].iter().flat_map(|u| u.unit.defined_functions()).collect();
    let code = |unit: &ParsedUnit, name: &str| -> Vec<String> {
        unit.unit.definitions(name).flat_map(tokens).map(String::from).collect()
    };
    let is_changed = |name: &String| code(old, name) != code(new, name);
    names.into_iter().filter(|name| is_library_name(name)).find(is_changed)
}

fn is_library_name(name: &str) -> bool {
    let Some(name) = name.strip_prefix("__") else { return false };
    let name = name.strip_suffix(|c: char| c.is_ascii_digit()).unwrap_or(name);
    MODES.iter().any(|mode| name.len() > mode.len() && name.ends_with(mode))
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// The tokens of `text`, the operators of [`PAIRS`] in one piece and what an
/// `assert` says of itself left out: that names the condition and the file.
fn words(text: &str) -> Vec<&str> {
    let single = tokens(text);
    let mut words: Vec<&str> = Vec::with_capacity(single.len());
    let mut at = 0;
    while let Some(first) = single.get(at) {
        let start = first.as_ptr() as usize - text.as_ptr() as usize;
        if let Some(pair) = text.get(start..start + 2).filter(|pair| PAIRS.contains(pair)) {
            words.push(pair);
            at += 2;
            continue;
        }
        at += 1;
        if *first != ASSERT_FAIL {
            words.push(first);
        } else {
            let mut depth = 0;
            while let Some(word) = single.get(at) {
                depth += i32::from(*word == "(") - i32::from(*word == ")");
                at += 1;
                if depth <= 0 {
                    break;
                }
            }
        }
    }
    words
}

/// The texts among `words`, without their quotes; those side by side are one.
fn texts(words: &[&str]) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    let mut goes_on = false;
    for word in words {
        let text = word.strip_prefix('"').map(|text| text.strip_suffix('"').unwrap_or(text));
        match (text, texts.last_mut()) {
            (Some(text), Some(last)) if goes_on => last.push_str(text),
            (Some(text), _) => texts.push(text.to_string()),
            (None, _) => {}
        }
        goes_on = text.is_some();
    }
    texts
}

/// Whether `words` declare something of their own called `name`.
fn declares(words: &[&str], name: &str) -> bool {
    let is_word = |word: &str| word.starts_with(|c: char| c.is_alphabetic() || c == '_');
    words
        .windows(3)
        .any(|w| w[1] == name && w[2] != "(" && (w[0] == "*" || (is_word(w[0]) && !NOT_TYPES.contains(&w[0]))))
}

/// Whether `words` test the pointer `name` against NULL: `!p`, `p == NULL`,
/// `if (p)`, `p && ...`, `p ? ... : ...`.
fn tests_null(words: &[&str], name: &str) -> bool {
    let logical = |word: &str| matches!(word, "&&" | "||");
    words.iter().enumerate().filter(|(_, word)| **word == name).any(|(k, _)| {
        // `((p))` is `p`.
        let (mut from, mut to) = (k, k + 1);
        let at = |k: usize| words.get(k).copied().unwrap_or_default();
        let before = |k: usize| k.checked_sub(1).map_or("", at);
        while before(from) == "(" && at(to) == ")" && !matches!(before(from - 1), "if" | "while" | "for") {
            (from, to) = (from - 1, to + 1);
        }
        let (last, next) = (before(from), at(to));
        let is_whole = !matches!(next, "[" | "->" | "." | "(" | "++" | "--" | "+" | "-");
        match (last, next) {
            _ if !is_whole => false,
            ("*" | "&" | "+" | "-" | "." | "->", _) => false,
            ("!", _) => true,
            (_, "==" | "!=") => is_null(&words[to + 1..]),
            ("==" | "!=", _) => ends_in_null(&words[..from - 1]),
            (_, "?") => true,
            (last, next) if logical(last) || logical(next) => {
                (logical(last) || last == "(") && (logical(next) || next == ")" || next == ";")
                    || (logical(next) && matches!(last, "return" | "=" | "," | ";"))
                    || (logical(last) && matches!(next, "," | "?" | ":"))
            }
            ("(", ")") => matches!(before(from - 1), "if" | "while"),
            _ => false,
        }
    })
}

/// Whether `words` begin with a null pointer: `0`, `(void *)0`, `((void *)0)`.
fn is_null(words: &[&str]) -> bool {
    let is_part = |word: &&&str| matches!(**word, "(" | ")" | "void" | "char" | "*");
    let rest = words.iter().skip_while(|word| is_part(word));
    rest.take(1).any(|word| matches!(*word, "0" | "0L" | "0UL" | "NULL" | "nullptr" | "__null"))
}

fn ends_in_null(words: &[&str]) -> bool {
    let last = words.iter().rev().find(|word| **word != ")");
    last.is_some_and(|word| matches!(*word, "0" | "0L" | "0UL" | "NULL" | "nullptr" | "__null"))
}

/// A comparison with a number that is written out.
struct Comparison<'a> {
    /// The word on the other side, next to the operator.
    with: &'a str,
    /// The first number on the upper side: 65 for `> 64` and for `<= 64`; for
    /// `== 64` the number itself.
    at: i128,
}

fn comparisons<'a>(words: &[&'a str]) -> Vec<Comparison<'a>> {
    let mut found = Vec::new();
    for (k, op) in words.iter().enumerate() {
        let is_order = matches!(*op, "<" | ">" | "<=" | ">=");
        if !is_order && !matches!(*op, "==" | "!=" | "case") {
            continue;
        }
        let with = |word: Option<&&'a str>| word.copied().unwrap_or_default();
        if let Some(number) = first_number(&words[k + 1..]) {
            let above = matches!(*op, ">" | "<=");
            let other = with(words[..k].iter().rev().find(|word| **word != ")"));
            found.push(Comparison { with: other, at: number.saturating_add(i128::from(above)) });
        }
        // `64 < n` is `n > 64`.
        if let Some(number) = k.checked_sub(1).and_then(|k| last_number(&words[..=k])) {
            let above = matches!(*op, "<" | ">=");
            let other = with(words[k + 1..].iter().find(|word| **word != "("));
            found.push(Comparison { with: other, at: number.saturating_add(i128::from(above)) });
        }
    }
    found
}

/// The number `words` begin with, behind any parentheses, casts and signs.
fn first_number(words: &[&str]) -> Option<i128> {
    let mut negative = false;
    let mut at = 0;
    loop {
        match *words.get(at)? {
            "(" => {
                // A cast: names alone, up to the parenthesis that closes it.
                let inside =
                    words[at + 1..].iter().take_while(|w| w.starts_with(|c: char| c.is_alphabetic() || c == '_'));
                let names = inside.count();
                let is_cast = names > 0 && words.get(at + 1 + names) == Some(&")");
                at += if is_cast { names + 2 } else { 1 };
            }
            "-" => {
                negative = !negative;
                at += 1;
            }
            word => return number(word).map(|n| if negative { -n } else { n }),
        }
    }
}

/// The number `words` end with.
fn last_number(words: &[&str]) -> Option<i128> {
    let at = words.iter().rposition(|word| *word != ")")?;
    let found = number(words[at])?;
    let before = |back: usize| at.checked_sub(back).map_or("(", |k| words[k]);
    let is_sign = before(1) == "-" && matches!(before(2), "(" | "&&" | "||" | "return" | "=" | "," | "!");
    Some(if is_sign { -found } else { found })
}

/// The value of an integer constant.
fn number(word: &str) -> Option<i128> {
    if !word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let plain = word.to_ascii_lowercase();
    let plain = plain.trim_end_matches(['u', 'l']);
    let (digits, radix) = match plain.strip_prefix("0x").or(plain.strip_prefix("0b")) {
        Some(digits) => (digits, if plain.starts_with("0x") { 16 } else { 2 }),
        None if plain.len() > 1 && plain.starts_with('0') => (&plain[1..], 8),
        None => (plain, 10),
    };
    i128::from_str_radix(digits, radix).ok()
}
