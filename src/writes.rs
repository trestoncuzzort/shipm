//! What outside code writes, in the last try of the search.
//!
//! A stand-in answers both copies alike, and so it writes: at its k-th call
//! it leaves the same in both. What that is the model checker chooses, bit by
//! bit: something new, or what was there before, so that everything the model
//! without writes can do, this one can too. Written is
//!
//! - every object a pointer argument leads into, the part before the pointer
//!   too, by this call and by every later one, for outside code may keep the
//!   pointer. Not one the parameter calls `const`;
//! - every global variable that is compared, since outside code can call back
//!   into the file, and `errno`.
//!
//! An object's content goes by its place in it, so the pointers of both copies
//! must lead to the same place ([`HANDED`]), and there is a limit to its size
//! ([`PAST`]). Where outside code could reach anything else,
//! [`unmodelled_writes`](crate::audit::unmodelled_writes) says so.
//!
//! A replay program's stand-ins write nothing. A difference that needs what
//! the model's wrote does not show there, so it is no finding; [`needed`]
//! names what was written.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::audit::Written;
use crate::ctypes::{global_type, Typedefs};
use crate::harness::Global;
use crate::model::CFunction;
use crate::names::OLD_SUFFIX;
use crate::stubs::ERRNO;

/// How a check starts that fails where the two versions hand an outside
/// function pointers to different places; its name and which argument follow.
pub const HANDED: &str = "shipm.handed.";
/// The same where something is larger than [`MOST_BYTES`].
pub const PAST: &str = "shipm.past.";

/// Objects are sorted by size when they are handed over, where the model
/// checker still knows it, so that a call costs no more than what it writes.
const SIZES: &[usize] = &[16, 64, 256, MOST_BYTES];
pub const MOST_BYTES: usize = 1024;

/// How the names of the variables start that say in a trace who writes what.
const BY: &str = "shipm_writes_by_";
const TO: &str = "shipm_writes_to_";

/// A parameter that leads to something outside code may write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub position: usize,
    /// It leads to a `bool`, which holds 0 or 1.
    pub is_bool: bool,
}

/// The parameters of `proto` that lead to something without pointers in it,
/// and which of these is `const`.
pub fn pointers(proto: &CFunction, types: &Typedefs) -> Vec<(Target, bool)> {
    let all = proto.params.iter().enumerate();
    all.filter_map(|(position, p)| {
        let to = types.pointed(&p.type_text).filter(|to| !to.holds_pointer)?;
        Some((Target { position, is_bool: to.is_bool }, to.constant))
    })
    .collect()
}

/// The parameters of the functions `outside` that lead somewhere, as the old
/// and the new version declare them. One that is `const` in one version only
/// is written: a pull request could otherwise switch that off.
pub fn parameters(outside: &[String], declared: [(&[CFunction], &Typedefs); 2]) -> Written {
    let mut written = Written { outside: outside.iter().cloned().collect(), ..Written::default() };
    for name in outside {
        let of = |(all, types): (&[CFunction], &Typedefs)| {
            all.iter().find(|p| p.name == *name).map(|proto| pointers(proto, types))
        };
        let versions: Vec<_> = declared.into_iter().filter_map(of).collect();
        for (target, _) in versions.first().into_iter().flatten() {
            let same = |all: &Vec<(Target, bool)>| all.iter().find(|(t, _)| t.position == target.position).map(|t| t.1);
            let Some(constant) = versions.iter().map(same).collect::<Option<Vec<bool>>>() else { continue };
            let to = if constant.contains(&false) { &mut written.modelled } else { &mut written.constant };
            to.insert((name.clone(), target.position));
        }
    }
    written
}

/// What stand-ins write beside what they are handed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Writes {
    /// The compared global variables, and whether each is an array.
    globals: Vec<(String, bool)>,
    errno: bool,
}

impl Writes {
    pub fn new<'a>(globals: impl Iterator<Item = &'a Global>, errno: bool) -> Writes {
        let globals = globals.map(|g| (g.name.clone(), global_type(&g.decl).ends_with(']'))).collect();
        Writes { globals, errno }
    }

    pub fn is_empty(&self) -> bool {
        self.globals.is_empty() && !self.errno
    }
}

/// A place in the model for the pointers one parameter of one stand-in is
/// given, for each call.
pub struct Slot<'a> {
    /// The stand-in, and the function it stands for.
    pub stand_in: &'a str,
    pub function: &'a str,
    pub target: &'a Target,
}

