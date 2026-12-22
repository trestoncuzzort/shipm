//! C library functions whose results the standard leaves open.
//!
//! `isalpha` gives "nonzero", and `strcmp` "greater than zero": which number,
//! no program may count on. CBMC's own models settle on one (1, and the
//! difference or -1, 0 and 1), glibc on another (1024, and the difference of
//! two bytes), so code that uses the number itself would be checked as
//! another program. The model gets the definitions here instead, which give
//! any number the standard allows.
//!
//! The number is the same whenever the arguments say the same, in both
//! versions: a version that only moves the call, or keeps what it gave, is
//! still the same. That costs the model checker time at every call, so code
//! that only asks whether the number is 0, or on which side of it, is given
//! one number: it cannot tell.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::Result;
use tree_sitter::Node;

use crate::cfuncs::{next_node, parse};
use crate::rename::Unit;

/// The character tests, each with what it asks in the "C" locale, which every
/// program starts in.
const CLASSES: &[(&str, &str)] = &[
    ("isalnum", "(c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')"),
    ("isalpha", "(c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')"),
    ("isblank", "c == ' ' || c == '\\t'"),
    ("iscntrl", "(c >= 0 && c <= 31) || c == 127"),
    ("isdigit", "c >= '0' && c <= '9'"),
    ("isgraph", "c >= '!' && c <= '~'"),
    ("islower", "c >= 'a' && c <= 'z'"),
    ("isprint", "c >= ' ' && c <= '~'"),
    ("ispunct", "(c >= '!' && c <= '/') || (c >= ':' && c <= '@') || (c >= '[' && c <= '`') || (c >= '{' && c <= '~')"),
    ("isspace", "c == ' ' || (c >= '\\t' && c <= '\\r')"),
    ("isupper", "c >= 'A' && c <= 'Z'"),
    ("isxdigit", "(c >= '0' && c <= '9') || (c >= 'A' && c <= 'F') || (c >= 'a' && c <= 'f')"),
];

/// The two that turn a character into another: the letters they change, and
/// by how much.
const CASES: &[(&str, &str, i32)] =
    &[("tolower", "c >= 'A' && c <= 'Z'", 32), ("toupper", "c >= 'a' && c <= 'z'", -32)];

/// The comparisons of text: whether one stops after a number of characters,
/// and whether it takes both cases for one.
const COMPARISONS: &[(&str, bool, bool)] =
    &[("strcmp", false, false), ("strncmp", true, false), ("strcasecmp", false, true), ("strncasecmp", true, true)];

const MEMCMP: &str = "memcmp";

/// What the code does with the functions above.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uses {
    /// Those whose number the code could see: all but those it only calls to
    /// ask whether they give 0, or, of a comparison, on which side of 0.
    pub numbers: BTreeSet<String>,
    /// Those of a character that may get one below 0 or above 255.
    pub any_character: BTreeSet<String>,
}

impl Uses {
    /// What the code that `function` reaches in `unit` does.
    pub fn of(unit: &Unit, function: &str) -> Result<Uses> {
        let src = unit.text();
        let starts = unit.bodies(function).map(|b| b.as_ptr() as usize - src.as_ptr() as usize);
        let reached: BTreeSet<usize> = starts.collect();
        let tree = parse(src)?;
        let mut cursor = tree.walk();
        let mut uses = Uses::default();
        let mut skip = false;
        while next_node(&mut cursor, skip) {
            let node = cursor.node();
            // A function of the file that is never run. What is not a
            // function, like a table, is looked at whole.
            skip = node.kind() == "function_definition" && !reached.iter().any(|at| node.byte_range().contains(at));
            // `(isalpha)(c)` also reads as a cast.
            if skip || !matches!(node.kind(), "identifier" | "type_identifier") {
                continue;
            }
            let name = &src[node.byte_range()];
            let is_class = CLASSES.iter().any(|(n, _)| *n == name);
            let is_case = CASES.iter().any(|(n, ..)| *n == name);
            let compares = name == MEMCMP || COMPARISONS.iter().any(|(n, ..)| *n == name);
            let parent = node.parent().filter(|p| p.kind() != "function_declarator");
            let (true, Some(parent)) = (is_class || is_case || compares, parent) else { continue };
            let is_call = parent.kind() == "call_expression";
            if !is_case && !(is_call && is_only_asked(parent, src, compares)) {
                uses.numbers.insert(name.to_string());
            }
            if !compares && !(is_call && gets_unsigned_char(parent, src)) {
                uses.any_character.insert(name.to_string());
            }
        }
        Ok(uses)
    }

