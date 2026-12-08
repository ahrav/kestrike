use std::io::Write as _;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use crate::chaos_contract::{Arguments, Checker};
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

/// The frozen script under Python 3.9.25 read a receipt of 991 nested arrays and printed this
/// refusal for one of 992.
#[test]
fn a_receipt_nested_past_the_recursion_limit_ends_the_read_of_the_receipts() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let given = scratch.0.join("given");
    symlink(&receipts, &given).expect("a link to the receipts");
    let file = receipts.join("r").join("s.json");
    std::fs::write(&file, nested(991)).expect("a receipt");
    let (runs, _) = checker(&given).read_receipts().expect("991 levels read");
    assert_eq!(runs.len(), 1);
    std::fs::write(&file, nested(992)).expect("a receipt");
    let refused = checker(&given)
        .read_receipts()
        .expect_err("992 levels refused");
    let line = format!(
        "validate_contract: cannot read receipts under {}: RecursionError: maximum recursion depth \
         exceeded while decoding a JSON array from a unicode string",
        given.display()
    );
    assert_eq!(refused.line().to_string(), line);
}

#[test]
fn a_receipt_that_fails_to_read_is_refused_with_python_words() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let file = receipts.join("r").join("s.json");
    let refusal = |data: &[u8]| {
        std::fs::write(&file, data).expect("a receipt");
        let refused = checker(&receipts).read_receipts().expect_err("a refusal");
        let lead = format!(
            "validate_contract: cannot read receipts under {}: ",
            receipts.display()
        );
        let line = refused.line().to_string();
        line.strip_prefix(&lead).expect("the lead").to_owned()
    };
    assert_eq!(
        refusal(b"{\"key\": \xff}"),
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 8: invalid start byte"
    );
    assert_eq!(
        refusal(b"{\"key\": }"),
        "JSONDecodeError: Expecting value: line 1 column 9 (char 8)"
    );
}

#[test]
fn a_history_identity_sorts_keys_and_cuts_lines_where_python_cuts_them() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let path = scratch.0.join("history.jsonl");
    let identity = |data: &[u8]| {
        std::fs::write(&path, data).expect("a history");
        history(&path).expect("no refusal")
    };
    let data = " { \"op\" : 1 }\r\n\r\n{\"b\": [2, 1.5], \"a\": null}\u{2028}\
                {\"z\": 1, \"y\": {\"d\": 0, \"c\": 1}}\n   \n";
    let canonical =
        hexdigest(b"{\"op\":1}\n{\"a\":null,\"b\":[2,1.5]}\n{\"y\":{\"c\":1,\"d\":0},\"z\":1}");
    assert_eq!(identity(data.as_bytes()), Some(Text::from(canonical)));
    assert_eq!(identity(b" \n\t\n"), Some(Text::from(hexdigest(b""))));
    let deep = nested(300);
    assert_eq!(
        identity(deep.as_bytes()),
        Some(Text::from(hexdigest(deep.as_bytes())))
    );
    assert_eq!(identity(nested(1100).as_bytes()), None);
    assert_eq!(identity(b"{\"a\": 1}\n{bad\n"), None);
    assert_eq!(identity(&[0xff, b'\n']), None);
    std::fs::remove_file(&path).expect("the history leaves");
    assert_eq!(history(&path).expect("no refusal"), None);
}

#[test]
fn a_history_is_read_as_it_stands_through_a_link_and_from_a_fifo_with_a_writer() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let target = scratch.0.join("target");
    std::fs::write(&target, b"{\"a\": 1}\n").expect("a history");
    let link = scratch.0.join("history.jsonl");
    symlink("target", &link).expect("a link");
    let first = Some(Text::from(hexdigest(b"{\"a\":1}")));
    assert_eq!(history(&link).expect("no refusal"), first);
    std::fs::write(&target, b"{\"a\": 2}\n").expect("a second history");
    let second = Some(Text::from(hexdigest(b"{\"a\":2}")));
    assert_eq!(history(&link).expect("no refusal"), second);
    let piped = scratch.0.join("piped");
    fifo(&piped);
    let sent = piped.clone();
    let writer = std::thread::spawn(move || {
        let mut pipe = std::fs::OpenOptions::new()
            .write(true)
            .open(sent)
            .expect("the FIFO opens for writing");
        pipe.write_all(b"{\"a\": 1}\n").expect("the writer sends");
    });
    assert_eq!(history(&piped).expect("no refusal"), first);
    writer.join().expect("the writer ends");
}
