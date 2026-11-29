use std::fs;

use super::{read_receipt, receipt_line};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const ROWS: &str = include_str!("finish_receipts.jsonl");

fn kind(receipt: &[u8]) -> (&'static str, bool, Option<String>) {
    let scratch = Scratch::new("fis-receipt");
    let path = scratch.0.join("receipt.json");
    fs::write(&path, receipt).expect("the receipt is written");
    let name = Text::from_os(path.as_os_str());
    let reading = read_receipt(Some(&name));
    fs::remove_dir_all(&scratch.0).expect("the scratch directory is removed");
    match reading {
        None => ("unreadable", false, None),
        Some(reading) if reading.credited == Value::Null => ("unreadable", false, None),
        Some(reading) => {
            assert_eq!(reading.data, receipt);
            let kind = if crate::python::truthy(&reading.credited) {
                "credited"
            } else {
                "uncredited"
            };
            let died = reading.died.map(|died| died.to_string());
            (kind, reading.failed, died)
        }
    }
}

#[test]
fn each_fixed_receipt_reads_as_its_row_records() {
    let mut rows = 0;
    for line in ROWS.lines() {
        let Value::Object(row) = json::parse(line).expect("a row is JSON") else {
            panic!("a row is an object: {line}");
        };
        let Some(Value::String(receipt)) = row.get("receipt") else {
            panic!("a row holds its receipt: {line}");
        };
        let receipt = receipt.to_str().expect("UTF-8");
        let expected = match row.get("kind") {
            Some(Value::String(kind)) => kind.to_string(),
            other => panic!("a row holds its kind: {other:?}"),
        };
        let failed = row.get("failed") == Some(&Value::Bool(true));
        let died = match row.get("died") {
            Some(Value::Integer(died)) => Some(died.to_string()),
            _ => None,
        };
        let (kind, found_failed, found_died) = kind(receipt.as_bytes());
        assert_eq!(
            (kind, found_failed, found_died),
            (expected.as_str(), failed, died),
            "{receipt}"
        );
        rows += 1;
    }
    assert_eq!(rows, 36);
}

#[test]
fn a_receipt_in_another_encoding_or_past_the_reader_s_depth_is_unreadable() {
    let credited = r#"{"hardware": {"credited": true}}"#;
    assert_eq!(kind(credited.as_bytes()).0, "credited");
    let marked = [b"\xef\xbb\xbf".as_slice(), credited.as_bytes()].concat();
    let wide: Vec<u8> = credited.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let nested = format!(r#"{{"hardware": {{"credited": true, "x": {deep}}}}}"#);
    for receipt in [marked.as_slice(), &wide, b"\xff", nested.as_bytes()] {
        assert_eq!(kind(receipt).0, "unreadable");
    }
}

#[test]
fn no_name_and_an_empty_name_read_as_an_empty_object_and_a_missing_file_as_unreadable() {
    assert!(read_receipt(None).is_none());
    assert!(read_receipt(Some(&Text::new())).is_none());
    let scratch = Scratch::new("fis-receipt-missing");
    let missing = Text::from_os(scratch.0.join("absent.json").as_os_str());
    assert!(read_receipt(Some(&missing)).is_none());
    fs::remove_dir_all(&scratch.0).expect("the scratch directory is removed");
}

#[test]
fn the_receipt_is_the_text_behind_the_last_receipt_line_of_the_log() {
    let rows: [(&[u8], Option<&str>); 12] = [
        (b"", None),
        (b"chatter\n", None),
        (b"receipt: /a\n", Some("/a")),
        (b"receipt: /a", Some("/a")),
        (b"receipt: /a\nreceipt: /b\nlater\n", Some("/b")),
        (b"receipt: /a\r\nnext\n", Some("/a")),
        (b"receipt: /a\rreceipt: /b\r", Some("/b")),
        (b" receipt: /a\nsaid receipt: /b\n", None),
        (b"receipt:/a\n", None),
        (b"receipt: \n", Some("")),
        (b"receipt: /a b \n", Some("/a b ")),
        (b"receipt: /\xff\n", Some("/\u{fffd}")),
    ];
    let scratch = Scratch::new("fis-receipt-line");
    let log = scratch.0.join("case.log");
    assert_eq!(receipt_line(&log), None, "a log that does not open");
    for (bytes, expected) in rows {
        fs::write(&log, bytes).expect("the log is written");
        assert_eq!(
            receipt_line(&log),
            expected.map(Text::from),
            "{}",
            String::from_utf8_lossy(bytes)
        );
    }
    assert_eq!(receipt_line(&scratch.0), None, "a directory cannot be read");
    fs::remove_dir_all(&scratch.0).expect("the scratch directory is removed");
}
