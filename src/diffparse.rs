//! Parses `git diff -U0 -M` output into changed line ranges per file.
//!
//! Hunk bodies are consumed by count, as the hunk header states them, so a
//! removed or added line whose text looks like a diff header (for example a
//! removed line "-- a/x", shown as "--- a/x") is never mistaken for one.

use crate::model::{ChangeStatus, FileChange, LineRange};

pub fn parse_unified_zero(diff: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut current: Option<FileChange> = None;
    let mut lines = diff.lines().peekable();

    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(done) = current.take() {
                changes.push(done);
            }
            let (old, new) = split_git_header(rest);
            current = Some(FileChange {
                path: new.clone(),
                old_path: old,
                old_ranges: Vec::new(),
                new_ranges: Vec::new(),
                status: ChangeStatus::Modified,
            });
            continue;
        }
        let Some(change) = current.as_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            change.status = ChangeStatus::Added;
        } else if line.starts_with("deleted file mode") {
            change.status = ChangeStatus::Deleted;
        } else if let Some(p) = line.strip_prefix("rename from ") {
            change.old_path = unquote(p);
            change.status = ChangeStatus::Renamed;
        } else if let Some(p) = line.strip_prefix("rename to ") {
            change.path = unquote(p);
            change.status = ChangeStatus::Renamed;
        } else if let Some(p) = line.strip_prefix("--- ") {
            if p != "/dev/null" {
                change.old_path = strip_side_prefix(&unquote(p), "a/");
            }
        } else if let Some(p) = line.strip_prefix("+++ ") {
            if p != "/dev/null" {
                change.path = strip_side_prefix(&unquote(p), "b/");
            }
        } else if line.starts_with("@@ ") {
            if let Some((old, new)) = parse_hunk_header(line) {
                if let Some(range) = old {
                    change.old_ranges.push(range);
                }
                if let Some(range) = new {
                    change.new_ranges.push(range);
                }
                let mut removed = old.map_or(0, |r| r.end - r.start + 1);
                let mut added = new.map_or(0, |r| r.end - r.start + 1);
                // Consume exactly the hunk's body lines.
                while removed + added > 0 {
                    match lines.peek() {
                        Some(body) if body.starts_with('-') && removed > 0 => removed -= 1,
                        Some(body) if body.starts_with('+') && added > 0 => added -= 1,
                        Some(body) if body.starts_with('\\') => {}
                        _ => break,
                    }
                    lines.next();
                }
                // A trailing "\ No newline at end of file" marker.
                while matches!(lines.peek(), Some(body) if body.starts_with('\\')) {
                    lines.next();
                }
            }
        }
    }
    if let Some(done) = current.take() {
        changes.push(done);
    }
    for change in &mut changes {
        match change.status {
            ChangeStatus::Added => change.old_path = change.path.clone(),
            ChangeStatus::Deleted => change.path = change.old_path.clone(),
            _ => {}
        }
    }
    changes
}

/// `-a,b +c,d` with each count defaulting to 1; a count of 0 gives no range.
fn parse_hunk_header(line: &str) -> Option<(Option<LineRange>, Option<LineRange>)> {
    let inner = line.strip_prefix("@@ ")?;
    let end = inner.find(" @@")?;
    let mut parts = inner[..end].split_whitespace();
    let old = parse_side(parts.next()?.strip_prefix('-')?)?;
    let new = parse_side(parts.next()?.strip_prefix('+')?)?;
    Some((old, new))
}

fn parse_side(spec: &str) -> Option<Option<LineRange>> {
    let (start, count) = match spec.split_once(',') {
        Some((s, c)) => (s.parse::<u32>().ok()?, c.parse::<u32>().ok()?),
        None => (spec.parse::<u32>().ok()?, 1),
    };
    if count == 0 {
        return Some(None);
    }
    Some(Some(LineRange { start, end: start + count - 1 }))
}

/// Splits `a/X b/Y` from a `diff --git` line. Only used until the `---`,
/// `+++` or `rename` lines give unambiguous paths (mode-only changes and
/// pure renames have no `---`/`+++` lines).
fn split_git_header(rest: &str) -> (String, String) {
    let rest = rest.trim();
    if let Some(stripped) = rest.strip_prefix("a/") {
        if let Some(idx) = stripped.find(" b/") {
            return (stripped[..idx].to_string(), stripped[idx + 3..].to_string());
        }
    }
    (rest.to_string(), rest.to_string())
}

fn strip_side_prefix(path: &str, prefix: &str) -> String {
    path.strip_prefix(prefix).unwrap_or(path).to_string()
}

/// Removes C-style quoting git applies to unusual paths ("a/my file.c").
fn unquote(p: &str) -> String {
    let p = p.trim_end_matches('\t');
    if p.len() >= 2 && p.starts_with('"') && p.ends_with('"') {
        let inner = &p[1..p.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        p.to_string()
    }
}
