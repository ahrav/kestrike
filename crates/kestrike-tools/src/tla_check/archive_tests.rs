use std::panic::{self, AssertUnwindSafe};
use std::sync::LazyLock;

use super::{Archive, crc32, member};
use crate::json::{self, Value};
use crate::tla_check::recorded_support::{self, Raised, Row, text_of};

const NAME: &str = "archive_recorded.json";
const DOCUMENT: &str = include_str!("archive_recorded.json");

static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| recorded_support::rows(NAME, DOCUMENT));

/// The classes a recorded row names where the expression raises past the judge's `except` clause.
const UNCAUGHT: [&str; 5] = [
    "NotImplementedError",
    "RuntimeError",
    "zlib.error",
    "UnicodeDecodeError",
    "EOFError",
];

/// The classes a recorded row of `member_refused` names beside those of [`UNCAUGHT`].
const RECORDED: [&str; 3] = ["BadZipFile", "KeyError", "OSError"];

/// The words zlib writes ahead of its reason for an invalid deflate stream.
const ZLIB: &str = "Error -3 while decompressing data: ";

fn hex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "{text} has an odd count of digits"
    );
    assert!(
        text.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{text} holds a character outside the lowercase hexadecimal digits"
    );
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a hexadecimal byte"))
        .collect()
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count"),
        other => panic!("{} is no count", json::line(other)),
    }
}

/// `archive` joins the parts of a row's archive: a text of hexadecimal digits, or a byte and its count.
fn archive(value: &Value) -> Vec<u8> {
    let Value::Array(parts) = value else {
        panic!("{} is no list of parts", json::line(value));
    };
    let mut bytes = Vec::new();
    for part in parts {
        match part {
            Value::String(_) => bytes.extend(hex(text_of(part))),
            Value::Array(run) if run.len() == 2 => {
                let byte = u8::try_from(count(&run[0])).expect("a byte's value");
                bytes.extend(std::iter::repeat_n(byte, count(&run[1])));
            }
            other => panic!("{} is no part", json::line(other)),
        }
    }
    bytes
}

fn call(row: &Row) -> (&str, Vec<u8>, &str) {
    let [label, bytes, name] = &row.arguments[..] else {
        panic!("a row's arguments are a label, an archive and a name");
    };
    (text_of(label), archive(bytes), text_of(name))
}

fn read(label: &str, bytes: &[u8], name: &str) -> Result<Vec<u8>, Archive> {
    panic::catch_unwind(AssertUnwindSafe(|| member(bytes, name)))
        .unwrap_or_else(|_| panic!("the row {label} panics"))
}

fn rows_of(function: &str) -> Vec<&'static Row> {
    ROWS.iter().filter(|row| row.function == function).collect()
}

/// A row that the expression reads returns its bytes; `BadZipFile` and `KeyError` give `Bad` and
/// `Missing` with the recorded sentence, `OSError` gives `Os`, `zlib.error` gives `Uncaught` with
/// zlib's reason, and each other class of [`UNCAUGHT`] gives `Uncaught`.
#[test]
fn every_member_row_gives_its_recorded_bytes_or_class() {
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            DOCUMENT.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    let rows = rows_of("member");
    for row in &rows {
        let (label, bytes, name) = call(row);
        let found = read(label, &bytes, name);
        match &row.result {
            Ok(returned) => assert_eq!(found, Ok(hex(text_of(returned))), "{label}"),
            Err(Raised { class, sentence }) => {
                let sentence = sentence.clone().expect("a raised row's sentence");
                match (class.as_str(), &found) {
                    ("BadZipFile", _) => assert_eq!(found, Err(Archive::Bad(sentence)), "{label}"),
                    ("KeyError", _) => {
                        assert_eq!(found, Err(Archive::Missing(sentence)), "{label}")
                    }
                    ("OSError", Err(Archive::Os(_))) => {}
                    ("zlib.error", _) => {
                        let reason = sentence.strip_prefix(ZLIB).expect("zlib's words");
                        let line = format!("the member's deflate stream is invalid: {reason}");
                        assert_eq!(found, Err(Archive::Uncaught(line)), "{label}");
                    }
                    (class, Err(Archive::Uncaught(_))) if UNCAUGHT.contains(&class) => {}
                    (class, found) => {
                        panic!("{label}: the row raises {class}, the reader gives {found:?}")
                    }
                }
            }
        }
    }
    assert_eq!(rows.len(), 129, "the count of rows of member");
}

/// A row of `member_refused` holds what the expression gives for an archive whose form the reader
/// leaves unread: the bytes in hexadecimal, or a recorded class with its sentence.
#[test]
fn every_member_refused_row_is_refused() {
    let rows = rows_of("member_refused");
    for row in &rows {
        let (label, bytes, name) = call(row);
        match &row.result {
            Ok(returned) => drop(hex(text_of(returned))),
            Err(Raised { class, sentence }) => {
                assert!(
                    RECORDED.contains(&class.as_str()) || UNCAUGHT.contains(&class.as_str()),
                    "{label}: {class}"
                );
                assert!(sentence.is_some(), "{label}: no sentence");
            }
        }
        let found = read(label, &bytes, name);
        assert!(
            matches!(found, Err(Archive::Refused(_))),
            "{label}: {found:?}"
        );
    }
    assert_eq!(rows.len(), 18, "the count of rows of member_refused");
    let functions: std::collections::BTreeSet<&str> =
        ROWS.iter().map(|row| row.function.as_str()).collect();
    assert_eq!(functions, ["member", "member_refused"].into());
    assert_eq!(ROWS.len(), 147, "the count of rows");
}

/// The recorded archive of fixed codes holds one entry with its local header at offset 0. Each proper
/// cut loses the end record and gives `Bad`. Each single-byte change returns an error or the seed's
/// bytes, and a change of the local header's bytes 4 to 25 returns the seed's bytes, since the reader
/// takes those fields from the central entry.
#[test]
fn each_cut_and_each_changed_byte_of_a_recorded_archive_gives_a_result() {
    let row = rows_of("member")
        .into_iter()
        .find(|row| text_of(&row.arguments[0]) == "a deflated member in fixed codes")
        .expect("the row of fixed codes");
    let (_, bytes, name) = call(row);
    let seed = member(&bytes, name).expect("the seed reads");
    let mut calls = 0;
    for end in 0..bytes.len() {
        let found = read(&format!("cut at {end}"), &bytes[..end], name);
        let missing = Err(Archive::Bad("File is not a zip file".to_owned()));
        assert_eq!(found, missing, "cut at {end}");
        calls += 1;
    }
    let mut changed = bytes.clone();
    for at in 0..bytes.len() {
        for value in (0..=u8::MAX).filter(|&value| value != bytes[at]) {
            changed[at] = value;
            let label = format!("byte {at} set to {value}");
            match read(&label, &changed, name) {
                Ok(found) => assert_eq!(found, seed, "{label}"),
                Err(error) => assert!(!(4..26).contains(&at), "{label}: {error:?}"),
            }
            calls += 1;
        }
        changed[at] = bytes[at];
    }
    assert_eq!(calls, bytes.len() + bytes.len() * 255);
}

#[test]
fn crc32_gives_the_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}
