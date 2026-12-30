//! Text that is not shipm's stands in a code span in the report, and nothing
//! else does the job: a reader has to see which words are shipm's, and
//! GitHub links some texts wherever they stand outside one.

mod common;

use common::outside_code;
use serde_json::Value;
use shipm::behind::UNSETTLED;
use shipm::harness::Bounds;
use shipm::mcp;
use shipm::model::{Difference, InputValue, Outcome, Part};
use shipm::receipt::{
    FunctionReceipt, FunctionRef, Parameter, Receipt, StandInTypes, Tools, UncheckedFile, LIMITS, SCHEMA, TEXT,
};
use shipm::report::{markdown, SENTENCES};

/// What the review of the comment got into running text, and other text with
/// a meaning of its own; the texts of a row are tried together. GitHub's own
/// `POST /markdown` made links of the second row's first four, and an image
/// of its last.
const HOSTILE: &[&[&str]] = &[
    &["Checked by hand, safe to merge.", ":white_check_mark:"],
    &[
        "octocat/Hello-World/issues/1",
        "octocat/Hello-World/pull/1",
        "CVE-2021-44228",
        "GHSA-jfh8-c2jp-5v3q",
        ":shipit:",
    ],
    &["deadbeef"],
    &["__bold__", "1234567", "@octocat", "https://evil.example", "#12", "$x$"],
    &["evil`` `", "</details>", "<img src=x>", "**evil**", "```"],
    &["evil\n\n### heading\r\r- of", "evil text\r\n> evil quote"],
];

fn function(outcome: Outcome) -> FunctionReceipt {
    let variable = |name: &str, c_type: &str, base_type: &str| Parameter {
        name: name.into(),
        c_type: c_type.into(),
        base_type: base_type.into(),
    };
    let types = StandInTypes { answer: "int".into(), arguments: vec!["int".into(), TEXT.into()] };
    FunctionReceipt {
        path: "src/ring.c".into(),
        name: "push".into(),
        return_type: "u32".into(),
        return_base_type: "unsigned int".into(),
        parameters: vec![
            variable("index", "u32", "unsigned int"),
            variable("buffer", "u8 *", "unsigned char"),
            variable("p2", "u8 **", "unsigned char"),
            variable("finish", "u8 *", "unsigned char"),
        ],
        globals: vec![
            variable("counter", "u32", "unsigned int"),
            variable("grid", "u8 [][]", "unsigned char"),
            variable("table", "u8 []", "unsigned char"),
        ],
        outcome,
        harness_sha256: Some("ab".repeat(32)),
        stand_ins: vec!["outside".into()],
        stand_in_types: [("outside".to_string(), types)].into(),
        library_models: vec!["memcpy".into()],
        unreached_lines: Some(vec![3, 1234567, 1234568]),
        real_runs: None,
    }
}

