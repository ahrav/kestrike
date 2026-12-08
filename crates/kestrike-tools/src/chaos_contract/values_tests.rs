use super::{Parameters, Table, digests, inside, out_of_range, rows_by_id, text, under};
use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Object, Text, Value};

fn value(document: &str) -> Value {
    json::parse(document).expect("JSON")
}

fn string(text: &str) -> Value {
    Value::String(text.into())
}

#[test]
fn text_needs_a_code_point_outside_python_white_space() {
    for blank in ["", " ", "\u{1f}", "\u{a0}", "\u{3000}"] {
        assert!(!text(&string(blank)), "{blank:?} is no text");
    }
    for word in ["\u{200b}", "\u{feff}", "a"] {
        assert!(text(&string(word)), "{word:?} is text");
    }
    assert!(!text(&Value::Null));
}

#[test]
fn digests_take_one_final_line_feed_and_refuse_two() {
    let digit = "0".repeat(64);
    assert!(digests(&value(&format!(r#"{{"a": "{digit}"}}"#))));
    assert!(digests(&value(&format!(r#"{{"a": "{digit}\n"}}"#))));
    assert!(!digests(&value(&format!(r#"{{"a": "{digit}\n\n"}}"#))));
    assert!(!digests(&value(&format!(
        r#"{{"a": "{}"}}"#,
        "0".repeat(63)
    ))));
    assert!(!digests(&value(&format!(r#"{{" ": "{digit}"}}"#))));
    assert!(!digests(&value("{}")));
}

#[test]
fn out_of_range_keeps_a_maximum_share_below_one_and_a_minimum_above_zero() {
    let sentence = |key: &str, number: &str| out_of_range(&Text::from(key), &value(number));
    assert!(sentence("max_share", "1").is_some());
    assert!(sentence("max_share", "1.0").is_some());
    assert!(sentence("max_share", "0.5").is_none());
    assert!(sentence("min_share", "-0.0").is_some());
    assert!(sentence("x_share", "1").is_none());
    assert!(sentence("x_share", "1.5").is_some());
    assert!(sentence("min_runs", "0").is_some());
    assert!(sentence("max_runs", "0").is_none());
    assert!(sentence("quantile", "0").is_some());
    assert!(sentence("quantile", "1").is_none());
    assert_eq!(sentence("other", "-1"), Some("is a number of at least 0"));
}

#[test]
fn inside_drops_empty_and_dot_components_and_refuses_a_parent_component() {
    for taken in ["a//b", ".", " /a", "a/ ..", "a\0b"] {
        assert!(inside(&string(taken)), "{taken:?} is inside");
    }
    for refused in ["a/..", "/a", "..", " ", "a/../b"] {
        assert!(!inside(&string(refused)), "{refused:?} is not inside");
    }
    let frozen = |entries: &[&str]| {
        entries
            .iter()
            .map(|entry| Text::from(*entry))
            .collect::<Vec<_>>()
    };
    assert!(!under(&Text::from("ab"), &frozen(&["a"])));
    assert!(under(&Text::from("a/b"), &frozen(&["a//"])));
    assert!(under(&Text::from("a"), &frozen(&["a/"])));
}

#[test]
fn rows_by_id_keeps_the_first_place_and_the_last_content_of_an_id() {
    let rows = rows_by_id(&value(
        r#"[{"id": "a", "n": 1}, {"id": "b"}, ["id"], {"id": 1}, {"id": "a", "n": 2}]"#,
    ));
    let ids: Vec<&Text> = rows.iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [&Text::from("a"), &Text::from("b")]);
    assert_eq!(
        rows.get(&Text::from("a")).and_then(|row| row.get("n")),
        Some(&value("2"))
    );
}

#[test]
fn unknown_and_parameters_write_their_findings_in_the_order_the_validator_reads() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    let Value::Object(fence) = value(r#"{"z": 1, "id": "f", "b": 2}"#) else {
        panic!("an object");
    };
    checker.unknown(Some(&Text::from("f")), Table::Fence, &fence);
    checker.parameters(
        None,
        Parameters::LoadDelivery,
        &value(r#"{"x": "a", "y": -1}"#),
    );
    checker.parameters(Some(&Text::new()), Parameters::Fault, &value("[]"));
    let findings: Vec<String> = checker.findings().iter().map(Text::to_string).collect();
    assert_eq!(
        findings,
        [
            "f: unknown-field: fence field 'b' is not part of the schema",
            "f: unknown-field: fence field 'z' is not part of the schema",
            "ledger: bad-parameter: load_delivery.x must be a number; only no field may hold text",
            "ledger: bad-parameter: load_delivery.y is a number of at least 0",
            "ledger: bad-parameter: fault must be an object",
        ]
    );
}
