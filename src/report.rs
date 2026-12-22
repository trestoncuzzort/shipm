//! The Markdown report: what a reviewer reads first. One line with the
//! counts, then the findings that need a look, then the rest, with the
//! bounds always beside any "same".
//!
//! A report has a length it never passes, whatever a pull request holds: one
//! that would is cut at whole entries, the least serious first, and says how
//! many of each kind it left out.
//!
//! Everything in it that a tool or the pull request wrote, C names included,
//! stands in a code span, and only shipm's own words stand outside: a text
//! goes through [`Writer::code`], which cuts it to [`TEXT_CHARS`] characters,
//! and a reason through [`Writer::reason`], which knows shipm's sentences.

mod inert;
mod reason;
mod value;

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Write as _;

use crate::behind::UNSETTLED;
use crate::endings::{Ending, ENDINGS};
use crate::model::{Difference, InputValue, Outcome, Part, END, RETURNED};
use crate::others::FileKind;
use crate::receipt::{FunctionReceipt, FunctionRef, Parameter, Receipt, UncheckedFile, LIMITS, MEMORY, RUN_CAP, TEXT};
use crate::stubs::{AT, BEHIND};
use inert::{code, number, own_words};
pub use reason::SENTENCES;
pub use value::decode;
use value::{global, stop, string, text, Shape};

/// Outcome words in the order the report lists them, most serious first.
pub const ORDER: &[&str] = &["new_crash", "changed", "both_misbehave", "conditional", "unknown", "same"];

/// The most characters a report holds. GitHub takes 65,536 in a comment.
pub const MOST_CHARS: usize = 60_000;

/// The most characters of one text from a tool or a pull request.
const TEXT_CHARS: usize = 300;
/// The most bytes of a reason that is read for shipm's sentences: more than
/// any check writes. A receipt from outside can hold one of megabytes, and
/// each sentence in it would be another call on the stack.
const REASON_BYTES: usize = 16 << 10;
/// The most checks and arguments an entry names, and differences and global
/// variables it gives the values of. The collapsed part lists the others.
const NAMED: usize = 8;
const VALUES: usize = 3;
/// The most characters the inputs and results of one finding take.
const DETAIL_CHARS: usize = 8_000;
/// The most elements of a buffer or an array that are shown.
const ELEMENTS: usize = 32;
/// The most functions that share a line, and files with one reason.
const TOGETHER: usize = 16;
/// The most names in the line about files that are not C.
const OTHERS_NAMED: usize = 5;
/// What a failure both versions have leaves open. Each replay stops where its
/// version fails, so the two are known to fail alike and no more than that.
const AFTER_IT: &str = "what they do after it is not compared";

/// Under the first line of a check that used up its run cap.
const STOPPED: &str = "The check used up its time. A file listed with \"run cap\" was not checked, or not in full: a \
                       function changed there may not be listed, and nothing here says that it is the same.";

/// Where a report is read.
pub struct Place<'a> {
    /// The most it may hold, as `size` measures it.
    pub most: usize,
    pub size: fn(&str) -> usize,
    /// Stands under the first line.
    pub note: String,
    /// Says how to see an entry that was left out.
    pub entry_hint: &'a str,
    /// Says where everything is that was left out or cut.
    pub rest_hint: &'a str,
}

/// The report `shipm check` writes beside the receipt.
pub fn markdown(r: &Receipt) -> String {
    let rest_hint = "`receipt.json` holds all of it.";
    let size = |text: &str| text.chars().count();
    markdown_for(r, &Place { most: MOST_CHARS, size, note: String::new(), entry_hint: "", rest_hint })
}

/// The report for `place`: whole, or with as many of its entries, the most
/// serious first, as fit there.
///
/// What is said in every report can be too long by itself. Then fewer of the
/// files that are not C are named, which can have long names.
pub fn markdown_for(r: &Receipt, place: &Place) -> String {
    let mut text = markdown_naming(OTHERS_NAMED, r, place);
    for named in (1..OTHERS_NAMED).rev() {
        if (place.size)(&text) <= place.most {
            break;
        }
        text = markdown_naming(named, r, place);
    }
    text
}

/// The same with `named` of the files that are not C.
fn markdown_naming(named: usize, r: &Receipt, place: &Place) -> String {
    let report = Report::new(r, named);
    let fits = |kept: usize| Some(report.text(kept, place)).filter(|text| (place.size)(text) <= place.most);
    let all = report.entries.len();
    if let Some(whole) = fits(all) {
        return whole;
    }
    let (mut best, mut low, mut high) = (report.text(0, place), 0, all);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        match fits(middle) {
            Some(text) => (best, low) = (text, middle),
            None => high = middle,
        }
    }
    best
}

/// The heading of each section, in order.
const SECTIONS: &[&str] = &[
    "New crashes",
    "Changed",
    "Both versions misbehave",
    "Changed if the outside code can answer as the stand-ins did",
    "Unknown",
    "Same within the bounds",
    "Not fully checked",
    "Not compared",
];

/// One item of the report: a finding, a file, or functions with nothing to
/// tell apart.
struct Entry {
    /// Its place in [`SECTIONS`].
    section: usize,
    line: String,
    /// What stands in the collapsed part.
    details: String,
    /// What it is counted as when it is left out, and how many it holds.
    word: &'static str,
    count: usize,
    /// A text in it was cut.
    cut: bool,
}

/// A receipt's report in pieces, of which any number of entries can be kept.
struct Report {
    first: String,
    stopped: bool,
    entries: Vec<Entry>,
    /// The line about files that are not C, never left out: it counts them.
    others: String,
    /// A name in that line was cut.
    others_cut: bool,
    bounds: String,
    end: String,
}

impl Report {
    fn new(r: &Receipt, named: usize) -> Report {
        let w = Writer { r, cut: Cell::new(false) };
        let end = w.end();
        let (first, entries, bounds) = (w.first_line(), w.entries(), w.bounds());
        w.cut.set(false);
        let others = w.others(named);
        Report { first, stopped: w.stopped(), entries, others, others_cut: w.cut.take(), bounds, end }
    }

