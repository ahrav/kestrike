use crate::json::{DEPTH, Value, parse, whole};

#[test]
fn a_text_of_each_value_form_reads_as_that_value() {
    let value =
        parse(" {\"a\": [1, -2.5e3, \"x\", null, true, false], \"b\": {}} \n").expect("parses");
    let [a, b] = value.members(["a", "b"]).expect("two members");
    let items = a.items().expect("an array");
    assert_eq!(items.len(), 6);
    assert_eq!(items[0].whole(), Some(1));
    assert_eq!(items[1], Value::Number("-2.5e3".to_owned()));
    assert_eq!(items[2].text(), Some("x"));
    assert_eq!(
        items[3..],
        [Value::Null, Value::Bool(true), Value::Bool(false)]
    );
    assert_eq!(b, &Value::Object(Vec::new()));
    assert_eq!(value.member("b"), Some(b));
    assert_eq!(value.member("c"), None);
}

#[test]
fn a_repeated_member_an_escape_and_a_byte_behind_the_value_are_refused() {
    let refused = [
        "{\"a\":1,\"a\":2}",
        "{\"a\":{\"b\":1,\"b\":1}}",
        "\"a\\n\"",
        "\"a\u{1}\"",
        "1 2",
        "{\"a\":1}}",
        "",
        "[1,]",
        "{\"a\":1,}",
        "{a:1}",
        "{\"a\" 1}",
        "[1 2]",
        "nul",
        "\"open",
        "{\"a\":1",
    ];
    for text in refused {
        assert!(parse(text).is_err(), "{text}");
    }
    assert!(parse("{\"a\":1,\"b\":{\"a\":2}}").is_ok());
}

#[test]
fn a_number_matches_the_json_grammar() {
    for text in ["0", "-0", "10", "1.5", "1e9", "1E-9", "0.0", "-12.50e+3"] {
        assert_eq!(parse(text), Ok(Value::Number(text.to_owned())), "{text}");
    }
    for text in ["01", "1.", ".5", "-", "1e", "+1", "0x1", "1.e3", "--1"] {
        assert!(parse(text).is_err(), "{text}");
    }
}

#[test]
fn a_whole_number_is_canonical_digits_inside_64_bits() {
    assert_eq!(whole("0"), Some(0));
    assert_eq!(whole("18446744073709551615"), Some(u64::MAX));
    for text in [
        "18446744073709551616",
        "01",
        "00",
        "",
        "-1",
        "1.0",
        "1e3",
        " 1",
        "1 ",
    ] {
        assert_eq!(whole(text), None, "{text}");
    }
    assert_eq!(parse("1.0").expect("parses").whole(), None);
    assert_eq!(parse("\"1\"").expect("parses").whole(), None);
}

#[test]
fn nesting_reads_to_the_limit_and_is_refused_past_it() {
    let nested = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    assert!(parse(&nested(DEPTH)).is_ok());
    assert!(parse(&nested(DEPTH + 1)).is_err());
    let objects = |levels: usize| format!("{}1{}", "{\"a\":".repeat(levels), "}".repeat(levels));
    assert!(parse(&objects(DEPTH)).is_ok());
    assert!(parse(&objects(DEPTH + 1)).is_err());
}

#[test]
fn members_requires_each_name_and_no_other_member() {
    let value = parse("{\"a\":1,\"b\":2}").expect("parses");
    assert!(
        value
            .members(["b", "a"])
            .is_ok_and(|[b, a]| (a.whole(), b.whole()) == (Some(1), Some(2)))
    );
    assert!(value.members(["a"]).is_err());
    assert!(value.members(["a", "c"]).is_err());
    assert!(value.members(["a", "b", "c"]).is_err());
    assert!(parse("[1]").expect("parses").members(["a"]).is_err());
}
