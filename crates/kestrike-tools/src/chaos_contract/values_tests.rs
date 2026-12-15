use super::{digests, inside, number, out_of_range, positive, rows_by_id, text, under};
use crate::json::{self, Text, Value};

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
fn number_takes_an_integer_of_any_size_and_a_finite_float_and_positive_one_above_zero() {
    let digits = "1".repeat(400);
    for (document, is_number, is_positive) in [
        ("true", false, false),
        ("0", true, false),
        ("-0.0", true, false),
        ("-1", true, false),
        ("1.0", true, true),
        (digits.as_str(), true, true),
        ("NaN", false, false),
        ("Infinity", false, false),
        ("1e999", false, false),
        (r#""1""#, false, false),
        ("null", false, false),
    ] {
        let parsed = value(document);
        assert_eq!(number(&parsed), is_number, "number of {document:.10}");
        assert_eq!(positive(&parsed), is_positive, "positive of {document:.10}");
    }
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
    assert!(digests(&value(&format!(
        r#"{{"a": "{digit}", "b": "{digit}"}}"#
    ))));
    assert!(!digests(&value(&format!(
        r#"{{"a": "{digit}", "b": "x"}}"#
    ))));
    assert!(!digests(&value(&format!(
        r#"{{"b": "x", "a": "{digit}"}}"#
    ))));
    assert!(!digests(&value(&format!(
        r#"{{"a": "{}"}}"#,
        "0".repeat(65)
    ))));
    assert!(!digests(&value(&format!(
        r#"{{"a": "{}"}}"#,
        "A".repeat(64)
    ))));
    assert!(!digests(&value(r#"{"a": 1}"#)));
}

#[test]
fn out_of_range_keeps_a_maximum_share_below_one_and_a_minimum_above_zero() {
    let sentence = |key: &str, number: &str| out_of_range(&Text::from(key), &value(number));
    let share = Some(
        "is a share: from 0 to 1, below 1 for a maximum and above 0 for a minimum, so that some run can miss it",
    );
    assert_eq!(sentence("max_share", "1"), share);
    assert_eq!(sentence("max_share", "1.0"), share);
    assert!(sentence("max_share", "0.5").is_none());
    assert_eq!(sentence("min_share", "0"), share);
    assert_eq!(sentence("min_share", "-0.0"), share);
    assert!(sentence("x_share", "1").is_none());
    assert_eq!(sentence("x_share", "1.5"), share);
    assert_eq!(
        sentence("min_runs", "0"),
        Some("is a minimum above 0: a minimum of 0 asks for nothing")
    );
    assert!(sentence("max_runs", "0").is_none());
    let quantile = Some("is a quantile above 0 and at most 1");
    assert_eq!(sentence("quantile", "0"), quantile);
    assert_eq!(sentence("quantile", "1.5"), quantile);
    assert!(sentence("quantile", "1").is_none());
    assert_eq!(sentence("other", "-1"), Some("is a number of at least 0"));
    assert_eq!(
        sentence("x_share", "-0.5"),
        Some("is a number of at least 0")
    );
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
    assert!(under(&Text::from("a/b"), &frozen(&["x", "a"])));
    assert!(!under(&Text::from("a"), &frozen(&[])));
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