    /// The report with its first `kept` entries.
    fn text(&self, kept: usize, place: &Place) -> String {
        let (shown, left) = self.entries.split_at(kept);
        let mut notes: Vec<String> = Vec::new();
        notes.extend((!place.note.is_empty()).then(|| place.note.clone()));
        notes.extend(self.stopped.then(|| STOPPED.to_string()));
        let cut = self.others_cut || shown.iter().any(|e| e.cut);
        if !left.is_empty() {
            let counts: Vec<String> = left
                .chunk_by(|a, b| a.word == b.word)
                .map(|same| format!("{} {}", same.iter().map(|e| e.count).sum::<usize>(), same[0].word))
                .collect();
            notes.push(format!("Left out below, to keep this short: {}.", counts.join(", ")));
            notes.extend((!place.entry_hint.is_empty()).then(|| place.entry_hint.to_string()));
        }
        if cut {
            notes.push("Long texts and lists are cut.".into());
        }
        if (cut || !left.is_empty()) && !place.rest_hint.is_empty() {
            notes.push(place.rest_hint.into());
        }

        let mut s = self.first.clone();
        if !notes.is_empty() {
            let _ = writeln!(s, "\n{}", notes.join(" "));
        }
        for (section, title) in SECTIONS.iter().enumerate() {
            let mut lines = shown.iter().filter(|e| e.section == section).peekable();
            if lines.peek().is_some() {
                let _ = writeln!(s, "\n### {title}\n");
                lines.for_each(|e| {
                    let _ = writeln!(s, "- {}", e.line);
                });
            }
        }
        s.push_str(&self.others);
        s.push_str(&self.bounds);
        if shown.iter().any(|e| !e.details.is_empty()) {
            s.push_str("\n<details><summary>Inputs and results</summary>\n\n");
            shown.iter().for_each(|e| s.push_str(&e.details));
            s.push_str("</details>\n");
        }
        s + &self.end
    }
}

/// Writes the pieces of a report. Receipts are read back from files, so
/// nothing in one is taken to be well formed.
struct Writer<'a> {
    r: &'a Receipt,
    /// A text was cut since this was last read.
    cut: Cell<bool>,
}