    /// What either of two versions does.
    pub fn and(mut self, other: Uses) -> Uses {
        self.numbers.extend(other.numbers);
        self.any_character.extend(other.any_character);
        self
    }
}

/// The library functions the model defines itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Open {
    pub names: BTreeSet<String>,
    /// Those of them that may give any number: the code can tell which.
    pub numbers: BTreeSet<String>,
}

/// The functions of `undefined` that the model gets a definition for. It has
/// none where CBMC's own says all that the code asks: the sign of a
/// comparison, as the harness asks of `memcmp`, or whether an `unsigned char`
/// is a letter. A model that is no larger than it has to be finds more.
pub fn open(undefined: &BTreeSet<String>, uses: Uses) -> Open {
    let names = uses.numbers.union(&uses.any_character).filter(|n| undefined.contains(*n)).cloned().collect();
    Open { names, numbers: uses.numbers }
}

/// Whether the one argument of `call` is written `(unsigned char)x`.
fn gets_unsigned_char(call: Node, src: &str) -> bool {
    let Some(arguments) = call.child_by_field_name("arguments") else { return false };
    let argument = arguments.named_child(0).filter(|a| a.kind() == "cast_expression" && !a.has_error());
    let to = argument.and_then(|a| a.child_by_field_name("type")).map(|t| &src[t.byte_range()]);
    arguments.named_child_count() == 1 && to.is_some_and(|t| t.split_whitespace().eq(["unsigned", "char"]))
}

/// Whether the code around the call `node` asks only whether it gives 0, or
/// with `side` also on which side of 0 it is.
fn is_only_asked(mut node: Node, src: &str, side: bool) -> bool {
    while let Some(parent) = node.parent() {
        let is = |field: &str| parent.child_by_field_name(field).is_some_and(|n| n.id() == node.id());
        let operator = || parent.child_by_field_name("operator").map_or("", |n| &src[n.byte_range()]);
        return match parent.kind() {
            "parenthesized_expression" => {
                node = parent;
                continue;
            }
            "if_statement" | "while_statement" | "do_statement" | "for_statement" => is("condition"),
            // `a ?: b` gives the number itself.
            "conditional_expression" => is("condition") && parent.child_by_field_name("consequence").is_some(),
            "unary_expression" => operator() == "!",
            "binary_expression" => match operator() {
                "&&" | "||" => true,
                "==" | "!=" => is_beside_zero(parent, src),
                "<" | ">" | "<=" | ">=" => side && is_beside_zero(parent, src),
                _ => false,
            },
            _ => false,
        };
    }
    false
}

fn is_beside_zero(comparison: Node, src: &str) -> bool {
    ["left", "right"]
        .iter()
        .any(|side| comparison.child_by_field_name(side).is_some_and(|n| &src[n.byte_range()] == "0"))
}

