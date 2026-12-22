//! The generated C that calls a changed function.
//!
//! A [`Plan`] says what to call it with and what to look at afterwards. Two
//! kinds of text come from it. The *model* goes to the model checker: it calls
//! the old and the new version on the same inputs, which are any value, and
//! asserts that they did the same. The *replay* goes into a real program: it
//! calls one version on the bytes of a counterexample and reports what that
//! version did (see `replay_runtime.c`), so the old and the new version never
//! share a program.
//!
//! Both are appended to a unit that is already preprocessed and is never
//! preprocessed again, so they hold no `#include`, no macro and no name that
//! only a header defines.

use std::fmt::Write as _;

use crate::ctypes::{
    declare, global_kind, global_type, is_length_name, is_unsigned, number_text, unqualified, GlobalKind, Kind,
    Typedefs,
};
use crate::handed::Buffer;
use crate::model::{CFunction, Unsupported};
use crate::names::{NEW_SUFFIX, OLD_SUFFIX};
use crate::numbers::Numbers;
use crate::replay::Side;
use crate::stubs::{ERRNO, TEXT_CHARS};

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

/// The library functions the model's text calls. An assembler label or an
/// alias in the code under check must not send these elsewhere (see
/// [`audit`](crate::audit)), so a new one belongs here too.
pub const LIBRARY_CALLS: &[&str] = &["memcmp", "memcpy", ERRNO];

/// The check at the front of a model that [`Plan::after_constructors`] made.
/// It fails when the harness is reached, and must.
pub const STARTED: &str = "shipm.started";

/// A file-scope variable the function reaches, present in both units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Global {
    pub name: String,
    /// A declaration of it standing alone, from the new unit.
    pub decl: String,
    /// Whether each unit defines it; the generated text defines it for a side
    /// whose unit only declares it `extern`.
    pub defined_in_old: bool,
    pub defined_in_new: bool,
}

#[derive(Debug, Clone)]
enum Arg {
    /// An integer or a float passed by value. Nothing to compare after the
    /// call. `length`: an integer named like a length, beside a buffer.
    Scalar { c_type: String, length: bool },
    /// A structure or union passed by value, read as bytes (CBMC then
    /// names a counterexample's bytes, not its members) and copied in.
    Record { c_type: String },
    /// A buffer of `Bounds::buf_len` elements; `nul` ends a plain `char`
    /// buffer with a zero, since those are strings far more often than not.
    Buffer { elem: String, nul: bool, label: String },
    /// A cursor (`const char **p`) pointing to a local pointer that starts
    /// at its own buffer. `decl_type` declares that local pointer. Compared
    /// by the buffer's contents, by where the cursor ends and, when it ends
    /// outside every buffer of the call and is `text`, by the characters
    /// there.
    Cursor { elem: String, nul: bool, text: bool, label: String, decl_type: String },
    /// A pointer right after a cursor, of the same element type: the end of
    /// the cursor's buffer, at offset input `shipm_end_<k>` from its start.
    End { cursor: usize },
}

/// An input of the model, for questions about its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// Its elements, as expressions in the harness: one, unless it is a
    /// buffer.
    pub elements: Vec<String>,
}

impl Arg {
    /// Whether not every input is tried, for what the parameter is called or
    /// made of.
    fn narrowed(&self) -> bool {
        match self {
            Arg::Scalar { length: narrowed, .. }
            | Arg::Buffer { nul: narrowed, .. }
            | Arg::Cursor { nul: narrowed, .. } => *narrowed,
            Arg::Record { .. } | Arg::End { .. } => false,
        }
    }

    fn narrow(&mut self, to: bool) {
        match self {
            Arg::Scalar { length: narrowed, .. }
            | Arg::Buffer { nul: narrowed, .. }
            | Arg::Cursor { nul: narrowed, .. } => *narrowed = to,
            Arg::Record { .. } | Arg::End { .. } => {}
        }
    }
}

/// Where a cursor stands that is in no buffer of the call.
pub const ELSEWHERE: i64 = -1;
/// Where a null pointer stands.
pub const NULL: i64 = -2;
/// A place in the buffer of another parameter, the `k`-th from 1, is its
/// offset there and `k` times this.
pub const NEXT_BUFFER: i64 = 1 << 32;

