use std::fs;
use std::io::{BufReader, Cursor};

use super::{last_receipt, read_receipt, receipt_line};
use crate::json::{self, MAX_DEPTH, Value};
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
        Some(reading) => {
            assert_eq!(reading.data, receipt);
            let kind = if reading.credited {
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
        let (found, found_failed, found_died) = kind(receipt.as_bytes());
        assert_eq!(
            (found, found_failed, found_died),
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
    let surrogate = |text: &[u8]| {
        let head = br#"{"hardware": {"credited": true, "x": ""#;
        [head.as_slice(), text, br#""}}"#].concat()
    };
    assert_eq!(kind(&surrogate(b"\xed\xa0\x80")).0, "unreadable");
    assert_eq!(kind(&surrogate(br"\ud800")).0, "credited");
}

#[test]
fn a_receipt_reads_at_the_reader_s_depth_and_is_unreadable_one_level_past_it() {
    let nested = |arrays: usize| {
        let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
        format!(r#"{{"hardware": {{"credited": true, "x": {open}{close}}}}}"#)
    };
    assert_eq!(kind(nested(MAX_DEPTH - 2).as_bytes()).0, "credited");
    assert_eq!(kind(nested(MAX_DEPTH - 1).as_bytes()).0, "unreadable");
}

#[test]
fn a_receipt_named_with_a_trailing_slash_or_dot_reads_as_its_plain_name() {
    let scratch = Scratch::new("fis-receipt-pure");
    let path = scratch.0.join("receipt.json");
    let receipt = br#"{"hardware": {"credited": false, "cases": [{"exit": -6}]}}"#;
    fs::write(&path, receipt).expect("the receipt is written");
    for suffix in ["", "/", "/.", "/./"] {
        let name = Text::from(format!("{}{suffix}", path.display()));
        let reading = read_receipt(Some(&name)).unwrap_or_else(|| panic!("{suffix:?} reads"));
        assert_eq!(reading.data, receipt, "{suffix:?}");
        assert!(!reading.credited && !reading.failed, "{suffix:?}");
        assert_eq!(
            reading.died.map(|died| died.to_string()).as_deref(),
            Some("-6")
        );
    }
    let beside = Text::from(format!("{}/..", path.display()));
    assert!(
        read_receipt(Some(&beside)).is_none(),
        "`..` stays in the name"
    );
    fs::remove_dir_all(&scratch.0).expect("the scratch directory is removed");
}

#[test]
fn no_name_an_empty_name_and_a_missing_file_each_read_as_no_receipt() {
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

#[test]
fn the_log_s_scan_holds_one_line_at_a_time_whatever_ends_its_lines() {
    for (end, lines) in [
        ("\r", 20_000),
        ("\r\n", 20_000),
        ("\n", 20_000),
        ("\r", 200),
    ] {
        let mut log = format!("receipt: /first{end}");
        log.push_str(&format!("chatter of a case{end}").repeat(lines));
        log.push_str(&format!(
            "receipt: /a/long/path/to/the/last/receipt.json{end}tail"
        ));
        let mut line = Vec::new();
        let reader = BufReader::with_capacity(7, Cursor::new(log.into_bytes()));
        let found = last_receipt(reader, &mut line).expect("the log reads");
        let expected = Text::from("/a/long/path/to/the/last/receipt.json");
        assert_eq!(found, Some(expected), "{end:?}");
        assert!(line.capacity() <= 128, "{end:?}: {}", line.capacity());
    }
}