/// The definitions of `names`, for the end of the model's text. They use no
/// macro and no header. `ends`: the harness runs the versions in either order
/// and has `shipm_second` (see [`Plan::model`](crate::harness::Plan::model)).
pub fn definitions(open: &Open, ends: bool) -> String {
    let Open { names, numbers } = open;
    let mut s = String::new();
    if names.is_empty() {
        return s;
    }
    s.push_str(
        "\n/* shipm: C library functions whose results the C standard leaves open (generated): any\n   \
         number it allows, and the same one for the same arguments. */\n",
    );
    if CLASSES.iter().any(|(n, _)| names.contains(*n)) || CASES.iter().any(|(n, ..)| names.contains(*n)) {
        s.push_str("int __CPROVER_uninterpreted_shipm_character(int which, int c);\n");
    }
    if CLASSES.iter().any(|(n, _)| names.contains(*n)) {
        let compared = if ends { "shipm_side == 1 && shipm_second" } else { "shipm_side == 1" };
        let _ = write!(
            s,
            "/* glibc looks a character up in a table of -128 to 255 and does not ask whether it is\n   \
             in there. The new version may go no further out than the old one did. */\n\
             int shipm_lowest = -128;\nint shipm_highest = 255;\n\
             void shipm_look_up(int c)\n{{\n  if (shipm_side == 0) {{\n    if (c < shipm_lowest)\n      \
             shipm_lowest = c;\n    if (c > shipm_highest)\n      shipm_highest = c;\n  }} else if ({compared}) {{\n    \
             __CPROVER_assert(c >= shipm_lowest && c <= shipm_highest, \"character table bounds\");\n  }}\n}}\n",
        );
    }
    for (which, (name, class)) in CLASSES.iter().enumerate().filter(|(_, (n, _))| names.contains(*n)) {
        let number = if numbers.contains(*name) { "any ? any : 1" } else { "1" };
        let _ = write!(
            s,
            "int {name}(int c)\n{{\n  int any = __CPROVER_uninterpreted_shipm_character({which}, c);\n  \
             shipm_look_up(c);\n  if (c < -128 || c > 255)\n    return any;\n  \
             return !({class}) ? 0 : {number};\n}}\n",
        );
    }
    for (k, (name, letters, by)) in CASES.iter().enumerate().filter(|(_, (n, ..))| names.contains(*n)) {
        let which = CLASSES.len() + k;
        let _ = write!(
            s,
            "/* A negative char: as it is, or as glibc has it, the character it stands for. */\n\
             int {name}(int c)\n{{\n  if (c >= -128 && c < -1 && __CPROVER_uninterpreted_shipm_character({which}, c))\n    \
             return c + 256;\n  return {letters} ? c + ({by}) : c;\n}}\n",
        );
    }
    let texts = COMPARISONS.iter().any(|(n, ..)| names.contains(*n));
    if texts || names.contains(MEMCMP) {
        s.push_str(
            "typedef unsigned __int128 shipm_bytes;\n\
             int __CPROVER_uninterpreted_shipm_order(int which, unsigned long n, shipm_bytes a, shipm_bytes b, int more);\n\
             /* Any number below 0, or any above it. */\n\
             int shipm_below_or_above(int below, int any)\n{\n  any &= 2147483647;\n  \
             return below ? -1 - any : any ? any : 1;\n}\n",
        );
    }
    for (which, (name, counts, folds)) in COMPARISONS.iter().enumerate().filter(|(_, (n, ..))| names.contains(*n)) {
        let (parameter, while_more) = if *counts { (", unsigned long n", "k < n") } else { ("", "1") };
        let fold = match folds {
            true => "    if (x >= 'A' && x <= 'Z')\n      x += 32;\n    if (y >= 'A' && y <= 'Z')\n      y += 32;\n",
            false => "",
        };
        let _ = write!(
            s,
            "int {name}(const char *a, const char *b{parameter})\n{{\n  \
             for (unsigned long k = 0; {while_more}; k++) {{\n    \
             unsigned char x = a[k], y = b[k];\n{fold}    if (x != y)\n      \
             return shipm_below_or_above(x < y, __CPROVER_uninterpreted_shipm_order({which}, k, x, y, 0));\n    \
             if (x == 0)\n      break;\n  }}\n  return 0;\n}}\n",
        );
    }
    if names.contains(MEMCMP) {
        s.push_str(&memcmp());
    }
    s
}

/// How many bytes of each side the number `memcmp` gives depends on. Past
/// them it is any number at every call.
const MEMCMP_BYTES: usize = 16;

/// glibc compares several bytes at a time, and on some machines the number
/// also depends on the ones behind the first that differs. The loop is as
/// CBMC's own is: its bound is set by name (see [`crate::cbmc::flags`]).
fn memcmp() -> String {
    let mut s = String::from(
        "int memcmp(const void *a, const void *b, unsigned long n)\n{\n  \
         const unsigned char *x = a, *y = b;\n  unsigned long left = n;\n  int order = 0, more;\n  \
         __CPROVER_precondition(__CPROVER_r_ok(a, n), \"memcmp region 1 readable\");\n  \
         __CPROVER_precondition(__CPROVER_r_ok(b, n), \"memcmp region 2 readable\");\n  \
         for (; left != 0 && order == 0; left--)\n    order = *x++ - *y++;\n  \
         if (order == 0)\n    return 0;\n  x = a;\n  y = b;\n  shipm_bytes p = 0, q = 0;\n",
    );
    for k in 0..MEMCMP_BYTES {
        let _ = writeln!(
            s,
            "  if ({k} < n) {{\n    p |= (shipm_bytes)x[{k}] << {0};\n    q |= (shipm_bytes)y[{k}] << {0};\n  }}",
            8 * k
        );
    }
    let _ = write!(
        s,
        "  return shipm_below_or_above(order < 0, __CPROVER_uninterpreted_shipm_order({}, n, p, q, n > {MEMCMP_BYTES} ? \
         more : 0));\n}}\n",
        COMPARISONS.len()
    );
    s
}
