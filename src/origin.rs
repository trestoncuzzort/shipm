//! Where each line of a preprocessed unit came from.
//!
//! `gcc -E` writes the code of a source file and all its headers as one
//! text, with a line marker (`# 12 "src/parse.c"`) wherever the source
//! position jumps. Markers sit in the middle of statements too, where the C
//! parser and goto-cc would trip over them, so they are taken out here and
//! kept as a table: a finding at line 41,207 of the unit then reads as
//! `src/parse.c:118`.
//!
//! The code under check can print a marker of its own (a macro that expands
//! to `#`), so a position is something to show and never something to decide
//! by.

use std::collections::HashMap;

/// The source file and line of every line of a preprocessed unit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origins {
    files: Vec<String>,
    /// Runs of lines that follow each other in their source: the first line
    /// in the unit, the file (in `files`) and the line there, in order.
    runs: Vec<(u32, usize, u32)>,
    /// Lines in the unit; what is written after it has no source.
    lines: u32,
    /// Stretches of lines from files outside the repository: the first and
    /// the last line of each, in order.
    outside: Vec<(u32, u32)>,
}

/// A folder outside the repository, and the name it has in one run of the
/// preprocessor. Code cannot know that name, so it cannot write a line marker
/// that says it stands in there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    pub real: String,
}

impl Alias {
    /// The real path of `file`, when it lies in this folder.
    fn resolve(&self, file: &str) -> Option<String> {
        let rest = file.strip_prefix(self.name.as_str()).filter(|rest| rest.starts_with('/'))?;
        Some(format!("{}{rest}", self.real))
    }
}

impl Origins {
    /// The file and line that line `line` of the unit (1-based) came from.
    pub fn at(&self, line: u32) -> Option<(&str, u32)> {
        if line == 0 || line > self.lines {
            return None;
        }
        let run = self.runs.partition_point(|(first, _, _)| *first <= line).checked_sub(1)?;
        let (first, file, source) = self.runs[run];
        Some((self.files[file].as_str(), source.saturating_add(line - first)))
    }

    /// Every file the unit has a line marker for, in the order they appear.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Whether any line from `first` to `last` comes from such a file.
    pub fn touches_outside(&self, first: u32, last: u32) -> bool {
        let next = self.outside.partition_point(|(_, to)| *to < first);
        self.outside.get(next).is_some_and(|(from, _)| *from <= last)
    }

    /// Whether every line from `first` to `last` comes from a file outside
    /// the repository. Unlike [`Origins::at`] this holds against code that
    /// writes markers of its own; it is only ever true for a unit read with
    /// [`read_markers_with`].
    pub fn is_outside(&self, first: u32, last: u32) -> bool {
        let run = self.outside.partition_point(|(from, _)| *from <= first).checked_sub(1);
        run.is_some_and(|run| last <= self.outside[run].1)
    }
}

/// `raw` (what `gcc -E` printed) without its line markers, and where each
/// line left came from.
pub fn read_markers(raw: &str) -> (String, Origins) {
    read_markers_with(raw, &[])
}

/// [`read_markers`] for a run that reached the folders outside the repository
/// by the names in `aliases`.
///
/// `# 7 "" 2` in a header makes gcc go on under the name of the file that
/// included it, which is a system header when that one read a header of the
/// project. So once a file outside the repository has read one inside, no
/// later line counts as outside.
pub fn read_markers_with(raw: &str, aliases: &[Alias]) -> (String, Origins) {
    let mut text = String::with_capacity(raw.len());
    let mut origins = Origins::default();
    // By name, not by a search: `#line` lets a file name as many others as
    // it has lines.
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let (mut outside, mut mixed) = (false, false);
    for line in raw.split_inclusive('\n') {
        let Some(Marker { line: source, file, returns }) = marker(line) else {
            text.push_str(line);
            origins.lines += 1;
            if outside && !mixed {
                match origins.outside.last_mut() {
                    Some(last) if last.1 + 1 == origins.lines => last.1 += 1,
                    _ => origins.outside.push((origins.lines, origins.lines)),
                }
            }
            continue;
        };
        let real = aliases.iter().find_map(|a| a.resolve(&file));
        mixed |= outside && real.is_none() && !returns;
        outside = real.is_some();
        let file = *numbers.entry(real.unwrap_or(file)).or_insert_with_key(|name| {
            origins.files.push(name.clone());
            origins.files.len() - 1
        });
        let first = origins.lines + 1;
        match origins.runs.last_mut() {
            // Two markers in a row: the later one holds.
            Some(last) if last.0 == first => *last = (first, file, source),
            _ => origins.runs.push((first, file, source)),
        }
    }
    (text, origins)
}

struct Marker {
    line: u32,
    file: String,
    /// It ends an included file.
    returns: bool,
}

/// The line and file a marker names: `# 12 "src/parse.c" 1 3`.
fn marker(line: &str) -> Option<Marker> {
    let rest = line.strip_prefix("# ")?;
    let (number, rest) = rest.split_once(' ')?;
    let source = number.parse().ok()?;
    let quoted = rest.strip_prefix('"')?.as_bytes();
    let mut name = Vec::new();
    let mut at = 0;
    loop {
        match *quoted.get(at)? {
            b'"' => break,
            b'\\' => match *quoted.get(at + 1)? {
                digit @ b'0'..=b'3' => {
                    let (b, c) = (*quoted.get(at + 2)?, *quoted.get(at + 3)?);
                    if !(b'0'..=b'7').contains(&b) || !(b'0'..=b'7').contains(&c) {
                        return None;
                    }
                    name.push((digit - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
                    at += 4;
                }
                other => {
                    name.push(other);
                    at += 2;
                }
            },
            byte => {
                name.push(byte);
                at += 1;
            }
        }
    }
    let flags = std::str::from_utf8(&quoted[at + 1..]).ok()?;
    flags.split_whitespace().all(|f| matches!(f, "1" | "2" | "3" | "4")).then(|| Marker {
        line: source,
        file: String::from_utf8_lossy(&name).into_owned(),
        returns: flags.split_whitespace().next() == Some("2"),
    })
}
