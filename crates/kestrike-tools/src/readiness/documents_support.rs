//! Test support for the cases that replay recorded rows over the recorded documents. [`admitted`]
//! compares the `documents`, `documents_sha256`, `commit` and `script` members of a values file's
//! `recorded` object with the documents file. [`pairs_hold`] holds each paired row's input to the
//! rule of [`one_apart`] and its shown result to one that differs from the pair's.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::python;

pub(crate) const DOCUMENTS_FILE: &str = "documents_recorded.json";
const DOCUMENTS: &str = include_str!("documents_recorded.json");

struct Recorded {
    head: Object,
    documents: Vec<(String, String)>,
}

static RECORDED: LazyLock<Recorded> =
    LazyLock::new(|| read(DOCUMENTS).unwrap_or_else(|why| panic!("{why}")));

fn read(text: &str) -> Result<Recorded, String> {
    let mut members = object(text)?.into_members();
    let head = match members.next() {
        Some((key, Value::Object(head))) if key.to_str() == Some("recorded") => head,
        _ => return Err("the documents file opens with an object recorded".to_owned()),
    };
    let documents = members
        .map(|(path, document)| match (path.to_str(), &document) {
            (Some(path), Value::String(document)) => document
                .to_str()
                .map(|document| (path.to_owned(), document.to_owned()))
                .ok_or_else(|| format!("the document {path} is text")),
            _ => Err(format!(
                "a document is a text under its path, not {document:?}"
            )),
        })
        .collect::<Result<_, _>>()?;
    Ok(Recorded { head, documents })
}

pub(crate) fn object(text: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(document)) => Ok(document),
        Ok(other) => Err(format!("a recorded file is an object, not {other:?}")),
        Err(why) => Err(format!(
            "a recorded file is JSON with distinct keys: {why:?}"
        )),
    }
}

pub(crate) fn text_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// The member `name` of the documents file's `recorded` object.
pub(crate) fn head(name: &str) -> &'static str {
    text_of(RECORDED.head.get(name))
        .unwrap_or_else(|| panic!("the documents file records a text {name}"))
}

/// Each recorded document's repository path and text, in the file's order.
pub(crate) fn documents() -> impl Iterator<Item = (&'static str, &'static str)> {
    RECORDED
        .documents
        .iter()
        .map(|(path, document)| (path.as_str(), document.as_str()))
}

/// # Panics
///
/// `document` panics when the documents file records no document at `path`.
pub(crate) fn document(path: &str) -> &'static str {
    documents()
        .find(|&(recorded, _)| recorded == path)
        .map(|(_, document)| document)
        .unwrap_or_else(|| panic!("the documents file records {path}"))
}

/// `admitted` returns `values` as an object when its `recorded` member names [`DOCUMENTS_FILE`], the
/// SHA-256 of that file's bytes, and the commit and the script blob that file records. The error names
/// the first of those members, in that order, that differs.
pub(crate) fn admitted(values: &str) -> Result<Object, String> {
    let values = object(values)?;
    let Some(Value::Object(named)) = values.get("recorded") else {
        return Err("a values file holds an object recorded".to_owned());
    };
    let digest = python::hexdigest(DOCUMENTS.as_bytes());
    for (key, expected) in [
        ("documents", DOCUMENTS_FILE),
        ("documents_sha256", digest.as_str()),
        ("commit", head("commit")),
        ("script", head("script")),
    ] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the values file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    Ok(values)
}

pub(crate) struct Row<'v> {
    pub(crate) name: &'v str,
    pub(crate) used: &'v str,
    pub(crate) input: &'v str,
    pub(crate) pair: Option<&'v str>,
    pub(crate) result: &'v Value,
}

