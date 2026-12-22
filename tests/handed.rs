//! What a call hands to outside code is told without an address. Linux only.
#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::path::Path;

use common::{check_pair, pair_repo};

/// Each run of a program has other addresses, and what these hand over holds
/// some: the C library's own `FILE`, a list of texts, a structure with a
/// pointer. The same commits still give the same receipt.
#[test]
fn a_receipt_holds_no_address() {
    let cases = ["prints_to_another_stream", "runs_another_command", "moves_a_pointer_inside_a_structure"];
    std::thread::scope(|scope| {
        for name in cases {
            scope.spawn(move || {
                let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks").join(name);
                let dir = pair_repo(&case);
                let receipt = || {
                    let out = check_pair(dir.path(), &["--cflags=-std=gnu11"]);
                    assert_eq!(out.status.code(), Some(0), "{name}: {}", String::from_utf8_lossy(&out.stderr));
                    fs::read_to_string(dir.path().join("out/receipt.json")).unwrap()
                };
                let first = receipt();
                assert!(!first.contains(r#""outcome": "same""#), "{name}: {first}");
                assert_eq!(first, receipt(), "{name}");
            });
        }
    });
}
