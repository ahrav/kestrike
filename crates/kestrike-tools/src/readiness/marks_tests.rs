use std::sync::LazyLock;

use super::{
    ADDRESS, CLOSED, FOOTNOTE, UNSHOWN, bare, inset, outside, spans, tagged, unled, unlinked,
    unspanned,
};
use crate::classes;
use crate::json::{Object, Value};
use crate::readiness::documents_support::{self, object, spanned, text, text_of};

const VALUES: &str = include_str!("marks_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| object(VALUES).unwrap_or_else(|why| panic!("{why}")));

fn used(used: &str, input: &str) -> Value {
    match used {
        "unshown" => Value::Bool(classes::compiled(UNSHOWN).is_match(input)),
        "unshown_all" => {
            Value::Bool(classes::compiled(&format!(r"\A(?:{UNSHOWN})*\z")).is_match(input))
        }
        "closed" => Value::Bool(classes::compiled(&format!(r"\A(?:{CLOSED})\z")).is_match(input)),
        "unlinked" => text(&unlinked(input)),
        "unled" => text(&unled(input)),
        "spans" => spanned(input, spans(input)),
        "outside" => Value::Array(outside(input).into_iter().map(text).collect()),
        "unspanned" => Value::Array(
            unspanned(crate::readiness::visible(input))
                .into_iter()
                .map(|(at, rest)| {
                    let rest = rest.map_or(Value::Null, |rest| text(&rest));
                    Value::Array(vec![Value::Integer(at.into()), rest])
                })
                .collect(),
        ),
        "address" => Value::Bool(ADDRESS.is_match(input)),
        "footnote" => Value::Bool(FOOTNOTE.is_match(input)),
        "address_folds" => Value::Array(
            input
                .char_indices()
                .map(|(at, shown)| {
                    let read = ('\0'..=char::MAX).filter(|&other| {
                        let mut changed = input.to_owned();
                        changed.replace_range(
                            at..at + shown.len_utf8(),
                            other.encode_utf8(&mut [0; 4]),
                        );
                        ADDRESS.is_match(&changed)
                    });
                    Value::Array(
                        read.map(|other| Value::Integer(u64::from(u32::from(other)).into()))
                            .collect(),
                    )
                })
                .collect(),
        ),
        "tagged" => Value::Bool(tagged(input)),
        "bare" => Value::Bool(bare(input)),
        "inset" => Value::Bool(inset(input)),
        other => panic!("a row of the marks has no use {other}"),
    }
}

#[test]
fn the_table_is_recorded_at_the_documents_commit() {
    let Some(Value::Object(head)) = RECORDED.get("recorded") else {
        panic!("the table opens with an object recorded");
    };
    assert_eq!(
        text_of(head.get("commit")),
        Some(documents_support::head("commit"))
    );
    assert_eq!(
        text_of(head.get("script")),
        Some(documents_support::head("script"))
    );
    assert_eq!(text_of(head.get("python")), Some("3.9.25"));
}

#[test]
fn each_row_gives_the_script_s_recorded_result() {
    let rows = documents_support::rows(&RECORDED);
    for row in &rows {
        assert_eq!(
            &used(row.used, row.input),
            row.result,
            "{}: {:?}",
            row.name,
            row.input
        );
    }
}

#[test]
fn each_shared_pattern_has_ten_rows_or_more() {
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the table holds rows");
    };
    for pattern in [
        "UNSHOWN",
        "LINKED",
        "SPAN",
        "ANCHORED",
        "LED",
        "TAGGED",
        "BARE",
        "CLOSED",
        "UNSPANNED",
        "ADDRESS",
        "FOOTNOTE",
    ] {
        let count = rows
            .iter()
            .filter(|row| matches!(row, Value::Object(row) if text_of(row.get("pattern")) == Some(pattern)))
            .count();
        assert!(count >= 10, "{pattern} has {count} rows");
    }
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 69);
}

#[test]
fn a_span_walk_over_many_runs_keeps_each_length_s_runs_in_order() {
    let line = format!("{}{}", "`a".repeat(100_000), "``b`` ".repeat(100_000));
    let found = spans(&line);
    assert_eq!(found.len(), 150_000);
    assert_eq!(found[0], 0..3);
    assert_eq!(found[50_000], 200_000..200_005);
    assert_eq!(found[149_999], 799_994..799_999);
}
