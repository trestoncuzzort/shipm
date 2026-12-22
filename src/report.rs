//! The Markdown report: what a reviewer reads first. One line with the
//! counts, then the findings that need a look, then the rest, with the
//! bounds always beside any "same".

use std::fmt::Write as _;

use crate::buildfiles::is_build_file;
use crate::ctypes::{classify, is_unsigned, Kind};
use crate::endings::ENDINGS;
use crate::model::{InputValue, Outcome};
use crate::receipt::{FunctionReceipt, Receipt};

/// Outcome words in the order the report lists them, most serious first.
pub const ORDER: &[&str] = &["new_crash", "changed", "both_misbehave", "conditional", "unknown", "same"];

pub fn markdown(r: &Receipt) -> String {
    let mut s = String::new();
    let range = format!("`{}..{}`", short(&r.base), short(&r.head));
    let mut counts: Vec<String> = ORDER
        .iter()
        .filter_map(|word| {
            let n = r.functions.iter().filter(|f| outcome_word(&f.outcome) == *word).count();
            (n > 0).then(|| format!("{n} {word}"))
        })
        .collect();
    if !r.added.is_empty() {
        counts.push(format!("{} added", r.added.len()));
    }
    if !r.removed.is_empty() {
        counts.push(format!("{} removed", r.removed.len()));
    }
    let summary = if counts.is_empty() { "no function in a `.c` file changed".to_string() } else { counts.join(", ") };
    let mut unchecked = Vec::new();
    let builds = r.unchecked_files.iter().filter(|f| is_build_file(&f.path)).count();
    match r.unchecked_files.len() - builds {
        0 => {}
        1 => unchecked.push("1 file not fully checked".to_string()),
        n => unchecked.push(format!("{n} files not fully checked")),
    }
    match builds {
        0 => {}
        1 => unchecked.push("1 changed build file not checked".to_string()),
        n => unchecked.push(format!("{n} changed build files not checked")),
    }
    match r.unchecked_headers.len() {
        0 => {}
        1 => unchecked.push("1 changed header not checked".to_string()),
        n => unchecked.push(format!("{n} changed headers not checked")),
    }
    let _ = match unchecked.is_empty() {
        true => writeln!(s, "**shipm** {range}: {summary}."),
        false => writeln!(s, "**shipm** {range}: {summary}; {}.", unchecked.join(", ")),
    };

    section(&mut s, r, "New crashes", "new_crash");
    section(&mut s, r, "Changed", "changed");
    section(&mut s, r, "Both versions misbehave", "both_misbehave");
    section(&mut s, r, "Changed if the outside code can answer as the stand-ins did", "conditional");
    section(&mut s, r, "Unknown", "unknown");
    section(&mut s, r, "Same within the bounds", "same");
    if !r.unchecked_files.is_empty() {
        s.push_str("\n### Not fully checked\n\n");
        for f in &r.unchecked_files {
            let _ = writeln!(s, "- {}: {}.", code(&f.path), plain(&f.reason));
        }
    }
    if !r.added.is_empty() || !r.removed.is_empty() || !r.unchecked_headers.is_empty() {
        s.push_str("\n### Not compared\n\n");
        for f in &r.added {
            let _ = writeln!(s, "- {} in {}: added", code(&f.name), code(&f.path));
        }
        for f in &r.removed {
            let _ = writeln!(s, "- {} in {}: removed", code(&f.name), code(&f.path));
        }
        for path in &r.unchecked_headers {
            let _ =
                writeln!(s, "- {}: a changed header, not checked (shipm compares functions in `.c` files)", code(path));
        }
    }

    let b = &r.bounds;
    let _ = write!(
        s,
        "\nBounds: loops unwound up to {} times, {} elements behind each pointer parameter, {} answers per outside \
         function per version. \"Same\" holds within these bounds; \"bounded\" marks a function where one was reached, \
         so paths past it were not explored.\n",
        b.unwind, b.buf_len, b.max_calls
    );

    let with_inputs: Vec<&FunctionReceipt> = r.functions.iter().filter(|f| !inputs(&f.outcome).is_empty()).collect();
    if !with_inputs.is_empty() {
        s.push_str("\n<details><summary>Inputs</summary>\n\n");
        for f in with_inputs {
            let _ = writeln!(s, "{} in {}:\n", code(&f.name), code(&f.path));
            // The order the copies ran in is the harness's, not the function's.
            for input in inputs(&f.outcome).iter().filter(|i| i.name != "shipm_new_first") {
                let _ = writeln!(s, "- {} = {}", label(f, &input.name), value_of(f, input));
            }
            s.push('\n');
        }
        s.push_str("</details>\n");
    }
    s.push_str("\n<details><summary>What \"same\" does not cover</summary>\n\n");
    for limit in &r.limits {
        let _ = writeln!(s, "- {limit}");
    }
    let t = &r.tools;
    let _ = writeln!(s, "\nshipm {}, CBMC {}, {}.\n</details>", plain(&t.shipm), plain(&t.cbmc), plain(&t.cc));
    s
}

