use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn checker(receipts: &Path) -> Checker {
    let args = Arguments {
        receipts: Some(Text::from(receipts.to_str().expect("a UTF-8 path"))),
        ..Arguments::default()
    };
    let Value::Object(doc) = json::parse(r#"{"scenarios": [], "invariants": []}"#).expect("JSON")
    else {
        panic!("an object");
    };
    Checker::new(doc, args)
}

fn nested(levels: usize) -> String {
    format!("{}{}", "[".repeat(levels), "]".repeat(levels))
}

fn fifo(path: &Path) {
    let made = Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .output()
        .expect("mkfifo starts");
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn a_receipt_nested_past_the_bound_ends_the_read_of_the_receipts() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let file = receipts.join("r").join("s.json");
    std::fs::write(&file, nested(256)).expect("a receipt");
    let (runs, _) = checker(&receipts).read_receipts().expect("256 levels read");
    assert_eq!(runs.len(), 1);
    std::fs::write(&file, nested(257)).expect("a receipt");
    let refused = checker(&receipts)
        .read_receipts()
        .expect_err("257 levels refused");
    let lead = format!(
        "validate_contract: cannot read receipts under {}: ValueError: ",
        receipts.display()
    );
    assert!(
        refused.line().to_string().starts_with(&lead),
        "{}",
        refused.line()
    );
}

#[test]
fn a_history_that_is_a_fifo_gives_no_identity_and_returns_at_once() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let mut checker = checker(&scratch.0);
    let regular = scratch.0.join("history.jsonl");
    std::fs::write(&regular, b" { \"op\" : 1 }\r\n\r\n{\"b\": [2, 1.5]}\n").expect("a history");
    let canonical = hexdigest(b"{\"op\":1}\n{\"b\":[2,1.5]}");
    assert_eq!(
        checker.history(&regular).expect("no refusal"),
        Some(Text::from(canonical))
    );
    let piped = scratch.0.join("fifo.jsonl");
    fifo(&piped);
    let started = Instant::now();
    assert_eq!(checker.history(&piped).expect("no refusal"), None);
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_history_line_that_is_no_json_gives_no_identity() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let mut checker = checker(&scratch.0);
    let path = scratch.0.join("history.jsonl");
    std::fs::write(&path, b"{\"a\": 1}\n{bad\n").expect("a history");
    assert_eq!(checker.history(&path).expect("no refusal"), None);
}
