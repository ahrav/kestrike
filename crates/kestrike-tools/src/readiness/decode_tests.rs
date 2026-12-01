use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("decode_recorded.json")).expect("the recorded rows are JSON")
});

fn rows(function: &str) -> &'static [Value] {
    let Value::Object(document) = &*RECORDED else {
        panic!("the recorded rows are an object");
    };
    match document.get(function) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {function}, not {other:?}"),
    }
}

fn cells(row: &Value, count: usize) -> &[Value] {
    match row {
        Value::Array(cells) if cells.len() == count => cells,
        other => panic!("a row of {count} cells, not {other:?}"),
    }
}

fn string(value: &Value) -> &str {
    text(value).to_str().expect("a recorded text is UTF-8")
}

fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("a recorded boolean, not {other:?}"),
    }
}

/// A recorded object `{"raises": "ValueError"}` is a fault, and a recorded text is that text.
fn agrees(found: &Result<String, Refusal>, recorded: &Value) -> bool {
    match (found, recorded) {
        (Ok(found), Value::String(_)) => found == string(recorded),
        (Err(refusal), Value::Object(raised)) => {
            refusal.kind() == Kind::Fault
                && raised.len() == 1
                && matches!(raised.get("raises"), Some(Value::String(name)) if *name == "ValueError")
        }
        _ => false,
    }
}

fn shown(text: &str) -> String {
    let shown = format!("{text:?}");
    match shown.char_indices().nth(80) {
        Some((at, _)) => format!("{}... of {} bytes", &shown[..at], text.len()),
        None => shown,
    }
}

#[test]
fn each_recorded_unescape_row_gives_the_recorded_text_or_the_fault() {
    let differing: Vec<String> = rows("unescape")
        .iter()
        .map(|row| cells(row, 2))
        .filter_map(|row| {
            let found = unescape(string(&row[0]));
            (!agrees(&found, &row[1])).then(|| format!("{}: {found:?}", shown(string(&row[0]))))
        })
        .collect();
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
}

#[test]
fn each_recorded_unquote_row_gives_the_recorded_text() {
    let differing: Vec<String> = rows("unquote")
        .iter()
        .map(|row| cells(row, 2))
        .filter_map(|row| {
            let found = unquote(string(&row[0]));
            (found != string(&row[1])).then(|| format!("{}: {found:?}", shown(string(&row[0]))))
        })
        .collect();
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
}

#[test]
fn each_recorded_decoded_row_gives_the_recorded_text_or_the_fault() {
    let differing: Vec<String> = rows("decoded")
        .iter()
        .map(|row| cells(row, 3))
        .filter_map(|row| {
            let blanks = flag(&row[1]);
            let found = decoded(string(&row[0]), blanks);
            (!agrees(&found, &row[2]))
                .then(|| format!("{} with blanks {blanks}: {found:?}", shown(string(&row[0]))))
        })
        .collect();
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
}

#[test]
fn each_recorded_unseen_row_gives_the_recorded_answer() {
    let differing: Vec<String> = rows("unseen")
        .iter()
        .map(|row| cells(row, 2))
        .filter(|row| unseen(string(&row[0])) != flag(&row[1]))
        .map(|row| shown(string(&row[0])))
        .collect();
    assert!(differing.is_empty(), "rows that differ: {differing:#?}");
}

#[test]
fn the_tables_record_python_3_9_25_with_unicode_13_and_hold_the_four_counts() {
    let source = include_str!("decode_tables.json");
    assert_eq!(source.len(), 46_761);
    assert_eq!(
        crate::python::hexdigest(source.as_bytes()),
        "bac546bceac03b9f7f2cb27e5cfb69cc56a998bd92e6a5213d0b9a872596feba"
    );
    let Ok(Value::Object(document)) = json::parse_unique(source) else {
        panic!("the decoding tables are a JSON object");
    };
    let Some(Value::Object(recorded)) = document.get("recorded") else {
        panic!("the decoding tables name their interpreter");
    };
    assert_eq!(recorded.get("python").map(string), Some("3.9.25"));
    assert_eq!(recorded.get("unicode").map(string), Some("13.0.0"));
    let tables = &*TABLES;
    assert_eq!(
        (
            tables.named.len(),
            tables.replaced.len(),
            tables.dropped.len(),
            tables.format.len()
        ),
        (2231, 34, 126, 161)
    );
}

#[test]
fn the_recorded_document_holds_the_row_counts_of_each_function() {
    let counts = ["unescape", "unquote", "decoded", "unseen"].map(|function| rows(function).len());
    assert_eq!(counts, [82, 28, 45, 11]);
}

#[test]
fn named_references_outside_the_basic_plane_and_of_two_characters_read_whole() {
    assert_eq!(unescape("&Afr;"), Ok("\u{1D504}".to_owned()));
    assert_eq!(unescape("&acE;"), Ok("\u{223E}\u{333}".to_owned()));
}

#[test]
fn the_fault_counts_every_decimal_digit_and_decoded_passes_it_on() {
    for (zeros, digits) in [(4_299, 4_301), (4_301, 4_303)] {
        let text = format!("&#{}65;", "0".repeat(zeros));
        let refusal = unescape(&text).expect_err("a decimal reference past the limit");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(
            *refusal.sentence(),
            format!(
                "a decimal character reference of {digits} digits passes the 4300 digits that an integer's text holds"
            )
            .as_str()
        );
        for blanks in [false, true] {
            assert_eq!(decoded(&text, blanks), Err(refusal.clone()));
        }
    }
}

#[test]
fn the_two_branches_drop_the_same_ascii_characters() {
    let differing: Vec<(char, bool)> = (0..=0x7f_u8)
        .map(char::from)
        .flat_map(|character| [(character, false), (character, true)])
        .filter(|&(character, blanks)| {
            let ascii = decoded(&character.to_string(), blanks).expect("no reference");
            let general = decoded(&format!("{character}\u{e9}"), blanks).expect("no reference");
            general != format!("{ascii}\u{e9}")
        })
        .collect();
    assert!(
        differing.is_empty(),
        "characters that differ: {differing:?}"
    );
}

#[test]
fn unseen_holds_each_ascii_character_that_decoded_drops_but_the_backslash() {
    let differing: Vec<char> = (0..=0x7f_u8)
        .map(char::from)
        .filter(|&character| {
            let alone = character.to_string();
            let dropped = decoded(&alone, false).expect("no reference").is_empty();
            unseen(&alone) != (dropped && character != '\\')
        })
        .collect();
    assert!(
        differing.is_empty(),
        "characters that differ: {differing:?}"
    );
}