/// # Panics
///
/// `rows` panics when `values` holds no array `rows` of objects with a text `name`, `use` and `input`
/// and a `result`, when a row holds a `pair` that is no text, when a row holds a key other than
/// `pattern`, `name`, `use`, `input`, `pair` and `result`, or when two rows hold one `use` and one
/// `name`.
pub(crate) fn rows(values: &Object) -> Vec<Row<'_>> {
    let Some(Value::Array(rows)) = values.get("rows") else {
        panic!("the values file holds an array rows");
    };
    let found: Vec<Row<'_>> = rows
        .iter()
        .map(|row| {
            let Value::Object(row) = row else {
                panic!("a row is an object, not {row:?}");
            };
            for (key, _) in row.iter() {
                assert!(
                    matches!(
                        key.to_str(),
                        Some("pattern" | "name" | "use" | "input" | "pair" | "result")
                    ),
                    "the row {row:?} holds the key {key:?}"
                );
            }
            let field = |key| {
                text_of(row.get(key))
                    .unwrap_or_else(|| panic!("the row {row:?} holds a text {key}"))
            };
            Row {
                name: field("name"),
                used: field("use"),
                input: field("input"),
                pair: row.get("pair").map(|_| field("pair")),
                result: row
                    .get("result")
                    .unwrap_or_else(|| panic!("the row {row:?} holds a result")),
            }
        })
        .collect();
    let mut named = BTreeSet::new();
    for row in &found {
        assert!(
            named.insert((row.used, row.name)),
            "two rows of the use {} are named {:?}",
            row.used,
            row.name
        );
    }
    found
}

/// `rests` takes the common head and tail off `one` and `other` and returns what remains of each.
fn rests<'t>(one: &'t str, other: &'t str) -> (&'t str, &'t str) {
    let head: usize = one
        .chars()
        .zip(other.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let (one, other) = (&one[head..], &other[head..]);
    let tail: usize = one
        .chars()
        .rev()
        .zip(other.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (&one[..one.len() - tail], &other[..other.len() - tail])
}

/// `one_apart` returns true when the rests [`rests`] gives hold one character and at most one
/// character, in either order, or when both rests are runs of one repeated character each, of one
/// length.
pub(crate) fn one_apart(one: &str, other: &str) -> bool {
    let (one, other) = rests(one, other);
    let (one, other): (Vec<char>, Vec<char>) = (one.chars().collect(), other.chars().collect());
    let run = |part: &[char]| part.iter().all(|c| *c == part[0]);
    match (one.len(), other.len()) {
        (0, 0) => false,
        (0, 1) | (1, 0) | (1, 1) => true,
        (a, b) => a == b && run(&one) && run(&other),
    }
}

fn shown(row: &Row<'_>) -> Value {
    if row.used != "visible" {
        return row.result.clone();
    }
    let Value::Array(lines) = row.result else {
        panic!("the row {:?} holds an array of visible lines", row.name);
    };
    Value::Array(
        lines
            .iter()
            .map(|line| match line {
                Value::Array(pair)
                    if matches!(pair.as_slice(), [Value::Integer(_), Value::String(_)]) =>
                {
                    pair[0].clone()
                }
                _ => panic!(
                    "the row {:?} holds each visible line as a number and a text, not {line:?}",
                    row.name
                ),
            })
            .collect(),
    )
}

fn echoed(value: &Value, from: &str, to: &str) -> Value {
    match value {
        Value::String(text) => text.to_str().map_or_else(
            || value.clone(),
            |text| Value::String(text.replace(from, to).into()),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| echoed(item, from, to)).collect())
        }
        other => other.clone(),
    }
}

/// Whether `one` equals `other`, or both are arrays of one length whose items pass `copied` in
/// order, or both are texts whose [`rests`] are `edit`.
fn copied(one: &Value, other: &Value, edit: (&str, &str)) -> bool {
    match (one, other) {
        _ if one == other => true,
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(one, other)| copied(one, other, edit))
        }
        (Value::String(one), Value::String(other)) => one
            .to_str()
            .zip(other.to_str())
            .is_some_and(|(one, other)| rests(one, other) == edit),
        _ => false,
    }
}