impl Writer<'_> {
    fn first_line(&self) -> String {
        let r = self.r;
        let mut counts: Vec<String> = ORDER
            .iter()
            .filter_map(|word| {
                let n = r.functions.iter().filter(|f| outcome_word(&f.outcome) == *word).count();
                (n > 0).then(|| format!("{n} {word}"))
            })
            .collect();
        for (n, word) in [(r.added.len(), "added"), (r.removed.len(), "removed")] {
            if n > 0 {
                counts.push(format!("{n} {word}"));
            }
        }
        let stopped = self.stopped();
        let summary = match (counts.is_empty(), stopped) {
            (false, _) => counts.join(", "),
            (true, false) => "no function in a `.c` file changed".to_string(),
            (true, true) => "no function compared".to_string(),
        };
        let stopped = if stopped { "stopped at its run cap before the end, " } else { "" };
        let mut unchecked = Vec::new();
        let of = |kind: FileKind| r.unchecked_files.iter().filter(|f| FileKind::of(f) == kind).count();
        for (kind, one, many) in [
            (FileKind::File, "file not fully checked", "files not fully checked"),
            (FileKind::Build, "changed build file not checked", "changed build files not checked"),
            (FileKind::Submodule, "changed submodule not checked", "changed submodules not checked"),
            (FileKind::Link, "changed link not checked", "changed links not checked"),
            (
                FileKind::Outside,
                "`.c` file changed outside its functions",
                "`.c` files changed outside their functions",
            ),
        ] {
            match of(kind) {
                0 => {}
                1 => unchecked.push(format!("1 {one}")),
                n => unchecked.push(format!("{n} {many}")),
            }
        }
        match r.unchecked_headers.len() {
            0 => {}
            1 => unchecked.push("1 changed header not checked".to_string()),
            n => unchecked.push(format!("{n} changed headers not checked")),
        }
        // Beside a function these go without saying, up here.
        match of(FileKind::Other) {
            n if n == 0 || !counts.is_empty() => {}
            1 => unchecked.push("1 other file changed".to_string()),
            n => unchecked.push(format!("{n} other files changed")),
        }
        let unchecked = if unchecked.is_empty() { String::new() } else { format!("; {}", unchecked.join(", ")) };
        let range = self.code(&format!("{}..{}", short(&r.base), short(&r.head)));
        format!("**shipm** {range}: {stopped}{summary}{unchecked}.\n")
    }

    /// Whether the run cap came before every file was read.
    fn stopped(&self) -> bool {
        self.r.unchecked_files.iter().any(|f| f.reason == RUN_CAP)
    }

    fn bounds(&self) -> String {
        let b = &self.r.bounds;
        format!(
            "\nBounds: loops unwound up to {} times, {} elements behind each pointer parameter, {} answers per outside \
             function per version. \"Same\" holds within these bounds; \"bounded\" marks a function where one was \
             reached, so paths past it were not explored.\n",
            number(b.unwind.into()),
            number(b.buf_len.into()),
            number(b.max_calls.into())
        )
    }

    fn end(&self) -> String {
        let mut s = String::from("\n<details><summary>What \"same\" does not cover</summary>\n\n");
        for limit in &self.r.limits {
            let is_own = LIMITS.contains(&limit.as_str());
            let _ = writeln!(s, "- {}", if is_own { own_words(limit) } else { self.code(limit) });
        }
        let t = &self.r.tools;
        let (shipm, cbmc, cc) = (self.code(&t.shipm), self.code(&t.cbmc), self.code(&t.cc));
        let _ = writeln!(s, "\nshipm {shipm}, CBMC {cbmc}, {cc}.\n</details>");
        s
    }

    /// Every entry, the most serious first.
    fn entries(&self) -> Vec<Entry> {
        let r = self.r;
        let mut entries: Vec<Entry> = Vec::new();
        self.cut.set(false);
        for (section, word) in ORDER.iter().copied().enumerate() {
            // What the last entry says of its functions, in which file, and the
            // fewest real runs behind one of them.
            let mut last: Option<(&str, String, Vec<String>, Option<u32>)> = None;
            for f in r.functions.iter().filter(|f| outcome_word(&f.outcome) == word) {
                let says = self.says(f, "");
                let runs = |least: Option<u32>, count: usize| least.map(|n| real_runs(n, count)).unwrap_or_default();
                let name = self.code(&f.name);
                let is_finding = !matches!(f.outcome, Outcome::Same { .. } | Outcome::Unknown { .. });
                match (&mut last, entries.last_mut()) {
                    (Some((path, said, names, least)), Some(entry))
                        if !is_finding && *path == f.path && *said == says && names.len() < TOGETHER =>
                    {
                        names.push(name);
                        *least = (*least).min(f.real_runs);
                        let says = self.says(f, &runs(*least, names.len()));
                        entry.line = format!("{} in {}{says}", names.join(", "), self.code(path));
                        entry.count += 1;
                        entry.cut |= self.cut.take();
                    }
                    _ => {
                        let line = format!("{name} in {}{}", self.code(&f.path), self.says(f, &runs(f.real_runs, 1)));
                        let details = self.details(f);
                        entries.push(Entry { section, line, details, word, count: 1, cut: self.cut.take() });
                        last = Some((&f.path, says, vec![name], f.real_runs));
                    }
                }
            }
        }
        let mut other = |section: usize, word: &'static str, line: String, count: usize| {
            entries.push(Entry { section, line, details: String::new(), word, count, cut: self.cut.take() });
        };
        let (unchecked, not_compared) = (ORDER.len(), ORDER.len() + 1);
        // Files with one reason share a line, where the first of them stands.
        let mut shared: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut lines: HashMap<&str, usize> = HashMap::new();
        for f in r.unchecked_files.iter().filter(|f| FileKind::of(f) != FileKind::Other) {
            match lines.get(f.reason.as_str()) {
                Some(&line) if shared[line].1.len() < TOGETHER => shared[line].1.push(&f.path),
                _ => {
                    lines.insert(&f.reason, shared.len());
                    shared.push((&f.reason, vec![&f.path]));
                }
            }
        }
        for (reason, paths) in shared {
            let names: Vec<String> = paths.iter().map(|path| self.code(path)).collect();
            let line = format!("{}: {}.", names.join(", "), self.reason(reason));
            other(unchecked, "of the files not fully checked", line, paths.len());
        }
        for path in &r.unchecked_headers {
            let line =
                format!("{}: a changed header, not checked (shipm compares functions in `.c` files)", self.code(path));
            other(not_compared, "of the changed headers", line, 1);
        }
        let named = |f: &FunctionRef, what: &str| format!("{} in {}: {what}", self.code(&f.name), self.code(&f.path));
        for f in &r.added {
            other(not_compared, "added", named(f, "added"), 1);
        }
        for f in &r.removed {
            other(not_compared, "removed", named(f, "removed"), 1);
        }
        entries
    }

    /// How many changed files shipm does not read as C, and the names of `named`.
    fn others(&self, named: usize) -> String {
        let files: Vec<&UncheckedFile> =
            self.r.unchecked_files.iter().filter(|f| FileKind::of(f) == FileKind::Other).collect();
        let mut names: Vec<String> = files.iter().take(named).map(|f| self.code(&f.path)).collect();
        if files.len() > named {
            names.push(format!("{} more", files.len() - named));
        }
        match files.len() {
            0 => String::new(),
            1 => format!("\n1 other file changed, which shipm does not read as C: {}.\n", names[0]),
            n => format!("\n{n} other files changed, which shipm does not read as C: {}.\n", and(&names)),
        }
    }

    /// What the report says of a function, after its name and its file. For
    /// one that is the same, `runs` says how many real runs stand behind it.
    fn says(&self, f: &FunctionReceipt, runs: &str) -> String {
        let o = &f.outcome;
        let on = match self.arguments(f, o.inputs()) {
            args if args.is_empty() => String::new(),
            args => format!(" for {args}"),
        };
        let said = match o {
            Outcome::NewCrash { sanitizer, .. } => {
                format!(": the new version {}{on}; {}.", self.fails(sanitizer), self.other_version(f, true))
            }
            Outcome::Changed { checks, old_crashes: true, new_return_hex, .. } => {
                let after = match new_return_hex {
                    Some(hex) => format!("the new version returns {}", self.returned(f, hex)),
                    None => self.other_version(f, false),
                };
                let why = checks.first().map_or("", String::as_str);
                format!(": a fix. The old version {}{on}; {after}.", self.fails(why))
            }
            Outcome::Changed { checks, differences, .. } => {
                format!(": {}{on}{}.", self.differ(checks), self.both_values(f, differences))
            }
            Outcome::Conditional { checks, differences, .. } => match checks.as_slice() {
                // A crash has the sanitizer's words where a difference has
                // the names of checks.
                [stopped] if !stopped.starts_with("shipm.") => {
                    let fails = self.fails(stopped);
                    match ended(differences) {
                        Some((RETURNED, _)) => format!(
                            ": the new version {fails}{on} with the stand-ins' answers; {}.",
                            self.other_version(f, true)
                        ),
                        Some((_, RETURNED)) => format!(
                            ": a fix. The old version {fails}{on} with the stand-ins' answers; {}.",
                            self.other_version(f, false)
                        ),
                        _ => match self.one_hangs(f) {
                            Some(both) => format!(": {both}{on} with the stand-ins' answers."),
                            None => {
                                format!(": both versions stop{on} with the stand-ins' answers; the new one {fails}.")
                            }
                        },
                    }
                }
                _ => format!(
                    ": {}{on} with the stand-ins' answers{}.",
                    self.differ(checks),
                    self.both_values(f, differences)
                ),
            },
            // The harness may have passed an input no real caller does (an
            // index it leaves free): say the change keeps it, not that both
            // are wrong. And not that nothing differs there: each replay
            // stops at its failure, so a change that shows only after it (a
            // sum that wraps around, and a new test for the wrapped number)
            // was not looked at.
            Outcome::BothMisbehave { sanitizer, reason, .. } => {
                // The runs had the stand-ins' answers too, and may fail on
                // one of those: `ask() + 1` when `ask()` gives the largest int.
                let answered = o.inputs().iter().any(|i| i.name.starts_with("shipm_rets_"));
                let (with, and) = match answered {
                    true => (" with the stand-ins' answers", " and the outside code can answer so"),
                    false => ("", ""),
                };
                let (what, so) = match self.told_apart(f) {
                    Some(each) => (each, "one failure is not compared with another"),
                    None => (format!("both versions fail {}", self.code(sanitizer)), AFTER_IT),
                };
                format!(
                    ": {what}{on}{with}; {so}, and it matters only if a caller can pass this input{and}.{}",
                    reason.as_ref().map(|why| format!(" Beyond that, {}.", self.beyond(f, why))).unwrap_or_default()
                )
            }
            Outcome::Unknown { reason } => format!(": {}.", self.unknown(f, reason)),
            Outcome::Same { bounded, reason } => {
                let mut notes = Vec::new();
                notes.extend(bounded.then(|| "bounded".to_string()));
                notes.extend((!runs.is_empty()).then(|| runs.to_string()));
                notes.extend(reason.as_ref().map(|why| self.reason(why)));
                let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
                match f.unreached_lines.as_deref() {
                    Some([]) => notes,
                    Some(lines) => format!(
                        "{notes}: the bounds never reach code on {}, so what it does was not compared.",
                        self.line_list(lines)
                    ),
                    None => format!("{notes}: whether the bounds reach the changed lines is not known."),
                }
            }
        };
        said + &self.chosen_globals(f, o.inputs())
    }

    /// "line 5", "lines 5, 7 to 9 and 12".
    fn line_list(&self, lines: &[u32]) -> String {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for &line in lines {
            match runs.last_mut() {
                Some((_, last)) if last.checked_add(1) == Some(line) => *last = line,
                _ => runs.push((line, line)),
            }
        }
        let number = |line: &u32| number((*line).into());
        let mut words: Vec<String> = runs
            .iter()
            .take(ELEMENTS)
            .map(|(first, last)| match first == last {
                true => number(first),
                false => format!("{} to {}", number(first), number(last)),
            })
            .collect();
        if runs.len() > ELEMENTS {
            self.cut.set(true);
            words.push(format!("{} more", runs.len() - ELEMENTS));
        }
        format!("{} {}", if lines.len() == 1 { "line" } else { "lines" }, and(&words))
    }

    /// What the version that a crash is not about did on the same input: the
    /// old one, or the new one.
    fn other_version(&self, f: &FunctionReceipt, old: bool) -> String {
        let pick = |d: &'_ Difference| if old { d.old.clone() } else { d.new.clone() };
        let who = if old { "the old version" } else { "the new version" };
        let differences = f.outcome.differences();
        let end = differences.iter().find(|d| d.check == END).map(pick);
        let value = differences.iter().find(|d| d.check == "shipm.return").map(pick);
        match (end.as_deref(), value) {
            (Some(RETURNED), Some(hex)) if !hex.is_empty() => format!("{who} returns {}", self.returned(f, &hex)),
            (Some(RETURNED) | None, _) => format!("{who} does not"),
            (Some(stopped), _) => format!("{who} {}", self.fails(stopped)),
        }
    }

    /// The values the model checker chose for file-scope variables. It takes
    /// any that fit the type, and a reviewer has to know that a finding may
    /// start where the program never is.
    fn chosen_globals(&self, f: &FunctionReceipt, inputs: &[InputValue]) -> String {
        let chosen: Vec<(&str, &InputValue)> =
            inputs.iter().filter_map(|i| Some((i.name.strip_prefix("shipm_init_")?, i))).collect();
        if chosen.is_empty() {
            return String::new();
        }
        let mut named: Vec<String> = chosen
            .iter()
            .take(VALUES)
            .map(|(name, i)| {
                self.code(&format!("{name} = {}", self.value(&self.shape_of_input(f, &i.name), &i.bytes_hex)))
            })
            .collect();
        if chosen.len() > VALUES {
            named.push(format!("{} more", chosen.len() - VALUES));
        }
        let them = if chosen.len() == 1 { "a value" } else { "values" };
        format!(" It starts from {}, {them} shipm chose and the program may never have.", and(&named))
    }

    /// Every input, and each result that differs whose values the entry does
    /// not give in full.
    fn details(&self, f: &FunctionReceipt) -> String {
        let mut items: Vec<String> = Vec::new();
        // The order the copies ran in is the harness's, not the function's.
        for input in f.outcome.inputs().iter().filter(|i| i.name != "shipm_new_first") {
            items.push(self.input(f, input));
        }
        for (k, d) in f.outcome.differences().iter().enumerate() {
            let is_told = match ended(f.outcome.differences()) {
                // Of two versions that both stopped, the entry quotes one.
                Some((old, new)) => old == RETURNED || new == RETURNED,
                None if ["shipm.cursor.", "shipm.text."].iter().any(|p| d.check.starts_with(p)) => k < VALUES,
                None => k < VALUES && d.check != "shipm.calls" && !self.shape_of_result(f, &d.check).many,
            };
            if !is_told {
                items.push(self.whole_values(f, d));
            }
        }
        if items.is_empty() {
            return String::new();
        }
        let mut s = format!("{} in {}:\n\n", self.code(&f.name), self.code(&f.path));
        for (k, item) in items.iter().enumerate() {
            if s.len() + item.len() > DETAIL_CHARS {
                self.cut.set(true);
                let _ = writeln!(s, "- {} more", items.len() - k);
                break;
            }
            let _ = writeln!(s, "- {item}");
        }
        s.push('\n');
        s
    }

    /// A result with all that the receipt holds of both values.
    fn whole_values(&self, f: &FunctionReceipt, d: &Difference) -> String {
        let after = if is_memory(&d.check) { " after the call" } else { "" };
        let what = format!("{}{after}", self.result_name(&d.check));
        let shape = self.shape_of_result(f, &d.check);
        let value = |text: &str| match d.check.as_str() {
            _ if text.is_empty() => "nothing".to_string(),
            END if text == RETURNED || is_hang(text) => text.to_string(),
            END => self.code(text),
            "shipm.calls" => self.code_list(&calls(text).iter().map(|c| self.call(f, c)).collect::<Vec<_>>()),
            check if check.starts_with("shipm.cursor.") => self.code(&stop(&shape, text)),
            check if check.starts_with("shipm.text.") => self.code(&value::text(text)),
            _ => self.code(&self.value(&shape, text)),
        };
        let from = match &d.part {
            Some(Part { offset, size }) if d.check == "shipm.calls" => {
                format!(", after {} of {} calls", number(*offset), number(*size))
            }
            Some(Part { offset, size }) => format!(", from byte {} of {}", number(*offset), number(*size)),
            None => String::new(),
        };
        format!("{what}{from}: {} in the old version, {} in the new one", value(&d.old), value(&d.new))
    }

    /// `items` in code spans, as many as [`ELEMENTS`].
    fn code_list(&self, items: &[String]) -> String {
        let mut shown: Vec<String> = items.iter().take(ELEMENTS).map(|c| self.code(c)).collect();
        if items.len() > ELEMENTS {
            self.cut.set(true);
            shown.push(format!("{} more", items.len() - ELEMENTS));
        }
        shown.join(", ")
    }

    /// `: ` and both values of the first few results that differ: a number
    /// itself, and of a buffer the first element that differs.
    fn both_values(&self, f: &FunctionReceipt, differences: &[Difference]) -> String {
        let mut said: Vec<String> = differences.iter().take(VALUES).map(|d| self.two_values(f, d)).collect();
        if differences.len() > VALUES {
            said.push(format!("{} more", differences.len() - VALUES));
        }
        if said.is_empty() {
            return String::new();
        }
        format!(": {}", said.join("; "))
    }

    fn two_values(&self, f: &FunctionReceipt, d: &Difference) -> String {
        if d.check == "shipm.calls" {
            return self.first_call(f, d);
        }
        if d.check == END {
            return format!("the old version {}, the new one {}", self.fails(&d.old), self.fails(&d.new));
        }
        let shape = self.shape_of_result(f, &d.check);
        // A program that ends well without a result it should have reported
        // is the pull request's doing.
        let or_nothing = |hex: &str, text: &dyn Fn(&str) -> String| match hex {
            "" => "nothing".to_string(),
            _ => self.code(&text(hex)),
        };
        let two = |what: String, text: &dyn Fn(&str) -> String| {
            let (old, new) = (or_nothing(&d.old, text), or_nothing(&d.new, text));
            format!("{what} {old} in the old version, {new} in the new one")
        };
        let value = |hex: &str| self.value(&shape, hex);
        let name = d.check.splitn(3, '.').nth(2).unwrap_or_default();
        let during = during(&d.check);
        if let Some((_, how)) = during.and_then(|(_, name)| handed_to_an_end(name)) {
            let number = |hex: &str| {
                let c_type = if hex.len() == 8 { "float" } else { "double" };
                self.value(&Shape::of(c_type, ""), hex)
            };
            let read: &dyn Fn(&str) -> String = match how {
                Handed::Text => &text,
                Handed::Memory => &memory,
                Handed::Fraction => &number,
            };
            return two(format!("{} is", self.result_name(&d.check)), read);
        }
        if during.is_some_and(|(_, name)| name.starts_with(AT)) {
            return two(format!("{} is", self.result_name(&d.check)), &place_in_buffer);
        }
        let name = during.map_or(name, |(_, seen)| seen.strip_prefix(BEHIND).unwrap_or(seen));
        if d.check == "shipm.return" {
            let (old, new) = (or_nothing(&d.old, &value), or_nothing(&d.new, &value));
            return format!("the old version returns {old}, the new one {new}");
        }
        if d.check.starts_with("shipm.cursor.") {
            return two(format!("{} stops at", self.code(name)), &|hex| stop(&shape, hex));
        }
        if d.check.starts_with("shipm.text.") {
            return two(format!("{} points to", self.code(name)), &text);
        }
        match self.first_element(&shape, d) {
            Some((k, old, new)) => {
                let what = match shape.rows {
                    true => format!("element {} of {}", number(k), self.code(name)),
                    false => self.code(&format!("{name}[{k}]")),
                };
                format!("{what} is {} in the old version, {} in the new one", self.code(&old), self.code(&new))
            }
            None if during.is_some() => two(format!("{} is", self.code(name)), &value),
            None => two(format!("{} ends as", self.code(name)), &value),
        }
    }

    /// The first element in which two arrays differ: its number and both
    /// values. `None` when the value is no array or cannot be told into
    /// elements.
    fn first_element(&self, shape: &Shape, d: &Difference) -> Option<(u64, String, String)> {
        let (old, new) = (hex::decode(&d.old).ok()?, hex::decode(&d.new).ok()?);
        let (offset, size) = d.part.map_or((0, old.len() as u64), |p| (p.offset, p.size));
        let width = shape.width(size).filter(|_| shape.many)?;
        if old.len() != new.len() || old.len() % width != 0 {
            return None;
        }
        let k = old.chunks(width).zip(new.chunks(width)).position(|(a, b)| a != b)?;
        let element = |bytes: &[u8]| shape.element(&bytes[k * width..(k + 1) * width]);
        Some(((offset / width as u64).saturating_add(k as u64), element(&old), element(&new)))
    }

    /// The first call in which two versions differ.
    fn first_call(&self, f: &FunctionReceipt, d: &Difference) -> String {
        let (old, new) = (calls(&d.old), calls(&d.new));
        let k = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let at = d.part.map_or(0, |p| p.offset).saturating_add(k as u64 + 1);
        let call = |calls: &[&str]| calls.get(k).map_or("missing".into(), |c| self.code(&self.call(f, c)));
        format!("call {} is {} in the old version, {} in the new one", number(at), call(&old), call(&new))
    }

    /// `ext(05000000)`, as a receipt has it, with its arguments read as what
    /// they are: `ext(5)`.
    fn call(&self, f: &FunctionReceipt, call: &str) -> String {
        let read = || {
            let (name, args) = call.strip_suffix(')')?.split_once('(')?;
            let types = &f.stand_in_types.get(name)?.arguments;
            // Text that could not be read has no digits, and is an argument.
            let is_none = args.is_empty() && *types != [TEXT];
            let args: Vec<&str> = if is_none { Vec::new() } else { args.split(", ").collect() };
            let args = args.iter().enumerate().map(|(k, hex)| match types.get(k) {
                Some(t) if t == TEXT => text(hex),
                Some(t) if t == MEMORY => memory(hex),
                Some(t) => self.value(&Shape::of(t, ""), hex),
                None => format!("0x{hex}"),
            });
            Some(format!("{name}({})", args.collect::<Vec<_>>().join(", ")))
        };
        read().unwrap_or_else(|| call.to_string())
    }

    /// What a version did instead of returning: "fails `check`", "stops in
    /// `die()`" for a call that ends the program (`exit(1)`, or a function
    /// declared not to return), or "is still running after 10 s".
    fn fails(&self, why: &str) -> String {
        if is_hang(why) {
            return format!("is {why}");
        }
        let is_exit = |e: &Ending| {
            let status = why.strip_prefix(e.name).and_then(|s| s.strip_prefix('(')?.strip_suffix(')'));
            e.status && status.is_some_and(|s| s.parse::<i32>().is_ok())
        };
        let is_call = why.strip_suffix(')').and_then(|w| w.split_once('(')).is_some_and(|(name, numbers)| {
            name != "assert" && !name.contains(' ') && numbers.bytes().all(|b| b.is_ascii_digit() || b"-,".contains(&b))
        });
        let stops = is_call || ENDINGS.iter().any(is_exit);
        format!("{} {}", if stops { "stops in" } else { "fails" }, self.code(why))
    }

    /// What each version did, when both went wrong and one of them never
    /// ended: one word for both would be wrong for one.
    fn one_hangs(&self, f: &FunctionReceipt) -> Option<String> {
        let (old, new) = ended(f.outcome.differences()).filter(|(old, new)| is_hang(old) || is_hang(new))?;
        (old != RETURNED && new != RETURNED)
            .then(|| format!("the old version {} and the new one {}", self.fails(old), self.fails(new)))
    }

    /// What each version did, when both went wrong and not in one way. One
    /// word for both would say of a failure only the new version has that
    /// the old one had it too. Two failures are one when their words differ
    /// in the place alone, which every edit moves.
    fn told_apart(&self, f: &FunctionReceipt) -> Option<String> {
        let (old, new) = ended(f.outcome.differences())?;
        let alike = !is_hang(old) && !is_hang(new) && without_place(old) == without_place(new);
        (old != RETURNED && new != RETURNED && !alike)
            .then(|| format!("the old version {} and the new one {}", self.fails(old), self.fails(new)))
    }

    /// "the return value differs", "the buffer behind buf and the global
    /// count differ".
    fn differ(&self, checks: &[String]) -> String {
        let mut words: Vec<String> = checks.iter().take(NAMED).map(|c| self.result_name(c)).collect();
        if checks.len() > NAMED {
            self.cut.set(true);
            words.push(format!("{} more", checks.len() - NAMED));
        }
        match words.len() {
            0 => "the result differs".to_string(),
            1 if checks[0] != "shipm.calls" => format!("{} differs", words[0]),
            _ => format!("{} differ", and(&words)),
        }
    }

    /// The result a check is about, in words.
    fn result_name(&self, check: &str) -> String {
        if check == "shipm.return" {
            "the return value".to_string()
        } else if check == "shipm.calls" {
            "the calls to outside code".to_string()
        } else if check == END {
            "how the run ends".to_string()
        } else if let Some(p) = check.strip_prefix("shipm.param.") {
            format!("the buffer behind {}", self.code(p))
        } else if let Some(p) = check.strip_prefix("shipm.cursor.") {
            format!("where {} stops", self.code(p))
        } else if let Some(p) = check.strip_prefix("shipm.text.") {
            format!("the text {} points to", self.code(p))
        } else if let Some(g) = check.strip_prefix("shipm.global.") {
            format!("the global {}", self.code(g))
        } else if let Some((callee, (k, _))) = during(check).and_then(|(c, g)| Some((c, handed_to_an_end(g)?))) {
            format!("argument {k} of {}", self.code(&format!("{callee}()")))
        } else if let Some((callee, p)) = during(check).and_then(|(c, g)| Some((c, g.strip_prefix(BEHIND)?))) {
            format!("the buffer behind {} during a call to {}", self.code(p), self.code(&format!("{callee}()")))
        } else if let Some((callee, p)) = during(check).and_then(|(c, g)| Some((c, g.strip_prefix(AT)?))) {
            format!("where {} points during a call to {}", self.code(p), self.code(&format!("{callee}()")))
        } else if let Some((callee, g)) = during(check) {
            format!("the global {} during a call to {}", self.code(g), self.code(&format!("{callee}()")))
        } else {
            self.code(check)
        }
    }

    /// The scalar arguments of a counterexample, as a call would write them:
    /// `i = 8, n = -1`.
    fn arguments(&self, f: &FunctionReceipt, inputs: &[InputValue]) -> String {
        let all: Vec<&InputValue> = inputs.iter().filter(|i| is_argument(&i.name)).collect();
        let mut args: Vec<String> = all.iter().take(NAMED).map(|i| self.assignment(f, i)).collect();
        if all.len() > NAMED {
            args.push(format!("{} more", all.len() - NAMED));
        }
        args.join(", ")
    }

    /// `i = 8` in one code span.
    fn assignment(&self, f: &FunctionReceipt, input: &InputValue) -> String {
        self.code(&format!("{} = {}", own_name(f, &input.name), self.input_text(f, input)))
    }

    /// What a harness input stands for, in the function's own words.
    fn label(&self, f: &FunctionReceipt, name: &str) -> String {
        let own = own_name(f, name);
        if name.starts_with("shipm_buf_") && own != name {
            format!("the buffer behind {}", self.code(&own))
        } else if name.starts_with("shipm_init_") {
            format!("{} at the start", self.code(&own))
        } else if name.starts_with("shipm_rets_") {
            format!("answers of {}", self.code(&format!("{own}()")))
        } else {
            self.code(&own)
        }
    }

    /// An input and its value: `i = 8`, or in words what it is when it is no
    /// argument of the call.
    fn input(&self, f: &FunctionReceipt, input: &InputValue) -> String {
        if is_argument(&input.name) {
            return self.assignment(f, input);
        }
        format!("{} = {}", self.label(f, &input.name), self.code(&self.input_text(f, input)))
    }

    fn input_text(&self, f: &FunctionReceipt, input: &InputValue) -> String {
        if input.name.starts_with("shipm_end_") {
            return match decode(&input.bytes_hex, "unsigned int").as_str() {
                "0" => "buffer start".to_string(),
                elements => format!("buffer start + {elements}"),
            };
        }
        self.value(&self.shape_of_input(f, &input.name), &input.bytes_hex)
    }

    fn returned(&self, f: &FunctionReceipt, hex: &str) -> String {
        self.code(&self.value(&Shape::of(&f.return_type, &f.return_base_type), hex))
    }

    /// What the search behind a crash both versions share came to. Why it
    /// settled nothing is a reason as an `unknown` has one.
    fn beyond(&self, f: &FunctionReceipt, reason: &str) -> String {
        match reason.strip_prefix(UNSETTLED) {
            Some(why) => format!("{UNSETTLED}{}", self.unknown(f, why)),
            None => self.reason(reason),
        }
    }

    /// The reason of an `unknown`. One that names the input that did not
    /// replay has the harness's names and bytes in it, as the receipt does;
    /// here they read as the arguments they are.
    fn unknown(&self, f: &FunctionReceipt, reason: &str) -> String {
        const NOT_REPRODUCED: &str = "not reproduced: ";
        let Some(rest) = reason.strip_prefix(NOT_REPRODUCED) else { return self.reason(reason) };
        let (inputs, after) = rest.split_once("; ").map_or((rest, None), |(inputs, after)| (inputs, Some(after)));
        let mut words = Vec::new();
        for part in inputs.split(", ").take(ELEMENTS) {
            let (name, bytes_hex) = match part.split_once(" = ") {
                Some(("shipm_new_first", _)) => continue,
                Some((name, hex)) if name.starts_with("shipm_") => (name, hex),
                _ => {
                    words.push(self.reason(part));
                    continue;
                }
            };
            // A long value has only its start here.
            words.push(match bytes_hex.strip_suffix("...") {
                Some(start) => format!("{} starts with {}", self.label(f, name), self.code(&format!("0x{start}"))),
                None => self.input(f, &InputValue { name: name.into(), bytes_hex: bytes_hex.into() }),
            });
        }
        let after = after.map_or(String::new(), |after| format!("; {}", self.reason(after)));
        format!("{NOT_REPRODUCED}{}{after}", words.join(", "))
    }

    fn shape_of_input(&self, f: &FunctionReceipt, name: &str) -> Shape {
        let parameter = |k: &str| k.parse::<usize>().ok().and_then(|k| f.parameters.get(k));
        let shape = if let Some(k) = name.strip_prefix("shipm_in_") {
            parameter(k).map(|p| Shape::of(&p.c_type, &p.base_type))
        } else if let Some(k) = name.strip_prefix("shipm_buf_") {
            parameter(k).map(|p| self.buffer(p))
        } else if let Some(g) = name.strip_prefix("shipm_init_") {
            f.globals.iter().find(|p| p.name == g).map(global)
        } else if let Some(callee) = name.strip_prefix("shipm_rets_") {
            let types = f.stand_in_types.get(callee);
            types.map(|t| Shape { many: true, count: Some(self.r.bounds.max_calls), ..Shape::of(&t.answer, "") })
        } else {
            None
        };
        shape.unwrap_or_default()
    }

    fn shape_of_result(&self, f: &FunctionReceipt, check: &str) -> Shape {
        // As the harness names a parameter that has no name.
        let labelled = |label: &str| {
            let found = f.parameters.iter().enumerate().find(|(k, p)| {
                if p.name.is_empty() {
                    label.strip_prefix('p') == Some(k.to_string().as_str())
                } else {
                    p.name == label
                }
            });
            found.map(|(_, p)| self.buffer(p))
        };
        let shape = if let Some(p) = during(check).and_then(|(_, g)| g.strip_prefix(BEHIND)) {
            labelled(p)
        } else if check == "shipm.return" {
            Some(Shape::of(&f.return_type, &f.return_base_type))
        } else if let Some(g) = check.strip_prefix("shipm.global.").or(during(check).map(|(_, g)| g)) {
            f.globals.iter().find(|p| p.name == g).map(global)
        } else {
            check.strip_prefix("shipm.param.").or(check.strip_prefix("shipm.cursor.")).and_then(labelled)
        };
        shape.unwrap_or_default()
    }

    /// The buffer behind a pointer parameter.
    fn buffer(&self, p: &Parameter) -> Shape {
        Shape { many: true, count: Some(self.r.bounds.buf_len), ..Shape::of(&p.c_type, &p.base_type) }
    }

    /// A value from its bytes, read as `shape` says; the bytes themselves
    /// when that does not say how.
    fn value(&self, shape: &Shape, hex: &str) -> String {
        if !shape.many {
            return match shape.number.is_empty() {
                true => self.bytes(hex),
                false => decode(hex, &shape.number),
            };
        }
        let Ok(bytes) = hex::decode(hex) else { return format!("0x{hex}") };
        let Some(width) = shape.width(bytes.len() as u64).filter(|w| bytes.len() % w == 0) else {
            return self.bytes(hex);
        };
        let all = bytes.len() / width;
        let shown = &bytes[..width * all.min(ELEMENTS)];
        let more = if all > ELEMENTS { format!(", ... ({all} in all)") } else { String::new() };
        self.cut.set(self.cut.get() || all > ELEMENTS);
        if shape.number == "char" {
            return format!("{}{more}", string(shown));
        }
        let elements: Vec<String> = shown.chunks(width).map(|e| shape.element(e)).collect();
        format!("{{{}{more}}}", elements.join(", "))
    }

    /// Bytes that nothing says how to read.
    fn bytes(&self, hex: &str) -> String {
        const DIGITS: usize = 4 * ELEMENTS;
        match hex.char_indices().nth(DIGITS) {
            Some((end, _)) => {
                self.cut.set(true);
                format!("0x{}... ({} bytes in all)", &hex[..end], hex.len() / 2)
            }
            None => format!("0x{hex}"),
        }
    }

    /// `text` as it is when it is short, else its start.
    fn short_text(&self, text: &str) -> String {
        match text.char_indices().nth(TEXT_CHARS) {
            Some((end, _)) => {
                self.cut.set(true);
                format!("{}…", &text[..end])
            }
            None => text.to_string(),
        }
    }

    /// A reason, with all but shipm's own words quoted.
    fn reason(&self, text: &str) -> String {
        match text.len() > REASON_BYTES {
            true => self.code(text),
            false => reason::reason(text, &|quoted| self.code(quoted)),
        }
    }

    /// See [`code`].
    fn code(&self, text: &str) -> String {
        code(&self.short_text(text))
    }
}