fn section(s: &mut String, r: &Receipt, title: &str, word: &str) {
    let fs: Vec<&FunctionReceipt> = r.functions.iter().filter(|f| outcome_word(&f.outcome) == word).collect();
    if fs.is_empty() {
        return;
    }
    let _ = writeln!(s, "\n### {title}\n");
    for f in fs {
        let _ = writeln!(s, "- {}", entry(f));
    }
}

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

/// Text from a tool (a compiler's error, CBMC's words), safe in running
/// Markdown: on one line, every character that could start markup escaped,
/// and each word GitHub would turn into a mention, a link or a formula in a
/// code span, where it stays text.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for word in one_line(text).split_inclusive(' ') {
        let (word, space) = word.strip_suffix(' ').map_or((word, ""), |w| (w, " "));
        if is_live(word) {
            out.push_str(&code(word));
        } else {
            for c in word.chars() {
                if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~' | '&') {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        out.push_str(space);
    }
    out
}

/// Whether GitHub gives `word` a meaning no backslash takes away: `@name`,
/// an address, `#12` and `GH-12`, a commit's hash, `$math$`.
fn is_live(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    let digit_after = |mark: &str| {
        lower.match_indices(mark).any(|(at, _)| lower[at + mark.len()..].starts_with(|c: char| c.is_ascii_digit()))
    };
    word.contains(['@', '$'])
        || lower.contains("://")
        || lower.contains("www.")
        || digit_after("#")
        || digit_after("gh-")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= 7 && run.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A C name in running text: as it is when it is only letters, digits and
/// underscores, else in a code span (C allows `$` and `\u00e9` in names, and
/// a receipt read back from a file may hold anything).
fn word(name: &str) -> String {
    if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        name.to_string()
    } else {
        code(name)
    }
}

