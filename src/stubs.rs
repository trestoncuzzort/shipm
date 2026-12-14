//! Stand-ins for code outside both versions.
//!
//! A function the unit calls but does not define (code in another file, a
//! library) gets a stand-in. The stand-in hands both copies the same answer
//! for their k-th call, chosen by the model checker, so a difference can
//! only come from the changed code. It also compares the calls themselves:
//! which outside functions each copy calls, in what order, and with which
//! integer and floating-point arguments.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use crate::cfuncs::prototypes;
use crate::ctypes::{declare, Kind, Typedefs};
use crate::harness::Bounds;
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
    "abort",
    "exit",
    "_Exit",
    "__errno_location",
];

/// What glibc's and musl's `assert` call when the assertion fails. The
/// check renames it in both units (see [`ASSERT_RENAME`]): CBMC would turn a
/// call to it into an assertion of its own and run on past it.
pub const ASSERT_FAIL: &str = "__assert_fail";

/// Put in front of both units of a function that reaches `assert`, so its
/// failure calls the stand-in below, in the model checker and in the replay.
pub const ASSERT_RENAME: &str = "#define __assert_fail shipm_assert_fail\n";

/// The stand-in for a failed `assert`: it ends the copy's run, as the abort
/// it stands for ends the program (see `SHIPM_ASSERT_FAILED`).
pub const ASSERT_STAND_IN: &str = "\n/* shipm: a failed assert ends the copy's run (generated). */\n\
     void shipm_assert_fail(const char *shipm_assertion, const char *shipm_file, unsigned int shipm_line,\n\
     \x20                      const char *shipm_function)\n{\n  (void)shipm_file;\n  (void)shipm_line;\n  \
     (void)shipm_function;\n  SHIPM_ASSERT_FAILED(shipm_assertion);\n}\n";

/// The undefined functions that need a stand-in: those the compared
/// functions use, minus CBMC's internals, compiler builtins, the harness's
/// own hooks, `assert`'s failure and the library functions CBMC models.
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

struct Arg {
    decl: String,
    /// The log element type, for an argument that is compared.
    compared: Option<(String, bool)>,
}

/// The stand-ins for `outside` (their prototypes are read from the unit
/// they are appended to), followed by the two hooks every harness calls:
/// `shipm_stubs_begin` fills the shared answers and `shipm_calls_equal`
/// says whether both copies made the same calls.
pub fn generate(outside: &[String], unit_text: &str, bounds: &Bounds, types: &Typedefs) -> Result<String, Unsupported> {
    let declared = prototypes(unit_text).map_err(|e| Unsupported(format!("reading prototypes: {e}")))?;
    generate_with(outside, &declared, bounds, types, &BTreeSet::new())
}