/// The count of rows that name a pair.
///
/// # Panics
///
/// `pairs_hold` panics where a row names a pair that no row of its use holds, where [`one_apart`]
/// returns false for the two inputs, where `shown(row) == shown(other)`, where `shown` rejects a
/// `visible` result, where [`copied`] accepts the two shown results for the inputs' rests, or where
/// [`echoed`] with a nonempty rest of one input, in either direction, turns one shown result into the
/// other.
pub(crate) fn pairs_hold(rows: &[Row<'_>]) -> usize {
    let mut paired = 0;
    for row in rows {
        let Some(pair) = row.pair else { continue };
        let other = rows
            .iter()
            .find(|other| other.name == pair && other.used == row.used)
            .unwrap_or_else(|| panic!("the row {:?} has its pair {pair:?}", row.name));
        assert!(
            one_apart(row.input, other.input),
            "{:?} and {:?} differ in one character",
            row.input,
            other.input
        );
        let (found, expected) = (shown(row), shown(other));
        assert_ne!(found, expected, "{:?} and {pair:?}", row.name);
        let (from, to) = rests(row.input, other.input);
        assert!(
            !copied(&found, &expected, (from, to))
                && (from.is_empty() || echoed(&found, from, to) != expected)
                && (to.is_empty() || echoed(&expected, to, from) != found),
            "{:?} and {pair:?} differ in the echoed input alone",
            row.name
        );
        paired += 1;
    }
    paired
}

pub(crate) fn text(text: &str) -> Value {
    Value::String(text.into())
}

pub(crate) fn spanned(input: &str, ranges: Vec<Range<usize>>) -> Value {
    Value::Array(
        ranges
            .into_iter()
            .map(|range| Value::Array(vec![text(&input[..range.start]), text(&input[range])]))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::{object, pairs_hold, rows};
    use crate::json::Object;

    fn table(rows: &str) -> Object {
        object(&format!(r#"{{"rows": [{rows}]}}"#)).unwrap_or_else(|why| panic!("{why}"))
    }

    /// `caught` returns `Err` with the panic text for `String` and `&str` payloads, and an empty
    /// string for other panic payloads.
    fn caught<T>(call: impl FnOnce() -> T) -> Result<T, String> {
        catch_unwind(AssertUnwindSafe(call)).map_err(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|why| (*why).to_owned()))
                .unwrap_or_default()
        })
    }

    fn held(rows: &str) -> Result<usize, String> {
        let values = table(rows);
        caught(|| pairs_hold(&super::rows(&values)))
    }

    fn refusal(rows: &str) -> String {
        held(rows).expect_err("the rows are refused")
    }

    const PLAIN: &str = r#"{"name": "plain", "use": "tagged", "input": "plain", "pair": "bracket", "result": true}"#;
    const BRACKET: &str =
        r#"{"name": "bracket", "use": "tagged", "input": "pl<in", "result": false}"#;

    #[test]
    fn a_pair_whose_results_differ_passes_and_a_row_with_no_pair_key_is_unpaired() {
        let values = table(&format!("{PLAIN}, {BRACKET}"));
        let found = rows(&values);
        assert_eq!(found[1].pair, None);
        assert_eq!(pairs_hold(&found), 1);
    }

    #[test]
    fn one_name_under_two_uses_is_accepted() {
        let values = table(concat!(
            r#"{"name": "a", "use": "lines", "input": "a", "result": ["a"]},"#,
            r#"{"name": "a", "use": "line_ends", "input": "a", "result": []}"#,
        ));
        assert_eq!(rows(&values).len(), 2);
    }

    #[test]
    fn two_rows_of_one_use_and_name_are_refused_in_either_order() {
        let one = r#"{"name": "a", "use": "lines", "input": "a", "result": ["a"]}"#;
        let other = r#"{"name": "a", "use": "lines", "input": "b", "result": ["b"]}"#;
        for order in [format!("{one}, {other}"), format!("{other}, {one}")] {
            let why = refusal(&order);
            assert!(
                why.contains(r#"two rows of the use lines are named "a""#),
                "{why}"
            );
        }
    }

    #[test]
    fn a_row_with_a_misspelled_key_is_refused() {
        let why =
            refusal(r#"{"name": "a", "use": "lines", "input": "", "pare": "b", "result": [""]}"#);
        assert!(why.contains("holds the key"), "{why}");
    }

    #[test]
    fn a_row_whose_pair_is_no_text_is_refused() {
        let why =
            refusal(r#"{"name": "a", "use": "lines", "input": "", "pair": null, "result": [""]}"#);
        assert!(why.contains("holds a text pair"), "{why}");
    }

    #[test]
    fn a_row_without_a_result_is_refused() {
        let why = refusal(r#"{"name": "a", "use": "lines", "input": ""}"#);
        assert!(why.contains("holds a result"), "{why}");
    }

    #[test]
    fn a_visible_line_other_than_a_number_and_a_text_is_refused_by_its_row_s_name() {
        let other =
            r#"{"name": "other", "use": "visible", "input": "b", "result": [[0, "b"], [1, ""]]}"#;
        let valid = held(&format!(
            r#"{{"name": "lines", "use": "visible", "input": "a", "pair": "other", "result": [[0, "a"]]}}, {other}"#
        ));
        assert_eq!(valid, Ok(1));
        for line in [r#"[]"#, "2", r#"[2, "a", "b"]"#, r#"["a", 2]"#] {
            let why = refusal(&format!(
                r#"{{"name": "lines", "use": "visible", "input": "a", "pair": "other", "result": [{line}]}}, {other}"#
            ));
            assert!(
                why.contains(r#"the row "lines" holds each visible line as a number and a text"#),
                "{line}: {why}"
            );
        }
        let why = refusal(&format!(
            r#"{{"name": "lines", "use": "visible", "input": "a", "pair": "other", "result": [[0, "a"]]}}, {}"#,
            other.replace(r#"[[0, "b"], [1, ""]]"#, r#"[[0]]"#)
        ));
        assert!(
            why.contains(r#"the row "other" holds each visible line as a number and a text"#),
            "{why}"
        );
        let empty = held(&format!(
            r#"{{"name": "lines", "use": "visible", "input": "a", "pair": "other", "result": []}}, {other}"#
        ));
        assert_eq!(empty, Ok(1));
    }

    #[test]
    fn a_pair_named_by_no_row_is_refused() {
        assert!(refusal(PLAIN).contains("has its pair"));
    }

    #[test]
    fn a_pair_more_than_one_character_apart_is_refused() {
        let why = refusal(&format!("{PLAIN}, {}", BRACKET.replace("pl<in", "p<<in")));
        assert!(why.contains("differ in one character"), "{why}");
    }

    #[test]
    fn a_pair_of_one_result_is_refused() {
        let why = refusal(&format!("{PLAIN}, {}", BRACKET.replace("false", "true")));
        assert!(why.contains(r#""plain" and "bracket""#), "{why}");
        assert!(!why.contains("differ in"), "{why}");
    }

    #[test]
    fn an_insertion_echoed_in_the_result_is_refused_in_either_direction() {
        let short = r#"{"name": "short", "use": "unlinked", "input": "ab", "result": "ab"}"#;
        let long = r#"{"name": "long", "use": "unlinked", "input": "axb", "result": "axb"}"#;
        for (row, other, pair) in [(short, long, "long"), (long, short, "short")] {
            let why = refusal(&format!("{}, {other}", paired(row, pair)));
            assert!(why.contains("differ in the echoed input alone"), "{why}");
        }
    }

    #[test]
    fn a_substitution_echoed_at_one_of_two_places_is_refused() {
        let why = refusal(concat!(
            r#"{"name": "a", "use": "marks", "input": "<a id=\"a\"></a>\n# a\n", "pair": "b", "result": [[0, "a", 0], [1, "a", 1]]},"#,
            r#"{"name": "b", "use": "marks", "input": "<a id=\"b\"></a>\n# a\n", "result": [[0, "b", 0], [1, "a", 1]]}"#,
        ));
        assert!(why.contains("differ in the echoed input alone"), "{why}");
    }

    fn paired(row: &str, pair: &str) -> String {
        row.replacen(
            ", \"result\"",
            &format!(", \"pair\": \"{pair}\", \"result\""),
            1,
        )
    }

    /// Each result echoes its input twice, so converting one result to the other takes two
    /// applications of the inputs' edit, and the refusal comes from the comparison of a result with
    /// the other result's echo. The control passes because the second occurrence differs from the
    /// expected echo. The substitution's results stand in a nested array and hold a `b` of their
    /// own: replacing `a` with `b` turns the first result into the second, and replacing `b` with
    /// `a` in the second gives another text than the first, so each order of the pair is refused
    /// by one comparison.
    #[test]
    fn an_input_echoed_at_two_places_of_a_result_is_refused_in_either_direction() {
        for (short, long, other) in [
            (
                r#"{"name": "short", "use": "unlinked", "input": "ab", "result": "ab ab"}"#,
                r#"{"name": "long", "use": "unlinked", "input": "axb", "result": "axb axb"}"#,
                r#"{"name": "long", "use": "unlinked", "input": "axb", "result": "axb cd"}"#,
            ),
            (
                r#"{"name": "short", "use": "marks", "input": "a", "result": [[0, "xa-b-xa", 0]]}"#,
                r#"{"name": "long", "use": "marks", "input": "b", "result": [[0, "xb-b-xb", 0]]}"#,
                r#"{"name": "long", "use": "marks", "input": "b", "result": [[0, "xb-b-xc", 0]]}"#,
            ),
        ] {
            for rows in [
                format!("{}, {long}", paired(short, "long")),
                format!("{}, {short}", paired(long, "short")),
            ] {
                let why = refusal(&rows);
                assert!(why.contains("differ in the echoed input alone"), "{why}");
            }
            for rows in [
                format!("{}, {other}", paired(short, "long")),
                format!("{}, {short}", paired(other, "short")),
            ] {
                assert_eq!(held(&rows), Ok(1), "{rows}");
            }
        }
    }

    /// The two results differ by the inputs' edit at their middle place alone, and each holds the
    /// other input's character elsewhere, so a replacement of every `a` or every `b` gives a third
    /// text: the refusal comes from the test for a copied result.
    #[test]
    fn a_result_that_copies_the_inputs_edit_at_one_place_is_refused_in_either_direction() {
        let one = r#"{"name": "one", "use": "unlinked", "input": "a", "result": "a-a-b"}"#;
        let other = r#"{"name": "other", "use": "unlinked", "input": "b", "result": "a-b-b"}"#;
        let apart = r#"{"name": "other", "use": "unlinked", "input": "b", "result": "a-b-c"}"#;
        for rows in [
            format!("{}, {other}", paired(one, "other")),
            format!("{}, {one}", paired(other, "one")),
        ] {
            let why = refusal(&rows);
            assert!(why.contains("differ in the echoed input alone"), "{why}");
        }
        for rows in [
            format!("{}, {apart}", paired(one, "other")),
            format!("{}, {one}", paired(apart, "one")),
        ] {
            assert_eq!(held(&rows), Ok(1), "{rows}");
        }
    }

    #[test]
    fn a_visible_result_that_is_no_array_is_refused_by_its_row_s_name() {
        let other = r#"{"name": "other", "use": "visible", "input": "b", "result": [[0, "b"]]}"#;
        for result in [r#""a""#, "0", "null", r#"{"0": "a"}"#] {
            let why = refusal(&format!(
                r#"{{"name": "lines", "use": "visible", "input": "a", "pair": "other", "result": {result}}}, {other}"#
            ));
            assert!(
                why.contains(r#"the row "lines" holds an array of visible lines"#),
                "{result}: {why}"
            );
        }
    }

    #[test]
    fn a_values_file_of_another_outer_shape_is_refused() {
        for (text, why) in [
            ("[]", "a recorded file is an object"),
            ("{", "a recorded file is JSON with distinct keys"),
            (
                r#"{"rows": [], "rows": []}"#,
                "a recorded file is JSON with distinct keys",
            ),
        ] {
            let found = object(text).expect_err("the file is refused");
            assert!(found.contains(why), "{text}: {found}");
        }
        for (values, why) in [
            (r#"{}"#, "the values file holds an array rows"),
            (r#"{"rows": {}}"#, "the values file holds an array rows"),
            (r#"{"rows": [[]]}"#, "a row is an object"),
        ] {
            let values = object(values).unwrap_or_else(|why| panic!("{why}"));
            let found = caught(|| rows(&values).len()).expect_err("the rows are refused");
            assert!(found.contains(why), "{found}");
        }
        let empty = object(r#"{"rows": []}"#).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(rows(&empty).len(), 0);
    }
}