impl Slot<'_> {
    fn name(&self) -> String {
        format!("{}_{}", self.stand_in, self.target.position)
    }

    /// Hands over the pointer the stand-in is given at call `k`.
    pub fn hand(&self, k: &str) -> String {
        let (name, j) = (self.name(), self.target.position);
        let which = format!("{}.{}", self.function, j + 1);
        let mut s = format!(
            "  {{\n    char *to = (char *)shipm_a{j};\n    long at = to == 0 ? -1 : (long)__CPROVER_POINTER_OFFSET(to);\n    \
             if (shipm_side == 0)\n      shipm_at_{name}[{k}] = at;\n    else\n      \
             __CPROVER_assert(shipm_at_{name}[{k}] == at, \"{HANDED}{which}\");\n    \
             unsigned long size = __CPROVER_OBJECT_SIZE(to);\n    to -= at;\n    if (at == -1) {{\n    }}"
        );
        for size in SIZES {
            let _ =
                write!(s, " else if (size <= {size}) {{\n      shipm_to{size}_{name}[shipm_side][{k}] = to;\n    }}");
        }
        let _ = writeln!(s, " else {{\n      __CPROVER_assert(0, \"{PAST}{which}\");\n    }}\n  }}");
        s
    }
}

/// A function of the model checker's that gives the same for the same
/// arguments: what is shared between the two copies.
fn shared(what: &str) -> String {
    format!("__CPROVER_uninterpreted_shipm_{what}")
}

/// The declarations every stand-in needs, for the front of the stand-ins.
pub fn head(slots: &[Slot], calls: u32) -> String {
    let mut s = String::from(
        "/* What outside code writes: the same in both copies, chosen by the model checker, or\n   \
            what was there before where a bit of `keep` is set. */\n\
         void shipm_outside(int m, int written);\n",
    );
    for size in SIZES {
        let _ = writeln!(s, "typedef unsigned __CPROVER_bitvector[{}] shipm_bytes{size};", 8 * size);
    }
    for slot in slots {
        let name = slot.name();
        let _ = writeln!(s, "long shipm_at_{name}[{calls}];");
        for size in SIZES {
            let _ = writeln!(s, "char *shipm_to{size}_{name}[2][{calls}];");
        }
        let _ = writeln!(s, "int {TO}{}_{};", slot.target.position + 1, slot.function);
    }
    // One stand-in of a function names the same variables as another.
    let mut seen = BTreeSet::new();
    s = s.lines().filter(|line| seen.insert(line.to_string())).map(|line| format!("{line}\n")).collect();
    s.push_str(CHECKS_OFF);
    for size in SIZES {
        let _ = writeln!(
            s,
            "void shipm_put{size}(char *to, shipm_bytes{size} now, shipm_bytes{size} keep)\n{{\n  \
             shipm_bytes{size} shipm_was = *(shipm_bytes{size} *)to;\n  \
             shipm_bytes{size} shipm_is = (shipm_was & keep) | (now & ~keep);\n  \
             unsigned long shipm_put_size = __CPROVER_OBJECT_SIZE(to);\n  *(shipm_bytes{size} *)to = shipm_is;\n}}"
        );
    }
    s.push_str(CHECKS_ON);
    s
}

/// The checks CBMC adds to the code around, which this has no use for: an
/// access as wide as the largest object of its size ends where the object does.
const CHECKS_OFF: &str = "#pragma CPROVER check push\n#pragma CPROVER check disable \"pointer\"\n\
     #pragma CPROVER check disable \"pointer-primitive\"\n#pragma CPROVER check disable \"pointer-overflow\"\n\
     #pragma CPROVER check disable \"bounds\"\n#pragma CPROVER check disable \"undefined-shift\"\n";
const CHECKS_ON: &str = "#pragma CPROVER check pop\n";

pub fn unchecked(text: &str) -> String {
    format!("{CHECKS_OFF}{text}{CHECKS_ON}")
}

/// Says in the trace that `function` is the one that writes from here on.
pub fn by(function: &str) -> String {
    format!("  shipm_writes_by_{function} = 1;\n")
}

pub fn declare_by(function: &str) -> String {
    format!("int {BY}{function};\n")
}

