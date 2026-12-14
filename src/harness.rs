//! The differential harness: C text appended to the new unit that calls the
//! old copy and the new copy on the same inputs and compares what they did.
//!
//! The harness is written once and built two ways (see `harness_runtime.h`):
//! for the model checker, where its inputs are any value, and for replay,
//! where they are concrete bytes from a counterexample.

use std::fmt::Write as _;

use crate::ctypes::{declare, global_kind, is_length_name, is_unsigned, unqualified, GlobalKind, Kind, Typedefs};
use crate::model::{CFunction, Unsupported};
use crate::rename::OLD_SUFFIX;

/// The runtime every harness includes, written beside it as
/// `harness_runtime.h`.
pub const RUNTIME_H: &str = include_str!("harness_runtime.h");

/// The limits a check runs within; "same" is only ever claimed within them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    /// One input passed by value to both copies: an integer or a float.
    /// Nothing to compare after the call.
    Scalar { c_type: String },
    /// A structure or union passed by value, read as bytes (CBMC then
    /// names a counterexample's bytes, not its members) and copied in.
    Record { c_type: String },
    /// A buffer of `Bounds::buf_len` elements; `nul` ends a plain `char`
    /// buffer with a zero, since those are strings far more often than not.
    Buffer { elem: String, nul: bool, label: String },
    /// A cursor (`const char **p`) pointing to a local pointer that starts
    /// at its own buffer. `decl_type` declares that local pointer. Compared
    /// by the buffer's contents and by where the cursor ends.
    Cursor { elem: String, nul: bool, label: String, decl_type: String },
    /// A pointer right after a cursor, of the same element type: the end of
    /// the cursor's buffer, at offset input `shipm_end_<k>` from its start.
    End { cursor: usize },
}

/// The element type a buffer of `elem` is made of: bytes for `void`.
fn buffer_elem(elem: &str) -> String {
    if elem == "void" {
        "unsigned char".to_string()
    } else {
        elem.to_string()
    }
}

/// The type a cursor parameter of type `type_text` points to, as a
/// declaration of `name`: `const char **` gives `const char *name`.
fn cursor_local(type_text: &str, name: &str) -> String {
    let t = type_text.trim_end();
    match t.strip_suffix('*') {
        Some(pointee) => declare(pointee.trim_end(), name),
        None => format!("__typeof__(*(({t})0)) {name}"),
    }
}

/// Why the old copy cannot be called the way the new one is, or `None`. The
/// harness calls both with the new version's parameter list, so both must
/// take and return the same types; names, spacing and qualifiers aside.
pub fn signature_change(old: &CFunction, new: &CFunction) -> Option<String> {
    let types = |f: &CFunction| {
        let mut types = vec![unqualified(&f.return_type)];
        types.extend(f.params.iter().map(|p| unqualified(&p.type_text)));
        types
    };
    (types(old) != types(new)).then(|| {
        format!(
            "signature changed: {} {}({}) became {} {}({})",
            old.return_type,
            old.name,
            param_list(old),
            new.return_type,
            new.name,
            param_list(new)
        )
    })
}

/// The parameters as a declaration lists them: `int v, int k`, or `void`.
fn param_list(f: &CFunction) -> String {
    if f.params.is_empty() {
        return "void".to_string();
    }
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| if p.type_text == "..." { "...".to_string() } else { declare(&p.type_text, &p.name) })
        .collect();
    params.join(", ")
}

/// The harness for `f`. Parameters that are integers or floats get one
/// shared input each, pointers to them a buffer per copy with the same
/// starting bytes; tracked globals start from the same value in both
/// copies. After both copies run, the return values, the buffers, the
/// tracked globals and the outside calls are compared.
pub fn generate(f: &CFunction, globals: &[Global], bounds: &Bounds, types: &Typedefs) -> Result<String, Unsupported> {
    generate_with(f, globals, bounds, types, false)
}