/// How two runs ended, when that differs.
fn ended(differences: &[Difference]) -> Option<(&str, &str)> {
    differences.iter().find(|d| d.check == END).map(|d| (d.old.as_str(), d.new.as_str()))
}

/// A failure's words without its place: `(src/a.c:7)` at the end, as
/// [`crate::replay::ReplayRun::located`] writes it.
fn without_place(end: &str) -> &str {
    end.strip_suffix(')').and_then(|rest| rest.rsplit_once(" (")).map_or(end, |(what, _)| what)
}

/// Whether `end` says that a version never ended, in [`crate::replay::ended`]'s
/// words. A receipt from outside can hold any, so the number is read.
fn is_hang(end: &str) -> bool {
    let seconds = end.strip_prefix("still running after ").and_then(|rest| rest.strip_suffix(" s"));
    seconds.is_some_and(reason::is_number)
}

/// Whether a harness input is an argument of the call itself.
fn is_argument(name: &str) -> bool {
    name.starts_with("shipm_in_") || name.starts_with("shipm_end_")
}

/// The outside function and the global variable of a check on what the one
/// could see in the other: `shipm.during.flash.unlocked`.
fn during(check: &str) -> Option<(&str, &str)> {
    check.strip_prefix("shipm.during.")?.split_once('.')
}