/// The function every stand-in calls: at the `m`-th call to outside code,
/// everything it can reach is written, but for what slot `written` leads to,
/// which the call has written itself.
pub fn outside(writes: &Writes, slots: &[Slot], calls: u32) -> String {
    let mut declared = String::new();
    let mut body = String::new();
    for (k, slot) in slots.iter().enumerate() {
        let name = slot.name();
        let note = format!("{TO}{}_{}", slot.target.position + 1, slot.function);
        for size in SIZES {
            for call in 0..calls {
                let (now, keep) =
                    (shared(&format!("now{size}_{name}_{call}")), shared(&format!("keep{size}_{name}_{call}")));
                let t = format!("shipm_bytes{size}");
                let _ = writeln!(declared, "{t} {now}(int);\n{t} {keep}(int);");
                let to = format!("shipm_to{size}_{name}[shipm_side][{call}]");
                // Any other value in a bool is one no code can put there.
                let valid = match slot.target.is_bool {
                    true => format!(" & (__CPROVER_OBJECT_SIZE({to}) == 1 ? ({t})1 : ~({t})0)"),
                    false => String::new(),
                };
                let _ = writeln!(
                    body,
                    "  if (written != {} && {to}) {{\n    {note} = 1;\n    shipm_put{size}({to}, {now}(m){valid}, {keep}(m));\n  }}",
                    k * calls as usize + call as usize
                );
            }
        }
    }
    let mut sides = [String::new(), String::new()];
    for (name, is_array) in &writes.globals {
        let _ = writeln!(declared, "int {TO}global_{name};\n_Bool {}(int);", shared(&format!("keep_{name}")));
        for (side, suffix) in sides.iter_mut().zip([OLD_SUFFIX, ""]) {
            let own = format!("{name}{suffix}");
            let _ = writeln!(side, "    {TO}global_{name} = 1;");
            if !is_array {
                // Written as what it is, so that a bool stays one.
                let _ = writeln!(
                    side,
                    "    if (!{}(m)) {{\n      __typeof__({own} + 0) shipm_was = {own};\n      \
                     {own} = {}(m);\n      __typeof__({own} + 0) shipm_is = {own};\n    }}",
                    shared(&format!("keep_{name}")),
                    shared(&format!("now_{name}"))
                );
                continue;
            }
            side.push_str("    if (0) {\n    }");
            for size in SIZES {
                let _ = write!(
                    side,
                    " else if (sizeof {own} <= {size}) {{\n      shipm_put{size}((char *){own}, {}(m), {}(m));\n    }}",
                    shared(&format!("now{size}_{name}")),
                    shared(&format!("keep{size}_{name}"))
                );
            }
            let _ = writeln!(side, " else {{\n      __CPROVER_assert(0, \"{PAST}{name}\");\n    }}");
        }
        if *is_array {
            for size in SIZES {
                for what in ["now", "keep"] {
                    let _ = writeln!(declared, "shipm_bytes{size} {}(int);", shared(&format!("{what}{size}_{name}")));
                }
            }
        } else {
            let _ = writeln!(declared, "__typeof__({name} + 0) {}(int);", shared(&format!("now_{name}")));
        }
    }
    if !writes.globals.is_empty() {
        let [old, new] = sides;
        let _ = writeln!(body, "  if (shipm_side == 0) {{\n{old}  }} else {{\n{new}  }}");
    }
    if writes.errno {
        let (now, keep) = (shared("now_errno"), shared("keep_errno"));
        let _ = writeln!(declared, "int {TO}global_errno;\nint {now}(int);\n_Bool {keep}(int);");
        let _ = writeln!(
            body,
            "  {TO}global_errno = 1;\n  if (!{keep}(m)) {{\n    int shipm_was = *{ERRNO}();\n    \
             *{ERRNO}() = {now}(m);\n    int shipm_is = *{ERRNO}();\n  }}"
        );
    }
    unchecked(&format!("{declared}void shipm_outside(int m, int written)\n{{\n{body}}}\n"))
}

/// What a library function writes of the buffer it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    /// A text and the zero byte that ends it.
    Text,
    /// As many bytes as it answers.
    Answer,
}