/// [`generate`], for a function that reaches `assert` when `asserts` is
/// set. A failed assert ends a copy's run (`shipm_assert_fail`), so the
/// harness runs the copies in either order, chosen by the input
/// `shipm_new_first`: an assert only the copy that runs second fails, on an
/// input the first returned from, is a finding (a new crash with the old copy
/// first, a fix with the new one first). Inputs on which both fail an assert
/// end both runs alike.
pub fn generate_with(
    f: &CFunction,
    globals: &[Global],
    bounds: &Bounds,
    types: &Typedefs,
    asserts: bool,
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
            Kind::Record { c_type } => Arg::Record { c_type },
            Kind::Ptr { elem } => {
                let elem = buffer_elem(&elem);
                match args.last_mut() {
                    // The end of the cursor's buffer: the cursor needs no
                    // final zero then.
                    Some(Arg::Cursor { elem: cursor_elem, nul, .. }) if *cursor_elem == elem => {
                        *nul = false;
                        Arg::End { cursor: k - 1 }
                    }
                    _ => Arg::Buffer { nul: elem == "char", elem, label },
                }
            }
            Kind::Cursor { elem } => {
                let elem = buffer_elem(&elem);
                Arg::Cursor { nul: elem == "char", elem, label, decl_type: p.type_text.clone() }
            }
            Kind::Void | Kind::Unsupported(_) => {
                return Err(Unsupported(format!("parameter {label}: {}", p.type_text)));
            }
        };
        args.push(arg);
    }
    // An integer named like a length (n, len, size...) stays within the
    // buffers, so the function never reads past them because of it.
    let has_buffer = args.iter().any(|a| matches!(a, Arg::Buffer { .. } | Arg::Cursor { .. }));
    let lengths: Vec<(usize, bool)> = f
        .params
        .iter()
        .enumerate()
        .filter(|_| has_buffer)
        .filter_map(|(k, p)| match types.classify(&p.type_text) {
            Kind::Int { c_type } if is_length_name(&p.name) => Some((k, is_unsigned(&c_type))),
            _ => None,
        })
        .collect();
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
    if asserts {
        s.push_str("int shipm_second;\n");
    }
    let _ = writeln!(s, "{} {}{OLD_SUFFIX}({});", f.return_type, f.name, param_list(f));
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
                if let Some((_, unsigned)) = lengths.iter().find(|(j, _)| *j == k) {
                    if *unsigned {
                        let _ = writeln!(s, "  SHIPM_ASSUME(shipm_in_{k} <= {n});");
                    } else {
                        let _ = writeln!(s, "  SHIPM_ASSUME(shipm_in_{k} >= 0 && shipm_in_{k} <= {n});");
                    }
                }
            }
            Arg::Buffer { elem, nul, .. } | Arg::Cursor { elem, nul, .. } => {
                let _ = writeln!(s, "  SHIPM_INPUT_BUF({elem}, shipm_buf_{k}, {n});");
                if *nul {
                    let _ = writeln!(s, "  SHIPM_ASSUME(shipm_buf_{k}[{}] == 0);", n.saturating_sub(1));
                }
                let _ = writeln!(s, "  {elem} shipm_buf_{k}_old[{n}];");
                if let Arg::Cursor { decl_type, .. } = arg {
                    let _ = writeln!(
                        s,
                        "  {} = shipm_buf_{k}_old;",
                        cursor_local(decl_type, &format!("shipm_cur_{k}_old"))
                    );
                    let _ = writeln!(s, "  {} = shipm_buf_{k};", cursor_local(decl_type, &format!("shipm_cur_{k}")));
                }
            }
            Arg::End { .. } => {
                let _ = writeln!(s, "  SHIPM_INPUT(unsigned int, shipm_end_{k});");
                let _ = writeln!(s, "  SHIPM_ASSUME(shipm_end_{k} <= {n});");
            }
            Arg::Record { c_type } => {
                let _ = writeln!(s, "  SHIPM_INPUT_BUF(unsigned char, shipm_in_{k}, sizeof({c_type}));");
                let _ = writeln!(s, "  {c_type} shipm_rec_{k};");
                let _ = writeln!(s, "  memcpy(&shipm_rec_{k}, shipm_in_{k}, sizeof shipm_rec_{k});");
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
        if let Arg::Cursor { .. } = arg {
            let _ = writeln!(s, "  long shipm_at_{k}_old;\n  long shipm_at_{k};");
        }
    }
    for (k, arg) in args.iter().enumerate() {
        if let Arg::Buffer { .. } | Arg::Cursor { .. } = arg {
            let _ = writeln!(s, "  memcpy(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k});");
        }
    }
    for g in &tracked {
        let name = &g.name;
        let _ = writeln!(s, "  memcpy(&{name}{OLD_SUFFIX}, &shipm_init_{name}, sizeof {name});");
        let _ = writeln!(s, "  memcpy(&{name}, &shipm_init_{name}, sizeof {name});");
    }
    s.push_str("  shipm_stubs_begin();\n");
    if asserts {
        // The new copy first: an assert the old copy then fails is a fix.
        // Nothing else is compared in this order.
        s.push_str("  SHIPM_INPUT(unsigned char, shipm_new_first);\n  if (shipm_new_first) {\n");
        run_side(&mut s, Copy::New, f, &args, out_type.is_some(), &tracked);
        s.push_str("  shipm_second = 1;\n");
        run_side(&mut s, Copy::Old, f, &args, out_type.is_some(), &tracked);
        s.push_str("  return;\n  }\n");
    }
    run_side(&mut s, Copy::Old, f, &args, out_type.is_some(), &tracked);
    if asserts {
        s.push_str("  shipm_second = 1;\n");
    }
    run_side(&mut s, Copy::New, f, &args, out_type.is_some(), &tracked);

    match ret {
        Kind::Int { .. } => s.push_str("  SHIPM_CHECK(shipm_out_old == shipm_out_new, \"shipm.return\");\n"),
        Kind::Float { .. } => {
            s.push_str("  SHIPM_CHECK(SHIPM_EQ_FP(shipm_out_old, shipm_out_new), \"shipm.return\");\n")
        }
        _ => {}
    }
    for (k, arg) in args.iter().enumerate() {
        if let Arg::Buffer { label, .. } | Arg::Cursor { label, .. } = arg {
            let _ = writeln!(
                s,
                "  SHIPM_CHECK(memcmp(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k}) == 0, \"shipm.param.{label}\");"
            );
        }
        if let Arg::Cursor { label, .. } = arg {
            let _ = writeln!(s, "  SHIPM_CHECK(shipm_at_{k}_old == shipm_at_{k}, \"shipm.cursor.{label}\");");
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
            Arg::Record { .. } => format!("shipm_rec_{k}"),
            Arg::Buffer { .. } => format!("shipm_buf_{k}{buf_suffix}"),
            Arg::Cursor { .. } => format!("&shipm_cur_{k}{buf_suffix}"),
            Arg::End { cursor } => format!("shipm_buf_{cursor}{buf_suffix} + shipm_end_{k}"),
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
        if let Arg::Cursor { label, .. } = arg {
            let (at, cur, buf) = (
                format!("shipm_at_{k}{buf_suffix}"),
                format!("shipm_cur_{k}{buf_suffix}"),
                format!("shipm_buf_{k}{buf_suffix}"),
            );
            let _ = writeln!(s, "    {at} = SHIPM_OFFSET({cur}, {buf}, sizeof {buf});");
            let _ = writeln!(s, "    SHIPM_VALUE(\"cursor.{label}.{tag}\", &{at}, sizeof {at});");
        }
        if let Arg::Buffer { label, .. } | Arg::Cursor { label, .. } = arg {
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