/// [`generate`], from the unit's prototypes (`declared`), where the
/// functions in `no_return` are declared never to return (`die()`,
/// `fatal()`): their stand-ins end the copy's run, as a failed assert does,
/// rather than answer.
pub fn generate_with(
    outside: &[String],
    declared: &[CFunction],
    bounds: &Bounds,
    types: &Typedefs,
    no_return: &BTreeSet<String>,
) -> Result<String, Unsupported> {
    let n = bounds.max_calls;
    let mut by_name: HashMap<&str, &CFunction> = HashMap::new();
    for p in declared {
        by_name.entry(p.name.as_str()).or_insert(p);
    }

    let mut s = String::new();
    s.push_str(
        "\n/* shipm: stand-ins for code outside both versions (generated). Both copies get\n   \
         the same answer for their k-th call to a function; their calls are compared\n   \
         in order, with their integer and floating-point arguments. */\n",
    );
    if !outside.is_empty() {
        let _ = writeln!(
            s,
            "int shipm_calls_differ;\nint shipm_order[2];\nint shipm_order_fn[{}];",
            n as usize * outside.len()
        );
    }
    let mut answers = Vec::new();
    for (id, name) in outside.iter().enumerate() {
        let proto = by_name
            .get(name.as_str())
            .ok_or_else(|| Unsupported(format!("outside function {name} has no prototype")))?;
        if no_return.contains(name) {
            let params: Vec<String> = proto
                .params
                .iter()
                .enumerate()
                .map(|(j, p)| {
                    if p.type_text == "..." {
                        "...".to_string()
                    } else {
                        declare(&p.type_text, &format!("shipm_a{j}"))
                    }
                })
                .collect();
            let params = if params.is_empty() { "void".to_string() } else { params.join(", ") };
            let _ = writeln!(s, "{} {name}({params})\n{{\n  SHIPM_NO_RETURN(\"{name}\");\n}}", proto.return_type);
            continue;
        }
        let ret = match types.classify(&proto.return_type) {
            Kind::Int { c_type } => Some(c_type),
            Kind::Float { c_type } => Some(c_type),
            Kind::Void => None,
            _ => return Err(Unsupported(format!("outside function {name} returns {}", proto.return_type))),
        };
        let args: Vec<Arg> = proto
            .params
            .iter()
            .enumerate()
            .map(|(j, p)| {
                if p.type_text == "..." {
                    return Arg { decl: "...".into(), compared: None };
                }
                let compared = match types.classify(&p.type_text) {
                    Kind::Int { c_type } => Some((c_type, false)),
                    Kind::Float { c_type } => Some((c_type, true)),
                    _ => None,
                };
                Arg { decl: declare(&p.type_text, &format!("shipm_a{j}")), compared }
            })
            .collect();

        let calls = format!("shipm_calls_{name}");
        let _ = writeln!(s, "int {calls}[2];");
        if let Some(t) = &ret {
            let _ = writeln!(s, "{t} shipm_ret_{name}[{n}];");
            answers.push((t.clone(), name.clone()));
        }
        for (j, arg) in args.iter().enumerate() {
            if let Some((t, _)) = &arg.compared {
                let _ = writeln!(s, "{t} shipm_args_{name}_{j}[{n}];");
            }
        }
        let params = if args.is_empty() {
            "void".to_string()
        } else {
            args.iter().map(|a| a.decl.as_str()).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(s, "{} {name}({params})\n{{", proto.return_type);
        let _ = writeln!(s, "  SHIPM_BOUND({calls}[shipm_side] < {n}, \"shipm.bound.calls\");");
        s.push_str("  SHIPM_STUB_USED();\n  if (shipm_side == 0) {\n");
        let _ = writeln!(s, "    shipm_order_fn[shipm_order[0]] = {id};");
        let mut same_args = Vec::new();
        for (j, arg) in args.iter().enumerate() {
            if let Some((_, is_float)) = &arg.compared {
                let log = format!("shipm_args_{name}_{j}");
                let _ = writeln!(s, "    {log}[{calls}[0]] = shipm_a{j};");
                same_args.push(if *is_float {
                    format!("SHIPM_EQ_FP({log}[{calls}[1]], shipm_a{j})")
                } else {
                    format!("{log}[{calls}[1]] == shipm_a{j}")
                });
            }
        }
        let _ = writeln!(
            s,
            "  }} else if (shipm_order[1] >= shipm_order[0] || shipm_order_fn[shipm_order[1]] != {id}) {{\n    shipm_calls_differ = 1;"
        );
        if !same_args.is_empty() {
            let _ = writeln!(s, "  }} else if (!({})) {{\n    shipm_calls_differ = 1;", same_args.join(" && "));
        }
        s.push_str("  }\n  shipm_order[shipm_side]++;\n");
        if ret.is_some() {
            let _ = writeln!(s, "  return shipm_ret_{name}[{calls}[shipm_side]++];\n}}");
        } else {
            let _ = writeln!(s, "  {calls}[shipm_side]++;\n}}");
        }
    }

    s.push_str("\nvoid shipm_stubs_begin(void)\n{\n");
    for (t, name) in &answers {
        let _ = writeln!(s, "  SHIPM_INPUT_BUF({t}, shipm_rets_{name}, {n});");
        let _ = writeln!(s, "  memcpy(shipm_ret_{name}, shipm_rets_{name}, sizeof shipm_ret_{name});");
    }
    s.push_str("}\n\nint shipm_calls_equal(void)\n{\n");
    if outside.is_empty() {
        s.push_str("  return 1;\n}\n");
    } else {
        s.push_str("  return !shipm_calls_differ && shipm_order[0] == shipm_order[1];\n}\n");
    }
    Ok(s)
}
