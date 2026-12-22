//! Each expected text of a round trip is the text of `json.dumps(value, separators=(",", ":"))` for the value
//! the input holds. The reader and [`Integer`] hold an integer of at most 4,300 digits, the length up to which
//! Python converts an integer to and from text by default; a longer integer token is refused.

use std::collections::HashMap;
use std::time::Duration;

use crate::heap::{asked, limited};
use crate::json::{
    INDEXED, Integer, Layout, MAX_DEPTH, MAX_INTEGER_DIGITS, Object, Text, Unfit, UniqueError,
    Unwritten, Value, dump, indented, indented_by_nonfinite, indented_in_order,
    indented_in_order_by, indented_unescaped, line, line_sorted, member_spans, parse,
    parse_members, parse_unique, text, text_sorted, try_indented_by_nonfinite,
    try_indented_in_order_by, try_member_spans, try_parse, try_parse_unique, write,
};

fn round_trip(text: &str) -> String {
    dump(&parse(text).unwrap_or_else(|error| panic!("{text:?} parses: {error}")))
}

#[test]
fn objects_keep_first_appearance_order_and_a_repeated_key_takes_its_last_value() {
    let expression = "json.dumps(json.loads('{\"b\":1,\"a\":2,\"b\":3}'), separators=(',', ':'))";
    assert_eq!(
        round_trip(r#"{"b":1,"a":2,"b":3}"#),
        "{\"b\":3,\"a\":2}\n",
        "{expression}"
    );
    assert_eq!(
        round_trip(r#" {"a" : [ true , false ] , "c":{}} "#),
        "{\"a\":[true,false],\"c\":{}}\n"
    );
}

#[test]
fn escapes_read_every_form_and_write_python_escapes() {
    assert_eq!(
        round_trip(r#"{"s":"\u00e9\ud83d\ude00\u007f\t\n\r\b\f\"\\\/ \u0001"}"#),
        "{\"s\":\"\\u00e9\\ud83d\\ude00\\u007f\\t\\n\\r\\b\\f\\\"\\\\/ \\u0001\"}\n"
    );
    assert_eq!(round_trip("\"\u{e9}\u{2028}\""), "\"\\u00e9\\u2028\"\n");
    assert_eq!(round_trip(r#""\u00E9""#), "\"\\u00e9\"\n");
}

#[test]
fn each_python_form_reads_and_writes_back_compactly() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, &str)] = &[
        ("json.dumps(json.loads('null'), separators=(',', ':'))", "null", "null"),
        ("json.dumps(json.loads('[1.5,-0.0,1e3,1E-7,2.5e+20,0.1]'), separators=(',', ':'))", "[1.5,-0.0,1e3,1E-7,2.5e+20,0.1]", "[1.5,-0.0,1000.0,1e-07,2.5e+20,0.1]"),
        ("json.dumps(json.loads('[NaN,Infinity,-Infinity]'), separators=(',', ':'))", "[NaN,Infinity,-Infinity]", "[NaN,Infinity,-Infinity]"),
        ("json.dumps(json.loads('\"\\\\ud800\"'), separators=(',', ':'))", "\"\\ud800\"", "\"\\ud800\""),
        ("json.dumps(json.loads('\"\\\\udc00x\"'), separators=(',', ':'))", "\"\\udc00x\"", "\"\\udc00x\""),
        ("json.dumps(json.loads('\"\\\\ud800\\\\u0041\"'), separators=(',', ':'))", "\"\\ud800\\u0041\"", "\"\\ud800A\""),
        ("json.dumps(json.loads('\"\\\\ud83d\\\\ude00\"'), separators=(',', ':'))", "\"\\ud83d\\ude00\"", "\"\\ud83d\\ude00\""),
        ("json.dumps(json.loads('\"\\\\ud800\\\\ud800\"'), separators=(',', ':'))", "\"\\ud800\\ud800\"", "\"\\ud800\\ud800\""),
        ("json.dumps(json.loads('\"\\\\udbff\\\\udfff\"'), separators=(',', ':'))", "\"\\udbff\\udfff\"", "\"\\udbff\\udfff\""),
        ("json.dumps(json.loads('[-0,0,-12]'), separators=(',', ':'))", "[-0,0,-12]", "[0,0,-12]"),
        ("json.dumps(json.loads('1e400'), separators=(',', ':'))", "1e400", "Infinity"),
        ("json.dumps(json.loads('-1e400'), separators=(',', ':'))", "-1e400", "-Infinity"),
        ("json.dumps(json.loads('{\"a\":null}'), separators=(',', ':'))", "{\"a\":null}", "{\"a\":null}"),
        ("json.dumps(json.loads('[1E400, 123456789012345678901234567890.5]'), separators=(',', ':'))", "[1E400, 123456789012345678901234567890.5]", "[Infinity,1.2345678901234568e+29]"),
    ];
    for &(expression, text, python) in rows {
        assert_eq!(round_trip(text), format!("{python}\n"), "{expression}");
    }
    let Ok(Value::String(lone)) = parse(r#""\udc80""#) else {
        panic!("a lone surrogate escape reads as a string");
    };
    assert_eq!(
        lone,
        Text::from_code_points([0xdc80]).expect("a code point")
    );
    assert!(matches!(parse("NaN"), Ok(Value::Float(value)) if value.is_nan()));
}

/// For these tokens, the decimal exponent of the value equals the written exponent less the number of
/// fraction digits, leading zeros included. The tokens of 64 and 65 bytes hold an exponent of seven digits.
#[test]
fn a_long_exponent_reads_as_the_value_it_spells() {
    for (expression, token, value) in [
        (
            "json.loads('0.' + '0' * 53 + '1e6553600')",
            format!("0.{}1e6553600", "0".repeat(53)),
            f64::INFINITY,
        ),
        (
            "json.loads('0.' + '0' * 54 + '1e6553600')",
            format!("0.{}1e6553600", "0".repeat(54)),
            f64::INFINITY,
        ),
        (
            "json.loads('0.' + '0' * 52 + '1e-6553600')",
            format!("0.{}1e-6553600", "0".repeat(52)),
            0.0,
        ),
        (
            "json.loads('0.' + '0' * 65535 + '1e655360')",
            format!("0.{}1e655360", "0".repeat(65_535)),
            f64::INFINITY,
        ),
        (
            "json.loads('0.' + '0' * 655359 + '1e655360')",
            format!("0.{}1e655360", "0".repeat(655_359)),
            1.0,
        ),
    ] {
        let Ok(Value::Float(read)) = parse(&token) else {
            panic!("{expression} reads as a float")
        };
        assert_eq!(read.to_bits(), value.to_bits(), "{expression}");
    }
}

#[test]
fn integers_keep_their_digits_up_to_the_conversion_limit() {
    let digits = "9".repeat(MAX_INTEGER_DIGITS);
    let expression = "json.loads('9' * 4300)";
    assert_eq!(round_trip(&digits), format!("{digits}\n"), "{expression}");
    let expression = "json.loads('9' * 4301) raises ValueError";
    for text in [
        format!("{digits}9"),
        format!("-{digits}9"),
        format!("[{digits}9]"),
    ] {
        let error = parse(&text).expect_err(expression);
        assert_eq!(
            error.reason(),
            "an integer of more digits than the reader takes"
        );
    }
    assert_eq!(MAX_INTEGER_DIGITS, 4300);
}

#[test]
fn an_integer_holds_no_more_digits_than_the_reader_takes() {
    let digits = "9".repeat(4300);
    for negative in [false, true] {
        let sign = if negative { "-" } else { "" };
        let held = Integer::from_digits(negative, &format!("000{digits}")).expect("4,300 digits");
        let value = Value::Array(vec![Value::Integer(held)]);
        let expression = format!("json.dumps([int('{sign}' + '9' * 4300)])");
        assert_eq!(dump(&value), format!("[{sign}{digits}]\n"), "{expression}");
        assert_eq!(
            indented(&value).expect("an integer writes"),
            format!("[\n  {sign}{digits}\n]"),
            "{expression}"
        );
        assert_eq!(
            Integer::from_digits(negative, &format!("{digits}9")),
            None,
            "int('{sign}' + '9' * 4301) raises ValueError"
        );
    }
}

#[test]
fn each_form_python_refuses_is_refused_with_its_reason() {
    #[rustfmt::skip]
    let refused: &[(&str, usize, &str)] = &[
        ("[1,]", 3, "expected a value"),
        ("{\"a\":1,}", 7, "expected a key"),
        ("\"a\nb\"", 2, "a control character in a string"),
        ("01", 1, "text after the value"),
        ("-", 1, "expected a digit"),
        ("-NaN", 1, "expected a digit"),
        ("\"\\x\"", 2, "an invalid escape"),
        ("\"\\u12\"", 2, "an invalid \\u escape"),
        ("\"\\ud800\\u12\"", 8, "an invalid \\u escape"),
        ("\"open", 5, "an unterminated string"),
        ("{\"a\" 1}", 5, "expected ':'"),
        ("[1 2]", 3, "expected ',' or ']'"),
        ("", 0, "expected a value"),
        ("\u{feff}1", 0, "expected a value"),
        ("1 2", 2, "text after the value"),
        ("1.", 1, "text after the value"),
        ("1e", 1, "text after the value"),
        ("1e+", 1, "text after the value"),
        (".5", 0, "expected a value"),
        ("+1", 0, "expected a value"),
        ("nul", 0, "expected a value"),
    ];
    for &(text, offset, reason) in refused {
        let error = parse(text).expect_err(text);
        assert_eq!(
            (error.offset(), error.reason()),
            (offset, reason),
            "json.loads({text:?}) raises JSONDecodeError; the offset and the reason are the reader's own"
        );
    }
}

#[test]
fn nesting_past_the_limit_is_refused_without_exhausting_the_stack() {
    let arrays = |depth: usize| format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
    let objects = |depth: usize| format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth));
    assert!(matches!(parse(&arrays(1000)), Ok(Value::Array(_))));
    assert!(matches!(parse(&objects(1000)), Ok(Value::Object(_))));
    for (text, offset) in [(arrays(1001), 1000), (objects(1001), 5000)] {
        let error = parse(&text).expect_err("one level past the limit");
        assert_eq!(
            (error.offset(), error.reason()),
            (offset, "nesting deeper than the reader takes")
        );
    }
    let error = parse(&"[".repeat(200_000)).expect_err("200,000 open brackets");
    assert_eq!(
        (error.offset(), error.reason()),
        (1000, "nesting deeper than the reader takes")
    );
    let error = parse(&"{\"a\":".repeat(200_000)).expect_err("200,000 open objects");
    assert_eq!(
        (error.offset(), error.reason()),
        (5000, "nesting deeper than the reader takes")
    );
    assert_eq!(MAX_DEPTH, 1000);
}

#[test]
fn indented_writes_sorted_keys_two_spaces_deep() {
    let expression = "json.dumps(json.loads('{\"b\":[1,2.5,{\"z\":null,\"\u{e9}\":\"x\",\"a\":[]}],\"a\":{},\"A\":true,\"\\\\ud800\":\"\\\\udcff\",\"\u{1f600}\":-0.0,\"aa\":[[]],\"n\":1e16,\"m\":1e-05,\"s\":\"tab\\\\tq\\\\\"\\\\\\\\\\\\u007f\\\\u2028\"}'), indent=2, sort_keys=True, allow_nan=False)";
    let text = "{\"b\":[1,2.5,{\"z\":null,\"\u{e9}\":\"x\",\"a\":[]}],\"a\":{},\"A\":true,\"\\ud800\":\"\\udcff\",\"\u{1f600}\":-0.0,\"aa\":[[]],\"n\":1e16,\"m\":1e-05,\"s\":\"tab\\tq\\\"\\\\\\u007f\\u2028\"}";
    let python = "{\u{a}  \"A\": true,\u{a}  \"a\": {},\u{a}  \"aa\": [\u{a}    []\u{a}  ],\u{a}  \"b\": [\u{a}    1,\u{a}    2.5,\u{a}    {\u{a}      \"a\": [],\u{a}      \"z\": null,\u{a}      \"\\u00e9\": \"x\"\u{a}    }\u{a}  ],\u{a}  \"m\": 1e-05,\u{a}  \"n\": 1e+16,\u{a}  \"s\": \"tab\\tq\\\"\\\\\\u007f\\u2028\",\u{a}  \"\\ud800\": \"\\udcff\",\u{a}  \"\\ud83d\\ude00\": -0.0\u{a}}";
    let value = parse(text).expect("the document parses");
    assert_eq!(indented(&value), Ok(python.to_owned()), "{expression}");
    #[rustfmt::skip]
    let rows: &[(&str, &str, &str)] = &[
        ("json.dumps(json.loads('[]'), indent=2, sort_keys=True, allow_nan=False)", "[]", "[]"),
        ("json.dumps(json.loads('{}'), indent=2, sort_keys=True, allow_nan=False)", "{}", "{}"),
        ("json.dumps(json.loads('7'), indent=2, sort_keys=True, allow_nan=False)", "7", "7"),
        ("json.dumps(json.loads('\"a\"'), indent=2, sort_keys=True, allow_nan=False)", "\"a\"", "\"a\""),
        ("json.dumps(json.loads('[[]]'), indent=2, sort_keys=True, allow_nan=False)", "[[]]", "[\u{a}  []\u{a}]"),
    ];
    for &(expression, text, python) in rows {
        let value = parse(text).expect("the value parses");
        assert_eq!(indented(&value), Ok(python.to_owned()), "{expression}");
    }
    for text in ["NaN", "[Infinity]", "{\"a\":-Infinity}"] {
        let value = parse(text).expect("the value parses");
        let refused =
            indented(&value).expect_err("json.dumps(..., allow_nan=False) raises ValueError");
        assert!(!refused.value().is_finite(), "{text}");
    }
    let refused = indented(&Value::Float(f64::INFINITY)).expect_err("infinity has no JSON form");
    assert_eq!(refused.value(), f64::INFINITY);
}