/// What a function returns, when it returns something.
#[derive(Debug, Clone)]
struct Returned {
    c_type: String,
    float: bool,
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

/// `old` with the parameter names of `new`. The two may name a parameter
/// differently, and a result must go by one name in both programs; every type
/// stays the old version's own.
pub fn with_names_of(old: &CFunction, new: &CFunction) -> CFunction {
    let mut old = old.clone();
    for (p, q) in old.params.iter_mut().zip(&new.params) {
        p.name.clone_from(&q.name);
    }
    old
}

/// How to call one function and what to compare afterwards. Integers and
/// floats are one input each; a pointer to them gets a buffer; the tracked
/// globals start from an input each. What the function returned, its buffers,
/// the tracked globals and its outside calls are its results.
#[derive(Debug, Clone)]
pub struct Plan {
    name: String,
    /// The return type and the parameters as the definition writes them.
    return_type: String,
    params: String,
    args: Vec<Arg>,
    returned: Option<Returned>,
    tracked: Vec<Global>,
    /// `errno` is an input and a result, as a tracked global is.
    errno: bool,
    bounds: Bounds,
    after_constructors: bool,
    from_afar: bool,
    /// Outside code is told the buffers by name (see [`crate::handed`]).
    naming_buffers: bool,
}

impl Plan {
    /// The plan for `f`, whose types are read from its own unit (`types`).
    /// `globals` are the file-scope variables either version reaches.
    pub fn new(f: &CFunction, globals: &[Global], bounds: &Bounds, types: &Typedefs) -> Result<Plan, Unsupported> {
        let mut args = Vec::new();
        for (k, p) in f.params.iter().enumerate() {
            if p.type_text == "..." {
                return Err(Unsupported("variadic parameters".into()));
            }
            let label = if p.name.is_empty() { format!("p{k}") } else { p.name.clone() };
            let arg = match types.classify(&p.type_text) {
                Kind::Int { c_type } => Arg::Scalar { c_type, length: is_length_name(&p.name) },
                Kind::Float { c_type } => Arg::Scalar { c_type, length: false },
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
                    let text = elem == "char" || types.base_type(&elem).as_deref() == Some("char");
                    Arg::Cursor { nul: elem == "char", text, elem, label, decl_type: p.type_text.clone() }
                }
                Kind::Void | Kind::Unsupported(_) => {
                    return Err(Unsupported(format!("parameter {label}: {}", p.type_text)));
                }
            };
            args.push(arg);
        }
        // An integer named like a length (n, len, size...) stays within the
        // buffers, so the function never reads past them because of it.
        // Without a buffer it is a number like any other.
        if !args.iter().any(|a| matches!(a, Arg::Buffer { .. } | Arg::Cursor { .. })) {
            for arg in &mut args {
                if let Arg::Scalar { length, .. } = arg {
                    *length = false;
                }
            }
        }
        let returned = match types.classify(&f.return_type) {
            Kind::Int { c_type } => Some(Returned { c_type, float: false }),
            Kind::Float { c_type } => Some(Returned { c_type, float: true }),
            Kind::Void => None,
            _ => return Err(Unsupported(format!("return type {}", f.return_type))),
        };
        let mut tracked = Vec::new();
        for g in globals {
            match global_kind(&g.decl, types) {
                GlobalKind::Tracked => tracked.push(g.clone()),
                GlobalKind::Constant => {}
                GlobalKind::Unsupported(why) => return Err(Unsupported(format!("global {}: {why}", g.name))),
            }
        }
        Ok(Plan {
            name: f.name.clone(),
            return_type: f.return_type.clone(),
            params: param_list(f),
            args,
            returned,
            tracked,
            errno: false,
            bounds: *bounds,
            after_constructors: false,
            from_afar: false,
            naming_buffers: false,
        })
    }

    /// The same, for code with constructors. One that ends the program, or
    /// loops past the bound, leaves nothing to compare, and every check of
    /// the harness holds: the model then says whether it was reached at all.
    pub fn after_constructors(self) -> Plan {
        Plan { after_constructors: true, ..self }
    }

    /// The same, and in a replay program the harness calls the function as code
    /// in another file does: the optimizer cannot see which one it is, and
    /// works out nothing about either from the other.
    pub fn from_afar(self, afar: bool) -> Plan {
        Plan { from_afar: afar, ..self }
    }

    /// The same, and with the buffers told by name to what compares the
    /// arguments of outside calls.
    pub fn naming_buffers(self) -> Plan {
        Plan { naming_buffers: true, ..self }
    }

    /// The buffers of the parameters, in the order `shipm_places` has them.
    pub fn buffers(&self) -> Vec<Buffer> {
        let of = |(k, arg): (usize, &Arg)| match arg {
            Arg::Buffer { label, .. } => Some(Buffer { parameter: k, label: label.clone(), cursor: false }),
            Arg::Cursor { label, .. } => Some(Buffer { parameter: k, label: label.clone(), cursor: true }),
            _ => None,
        };
        self.args.iter().enumerate().filter_map(of).collect()
    }

