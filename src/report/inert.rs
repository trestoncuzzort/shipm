//! Text that a tool or a pull request wrote, quoted, so that GitHub renders it
//! as text and a reader sees that shipm did not say it.
//!
//! Only a code span does both. Escaping cannot: GitHub links a commit's hash,
//! `owner/repo/issues/1` or `CVE-2021-44228` and draws `:shipit:` wherever
//! they stand in running text, and a sentence without any markup would still
//! read as shipm's.

/// `text` on one line: its lines joined with " / ", so text from a tool
/// never starts a list item or a heading of its own. A carriage return alone
/// ends a line in Markdown too, and git allows one in a file name: two of
/// them would end the paragraph, and with it any code span around the name.
/// Characters that hide or reorder text are shown as U+FFFD.
fn one_line(text: &str) -> String {
    let lines: Vec<&str> = text.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect();
    let shown = |c: char| match c {
        '\t' => ' ',
        '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' => '\u{fffd}',
        c if c.is_control() => '\u{fffd}',
        c => c,
    };
    lines.join(" / ").chars().map(shown).collect()
}

/// shipm's own words, where Markdown would read a C name as bold: `__LINE__`
/// stands in a code span.
pub fn own_words(text: &str) -> String {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find("__") {
        let end = rest[at..].find(|c| !is_name(c)).map_or(rest.len(), |n| at + n);
        out.push_str(&rest[..at]);
        out.push_str(&code(&rest[at..end]));
        rest = &rest[end..];
    }
    out + rest
}

/// A number, which is no commit's short hash as long as it is short itself.
pub fn number(n: u64) -> String {
    if n < 1_000_000 {
        n.to_string()
    } else {
        code(&n.to_string())
    }
}

/// `text` as a code span on one line, fenced with more backticks than any
/// run inside it, so nothing in it is read as Markdown. An empty one holds a
/// space: two backticks alone would open a span that later text could close.
pub fn code(text: &str) -> String {
    let text = one_line(text);
    if text.is_empty() {
        return "` `".to_string();
    }
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}