#[test]
fn integers_order_by_sign_then_magnitude() {
    let mut integers: Vec<Integer> = ["10", "-2", "9", "0", "-10", "100", "-0", "2"]
        .iter()
        .map(|text| match parse(text) {
            Ok(Value::Integer(integer)) => integer,
            other => panic!("{text} reads as an integer: {other:?}"),
        })
        .collect();
    integers.sort();
    let sorted: Vec<String> = integers.iter().map(ToString::to_string).collect();
    assert_eq!(sorted, ["-10", "-2", "0", "0", "2", "9", "10", "100"]);
}

#[test]
fn an_escaped_surrogate_pair_joins_and_other_surrogates_stand_alone() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, &[u32])] = &[
        ("[hex(ord(c)) for c in json.loads(r'\"\\ud800\\udc00\"')] == ['0x10000']", r#""\ud800\udc00""#, &[0x10000]),
        ("[hex(ord(c)) for c in json.loads(r'\"\\udbff\\udfff\"')] == ['0x10ffff']", r#""\udbff\udfff""#, &[0x10_ffff]),
        ("[hex(ord(c)) for c in json.loads(r'\"\\udc00\\ud800\"')] == ['0xdc00', '0xd800']", r#""\udc00\ud800""#, &[0xdc00, 0xd800]),
        ("[hex(ord(c)) for c in json.loads(r'\"\\ud800\\u0041\"')] == ['0xd800', '0x41']", r#""\ud800\u0041""#, &[0xd800, 0x41]),
    ];
    for &(python, text, codes) in rows {
        let Ok(Value::String(found)) = parse(text) else {
            panic!("{python}");
        };
        assert_eq!(found.code_points().collect::<Vec<u32>>(), codes, "{python}");
    }
}

#[test]
fn the_digit_limit_counts_digits_and_leaves_floats_alone() {
    let digits = "9".repeat(4300);
    let expression = "json.loads('-' + '9' * 4300) == -int('9' * 4300)";
    let Ok(Value::Integer(found)) = parse(&format!("-{digits}")) else {
        panic!("{expression}");
    };
    assert_eq!(found.to_string(), format!("-{digits}"), "{expression}");
    let expression = "json.loads('9' * 4301 + '.5') == float('inf')";
    assert!(
        matches!(parse(&format!("{digits}9.5")), Ok(Value::Float(value)) if value == f64::INFINITY),
        "{expression}"
    );
}

/// A repeated key is refused when its object closes: a repeat in a nested object, and a syntax error
/// before the close, come first, and the name refused is the first key of the object that repeats an
/// earlier one.
#[test]
fn the_unique_read_refuses_the_first_repeat_of_the_first_object_to_close() {
    let rows: &[(&str, Result<(), &str>)] = &[
        (
            r#"{"a": 1, "b": 2, "b": 3, "a": 4}"#,
            Err("repeated member b"),
        ),
        (
            r#"{"a": 1, "a": 2, "x": {"b": 1, "b": 2}}"#,
            Err("repeated member b"),
        ),
        (r#"[{"a": 1}, {"c": 1, "c": 2}]"#, Err("repeated member c")),
        (
            r#"{"\ud800": 1, "\ud800": 2}"#,
            Err("repeated member \\ud800"),
        ),
        (r#"{"a": 1, "a": 2,"#, Err("expected a key at byte 16")),
        (r#"{"a": 1, "a": 2} x"#, Err("repeated member a")),
        (r#"{"a": {"a": 1}, "b": [{"a": 2}]}"#, Ok(())),
    ];
    for &(text, expected) in rows {
        let found = parse_unique(text)
            .map(drop)
            .map_err(|error| error.to_string());
        assert_eq!(found, expected.map_err(str::to_owned), "{text}");
    }
    let Err(UniqueError::Repeated(name, keys)) = parse_unique(r#"{"k": 1, "j": 2, "k": 1}"#) else {
        panic!("the repeat is refused");
    };
    assert_eq!(name, Text::from("k"));
    assert_eq!(
        keys,
        [("k", 1), ("j", 1), ("k", 1)].map(|(key, count)| (Text::from(key), count))
    );
    let Err(UniqueError::Repeated(name, keys)) =
        parse_unique(r#"{"k": 1, "j": 2, "k": 3, "m": 4, "k": 5, "k": 6, "j": 7}"#)
    else {
        panic!("the repeat is refused");
    };
    assert_eq!(name, Text::from("k"));
    assert_eq!(
        keys,
        [("k", 1), ("j", 1), ("k", 1), ("m", 1), ("k", 2), ("j", 1)]
            .map(|(key, count)| (Text::from(key), count))
    );
    let Err(UniqueError::Repeated(_, keys)) = parse_unique(r#"{"a": 0, "a": 0, "a": 0}"#) else {
        panic!("the repeat is refused");
    };
    assert_eq!(keys, [(Text::from("a"), 3)]);
    assert_eq!(
        parse(r#"{"a": 1, "a": 2}"#).map(|value| text(&value)),
        Ok(r#"{"a":2}"#.to_owned()),
        "the present read keeps the last value"
    );
}

/// The read that keeps every member turns each object into the array of its keys and values in document
/// order, a repeated key's members and nested objects included, and refuses what `parse` refuses.
#[test]
fn parse_members_keeps_every_member_of_each_object() {
    let read = parse_members(r#"{"a": 1, "b": {"c": []}, "a": "x"}"#).expect("the document reads");
    let string = |text: &str| Value::String(Text::from(text));
    assert_eq!(
        read,
        Value::Array(vec![
            string("a"),
            Value::Integer(Integer::from(1_u64)),
            string("b"),
            Value::Array(vec![string("c"), Value::Array(vec![])]),
            string("a"),
            string("x"),
        ])
    );
    assert_eq!(parse_members("{}"), Ok(Value::Array(vec![])));
    for refused in ["{\"a\": 1,}", "[", "{\"a\" 1}"] {
        assert_eq!(
            parse_members(refused).map_err(|error| error.reason()),
            parse(refused).map_err(|error| error.reason()),
            "{refused}"
        );
    }
}

/// With no repeated key, the unique read reads each number as the read that keeps repeats does: the three
/// constants, an overflow, an underflow and a form longer than its double's shortest one.
#[test]
fn the_unique_read_takes_the_numbers_a_strict_read_refuses() {
    let text = "[NaN, Infinity, -Infinity, 1e999, -1e999, 1e-400, 0.10000000000000001]";
    let unique = parse_unique(text).expect("no key repeats");
    assert_eq!(dump(&unique), dump(&parse(text).expect("the text parses")));
    assert_eq!(
        dump(&unique),
        "[NaN,Infinity,-Infinity,Infinity,-Infinity,0.0,0.1]\n"
    );
}

fn integer(text: &str) -> Integer {
    match parse(text) {
        Ok(Value::Integer(integer)) => integer,
        other => panic!("{text} reads as {other:?}"),
    }
}

/// An integer holds a run of 14 digits in place and a run of 15 on the heap. The reader and
/// each function that builds an integer pick the form by the run's length alone, so a parsed
/// integer equals the built integer of the same digits on both sides of that length.
#[test]
fn a_parsed_integer_equals_the_built_integer_at_14_and_at_15_digits() {
    for digits in ["99999999999999", "100000000000000"] {
        let number: u64 = digits.parse().expect("the digits fit a u64");
        let built = Integer::from_digits(false, digits).expect("digits");
        assert_eq!(integer(digits), built, "{digits}");
        assert_eq!(integer(digits), Integer::from(number), "{digits}");
        let padded = format!("000{digits}");
        assert_eq!(
            Integer::from_digits(false, &padded),
            Some(built),
            "{digits}"
        );
        let negative = Integer::from_digits(true, digits).expect("digits");
        assert_eq!(integer(&format!("-{digits}")), negative, "{digits}");
        assert_eq!(integer(digits).to_string(), digits);
        assert_eq!(
            format!("{:?}", integer(digits)),
            format!("{:?}", Integer::from(number))
        );
    }
    let (short, long) = (integer("99999999999999"), integer("100000000000000"));
    assert_eq!(long.minus_one(), Some(short.clone()));
    assert_eq!(Integer::sum([&short, &integer("1")]), Some(long.clone()));
    assert!(short < long && short != long);
}

/// Sums and differences carry and borrow across every digit, change sign through zero, and refuse a
/// result of more than `MAX_INTEGER_DIGITS` digits, where Python 3.9.25's `str` of the integer raises.
#[test]
fn integers_add_and_step_down_by_one() {
    let rows: &[(&str, &str, &str)] = &[
        ("0", "0", "0"),
        ("999", "1", "1000"),
        ("1000", "-1", "999"),
        ("-1000", "1", "-999"),
        ("5", "-7", "-2"),
        ("-5", "-7", "-12"),
        ("7", "-7", "0"),
        (
            "123456789012345678901234567890",
            "987654321098765432109876543210",
            "1111111110111111111011111111100",
        ),
    ];
    for (left, right, sum) in rows {
        assert_eq!(
            integer(left).checked_add(&integer(right)),
            Some(integer(sum)),
            "{left} + {right}"
        );
        assert_eq!(
            integer(right).checked_add(&integer(left)),
            Some(integer(sum)),
            "{right} + {left}"
        );
    }
    for (value, below) in [
        ("1", "0"),
        ("0", "-1"),
        ("-1", "-2"),
        ("1000", "999"),
        ("100000", "99999"),
    ] {
        assert_eq!(
            integer(value).minus_one(),
            Some(integer(below)),
            "{value} - 1"
        );
    }
    let nines = "9".repeat(MAX_INTEGER_DIGITS);
    assert_eq!(integer(&nines).checked_add(&Integer::from(1u64)), None);
    assert_eq!(integer(&format!("-{nines}")).minus_one(), None);
    assert_eq!(
        integer(&nines)
            .checked_add(&integer("-1"))
            .map(|n| n.to_string().len()),
        Some(MAX_INTEGER_DIGITS)
    );
    let items = [integer("2"), integer("40"), integer("0")];
    assert_eq!(Integer::sum(&items), Some(integer("42")));
    assert_eq!(Integer::sum(&[]), Some(integer("0")));
    assert_eq!(
        Integer::sum(&[integer(&nines), integer("1"), integer("-1")]),
        None
    );
}

/// `indented_in_order` keeps document order and writes non-finite floats, as
/// `json.dumps(value, indent=2)` does.
#[test]
fn indented_in_order_keeps_members_in_document_order() {
    let value = parse(r#"{"b": [1, {}], "a": {"y": [], "x": NaN}, "c": "\u00e9", "d": Infinity}"#)
        .expect("JSON");
    let python = "{\n  \"b\": [\n    1,\n    {}\n  ],\n  \"a\": {\n    \"y\": [],\n    \"x\": NaN\n  },\n  \
                  \"c\": \"\\u00e9\",\n  \"d\": Infinity\n}";
    assert_eq!(indented_in_order(&value), python);
}

/// Python 3.9's `json.dumps(value, indent=width)` supplies each expected text, at the widths 0, 1 and
/// 3. The sorted layout of the same width writes other bytes, since the value's keys stand out of code
/// point order at the top and in a nested object.
#[test]
fn indented_in_order_by_writes_python_s_unsorted_layout_at_each_width() {
    let value = parse(
        r#"{"zeta": {"b": [1, {"y": null, "x": true}], "a": {}}, "alpha": [], "\u00e9": "\u00fc\u20ac\ud83d\ude00", "nan": NaN, "inf": [Infinity, -Infinity], "float": 0.1}"#,
    )
    .expect("JSON");
    let rows = [
        (
            0,
            "{\n\"zeta\": {\n\"b\": [\n1,\n{\n\"y\": null,\n\"x\": true\n}\n],\n\"a\": {}\n},\n\"alpha\": [],\n\"\\u00e9\": \"\\u00fc\\u20ac\\ud83d\\ude00\",\n\"nan\": NaN,\n\"inf\": [\nInfinity,\n-Infinity\n],\n\"float\": 0.1\n}",
        ),
        (
            1,
            "{\n \"zeta\": {\n  \"b\": [\n   1,\n   {\n    \"y\": null,\n    \"x\": true\n   }\n  ],\n  \"a\": {}\n },\n \"alpha\": [],\n \"\\u00e9\": \"\\u00fc\\u20ac\\ud83d\\ude00\",\n \"nan\": NaN,\n \"inf\": [\n  Infinity,\n  -Infinity\n ],\n \"float\": 0.1\n}",
        ),
        (
            3,
            "{\n   \"zeta\": {\n      \"b\": [\n         1,\n         {\n            \"y\": null,\n            \"x\": true\n         }\n      ],\n      \"a\": {}\n   },\n   \"alpha\": [],\n   \"\\u00e9\": \"\\u00fc\\u20ac\\ud83d\\ude00\",\n   \"nan\": NaN,\n   \"inf\": [\n      Infinity,\n      -Infinity\n   ],\n   \"float\": 0.1\n}",
        ),
    ];
    for (width, python) in rows {
        assert_eq!(indented_in_order_by(&value, width), python, "width {width}");
        assert_ne!(
            indented_by_nonfinite(&value, width),
            python,
            "width {width}"
        );
    }
}

/// The one-line layouts write what `json.dumps(value)`, `json.dumps(value, sort_keys=True)` and
/// `json.dumps(value, separators=(",", ":"), sort_keys=True)` write for the same value: the separators,
/// the key order at every depth, the escapes and a non-finite float.
#[test]
fn one_line_layouts_write_python_separators_and_key_order() {
    let value = parse(
        r#"{"b": [1, 2.5, {"z": null, "a": true}], "a": "\u00e9\u2028", "c": {}, "d": [], "n": NaN}"#,
    )
    .expect("JSON");
    assert_eq!(
        line(&value),
        r#"{"b": [1, 2.5, {"z": null, "a": true}], "a": "\u00e9\u2028", "c": {}, "d": [], "n": NaN}"#
    );
    assert_eq!(
        line_sorted(&value),
        r#"{"a": "\u00e9\u2028", "b": [1, 2.5, {"a": true, "z": null}], "c": {}, "d": [], "n": NaN}"#
    );
    assert_eq!(
        text_sorted(&value),
        r#"{"a":"\u00e9\u2028","b":[1,2.5,{"a":true,"z":null}],"c":{},"d":[],"n":NaN}"#
    );
}

/// Each expected line was recorded from Python 3.9's `json.dumps` of the same value.
#[test]
fn line_writes_python_s_default_separators_on_one_line() {
    let rows = [
        (
            r#"{"report": "/w/report.json", "mismatched": [], "no verdict": ["a", "b"]}"#,
            r#"{"report": "/w/report.json", "mismatched": [], "no verdict": ["a", "b"]}"#,
        ),
        ("[]", "[]"),
        ("{}", "{}"),
        (
            "{\"a\": {\"b\": [1, 2.5, null, true, false]}, \"\u{e9}\": \"\u{2028}\u{1f600}\"}",
            r#"{"a": {"b": [1, 2.5, null, true, false]}, "\u00e9": "\u2028\ud83d\ude00"}"#,
        ),
        (
            "[NaN, Infinity, -Infinity, 1e100, -0.0]",
            "[NaN, Infinity, -Infinity, 1e+100, -0.0]",
        ),
    ];
    for (source, expected) in rows {
        let value = super::parse(source).unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(super::line(&value), expected, "{source}");
    }
}

#[test]
fn the_unescaped_layout_writes_code_points_past_ascii_as_they_are() {
    let expression = "json.dumps(value, indent=1, sort_keys=True, ensure_ascii=False)";
    let value = parse(
        r#"{"\ud83d\ude00k": 1, "a\u007fb": "\u0001\u001f\n\t\"\\/", "f": [1.5, 1e16, -0.0, 1e-7, 123456789012345678.0, NaN, Infinity], "e": [], "o": {}, "u": "\u00e9\u2028\ufeff"}"#,
    )
    .expect("the value parses");
    let written = "{\n \"a\u{7f}b\": \"\\u0001\\u001f\\n\\t\\\"\\\\/\",\n \"e\": [],\n \"f\": [\n  1.5,\n  1e+16,\n  -0.0,\n  1e-07,\n  1.2345678901234568e+17,\n  NaN,\n  Infinity\n ],\n \"o\": {},\n \"u\": \"\u{e9}\u{2028}\u{feff}\",\n \"\u{1f600}k\": 1\n}";
    assert_eq!(
        indented_unescaped(&value, 1).as_deref(),
        Ok(written),
        "{expression}"
    );
    let two = indented_unescaped(&parse(r#"{"b": [1, {"c": "\u00e9"}]}"#).expect("parses"), 2);
    assert_eq!(
        two.as_deref(),
        Ok("{\n  \"b\": [\n    1,\n    {\n      \"c\": \"\u{e9}\"\n    }\n  ]\n}")
    );
}

#[test]
fn the_unescaped_layout_refuses_a_surrogate_of_a_string_or_a_key() {
    for (text, code) in [
        (r#"{"k": ["a", "\ud800"]}"#, 0xd800),
        (r#"{"\udfff": 1}"#, 0xdfff),
    ] {
        let value = parse(text).expect("the value parses");
        let refused = indented_unescaped(&value, 1).expect_err("a surrogate has no UTF-8 form");
        assert_eq!(refused.code(), code, "{text}");
    }
    let paired = parse(r#"["\ud83d\ude00"]"#).expect("the pair parses");
    assert_eq!(
        indented_unescaped(&paired, 1).as_deref(),
        Ok("[\n \"\u{1f600}\"\n]")
    );
}

/// The stack of a thread that reads or compares a value of [`MAX_DEPTH`] levels: 128 KiB, which a read
/// or an equality walk with calls on every level of such a value passes under the profile values the
/// `workspace` lane sets, and which a walk that holds its open containers on the heap stays far below.
pub(crate) const SMALL_STACK: usize = 128 << 10;

/// The result of `work` on a thread of [`SMALL_STACK`] bytes of stack. The thread carries the calling
/// thread's name, so the line of a stack overflow names the case.
pub(crate) fn on_small_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    let name = std::thread::current()
        .name()
        .unwrap_or("small stack")
        .to_owned();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name(name)
            .stack_size(SMALL_STACK)
            .spawn_scoped(scope, work)
            .expect("the thread starts")
            .join()
            .expect("the work returns")
    })
}

/// How the levels of a nested text are made: of arrays, of objects, or of the two in turn with an
/// object outermost.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shape {
    Arrays,
    Objects,
    Alternating,
}

pub(crate) const SHAPES: [Shape; 3] = [Shape::Arrays, Shape::Objects, Shape::Alternating];

impl Shape {
    fn is_object(self, level: usize) -> bool {
        match self {
            Self::Arrays => false,
            Self::Objects => true,
            Self::Alternating => level.is_multiple_of(2),
        }
    }
}

/// The opening brackets of `depth` levels of `shape`, each object's with its one key `a`.
fn opened(shape: Shape, depth: usize) -> String {
    let open = |level| {
        if shape.is_object(level) {
            "{\"a\":"
        } else {
            "["
        }
    };
    (0..depth).map(open).collect()
}

/// `inner` inside `depth` levels of `shape`, with no white space.
pub(crate) fn nested(shape: Shape, depth: usize, inner: &str) -> String {
    let close = |level| if shape.is_object(level) { '}' } else { ']' };
    let closed: String = (0..depth).rev().map(close).collect();
    format!("{}{inner}{closed}", opened(shape, depth))
}

/// The members of an object in which every second member repeats an earlier key, each as the number of
/// its key and its value. Member `2n` brings the new key `n`; member `2n + 1` spells again one of the
/// keys `0..=n`, which a linear congruential sequence picks. A member's value is its own index.
fn repeating(count: usize) -> Vec<(usize, usize)> {
    let mut state = 1_u32;
    let mut member = |at: usize| {
        if at.is_multiple_of(2) {
            return (at / 2, at);
        }
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let picked = usize::try_from(state >> 8).expect("24 bits fit a usize");
        (picked % (at / 2 + 1), at)
    };
    (0..count).map(&mut member).collect()
}

/// The object of `members`, the key of number `n` spelled `k<n>`, with no white space.
fn object_text(members: &[(usize, usize)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(key, value)| format!("\"k{key}\":{value}"))
        .collect();
    format!("{{{}}}", members.join(","))
}

/// Asserts that `object` holds the keys `k0`, `k1` and so on in that order, each with its integer of
/// `values`, and no other member.
fn assert_keys_in_order(object: &Object, values: &[usize]) {
    assert_eq!(object.len(), values.len());
    for (at, (member, value)) in object.iter().zip(values).enumerate() {
        let expected = (
            Text::from(format!("k{at}")),
            Value::Integer(Integer::from(*value)),
        );
        assert_eq!(*member, expected, "member {at}");
    }
}

/// The CPU time the calling thread has used. It leaves out a wait for a processor and the CPU time of
/// other threads. Load on the host still raises it for the same work, so a bound on it needs a margin
/// above the work's cost.
fn thread_cpu_time() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable `timespec` that outlives the call, and `clock_gettime` writes
    // only that struct.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    assert_eq!(failed, 0, "the thread's CPU clock reads");
    Duration::new(
        u64::try_from(now.tv_sec).expect("whole seconds from zero"),
        u32::try_from(now.tv_nsec).expect("nanoseconds below a second"),
    )
}

/// The result of `work` and the CPU time the calling thread spent on it.
pub(crate) fn with_cpu_time<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let before = thread_cpu_time();
    let result = work();
    (result, thread_cpu_time() - before)
}

/// One object of 200,000 distinct keys reads with each key at its place, in less than five seconds of
/// the reading thread's CPU time. The bound is a guard against a read that searches the members so
/// far for each key: its work grows with the square of the count and passes the bound many times
/// over, where a read that finds a key through an index stays far inside it.
#[test]
fn an_object_of_200_000_keys_reads_in_the_cpu_time_of_one_lookup_a_member() {
    let values: Vec<usize> = (0..200_000).collect();
    let members: Vec<(usize, usize)> = values.iter().map(|&at| (at, at)).collect();
    let text = object_text(&members);
    let (read, spent) = with_cpu_time(|| parse(&text));
    let Ok(Value::Object(object)) = read else {
        panic!("the object reads");
    };
    assert!(spent < Duration::from_secs(5), "the read took {spent:?}");
    assert_keys_in_order(&object, &values);
}

/// Among 50,000 members of which every second one repeats an earlier key, each key stands where it
/// first appears and holds the value of the last member that spells it.
#[test]
fn each_key_among_50_000_members_keeps_its_first_place_and_takes_its_last_value() {
    let members = repeating(50_000);
    let mut last = vec![0; 25_000];
    for &(key, value) in &members {
        last[key] = value;
    }
    let Ok(Value::Object(object)) = parse(&object_text(&members)) else {
        panic!("the object reads");
    };
    assert_keys_in_order(&object, &last);
}

/// On either side of the count of members from which the reader finds a key through its index, a
/// member that repeats the first, a middle or the last key gives the object that [`Object::insert`]
/// builds from the same members in order: the key keeps its place and takes the later value, and the
/// members after the repeat follow.
#[test]
fn a_repeat_on_either_side_of_the_index_reads_as_insertions_in_order() {
    for count in 1..=2 * INDEXED + 1 {
        for repeated in [0, count / 2, count - 1] {
            let mut members: Vec<(usize, usize)> = (0..count).map(|at| (at, at)).collect();
            members.extend([
                (repeated, count),
                (count, count + 1),
                (repeated, count + 2),
                (count, count + 3),
            ]);
            let mut inserted = Object::new();
            for &(key, value) in &members {
                inserted.insert(format!("k{key}"), Value::Integer(Integer::from(value)));
            }
            assert_eq!(
                parse(&object_text(&members)),
                Ok(Value::Object(inserted)),
                "{count} keys, then k{repeated} again"
            );
        }
    }
}

/// Past the count of members from which the reader finds a key through its index, a key that holds a
/// lone surrogate is one key under either spelling of its escape, and the key that spells the escape
/// in six characters is another: the surrogate keeps its place among the first members and takes its
/// last value, and the spelled key is appended.
#[test]
fn the_index_finds_a_key_by_its_decoded_code_points() {
    let fillers: Vec<String> = (0..INDEXED - 1)
        .map(|at| format!("\"k{at}\":{at}"))
        .collect();
    let text = format!(
        r#"{{{},"\ud800":1,"\\ud800":2,"\uD800":3,"\ud800":4}}"#,
        fillers.join(",")
    );
    let integer = |value: usize| Value::Integer(Integer::from(value));
    let mut expected: Vec<(Text, Value)> = (0..INDEXED - 1)
        .map(|at| (Text::from(format!("k{at}")), integer(at)))
        .collect();
    let lone = Text::from_code_points([0xd800]).expect("a code point");
    expected.extend([(lone, integer(4)), (Text::from("\\ud800"), integer(2))]);
    let Ok(Value::Object(object)) = parse(&text) else {
        panic!("the object reads");
    };
    assert_eq!(object.into_members().collect::<Vec<_>>(), expected);
}

/// `into_members` gives the members a read object holds, owned and in document order: a repeated key
/// once, at its first place with its last value. A member under a key that holds a lone surrogate is
/// moved out with its value, and an empty object gives no member.
#[test]
fn into_members_moves_each_member_out_in_document_order() {
    let object = |text: &str| match parse(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{text} reads as an object, not {other:?}"),
    };
    let integer = |value: u64| Value::Integer(Integer::from(value));
    let members: Vec<(Text, Value)> = object(r#"{"b":1,"a":[2],"b":3}"#).into_members().collect();
    assert_eq!(
        members,
        [
            (Text::from("b"), integer(3)),
            (Text::from("a"), Value::Array(vec![integer(2)])),
        ]
    );
    let lone = Text::from_code_points([0xd800]).expect("a code point");
    let moved = object(r#"{"k":1,"\ud800":{"deep":[2]},"z":3}"#)
        .into_members()
        .find(|(key, _)| *key == lone)
        .map(|(_, value)| value);
    let mut deep = Object::new();
    deep.insert("deep", Value::Array(vec![integer(2)]));
    assert_eq!(moved, Some(Value::Object(deep)));
    assert_eq!(object("{}").into_members().count(), 0);
}

/// Among 2,000 members of which every second one repeats an earlier key, the object holds the keys in
/// the order they first appear, each with the value of `VALUES` at its place.
#[test]
fn the_object_of_2_000_members_with_repeats_holds_each_key_once_in_order() {
    #[rustfmt::skip]
    const VALUES: [usize; 1000] = [
        1475, 1511, 941, 925, 855, 1851, 1695, 1961, 549, 1241, 497, 145, 195, 1627, 1737, 1595, 845, 965, 1325, 341,
        1185, 1249, 1051, 1393, 1145, 1279, 1247, 1593, 265, 1353, 675, 923, 1653, 159, 693, 201, 1817, 74, 1271, 185,
        1177, 603, 931, 1337, 1751, 1427, 235, 1461, 1885, 1329, 1481, 102, 517, 1191, 407, 817, 1921, 114, 1047, 997,
        121, 1697, 417, 1787, 1747, 1665, 1469, 1151, 967, 737, 140, 147, 1543, 1861, 1157, 445, 1931, 1927, 273, 471,
        1567, 1165, 1477, 1513, 168, 1423, 839, 1729, 1657, 178, 787, 1105, 467, 919, 1949, 1901, 461, 229, 1963, 1855,
        1361, 963, 1365, 773, 777, 237, 409, 819, 1345, 629, 757, 613, 224, 1581, 1827, 487, 323, 523, 1735, 238,
        1069, 375, 244, 246, 1935, 1987, 1875, 1183, 256, 631, 1673, 707, 264, 1535, 465, 1001, 725, 331, 695, 1121,
        939, 1355, 1933, 981, 288, 1759, 1991, 1895, 1493, 1613, 1061, 302, 1769, 1681, 1699, 469, 837, 1013, 797, 1617,
        1629, 1755, 1471, 326, 633, 1489, 473, 1799, 1213, 1273, 1507, 1977, 591, 749, 893, 987, 1679, 1031, 356, 1893,
        385, 1917, 425, 366, 1349, 1771, 387, 1801, 376, 378, 585, 1063, 1203, 386, 767, 735, 1441, 977, 485, 1169,
        601, 1929, 404, 541, 408, 729, 991, 957, 793, 1865, 420, 1433, 1457, 771, 1449, 511, 717, 434, 723, 665,
        867, 1611, 1761, 993, 1101, 450, 1341, 1417, 1311, 1373, 460, 1975, 1565, 1739, 1709, 470, 1033, 795, 1141, 1109,
        1291, 1731, 484, 1923, 1139, 615, 1857, 755, 863, 498, 1005, 1523, 504, 1025, 508, 510, 929, 514, 1129, 1125,
        520, 1527, 1197, 1925, 887, 530, 1897, 1221, 536, 1969, 1911, 1073, 1237, 953, 1067, 1397, 552, 554, 917, 753,
        1127, 562, 1389, 697, 568, 761, 1835, 1201, 1717, 578, 1335, 1713, 584, 975, 1293, 1985, 1339, 625, 1899, 598,
        1447, 1869, 1965, 1579, 1155, 1775, 1263, 1981, 1131, 831, 1003, 1089, 1181, 805, 628, 1551, 1135, 634, 636, 955,
        640, 1405, 655, 1421, 1753, 650, 727, 1773, 656, 899, 1357, 1103, 664, 763, 1573, 1877, 1259, 1607, 1529, 1999,
        1549, 1625, 684, 1907, 1321, 690, 692, 694, 1517, 1225, 1245, 945, 704, 1667, 781, 710, 1487, 714, 911, 1533,
        720, 871, 724, 1833, 1309, 1519, 1035, 734, 736, 813, 740, 743, 744, 1671, 1879, 1781, 752, 1443, 1331, 758,
        1233, 1783, 803, 766, 1571, 775, 772, 1779, 776, 1323, 780, 782, 1307, 786, 788, 790, 792, 1515, 796, 798,
        800, 1605, 1623, 806, 1267, 1889, 1555, 814, 816, 818, 1663, 1659, 824, 1187, 1831, 1409, 832, 834, 836, 838,
        840, 842, 1045, 846, 848, 853, 852, 854, 1381, 858, 1455, 862, 864, 866, 971, 870, 872, 1239, 876, 1795,
        880, 882, 1741, 886, 1431, 905, 892, 1651, 1009, 898, 1725, 1261, 1021, 906, 1499, 910, 912, 914, 1711, 918,
        920, 1577, 924, 1903, 1205, 930, 1017, 1723, 1085, 1633, 940, 1849, 1027, 946, 948, 1971, 952, 954, 956, 958,
        960, 962, 999, 1647, 1147, 970, 1093, 1451, 976, 1207, 980, 1649, 1453, 1997, 1283, 990, 992, 1951, 996, 1655,
        1039, 1002, 1887, 1006, 1537, 1675, 1012, 1014, 1016, 1018, 1020, 1022, 1024, 1026, 1028, 1030, 1032, 1503, 1867, 1785,
        1040, 1042, 1044, 1113, 1137, 1495, 1403, 1943, 1635, 1107, 1060, 1062, 1829, 1483, 1068, 1589, 1072, 1074, 1076, 1078,
        1219, 1082, 1553, 1111, 1088, 1641, 1621, 1094, 1096, 1098, 1277, 1117, 1757, 1106, 1108, 1110, 1112, 1114, 1116, 1189,
        1120, 1485, 1124, 1913, 1128, 1130, 1132, 1134, 1136, 1363, 1140, 1843, 1841, 1315, 1148, 1150, 1152, 1685, 1255, 1158,
        1160, 1547, 1164, 1166, 1231, 1937, 1881, 1174, 1343, 1351, 1180, 1182, 1184, 1847, 1253, 1979, 1637, 1419, 1215, 1691,
        1995, 1333, 1204, 1206, 1909, 1825, 1212, 1689, 1216, 1557, 1701, 1222, 1224, 1226, 1228, 1230, 1473, 1234, 1236, 1377,
        1383, 1993, 1467, 1407, 1791, 1609, 1252, 1859, 1256, 1258, 1260, 1262, 1839, 1289, 1268, 1603, 1272, 1601, 1276, 1957,
        1280, 1327, 1284, 1947, 1583, 1290, 1292, 1294, 1531, 1298, 1300, 1777, 1703, 1306, 1308, 1915, 1411, 1314, 1749, 1318,
        1320, 1322, 1324, 1326, 1328, 1330, 1332, 1334, 1336, 1815, 1340, 1342, 1344, 1346, 1615, 1350, 1352, 1354, 1356, 1367,
        1521, 1362, 1439, 1366, 1368, 1727, 1372, 1973, 1719, 1378, 1837, 1382, 1384, 1386, 1388, 1599, 1392, 1394, 1396, 1398,
        1400, 1402, 1891, 1497, 1408, 1410, 1429, 1959, 1416, 1715, 1420, 1743, 1424, 1426, 1428, 1430, 1432, 1434, 1436, 1438,
        1440, 1442, 1444, 1446, 1569, 1643, 1452, 1539, 1809, 1458, 1460, 1462, 1464, 1466, 1468, 1470, 1472, 1474, 1476, 1478,
        1669, 1953, 1484, 1486, 1488, 1490, 1492, 1494, 1585, 1498, 1500, 1502, 1504, 1506, 1508, 1510, 1763, 1871, 1516, 1518,
        1520, 1522, 1793, 1526, 1705, 1530, 1532, 1534, 1536, 1538, 1661, 1542, 1955, 1546, 1548, 1550, 1552, 1561, 1556, 1558,
        1560, 1562, 1564, 1566, 1568, 1570, 1572, 1574, 1576, 1797, 1580, 1582, 1584, 1586, 1588, 1590, 1592, 1677, 1596, 1598,
        1600, 1602, 1813, 1606, 1608, 1989, 1612, 1789, 1616, 1618, 1620, 1622, 1624, 1626, 1628, 1630, 1632, 1634, 1683, 1853,
        1640, 1642, 1644, 1646, 1648, 1650, 1652, 1654, 1656, 1658, 1660, 1662, 1664, 1666, 1668, 1670, 1672, 1674, 1676, 1678,
        1693, 1682, 1684, 1686, 1688, 1690, 1692, 1694, 1696, 1698, 1700, 1702, 1704, 1819, 1708, 1710, 1712, 1873, 1716, 1823,
        1720, 1722, 1724, 1726, 1728, 1730, 1732, 1734, 1736, 1883, 1740, 1742, 1744, 1746, 1939, 1750, 1752, 1967, 1807, 1758,
        1760, 1762, 1764, 1766, 1768, 1770, 1821, 1774, 1776, 1983, 1780, 1782, 1784, 1786, 1788, 1790, 1792, 1794, 1796, 1798,
        1800, 1802, 1919, 1806, 1808, 1810, 1812, 1814, 1816, 1818, 1820, 1822, 1824, 1826, 1828, 1830, 1832, 1834, 1836, 1838,
        1840, 1842, 1844, 1846, 1848, 1905, 1852, 1854, 1856, 1858, 1860, 1862, 1864, 1866, 1868, 1870, 1872, 1874, 1876, 1878,
        1880, 1882, 1884, 1886, 1888, 1890, 1892, 1894, 1941, 1945, 1900, 1902, 1904, 1906, 1908, 1910, 1912, 1914, 1916, 1918,
        1920, 1922, 1924, 1926, 1928, 1930, 1932, 1934, 1936, 1938, 1940, 1942, 1944, 1946, 1948, 1950, 1952, 1954, 1956, 1958,
        1960, 1962, 1964, 1966, 1968, 1970, 1972, 1974, 1976, 1978, 1980, 1982, 1984, 1986, 1988, 1990, 1992, 1994, 1996, 1998,
    ];
    let Ok(Value::Object(object)) = parse(&object_text(&repeating(2000))) else {
        panic!("the object reads");
    };
    assert_keys_in_order(&object, &VALUES);
}

/// The cases that hold the four reads beside one another: `parse`, `parse_members`, `parse_unique` and
/// `parse_strict`, which is compiled for Linux alone.
#[cfg(target_os = "linux")]
mod four_reads {
    use super::{SHAPES, Shape, nested, on_small_stack, opened};
    use crate::json::{
        DEPTH_REASON, Error, Integer, MAX_DEPTH, Object, StrictError, Text, UniqueError, Value,
        parse, parse_members, parse_strict, parse_unique, text,
    };

    /// One text as `parse`, `parse_members`, `parse_unique` and `parse_strict` read it, in that order.
    struct Reads(
        Result<Value, Error>,
        Result<Value, Error>,
        Result<Value, UniqueError>,
        Result<Value, StrictError>,
    );

    fn read(text: &str) -> Reads {
        Reads(
            parse(text),
            parse_members(text),
            parse_unique(text),
            parse_strict(text),
        )
    }

    /// Each read's result as one line: a value as [`text`] writes it; a syntax or limit error as its
    /// reason and its byte; a repeat as the name refused and, in brackets, the runs of keys it carries;
    /// a refused number in the strict read's words.
    fn told(reads: &Reads) -> [String; 4] {
        let syntax = |error: &Error| format!("{} at {}", error.reason(), error.offset());
        let repeat = |name: &Text, runs: &[(Text, usize)]| {
            let runs: Vec<String> = runs
                .iter()
                .map(|(key, count)| format!("{key}*{count}"))
                .collect();
            format!("repeats {name} [{}]", runs.join(" "))
        };
        let plain = |read: &Result<Value, Error>| match read {
            Ok(value) => text(value),
            Err(error) => syntax(error),
        };
        [
            plain(&reads.0),
            plain(&reads.1),
            match &reads.2 {
                Ok(value) => text(value),
                Err(UniqueError::Syntax(error)) => syntax(error),
                Err(UniqueError::Repeated(name, runs)) => repeat(name, runs),
            },
            match &reads.3 {
                Ok(value) => text(value),
                Err(StrictError::Syntax(error)) => syntax(error),
                Err(StrictError::Repeated(name, runs)) => repeat(name, runs),
                Err(number @ StrictError::Number(_)) => number.to_string(),
            },
        ]
    }

    /// The text the read that keeps every member writes back for a text of [`nested`]: each object as
    /// the array of its key and its value, and an empty object as an empty array.
    fn as_members(nested: &str) -> String {
        nested
            .replace("{}", "[]")
            .replace("{\"a\":", "[\"a\",")
            .replace('}', "]")
    }

    /// The value of `nested(shape, depth, "1")`, built from the innermost level outwards; with
    /// `members`, each object is the array of its key and its value.
    fn nested_value(shape: Shape, depth: usize, members: bool) -> Value {
        let key = || Text::from("a");
        let one = Value::Integer(Integer::from(1_u64));
        (0..depth).rev().fold(one, |inner, level| {
            if !shape.is_object(level) {
                Value::Array(vec![inner])
            } else if members {
                Value::Array(vec![Value::String(key()), inner])
            } else {
                let mut object = Object::new();
                object.insert(key(), inner);
                Value::Object(object)
            }
        })
    }

    /// Each shape with the byte of the opening bracket of its level past [`MAX_DEPTH`].
    const PAST: [(Shape, usize); 3] = [
        (Shape::Arrays, 1000),
        (Shape::Objects, 5000),
        (Shape::Alternating, 3000),
    ];

    fn in_each_read(line: String) -> [String; 4] {
        [line.clone(), line.clone(), line.clone(), line]
    }

    /// A value of `MAX_DEPTH` levels reads, and one level more is refused at its opening bracket, in
    /// each read and each shape on a thread of `SMALL_STACK` bytes. The values come back through the
    /// join handle, and the test's own thread compares, writes and drops them.
    #[test]
    fn each_read_takes_a_value_at_the_limit_on_a_small_stack_and_refuses_one_level_more() {
        for (shape, bracket) in PAST {
            let limit = nested(shape, MAX_DEPTH, "1");
            let past = nested(shape, MAX_DEPTH + 1, "1");
            let (at_limit, beyond) = on_small_stack(|| (read(&limit), read(&past)));
            let value = |members| nested_value(shape, MAX_DEPTH, members);
            assert!(at_limit.0 == Ok(value(false)), "parse of {shape:?}");
            assert!(at_limit.1 == Ok(value(true)), "parse_members of {shape:?}");
            assert!(at_limit.2 == Ok(value(false)), "parse_unique of {shape:?}");
            assert!(at_limit.3 == Ok(value(false)), "parse_strict of {shape:?}");
            let written = [limit.clone(), as_members(&limit), limit.clone(), limit];
            assert!(told(&at_limit) == written, "{shape:?} written back");
            drop(at_limit);
            let refused = in_each_read(format!("{DEPTH_REASON} at {bracket}"));
            assert_eq!(told(&beyond), refused, "{shape:?}");
        }
    }

    /// An empty array and an empty object read as the `MAX_DEPTH`th level and are refused one level
    /// deeper, at their opening bracket, as is a container there whose first token is bad. A repeat in
    /// an outer object yields, in every read, to nesting
    /// past the limit and to a bad token `MAX_DEPTH` levels deep in a later member.
    #[test]
    fn an_empty_container_reads_at_the_limit_and_is_refused_past_it() {
        for (shape, bracket) in PAST {
            for empty in ["[]", "{}"] {
                let limit = nested(shape, MAX_DEPTH - 1, empty);
                let written = [
                    limit.clone(),
                    as_members(&limit),
                    limit.clone(),
                    limit.clone(),
                ];
                assert!(told(&read(&limit)) == written, "{empty} in {shape:?}");
                let past = nested(shape, MAX_DEPTH, empty);
                let refused = in_each_read(format!("{DEPTH_REASON} at {bracket}"));
                assert_eq!(told(&read(&past)), refused, "{empty} in {shape:?}");
            }
            for malformed in ["{x", "[x"] {
                let past = format!("{}{malformed}", opened(shape, MAX_DEPTH));
                let refused = in_each_read(format!("{DEPTH_REASON} at {bracket}"));
                assert_eq!(told(&read(&past)), refused, "{malformed} in {shape:?}");
            }
        }
        let repeat = r#"{"a":1,"a":2,"b":"#;
        let too_deep = nested(Shape::Arrays, MAX_DEPTH, "1");
        let bad_token = format!("{}x", opened(Shape::Arrays, MAX_DEPTH - 1));
        for (rest, refusal) in [
            (too_deep, format!("{DEPTH_REASON} at 1016")),
            (bad_token, "expected a value at 1016".to_owned()),
        ] {
            let found = told(&read(&format!("{repeat}{rest}}}")));
            assert_eq!(found, in_each_read(refusal));
        }
    }

    /// An innermost container up to its error, the error's reason, its byte at depth 1, and its bytes
    /// at depth 2 and at depth `MAX_DEPTH` inside arrays, objects and the two in turn.
    type ErrorRow = (&'static str, &'static str, usize, [usize; 3], [usize; 3]);

    /// A text that ends in an error inside one, two and `MAX_DEPTH` open containers is refused by each
    /// read with the row's reason at the row's byte.
    #[test]
    fn an_error_at_each_depth_keeps_its_reason_and_its_byte() {
        #[rustfmt::skip]
        let rows: &[ErrorRow] = &[
            ("[x]", "expected a value", 1, [2, 6, 6], [1000, 4996, 3000]),
            ("[1,x]", "expected a value", 3, [4, 8, 8], [1002, 4998, 3002]),
            ("{x}", "expected a key", 1, [2, 6, 6], [1000, 4996, 3000]),
            (r#"{"a":x}"#, "expected a value", 5, [6, 10, 10], [1004, 5000, 3004]),
            (r#"{"a":1,x}"#, "expected a key", 7, [8, 12, 12], [1006, 5002, 3006]),
            ("[tru]", "expected a value", 1, [2, 6, 6], [1000, 4996, 3000]),
            ("[\"\\q\"]", "an invalid escape", 3, [4, 8, 8], [1002, 4998, 3002]),
            ("[01]", "expected ',' or ']'", 2, [3, 7, 7], [1001, 4997, 3001]),
            ("[-]", "expected a digit", 2, [3, 7, 7], [1001, 4997, 3001]),
            (r#"{"a" 1}"#, "expected ':'", 5, [6, 10, 10], [1004, 5000, 3004]),
            (r#"{"a":1,"b" 2}"#, "expected ':'", 11, [12, 16, 16], [1010, 5006, 3010]),
            ("[1 2]", "expected ',' or ']'", 3, [4, 8, 8], [1002, 4998, 3002]),
            (r#"{"a":1 "b":2}"#, "expected ',' or '}'", 7, [8, 12, 12], [1006, 5002, 3006]),
            ("[1,2 3]", "expected ',' or ']'", 5, [6, 10, 10], [1004, 5000, 3004]),
            (r#"{"a":1,"b":2 "c":3}"#, "expected ',' or '}'", 13, [14, 18, 18], [1012, 5008, 3012]),
            ("[", "expected a value", 1, [2, 6, 6], [1000, 4996, 3000]),
            ("[1", "expected ',' or ']'", 2, [3, 7, 7], [1001, 4997, 3001]),
            ("[1,", "expected a value", 3, [4, 8, 8], [1002, 4998, 3002]),
            ("{", "expected a key", 1, [2, 6, 6], [1000, 4996, 3000]),
            (r#"{"a""#, "expected ':'", 4, [5, 9, 9], [1003, 4999, 3003]),
            (r#"{"a":"#, "expected a value", 5, [6, 10, 10], [1004, 5000, 3004]),
            (r#"{"a":1"#, "expected ',' or '}'", 6, [7, 11, 11], [1005, 5001, 3005]),
            (r#"{"a":1,"#, "expected a key", 7, [8, 12, 12], [1006, 5002, 3006]),
            (r#"["a"#, "an unterminated string", 3, [4, 8, 8], [1002, 4998, 3002]),
            (r#"{"a"#, "an unterminated string", 3, [4, 8, 8], [1002, 4998, 3002]),
            ("[1,2", "expected ',' or ']'", 4, [5, 9, 9], [1003, 4999, 3003]),
            (r#"{"a":1,"b":2"#, "expected ',' or '}'", 12, [13, 17, 17], [1011, 5007, 3011]),
            ("[}", "expected a value", 1, [2, 6, 6], [1000, 4996, 3000]),
            ("{]", "expected a key", 1, [2, 6, 6], [1000, 4996, 3000]),
            ("[1}", "expected ',' or ']'", 2, [3, 7, 7], [1001, 4997, 3001]),
            (r#"{"a":1]"#, "expected ',' or '}'", 6, [7, 11, 11], [1005, 5001, 3005]),
        ];
        for &(innermost, reason, first, second, deepest) in rows {
            let depths = [(1, [first; 3]), (2, second), (MAX_DEPTH, deepest)];
            for (depth, bytes) in depths {
                for (shape, byte) in SHAPES.into_iter().zip(bytes) {
                    let text = format!("{}{innermost}", opened(shape, depth - 1));
                    let refused = in_each_read(format!("{reason} at {byte}"));
                    let found = told(&read(&text));
                    assert_eq!(found, refused, "{innermost} at depth {depth} of {shape:?}");
                }
            }
        }
    }

    /// A key that holds a lone surrogate and the key that spells its escape in six characters are two
    /// keys: the refusing reads name the surrogate as the repeat, and the unique read carries the three
    /// runs with their decoded keys.
    #[test]
    fn a_repeat_is_named_by_its_decoded_key() {
        let text = r#"{"\ud800":1,"\\ud800":2,"\uD800":3}"#;
        let lone = Text::from_code_points([0xd800]).expect("a code point");
        let spelled = Text::from("\\ud800");
        let runs = vec![(lone.clone(), 1), (spelled, 1), (lone.clone(), 1)];
        assert_eq!(
            parse_unique(text),
            Err(UniqueError::Repeated(lone.clone(), runs))
        );
        assert_eq!(
            parse_strict(text),
            Err(StrictError::Repeated(lone, Vec::new()))
        );
    }

    /// Each row holds a text and the line of each read for it; a row of one line holds it for all
    /// four. The rows cover two refusals in one text, where the one the reader meets first is returned
    /// and a repeat is met when its own object closes; the runs of keys a repeat of the unique read
    /// carries; a repeated key at the first, a middle and the last member; white space at each place
    /// JSON allows it; and the empty and scalar forms.
    #[test]
    fn each_read_keeps_its_value_its_refusal_and_the_order_of_two_refusals() {
        #[rustfmt::skip]
        let rows: &[(&str, &[&str])] = &[
            (r#"{"a":1,"a":2,"b":[1 2]}"#, &["expected ',' or ']' at 20"]),
            (r#"{"b":[1 2],"a":1,"a":2}"#, &["expected ',' or ']' at 8"]),
            (r#"{"a":1,"a":2,"b":{"c" 3}}"#, &["expected ':' at 22"]),
            (r#"{"x":{"k":1,"k":2},"y" 3}"#, &["expected ':' at 23", "expected ':' at 23", "repeats k [k*2]", "repeats k []"]),
            (r#"{"o":{"k":1,"k":2},"p":1,"p":2}"#, &[r#"{"o":{"k":2},"p":2}"#, r#"["o",["k",1,"k",2],"p",1,"p",2]"#, "repeats k [k*2]", "repeats k []"]),
            (r#"{"p":1,"p":2,"o":{"k":1,"k":2}}"#, &[r#"{"p":2,"o":{"k":2}}"#, r#"["p",1,"p",2,"o",["k",1,"k",2]]"#, "repeats k [k*2]", "repeats k []"]),
            (r#"{"p":1,"p":2,"o":{"k":1,"k":2},"q" 1}"#, &["expected ':' at 35", "expected ':' at 35", "repeats k [k*2]", "repeats k []"]),
            (r#"[{"k":1,"k":2},{"j":1,"j":2}]"#, &[r#"[{"k":2},{"j":2}]"#, r#"[["k",1,"k",2],["j",1,"j",2]]"#, "repeats k [k*2]", "repeats k []"]),
            (r#"{"a":1,"a":2} x"#, &["text after the value at 14", "text after the value at 14", "repeats a [a*2]", "repeats a []"]),
            (r#"{"a":1,"a":2,"b":3"#, &["expected ',' or '}' at 18"]),
            (r#"{"a":1,"a":2,"b":[{"c":1,"c":2}"#, &["expected ',' or ']' at 31", "expected ',' or ']' at 31", "repeats c [c*2]", "repeats c []"]),
            (r#"[{"k":1,"k":2},NaN]"#, &[r#"[{"k":2},NaN]"#, r#"[["k",1,"k",2],NaN]"#, "repeats k [k*2]", "repeats k []"]),
            (r#"{"k":1,"k":NaN}"#, &[r#"{"k":NaN}"#, r#"["k",1,"k",NaN]"#, "repeats k [k*2]", "the constant NaN is no number"]),
            (r#"{"k":NaN,"k":1}"#, &[r#"{"k":1}"#, r#"["k",NaN,"k",1]"#, "repeats k [k*2]", "the constant NaN is no number"]),
            (r#"{"k":1,"k":2,"n":1e999}"#, &[r#"{"k":2,"n":Infinity}"#, r#"["k",1,"k",2,"n",Infinity]"#, "repeats k [k*2 n*1]", "the number 1e999 is beyond a double's range"]),
            (r#"{"n":0.10000000000000001,"k":1,"k":2}"#, &[r#"{"n":0.1,"k":2}"#, r#"["n",0.1,"k",1,"k",2]"#, "repeats k [n*1 k*2]", "the number 0.10000000000000001 holds more digits than a double carries"]),
            (r#"[NaN,{"k":1,"k":2}]"#, &[r#"[NaN,{"k":2}]"#, r#"[NaN,["k",1,"k",2]]"#, "repeats k [k*2]", "the constant NaN is no number"]),
            (r#"{"k":1,"k":2,"n":{"m":[Infinity]}}"#, &[r#"{"k":2,"n":{"m":[Infinity]}}"#, r#"["k",1,"k",2,"n",["m",[Infinity]]]"#, "repeats k [k*2 n*1]", "the constant Infinity is no number"]),
            (r#"{"a":1,"b":{"a":1,"b":2,"c":3},"a":{"a":1},"c":3,"b":[{"c":1}],"c":4,"c":5}"#, &[r#"{"a":{"a":1},"b":[{"c":1}],"c":5}"#, r#"["a",1,"b",["a",1,"b",2,"c",3],"a",["a",1],"c",3,"b",[["c",1]],"c",4,"c",5]"#, "repeats a [a*1 b*1 a*1 c*1 b*1 c*2]", "repeats a []"]),
            (r#"{"a":1,"a":2,"b":{"c":1,"d":2,"c":3,"c":4,"d":5},"a":3}"#, &[r#"{"a":3,"b":{"c":4,"d":5}}"#, r#"["a",1,"a",2,"b",["c",1,"d",2,"c",3,"c",4,"d",5],"a",3]"#, "repeats c [c*1 d*1 c*2 d*1]", "repeats c []"]),
            (r#"{"x":[{"a":1,"b":2,"c":3,"a":4,"b":5,"b":6,"c":7}],"x":1}"#, &[r#"{"x":1}"#, r#"["x",[["a",1,"b",2,"c",3,"a",4,"b",5,"b",6,"c",7]],"x",1]"#, "repeats a [a*1 b*1 c*1 a*1 b*2 c*1]", "repeats a []"]),
            (r#"{"a":0,"a":0,"a":0}"#, &[r#"{"a":0}"#, r#"["a",0,"a",0,"a",0]"#, "repeats a [a*3]", "repeats a []"]),
            (r#"{"k":1,"j":2,"k":3,"m":4,"k":5,"k":6,"j":7}"#, &[r#"{"k":6,"j":7,"m":4}"#, r#"["k",1,"j",2,"k",3,"m",4,"k",5,"k",6,"j",7]"#, "repeats k [k*1 j*1 k*1 m*1 k*2 j*1]", "repeats k []"]),
            (r#"{"a":1,"b":[{"b":1,"c":2}],"c":{"a":{"b":1}},"b":2,"a":3,"a":4,"c":5}"#, &[r#"{"a":4,"b":2,"c":5}"#, r#"["a",1,"b",[["b",1,"c",2]],"c",["a",["b",1]],"b",2,"a",3,"a",4,"c",5]"#, "repeats b [a*1 b*1 c*1 b*1 a*2 c*1]", "repeats b []"]),
            (r#"{"a":1,"b":2,"c":3,"a":4}"#, &[r#"{"a":4,"b":2,"c":3}"#, r#"["a",1,"b",2,"c",3,"a",4]"#, "repeats a [a*1 b*1 c*1 a*1]", "repeats a []"]),
            (r#"{"a":1,"b":2,"c":3,"b":4}"#, &[r#"{"a":1,"b":4,"c":3}"#, r#"["a",1,"b",2,"c",3,"b",4]"#, "repeats b [a*1 b*1 c*1 b*1]", "repeats b []"]),
            (r#"{"a":1,"b":2,"c":3,"c":4}"#, &[r#"{"a":1,"b":2,"c":4}"#, r#"["a",1,"b",2,"c",3,"c",4]"#, "repeats c [a*1 b*1 c*2]", "repeats c []"]),
            (r#"{"a":1,"a":2,"b":3,"c":4}"#, &[r#"{"a":2,"b":3,"c":4}"#, r#"["a",1,"a",2,"b",3,"c",4]"#, "repeats a [a*2 b*1 c*1]", "repeats a []"]),
            (r#"{"a":1,"b":2,"a":3,"c":4,"a":5}"#, &[r#"{"a":5,"b":2,"c":4}"#, r#"["a",1,"b",2,"a",3,"c",4,"a",5]"#, "repeats a [a*1 b*1 a*1 c*1 a*1]", "repeats a []"]),
            (r#"{"a":[1],"b":{"a":1},"a":{"b":[2]}}"#, &[r#"{"a":{"b":[2]},"b":{"a":1}}"#, r#"["a",[1],"b",["a",1],"a",["b",[2]]]"#, "repeats a [a*1 b*1 a*1]", "repeats a []"]),
            ("{\"\\u0061\":1,\"a\":2}", &[r#"{"a":2}"#, r#"["a",1,"a",2]"#, "repeats a [a*2]", "repeats a []"]),
            ("{\"\\ud800\":1,\"b\":2,\"\\ud800\":3}", &["{\"\\ud800\":3,\"b\":2}", "[\"\\ud800\",1,\"b\",2,\"\\ud800\",3]", "repeats \\ud800 [\\ud800*1 b*1 \\ud800*1]", "repeats \\ud800 []"]),
            (r#"{"":1,"":2}"#, &[r#"{"":2}"#, r#"["",1,"",2]"#, "repeats  [*2]", "repeats  []"]),
            (r#"[{"a":1,"a":[]},2]"#, &[r#"[{"a":[]},2]"#, r#"[["a",1,"a",[]],2]"#, "repeats a [a*2]", "repeats a []"]),
            (" \t\n\r{ \t\n\r\"a\" \t\n\r: \t\n\r[ \t\n\r1 \t\n\r, \t\n\r{ \t\n\r} \t\n\r, \t\n\r[ \t\n\r] \t\n\r] \t\n\r, \t\n\r\"b\" \t\n\r: \t\n\rnull \t\n\r} \t\n\r", &[r#"{"a":[1,{},[]],"b":null}"#, r#"["a",[1,[],[]],"b",null]"#, r#"{"a":[1,{},[]],"b":null}"#, r#"{"a":[1,{},[]],"b":null}"#]),
            ("[ ]", &["[]"]),
            ("{ }", &["{}", "[]", "{}", "{}"]),
            ("[1 ,2]", &["[1,2]"]),
            (r#"{"a" :1 ,"b": 2}"#, &[r#"{"a":1,"b":2}"#, r#"["a",1,"b",2]"#, r#"{"a":1,"b":2}"#, r#"{"a":1,"b":2}"#]),
            ("\n[\n]\n", &["[]"]),
            ("[\u{c}1]", &["expected a value at 1"]),
            ("[1\u{a0}]", &["expected ',' or ']' at 2"]),
            ("\u{feff}[]", &["expected a value at 0"]),
            ("[1]\u{b}", &["text after the value at 3"]),
            ("[]", &["[]"]),
            ("{}", &["{}", "[]", "{}", "{}"]),
            ("[[],{}]", &["[[],{}]", "[[],[]]", "[[],{}]", "[[],{}]"]),
            (r#"{"a":{},"b":[]}"#, &[r#"{"a":{},"b":[]}"#, r#"["a",[],"b",[]]"#, r#"{"a":{},"b":[]}"#, r#"{"a":{},"b":[]}"#]),
            (r#"[null,true,false,1,-0,1.5,"s"]"#, &[r#"[null,true,false,1,0,1.5,"s"]"#]),
            ("[NaN,-Infinity]", &["[NaN,-Infinity]", "[NaN,-Infinity]", "[NaN,-Infinity]", "the constant NaN is no number"]),
            ("[0.10000000000000001]", &["[0.1]", "[0.1]", "[0.1]", "the number 0.10000000000000001 holds more digits than a double carries"]),
            ("[1e999]", &["[Infinity]", "[Infinity]", "[Infinity]", "the number 1e999 is beyond a double's range"]),
            (r#""x""#, &[r#""x""#]),
            ("1", &["1"]),
            ("-Infinity", &["-Infinity", "-Infinity", "-Infinity", "the constant -Infinity is no number"]),
            ("", &["expected a value at 0"]),
            (" ", &["expected a value at 1"]),
            ("]", &["expected a value at 0"]),
            ("}", &["expected a value at 0"]),
            ("[1,]", &["expected a value at 3"]),
            (r#"{"a":1,}"#, &["expected a key at 7"]),
            (r#"{"a":1}}"#, &["text after the value at 7"]),
            ("[1]]", &["text after the value at 3"]),
            ("[[1]] x", &["text after the value at 6"]),
            ("[1][2]", &["text after the value at 3"]),
            ("{}{}", &["text after the value at 2"]),
            ("[[] []]", &["expected ',' or ']' at 4"]),
            ("[{} {}]", &["expected ',' or ']' at 4"]),
            (r#"{"a":{} "b":1}"#, &["expected ',' or '}' at 8"]),
            ("[[]", &["expected ',' or ']' at 3"]),
            ("[{}", &["expected ',' or ']' at 3"]),
            (r#"{"a":[]"#, &["expected ',' or '}' at 7"]),
            (r#"{"a":{"b":[1,{"c":2}]"#, &["expected ',' or '}' at 21"]),
            (r#"{"a": 1, "b": {"c": []}, "a": "x"}"#, &[r#"{"a":"x","b":{"c":[]}}"#, r#"["a",1,"b",["c",[]],"a","x"]"#, "repeats a [a*1 b*1 a*1]", "repeats a []"]),
            (r#"[{"a":[{"b":{}}]}]"#, &[r#"[{"a":[{"b":{}}]}]"#, r#"[["a",[["b",[]]]]]"#, r#"[{"a":[{"b":{}}]}]"#, r#"[{"a":[{"b":{}}]}]"#]),
            (r#"{"a":[{"b":1},{"b":2}],"c":{"b":{"b":3}}}"#, &[r#"{"a":[{"b":1},{"b":2}],"c":{"b":{"b":3}}}"#, r#"["a",[["b",1],["b",2]],"c",["b",["b",3]]]"#, r#"{"a":[{"b":1},{"b":2}],"c":{"b":{"b":3}}}"#, r#"{"a":[{"b":1},{"b":2}],"c":{"b":{"b":3}}}"#]),
        ];
        for &(text, lines) in rows {
            let recorded = match *lines {
                [line] => in_each_read(line.to_owned()),
                [keep, members, unique, strict] => {
                    [keep, members, unique, strict].map(str::to_owned)
                }
                _ => panic!("a row holds one line or four: {text}"),
            };
            assert_eq!(told(&read(text)), recorded, "{text}");
        }
    }
}

fn spans_of(text: &str, at: usize) -> Vec<(String, &str)> {
    member_spans(text, at)
        .unwrap_or_else(|error| panic!("{text:?} at {at}: {error}"))
        .into_iter()
        .map(|(key, span)| (key.to_string(), &text[span]))
        .collect()
}

#[test]
fn member_spans_gives_each_member_s_key_and_the_text_of_its_value() {
    let text = r#"{"a": 1, "b": "x\"}y", "c": [1, {"d": null}], "e": {"f": true}, "g": -1.5e3, "h": false, "i": null, "j": NaN}"#;
    assert_eq!(
        spans_of(text, 0),
        [
            ("a", "1"),
            ("b", r#""x\"}y""#),
            ("c", r#"[1, {"d": null}]"#),
            ("e", r#"{"f": true}"#),
            ("g", "-1.5e3"),
            ("h", "false"),
            ("i", "null"),
            ("j", "NaN"),
        ]
        .map(|(key, value)| (key.to_owned(), value))
    );
    let nested = text.find(r#"{"f""#).expect("the nested object");
    assert_eq!(spans_of(text, nested), [("f".to_owned(), "true")]);
    let inner = text.find(r#"{"d""#).expect("the object inside the array");
    assert_eq!(spans_of(text, inner), [("d".to_owned(), "null")]);
    assert_eq!(spans_of("{}", 0), []);
    assert_eq!(spans_of("{ \t\r\n}", 0), []);
}

#[test]
fn member_spans_leaves_the_white_space_around_each_value_out_of_its_span() {
    for space in [" ", "\t", "\n", "\r", "", " \t\n\r"] {
        let text = format!(
            "{{{space}\"a\"{space}:{space}[1]{space},{space}\"b\"{space}:{space}\"v\"{space}}}"
        );
        assert_eq!(
            spans_of(&text, 0),
            [("a".to_owned(), "[1]"), ("b".to_owned(), "\"v\"")],
            "{text:?}"
        );
    }
}

#[test]
fn member_spans_gives_a_repeated_key_a_pair_for_each_member() {
    assert_eq!(
        spans_of(r#"{"k": 1, "j": 2, "k": {"k": 3}}"#, 0),
        [("k", "1"), ("j", "2"), ("k", r#"{"k": 3}"#)].map(|(key, value)| (key.to_owned(), value))
    );
    assert_eq!(
        spans_of(r#"{"a": {"k": 1, "k": 2}}"#, 0),
        [("a".to_owned(), r#"{"k": 1, "k": 2}"#)]
    );
    let text = "\u{e9}{\"k\": 1, \"k\": 1, \"n\": {}}";
    assert_eq!(
        member_spans(text, 2),
        Ok(vec![
            (Text::from("k"), 8..9),
            (Text::from("k"), 16..17),
            (Text::from("n"), 24..26),
        ])
    );
}

#[test]
fn member_spans_decodes_each_key_and_counts_bytes() {
    let text = "{\"\u{e9}\": \"\u{fc}\", \"p\\u0069ns\": 1}";
    let spans = member_spans(text, 0).expect("the object reads");
    assert_eq!(spans[0].0, "\u{e9}");
    assert_eq!(spans[0].1, 7..11);
    assert_eq!(&text[spans[0].1.clone()], "\"\u{fc}\"");
    assert_eq!(spans[1].0, "pins");
    assert_eq!(&text[spans[1].1.clone()], "1");
}

#[test]
fn member_spans_refuses_what_is_no_object_at_its_offset() {
    let refused = |text: &str, at: usize| {
        member_spans(text, at)
            .map(|spans| spans.len())
            .map_err(|error| (error.reason(), error.offset()))
    };
    assert_eq!(refused(r#"{"a": 1}"#, 0), Ok(1));
    assert_eq!(refused(r#" {"a": 1}"#, 0), Err(("expected '{'", 0)));
    assert_eq!(refused(r#"[{"a": 1}]"#, 0), Err(("expected '{'", 0)));
    assert_eq!(refused(r#"{"a": 1}"#, 8), Err(("expected '{'", 8)));
    assert_eq!(refused(r#"{"a": 1}"#, 20), Err(("expected '{'", 20)));
    assert_eq!(refused(r#"{"a": 1"#, 0), Err(("expected ',' or '}'", 7)));
    assert_eq!(refused(r#"{"a""#, 0), Err(("expected ':'", 4)));
    assert_eq!(refused(r#"{"a": "#, 0), Err(("expected a value", 6)));
    assert_eq!(refused(r#"{"a": 1,}"#, 0), Err(("expected a key", 8)));
    assert_eq!(refused(r#"{"a" 1}"#, 0), Err(("expected ':'", 5)));
}

#[test]
fn member_spans_counts_a_member_s_depth_from_its_value() {
    let deep = |levels: usize| format!("{{\"a\": {}{}}}", "[".repeat(levels), "]".repeat(levels));
    let taken = deep(MAX_DEPTH);
    assert_eq!(member_spans(&taken, 0).map(|spans| spans.len()), Ok(1));
    assert!(
        parse(&taken).is_err(),
        "parse counts the object's own level"
    );
    let refused =
        member_spans(&deep(MAX_DEPTH + 1), 0).map_err(|error| (error.reason(), error.offset()));
    assert_eq!(refused, Err((crate::json::DEPTH_REASON, 6 + MAX_DEPTH)));
}

const LIMIT: usize = 64 << 10;

fn zeros(count: usize) -> String {
    format!("[{}]", vec!["0"; count].join(","))
}

#[test]
fn try_member_spans_returns_a_refused_reservation_and_keeps_a_syntax_error_inside() {
    let counted = |text: &str| {
        try_member_spans(text, 0).map(|read| {
            read.map(|spans| spans.len())
                .map_err(|error| (error.reason(), error.offset()))
        })
    };
    let valued = |items: usize| format!("{{\"a\": {}, \"b\": 1}}", zeros(items));
    let pair = size_of::<(Text, std::ops::Range<usize>)>();
    for (name, text, smaller, members, bytes) in [
        (
            "the items of a member's value",
            valued(100_000),
            valued(1_000),
            2,
            size_of::<Value>(),
        ),
        (
            "the vector of pairs",
            keyed(20_000),
            keyed(400),
            20_000,
            pair,
        ),
    ] {
        let fitting = limited(LIMIT, || counted(&smaller));
        assert!(matches!(fitting, Ok(Ok(_))), "{name}: {fitting:?}");
        let refused = limited(LIMIT, || counted(&text));
        assert_eq!(refused.map_err(Unfit::bytes), Err(bytes), "{name}");
        assert_eq!(counted(&text), Ok(Ok(members)), "{name}, the limit lifted");
    }
    for (text, refusal) in [
        ("{\"a\": 1,}", ("expected a key", 8)),
        ("[]", ("expected '{'", 0)),
    ] {
        let syntax = limited(LIMIT, || counted(text));
        assert_eq!(syntax, Ok(Err(refusal)), "{text}");
        let whole = member_spans(text, 0).map_err(|error| (error.reason(), error.offset()));
        assert_eq!(whole.map(|spans| spans.len()), Err(refusal), "{text}");
    }
}

fn keyed(count: usize) -> String {
    let members: Vec<String> = (0..count).map(|at| format!("\"k{at}\":null")).collect();
    format!("{{{}}}", members.join(","))
}

#[test]
fn the_reader_returns_a_refused_reservation_of_a_container() {
    type Read = fn(&str) -> Result<bool, Unfit>;
    let kept: Read = |text| try_parse(text).map(|read| read.is_ok());
    let unique: Read = |text| try_parse_unique(text).map(|read| read.is_ok());
    let (member, place) = (size_of::<(Text, Value)>(), size_of::<(Text, usize)>());
    let open = size_of::<crate::json::Open>();
    let rows: [(&str, usize, String, String, Read, usize); 6] = [
        (
            "the items of an array",
            LIMIT,
            zeros(100_000),
            zeros(1_000),
            kept,
            size_of::<Value>(),
        ),
        (
            "the members of an object",
            48 << 10,
            keyed(20_000),
            keyed(400),
            kept,
            member,
        ),
        (
            "the index of an object's keys",
            LIMIT,
            keyed(20_000),
            keyed(400),
            kept,
            place,
        ),
        (
            "the members of an object read once each",
            LIMIT,
            keyed(20_000),
            keyed(400),
            unique,
            member,
        ),
        (
            "the open arrays",
            LIMIT,
            nested(Shape::Arrays, 900, "0"),
            nested(Shape::Arrays, 200, "0"),
            kept,
            open,
        ),
        (
            "the open objects",
            LIMIT,
            nested(Shape::Objects, 900, "0"),
            nested(Shape::Objects, 200, "0"),
            unique,
            open,
        ),
    ];
    for (name, limit, text, smaller, read, bytes) in rows {
        let fitting = limited(limit, || read(&smaller));
        assert_eq!(fitting, Ok(true), "{name}, a smaller one under the limit");
        let refused = limited(limit, || read(&text));
        assert_eq!(refused.map_err(Unfit::bytes), Err(bytes), "{name}");
        assert_eq!(read(&text), Ok(true), "{name}, with the limit lifted");
    }
}

/// The test sets the limit one byte below the table's single allocation request for [`INDEXED`]
/// keys. `asked(table)` measures that request in bytes outside the limit.
#[test]
fn the_first_index_of_an_objects_keys_reports_the_room_of_every_member() {
    let table = || HashMap::<Text, usize>::new().try_reserve(INDEXED).is_ok();
    let (reserved, request) = asked(table);
    assert!(reserved, "a table of {INDEXED} keys");
    assert_eq!(
        (limited(request, table), limited(request - 1, table)),
        (true, false),
        "the table asks once, for {request} bytes"
    );
    let limit = request - 1;
    let text = keyed(INDEXED + 1);
    let refused = limited(limit, || try_parse(&text).map(|read| read.is_ok()));
    let index = INDEXED * size_of::<(Text, usize)>();
    assert_eq!(refused.map_err(Unfit::bytes), Err(index));
    let unindexed = keyed(INDEXED);
    let under = limited(limit, || try_parse(&unindexed).map(|read| read.is_ok()));
    assert_eq!(under, Ok(true), "an object of no index fits");
    assert_eq!(try_parse(&text).map(|read| read.is_ok()), Ok(true));
}

#[test]
fn a_repeated_key_of_a_full_index_takes_its_value_and_a_new_key_needs_room() {
    let mut probe: HashMap<usize, usize> = HashMap::new();
    probe.try_reserve(INDEXED).expect("a small table");
    let mut full = 0;
    for key in 0..1000 {
        if probe.len() == probe.capacity() {
            full = probe.len();
            probe.try_reserve(1).expect("a small table");
        }
        probe.insert(key, key);
    }
    assert_eq!(
        full, 896,
        "the count of keys that fills a table of 1,024 buckets"
    );
    let members: Vec<String> = (0..full).map(|at| format!("\"k{at}\":null")).collect();
    let with = |last: &str| format!("{{{},{last}}}", members.join(","));
    let (repeated, added) = (with("\"k0\":1"), with("\"new\":1"));
    let (held, grown) = (
        1024 * size_of::<(Text, Value)>(),
        2048 * size_of::<(Text, usize)>(),
    );
    assert!(
        held < grown,
        "the members' list is smaller than the grown index"
    );
    let limit = held.midpoint(grown);
    let read = limited(limit, || try_parse(&repeated));
    let Ok(Ok(Value::Object(object))) = read else {
        panic!("the repeated key needs no room: {read:?}");
    };
    assert_eq!(object.len(), full);
    let first = object.iter().next().expect("a first member");
    assert_eq!(
        *first,
        (Text::from("k0"), Value::Integer(Integer::from(1_u64)))
    );
    let refused = limited(limit, || try_parse(&added).map(|read| read.is_ok()));
    let place = size_of::<(Text, usize)>();
    assert_eq!(refused.map_err(Unfit::bytes), Err(place), "a new key");
    assert_eq!(try_parse(&added).map(|read| read.is_ok()), Ok(true));
}

#[test]
fn an_escape_reserves_the_bytes_of_its_code_point() {
    for (escape, code, width) in [
        ("\\n", 0xa, 1),
        ("\\u00e9", 0xe9, 2),
        ("\\ud800", 0xd800, 3),
        ("\\ud83d\\ude00", 0x1_f600, 4),
    ] {
        let fitting = LIMIT / width;
        let read = |count: usize| {
            let text = format!("\"{}\"", escape.repeat(count));
            limited(LIMIT, || try_parse(&text))
        };
        let codes = std::iter::repeat_n(code, fitting);
        let expected = Text::from_code_points(codes).expect("code points");
        assert_eq!(expected.as_bytes().len(), fitting * width, "{escape}");
        assert_eq!(
            read(fitting),
            Ok(Ok(Value::String(expected))),
            "{escape}: a text at the limit"
        );
        let past = (LIMIT + 1).div_ceil(width);
        let refused = read(past).map(|read| read.is_ok());
        assert_eq!(refused.map_err(Unfit::bytes), Err(width), "{escape}");
    }
}

#[test]
fn a_written_escape_reserves_the_bytes_of_its_form() {
    let tabs = |count: usize| Value::String(Text::from("\t".repeat(count)));
    let at_limit = tabs(LIMIT / 2 - 1);
    let written = limited(LIMIT, || try_indented_by_nonfinite(&at_limit, 1));
    let expected = format!("\"{}\"", "\\t".repeat(LIMIT / 2 - 1));
    assert_eq!(expected.len(), LIMIT);
    assert_eq!(written, Ok(expected));
    let past = tabs(LIMIT / 2);
    let refused = limited(LIMIT, || try_indented_by_nonfinite(&past, 1));
    assert_eq!(refused.map_err(Unfit::bytes), Err(2), "a short escape");
    for (name, code, form) in [
        ("an escape of four digits", "\u{1}", "\\u0001"),
        ("a pair of two escapes", "\u{1f600}", "\\ud83d\\ude00"),
    ] {
        let width = form.len();
        let repeated = |count: usize| Value::String(Text::from(code.repeat(count)));
        let count = (LIMIT - 2) / width;
        let (fitting, past) = (repeated(count), repeated(count + 1));
        let written = limited(LIMIT, || try_indented_by_nonfinite(&fitting, 1));
        let expected = format!("\"{}\"", form.repeat(count));
        assert_eq!(written, Ok(expected), "{name}");
        let refused = limited(LIMIT, || try_indented_by_nonfinite(&past, 1));
        assert_eq!(refused.map_err(Unfit::bytes), Err(width), "{name}");
    }
}

/// Each token of `folded` exceeds 64 bytes to exercise the reader's folded-text reservation. The
/// reader folds the 65-byte token `over` to `1.0e0` (5 bytes) and parses the 64-byte token `at`
/// directly with a zero-byte reservation cost. The first reader wraps its syntax error in
/// `UniqueError::Syntax`, which allocates nothing.
#[test]
fn a_long_float_token_returns_a_refused_reservation_of_its_folded_text() {
    type Read = fn(&str) -> Result<Result<Value, UniqueError>, Unfit>;
    let readers: [Read; 2] = [
        |text| try_parse(text).map(|read| read.map_err(UniqueError::Syntax)),
        try_parse_unique,
    ];
    let zeros = |count: usize| "0".repeat(count);
    let long = format!("1.{}", zeros(200_000));
    let short = format!("-12.{}e3", "5".repeat(100));
    let folded = [
        (
            "a fraction of zeros",
            long.clone(),
            1.0,
            "1.".len() + 200_000 + "0e0".len(),
        ),
        (
            "a minus and a negative exponent of three digits",
            format!("-0.{}125e-50", zeros(70)),
            -1.25e-121,
            "-1.250e-121".len(),
        ),
        (
            "an exponent of two digits",
            format!("1{}.5", zeros(70)),
            1e70,
            "1.".len() + 70 + "50e70".len(),
        ),
    ];
    let (over, at) = (format!("1e+{}", zeros(62)), format!("1e+{}", zeros(61)));
    assert_eq!((over.len(), at.len()), (65, 64));
    for read in readers {
        let refused = limited(LIMIT, || read(&long).map(|read| read.is_ok()));
        assert_eq!(refused.map_err(Unfit::bytes), Err(folded[0].3));
        for (name, token, value, length) in &folded {
            assert_eq!(read(token), Ok(Ok(Value::Float(*value))), "{name}");
            let exact = limited(*length, || read(token));
            assert_eq!(
                exact,
                Ok(Ok(Value::Float(*value))),
                "{name}, under a limit of the folded text's length"
            );
            let under = limited(length - 1, || read(token).map(|read| read.is_ok()));
            assert_eq!(
                under.map_err(Unfit::bytes),
                Err(*length),
                "{name}, under one byte less"
            );
        }
        let fitting = limited(LIMIT, || read(&short));
        assert_eq!(fitting, Ok(Ok(Value::Float(-12555.555555555555))));
        for token in [&over, &at] {
            let small = limited(8, || read(token));
            assert_eq!(small, Ok(Ok(Value::Float(1.0))), "{token} under 8 bytes");
        }
    }
}

#[test]
fn the_reader_returns_a_refused_reservation_of_a_text() {
    let plain = format!("\"{}\"", "a".repeat(200_000));
    let escaped = format!("\"{}\"", "\\n".repeat(100_000));
    let key = format!("{{\"{}\": 0}}", "k".repeat(200_000));
    for (name, text, bytes) in [
        ("a run of a string", &plain, 200_000),
        ("an escape of a string", &escaped, 1),
        ("a key", &key, 200_000),
    ] {
        let refused = limited(LIMIT, || try_parse(text).map(|read| read.is_ok()));
        assert_eq!(refused.map_err(Unfit::bytes), Err(bytes), "{name}");
        assert_eq!(try_parse(text).map(|read| read.is_ok()), Ok(true), "{name}");
    }
    let small = limited(LIMIT, || try_parse("[\"a\", {\"b\": \"\\n\"}]"));
    assert_eq!(small, Ok(parse("[\"a\", {\"b\": \"\\n\"}]")));
}

#[test]
fn a_writer_returns_a_refused_reservation_of_its_buffer() {
    let zero = || Value::Integer(Integer::from(0_u64));
    let items = Value::Array((0..100_000).map(|_| zero()).collect());
    let refused = limited(LIMIT, || try_indented_by_nonfinite(&items, 1));
    let bytes = refused.expect_err("the text passes the limit").bytes();
    assert!(bytes <= 2, "a push of {bytes} bytes found no room");
    assert_eq!(
        try_indented_by_nonfinite(&items, 1),
        Ok(indented_by_nonfinite(&items, 1))
    );
    let pairs = Value::Array((0..3000).map(|_| Value::Array(vec![zero()])).collect());
    let two = indented_in_order(&pairs);
    assert!(two.len() < LIMIT, "the form of two spaces fits");
    let narrow = limited(LIMIT, || try_indented_in_order_by(&pairs, 1));
    assert_eq!(narrow, Ok(indented_in_order_by(&pairs, 1)));
    let wide = limited(LIMIT, || try_indented_in_order_by(&pairs, 8));
    assert!(wide.is_err(), "the form of eight spaces passes the limit");
    assert_eq!(
        try_indented_in_order_by(&pairs, 8),
        Ok(indented_in_order_by(&pairs, 8))
    );
}

#[test]
fn a_writer_returns_a_refused_reservation_of_its_sorted_members() {
    let Ok(Ok(object)) = try_parse(&keyed(20_000)) else {
        panic!("the object reads");
    };
    let scratch = 20_000 * size_of::<&(Text, Value)>();
    assert!(scratch > LIMIT);
    let refused = limited(LIMIT, || try_indented_by_nonfinite(&object, 1));
    assert_eq!(refused.map_err(Unfit::bytes), Err(scratch));
    let in_order = limited(LIMIT, || try_indented_in_order_by(&object, 1));
    let bytes = in_order.expect_err("the text passes the limit").bytes();
    assert!(bytes <= 12, "the layout in document order lists no members");
    assert_eq!(
        try_indented_by_nonfinite(&object, 1),
        Ok(indented_by_nonfinite(&object, 1))
    );
}

fn quoted_by_code_point(codes: &[u32], ascii: bool) -> String {
    let mut out = String::from("\"");
    for &code in codes {
        match code {
            0x22 => out.push_str("\\\""),
            0x5c => out.push_str("\\\\"),
            0xa => out.push_str("\\n"),
            0xd => out.push_str("\\r"),
            0x9 => out.push_str("\\t"),
            0x8 => out.push_str("\\b"),
            0xc => out.push_str("\\f"),
            0x20..=0x7e => out.extend(char::from_u32(code)),
            0x7f.. if !ascii => out.extend(char::from_u32(code)),
            0x1_0000.. => {
                let offset = code - 0x1_0000;
                let (high, low) = (0xd800 + (offset >> 10), 0xdc00 + (offset & 0x3ff));
                out.push_str(&format!("\\u{high:04x}\\u{low:04x}"));
            }
            _ => out.push_str(&format!("\\u{code:04x}")),
        }
    }
    out.push('"');
    out
}

#[test]
fn a_string_writes_each_code_point_in_its_form_whatever_stands_beside_it() {
    let edges = [
        0x0, 0x8, 0x9, 0xa, 0xc, 0xd, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x5b, 0x5c, 0x5d, 0x61, 0x7e,
        0x7f, 0x80, 0xe9, 0x7ff, 0x800, 0xd7ff, 0xd800, 0xdfff, 0xe000, 0xffff, 0x1_0000,
        0x10_ffff,
    ];
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(), (0..0x180).collect()];
    for one in edges {
        rows.push(vec![one]);
        for two in edges {
            rows.push(vec![one, two]);
            rows.push(vec![0x61, one, 0x62, 0x63, two, 0x64]);
            rows.push(vec![one, 0x61, 0x62, two]);
        }
    }
    for codes in rows {
        let held = Text::from_code_points(codes.iter().copied()).expect("code points");
        let value = Value::String(held);
        assert_eq!(
            text(&value),
            quoted_by_code_point(&codes, true),
            "{codes:x?}"
        );
        if codes.iter().all(|code| !(0xd800..=0xdfff).contains(code)) {
            assert_eq!(
                indented_unescaped(&value, 1).as_deref(),
                Ok(quoted_by_code_point(&codes, false).as_str()),
                "{codes:x?}"
            );
        }
    }
}

/// `Unfit(n)` records the requested reservation size in bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ended {
    Written,
    Unfit(usize),
    NonFinite(f64),
}

/// The text `write` appends to a buffer with room for `room` more bytes, and how the call ends.
/// The buffer holds more than `scratch` bytes before the call, so the thread's limit of `scratch`
/// bytes refuses each growth of the buffer and admits a list of members of up to `scratch` bytes.
fn written_into(room: usize, scratch: usize, value: &Value, layout: Layout) -> (String, Ended) {
    let mut out = String::with_capacity(scratch + room + 1);
    let held = out.capacity() - room;
    out.push_str(&"#".repeat(held));
    let ended = limited(scratch, || match write(value, &mut out, layout) {
        Ok(()) => Ended::Written,
        Err(Unwritten::Unfit(unfit)) => Ended::Unfit(unfit.bytes()),
        Err(Unwritten::NonFinite(float)) => Ended::NonFinite(float.value()),
    });
    (out.split_off(held), ended)
}

/// Asserts that `write` appends `pieces` in order, each behind a reservation of its own bytes. For
/// every room short of the whole text the buffer gains each piece that fits whole and the call
/// returns the byte count of the next piece; with room for every piece the call ends as `end`.
fn assert_pieces(value: &Value, layout: Layout, scratch: usize, pieces: &[&str], end: Ended) {
    let whole = pieces.concat();
    for room in 0..=whole.len() {
        let mut held = 0;
        let fits = |piece: &&&str| {
            held += piece.len();
            held <= room
        };
        let fitting = pieces.iter().take_while(fits).count();
        let ended = pieces
            .get(fitting)
            .map_or(end, |piece| Ended::Unfit(piece.len()));
        assert_eq!(
            written_into(room, scratch, value, layout),
            (pieces[..fitting].concat(), ended),
            "room for {room} bytes"
        );
    }
}

#[test]
fn each_layout_reserves_its_pieces_in_the_order_of_the_text() {
    let value = parse(r#"{"b":[1,-2,[]],"a":{"k\t":null},"c":"\u00e9x"}"#).expect("parses");
    let scratch = 3 * size_of::<&(Text, Value)>();
    #[rustfmt::skip]
    let sorted = [
        "{", "\n", "  ", "\"", "a", "\"", ": ",
        "{", "\n", "    ", "\"", "k", "\\t", "\"", ": ", "null", "\n", "  ", "}",
        ",", "\n", "  ", "\"", "b", "\"", ": ",
        "[", "\n", "    ", "1", ",", "\n", "    ", "-", "2", ",", "\n", "    ", "[", "]",
        "\n", "  ", "]",
        ",", "\n", "  ", "\"", "c", "\"", ": ", "\"", "\\u00e9", "x", "\"",
        "\n", "}",
    ];
    assert_eq!(indented(&value), Ok(sorted.concat()));
    assert_pieces(&value, Layout::SORTED, scratch, &sorted, Ended::Written);
    #[rustfmt::skip]
    let in_order = [
        "{", "\n", "  ", "\"", "b", "\"", ": ",
        "[", "\n", "    ", "1", ",", "\n", "    ", "-", "2", ",", "\n", "    ", "[", "]",
        "\n", "  ", "]",
        ",", "\n", "  ", "\"", "a", "\"", ": ",
        "{", "\n", "    ", "\"", "k", "\\t", "\"", ": ", "null", "\n", "  ", "}",
        ",", "\n", "  ", "\"", "c", "\"", ": ", "\"", "\\u00e9", "x", "\"",
        "\n", "}",
    ];
    assert_eq!(indented_in_order(&value), in_order.concat());
    assert_pieces(&value, Layout::IN_ORDER, 0, &in_order, Ended::Written);
    #[rustfmt::skip]
    let spaced = [
        "{", "\"", "b", "\"", ": ", "[", "1", ", ", "-", "2", ", ", "[", "]", "]",
        ", ", "\"", "a", "\"", ": ", "{", "\"", "k", "\\t", "\"", ": ", "null", "}",
        ", ", "\"", "c", "\"", ": ", "\"", "\\u00e9", "x", "\"", "}",
    ];
    assert_eq!(line(&value), spaced.concat());
    assert_pieces(&value, Layout::LINE, 0, &spaced, Ended::Written);
    #[rustfmt::skip]
    let compact = [
        "{", "\"", "a", "\"", ":", "{", "\"", "k", "\\t", "\"", ":", "null", "}",
        ",", "\"", "b", "\"", ":", "[", "1", ",", "-", "2", ",", "[", "]", "]",
        ",", "\"", "c", "\"", ":", "\"", "\\u00e9", "x", "\"", "}",
    ];
    assert_eq!(text_sorted(&value), compact.concat());
    assert_pieces(
        &value,
        Layout::COMPACT_SORTED,
        scratch,
        &compact,
        Ended::Written,
    );
}

#[test]
fn the_list_in_key_order_is_reserved_ahead_of_the_brace_and_a_nested_list_behind_its_key() {
    let value = parse(r#"{"b":0,"a":{"z":1,"y":2,"x":3}}"#).expect("parses");
    let reference = size_of::<&(Text, Value)>();
    let whole = indented_by_nonfinite(&value, 2).len();
    let no_list = written_into(0, 0, &value, Layout::SORTED_NONFINITE);
    assert_eq!(no_list, (String::new(), Ended::Unfit(2 * reference)));
    let no_brace = written_into(0, 0, &value, Layout::IN_ORDER);
    assert_eq!(no_brace, (String::new(), Ended::Unfit(1)));
    let ahead = "{\n  \"a\": ".to_owned();
    for room in [ahead.len(), whole] {
        let outer_alone = written_into(room, 2 * reference, &value, Layout::SORTED_NONFINITE);
        assert_eq!(outer_alone, (ahead.clone(), Ended::Unfit(3 * reference)));
    }
    let both = written_into(whole, 3 * reference, &value, Layout::SORTED_NONFINITE);
    assert_eq!(both, (indented_by_nonfinite(&value, 2), Ended::Written));
    let in_order = written_into(whole, 0, &value, Layout::IN_ORDER);
    assert_eq!(in_order, (indented_in_order(&value), Ended::Written));
}

#[test]
fn a_non_finite_float_is_refused_in_the_layout_s_order_behind_each_reservation_ahead_of_it() {
    let value = parse(r#"{"b":Infinity,"a":-Infinity,"c":NaN}"#).expect("parses");
    let scratch = 3 * size_of::<&(Text, Value)>();
    let ahead_sorted = ["{", "\n", "  ", "\"", "a", "\"", ": "];
    let first_by_key = Ended::NonFinite(f64::NEG_INFINITY);
    assert_pieces(&value, Layout::SORTED, scratch, &ahead_sorted, first_by_key);
    let strict_in_order = Layout {
        sort_keys: false,
        ..Layout::SORTED
    };
    let ahead_in_order = ["{", "\n", "  ", "\"", "b", "\"", ": "];
    let first_in_document = Ended::NonFinite(f64::INFINITY);
    assert_pieces(
        &value,
        strict_in_order,
        0,
        &ahead_in_order,
        first_in_document,
    );
    #[rustfmt::skip]
    let written = [
        "{", "\n", "  ", "\"", "a", "\"", ": ", "-Infinity",
        ",", "\n", "  ", "\"", "b", "\"", ": ", "Infinity",
        ",", "\n", "  ", "\"", "c", "\"", ": ", "NaN",
        "\n", "}",
    ];
    assert_eq!(indented_by_nonfinite(&value, 2), written.concat());
    assert_pieces(
        &value,
        Layout::SORTED_NONFINITE,
        scratch,
        &written,
        Ended::Written,
    );
}

/// Under a limit of 0 bytes, which refuses every request of the allocator, `write` appends each
/// finite float whole where the buffer has room for it and returns the float's byte count where it
/// has less. The fallible writers return the longest float's text under a limit of its 24 bytes
/// and that count under a limit of 23.
#[test]
fn a_finite_float_is_written_behind_the_one_reservation_of_its_text() {
    let floats = "[1.5,-0.0001,1e+16,-1.7976931348623157e+308,5e-324,123456789012345.67,100.0,53.0,0.0,-0.0]";
    let value = parse(floats).expect("parses");
    #[rustfmt::skip]
    let pieces = [
        "[", "\n", "  ", "1.5",
        ",", "\n", "  ", "-0.0001",
        ",", "\n", "  ", "1e+16",
        ",", "\n", "  ", "-1.7976931348623157e+308",
        ",", "\n", "  ", "5e-324",
        ",", "\n", "  ", "123456789012345.67",
        ",", "\n", "  ", "100.0",
        ",", "\n", "  ", "53.0",
        ",", "\n", "  ", "0.0",
        ",", "\n", "  ", "-0.0",
        "\n", "]",
    ];
    assert_eq!(indented_in_order(&value), pieces.concat());
    assert_pieces(&value, Layout::IN_ORDER, 0, &pieces, Ended::Written);
    let longest = Value::Float(f64::MIN);
    let text = "-1.7976931348623157e+308";
    assert_eq!(text.len(), 24);
    type Writer = fn(&Value, u8) -> Result<String, Unfit>;
    for writer in [
        try_indented_by_nonfinite as Writer,
        try_indented_in_order_by,
    ] {
        let written = limited(24, || writer(&longest, 2));
        assert_eq!(written.as_deref(), Ok(text));
        let refused = limited(23, || writer(&longest, 2));
        assert_eq!(refused.map_err(Unfit::bytes), Err(24));
    }
}
