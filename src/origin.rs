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
}

/// `raw` (what `gcc -E` printed) without its line markers, and where each
/// line left came from.
pub fn read_markers(raw: &str) -> (String, Origins) {
    let mut text = String::with_capacity(raw.len());
    let mut origins = Origins::default();
    // By name, not by a search: `#line` lets a file name as many others as
    // it has lines.
    let mut numbers: HashMap<String, usize> = HashMap::new();
    for line in raw.split_inclusive('\n') {
        let Some((source, file)) = marker(line) else {
            text.push_str(line);
            origins.lines += 1;
            continue;
        };
        let file = *numbers.entry(file).or_insert_with_key(|name| {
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

/// The line and file a marker names: `# 12 "src/parse.c" 1 3`.
fn marker(line: &str) -> Option<(u32, String)> {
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
    flags
        .split_whitespace()
        .all(|f| matches!(f, "1" | "2" | "3" | "4"))
        .then(|| (source, String::from_utf8_lossy(&name).into_owned()))
}