/// The write of a library function into the buffer that slot `k` leads to, at
/// call `call`: from the pointer on, no more than `room` bytes, or nothing.
/// What it leaves as it was is noted as unwritten, as the model without
/// writes has it.
pub fn exact(slot: &Slot, call: &str, room: &str, answer: &str, extent: Extent, notes: bool) -> String {
    let (name, j) = (slot.name(), slot.target.position);
    let (nothing, length) = (shared(&format!("nothing_{name}")), shared(&format!("length_{name}")));
    let count = match extent {
        Extent::Text => format!("(unsigned long){length}({call}) + 1"),
        Extent::Answer => format!("({answer}) <= 0 ? 0 : (unsigned long)({answer})"),
    };
    let mut s = format!(
        "  if (shipm_a{j} != 0) {{\n    \
         unsigned long at = __CPROVER_POINTER_OFFSET(shipm_a{j}), size = __CPROVER_OBJECT_SIZE(shipm_a{j});\n    \
         unsigned long room = {room}, count = {count};\n    if (room > size - at)\n      room = size - at;\n"
    );
    if extent == Extent::Text {
        s.push_str("    __CPROVER_assume(room == 0 || count <= room);\n");
    }
    let _ = writeln!(s, "    if (count > room)\n      count = room;\n    if ({nothing}({call}))\n      count = 0;");
    let _ = writeln!(s, "    {TO}{}_{} = 1;", j + 1, slot.function);
    for size in SIZES {
        let t = format!("shipm_bytes{size}");
        let now = shared(&format!("text{size}_{name}"));
        let ended = match extent {
            Extent::Text => format!("{now}({call}) & ~(({t})255 << (8 * (at + count - 1)))"),
            Extent::Answer => format!("{now}({call})"),
        };
        let _ = writeln!(
            s,
            "    if (count != 0 && shipm_to{size}_{name}[shipm_side][{call}])\n      \
             shipm_put{size}(shipm_to{size}_{name}[shipm_side][{call}], {ended},\n                 \
             ~((~(~({t})0 << (8 * count))) << (8 * at)));"
        );
    }
    if notes {
        let _ = writeln!(s, "    shipm_note_written((const char *)shipm_a{j} + count, room - count);");
    }
    s.push_str("  }\n");
    s
}

/// What [`exact`] needs declared.
pub fn declare_exact(slot: &Slot) -> String {
    let name = slot.name();
    let mut s = format!(
        "_Bool {}(int);\nunsigned short {}(int);\n",
        shared(&format!("nothing_{name}")),
        shared(&format!("length_{name}"))
    );
    for size in SIZES {
        let _ = writeln!(s, "shipm_bytes{size} {}(int);", shared(&format!("text{size}_{name}")));
    }
    s
}

/// Reads a trace for what outside code wrote, step by step.
#[derive(Debug, Default)]
pub struct Reader {
    by: String,
    to: String,
    was: String,
    is: String,
    needed: BTreeSet<String>,
}

impl Reader {
    /// Takes an assignment: what to, and the bits of the value, the most
    /// significant first.
    pub fn take(&mut self, name: &str, bits: &str) {
        let changed = |was: &str, is: &str| was != is && !was.is_empty() && !is.is_empty();
        if let Some(function) = name.strip_prefix(BY) {
            self.by = function.to_string();
        } else if let Some(target) = name.strip_prefix(TO) {
            self.to = match (target.strip_prefix("global_"), target.split_once('_')) {
                (Some(global), _) => global.to_string(),
                (None, Some((n, function))) if function == self.by => format!("argument {n}"),
                (None, Some((n, function))) => format!("argument {n} of {function}"),
                (None, None) => target.to_string(),
            };
        } else if name == "shipm_was" {
            self.was = bits.to_string();
            self.is.clear();
        } else if name == "shipm_is" {
            self.is = bits.to_string();
            // An object's size follows: what is past it is no part of it.
            if bits.len() < 8 * SIZES[0] && changed(&self.was, &self.is) {
                self.note();
            }
        } else if name == "shipm_put_size" {
            let size = usize::from_str_radix(bits, 2).unwrap_or(usize::MAX).saturating_mul(8);
            let own = |all: &str| all[all.len().saturating_sub(size)..].to_string();
            if changed(&own(&self.was), &own(&self.is)) {
                self.note();
            }
        }
    }

    fn note(&mut self) {
        self.needed.insert(format!("{} to {}", self.by, self.to));
    }

    pub fn finish(self) -> Vec<String> {
        self.needed.into_iter().collect()
    }
}

/// The reason for a difference that no replay shows and that comes with
/// outside code having written `wrote`.
pub fn needed(wrote: &[String]) -> String {
    const MOST: usize = 3;
    let mut all = wrote[..wrote.len().min(MOST)].join(", ");
    if wrote.len() > MOST {
        let _ = write!(all, " and {} more", wrote.len() - MOST);
    }
    format!("what outside code writes ({all}) may make a difference, which no replay shows")
}

/// The reason for a failed check of this module, by its description.
pub fn refused(description: &str) -> Option<String> {
    if let Some(which) = description.strip_prefix(HANDED) {
        let (function, n) = which.rsplit_once('.')?;
        return Some(format!(
            "argument {n} of {function} leads to another place in each version, which is not compared"
        ));
    }
    let which = description.strip_prefix(PAST)?;
    Some(match which.rsplit_once('.') {
        Some((function, n)) => {
            format!("argument {n} of {function} leads to more than the {MOST_BYTES} bytes that outside code is taken to write")
        }
        None => format!("{which} has more than the {MOST_BYTES} bytes that outside code is taken to write"),
    })
}