    /// The parameters that are tried as the end of the buffer of the cursor
    /// before them.
    pub fn ends_of_cursors(&self) -> impl Iterator<Item = usize> + '_ {
        self.args.iter().enumerate().filter(|(_, arg)| matches!(arg, Arg::End { .. })).map(|(k, _)| k)
    }

    /// The same, and with `errno` compared when `used`: it starts from one
    /// value in both versions, and what each leaves in it is a result.
    pub fn with_errno(self, used: bool) -> Plan {
        Plan { errno: used, ..self }
    }

    /// The plans for the old and the new version of a function, the old one
    /// with the new one's names. What narrows the inputs holds only where both
    /// versions lead to it: a parameter counts as a length when both name it
    /// like one, and a buffer as a string when both have it of `char`. The new
    /// version's wording alone would let a pull request choose what is tried.
    pub fn pair(
        (old, old_types): (&CFunction, &Typedefs),
        (new, new_types): (&CFunction, &Typedefs),
        globals: &[Global],
        bounds: &Bounds,
    ) -> Result<(Plan, Plan), Unsupported> {
        let mut new_plan = Plan::new(new, globals, bounds, new_types)?;
        let as_written = Plan::new(old, globals, bounds, old_types)?;
        let mut old_plan = Plan::new(&with_names_of(old, new), globals, bounds, old_types)?;
        for ((was, renamed), is) in as_written.args.iter().zip(&mut old_plan.args).zip(&mut new_plan.args) {
            let both = was.narrowed() && is.narrowed();
            renamed.narrow(both);
            is.narrow(both);
        }
        Ok((old_plan, new_plan))
    }

    /// What must hold of argument `k`'s input for it to be tried at all.
    fn assumption(&self, k: usize) -> Option<String> {
        let n = self.bounds.buf_len;
        match &self.args[k] {
            Arg::Scalar { c_type, length: true } if is_unsigned(c_type) => Some(format!("shipm_in_{k} <= {n}")),
            Arg::Scalar { length: true, .. } => Some(format!("shipm_in_{k} >= 0 && shipm_in_{k} <= {n}")),
            Arg::Buffer { nul: true, .. } | Arg::Cursor { nul: true, .. } => {
                Some(format!("shipm_buf_{k}[{}] == 0", n.saturating_sub(1)))
            }
            Arg::End { .. } => Some(format!("shipm_end_{k} <= {n}")),
            _ => None,
        }
    }

    /// The call of one version. `suffix` ends that version's names, and
    /// `buf_suffix` the names of its own buffers.
    fn call(&self, suffix: &str, buf_suffix: &str) -> String {
        format!("{}{suffix}({})", self.name, self.arguments(buf_suffix).join(", "))
    }

    fn arguments(&self, buf_suffix: &str) -> Vec<String> {
        self.args
            .iter()
            .enumerate()
            .map(|(k, arg)| match arg {
                Arg::Scalar { .. } => format!("shipm_in_{k}"),
                Arg::Record { .. } => format!("shipm_rec_{k}"),
                Arg::Buffer { .. } => format!("shipm_buf_{k}{buf_suffix}"),
                Arg::Cursor { .. } => format!("&shipm_cur_{k}{buf_suffix}"),
                Arg::End { cursor } => format!("shipm_buf_{cursor}{buf_suffix} + shipm_end_{k}"),
            })
            .collect()
    }

    fn named_buffers(&self) -> Vec<Buffer> {
        if self.naming_buffers {
            self.buffers()
        } else {
            Vec::new()
        }
    }

    /// The parameters with a buffer, but `k`: a cursor can end in one of
    /// theirs (`*end = s + n`).
    fn other_buffers(&self, k: usize) -> impl Iterator<Item = usize> + '_ {
        let has_buffer = |arg: &Arg| matches!(arg, Arg::Buffer { .. } | Arg::Cursor { .. });
        self.args.iter().enumerate().filter(move |(j, arg)| *j != k && has_buffer(arg)).map(|(j, _)| j)
    }

    /// The text for the model checker, for the end of the new unit: both
    /// versions run on the same inputs, which are locals nothing assigns
    /// (CBMC tries every value), and each result is asserted to be equal.
    ///
    /// `ends`: the function can end its run without returning (a failed
    /// `assert`, `exit`, a call that does not return). Such an end ends the
    /// path, so the versions then run in either order, chosen by the input
    /// `shipm_new_first`: an end only the version that runs second reaches,
    /// on an input the first returned from, is worth a replay. Inputs on
    /// which both end are left to [`Plan::ends`].
    pub fn model(&self, ends: bool) -> String {
        self.model_asking(ends, None)
    }

    /// The same runs, and in place of the assertions a call of `compared`,
    /// the function that asks what reaches the comparison (see
    /// [`crate::reach`]). The statements in `before` stand before the runs.
    pub fn reach(&self, ends: bool, before: &str, compared: &str) -> String {
        self.model_asking(ends, Some((before, compared)))
    }

    /// Every input that the harness holds, for what [`Plan::reach`] asks.
    pub fn inputs(&self) -> Vec<Input> {
        let of_arg = |(k, arg): (usize, &Arg)| match arg {
            Arg::Scalar { .. } | Arg::Record { .. } => vec![format!("shipm_in_{k}")],
            Arg::End { .. } => vec![format!("shipm_end_{k}")],
            Arg::Buffer { .. } | Arg::Cursor { .. } => {
                (0..self.bounds.buf_len).map(|at| format!("shipm_buf_{k}[{at}]")).collect()
            }
        };
        let args = self.args.iter().enumerate().map(of_arg);
        let globals = self.tracked.iter().map(|g| vec![format!("shipm_init_{}", g.name)]);
        let errno = self.errno.then(|| vec!["shipm_init_errno".to_string()]);
        args.chain(globals).chain(errno).map(|elements| Input { elements }).collect()
    }

    /// The function's own numbers and arrays of them, for the programs that
    /// run on them.
    pub fn numbers(&self, types: &Typedefs) -> Numbers {
        let mut numbers = Numbers::default();
        let mut add = |input: String, result: String, c_type: &str| {
            let own = types.number_type(c_type).or_else(|| number_text(c_type)).unwrap_or_default();
            numbers.add(&input, &result, &own);
        };
        for (k, arg) in self.args.iter().enumerate() {
            match arg {
                Arg::Scalar { c_type, .. } => add(format!("shipm_in_{k}"), String::new(), c_type),
                Arg::Buffer { elem, label, .. } | Arg::Cursor { elem, label, .. } => {
                    add(format!("shipm_buf_{k}"), format!("param.{label}"), elem)
                }
                Arg::Record { .. } | Arg::End { .. } => {}
            }
        }
        for g in &self.tracked {
            add(format!("shipm_init_{}", g.name), format!("global.{}", g.name), &global_type(&g.decl));
        }
        numbers
    }

    /// The text that compares how both versions end, for a function whose
    /// versions can both end their run without returning. The end of a run is
    /// the end of its path, so the old version's end, a stand-in, calls
    /// `shipm_run_new`: the new version on the same inputs, whose end is
    /// compared there (see [`StandIns::comparing_ends`]). An input on which
    /// either version returns is [`Plan::model`]'s.
    ///
    /// [`StandIns::comparing_ends`]: crate::stubs::StandIns::comparing_ends
    pub fn ends(&self) -> String {
        self.model_text(true, None, true)
    }

    fn model_asking(&self, ends: bool, asking: Option<(&str, &str)>) -> String {
        self.model_text(ends, asking, false)
    }

    /// A declaration of `name` that holds what argument `k` is called with.
    fn argument_as(&self, k: usize, name: &str) -> String {
        match &self.args[k] {
            Arg::Scalar { c_type, .. } | Arg::Record { c_type } => declare(c_type, name),
            Arg::Buffer { elem, .. } => format!("{elem} *{name}"),
            Arg::Cursor { decl_type, .. } => declare(decl_type, name),
            Arg::End { cursor } => match &self.args[*cursor] {
                Arg::Cursor { elem, .. } => format!("{elem} *{name}"),
                _ => format!("void *{name}"),
            },
        }
    }

    /// `shipm_run_new`, for [`Plan::ends`]: the inputs are locals of the
    /// harness, so it is handed the arguments in variables.
    fn run_new(&self) -> String {
        let mut s = String::from("\n/* The new version's run, from where the old one ended. */\n");
        let names: Vec<String> = (0..self.args.len()).map(|k| format!("shipm_arg_{k}")).collect();
        for (k, name) in names.iter().enumerate() {
            let _ = writeln!(s, "{};", self.argument_as(k, name));
        }
        if self.errno {
            s.push_str("int shipm_errno_before;\n");
        }
        s.push_str("void shipm_run_new(void)\n{\n  shipm_side = 1;\n  shipm_second = 1;\n");
        if self.errno {
            let _ = writeln!(s, "  *{ERRNO}() = shipm_errno_before;");
        }
        let _ = writeln!(s, "  {}{NEW_SUFFIX}({});\n}}", self.name, names.join(", "));
        s
    }

    fn model_text(&self, ends: bool, asking: Option<(&str, &str)>, both_end: bool) -> String {
        let n = self.bounds.buf_len;
        let mut s = String::new();
        s.push('\n');
        let _ = writeln!(
            s,
            "/* shipm: differential harness for {} (generated; each copy's functions end in {OLD_SUFFIX} or {NEW_SUFFIX}) */",
            self.name
        );
        let _ = writeln!(s, "void *memcpy(void *, const void *, {SIZE});");
        let _ = writeln!(s, "int memcmp(const void *, const void *, {SIZE});");
        s.push_str("void shipm_stubs_begin(void);\nint shipm_calls_equal(void);\n");
        if self.args.iter().any(|a| matches!(a, Arg::Cursor { text: true, .. })) {
            s.push_str(&model_place_reader());
        }
        if !self.named_buffers().is_empty() {
            let _ = writeln!(s, "const void *shipm_places[2][{}];", 2 * self.named_buffers().len());
        }
        s.push_str("/* 0 while the old copy runs, 1 while the new copy runs. */\nint shipm_side;\n");
        if ends {
            s.push_str("/* 1 while the copy that runs second runs. */\nint shipm_second;\n");
        }
        let _ = writeln!(s, "{} {}{OLD_SUFFIX}({});", self.return_type, self.name, self.params);
        for g in &self.tracked {
            let name = &g.name;
            if !g.defined_in_new {
                let _ = writeln!(s, "__typeof__({name}) {name};");
            }
            let storage = if g.defined_in_old { "extern " } else { "" };
            let _ = writeln!(s, "{storage}__typeof__({name}) {name}{OLD_SUFFIX};");
        }
        if self.errno {
            let _ = writeln!(s, "int *{ERRNO}(void);");
        }
        if both_end {
            s.push_str(&self.run_new());
        }

        s.push_str("\nvoid shipm_harness(void)\n{\n");
        if self.after_constructors {
            let _ = writeln!(s, "  __CPROVER_assert(0, \"{STARTED}\");");
        }
        for (k, arg) in self.args.iter().enumerate() {
            match arg {
                Arg::Scalar { c_type, .. } => {
                    let _ = writeln!(s, "  {c_type} shipm_in_{k};");
                }
                Arg::Buffer { elem, .. } | Arg::Cursor { elem, .. } => {
                    let _ = writeln!(s, "  {elem} shipm_buf_{k}[{n}];");
                }
                Arg::End { .. } => {
                    let _ = writeln!(s, "  unsigned int shipm_end_{k};");
                }
                Arg::Record { c_type } => {
                    let _ = writeln!(s, "  unsigned char shipm_in_{k}[sizeof({c_type})];");
                    let _ = writeln!(s, "  {c_type} shipm_rec_{k};");
                    let _ = writeln!(s, "  memcpy(&shipm_rec_{k}, shipm_in_{k}, sizeof shipm_rec_{k});");
                }
            }
            if let Some(holds) = self.assumption(k) {
                let _ = writeln!(s, "  __CPROVER_assume({holds});");
            }
            if let Arg::Buffer { elem, .. } | Arg::Cursor { elem, .. } = arg {
                let _ = writeln!(s, "  {elem} shipm_buf_{k}_old[{n}];");
            }
            if let Arg::Cursor { decl_type, .. } = arg {
                for copy in ["_old", ""] {
                    let local = cursor_local(decl_type, &format!("shipm_cur_{k}{copy}"));
                    let _ = writeln!(s, "  {local} = shipm_buf_{k}{copy};");
                }
            }
        }
        for g in &self.tracked {
            let _ = writeln!(s, "  __typeof__({0}) shipm_init_{0};", g.name);
        }
        if self.errno {
            s.push_str("  int shipm_init_errno;\n  int shipm_errno_old;\n  int shipm_errno_new;\n");
        }
        if let Some(r) = &self.returned {
            let _ = writeln!(s, "  {0} shipm_out_old;\n  {0} shipm_out_new;", r.c_type);
        }
        for (k, arg) in self.args.iter().enumerate() {
            if let Arg::Cursor { text, .. } = arg {
                let _ = writeln!(s, "  long shipm_at_{k}_old;\n  long shipm_at_{k};");
                for copy in ["_old", ""].iter().filter(|_| *text) {
                    let _ = writeln!(s, "  unsigned __int128 shipm_text_{k}{copy};\n  int shipm_size_{k}{copy};");
                }
            }
        }
        for (k, arg) in self.args.iter().enumerate() {
            if let Arg::Buffer { .. } | Arg::Cursor { .. } = arg {
                let _ = writeln!(s, "  memcpy(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k});");
            }
        }
        for Global { name, .. } in &self.tracked {
            let _ = writeln!(s, "  memcpy(&{name}{OLD_SUFFIX}, &shipm_init_{name}, sizeof {name});");
            let _ = writeln!(s, "  memcpy(&{name}, &shipm_init_{name}, sizeof {name});");
        }
        for (i, Buffer { parameter: k, cursor, .. }) in self.named_buffers().iter().enumerate() {
            for (side, copy) in ["_old", ""].iter().enumerate() {
                let _ = writeln!(s, "  shipm_places[{side}][{}] = shipm_buf_{k}{copy};", 2 * i);
                if *cursor {
                    let _ = writeln!(s, "  shipm_places[{side}][{}] = (const void *)&shipm_cur_{k}{copy};", 2 * i + 1);
                }
            }
        }
        if let Some((before, _)) = asking {
            s.push_str(before);
        }
        s.push_str("  shipm_stubs_begin();\n");
        if both_end {
            for (k, argument) in self.arguments("").iter().enumerate() {
                let _ = writeln!(s, "  shipm_arg_{k} = {argument};");
            }
            if self.errno {
                s.push_str("  shipm_errno_before = shipm_init_errno;\n");
            }
            self.model_run(&mut s, Side::Old);
            s.push_str("}\n");
            return s;
        }
        if ends {
            // The new copy first: an end only the old copy then reaches is a
            // fix. Nothing else is compared in this order.
            s.push_str("  unsigned char shipm_new_first;\n  if (shipm_new_first) {\n");
            self.model_run(&mut s, Side::New);
            s.push_str("  shipm_second = 1;\n");
            self.model_run(&mut s, Side::Old);
            s.push_str("  return;\n  }\n");
        }
        self.model_run(&mut s, Side::Old);
        if ends {
            s.push_str("  shipm_second = 1;\n");
        }
        self.model_run(&mut s, Side::New);
        if let Some((_, compared)) = asking {
            let _ = writeln!(s, "  {compared}();\n}}");
            return s;
        }

        let mut check = |holds: String, id: String| {
            let _ = writeln!(s, "  __CPROVER_assert({holds}, \"shipm.{id}\");");
        };
        match &self.returned {
            Some(r) if r.float => check(equal_floats("shipm_out_old", "shipm_out_new"), "return".into()),
            Some(_) => check("shipm_out_old == shipm_out_new".into(), "return".into()),
            None => {}
        }
        for (k, arg) in self.args.iter().enumerate() {
            if let Arg::Buffer { label, .. } | Arg::Cursor { label, .. } = arg {
                let same = format!("memcmp(shipm_buf_{k}_old, shipm_buf_{k}, sizeof shipm_buf_{k}) == 0");
                check(same, format!("param.{label}"));
            }
            if let Arg::Cursor { label, text, .. } = arg {
                check(format!("shipm_at_{k}_old == shipm_at_{k}"), format!("cursor.{label}"));
                let inside = format!("shipm_at_{k}_old != {ELSEWHERE}L || shipm_at_{k} != {ELSEWHERE}L");
                if *text {
                    // A size of -1 says that no zero byte ended the text, so
                    // more of it may follow, or none could be read.
                    let same = format!("shipm_text_{k}_old == shipm_text_{k} && shipm_size_{k}_old == shipm_size_{k}");
                    check(format!("{inside} || ({same})"), format!("text.{label}"));
                    check(
                        format!("{inside} || (shipm_size_{k}_old > 0 && shipm_size_{k} > 0)"),
                        format!("unseen.{label}"),
                    );
                } else {
                    check(inside, format!("unseen.{label}"));
                }
            }
        }
        for Global { name, .. } in &self.tracked {
            check(format!("memcmp(&{name}{OLD_SUFFIX}, &{name}, sizeof {name}) == 0"), format!("global.{name}"));
        }
        if self.errno {
            check("shipm_errno_old == shipm_errno_new".into(), "global.errno".into());
        }
        check("shipm_calls_equal()".into(), "calls".into());
        s.push_str("}\n");
        s
    }

    /// One copy's run in the model: the call, then where each cursor stopped.
    fn model_run(&self, s: &mut String, side: Side) {
        let (number, tag, suffix, buf_suffix) = match side {
            Side::Old => (0, "old", OLD_SUFFIX, "_old"),
            Side::New => (1, "new", NEW_SUFFIX, ""),
        };
        let _ = writeln!(s, "  shipm_side = {number};");
        let out = if self.returned.is_some() { format!("shipm_out_{tag} = ") } else { String::new() };
        // Both copies share the one errno, so each run starts by setting it.
        if self.errno {
            let _ = writeln!(s, "  *{ERRNO}() = shipm_init_errno;");
        }
        let _ = writeln!(s, "  {out}{};", self.call(suffix, buf_suffix));
        if self.errno {
            let _ = writeln!(s, "  shipm_errno_{tag} = *{ERRNO}();");
        }
        for (k, arg) in self.args.iter().enumerate() {
            if let Arg::Cursor { text, .. } = arg {
                let cur = format!("shipm_cur_{k}{buf_suffix}");
                let within = |j: usize| {
                    let buf = format!("shipm_buf_{j}{buf_suffix}");
                    format!(
                        "__CPROVER_same_object({cur}, {buf}) && __CPROVER_POINTER_OFFSET({cur}) >= 0 \
                         && __CPROVER_POINTER_OFFSET({cur}) <= (long)sizeof {buf} ? "
                    )
                };
                // Its offset in its buffer, a place in another one, or none.
                let _ = write!(s, "  shipm_at_{k}{buf_suffix} = {}(long)__CPROVER_POINTER_OFFSET({cur}) : ", within(k));
                for j in self.other_buffers(k) {
                    let before = NEXT_BUFFER * (j as i64 + 1);
                    let _ = write!(s, "\n    {}{before}L + (long)__CPROVER_POINTER_OFFSET({cur}) : ", within(j));
                }
                let _ = writeln!(s, "{cur} == 0 ? {NULL}L : {ELSEWHERE}L;");
                if *text {
                    let _ = writeln!(
                        s,
                        "  shipm_read_place(shipm_at_{k}{buf_suffix} == {ELSEWHERE}L ? (const char *){cur} : 0);\n  \
                         shipm_text_{k}{buf_suffix} = shipm_place;\n  shipm_size_{k}{buf_suffix} = shipm_place_size;"
                    );
                }
            }
        }
    }

    /// The text for one version's replay program, for the end of that
    /// version's unit: it reads each input by name, runs that version alone
    /// and reports each result by the name the model's assertion has.
    ///
    /// The old version's text must come from a plan made from the old
    /// version's own unit, so that nothing the pull request wrote is in the
    /// program that says what the old version does.
    pub fn replay(&self, side: Side) -> String {
        let n = self.bounds.buf_len;
        // The old version's variables are renamed with its functions, for the
        // model, where both versions' stand side by side.
        let (function_suffix, suffix, defined): (&str, &str, fn(&Global) -> bool) = match side {
            Side::Old => (OLD_SUFFIX, OLD_SUFFIX, |g| g.defined_in_old),
            Side::New => (NEW_SUFFIX, "", |g| g.defined_in_new),
        };
        let mut s = String::new();
        s.push('\n');
        let _ =
            writeln!(s, "/* shipm: runs {}{function_suffix} once and reports what it did (generated) */", self.name);
        s.push_str(RUNTIME_DECLARATIONS);
        for g in self.tracked.iter().filter(|g| !defined(g)) {
            let _ = writeln!(s, "__typeof__({0}{suffix}) {0}{suffix};", g.name);
        }

        if !self.named_buffers().is_empty() {
            s.push_str("void shipm_name(const char *name, const void *p);\n");
            s.push_str("void shipm_buffer(const void *p, unsigned long size, const void *cursor);\n");
        }
        s.push_str("\nvoid shipm_harness(void)\n{\n");
        for (k, arg) in self.args.iter().enumerate() {
            match arg {
                Arg::Scalar { c_type, .. } => {
                    let _ = writeln!(s, "  {c_type} shipm_in_{k};");
                    let _ = writeln!(s, "  shipm_read_input(\"shipm_in_{k}\", &shipm_in_{k}, sizeof shipm_in_{k});");
                }
                Arg::Buffer { elem, .. } | Arg::Cursor { elem, .. } => {
                    let _ = writeln!(s, "  {elem} shipm_buf_{k}[{n}];");
                    let _ = writeln!(s, "  shipm_read_input(\"shipm_buf_{k}\", shipm_buf_{k}, sizeof shipm_buf_{k});");
                }
                Arg::End { .. } => {
                    let _ = writeln!(s, "  unsigned int shipm_end_{k};");
                    let _ = writeln!(s, "  shipm_read_input(\"shipm_end_{k}\", &shipm_end_{k}, sizeof shipm_end_{k});");
                }
                Arg::Record { c_type } => {
                    let _ = writeln!(s, "  {c_type} shipm_rec_{k};");
                    let _ = writeln!(s, "  shipm_read_input(\"shipm_in_{k}\", &shipm_rec_{k}, sizeof shipm_rec_{k});");
                }
            }
            if let Some(holds) = self.assumption(k) {
                let _ = writeln!(s, "  shipm_report_assume(\"{holds}\", {holds});");
            }
            if let Arg::Cursor { decl_type, .. } = arg {
                let _ = writeln!(s, "  {} = shipm_buf_{k};", cursor_local(decl_type, &format!("shipm_cur_{k}")));
            }
        }
        for Global { name, .. } in &self.tracked {
            // The cast is for a volatile one.
            let _ = writeln!(
                s,
                "  shipm_read_input(\"shipm_init_{name}\", (void *)&{name}{suffix}, sizeof {name}{suffix});"
            );
        }
        if self.errno {
            s.push_str(
                "  int shipm_init_errno;\n  \
                 shipm_read_input(\"shipm_init_errno\", &shipm_init_errno, sizeof shipm_init_errno);\n",
            );
        }
        if self.from_afar {
            let function = format!("{}{function_suffix}", self.name);
            let _ = writeln!(s, "  __typeof__({function}) *volatile shipm_far = {function};");
        }
        for Buffer { parameter: k, label, cursor } in self.named_buffers() {
            let own = if cursor { format!("(const void *)&shipm_cur_{k}") } else { "0".to_string() };
            let _ = writeln!(s, "  shipm_name(\"{label}\", shipm_buf_{k});");
            let _ = writeln!(s, "  shipm_buffer(shipm_buf_{k}, sizeof shipm_buf_{k}, {own});");
            if cursor {
                let _ = writeln!(s, "  shipm_name(\"{label} itself\", (const void *)&shipm_cur_{k});");
            }
        }
        s.push_str("  shipm_stubs_begin();\n");
        // Right around the call: reading an input or reporting a result can
        // set errno too.
        let (before, after) = match self.errno {
            true => ("  shipm_set_errno(shipm_init_errno);\n", "  int shipm_errno = shipm_get_errno();\n"),
            false => ("", ""),
        };
        s.push_str(before);
        let mut call = self.call(function_suffix, "");
        if self.from_afar {
            call = format!("shipm_far({})", self.arguments("").join(", "));
        }
        match &self.returned {
            Some(r) => {
                let report = if r.float { "shipm_report_float" } else { "shipm_report_value" };
                let _ = write!(s, "  {} shipm_out = {call};\n{after}", r.c_type);
                let _ = writeln!(s, "  {report}(\"return\", &shipm_out, sizeof shipm_out);");
            }
            None => {
                let _ = write!(s, "  {call};\n{after}");
            }
        }
        for (k, arg) in self.args.iter().enumerate() {
            if let Arg::Buffer { label, .. } | Arg::Cursor { label, .. } = arg {
                let _ = writeln!(s, "  shipm_report_value(\"param.{label}\", shipm_buf_{k}, sizeof shipm_buf_{k});");
            }
            if let Arg::Cursor { label, text, .. } = arg {
                let _ = writeln!(
                    s,
                    "  long shipm_at_{k} = shipm_offset(shipm_cur_{k}, shipm_buf_{k}, sizeof shipm_buf_{k});"
                );
                for j in self.other_buffers(k) {
                    let _ = writeln!(
                        s,
                        "  if (shipm_at_{k} == {ELSEWHERE}L && shipm_offset(shipm_cur_{k}, shipm_buf_{j}, sizeof \
                         shipm_buf_{j}) >= 0)\n    \
                         shipm_at_{k} = {}L + shipm_offset(shipm_cur_{k}, shipm_buf_{j}, sizeof shipm_buf_{j});",
                        NEXT_BUFFER * (j as i64 + 1)
                    );
                }
                let _ = writeln!(s, "  if (shipm_cur_{k} == 0)\n    shipm_at_{k} = {NULL}L;");
                let _ = writeln!(s, "  shipm_report_value(\"cursor.{label}\", &shipm_at_{k}, sizeof shipm_at_{k});");
                if *text {
                    let _ = writeln!(
                        s,
                        "  if (shipm_at_{k} == {ELSEWHERE}L)\n    \
                         shipm_report_text(\"text.{label}\", (const char *)shipm_cur_{k});"
                    );
                }
            }
        }
        for Global { name, .. } in &self.tracked {
            let _ =
                writeln!(s, "  shipm_report_value(\"global.{name}\", (void *)&{name}{suffix}, sizeof {name}{suffix});");
        }
        if self.errno {
            s.push_str("  shipm_report_value(\"global.errno\", &shipm_errno, sizeof shipm_errno);\n");
        }
        s.push_str("}\n");
        s
    }
}

