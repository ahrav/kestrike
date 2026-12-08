use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use crate::chaos_contract::reads::Files;
use crate::chaos_contract::{Arguments, Checker, EVIDENCE_BOUND};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

use super::history;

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
    let given = scratch.0.join("given");
    symlink(&receipts, &given).expect("a link to the receipts");
    let file = receipts.join("r").join("s.json");
    std::fs::write(&file, nested(256)).expect("a receipt");
    let (runs, _) = checker(&given).read_receipts().expect("256 levels read");
    assert_eq!(runs.len(), 1);
    std::fs::write(&file, nested(257)).expect("a receipt");
    let refused = checker(&given)
        .read_receipts()
        .expect_err("257 levels refused");
    let line = format!(
        "validate_contract: cannot read receipts under {}: ValueError: the document nests deeper \
         than the parser reads",
        given.display()
    );
    assert_eq!(refused.line().to_string(), line);
}

#[test]
fn a_receipt_past_the_evidence_bound_ends_the_check_with_the_bound_refusal() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let file = receipts.join("r").join("s.json");
    std::fs::File::create(&file)
        .and_then(|made| made.set_len(EVIDENCE_BOUND + 1))
        .expect("a sparse receipt one byte past the bound");
    let refused = checker(&receipts)
        .read_receipts()
        .expect_err("a receipt past the bound");
    let line = format!(
        "validate_contract: {} holds more than {EVIDENCE_BOUND} bytes",
        file.display()
    );
    assert_eq!(refused.line().to_string(), line);
}

#[test]
fn a_history_identity_sorts_keys_and_cuts_lines_where_python_cuts_them() {
    let data = " { \"op\" : 1 }\r\n\r\n{\"b\": [2, 1.5], \"a\": null}\u{2028}\
                {\"z\": 1, \"y\": {\"d\": 0, \"c\": 1}}\n   \n";
    let canonical =
        hexdigest(b"{\"op\":1}\n{\"a\":null,\"b\":[2,1.5]}\n{\"y\":{\"c\":1,\"d\":0},\"z\":1}");
    assert_eq!(
        history(Some(data.as_bytes().to_vec())).expect("no refusal"),
        Some(Text::from(canonical))
    );
    assert_eq!(
        history(Some(b" \n\t\n".to_vec())).expect("no refusal"),
        Some(Text::from(hexdigest(b"")))
    );
    assert_eq!(history(None).expect("no refusal"), None);
}

#[test]
fn a_history_line_nested_300_levels_hashes_and_one_past_the_reader_gives_no_identity() {
    let deep = nested(300);
    assert_eq!(
        history(Some(deep.clone().into_bytes())).expect("no refusal"),
        Some(Text::from(hexdigest(deep.as_bytes())))
    );
    assert_eq!(
        history(Some(nested(1100).into_bytes())).expect("no refusal"),
        None
    );
}

#[test]
fn a_history_line_that_is_no_json_gives_no_identity() {
    assert_eq!(
        history(Some(b"{\"a\": 1}\n{bad\n".to_vec())).expect("no refusal"),
        None
    );
    assert_eq!(history(Some(vec![0xff, b'\n'])).expect("no refusal"), None);
}

#[test]
fn a_first_read_keeps_the_bytes_its_digest_was_taken_from() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let path = scratch.0.join("history.jsonl");
    std::fs::write(&path, b"{\"a\": 1}\n").expect("a history");
    let mut files = Files::new();
    let (digest, data) = files.sha256_kept(&path).expect("no refusal");
    std::fs::write(&path, b"{\"a\": 2}\n").expect("a second history");
    assert_eq!(digest, Some(hexdigest(b"{\"a\": 1}\n")));
    assert_eq!(data, Some(b"{\"a\": 1}\n".to_vec()));
}

#[test]
fn a_read_after_a_digest_ask_gives_bytes_only_where_their_digest_is_the_first() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let path = scratch.0.join("history.jsonl");
    std::fs::write(&path, b"{\"a\": 1}\n").expect("a history");
    let mut files = Files::new();
    let first = files.sha256_file(&path).expect("no refusal");
    assert_eq!(
        files.sha256_kept(&path).expect("no refusal"),
        (first.clone(), Some(b"{\"a\": 1}\n".to_vec()))
    );
    std::fs::write(&path, b"{\"a\": 2}\n").expect("a second history");
    assert_eq!(
        files.sha256_kept(&path).expect("no refusal"),
        (first.clone(), None)
    );
    std::fs::File::create(&path)
        .and_then(|made| made.set_len(EVIDENCE_BOUND + 1))
        .expect("a sparse history one byte past the bound");
    assert_eq!(files.sha256_kept(&path).expect("no refusal"), (first, None));
}

#[test]
fn a_history_that_is_a_fifo_gives_no_bytes_within_30_seconds() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let piped = scratch.0.join("history.jsonl");
    fifo(&piped);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(Files::new().sha256_kept(&piped));
    });
    let kept = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("the read of a FIFO with no writer returns within 30 seconds");
    assert_eq!(kept.expect("no refusal"), (None, None));
}
