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

/// `text` without what a tool prints about its own crash that is new in each
/// run: the addresses of its code, which the system places anew. What it
/// was doing stays: CBMC's tools name the file, the function and the condition
/// that failed, gcc the line it was reading.
pub fn without_backtrace(text: &str) -> String {
    // `cbmc(+0x197fac) [0x5742de745fac]`, as glibc writes a frame.
    let glibc = |line: &str| {
        let address = line.strip_suffix(']').and_then(|l| l.rsplit_once("[0x"));
        address.is_some_and(|(_, digits)| is_hex(digits))
    };
    // `0x108da98 internal_error(char const*, ...)`, as gcc does, with the
    // place in its own source on a line below.
    let gcc = |line: &str| {
        let address = line.strip_prefix("0x").map(|l| l.split(' ').next().unwrap_or_default());
        address.is_some_and(|digits| digits.len() >= 5 && is_hex(digits))
    };
    let around =
        |line: &str| line == "Backtrace:" || line.starts_with("--- ") && line.contains(" invariant violation ");
    let mut kept = Vec::new();
    let mut in_frame = false;
    for line in text.lines() {
        let bare = line.trim();
        if in_frame && line.starts_with('\t') {
            continue;
        }
        in_frame = gcc(bare);
        if !in_frame && !glibc(bare) && !around(bare) {
            kept.push(without_addresses(line));
        }
    }
    kept.join("\n")
}

fn is_hex(digits: &str) -> bool {
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `line` with each address of a running program written as `<address>`. On
/// x86-64 Linux those of code, heap, libraries and stack have twelve digits
/// and start with 5, 6 or 7. A shorter number can be the project's own.
fn without_addresses(line: &str) -> String {
    let mut parts = line.split("0x");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let digits = part.bytes().take_while(u8::is_ascii_hexdigit).count();
        let is_address = digits == 12 && part.starts_with(['5', '6', '7']);
        out.push_str(if is_address { "<address>" } else { "0x" });
        out.push_str(if is_address { &part[digits..] } else { part });
    }
    out
}

/// `text` with the folders that shipm and goto-cc make for themselves written
/// without the folder they are in and the random end of their name:
/// `/tmp/shipm-wt-a1B2c3/tree` is `<tmp>/shipm-wt/tree`.
pub fn without_own_folders(text: &str) -> String {
    const RANDOM: usize = 6;
    let is_random = |s: &str| s.len() == RANDOM && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let own = |name: &str| -> Option<String> {
        let (start, random) = name.split_at_checked(name.len().checked_sub(RANDOM)?)?;
        let start = start.strip_suffix(['-', '.'])?;
        let kind = start.strip_prefix("shipm-").is_some_and(|kind| kind.bytes().all(|b| b.is_ascii_lowercase()));
        (is_random(random) && (kind || start == "goto-cc")).then(|| start.to_string())
    };
    let is_end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ':' | ',' | ';' | '(' | ')');
    text.split_inclusive(is_end)
        .map(|word| {
            let Some(path) = word.find('/') else { return word.to_string() };
            let mut at = path;
            for name in word[path..].split('/') {
                if let Some(name) = own(name.trim_end_matches(is_end)) {
                    let rest = &word[at + name.len() + 1 + RANDOM..];
                    return format!("{}<tmp>/{name}{rest}", &word[..path]);
                }
                at += name.len() + 1;
            }
            word.to_string()
        })
        .collect()
}
