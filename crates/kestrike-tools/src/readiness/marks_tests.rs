use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    ADDRESS, CLOSED, DESTINATION, FOOTNOTE, UNSHOWN, bare, inset, outside, spans, tagged, unled,
    unlinked, unspanned,
};
use crate::classes;
use crate::json::{Object, Value};
use crate::readiness::documents_support::{self, object, spanned, text, text_of};

const VALUES: &str = include_str!("marks_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| object(VALUES).unwrap_or_else(|why| panic!("{why}")));

static UNSHOWN_ANY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(UNSHOWN));
static UNSHOWN_ALL: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?:{UNSHOWN})*\z")));
static CLOSED_ALL: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A(?:{CLOSED})\z")));
static CLOSED_ANY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(CLOSED));
static DESTINATION_ANY: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\(({DESTINATION})\)")));

const LABELS: [(&str, &[&str]); 13] = [
    ("UNSHOWN", &["unshown", "unshown_all"]),
    ("LINKED", &["unlinked"]),
    ("SPAN", &["spans", "outside"]),
    ("ANCHORED", &["unled", "tagged", "bare"]),
    ("LED", &["unled"]),
    ("TAGGED", &["tagged"]),
    ("BARE", &["bare"]),
    ("CLOSED", &["closed", "closed_search"]),
    ("DESTINATION", &["destination_search"]),
    ("INSET", &["inset"]),
    ("UNSPANNED", &["unspanned"]),
    ("ADDRESS", &["address", "address_folds"]),
    ("FOOTNOTE", &["footnote"]),
];

/// The distinct inputs of each pattern's rows, where every row names a pattern of [`LABELS`] whose
/// uses hold the row's use.
fn labeled(rows: &[Value]) -> Result<BTreeMap<&str, BTreeSet<&str>>, String> {
    let mut inputs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in rows {
        let Value::Object(row) = row else {
            return Err(format!("a row is an object, not {row:?}"));
        };
        let (Some(pattern), Some(used), Some(input)) = (
            text_of(row.get("pattern")),
            text_of(row.get("use")),
            text_of(row.get("input")),
        ) else {
            return Err(format!(
                "the row {row:?} holds a text pattern, use and input"
            ));
        };
        if !LABELS
            .iter()
            .any(|&(label, uses)| label == pattern && uses.contains(&used))
        {
            return Err(format!("the use {used} runs no pattern {pattern}"));
        }
        inputs.entry(pattern).or_default().insert(input);
    }
    Ok(inputs)
}

fn used(used: &str, input: &str) -> Value {
    match used {
        "unshown" => Value::Bool(UNSHOWN_ANY.is_match(input)),
        "unshown_all" => Value::Bool(UNSHOWN_ALL.is_match(input)),
        "closed" => Value::Bool(CLOSED_ALL.is_match(input)),
        "closed_search" => CLOSED_ANY
            .find(input)
            .map_or(Value::Null, |found| text(found.as_str())),
        "destination_search" => DESTINATION_ANY
            .captures(input)
            .map_or(Value::Null, |found| text(&found[1])),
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
fn each_shared_pattern_has_ten_distinct_inputs_or_more() {
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the table holds rows");
    };
    let inputs = labeled(rows).unwrap_or_else(|why| panic!("{why}"));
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
        let count = inputs.get(pattern).map_or(0, BTreeSet::len);
        assert!(count >= 10, "{pattern} has {count} distinct inputs");
    }
}

#[test]
fn a_row_with_a_missing_wrong_or_unknown_pattern_is_refused() {
    let row = |pattern: &str, used: &str, input: &str| {
        crate::json::parse(&format!(
            r#"{{"pattern": {pattern}, "use": "{used}", "input": "{input}"}}"#
        ))
        .unwrap_or_else(|why| panic!("{why:?}"))
    };
    let closed = row(r#""CLOSED""#, "closed", "a");
    assert!(labeled(std::slice::from_ref(&closed)).is_ok());
    for refused in [
        row(r#""CLOSED""#, "inset", "a"),
        row("1", "closed", "a"),
        row(r#""OTHER""#, "closed", "a"),
        row("null", "closed", "a"),
    ] {
        assert!(
            labeled(std::slice::from_ref(&refused)).is_err(),
            "{refused:?}"
        );
    }
    let copy = row(r#""CLOSED""#, "closed_search", "a");
    let both = [closed, copy];
    let inputs = labeled(&both).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(inputs.get("CLOSED").map(BTreeSet::len), Some(1));
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 95);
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
