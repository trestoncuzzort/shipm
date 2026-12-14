//! The differential harness: C text appended to the new unit that calls the
//! old copy and the new copy on the same inputs and compares what they did.
//!
//! The harness is written once and built two ways (see `harness_runtime.h`):
//! for the model checker, where its inputs are any value, and for replay,
//! where they are concrete bytes from a counterexample.

use std::fmt::Write as _;

use crate::ctypes::{global_kind, GlobalKind, Kind, Typedefs};
use crate::model::{CFunction, Unsupported};
use crate::rename::OLD_SUFFIX;

/// The runtime every harness includes, written beside it as
/// `harness_runtime.h`.
pub const RUNTIME_H: &str = include_str!("harness_runtime.h");

/// The limits a check runs within; "same" is only ever claimed within them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// Loop unwinding for the model checker.
    pub unwind: u32,
    /// Elements in the buffer each pointer parameter points to.
    pub buf_len: u32,
    /// Outside calls per stand-in per copy.
    pub max_calls: u32,
}

impl Default for Bounds {
    fn default() -> Self {
        // unwind 17, not 8: with 8, the Task 0 spike's loop never reached
        // the out-of-bounds write it existed to find.
        Bounds { unwind: 17, buf_len: 8, max_calls: 8 }
    }
}

/// A file-scope variable the function reaches, present in both units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Global {
    pub name: String,
    /// A declaration of it standing alone, from the new unit.
    pub decl: String,
    /// Whether each unit defines it; the harness defines it for a side
    /// whose unit only declares it `extern`.
    pub defined_in_old: bool,
    pub defined_in_new: bool,
}

enum Arg {
    Scalar { c_type: String },
    /// A buffer of `Bounds::buf_len` elements; `nul` ends a plain `char`
    /// buffer with a zero, since those are strings far more often than not.
    Buffer { elem: String, nul: bool, label: String },
}

/// The harness for `f`. Parameters that are integers or floats get one
/// shared input each, pointers to them a buffer per copy with the same
/// starting bytes; tracked globals start from the same value in both
/// copies. After both copies run, the return values, the buffers, the
/// tracked globals and the outside calls are compared.
pub fn generate(
    f: &CFunction,
    globals: &[Global],
    bounds: &Bounds,
    types: &Typedefs,
) -> Result<String, Unsupported> {
    let n = bounds.buf_len;
    let mut args = Vec::new();
    for (k, p) in f.params.iter().enumerate() {
        if p.type_text == "..." {
            return Err(Unsupported("variadic parameters".into()));
        }
        let label = if p.name.is_empty() { format!("p{k}") } else { p.name.clone() };
        let arg = match types.classify(&p.type_text) {
            Kind::Int { c_type } | Kind::Float { c_type } => Arg::Scalar { c_type },
            Kind::Ptr { elem } => match elem.as_str() {
                "void" => Arg::Buffer { elem: "unsigned char".into(), nul: false, label },
                "char" => Arg::Buffer { elem, nul: true, label },
                _ => Arg::Buffer { elem, nul: false, label },
            },
            Kind::Void | Kind::Unsupported(_) => {
                return Err(Unsupported(format!("parameter {label}: {}", p.type_text)));
            }
        };
        args.push(arg);
    }
    let ret = types.classify(&f.return_type);
    let out_type = match &ret {
        Kind::Int { c_type } | Kind::Float { c_type } => Some(c_type.clone()),
        Kind::Void => None,
        _ => return Err(Unsupported(format!("return type {}", f.return_type))),
    };
    let mut tracked = Vec::new();
    for g in globals {
        match global_kind(&g.decl, types) {
            GlobalKind::Tracked => tracked.push(g),
            GlobalKind::Constant => {}
            GlobalKind::Unsupported(why) => return Err(Unsupported(format!("global {}: {why}", g.name))),
        }
    }

    let mut s = String::new();
    s.push('\n');
    let _ = writeln!(
        s,
        "/* shipm: differential harness for {} (generated; the old copy is renamed with {OLD_SUFFIX}) */",
        f.name
    );
    s.push_str("#include \"harness_runtime.h\"\nint shipm_side;\nint shipm_stub_used;\n");
    let params = if f.params.is_empty() {
        "void".to_string()
    } else {
        f.params.iter().map(|p| declare(&p.type_text, &p.name)).collect::<Vec<_>>().join(", ")
    };
    let _ = writeln!(s, "{} {}{OLD_SUFFIX}({params});", f.return_type, f.name);
    for g in &tracked {
        let name = &g.name;
        if !g.defined_in_new {
            let _ = writeln!(s, "__typeof__({name}) {name};");
        }
        let storage = if g.defined_in_old { "extern " } else { "" };
        let _ = writeln!(s, "{storage}__typeof__({name}) {name}{OLD_SUFFIX};");
    }

    s.push_str("\nvoid shipm_harness(void)\n{\n");
    for (k, arg) in args.iter().enumerate() {
        match arg {
            Arg::Scalar { c_type } => {
                let _ = writeln!(s, "  SHIPM_INPUT({c_type}, shipm_in_{k});");
            }
            Arg::Buffer { elem, nul, .. } => {
                let _ = writeln!(s, "  SHIPM_INPUT_BUF({elem}, shipm_buf_{k}, {n});");
                if *nul {
                    let _ = writeln!(s, "  SHIPM_ASSUME(shipm_buf_{k}[{}] == 0);", n.saturating_sub(1));
                }
                let _ = writeln!(s, "  {elem} shipm_buf_{k}_old[{n}];");
            }
        }
    }
    for g in &tracked {
        let _ = writeln!(s, "  SHIPM_INPUT(__typeof__({0}), shipm_init_{0});", g.name);
    }
    if let Some(t) = &out_type {
        let _ = writeln!(s, "  {t} shipm_out_old;\n  {t} shipm_out_new;");
    }
    for (k, arg) in args.iter().enumerate() {
        if let Arg::Buffer { .. } = arg {
            let _ = writeln!(s, "  memcpy(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k});");
        }
    }
    for g in &tracked {
        let name = &g.name;
        let _ = writeln!(s, "  memcpy(&{name}{OLD_SUFFIX}, &shipm_init_{name}, sizeof {name});");
        let _ = writeln!(s, "  memcpy(&{name}, &shipm_init_{name}, sizeof {name});");
    }
    s.push_str("  shipm_stubs_begin();\n");
    run_side(&mut s, Copy::Old, f, &args, out_type.is_some(), &tracked);
    run_side(&mut s, Copy::New, f, &args, out_type.is_some(), &tracked);

    match ret {
        Kind::Int { .. } => s.push_str("  SHIPM_CHECK(shipm_out_old == shipm_out_new, \"shipm.return\");\n"),
        Kind::Float { .. } => {
            s.push_str("  SHIPM_CHECK(SHIPM_EQ_FP(shipm_out_old, shipm_out_new), \"shipm.return\");\n")
        }
        _ => {}
    }
    for (k, arg) in args.iter().enumerate() {
        if let Arg::Buffer { label, .. } = arg {
            let _ = writeln!(
                s,
                "  SHIPM_CHECK(memcmp(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k}) == 0, \"shipm.param.{label}\");"
            );
        }
    }
    for g in &tracked {
        let name = &g.name;
        let _ = writeln!(
            s,
            "  SHIPM_CHECK(memcmp(&{name}{OLD_SUFFIX}, &{name}, sizeof {name}) == 0, \"shipm.global.{name}\");"
        );
    }
    s.push_str("  SHIPM_CHECK(shipm_calls_equal(), \"shipm.calls\");\n}\n");
    Ok(s)
}

