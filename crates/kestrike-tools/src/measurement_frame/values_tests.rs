use super::*;
use crate::hit_gate::Kind;
use crate::json::Value;
use crate::measurement_frame::vocabulary::tests::{items, members, recorded};
use crate::text::Text;

const TESTS: [(&str, ValueTest); 6] = [
    ("text", text),
    ("digest", digest),
    ("is_pin", is_pin),
    ("is_ref", is_ref),
    ("fraction", fraction),
    ("texts", texts),
];

fn result(value: &Value) -> bool {
    match value {
        Value::Bool(result) => *result,
        other => panic!("a recorded result, not {other:?}"),
    }
}

fn check<'a>(name: &str, test: ValueTest, rows: impl IntoIterator<Item = (&'a Value, bool)>) {
    let mut outcomes = [false; 2];
    for (input, expected) in rows {
        assert_eq!(test(input), expected, "{name} on {input:?}");
        outcomes[usize::from(expected)] = true;
    }
    assert_eq!(
        outcomes, [true; 2],
        "{name} takes one input and refuses another"
    );
}

#[test]
fn each_value_test_gives_the_recorded_result_on_each_kind_of_value() {
    let inputs = items(recorded("inputs"));
    let results = members(recorded("values"));
    for (name, test) in TESTS {
        let results = items(results.get(name).expect("the test is recorded"));
        assert_eq!(results.len(), inputs.len(), "{name}");
        check(name, test, inputs.iter().zip(results.iter().map(result)));
    }
}

#[test]
fn each_value_test_gives_the_recorded_result_on_its_own_rows() {
    let rows = members(recorded("extra"));
    for (name, test) in TESTS {
        let rows = items(rows.get(name).expect("the test's rows are recorded"));
        check(
            name,
            test,
            rows.iter().map(|row| match items(row) {
                [input, expected] => (input, result(expected)),
                other => panic!("a row of an input and a result, not {other:?}"),
            }),
        );
    }
}

#[test]
fn each_header_key_gives_the_recorded_result_on_each_kind_of_value() {
    let keys: Vec<&str> = items(
        members(recorded("constants"))
            .get("VALUES")
            .expect("the keys"),
    )
    .iter()
    .map(|key| match key {
        Value::String(key) => key.to_str().expect("a key of ASCII"),
        other => panic!("a key, not {other:?}"),
    })
    .collect();
    let table: Vec<&str> = TABLE.iter().map(|(key, _)| *key).collect();
    assert_eq!(table, keys);
    let inputs = items(recorded("inputs"));
    let results = members(recorded("VALUES"));
    for key in keys {
        let test = VALUES.get(key).expect("each recorded key has a test");
        let results = items(results.get(key).expect("the key's results are recorded"));
        check(key, test, inputs.iter().zip(results.iter().map(result)));
    }
}

#[test]
fn a_key_outside_the_header_has_no_test() {
    for key in ["rates", "RATE", "rate ", "", "c_pages", "envelope"] {
        assert!(VALUES.get(key).is_none(), "{key:?}");
    }
    assert!(VALUES.get("rate").is_some());
}

#[test]
fn malformed_records_are_refused_with_the_prefix_and_the_message() {
    let refusal = malformed(&Text::from("the frame names no classes"));
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &Text::from("malformed measurement records: the frame names no classes")
    );
}