/// What the model reads the text behind a cursor with, when that ends outside
/// every buffer: its characters as one number, as a stand-in reads a text
/// argument, and how many, or -1 when no zero byte ended them.
fn model_place_reader() -> String {
    let mut s = String::from(
        "unsigned __int128 shipm_place;\nint shipm_place_size;\n\
         #pragma CPROVER check push\n#pragma CPROVER check disable \"pointer-primitive\"\n\
         void shipm_read_place(const char *p)\n{\n  _Bool on = p != 0;\n  unsigned char c;\n  \
         shipm_place = 0;\n  shipm_place_size = -1;\n",
    );
    for k in 0..TEXT_CHARS {
        let _ = writeln!(
            s,
            "  on = on && __CPROVER_r_ok(p + {k}, 1);\n  c = on ? p[{k}] : 0;\n  \
             shipm_place |= (unsigned __int128)c << {};\n  if (on && c == 0)\n    shipm_place_size = {};\n  \
             on = on && c != 0;",
            8 * k,
            k + 1
        );
    }
    s.push_str("}\n#pragma CPROVER check pop\n");
    s
}

/// `size_t`, spelled without the header that defines it.
const SIZE: &str = "__typeof__(sizeof 0)";

/// What a replay's generated text calls in `replay_runtime.c`.
const RUNTIME_DECLARATIONS: &str = "\
void shipm_read_input(const char *name, void *to, unsigned long size);
void shipm_report_assume(const char *what, int holds);
void shipm_report_bound(const char *id);
void shipm_report_value(const char *what, const void *from, unsigned long size);
void shipm_report_float(const char *what, const void *from, unsigned long size);
void shipm_report_text(const char *what, const char *text);
void shipm_report_call(const char *name);
void shipm_report_arg(const void *from, unsigned long size);
void shipm_report_float_arg(const void *from, unsigned long size);
void shipm_report_text_arg(const char *text, int most);
void shipm_report_call_end(void);
void shipm_set_errno(int value);
int shipm_get_errno(void);
void shipm_report_assert(const char *assertion) __attribute__((__noreturn__));
void shipm_report_number(long long value);
void shipm_report_no_return(const char *name) __attribute__((__noreturn__));
void shipm_report_exit(const char *name, int status) __attribute__((__noreturn__));
long shipm_offset(const void *p, const void *base, unsigned long size);
void shipm_stubs_begin(void);
";

/// Two floats are equal bit for bit, except that any NaN equals any NaN.
pub(crate) fn equal_floats(a: &str, b: &str) -> String {
    format!("({a} != {a} && {b} != {b}) || memcmp(&{a}, &{b}, sizeof {a}) == 0")
}
