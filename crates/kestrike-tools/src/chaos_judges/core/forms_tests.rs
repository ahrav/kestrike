use super::{
    ParseError, identity, nesting, parse, row_digest, rule_digest, same, stamp, without_wall_clock,
};
use crate::json::{self, Text, Value};

fn nested(levels: usize) -> Vec<u8> {
    let mut document = "[".repeat(levels);
    document.push_str(&"]".repeat(levels));
    document.into_bytes()
}

fn objects(levels: usize) -> Vec<u8> {
    let mut document = r#"{"a": [], "b": "#.repeat(levels - 1);
    document.push_str("{}");
    document.push_str(&"}".repeat(levels - 1));
    document.into_bytes()
}

#[test]
fn parse_reads_the_nesting_bound_and_refuses_one_level_past_it() {
    let value = parse(&nested(992)).expect("992 levels read");
    assert_eq!(nesting(&value), 992);
    assert_eq!(parse(&nested(993)), Err(ParseError::Deep));
    assert_eq!(parse(&nested(1001)), Err(ParseError::Deep));
    let value = parse(&objects(991)).expect("991 levels of objects read");
    assert_eq!(nesting(&value), 991);
    let refused = parse(&objects(992)).expect_err("992 levels of objects");
    assert_eq!(refused, ParseError::Deep);
    assert_eq!(refused.class(), "ValueError");
    assert_eq!(
        refused.to_string(),
        "the document nests deeper than the parser reads"
    );
    assert_eq!(nesting(&Value::Null), 0);
    assert_eq!(nesting(&json::parse("[1, 2, {}, []]").expect("JSON")), 2);
    assert_eq!(
        nesting(&json::parse(r#"[[], [[[]]], {"a": {}}]"#).expect("JSON")),
        4
    );
}

#[test]
fn parse_refuses_a_member_named_twice_with_the_first_80_code_points_of_its_name() {
    let name = "n".repeat(100);
    let document = format!(r#"{{"a": {{"{name}": 1, "{name}": 2}}}}"#);
    let refused = parse(document.as_bytes()).expect_err("a repeated member");
    let ParseError::Repeated(stored) = &refused else {
        panic!("a repeated name")
    };
    assert_eq!(stored, &Text::from(name));
    assert_eq!(refused.to_string(), refused.try_words().unwrap());
    assert_eq!(refused.class(), "ValueError");
    assert_eq!(
        refused.try_words().unwrap(),
        format!("the member '{}' stands twice in one object", "n".repeat(80))
    );
}

#[test]
fn parse_refuses_bytes_that_are_no_utf8_a_byte_order_mark_and_an_integer_past_4300_digits() {
    let refused = parse(b"[1, \xff]").expect_err("no UTF-8");
    let words = "'utf-8' codec can't decode byte 0xff in position 4: invalid start byte";
    assert_eq!(
        refused,
        ParseError::Raised("UnicodeDecodeError", words.to_owned())
    );
    assert_eq!(refused.class(), "UnicodeDecodeError");
    let refused = parse("\u{feff}{}".as_bytes()).expect_err("a byte order mark");
    assert!(
        matches!(refused, ParseError::Raised("JSONDecodeError", _)),
        "{refused:?}"
    );
    assert_eq!(refused.class(), "JSONDecodeError");
    assert!(parse(b"NaN").is_ok());
    assert!(matches!(
        parse("1".repeat(4300).as_bytes()),
        Ok(Value::Integer(_))
    ));
    for document in ["1".repeat(4301), format!("[-{}]", "1".repeat(4301))] {
        let refused = parse(document.as_bytes()).expect_err("4301 digits");
        assert!(
            matches!(refused, ParseError::Raised("ValueError", _)),
            "{refused:?}"
        );
        assert_eq!(refused.class(), "ValueError");
    }
}

#[test]
fn stamp_takes_a_real_padded_time_and_refuses_each_field_out_of_range() {
    let taken = |text: &str| stamp(&Value::String(text.into()));
    assert!(taken("2024-02-29T23:59:59Z"));
    assert!(taken("2000-02-29T00:00:00Z"));
    assert!(taken("0001-01-01T00:00:00Z"));
    assert!(taken("9999-12-31T23:59:59Z"));
    for refused in [
        "0000-01-01T00:00:00Z",
        "2026-00-01T00:00:00Z",
        "2026-01-00T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-02-29T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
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
    assert_eq!(
        row_digest(&row(r#"{"z": "\u00e9", "status": "open", "n": -0.0}"#)),
        "55907ec1c6d1966d22e34097499114abb6c39767d7882120375efaf85bea97ed"
    );
    let value = |text: &str| json::parse(text).expect("JSON");
    assert!(!same(&value("1"), &value("1.0")));
    assert!(!same(&value("1"), &value("true")));
    assert!(!same(&value("0.0"), &value("-0.0")));
    assert!(same(&value("NaN"), &value("NaN")));
    assert!(same(
        &value(r#"{"b": {"y": 1, "x": 2}, "a": [1, 2]}"#),
        &value(r#"{"a": [1, 2], "b": {"x": 2, "y": 1}}"#)
    ));
    assert!(!same(&value("[1, 2]"), &value("[2, 1]")));
}

#[test]
fn identity_reads_a_version_2_violation_key_and_gives_no_code_for_any_other_form() {
    let digest = "ab".repeat(32);
    let rest = |version: &str, variant: &str, obligation: &str| {
        format!(
            "{version}{variant}{obligation}{}{digest}{}",
            "0".repeat(8),
            "0".repeat(10)
        )
    };
    let read = |key: &str| identity(&Text::from(key));
    let violation = Text::from("violation");
    assert_eq!(
        read(&format!("violation: {}", rest("02", "01", "1f"))),
        (violation.clone(), Some(31), Some(digest.clone()))
    );
    assert_eq!(
        read(&format!("violation: {}", rest("02", "02", "0a"))),
        (violation.clone(), Some(10), Some(digest.clone()))
    );
    assert_eq!(
        read(&format!("violation: {}", rest("02", "04", "1f"))),
        (violation.clone(), Some(0), None)
    );
    let long = rest("02", "01", "1f");
    for refused in [
        rest("03", "01", "1f"),
        rest("02", "03", "1f"),
        rest("02", "01", "1F"),
        rest("02", "01", "1g"),
        long[..87].to_owned(),
        format!("{long}0"),
        String::new(),
    ] {
        let key = format!("violation: {refused}");
        assert_eq!(read(&key), (violation.clone(), None, None), "{key}");
    }
    assert_eq!(
        read(&format!("other: {long}")),
        (Text::from("other"), None, None)
    );
    assert_eq!(read("violation"), (violation, None, None));
}

#[test]
fn without_wall_clock_drops_the_four_keys_at_every_depth_and_keeps_member_order() {
    let value = json::parse(
        r#"{"b": 1, "elapsed_s": 2, "a": {"busy_us": 3, "z": [{"runs_per_s": 4, "k": 5}], "operations_per_s": 6}}"#,
    )
    .expect("JSON");
    assert_eq!(
        json::line(&without_wall_clock(&value)),
        r#"{"b": 1, "a": {"z": [{"k": 5}]}}"#
    );
}

#[test]
fn copying_and_quoting_the_deepest_judge_record_keeps_its_leaf_and_member_order() {
    let depth = super::LEVELS - 1;
    let value =
        "{\"z\":".repeat(depth) + r#"["\ud800", "\u0378", "'", -0.0]"# + &",\"a\":0}".repeat(depth);
    let value = json::parse(&value).expect("within the judge's nesting bound");
    let mut copy = value.try_clone().expect("copied");
    let Value::Object(root) = &mut copy else {
        panic!("object")
    };
    root.try_insert(Text::from("a"), Value::Null).unwrap();
    assert!(!super::try_same(&value, &copy).unwrap());
    let detail = super::super::values::try_shown(&value).expect("quoted");
    let expected =
        "{'z': ".repeat(depth) + r#"['\ud800', '\u0378', "'", -0.0]"# + &", 'a': 0}".repeat(depth);
    assert_eq!(detail, expected);
}

#[test]
fn a_suspect_class_preserves_a_surrogate_before_the_first_separator() {
    let key = Text::from_code_points([0xdc80, 0x3a, 0x20, 0x61]).unwrap();
    let (class, code, digest) = super::try_identity(&key).unwrap();
    assert_eq!(class, Text::from_code_points([0xdc80]).unwrap());
    assert_eq!((code, digest), (None, None));
    assert!(!super::identity_class_is(&key, ""));
    assert!(super::identity_class_is(
        &Text::from("other: a: b"),
        "other"
    ));
}

#[test]
fn rule_digest_hashes_the_utf8_bytes_and_gives_none_for_a_lone_surrogate() {
    assert_eq!(
        rule_digest(&Text::from("abc")).as_deref(),
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    let lone = Text::from_code_points([0x61, 0xd800]).expect("code points");
    assert_eq!(rule_digest(&lone), None);
}

#[test]
fn a_refused_reservation_of_the_reader_or_of_the_nesting_check_is_a_memory_error_without_words() {
    let text = format!("[{}]", vec!["0"; 1 << 16].join(","));
    let refused = crate::heap::limited(1 << 16, || parse(text.as_bytes()).err());
    let refused = refused.expect("the reader's reservation is refused");
    assert!(matches!(refused, ParseError::Memory(_)), "{refused:?}");
    assert!(refused.memory());
    assert_eq!(
        (refused.class(), refused.to_string().as_str()),
        ("MemoryError", "")
    );

    let value = json::parse(&text).expect("JSON");
    let walked = crate::heap::limited(1 << 16, || super::nesting_reserved(&value).is_err());
    assert!(walked, "the walk's reservation is refused");
    assert_eq!(super::nesting_reserved(&value).ok(), Some(1));
}

/// The document holds each form the reader reserves for: a long string, escapes, a key index
/// of 80 members, an integer past the digits a value holds in place, a long float token, a
/// long array and nested containers. `parse` runs under `crate::heap::limited`, where an
/// infallible request above the limit ends the test executable through the allocation error
/// handler, so the case passes only if every request of the read above each limit is a
/// fallible reservation.
#[test]
fn the_read_returns_a_value_or_a_memory_error_under_every_limit_on_a_request() {
    let members: Vec<String> = (0..80).map(|at| format!(r#""k{at:02}": {at}"#)).collect();
    let text = format!(
        r#"{{"text": "{}", "escaped": "a\u00e9\ud83d\ude00\n{}", "long": -{}, "float": 1.{}e2,
            "items": [{}], "nested": [[[{{"a": [null, true, false, -0.5]}}]]],
            "members": {{{}}}}}"#,
        "x".repeat(300),
        "y".repeat(40),
        "7".repeat(100),
        "5".repeat(80),
        vec!["0"; 5_000].join(","),
        members.join(", "),
    );
    let whole = parse(text.as_bytes()).expect("the document reads without a limit");
    let mut limits = vec![0];
    for shift in 0..=20 {
        limits.extend([(1_usize << shift) - 1, 1 << shift, (1 << shift) + 1]);
    }
    let mut refused = 0;
    for limit in limits {
        let read = crate::heap::limited(limit, || parse(text.as_bytes()));
        match read {
            Ok(value) => assert_eq!(value, whole, "{limit}"),
            Err(error) => {
                assert!(error.memory(), "{limit}: {error:?}");
                refused += 1;
            }
        }
    }
    assert!(refused > 30, "{refused} limits refused the read");
    let read = crate::heap::limited(0, || parse(text.as_bytes()).err());
    assert!(read.is_some_and(|error| error.memory()));
}
