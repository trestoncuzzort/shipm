//! Which code computes with floating-point numbers, and with ones the model
//! checker gives another precision than gcc does on this machine.
//!
//! A type can stand in the code without its name: `__typeof__(1.0)` is
//! `double`, and so is `__typeof__(sqrt(1))` where nothing declares `sqrt`,
//! because gcc knows it. So numbers and gcc's own functions count too.

use std::collections::BTreeSet;

use tree_sitter::{Node, Tree};

use crate::parsed::ParsedUnit;
use crate::probe::{declared, tokens, Token, TokenKind};

/// CBMC reads it with 113 bits of precision, and the processor has 64.
const LONG_DOUBLE: &str = "the precision of long double";
/// gcc computes with it in `float` and rounds at the end, or does not where
/// the processor has instructions for it. CBMC rounds every step.
const HALF: &str = "the precision of a 16-bit float";
/// goto-cc passes over the attribute `mode`, but for these spellings. It is
/// given `mode(QI)` as `mode(__QI__)`: see [`crate::facts::Enums`].
const MODE: &str = "the size of a type with the attribute mode";
const KNOWN_MODES: &[&str] = &[
    "__QI__",
    "__HI__",
    "__SI__",
    "__DI__",
    "__TI__",
    "__byte__",
    "__word__",
    "__pointer__",
    "__SF__",
    "__DF__",
    "__TF__",
];

/// Whether the model checker reads the mode `name` in an `__attribute__`.
pub(crate) fn reads_mode(name: &str) -> bool {
    KNOWN_MODES.iter().any(|known| *known == name || known.trim_matches('_') == name)
}

/// The names that bring in a type of another precision or size, and what a reason
/// calls that; `None` for the names when they cannot be told.
pub fn of_another_precision(unit: &ParsedUnit, tree: &Tree) -> Vec<(Option<BTreeSet<String>>, &'static str)> {
    let kinds = [(LONG_DOUBLE, is_long_double as fn(&[Token]) -> bool), (HALF, is_half), (MODE, has_a_mode)];
    let mut found: Vec<(Option<BTreeSet<String>>, &'static str)> = Vec::new();
    for item in items(tree) {
        let text = &unit.unit.text()[item.byte_range()];
        let all: Vec<Token> = tokens(text).collect();
        for (what, _) in kinds.iter().filter(|(_, is)| is(&all)) {
            found.push((names(unit, item, &all), *what));
        }
    }
    found
}

/// The names that bring in a number `a * b + c` can be computed with, types
/// aside; `None` where they cannot be told.
pub fn unnamed(unit: &ParsedUnit, tree: &Tree) -> Vec<Option<BTreeSet<String>>> {
    let floats = |t: &Token| match t.kind {
        TokenKind::Number => is_literal(t.text),
        TokenKind::Word => match t.text.strip_prefix("__builtin_") {
            Some(name) => !WHOLE_NUMBERS.iter().any(|w| name.starts_with(w)),
            None => is_math(t.text),
        },
        _ => false,
    };
    let mut found = Vec::new();
    // The system's headers declare their functions with the types' names.
    for item in items(tree).into_iter().filter(|item| !is_system(unit, item)) {
        let all: Vec<Token> = tokens(&unit.unit.text()[item.byte_range()]).collect();
        if all.iter().any(floats) {
            found.push(names(unit, item, &all));
        }
    }
    found
}

/// With a cursor: `root.child(k)` counts from the start each time, and broken
/// code can fall into tens of thousands of items.
fn items(tree: &Tree) -> Vec<Node<'_>> {
    let root = tree.root_node();
    root.children(&mut root.walk()).collect()
}

fn is_system(unit: &ParsedUnit, item: &Node) -> bool {
    unit.origins.is_outside(item.start_position().row as u32 + 1, item.end_position().row as u32 + 1)
}

/// What an item declares. The parser does not read each of glibc's
/// declarations; there, a function's name stands before a parenthesis.
fn names(unit: &ParsedUnit, item: Node, all: &[Token]) -> Option<BTreeSet<String>> {
    if !is_system(unit, &item) {
        return declared(item, unit.unit.text()).filter(|_| !item.has_error());
    }
    let mut names = declared(item, unit.unit.text()).unwrap_or_default();
    let mut at = 0;
    while let Some(t) = all.get(at) {
        at += 1;
        if t.kind == TokenKind::Word && all.get(at).is_some_and(|next| next.text == "(") {
            match t.text {
                // What stands in these is no name: `__nonnull__ (1)`.
                "__attribute__" | "__attribute" | "__asm__" | "__asm" | "asm" => at = closed(all, at),
                name => {
                    names.insert(name.to_string());
                }
            }
        }
    }
    Some(names)
}

/// Whether a number has a floating-point type.
fn is_literal(number: &str) -> bool {
    let hex = number.starts_with("0x") || number.starts_with("0X");
    number.contains('.') || number.contains(if hex { ['p', 'P'] } else { ['e', 'E'] })
}