/// What a call that does not return is handed, by the end of its name.
enum Handed {
    Text,
    Memory,
    Fraction,
}

/// For the name of what a call that does not return is handed (`1` for text,
/// `1m` for what leads elsewhere, `1d` for a number with a fraction): which
/// argument it is, and what.
fn handed_to_an_end(name: &str) -> Option<(u32, Handed)> {
    let (number, how) = match name.as_bytes().last()? {
        b'm' => (&name[..name.len() - 1], Handed::Memory),
        b'd' => (&name[..name.len() - 1], Handed::Fraction),
        _ => (name, Handed::Text),
    };
    Some((number.parse().ok()?, how))
}

/// Where a cursor is while outside code runs, from the bytes of the offset.
fn place_in_buffer(hex: &str) -> String {
    let bytes = hex::decode(hex).ok().and_then(|b| <[u8; 8]>::try_from(b).ok());
    match bytes.map(i64::from_le_bytes) {
        Some(-2) => "null".into(),
        Some(at) if at >= 0 => format!("byte {at}"),
        Some(-1) => "outside its buffer".into(),
        _ => format!("0x{hex}"),
    }
}

/// What an argument leads to (see [`MEMORY`]), from its bytes: `&table+4`,
/// `null`, `{01 00}` or `&table {01 00}`.
fn memory(hex: &str) -> String {
    let read = || {
        let bytes = hex::decode(hex).ok()?;
        let colon = bytes.iter().position(|b| *b == b':')?;
        let place = std::str::from_utf8(&bytes[..colon]).ok()?;
        // The program under check wrote it.
        let place = place.chars().all(|c| c.is_ascii_graphic() || c == ' ').then(|| place.to_string())?;
        let there: Vec<String> = bytes[colon + 1..].iter().map(|b| format!("{b:02x}")).collect();
        let there = if there.is_empty() { None } else { Some(format!("{{{}}}", there.join(" "))) };
        let said: Vec<String> = (!place.is_empty()).then_some(place).into_iter().chain(there).collect();
        Some(if said.is_empty() { "a place that cannot be read".to_string() } else { said.join(" ") })
    };
    read().unwrap_or_else(|| format!("0x{hex}"))
}

