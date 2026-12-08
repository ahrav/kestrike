use super::{ParseError, nesting, parse, row_digest, same, stamp};
use crate::json::{self, Value};

fn nested(levels: usize) -> Vec<u8> {
    let mut document = "[".repeat(levels);
    document.push_str(&"]".repeat(levels));
    document.into_bytes()
}

#[test]
fn parse_reads_the_nesting_bound_and_refuses_one_level_past_it() {
    let value = parse(&nested(256)).expect("256 levels read");
    assert_eq!(nesting(&value), 256);
    assert_eq!(parse(&nested(257)), Err(ParseError::Deep));
    assert_eq!(parse(&nested(1001)), Err(ParseError::Deep));
    assert_eq!(nesting(&Value::Null), 0);
}

#[test]
fn parse_refuses_a_member_named_twice_with_the_first_80_code_points_of_its_name() {
    let name = "n".repeat(100);
    let document = format!(r#"{{"a": {{"{name}": 1, "{name}": 2}}}}"#);
    let refused = parse(document.as_bytes()).expect_err("a repeated member");
    assert_eq!(refused.class(), "ValueError");
    assert_eq!(
        refused.to_string(),
        format!("the member '{}' stands twice in one object", "n".repeat(80))
    );
}

#[test]
fn parse_refuses_bytes_that_are_no_utf8_and_a_byte_order_mark() {
    assert_eq!(parse(b"[1, \xff]"), Err(ParseError::Unicode(4)));
    assert!(matches!(
        parse("\u{feff}{}".as_bytes()),
        Err(ParseError::Syntax(_))
    ));
    assert!(parse(b"NaN").is_ok());
}

#[test]
fn stamp_takes_a_real_padded_time_and_refuses_each_field_out_of_range() {
    let taken = |text: &str| stamp(&Value::String(text.into()));
    assert!(taken("2024-02-29T23:59:59Z"));
    assert!(taken("9999-12-31T23:59:59Z"));
    for refused in [
        "0000-01-01T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-02-29T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-01-01T24:00:00Z",
        "2026-01-01T00:60:00Z",
        "2026-01-01T00:00:60Z",
        "2026-01-01T00:00:00Z\n",
        "2026-01-01 00:00:00Z",
    ] {
        assert!(!taken(refused), "{refused} is no padded time");
    }
    assert!(!stamp(&Value::Null));
}

#[test]
fn row_digest_leaves_out_the_top_status_alone_and_same_tells_one_from_one_point_zero() {
    let row = |text: &str| match json::parse(text).expect("JSON") {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    };
    assert_eq!(
        row_digest(&row(r#"{"id": "a", "status": "held", "x": {"status": 1}}"#)),
        row_digest(&row(r#"{"x": {"status": 1}, "id": "a"}"#))
    );
    assert_ne!(
        row_digest(&row(r#"{"id": "a", "x": {"status": 1}}"#)),
        row_digest(&row(r#"{"id": "a", "x": {}}"#))
    );
    let value = |text: &str| json::parse(text).expect("JSON");
    assert!(!same(&value("1"), &value("1.0")));
    assert!(!same(&value("1"), &value("true")));
    assert!(!same(&value("0.0"), &value("-0.0")));
    assert!(same(&value("NaN"), &value("NaN")));
}