#[derive(Clone, Copy)]
enum Copy {
    Old,
    New,
}

/// One copy's run: the call, then every output it produced.
fn run_side(s: &mut String, copy: Copy, f: &CFunction, args: &[Arg], has_out: bool, tracked: &[&Global]) {
    let (cond, side, tag, suffix, buf_suffix) = match copy {
        Copy::Old => ("SHIPM_RUN_OLD", 0, "old", OLD_SUFFIX, "_old"),
        Copy::New => ("SHIPM_RUN_NEW", 1, "new", "", ""),
    };
    let out = format!("shipm_out_{tag}");
    let call_args: Vec<String> = args
        .iter()
        .enumerate()
        .map(|(k, arg)| match arg {
            Arg::Scalar { .. } => format!("shipm_in_{k}"),
            Arg::Buffer { .. } => format!("shipm_buf_{k}{buf_suffix}"),
        })
        .collect();
    let call = format!("{}{suffix}({})", f.name, call_args.join(", "));

    let _ = writeln!(s, "  if ({cond}) {{\n    shipm_side = {side};");
    if has_out {
        let _ = writeln!(s, "    {out} = {call};");
        let _ = writeln!(s, "    SHIPM_VALUE(\"return.{tag}\", &{out}, sizeof {out});");
    } else {
        let _ = writeln!(s, "    {call};");
    }
    for (k, arg) in args.iter().enumerate() {
        if let Arg::Buffer { label, .. } = arg {
            let buf = format!("shipm_buf_{k}{buf_suffix}");
            let _ = writeln!(s, "    SHIPM_VALUE(\"param.{label}.{tag}\", {buf}, sizeof {buf});");
        }
    }
    for g in tracked {
        let var = format!("{}{suffix}", g.name);
        let _ = writeln!(s, "    SHIPM_VALUE(\"global.{}.{tag}\", &{var}, sizeof {var});", g.name);
    }
    s.push_str("  }\n");
}

/// A parameter declaration from its type text and name (`uint8_t *buf`).
fn declare(type_text: &str, name: &str) -> String {
    if type_text.ends_with('*') {
        format!("{type_text}{name}")
    } else {
        format!("{type_text} {name}")
    }
}
