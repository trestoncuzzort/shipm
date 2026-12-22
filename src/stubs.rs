//! Stand-ins for code outside both versions.
//!
//! A function the unit calls but does not define (code in another file, a
//! library) gets a stand-in. The stand-in hands both copies the same answer
//! for their k-th call, chosen by the model checker, so a difference can
//! only come from the changed code. It also compares the calls themselves:
//! which outside functions each copy calls, in what order, and with which
//! integer and floating-point arguments.
//!
//! As with the harness, there are two texts: for the model checker, where
//! one set of stand-ins serves both copies and compares their calls, and for
//! a replay program, where the stand-ins report the one version's calls and
//! [`differences`](crate::replay::differences) compares them.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use crate::ctypes::{declare, Kind, Typedefs};
use crate::endings::{self, Ending};
use crate::harness::{equal_floats, Bounds};
use crate::model::{CFunction, Unsupported};

/// C library functions left to CBMC's own models. They read or write
/// memory through their arguments, or allocate it, so a stand-in that only
/// returns a number would get them wrong; CBMC models them exactly.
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
    "__errno_location",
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

/// One function outside both versions.
#[derive(Debug, Clone)]
struct StandIn {
    name: String,
    return_type: String,
    /// Its parameters as its definition lists them, named `shipm_a<j>`.
    params: String,
    /// The type of its answers; `None` when it returns nothing.
    answer: Option<String>,
    /// The arguments that are compared: position, type, whether it is a float.
    compared: Vec<(usize, String, bool)>,
    /// Whether the old and the new version declare it never to return
    /// (`die()`, `fatal()`): a call from one that does ends its run, as a
    /// failed assert does, rather than answer.
    no_return: [bool; 2],
}