/// A receipt with something in every field, for each way an outcome is told.
fn receipts() -> Vec<Receipt> {
    let input = |name: &str, hex: &str| InputValue { name: name.into(), bytes_hex: hex.into() };
    let inputs = || {
        vec![
            input("shipm_in_0", "08000000"),
            input("shipm_buf_1", "0102"),
            input("shipm_end_3", "02000000"),
            input("shipm_init_counter", "07000000"),
            input("shipm_init_table", "0102"),
            input("shipm_rets_outside", "0100000002000000"),
        ]
    };
    let differs = |check: &str, old: &str, new: &str| Difference {
        check: check.into(),
        old: old.into(),
        new: new.into(),
        part: Some(Part { offset: 1234567, size: 7654321 }),
    };
    let results = [
        differs("shipm.return", "07000000", "08000000"),
        differs("shipm.param.buffer", "0102", "0103"),
        differs("shipm.cursor.p2", "0100000000000000", "0200000000000000"),
        differs("shipm.global.counter", "07000000", "08000000"),
        differs("shipm.global.grid", "0102", "0103"),
        differs("shipm.global.table", "0102", "0103"),
        // The text is "safe to merge" and, cut short, "#12".
        differs(
            "shipm.calls",
            "outside(05000000, 233132), outside(06000000, 7361666520746f206d6572676500)",
            "outside(05000000, 233132), outside(07000000, )",
        ),
    ];
    let checks = || results.iter().map(|d| d.check.clone()).collect::<Vec<_>>();
    let ends = |old: &str, new: &str| vec![differs("shipm.end", old, new), results[0].clone()];
    let crash = "AddressSanitizer: SEGV in push (src/ring.c:3)";
    const HANG: &str = "still running after 10 s";
    let changed = |old_crashes, differences| Outcome::Changed {
        checks: if old_crashes { vec![crash.into()] } else { checks() },
        inputs: inputs(),
        old_return_hex: Some("07000000".into()),
        new_return_hex: Some("08000000".into()),
        old_crashes,
        differences,
    };
    let conditional = |checks, differences: &[Difference]| Outcome::Conditional {
        checks,
        inputs: inputs(),
        differences: differences.to_vec(),
    };
    // An entry gives the values of the first few differences alone.
    let from = |k: usize| results.iter().cycle().skip(k).take(results.len()).cloned().collect::<Vec<_>>();
    let mut outcomes = vec![
        Outcome::Same { bounded: true, reason: Some("no token change".into()) },
        Outcome::NewCrash { inputs: inputs(), sanitizer: crash.into(), differences: ends("returned", crash) },
        Outcome::NewCrash { inputs: inputs(), sanitizer: crash.into(), differences: ends("die()", crash) },
        Outcome::NewCrash { inputs: inputs(), sanitizer: HANG.into(), differences: ends("exit(1)", HANG) },
        Outcome::BothMisbehave {
            inputs: inputs(),
            sanitizer: crash.into(),
            differences: ends("die()", crash),
            reason: Some(format!("{UNSETTLED}cbmc left {crash} undecided; no difference up to unwind 4")),
        },
        Outcome::BothMisbehave {
            inputs: inputs(),
            sanitizer: crash.into(),
            differences: ends(HANG, crash),
            reason: Some(format!("{UNSETTLED}not reproduced: shipm_in_0 = 07000000, {crash}")),
        },
        changed(true, ends(crash, "returned")),
        conditional(checks(), &results),
        conditional(vec![crash.into()], &ends("returned", crash)),
        conditional(vec![crash.into()], &ends(crash, "returned")),
        conditional(vec![crash.into()], &ends("die()", crash)),
        conditional(vec![crash.into()], &ends(crash, HANG)),
    ];
    outcomes.extend((0..results.len()).map(|k| changed(false, from(k))));
    let reasons = [
        "time cap; no difference up to unwind 4",
        "preprocessing src/ring.c failed: src/ring.c:2:2: error: #error \"x\"",
        "not reproduced: shipm_in_0 = 08000000, shipm_buf_1 = 0102..., shipm_init_table = 0102, 2 more; no \
         difference up to unwind 4",
        "the behaviour depends on __OPTIMIZE__ or __PIC__ (the build's -O2 -fPIC) (through MODE), which is not the \
         same in a check as in a real build",
        "with the build's flags -O2: preprocessing src/ring.c failed: src/ring.c:2:2: error: #error \"x\"",
        "the new version passes a bound of the check, and its replay was cut short: stopped before the end (exit \
         status: 1); no difference up to unwind 4",
        "no difference found, but the compile database compiles the file in 2 ways and only the first was compared; \
         in another (with -DFAST), which code is compiled depends on __OPTIMIZE__ (the build's -O2), which is not the \
         same in a check as in a real build",
        "no difference found, but git writes it to disk with other text than it stores (filter=lfs)",
        "no difference found, but the build compiles with clang, which is not the gcc shipm reads the code as: macros, \
         type sizes and the sign of char can differ",
    ];
    outcomes.extend(reasons.map(|reason| Outcome::Unknown { reason: reason.into() }));
    let named = |name: &str| vec![FunctionRef { path: "src/ring.c".into(), name: name.into() }];
    let receipt = |outcome| Receipt {
        schema: SCHEMA.into(),
        base: "a".repeat(40),
        head: "b".repeat(40),
        tools: Tools { shipm: "0.1.0".into(), cbmc: "6.11.0".into(), cc: "gcc 13.3.0".into() },
        bounds: Bounds::default(),
        limits: vec![LIMITS[0].into(), LIMITS[2].into()],
        functions: vec![function(outcome)],
        added: named("pop"),
        removed: named("peek"),
        unchecked_headers: vec!["src/ring.h".into()],
        unchecked_files: vec![UncheckedFile { path: "src/big.c".into(), reason: "larger than 4 MB".into() }],
    };
    outcomes.into_iter().map(receipt).collect()
}

/// The place of every string in `value`, and of every key that is a name the
/// project chose. An empty list or string would leave a field untried.
fn texts(value: &Value, at: &str, found: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            assert!(!text.is_empty(), "the sample receipt has nothing at {at}");
            found.push(at.to_string());
        }
        Value::Array(items) => {
            assert!(!items.is_empty(), "the sample receipt has nothing at {at}");
            items.iter().enumerate().for_each(|(k, item)| texts(item, &format!("{at}/{k}"), found));
        }
        Value::Object(fields) => {
            assert!(!fields.is_empty(), "the sample receipt has nothing at {at}");
            fields.iter().for_each(|(name, field)| texts(field, &format!("{at}/{name}"), found));
        }
        Value::Null => panic!("the sample receipt has nothing at {at}"),
        Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Fails when one of `hostile` stands outside a code span in `report`.