/// `text` as a code span on one line, fenced with more backticks than any
/// run inside it, so nothing in it is read as Markdown. An empty one holds a
/// space: two backticks alone would open a span that later text could close.
fn code(text: &str) -> String {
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

/// What a version did instead of returning: "fails `check`", "stops in
/// `die()`" for a call that ends the program (`exit(1)`, or a function
/// declared not to return), or "is still running after 10 s".
fn fails(checks: &[String]) -> String {
    let is_exit = |call: &str| ENDINGS.iter().any(|e| e.status && call.starts_with(&format!("{}(", e.name)));
    match checks {
        [hang] if hang.starts_with("still running after ") => format!("is {}", plain(hang)),
        [call] if is_exit(call) => format!("stops in {}", code(call)),
        [call] if call.ends_with("()") && !call.contains(' ') => format!("stops in {}", code(call)),
        _ => format!("fails {}", checks.iter().map(|c| code(c)).collect::<Vec<_>>().join(", ")),
    }
}

/// One line about one function.
fn entry(f: &FunctionReceipt) -> String {
    let who = format!("{} in {}", code(&f.name), code(&f.path));
    let on = |inputs: &[InputValue]| {
        let args = arguments(f, inputs);
        if args.is_empty() {
            String::new()
        } else {
            format!(" for {args}")
        }
    };
    match &f.outcome {
        Outcome::NewCrash { inputs, sanitizer } => {
            format!(
                "{who}: the new version {}{}; the old version does not.",
                fails(std::slice::from_ref(sanitizer)),
                on(inputs)
            )
        }
        Outcome::Changed { checks, inputs, old_crashes: true, new_return_hex, .. } => {
            let after = match new_return_hex {
                Some(hex) => format!("the new version returns {}", ret(f, hex)),
                None => "the new version does not".to_string(),
            };
            format!("{who}: a fix. The old version {}{}; {after}.", fails(checks), on(inputs))
        }
        Outcome::Changed { checks, inputs, old_return_hex, new_return_hex, .. } => {
            let mut line = format!("{who}: {}{}", differ(checks), on(inputs));
            if let (Some(old), Some(new)) = (old_return_hex, new_return_hex) {
                if old != new {
                    let _ = write!(line, ": the old version returns {}, the new one {}", ret(f, old), ret(f, new));
                }
            }
            line.push('.');
            line
        }
        // A conditional crash carries the sanitizer's report where checks
        // carry names that start with "shipm.".
        Outcome::Conditional { checks, inputs } => match checks.as_slice() {
            [sanitizer] if !sanitizer.starts_with("shipm.") => {
                format!("{who}: crashes{} with the stand-ins' answers: {}.", on(inputs), code(sanitizer))
            }
            _ => format!("{who}: {}{} with the stand-ins' answers.", differ(checks), on(inputs)),
        },
        // The harness may have passed an input no real caller does (an
        // index it leaves free): say the change keeps it, not that both are
        // wrong.
        Outcome::BothMisbehave { inputs, sanitizer } => format!(
            "{who}: both versions fail {}{}; not a difference, and it matters only if a caller can pass this input.",
            code(sanitizer),
            on(inputs)
        ),
        Outcome::Unknown { reason } => format!("{who}: {}.", plain(reason)),
        Outcome::Same { bounded, reason } => {
            let mut notes = Vec::new();
            if *bounded {
                notes.push("bounded".to_string());
            }
            if let Some(why) = reason {
                notes.push(plain(why));
            }
            let who = if notes.is_empty() { who } else { format!("{who} ({})", notes.join(", ")) };
            match f.unreached_lines.as_deref() {
                Some([]) => who,
                Some(lines) => format!(
                    "{who}: the bounds never reach code on {}, so what it does was not compared.",
                    line_list(lines)
                ),
                None => format!("{who}: whether the bounds reach the changed lines is not known."),
            }
        }
    }
}

/// "line 5", "lines 5, 7 to 9 and 12".
fn line_list(lines: &[u32]) -> String {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &line in lines {
        match runs.last_mut() {
            Some((_, last)) if last.checked_add(1) == Some(line) => *last = line,
            _ => runs.push((line, line)),
        }
    }
    let words: Vec<String> = runs
        .iter()
        .map(|(first, last)| if first == last { first.to_string() } else { format!("{first} to {last}") })
        .collect();
    let list = match words.as_slice() {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    };
    format!("{} {list}", if lines.len() == 1 { "line" } else { "lines" })
}

/// "the return value differs", "the buffer behind buf and the global count differ".
fn differ(checks: &[String]) -> String {
    let words: Vec<String> = checks
        .iter()
        .map(|c| {
            if c == "shipm.return" {
                "the return value".to_string()
            } else if c == "shipm.calls" {
                "the calls to outside code".to_string()
            } else if let Some(p) = c.strip_prefix("shipm.param.") {
                format!("the buffer behind {}", word(p))
            } else if let Some(p) = c.strip_prefix("shipm.cursor.") {
                format!("where {} stops", word(p))
            } else if let Some(g) = c.strip_prefix("shipm.global.") {
                format!("the global {}", word(g))
            } else {
                code(c)
            }
        })
        .collect();
    match words.as_slice() {
        [] => "the result differs".to_string(),
        [one] => format!("{one} differs"),
        [rest @ .., last] => format!("{} and {last} differ", rest.join(", ")),
    }
}

pub fn outcome_word(o: &Outcome) -> &'static str {
    match o {
        Outcome::Same { .. } => "same",
        Outcome::Changed { .. } => "changed",
        Outcome::Conditional { .. } => "conditional",
        Outcome::NewCrash { .. } => "new_crash",
        Outcome::BothMisbehave { .. } => "both_misbehave",
        Outcome::Unknown { .. } => "unknown",
    }
}

