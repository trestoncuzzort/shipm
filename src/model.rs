//! Data shared by the stages of a check.

use serde::{Deserialize, Serialize};

/// The bytes of one harness input in a counterexample, in memory order
/// (little-endian), named as the harness names it: `shipm_in_<k>`,
/// `shipm_buf_<k>`, `shipm_init_<global>` or `shipm_rets_<function>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputValue {
    pub name: String,
    pub bytes_hex: String,
}

/// How a run ended, among the results in [`Difference::check`].
pub const END: &str = "shipm.end";
/// What [`END`] says of a version that returned.
pub const RETURNED: &str = "returned";

/// One result in which the two versions differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Difference {
    /// The model's name for the check: `shipm.return`, `shipm.param.buf`,
    /// `shipm.cursor.p`, `shipm.global.g` or `shipm.calls`; or
    /// `shipm.during.f.g`, what a call of the outside function `f` could see
    /// in the global variable `g`; or [`END`].
    pub check: String,
    /// What each version gave, empty when it gave nothing: the bytes of the
    /// result as hex; for `shipm.calls` its calls in order, as
    /// `ext(05000000), log_it()`; for [`END`] [`RETURNED`], or what stopped it.
    pub old: String,
    pub new: String,
    /// Set when the values are too long to keep whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
}

/// Which part of two long values a [`Difference`] holds: the one where they
/// start to differ. Counted in bytes, or in calls for `shipm.calls`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// How much comes before it.
    pub offset: u64,
    /// The size of the old version's whole value.
    pub size: u64,
}

/// What shipm says about one changed function. Each finding holds the input
/// it was replayed on, and in `differences` every result the two versions
/// disagree on there, with both values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// Both versions agree on every input within the bounds. `bounded`: a
    /// bound was reached (a loop unwound to its limit, or a stand-in called
    /// more often than it answers), so paths beyond it were not explored.
    /// `reason` says why when nothing needed checking.
    Same {
        bounded: bool,
        reason: Option<String>,
    },
    /// A replayed input where the versions differ. `old_crashes`: the old
    /// version fails a sanitizer check there and the new one does not (a fix).
    Changed {
        checks: Vec<String>,
        inputs: Vec<InputValue>,
        old_return_hex: Option<String>,
        new_return_hex: Option<String>,
        old_crashes: bool,
        differences: Vec<Difference>,
    },
    /// A difference that replays only with a stand-in's answer for outside
    /// code: it holds if that code can return what the stand-in returned.
    Conditional {
        checks: Vec<String>,
        inputs: Vec<InputValue>,
        differences: Vec<Difference>,
    },
    /// The new version fails a sanitizer check on an input where the old one does not.
    NewCrash {
        inputs: Vec<InputValue>,
        sanitizer: String,
        differences: Vec<Difference>,
    },
    /// Both versions fail a sanitizer check on the same input. `reason` says
    /// what came of the search for another difference (see
    /// [`crate::behind`]); a check always gives it.
    BothMisbehave {
        inputs: Vec<InputValue>,
        sanitizer: String,
        differences: Vec<Difference>,
        reason: Option<String>,
    },
    Unknown {
        reason: String,
    },
}

impl Outcome {
    /// The input a finding was replayed on.
    pub fn inputs(&self) -> &[InputValue] {
        match self {
            Outcome::Changed { inputs, .. }
            | Outcome::Conditional { inputs, .. }
            | Outcome::NewCrash { inputs, .. }
            | Outcome::BothMisbehave { inputs, .. } => inputs,
            Outcome::Same { .. } | Outcome::Unknown { .. } => &[],
        }
    }

    /// What a finding's two versions disagree on.
    pub fn differences(&self) -> &[Difference] {
        match self {
            Outcome::Changed { differences, .. }
            | Outcome::Conditional { differences, .. }
            | Outcome::NewCrash { differences, .. }
            | Outcome::BothMisbehave { differences, .. } => differences,
            Outcome::Same { .. } | Outcome::Unknown { .. } => &[],
        }
    }
}

/// A span of lines, 1-based and inclusive at both ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineRange {
    pub start: u32,
    pub end: u32,
}

impl LineRange {
    pub fn intersects(&self, other: &LineRange) -> bool {
        self.start <= other.end && other.start <= self.end
    }
}

/// What happened to a file between the base and head revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

/// One parameter of a C function. `type_text` is the parameter's type with
/// its name removed and whitespace normalised (`const char *`); array
/// parameters decay to pointers. An unnamed parameter has an empty `name`;
/// a variadic `...` has both fields set to `...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CParam {
    pub name: String,
    pub type_text: String,
}

/// A C function definition found in a source file. Lines are 1-based and
/// inclusive. `token_hash` is the SHA-256 (hex) of the definition's tokens,
/// signature and body, joined by single spaces, comments left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CFunction {
    pub name: String,
    pub start_line: u32,
    pub end_line: u32,
    pub is_static: bool,
    pub return_type: String,
    pub params: Vec<CParam>,
    pub token_hash: String,
}

/// Something the harness cannot handle yet (a parameter, return or global
/// type); the function's outcome becomes `unknown: unsupported type <what>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// How a function differs between the base and head revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionChange {
    Modified,
    Added,
    Removed,
    /// Lines inside it changed, but only comments or layout.
    NoTokenChange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFunction {
    pub path: String,
    pub name: String,
    pub change: FunctionChange,
    /// 0 when its own code changed, else how many uses away the change is: 1
    /// for a function that calls a changed one.
    pub distance: usize,
    /// Why it is here, when its own lines do not show it.
    pub why: Option<String>,
}

/// The changed lines of one file. `old_path` is the file's path at the base
/// revision and `path` at the head revision; they differ only for
/// `Renamed`. For `Added` both name the new file, for `Deleted` both name
/// the removed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub old_path: String,
    pub old_ranges: Vec<LineRange>,
    pub new_ranges: Vec<LineRange>,
    pub status: ChangeStatus,
}