impl StandIn {
    fn never_returns(&self) -> bool {
        self.no_return == [true, true]
    }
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
        Ok(StandIns { functions, max_calls: bounds.max_calls, asserts: false, ended: None, endings: Vec::new() })
    }

    /// No stand-ins, for a program that calls the real C library.
    pub fn none() -> StandIns {
        StandIns { functions: Vec::new(), max_calls: 0, asserts: false, ended: None, endings: Vec::new() }
    }

    /// The same, and with the stand-in for a failed `assert` when `asserts`.
    pub fn with_assert(self, asserts: bool) -> StandIns {
        StandIns { asserts, ..self }
    }

    /// The same, and where a stand-in ends the new version's run, on an input
    /// the old version has not returned from, the model calls `ended`.
    pub fn asking(self, ended: &str) -> StandIns {
        StandIns { ended: Some(ended.to_string()), ..self }
    }

    /// The same, and with the stand-ins for `endings`, which the unit calls
    /// by their stand-ins' names.
    pub fn with_endings(self, endings: Vec<&'static Ending>) -> StandIns {
        StandIns { endings, ..self }
    }

    fn answering(&self) -> impl Iterator<Item = &StandIn> {
        self.functions.iter().filter(|f| !f.never_returns())
    }

    /// The text for the model checker: each stand-in, then the two functions
    /// the harness calls. `shipm_stubs_begin` fills the shared answers with
    /// any value, and `shipm_calls_equal` says whether both copies made the
    /// same calls.
    pub fn model(&self) -> String {
        let n = self.max_calls;
        let end = match &self.ended {
            Some(ended) => format!("  if (!shipm_second && shipm_side == 1)\n    {ended}();\n{MODEL_END}"),
            None => MODEL_END.to_string(),
        };
        let mut s = String::from(
            "\n/* shipm: stand-ins for code outside both versions (generated). Both copies get\n   \
             the same answer for their k-th call to a function; their calls are compared\n   \
             in order, with their integer and floating-point arguments. */\n",
        );
        if !self.functions.is_empty() {
            let _ = writeln!(
                s,
                "int shipm_calls_differ;\nint shipm_order[2];\nint shipm_order_fn[{}];",
                n as usize * self.functions.len()
            );
        }
        for (id, f) in self.functions.iter().enumerate() {
            let name = &f.name;
            if f.never_returns() {
                let _ = writeln!(s, "{} {name}({})\n{{\n{end}}}", f.return_type, f.params);
                continue;
            }
            let calls = format!("shipm_calls_{name}");
            let _ = writeln!(s, "int {calls}[2];");
            if let Some(t) = &f.answer {
                let _ = writeln!(s, "{t} shipm_ret_{name}[{n}];");
            }
            for (j, t, _) in &f.compared {
                let _ = writeln!(s, "{t} shipm_args_{name}_{j}[{n}];");
            }
            let _ = writeln!(s, "{} {name}({})\n{{", f.return_type, f.params);
            // One version declares that it never returns, the other uses
            // what it answers.
            if let Some(side) = f.no_return.iter().position(|ends| *ends) {
                let _ = writeln!(s, "  if (shipm_side == {side}) {{\n{MODEL_END}  }}");
            }
            // A bound of the check: reaching it is a property of its own, and
            // paths past it are not explored.
            let _ = writeln!(s, "  __CPROVER_assert({calls}[shipm_side] < {n}, \"shipm.bound.calls\");");
            let _ = writeln!(s, "  __CPROVER_assume({calls}[shipm_side] < {n});");
            let _ = writeln!(s, "  if (shipm_side == 0) {{\n    shipm_order_fn[shipm_order[0]] = {id};");
            let mut same_args = Vec::new();
            for (j, _, float) in &f.compared {
                let log = format!("shipm_args_{name}_{j}");
                let _ = writeln!(s, "    {log}[{calls}[0]] = shipm_a{j};");
                let (was, is) = (format!("{log}[{calls}[1]]"), format!("shipm_a{j}"));
                same_args.push(if *float {
                    format!("({})", equal_floats(&was, &is))
                } else {
                    format!("{was} == {is}")
                });
            }
            let _ = writeln!(
                s,
                "  }} else if (shipm_order[1] >= shipm_order[0] || shipm_order_fn[shipm_order[1]] != {id}) {{\n    shipm_calls_differ = 1;"
            );
            if !same_args.is_empty() {
                let _ = writeln!(s, "  }} else if (!({})) {{\n    shipm_calls_differ = 1;", same_args.join(" && "));
            }
            s.push_str("  }\n  shipm_order[shipm_side]++;\n");
            if f.answer.is_some() {
                let _ = writeln!(s, "  return shipm_ret_{name}[{calls}[shipm_side]++];\n}}");
            } else {
                let _ = writeln!(s, "  {calls}[shipm_side]++;\n}}");
            }
        }
        if self.asserts {
            let _ = writeln!(s, "{ASSERT_SIGNATURE}\n{{\n{end}}}");
        }
        for e in &self.endings {
            let _ = writeln!(s, "{}\n{{\n{MODEL_END}}}", endings::signature(e));
        }

        s.push_str("\nvoid shipm_stubs_begin(void)\n{\n");
        for f in self.answering() {
            if let Some(t) = &f.answer {
                let name = &f.name;
                let _ = writeln!(s, "  {t} shipm_rets_{name}[{n}];");
                let _ = writeln!(s, "  memcpy(shipm_ret_{name}, shipm_rets_{name}, sizeof shipm_ret_{name});");
            }
        }
        s.push_str("}\n\nint shipm_calls_equal(void)\n{\n");
        if self.functions.is_empty() {
            s.push_str("  return 1;\n}\n");
        } else {
            s.push_str("  return !shipm_calls_differ && shipm_order[0] == shipm_order[1];\n}\n");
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
                let _ = writeln!(
                    s,
                    "{} {name}({})\n{{\n  shipm_report_no_return(\"{name}\");\n}}",
                    f.return_type, f.params
                );
                continue;
            }
            let calls = format!("shipm_calls_{name}");
            let _ = writeln!(s, "int {calls};");
            if let Some(t) = &f.answer {
                let _ = writeln!(s, "{t} shipm_ret_{name}[{n}];");
            }
            let _ = writeln!(s, "{} {name}({})\n{{", f.return_type, f.params);
            let _ = writeln!(s, "  if ({calls} >= {n})\n    shipm_report_bound(\"shipm.bound.calls\");");
            let _ = writeln!(s, "  shipm_report_call(\"{name}\");");
            for (j, _, float) in &f.compared {
                let report = if *float { "shipm_report_float_arg" } else { "shipm_report_arg" };
                let _ = writeln!(s, "  {report}((const void *)&shipm_a{j}, sizeof shipm_a{j});");
            }
            s.push_str("  shipm_report_call_end();\n");
            if f.answer.is_some() {
                let _ = writeln!(s, "  return shipm_ret_{name}[{calls}++];\n}}");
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
            let _ = writeln!(s, "{}\n{{\n  {report};\n}}", endings::signature(e));
        }

        s.push_str("\nvoid shipm_stubs_begin(void)\n{\n");
        for f in self.answering().filter(|f| f.answer.is_some()) {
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
    let params: Vec<String> = proto
        .params
        .iter()
        .enumerate()
        .map(
            |(j, p)| {
                if p.type_text == "..." {
                    "...".to_string()
                } else {
                    declare(&p.type_text, &format!("shipm_a{j}"))
                }
            },
        )
        .collect();
    let answer = match types.classify(&proto.return_type) {
        _ if no_return == [true, true] => None,
        Kind::Int { c_type } | Kind::Float { c_type } => Some(c_type),
        Kind::Void => None,
        _ => return Err(Unsupported(format!("outside function {} returns {}", proto.name, proto.return_type))),
    };
    let compared = proto
        .params
        .iter()
        .enumerate()
        .filter_map(|(j, p)| match types.classify(&p.type_text) {
            Kind::Int { c_type } => Some((j, c_type, false)),
            Kind::Float { c_type } => Some((j, c_type, true)),
            _ => None,
        })
        .collect();
    Ok(StandIn {
        name: proto.name.clone(),
        return_type: proto.return_type.clone(),
        params: if params.is_empty() { "void".to_string() } else { params.join(", ") },
        answer,
        compared,
        no_return,
    })
}