fn inputs(o: &Outcome) -> &[InputValue] {
    match o {
        Outcome::Changed { inputs, .. }
        | Outcome::Conditional { inputs, .. }
        | Outcome::NewCrash { inputs, .. }
        | Outcome::BothMisbehave { inputs, .. } => inputs,
        Outcome::Same { .. } | Outcome::Unknown { .. } => &[],
    }
}

/// The scalar arguments of a counterexample, as a call would write them:
/// `i = 8, n = -1`.
fn arguments(f: &FunctionReceipt, inputs: &[InputValue]) -> String {
    inputs
        .iter()
        .filter(|i| i.name.starts_with("shipm_in_") || i.name.starts_with("shipm_end_"))
        .map(|i| code(&format!("{} = {}", label(f, &i.name), value_of(f, i).trim_matches('`'))))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a harness input stands for, in the function's own words.
fn label(f: &FunctionReceipt, name: &str) -> String {
    let param = |k: &str| {
        k.parse::<usize>().ok().and_then(|k| {
            f.parameters.get(k).map(|p| if p.name.is_empty() { format!("parameter {k}") } else { word(&p.name) })
        })
    };
    if let Some(k) = name.strip_prefix("shipm_in_") {
        param(k).unwrap_or_else(|| word(name))
    } else if let Some(k) = name.strip_prefix("shipm_buf_") {
        param(k).map(|p| format!("the buffer behind {p}")).unwrap_or_else(|| word(name))
    } else if let Some(k) = name.strip_prefix("shipm_end_") {
        param(k).unwrap_or_else(|| word(name))
    } else if let Some(g) = name.strip_prefix("shipm_init_") {
        format!("{} at the start", word(g))
    } else if let Some(callee) = name.strip_prefix("shipm_rets_") {
        format!("answers of {}()", word(callee))
    } else {
        word(name)
    }
}

fn value_of(f: &FunctionReceipt, input: &InputValue) -> String {
    if input.name.starts_with("shipm_end_") {
        return code(&format!("buffer start + {}", decode(&input.bytes_hex, "unsigned int")));
    }
    let c_type = input
        .name
        .strip_prefix("shipm_in_")
        .and_then(|k| k.parse::<usize>().ok())
        .and_then(|k| f.parameters.get(k))
        .map(|p| read_as(&p.c_type, &p.base_type));
    match c_type {
        Some(t) => code(&decode(&input.bytes_hex, t)),
        None => format!("bytes {}", code(&input.bytes_hex)),
    }
}

fn ret(f: &FunctionReceipt, hex: &str) -> String {
    code(&decode(hex, read_as(&f.return_type, &f.return_base_type)))
}

/// The type a value's bytes are read as: what a typedef name stands for,
/// when the receipt says.
fn read_as<'a>(c_type: &'a str, base_type: &'a str) -> &'a str {
    if base_type.is_empty() {
        c_type
    } else {
        base_type
    }
}

/// A value from its bytes (little-endian, as the harness stored it), read
/// as `c_type`; the bytes themselves when the type is not a plain number.
pub fn decode(hex: &str, c_type: &str) -> String {
    let Ok(bytes) = hex::decode(hex) else { return format!("0x{hex}") };
    match classify(c_type) {
        Kind::Int { c_type } if matches!(bytes.len(), 1 | 2 | 4 | 8) => {
            let mut buf = [0u8; 8];
            buf[..bytes.len()].copy_from_slice(&bytes);
            let raw = u64::from_le_bytes(buf);
            if is_unsigned(&c_type) {
                raw.to_string()
            } else {
                let shift = 64 - 8 * bytes.len() as u32;
                (((raw << shift) as i64) >> shift).to_string()
            }
        }
        Kind::Float { .. } if bytes.len() == 4 => f32::from_le_bytes(bytes[..4].try_into().unwrap()).to_string(),
        Kind::Float { .. } if bytes.len() == 8 => f64::from_le_bytes(bytes[..8].try_into().unwrap()).to_string(),
        _ => format!("0x{hex}"),
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}