fn is_long_double(all: &[Token]) -> bool {
    // `long` and `double` side by side, in any order, among other words that
    // say what is declared. What an attribute says stands between them.
    let (mut long, mut double) = (false, false);
    let mut at = 0;
    while let Some(t) = all.get(at) {
        at += 1;
        let next = all.get(at).map(|t| t.text);
        match t.text {
            "long" => long = true,
            "double" => double = true,
            "__attribute__" | "__attribute" | "_Alignas" | "alignas" if next == Some("(") => at = closed(all, at),
            "[" if next == Some("[") => at = closed(all, at - 1),
            _ if t.kind == TokenKind::Word => {}
            _ => (long, double) = (false, false),
        }
        let named = match t.kind {
            TokenKind::Number => is_literal(t.text) && t.text.contains(['l', 'L']),
            TokenKind::Word => {
                let name = t.text.strip_prefix("__builtin_").unwrap_or(t.text);
                matches!(t.text, "XF" | "__XF__") || name.strip_suffix('l').is_some_and(is_math)
            }
            _ => false,
        };
        if long && double || named {
            return true;
        }
    }
    false
}

/// The place behind the bracket that closes the one at `open`.
fn closed(all: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (k, t) in all.iter().enumerate().skip(open) {
        match t.text {
            "(" | "[" => depth += 1,
            ")" | "]" if depth <= 1 => return k + 1,
            ")" | "]" => depth -= 1,
            _ => {}
        }
    }
    all.len()
}

fn is_half(all: &[Token]) -> bool {
    const TYPES: &[&str] = &["_Float16", "__bf16", "HF", "__HF__", "BF", "__BF__"];
    all.iter().any(|t| match t.kind {
        TokenKind::Number => is_literal(t.text) && t.text.to_ascii_lowercase().contains("f16"),
        TokenKind::Word => TYPES.contains(&t.text) || t.text.starts_with("__builtin_") && t.text.ends_with("f16"),
        _ => false,
    })
}

/// Whether an attribute gives a type a mode that goto-cc does not read:
/// `mode(QI)` makes one byte of an `int`, and stays an `int` there.
fn has_a_mode(all: &[Token]) -> bool {
    let is_attribute = |k: usize| matches!(all[k].text, "__attribute__" | "__attribute") || all[k].text == "gnu";
    (0..all.len()).filter(|&k| is_attribute(k)).any(|start| {
        let end = if all[start].text == "gnu" { all.len().min(start + 8) } else { closed(all, start + 1) };
        all[start..end]
            .windows(3)
            .any(|w| matches!(w[0].text, "mode" | "__mode__") && w[1].text == "(" && !reads_mode(w[2].text))
    })
}

/// Beginnings of the builtins that give whole numbers, addresses or nothing.
const WHOLE_NUMBERS: &[&str] = &[
    "__",
    "add_overflow",
    "alloca",
    "assume_aligned",
    "bswap",
    "choose_expr",
    "clear_padding",
    "clrsb",
    "clz",
    "constant_p",
    "ctz",
    "dynamic_object_size",
    "expect",
    "ffs",
    "frame_address",
    "has_attribute",
    "is",
    "mem",
    "mul_overflow",
    "object_size",
    "offsetof",
    "parity",
    "popcount",
    "prefetch",
    "return_address",
    "sadd",
    "signbit",
    "smul",
    "ssub",
    "st",
    "sub_overflow",
    "trap",
    "types_compatible_p",
    "uadd",
    "umul",
    "unreachable",
    "usub",
    "va_",
];

/// The functions of `math.h` that give a floating-point number, and gcc's
/// additions, without the letter for the type.
const MATH: &[&str] = &[
    "acos",
    "acosh",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "cabs",
    "carg",
    "cbrt",
    "ceil",
    "cimag",
    "copysign",
    "cos",
    "cosh",
    "creal",
    "drem",
    "erf",
    "erfc",
    "exp",
    "exp10",
    "exp2",
    "expm1",
    "fabs",
    "fdim",
    "floor",
    "fma",
    "fmax",
    "fmin",
    "fmod",
    "frexp",
    "gamma",
    "huge_val",
    "hypot",
    "inf",
    "j0",
    "j1",
    "jn",
    "ldexp",
    "lgamma",
    "log",
    "log10",
    "log1p",
    "log2",
    "logb",
    "modf",
    "nan",
    "nans",
    "nearbyint",
    "nextafter",
    "nexttoward",
    "pow",
    "pow10",
    "powi",
    "remainder",
    "remquo",
    "rint",
    "round",
    "roundeven",
    "scalb",
    "scalbln",
    "scalbn",
    "significand",
    "sin",
    "sinh",
    "sqrt",
    "tan",
    "tanh",
    "tgamma",
    "trunc",
    "y0",
    "y1",
    "yn",
];

/// Whether gcc knows `name` as a function that gives a `double` or a `float`
/// (or the `l` form, whose letter the caller took off).
fn is_math(name: &str) -> bool {
    // `csqrt` gives a complex number.
    let is = |name: &str| MATH.contains(&name) || name.strip_prefix('c').is_some_and(|name| MATH.contains(&name));
    is(name) || name.strip_suffix('f').is_some_and(is)
}