/// Whether a check is about memory that also has a value before the call.
fn is_memory(check: &str) -> bool {
    check.starts_with("shipm.param.") || check.starts_with("shipm.global.")
}

/// The calls in a receipt's list of them: `ext(05000000), log_it()`.
fn calls(list: &str) -> Vec<&str> {
    list.split_inclusive("), ").map(|call| call.trim_end_matches(", ")).collect()
}

/// `text` in a list: `a`, `a and b`, `a, b and c`.
fn and(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The parameter, global variable or function that a harness input is about,
/// by the name the project gave it.
fn own_name(f: &FunctionReceipt, name: &str) -> String {
    let numbered = ["shipm_in_", "shipm_buf_", "shipm_end_"].iter().find_map(|p| name.strip_prefix(p));
    if let Some(k) = numbered.and_then(|k| k.parse::<usize>().ok()) {
        return match f.parameters.get(k) {
            Some(p) if p.name.is_empty() => format!("parameter {k}"),
            Some(p) => p.name.clone(),
            None => name.to_string(),
        };
    }
    let named = ["shipm_init_", "shipm_rets_"].iter().find_map(|p| name.strip_prefix(p));
    named.unwrap_or(name).to_string()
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

fn short(sha: &str) -> &str {
    sha.char_indices().nth(12).map_or(sha, |(end, _)| &sha[..end])
}

/// What was run of each of `count` functions that are the same: both
/// versions, on `least` inputs or more.
fn real_runs(least: u32, count: usize) -> String {
    match (count, least) {
        (1, 1) => "both versions ran on 1 input".into(),
        (1, n) => format!("both versions ran on {} inputs", number(n.into())),
        (_, n) => {
            format!("both versions of each ran on at least {} input{}", number(n.into()), if n == 1 { "" } else { "s" })
        }
    }
}