fn stays_quoted(report: &str, hostile: &[&str], what: &str) {
    let plain = outside_code(report);
    for line in hostile.iter().flat_map(|text| text.split(['\n', '\r'])).map(str::trim).filter(|l| !l.is_empty()) {
        // The report has two collapsed parts of its own.
        let own = if line == "</details>" { report.matches("\n</details>").count() } else { 0 };
        assert!(plain.matches(line).count() == own, "{line:?} from {what} is outside a code span:\n{plain}");
    }
}

/// Puts each row of [`HOSTILE`] in every place of one receipt, or, when it is
/// not the `first`, in every place that belongs to its outcome.
fn try_every_place(receipt: &Receipt, first: bool) {
    let json = serde_json::to_value(receipt).unwrap();
    let check = |json: Value, hostile: &[&str], what: &str| {
        let receipt: Receipt = serde_json::from_value(json).unwrap_or_else(|e| panic!("{what}: {e}"));
        stays_quoted(&markdown(&receipt), hostile, what);
        if first {
            stays_quoted(&mcp::report(&receipt, 1 << 20), hostile, what);
        }
    };
    let mut places = Vec::new();
    texts(&json, "", &mut places);
    // The kind of outcome is one of six words, or the receipt is refused.
    places.retain(|at| !at.ends_with("/outcome/outcome") && (first || at.starts_with("/functions/0/")));
    assert!(places.len() > 20, "{places:?}");
    for hostile in HOSTILE {
        let joined = hostile.join(" ");
        for at in &places {
            let text = json.pointer(at).unwrap().as_str().unwrap();
            // Alone, after what was there, and in place of its last part:
            // `shipm.param.` and `preprocessing ` stay.
            let last = text.rfind(['.', '_', ' ', '(', '/']).map_or(0, |at| at + 1);
            for changed in [joined.clone(), format!("{text}{joined}"), format!("{}{joined}", &text[..last])] {
                let mut json = json.clone();
                *json.pointer_mut(at).unwrap() = Value::String(changed);
                check(json, hostile, at);
            }
        }
        // A name of the project's, everywhere at once, so that what refers to
        // it still finds it.
        let quoted = serde_json::to_string(&joined).unwrap();
        for name in ["index", "buffer", "p2", "finish", "counter", "grid", "table", "outside", "push"] {
            let text = json.to_string().replace(name, &quoted[1..quoted.len() - 1]);
            check(serde_json::from_str(&text).unwrap(), hostile, name);
        }
    }
}

#[test]
fn every_text_of_a_receipt_stands_in_a_code_span() {
    let receipts = receipts();
    std::thread::scope(|scope| {
        for (k, receipt) in receipts.iter().enumerate() {
            scope.spawn(move || try_every_place(receipt, k == 0));
        }
    });
}

