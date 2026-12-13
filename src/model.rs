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
