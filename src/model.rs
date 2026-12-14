//! Data shared by the stages of a check.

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
