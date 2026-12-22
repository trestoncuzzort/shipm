//! Text that comes from a pull request or from a tool reading one, made
//! safe for where it goes: a log a CI runner reads for commands, or the
//! `String`s the parsers work on.

use anyhow::{bail, Result};

/// `text` as one line of a log. A GitHub Actions runner takes a line that
/// starts with `::`, or holds `##[`, as a command to itself, and a file name
/// can hold either, or a line break before it. Control characters are
/// written as escapes, and a backslash breaks both spellings up.
pub fn log_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push(c),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.extend(c.escape_default()),
            c => out.push(c),
        }
    }
    let mut out = out.replace("##[", "##\\[");
    let start = out.len() - out.trim_start().len();
    if out[start..].starts_with("::") {
        out.insert(start, '\\');
    }
    out
}

/// [`log_line`] for each line of `text`, line breaks kept.
pub fn log_lines(text: &str) -> String {
    text.lines().map(log_line).collect::<Vec<_>>().join("\n")
}

/// The characters that stand for bytes that are not UTF-8 in [`source`]:
/// the last 128 of the last private-use plane, one for each byte from 0x80.
const RAW_BYTE_BASE: u32 = 0x10_FF80;

/// A source file as text, to compare and never to compile. Bytes that are
/// not UTF-8 (a Latin-1 string) each become a character of their own, so two
/// files that differ in such a byte still differ as text; replacing them all
/// by U+FFFD would make the two versions the same.
pub fn source(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let raw = |out: &mut String, bytes: &[u8]| {
        out.extend(bytes.iter().filter_map(|b| char::from_u32(RAW_BYTE_BASE + u32::from(b & 0x7f))));
    };
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c as u32 >= RAW_BYTE_BASE {
                // The file holds a stand-in itself: written as its bytes, so
                // that it is not taken for the one byte it stands for.
                raw(&mut out, c.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                out.push(c);
            }
        }
        raw(&mut out, chunk.invalid());
    }
    out
}

/// A preprocessed unit as text that still compiles to the same program. A
/// byte that is not UTF-8 can only sit in a string or a character constant
/// there, where the octal escape for it means the same byte.
pub fn unit(bytes: &[u8]) -> Result<String> {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        for byte in chunk.invalid() {
            // After an odd number of backslashes the byte is already part of
            // an escape, and `\` with `\351` would read as another string.
            if out.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
                bail!("a backslash before a byte that is not UTF-8");
            }
            out.push_str(&format!("\\{byte:03o}"));
        }
    }
    Ok(out)
}

/// The most characters of a tool's words a reason keeps.
const REASON_CHARS: usize = 1500;

/// `text` cut to its first [`REASON_CHARS`] characters: a compiler quotes
/// the line it stopped at, and a pull request decides how long that is.
pub fn shorten(text: &str) -> String {
    cut(text, REASON_CHARS)
}

/// The first `chars` characters of `text`, and `...` when there are more.
pub fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

/// `text` without the random part of the names gcc gives its temporary
/// files (`/tmp/cck6SK5a.s`), which its assembler and linker quote: the same
/// commits must give the same receipt.
pub fn without_temp_names(text: &str) -> String {
    const START: &str = "/tmp/cc";
    let mut parts = text.split(START);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str(START);
        let random = part.bytes().take(6).take_while(u8::is_ascii_alphanumeric).count();
        out.push_str(if random == 6 { &part[6..] } else { part });
    }
    out
}

/// `text` with each program that starts a line, or follows a colon, named
/// without its folder: gcc's linker calls itself `/usr/bin/ld: `, and a
/// receipt holds no path of this machine.
pub fn without_program_folders(text: &str) -> String {
    let named = |word: &str| -> Option<String> {
        let program = word.strip_prefix('/')?.strip_suffix(':')?;
        let (folder, name) = program.rsplit_once('/')?;
        let is_program = folder.ends_with("bin") && !name.is_empty();
        is_program.then(|| format!("{name}:"))
    };
    text.split_inclusive([' ', '\n'])
        .map(|word| {
            let bare = word.trim_end_matches([' ', '\n']);
            named(bare).map_or(word.to_string(), |name| name + &word[bare.len()..])
        })
        .collect()
}