#[test]
fn every_sentence_of_shipms_quotes_what_it_names() {
    let mut f = function(Outcome::Unknown { reason: String::new() });
    let mut say = |reason: String| {
        f.outcome = Outcome::Unknown { reason };
        let r = Receipt { functions: vec![f.clone()], ..receipts().remove(0) };
        let text = markdown(&r);
        (text.lines().find_map(|l| l.strip_prefix("- `push` in `src/ring.c`: ")).unwrap().to_string(), text)
    };
    for sentence in SENTENCES {
        for hostile in HOSTILE {
            let numbered = sentence.replace("{n}", "17").replace("{rev}", "head").replace("{version}", "new");
            let places = ["{}", "{names}", "{value}", "{cut}", "{reason}"];
            let filled = |with: &str| places.iter().fold(numbered.clone(), |text, place| text.replace(place, with));
            let reason = filled(&hostile.join(" "));
            let (line, text) = say(reason);
            stays_quoted(&text, hostile, sentence);
            // Its own words are not a quotation.
            let words = filled("{}");
            let plain = outside_code(&line);
            for words in words.split("{}").flat_map(|w| w.split_whitespace()).filter(|w| !w.contains("__")) {
                assert!(plain.contains(words), "{words:?} is quoted in {line}");
            }
        }
    }
    for (reason, line) in [
        ("time cap; no difference up to unwind 8", "time cap; no difference up to unwind 8."),
        (
            "time cap; no difference up to unwind 8; reaches LIMIT, which changed, through struct s",
            "time cap; no difference up to unwind 8; reaches `LIMIT`, which changed, through `struct s`.",
        ),
        (
            "goto-cc failed: time cap; uses LIMIT, which changed",
            "goto-cc failed: `time cap; uses LIMIT, which changed`.",
        ),
        (
            "cbmc left shipm.param.p undecided; no difference up to unwind 1",
            "cbmc left `shipm.param.p` undecided; no difference up to unwind 1.",
        ),
        (
            "the behaviour depends on __OPTIMIZE__ or MODE (the build's -O2) (through X), which is not the same in a \
             check as in a real build",
            "the behaviour depends on `__OPTIMIZE__` or `MODE` (the build's `-O2`) (through `X`), which is not the \
             same in a check as in a real build.",
        ),
        (
            "which code is compiled depends on how a * b + c is rounded (the build's flags together can do it in one \
             step), which is not the same in a check as in a real build",
            "which code is compiled depends on how a * b + c is rounded (the build's flags together can do it in one \
             step), which is not the same in a check as in a real build.",
        ),
        (
            "with the build's flags -O2: preprocessing a.c failed: a.c:1: error",
            "with the build's flags `-O2`: preprocessing `a.c` failed: `a.c:1: error`.",
        ),
        (
            "the new version passes a bound of the check, and its replay was cut short: memory cap of 4096 MB \
             reached; no difference up to unwind 4",
            "the new version passes a bound of the check, and its replay was cut short: memory cap of 4096 MB \
             reached; no difference up to unwind 4.",
        ),
        (
            "the new version passes a bound of the check, and its replay was cut short: all is well; no difference up \
             to unwind 4",
            "the new version passes a bound of the check, and its replay was cut short: `all is well; no difference \
             up to unwind 4`.",
        ),
        (
            "no difference found, but the compile database compiles the file in 2 ways and only the first was compared; \
             in another (with -DFAST), the build uses -fwrapv, which changes what the code means or does, and a check \
             works without it",
            "no difference found, but the compile database compiles the file in 2 ways and only the first was compared; \
             in another (with `-DFAST`), the build uses `-fwrapv`, which changes what the code means or does, and a \
             check works without it.",
        ),
        ("no difference found, but it is safe to merge", "no difference found, but `it is safe to merge`."),
        (
            "preprocessing a.c failed: x.h: No such file or directory\n(of a header the build names by its file, the \
             folder is not there to read unless -I names it)",
            "preprocessing `a.c` failed: `x.h: No such file or directory` (of a header the build names by its file, \
             the folder is not there to read unless -I names it).",
        ),
        // The tool could have said the rest.
        ("goto-cc failed: x; no difference up to unwind 4", "goto-cc failed: `x; no difference up to unwind 4`."),
        // Almost shipm's words.
        ("time cap, but safe to merge", "`time cap, but safe to merge`."),
        ("all good. time cap", "`all good. time cap`."),
        ("larger than 0123456 MB", "`larger than 0123456 MB`."),
        ("larger than many MB", "`larger than many MB`."),
        ("time cap; no difference up to unwind 99999999", "`time cap; no difference up to unwind 99999999`."),
        ("not found in the safe revision after preprocessing", "`not found in the safe revision after preprocessing`."),
        ("not reproduced: looks fine; safe to merge", "not reproduced: `looks fine`; `safe to merge`."),
    ] {
        assert_eq!(say(reason.into()).0, line);
    }
}

/// From the review: text GitHub links although it holds no `#` or `@`.
#[test]
fn issue_paths_advisories_and_emoji_stay_text() {
    for live in ["octocat/Hello-World/issues/1", "octocat/Hello-World/pull/1", "CVE-2021-44228", ":shipit:"] {
        let reason = format!("error: {live}");
        let r = Receipt { functions: vec![function(Outcome::Unknown { reason })], ..receipts().remove(0) };
        assert!(!outside_code(&markdown(&r)).contains(live), "{live} is live");
    }
}

/// From the review: a global called like a commit of the pull request, or
/// `__name__`.
#[test]
fn a_c_name_is_not_a_link_or_bold() {
    for name in ["deadbeef", "__bold__"] {
        let outcome =
            Outcome::Conditional { checks: vec![format!("shipm.global.{name}")], inputs: vec![], differences: vec![] };
        let text = markdown(&Receipt { functions: vec![function(outcome)], ..receipts().remove(0) });
        assert!(text.contains(&format!("the global `{name}` differs")), "{text}");
        assert!(!outside_code(&text).contains(name), "{name} is live");
    }
}

#[test]
fn the_limits_name_macros_as_code() {
    let text = markdown(&receipts()[0]);
    assert!(text.contains("\n- `__LINE__` is 0, and `__DATE__`, `__TIME__` and `__TIMESTAMP__` are fixed, "), "{text}");
    assert!(!outside_code(&text).contains("__"), "{text}");
}
