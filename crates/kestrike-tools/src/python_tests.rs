use crate::json::tests::{SHAPES, Shape, nested, on_small_stack};
use crate::json::{Integer, MAX_DEPTH, Text, Value, parse};
use crate::python::{self, int, repr, repr_float, round, str_of, truthy};
use crate::python::{FLOAT_TEXT_BYTES, FloatText, float_text};
use std::fmt::Write as _;

#[test]
fn repr_float_writes_the_shortest_digits_in_python_notation() {
    #[rustfmt::skip]
    let rows: &[(&str, f64, &str)] = &[
        ("repr(0.0)", f64::from_bits(0x0000000000000000), "0.0"),
        ("repr(-0.0)", f64::from_bits(0x8000000000000000), "-0.0"),
        ("repr(53.0)", f64::from_bits(0x404a800000000000), "53.0"),
        ("repr(1.5)", f64::from_bits(0x3ff8000000000000), "1.5"),
        ("repr(0.1)", f64::from_bits(0x3fb999999999999a), "0.1"),
        ("repr(0.0001)", f64::from_bits(0x3f1a36e2eb1c432d), "0.0001"),
        ("repr(1e-05)", f64::from_bits(0x3ee4f8b588e368f1), "1e-05"),
        ("repr(1.5e-07)", f64::from_bits(0x3e8421f5f40d8376), "1.5e-07"),
        ("repr(1000000000000000.0)", f64::from_bits(0x430c6bf526340000), "1000000000000000.0"),
        ("repr(1e+16)", f64::from_bits(0x4341c37937e08000), "1e+16"),
        ("repr(9999999999999998.0)", f64::from_bits(0x4341c37937e07fff), "9999999999999998.0"),
        ("repr(1.2345678901234568e+17)", f64::from_bits(0x437b69b4ba630f35), "1.2345678901234568e+17"),
        ("repr(1e+22)", f64::from_bits(0x4480f0cf064dd592), "1e+22"),
        ("repr(5e-324)", f64::from_bits(0x0000000000000001), "5e-324"),
        ("repr(1.7976931348623157e+308)", f64::from_bits(0x7fefffffffffffff), "1.7976931348623157e+308"),
        ("repr(-2.5)", f64::from_bits(0xc004000000000000), "-2.5"),
        ("repr(0.3333333333333333)", f64::from_bits(0x3fd5555555555555), "0.3333333333333333"),
        ("repr(9007199254740992.0)", f64::from_bits(0x4340000000000000), "9007199254740992.0"),
        ("repr(0.00030000000000000003)", f64::from_bits(0x3f33a92a30553262), "0.00030000000000000003"),
        ("repr(12345.678)", f64::from_bits(0x40c81cd6c8b43958), "12345.678"),
        ("repr(16074132311784.812)", f64::from_bits(0x42ad3d19e49dd1a0), "16074132311784.812"),
        ("repr(-638608141482010.2)", f64::from_bits(0xc302267c5b63c0d2), "-638608141482010.2"),
        ("repr(2.0 ** -1017)", f64::from_bits(0x0060000000000000), "7.120236347223045e-307"),
        ("repr(float('nan'))", f64::NAN, "nan"),
        ("repr(float('inf'))", f64::INFINITY, "inf"),
        ("repr(float('-inf'))", f64::NEG_INFINITY, "-inf"),
    ];
    for &(expression, value, python) in rows {
        assert_eq!(repr_float(value), python, "{expression}");
    }
}

#[test]
fn round_rounds_the_exact_binary_value_half_to_even() {
    #[rustfmt::skip]
    let rows: &[(&str, f64, &str)] = &[
        ("round(0.0625, 3)", f64::from_bits(0x3fb0000000000000), "0.062"),
        ("round(2.0005, 3)", f64::from_bits(0x4000010624dd2f1b), "2.001"),
        ("round(0.1875, 3)", f64::from_bits(0x3fc8000000000000), "0.188"),
        ("round(0.3125, 3)", f64::from_bits(0x3fd4000000000000), "0.312"),
        ("round(1.0005, 3)", f64::from_bits(0x3ff0020c49ba5e35), "1.0"),
        ("round(2.675, 3)", f64::from_bits(0x4005666666666666), "2.675"),
        ("round(-0.0001, 3)", f64::from_bits(0xbf1a36e2eb1c432d), "-0.0"),
        ("round(-0.0, 3)", f64::from_bits(0x8000000000000000), "-0.0"),
        ("round(0.0005, 3)", f64::from_bits(0x3f40624dd2f1a9fc), "0.001"),
        ("round(1e+308, 3)", f64::from_bits(0x7fe1ccf385ebc8a0), "1e+308"),
        ("round(123.4565, 3)", f64::from_bits(0x405edd374bc6a7f0), "123.457"),
        ("round(-1.0005, 3)", f64::from_bits(0xbff0020c49ba5e35), "-1.0"),
        ("round(5e-324, 3)", f64::from_bits(0x0000000000000001), "0.0"),
        ("round(12345678.9995, 3)", f64::from_bits(0x41678c29dffbe76d), "12345679.0"),
    ];
    for &(expression, value, python) in rows {
        let Some(Value::Float(rounded)) = round(&Value::Float(value), 3) else {
            panic!("{expression} is a float");
        };
        assert_eq!(repr_float(rounded), python, "{expression}");
    }
    let rows: [(&str, Value, Option<Value>); 5] = [
        (
            "round(7, 3)",
            Value::Integer(Integer::from(7_u64)),
            Some(Value::Integer(Integer::from(7_u64))),
        ),
        (
            "round(True, 3)",
            Value::Bool(true),
            Some(Value::Integer(Integer::from(1_u64))),
        ),
        (
            "round(float('inf'), 3)",
            Value::Float(f64::INFINITY),
            Some(Value::Float(f64::INFINITY)),
        ),
        (
            "round('1', 3) raises TypeError",
            Value::String(Text::from("1")),
            None,
        ),
        ("round(None, 3) raises TypeError", Value::Null, None),
    ];
    for (expression, value, python) in rows {
        assert_eq!(round(&value, 3), python, "{expression}");
    }
}

#[test]
fn int_truncates_a_finite_float_toward_zero() {
    let rows: [(&str, f64, &str); 3] = [
        ("int(-2.7)", -2.7, "-2"),
        ("int(1e20)", 1e20, "100000000000000000000"),
        ("int(0.5)", 0.5, "0"),
    ];
    for (expression, value, python) in rows {
        let found = int(&Value::Float(value)).expect("a finite float converts");
        assert_eq!(found.to_string(), python, "{expression}");
    }
    assert!(
        int(&Value::Float(f64::NAN)).is_err(),
        "int(float('nan')) raises ValueError"
    );
    assert!(int(&Value::Null).is_err(), "int(None) raises TypeError");
}

#[test]
fn int_strips_python_int_whitespace_and_refuses_past_the_digit_limit() {
    let rows: [(&str, String, Option<String>); 12] = [
        (
            "int('\\x1c12') raises ValueError",
            "\u{1c}12".to_owned(),
            None,
        ),
        (
            "int('12\\x1f') raises ValueError",
            "12\u{1f}".to_owned(),
            None,
        ),
        (
            "int('\\u300012')",
            "\u{3000}12".to_owned(),
            Some("12".to_owned()),
        ),
        (
            "int('\\x8512')",
            "\u{85}12".to_owned(),
            Some("12".to_owned()),
        ),
        (
            "int(' -1_2 \\u3000')",
            " -1_2 \u{3000}".to_owned(),
            Some("-12".to_owned()),
        ),
        ("int('-007')", "-007".to_owned(), Some("-7".to_owned())),
        ("int('0' * 4301) raises ValueError", "0".repeat(4301), None),
        (
            "int('1_' * 2150 + '1') has 2151 digits",
            format!("{}1", "1_".repeat(2150)),
            Some("1".repeat(2151)),
        ),
        (
            "int('ab' * 3000) raises ValueError",
            "ab".repeat(3000),
            None,
        ),
        (
            "int('1' * 4300 + 'x') raises ValueError",
            format!("{}x", "1".repeat(4300)),
            None,
        ),
        (
            "int('1' * 4301 + '_') raises ValueError",
            format!("{}_", "1".repeat(4301)),
            None,
        ),
        (
            "int(' ' + '1' * 4300 + ' ')",
            format!(" {} ", "1".repeat(4300)),
            Some("1".repeat(4300)),
        ),
    ];
    for (expression, given, python) in rows {
        let found = int(&Value::String(Text::from(given)));
        match python {
            Some(digits) => assert_eq!(
                found.map(|value| value.to_string()),
                Ok(digits),
                "{expression}"
            ),
            None => assert!(found.is_err(), "{expression}"),
        }
    }
    for (expression, digits) in [
        ("round(1.5, 400)", 400),
        ("round(1.5, 2**64 - 1)", usize::MAX),
    ] {
        assert_eq!(
            round(&Value::Float(1.5), digits),
            Some(Value::Float(1.5)),
            "{expression} == 1.5"
        );
    }
}

#[test]
fn int_reports_the_digit_limit_only_for_a_run_of_digits_past_it() {
    #[rustfmt::skip]
    let rows: [(&str, String, bool); 5] = [
        ("int('1' * 4301 + 'x') raises 'Exceeds the limit (4300)'", format!("{}x", "1".repeat(4301)), true),
        ("int('-' + '1' * 4301 + 'x') raises 'Exceeds the limit (4300)'", format!("-{}x", "1".repeat(4301)), true),
        ("int('x' + '1' * 4301) raises 'invalid literal'", format!("x{}", "1".repeat(4301)), false),
        ("int('1 ' * 3000) raises 'invalid literal'", "1 ".repeat(3000), false),
        ("int('1' * 4301 + '__1') raises 'invalid literal'", format!("{}__1", "1".repeat(4301)), false),
    ];
    for (expression, given, limit) in rows {
        let message = int(&Value::String(Text::from(given))).expect_err(expression);
        assert_eq!(message.contains("limit"), limit, "{expression}: {message}");
    }
}

#[test]
fn python_int_reads_the_forms_python_reads() {
    let int = |text: &str| python::int(&parse(text).expect("the value parses"));
    let integer = |negative, digits: &str| Integer::from_digits(negative, digits).expect("digits");
    assert_eq!(int(r#""1_0""#), Ok(integer(false, "10")));
    assert_eq!(int(r#"" +7 ""#), Ok(integer(false, "7")));
    assert_eq!(int(r#""\u00a0-0\u3000""#), Ok(integer(false, "0")));
    assert_eq!(
        int(r#""\t\n\u000b\f\r\u0085 -12\u2028""#),
        Ok(integer(true, "12"))
    );
    assert_eq!(int(r#""007""#), Ok(integer(false, "7")));
    assert_eq!(int("true"), Ok(integer(false, "1")));
    assert_eq!(int("12"), Ok(integer(false, "12")));
    assert_eq!(int("-12"), Ok(integer(true, "12")));
    for refused in [
        r#""1__0""#,
        r#""_1""#,
        r#""1_""#,
        r#""""#,
        r#""0x1""#,
        "[]",
        "{}",
        r#""- 1""#,
    ] {
        assert!(int(refused).is_err(), "{refused}");
    }
    // U+001C to U+001F are white space to `str.isspace()` but stay in the string `int()` reads, so a
    // digit string that carries one at either end is refused.
    for separator in ["\\u001c", "\\u001d", "\\u001e", "\\u001f"] {
        for refused in [format!("\"{separator}5\""), format!("\"5{separator}\"")] {
            assert!(int(&refused).is_err(), "{refused}");
        }
    }
}

#[test]
fn python_len_counts_characters_items_and_members() {
    let len = |text: &str| python::len(&parse(text).expect("the value parses"));
    assert_eq!(len(r#""\u00e9a""#), Some(2));
    assert_eq!(len("[1,[2,3]]"), Some(2));
    assert_eq!(len(r#"{"a":1}"#), Some(1));
    assert_eq!(len("7"), None);
    assert_eq!(python::len(&Value::Bool(true)), None);
}

#[test]
fn int_refuses_a_surrogate_at_an_edge_and_a_string_of_spaces_naming_the_whole_text() {
    #[rustfmt::skip]
    let rows: [(&str, &[u32], &str); 4] = [
        ("int('\\ud800 1') raises ValueError", &[0xd800, 0x20, 0x31], "invalid literal for int() with base 10: '\\ud800 1'"),
        ("int(' 1\\udc80') raises ValueError", &[0x20, 0x31, 0xdc80], "invalid literal for int() with base 10: ' 1\\udc80'"),
        ("int('   ') raises ValueError", &[0x20, 0x20, 0x20], "invalid literal for int() with base 10: '   '"),
        ("int('') raises ValueError", &[], "invalid literal for int() with base 10: ''"),
    ];
    for (expression, codes, python) in rows {
        let text =
            Text::from_code_points(codes.iter().copied()).expect("each code is at most U+10FFFF");
        assert_eq!(
            int(&Value::String(text)),
            Err(python.to_owned()),
            "{expression}"
        );
    }
}

#[test]
fn int_quotes_at_most_200_code_points_of_the_refused_text_s_repr() {
    let refused = |text: &str| int(&Value::String(Text::from(text))).unwrap_err();
    let prefix = "invalid literal for int() with base 10: ";
    let whole = "x".repeat(198);
    assert_eq!(refused(&whole), format!("{prefix}'{whole}'"));
    let cut = "x".repeat(199);
    assert_eq!(refused(&cut), format!("{prefix}'{cut}"));
    let wide = "\u{e9}".repeat(250);
    assert_eq!(refused(&wide), format!("{prefix}'{}", "\u{e9}".repeat(199)));
    let nuls = "\0".repeat(60);
    assert_eq!(
        refused(&nuls),
        format!("{prefix}'{}\\x0", "\\x00".repeat(49))
    );
    let late = format!("{}'", "a".repeat(300));
    assert_eq!(refused(&late), format!("{prefix}\"{}", "a".repeat(199)));
    for text in [whole, cut, wide, nuls, late] {
        let text = Text::from(text.as_str());
        let taken: String = text.repr().chars().take(200).collect();
        assert_eq!(text.repr_prefix(200), taken, "{text:?}");
    }
}

#[test]
fn repr_and_str_write_values_as_python_writes_the_loaded_objects() {
    let value = |text: &str| parse(text).expect("the value parses");
    #[rustfmt::skip]
    let rows: [(&str, &str, &str); 6] = [
        (r#"{"a": [1, 2.5, true, null, "x'y"], "b": {}}"#,
         r#"{'a': [1, 2.5, True, None, "x'y"], 'b': {}}"#, r#"{'a': [1, 2.5, True, None, "x'y"], 'b': {}}"#),
        ("[]", "[]", "[]"),
        (r#""\u00e9\n""#, "'\u{e9}\\n'", "\u{e9}\n"),
        ("1e400", "inf", "inf"),
        ("true", "True", "True"),
        ("false", "False", "False"),
    ];
    for (text, repr, str_of) in rows {
        assert_eq!(python::repr(&value(text)), repr, "{text}");
        assert_eq!(python::str_of(&value(text)), str_of, "{text}");
    }
}

/// Each row is `json.loads(left) == json.loads(right)` and holds in both directions: numbers and
/// booleans compare by exact value across the three kinds, an integer past 2⁵³ against a float included,
/// objects by their members in any key order, and a `NaN` equals itself only as a member, where both are
/// the one object the reader gives.
#[test]
fn equal_is_the_equality_of_the_python_values() {
    let value = |text: &str| parse(text).expect("the value parses");
    let googol_4 = format!("1{}", "0".repeat(400));
    #[rustfmt::skip]
    let rows: [(&str, &str, bool); 42] = [
        (r#"{"a": 1, "b": [2, "c"]}"#, r#"{"b": [2, "c"], "a": 1}"#, true),
        (r#"{"a": 1}"#, r#"{"a": 1, "b": 2}"#, false),
        ("[1, 2]", "[2, 1]", false),
        ("1", "1", true),
        ("1.5", "1.5", true),
        ("1", "1.0", true),
        ("1", "true", true),
        ("0", "false", true),
        (r#""1""#, "1", false),
        ("2", "2.0", true),
        ("1.0", "true", true),
        ("0.0", "false", true),
        ("-0.0", "0", true),
        ("2", "true", false),
        ("null", "null", true),
        ("null", "false", false),
        ("null", "0", false),
        ("9007199254740993", "9007199254740992.0", false),
        ("9007199254740992", "9007199254740992.0", true),
        ("9007199254740993", "9007199254740993.0", false),
        (&googol_4, "1e400", false),
        ("10000000000000000000000", "1e22", true),
        ("100000000000000000000000", "1e23", false),
        ("-3", "-3.0", true),
        ("-3", "-3.5", false),
        ("NaN", "NaN", false),
        ("[NaN]", "[NaN]", true),
        (r#"{"a": NaN}"#, r#"{"a": NaN}"#, true),
        ("[[NaN, 1]]", "[[NaN, 1.0]]", true),
        ("Infinity", "1e400", true),
        ("-Infinity", "Infinity", false),
        (r#"[1, [true, {"k": 2.0}]]"#, r#"[true, [1.0, {"k": 2}]]"#, true),
        (r#"{"a": 1, "b": 2}"#, r#"{"a": 2, "b": 1}"#, false),
        (r#"{"a": 1}"#, r#"{"b": 1}"#, false),
        (r#""a""#, r#""a""#, true),
        (r#""\ud800""#, r#""\ud800""#, true),
        (r#""\ud800""#, r#""\udfff""#, false),
        ("[]", "{}", false),
        ("[]", r#""""#, false),
        (r#""""#, "false", false),
        ("[1]", "[1, 2]", false),
        (r#""\ud83d\ude00""#, "\"\u{1f600}\"", true),
    ];
    for (left, right, equal) in rows {
        let (left, right) = (value(left), value(right));
        assert_eq!(python::equal(&left, &right), equal, "{left:?} == {right:?}");
        assert_eq!(python::equal(&right, &left), equal, "{right:?} == {left:?}");
    }
    let nan = value("NaN");
    assert!(python::same(&nan, &nan) && !python::same(&nan, &value("1")));
    assert!(python::same(&value("[1]"), &value("[true]")));
}

/// Each row is `json.loads(left) < json.loads(right)`, `None` where Python raises its type error: an
/// integer against a float by exact value, texts by code point with a lone surrogate below U+E000,
/// arrays by their first members that differ under Python's equality, and no order for an object, null
/// or two kinds.
#[test]
fn less_is_the_order_of_the_python_values() {
    let value = |text: &str| parse(text).expect("the value parses");
    let googol_4 = format!("1{}", "0".repeat(400));
    let below = format!("-{googol_4}");
    #[rustfmt::skip]
    let rows: [(&str, &str, Option<bool>); 50] = [
        ("1", "2", Some(true)),
        ("2", "1", Some(false)),
        ("1", "1.0", Some(false)),
        ("1", "1.5", Some(true)),
        ("true", "2", Some(true)),
        ("false", "true", Some(true)),
        ("-0.0", "0", Some(false)),
        ("1", "NaN", Some(false)),
        ("NaN", "1", Some(false)),
        ("NaN", "NaN", Some(false)),
        ("9007199254740992.0", "9007199254740993", Some(true)),
        ("9007199254740993", "9007199254740992.0", Some(false)),
        ("9007199254740993", "9007199254740994.0", Some(true)),
        ("-9007199254740993", "-9007199254740992.0", Some(true)),
        ("-2.5", "-2", Some(true)),
        ("-2", "-2.5", Some(false)),
        ("2", "2.5", Some(true)),
        ("3", "2.5", Some(false)),
        (&googol_4, "Infinity", Some(true)),
        ("-Infinity", &below, Some(true)),
        ("Infinity", &googol_4, Some(false)),
        (r#""a""#, r#""b""#, Some(true)),
        (r#""b""#, r#""a""#, Some(false)),
        (r#""a""#, r#""a""#, Some(false)),
        (r#""\ud800""#, r#""\ue000""#, Some(true)),
        (r#""\ue000""#, r#""\ud83d\ude00""#, Some(true)),
        (r#""\uffff""#, r#""\ud83d\ude00""#, Some(true)),
        (r#""""#, r#""a""#, Some(true)),
        ("[1, 2]", "[1, 3]", Some(true)),
        ("[1, 2]", "[1]", Some(false)),
        ("[1]", "[1, 2]", Some(true)),
        ("[]", "[]", Some(false)),
        (r#"[1.0, "b"]"#, r#"[1, "a"]"#, Some(false)),
        (r#"[1, "a"]"#, r#"[true, "b"]"#, Some(true)),
        ("[NaN, 1]", "[NaN, 2]", Some(true)),
        ("[NaN]", "[1]", Some(false)),
        ("[[1, 2]]", "[[1.0, 3]]", Some(true)),
        (r#"[{"a": 1, "b": 2}, 1]"#, r#"[{"b": 2, "a": 1}, 2]"#, Some(true)),
        ("[null, 1]", "[null, 2]", Some(true)),
        ("1", r#""a""#, None),
        (r#""a""#, "1", None),
        ("null", "null", None),
        ("{}", "{}", None),
        ("[1]", r#"["a"]"#, None),
        (r#"[1, "a"]"#, "[1, 2]", None),
        ("[]", "1", None),
        ("NaN", r#""a""#, None),
        (r#"[{"a": 1}]"#, r#"[{"a": 2}]"#, None),
        ("[null]", "[1]", None),
        ("true", r#""a""#, None),
    ];
    for (left, right, less) in rows {
        let (left, right) = (value(left), value(right));
        assert_eq!(python::less(&left, &right), less, "{left:?} < {right:?}");
    }
}

#[test]
fn decimal_reads_digits_of_any_script_up_to_the_limit() {
    let digits = |text: &str| python::decimal(text).map(|integer| integer.to_string());
    assert_eq!(digits("0042"), Ok("42".to_owned()));
    assert_eq!(digits("\u{664}\u{662}"), Ok("42".to_owned()));
    assert_eq!(digits("\u{1d7d7}"), Ok("9".to_owned()));
    assert_eq!(digits("\u{1d7d8}\u{1d7e3}"), Ok("1".to_owned()));
    assert_eq!(digits("\u{1d7e2}"), Ok("0".to_owned()));
    for refused in ["", "4a", "1_0", "_"] {
        assert_eq!(
            digits(refused),
            Err(format!(
                "no decimal digits: {}",
                crate::text::Text::from(refused).repr()
            )),
            "{refused:?}"
        );
    }
    assert_eq!(
        python::int_digits("1_0").map(|integer| integer.to_string()),
        Ok("10".to_owned()),
        "the scan's reading drops the underscore"
    );
    assert_eq!(
        digits(&format!("a{}", "1".repeat(4301))),
        Err(format!(
            "no decimal digits: {}",
            crate::text::Text::from(format!("a{}", "1".repeat(4301)).as_str()).repr()
        )),
        "a non-digit is refused before the count"
    );
    assert_eq!(
        digits(&format!("0{}", "1".repeat(4300))),
        Err("a string of 4301 digits passes the limit of 4300 for integer conversion".to_owned()),
        "a leading zero counts"
    );
    assert_eq!(digits(&"1".repeat(4300)).map(|text| text.len()), Ok(4300));
}

#[test]
fn repr_writes_nested_values_quotes_and_escapes_as_python_does() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, &str)] = &[
        ("repr(json.loads('-12'))", "-12", "-12"),
        ("repr(json.loads('0.1'))", "0.1", "0.1"),
        (r#"repr(json.loads('"it\'s"'))"#, r#""it's""#, r#""it's""#),
        (r#"repr(json.loads('"a\\\\b\\n"'))"#, r#""a\\b\n""#, r"'a\\b\n'"),
        (r#"repr(json.loads('"\\ud800"'))"#, r#""\ud800""#, r"'\ud800'"),
        ("repr(json.loads('[1, [2.5, null]]'))", "[1, [2.5, null]]", "[1, [2.5, None]]"),
        (r#"repr(json.loads('{"b": {"a": []}, "a": "x"}'))"#, r#"{"b": {"a": []}, "a": "x"}"#, "{'b': {'a': []}, 'a': 'x'}"),
    ];
    for &(expression, text, python) in rows {
        let value = parse(text).expect("the row is JSON");
        assert_eq!(python::repr(&value), python, "{expression}");
    }
}

/// `repr` of the value `json.loads` gives for each JSON text, recorded from Python 3.9.25. An unassigned
/// code point, U+0378, is written as it is, where Python escapes it.
#[test]
fn repr_writes_a_json_value_as_python_writes_its_value() {
    let rows: &[(&str, &str)] = &[
        (r#""paused""#, r#"'paused'"#),
        (r#"{}"#, r#"{}"#),
        (r#"{"nodes":5}"#, r#"{'nodes': 5}"#),
        (r#"1"#, r#"1"#),
        (r#"false"#, r#"False"#),
        (r#"0.0"#, r#"0.0"#),
        (r#"null"#, r#"None"#),
        (r#"true"#, r#"True"#),
        (r#"-0.0"#, r#"-0.0"#),
        (r#"NaN"#, r#"nan"#),
        (r#"Infinity"#, r#"inf"#),
        (r#"1e+16"#, r#"1e+16"#),
        (r#"[]"#, r#"[]"#),
        (
            r#"[1,"a'b",null,{"k":[2.5]}]"#,
            r#"[1, "a'b", None, {'k': [2.5]}]"#,
        ),
        (r#""a\"b'c""#, r#"'a"b\'c'"#),
        (r#""\udcff""#, r#"'\udcff'"#),
        (r#""\u0378""#, "'\u{378}'"),
        (r#""\u007f\u2028""#, r#"'\x7f\u2028'"#),
        (
            r#"1000000000000000000000000000000"#,
            r#"1000000000000000000000000000000"#,
        ),
    ];
    for (json, written) in rows {
        let value = parse(json).expect("JSON");
        assert_eq!(repr(&value), *written, "repr(json.loads({json:?}))");
    }
}

/// `str` of a string is the string itself, and of every other value its `repr`; truth is Python's.
#[test]
fn str_and_truth_follow_python() {
    let rows: &[(&str, &str, bool)] = &[
        ("\"a'b\"", "a'b", true),
        ("\"\"", "", false),
        ("\" \"", " ", true),
        ("[\"a\"]", "['a']", true),
        ("[]", "[]", false),
        ("{}", "{}", false),
        ("{\"a\": 0}", "{'a': 0}", true),
        ("0", "0", false),
        ("-0", "0", false),
        ("7", "7", true),
        ("0.0", "0.0", false),
        ("-0.0", "-0.0", false),
        ("NaN", "nan", true),
        ("0.5", "0.5", true),
        ("true", "True", true),
        ("false", "False", false),
        ("null", "None", false),
    ];
    for (json, shown, truth) in rows {
        let value = parse(json).expect("JSON");
        assert_eq!(
            str_of(&value),
            Text::from(*shown),
            "str(json.loads({json:?}))"
        );
        assert_eq!(truthy(&value), *truth, "bool(json.loads({json:?}))");
    }
}

#[test]
fn format_g_writes_six_significant_digits_as_python_formats_g() {
    #[rustfmt::skip]
    let rows: &[(&str, f64, &str)] = &[
        ("format(0.0, 'g')", f64::from_bits(0x0000000000000000), "0"),
        ("format(-0.0, 'g')", f64::from_bits(0x8000000000000000), "-0"),
        ("format(900.0, 'g')", f64::from_bits(0x408c200000000000), "900"),
        ("format(1295.0, 'g')", f64::from_bits(0x40943c0000000000), "1295"),
        ("format(3255.0, 'g')", f64::from_bits(0x40a96e0000000000), "3255"),
        ("format(13000.0, 'g')", f64::from_bits(0x40c9640000000000), "13000"),
        ("format(1295.5, 'g')", f64::from_bits(0x40943e0000000000), "1295.5"),
        ("format(820.25, 'g')", f64::from_bits(0x4089a20000000000), "820.25"),
        ("format(123.456789, 'g')", f64::from_bits(0x405edd3c07ee0b0b), "123.457"),
        ("format(3.0000005, 'g')", f64::from_bits(0x40080000431bde83), "3"),
        ("format(0.1, 'g')", f64::from_bits(0x3fb999999999999a), "0.1"),
        ("format(-2.5, 'g')", f64::from_bits(0xc004000000000000), "-2.5"),
        ("format(999999.0, 'g')", f64::from_bits(0x412e847e00000000), "999999"),
        ("format(999999.5, 'g')", f64::from_bits(0x412e847f00000000), "1e+06"),
        ("format(1000000.0, 'g')", f64::from_bits(0x412e848000000000), "1e+06"),
        ("format(123456.5, 'g')", f64::from_bits(0x40fe240800000000), "123456"),
        ("format(123457.5, 'g')", f64::from_bits(0x40fe241800000000), "123458"),
        ("format(1234565.0, 'g')", f64::from_bits(0x4132d68500000000), "1.23456e+06"),
        ("format(1e+16, 'g')", f64::from_bits(0x4341c37937e08000), "1e+16"),
        ("format(1e+300, 'g')", f64::from_bits(0x7e37e43c8800759c), "1e+300"),
        ("format(1.7976931348623157e+308, 'g')", f64::from_bits(0x7fefffffffffffff), "1.79769e+308"),
        ("format(0.0001, 'g')", f64::from_bits(0x3f1a36e2eb1c432d), "0.0001"),
        ("format(9.9999995e-05, 'g')", f64::from_bits(0x3f1a36e2d51ec34b), "0.0001"),
        ("format(1e-05, 'g')", f64::from_bits(0x3ee4f8b588e368f1), "1e-05"),
        ("format(1.5000000000000002e-05, 'g')", f64::from_bits(0x3eef75104d551d6a), "1.5e-05"),
        ("format(5e-324, 'g')", f64::from_bits(0x0000000000000001), "4.94066e-324"),
        ("format(inf, 'g')", f64::INFINITY, "inf"),
        ("format(-inf, 'g')", f64::NEG_INFINITY, "-inf"),
        ("format(nan, 'g')", f64::NAN, "nan"),
    ];
    for &(call, value, expected) in rows {
        assert_eq!(python::format_g(value), expected, "{call}");
    }
}

/// Python 3.9.25 (`python3 -I`) printed each row's `expected` string for `format(value, '.4g')`.
#[test]
fn format_general_writes_four_significant_digits_as_python_formats_4g() {
    let four = std::num::NonZeroUsize::new(4).expect("4 is above 0");
    #[rustfmt::skip]
    let rows: &[(&str, f64, &str)] = &[
        ("format(0.15625, '.4g')", f64::from_bits(0x3fc4000000000000), "0.1562"),
        ("format(0.15635, '.4g')", f64::from_bits(0x3fc40346dc5d6388), "0.1563"),
        ("format(9.9996e-05, '.4g')", f64::from_bits(0x3f1a369e32eca291), "0.0001"),
        ("format(9.9994e-05, '.4g')", f64::from_bits(0x3f1a367bd6d4d244), "9.999e-05"),
        ("format(9999.6, '.4g')", f64::from_bits(0x40c387cccccccccd), "1e+04"),
        ("format(9999.4, '.4g')", f64::from_bits(0x40c387b333333333), "9999"),
        ("format(0.0, '.4g')", f64::from_bits(0x0000000000000000), "0"),
        ("format(-0.0, '.4g')", f64::from_bits(0x8000000000000000), "-0"),
        ("format(0.89996, '.4g')", f64::from_bits(0x3feccc78e9f6a93f), "0.9"),
        ("format(0.89994, '.4g')", f64::from_bits(0x3feccc4ef88b9778), "0.8999"),
        ("format(123456.0, '.4g')", f64::from_bits(0x40fe240000000000), "1.235e+05"),
        ("format(1e-05, '.4g')", f64::from_bits(0x3ee4f8b588e368f1), "1e-05"),
    ];
    for &(call, value, expected) in rows {
        assert_eq!(python::format_general(value, four), expected, "{call}");
    }
}

/// Python 3.9.25 (`python3 -I`) printed each row's `expected` string for `format(value, '.70000g')`, a
/// count past the precision the standard library's formatter takes.
#[test]
fn format_general_writes_the_exact_decimal_at_a_count_past_every_doubles_digits() {
    let count = std::num::NonZeroUsize::new(70_000).expect("70,000 is above 0");
    #[rustfmt::skip]
    let rows: &[(&str, f64, &str)] = &[
        ("format(0.1, '.70000g')", f64::from_bits(0x3fb999999999999a), "0.1000000000000000055511151231257827021181583404541015625"),
        ("format(1e+22, '.70000g')", f64::from_bits(0x4480f0cf064dd592), "10000000000000000000000"),
        ("format(2.0 ** -20, '.70000g')", f64::from_bits(0x3eb0000000000000), "9.5367431640625e-07"),
        ("format(123456.789, '.70000g')", f64::from_bits(0x40fe240c9fbe76c9), "123456.789000000004307366907596588134765625"),
        ("format(5e-324, '.70000g')", f64::from_bits(0x0000000000000001), "4.940656458412465441765687928682213723650598026143247644255856825006755072702087518652998363616359923797965646954457177309266567103559397963987747960107818781263007131903114045278458171678489821036887186360569987307230500063874091535649843873124733972731696151400317153853980741262385655911710266585566867681870395603106249319452715914924553293054565444011274801297099995419319894090804165633245247571478690147267801593552386115501348035264934720193790268107107491703332226844753335720832431936092382893458368060106011506169809753078342277318329247904982524730776375927247874656084778203734469699533647017972677717585125660551199131504891101451037862738167250955837389733598993664809941164205702637090279242767544565229087538682506419718265533447265625e-324"),
        ("format(2.225073858507201e-308, '.70000g')", f64::from_bits(0x000fffffffffffff), "2.2250738585072008890245868760858598876504231122409594654935248025624400092282356951787758888037591552642309780950434312085877387158357291821993020294379224223559819827501242041788969571311791082261043971979604000454897391938079198936081525613113376149842043271751033627391549782731594143828136275113838604094249464942286316695429105080201815926642134996606517803095075913058719846423906068637102005108723282784678843631944515866135041223479014792369585208321597621066375401613736583044193603714778355306682834535634005074073040135602968046375918583163124224521599262546494300836851861719422417646455137135420132217031370496583210154654068035397417906022589503023501937519773030945763173210852507299305089761582519159720757232455434770912461317493580281734466552734375e-308"),
        ("format(1.7976931348623157e+308, '.70000g')", f64::from_bits(0x7fefffffffffffff), "179769313486231570814527423731704356798070567525844996598917476803157260780028538760589558632766878171540458953514382464234321326889464182768467546703537516986049910576551282076245490090389328944075868508455133942304583236903222948165808559332123348274797826204144723168738177180919299881250404026184124858368"),
    ];
    for &(call, value, expected) in rows {
        assert_eq!(python::format_general(value, count), expected, "{call}");
    }
}

/// Python 3.9.25 (`python3 -I`) printed each row's `expected` string for its `format` call.
#[test]
fn format_general_writes_one_and_seventeen_significant_digits_as_python_formats_them() {
    #[rustfmt::skip]
    let rows: &[(&str, f64, usize, &str)] = &[
        ("format(2.5, '.1g')", f64::from_bits(0x4004000000000000), 1, "2"),
        ("format(3.5, '.1g')", f64::from_bits(0x400c000000000000), 1, "4"),
        ("format(9.5, '.1g')", f64::from_bits(0x4023000000000000), 1, "1e+01"),
        ("format(0.1, '.17g')", f64::from_bits(0x3fb999999999999a), 17, "0.10000000000000001"),
        ("format(1e+16, '.17g')", f64::from_bits(0x4341c37937e08000), 17, "10000000000000000"),
        ("format(1e+17, '.17g')", f64::from_bits(0x4376345785d8a000), 17, "1e+17"),
    ];
    for &(call, value, digits, expected) in rows {
        let digits = std::num::NonZeroUsize::new(digits).expect("a count above 0");
        assert_eq!(python::format_general(value, digits), expected, "{call}");
    }
}

/// Each pair's `==` and `left in [right]`, each recorded from Python 3.9.25 (`python3 -I`) for the values
/// `json.loads` gives for the two texts. For two scalars `in [right]` is set membership; for an array or an
/// object, which a Python set refuses, it is the answer [`python::same`] gives. Two NaN operands
/// are unequal and one set member, inside arrays and objects a NaN equals a NaN at the same place, and a
/// NaN equals no other float in either order.
#[test]
fn equal_and_same_follow_python_for_decoded_values() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, bool, bool)] = &[
        ("1", "1.0", true, true), ("1", "true", true, true), ("1.0", "true", true, true),
        ("0", "false", true, true), ("0", "-0.0", true, true), ("2", "true", false, false),
        ("9007199254740993", "9007199254740992.0", false, false),
        ("9007199254740992", "9007199254740992.0", true, true),
        ("NaN", "NaN", false, true), ("[NaN]", "[NaN]", true, true), (r#"{"a": NaN}"#, r#"{"a": NaN}"#, true, true),
        ("[[NaN]]", "[[NaN]]", true, true), ("[1]", "[1.0]", true, true),
        (r#"{"a": 1, "b": 2}"#, r#"{"b": 2.0, "a": true}"#, true, true), (r#"{"a": 1}"#, r#"{"a": 1, "b": 2}"#, false, false),
        ("[1, 2]", "[2, 1]", false, false), (r#""1""#, "1", false, false), ("null", "null", true, true),
        ("null", "0", false, false), (r#""a""#, r#""a""#, true, true), ("[]", "{}", false, false),
        ("Infinity", "Infinity", true, true), ("Infinity", "1e400", true, true), ("1.5", "1.5", true, true),
        ("1", "1.5", false, false), ("[NaN]", "[1]", false, false), (r#""\ud800""#, r#""\ud800""#, true, true),
        ("false", "false", true, true), ("true", "false", false, false),
        ("[1]", "[1, 2]", false, false), ("[[1]]", "[[1, 2]]", false, false), ("[1, 2]", "[1, 3]", false, false),
        (r#"{"a": 1, "b": 2}"#, r#"{"a": 1, "b": 3}"#, false, false),
        (r#"{"a": 1, "b": 2}"#, r#"{"a": 1, "c": 2}"#, false, false), ("1.5", "2.5", false, false),
        (r#""a""#, r#""b""#, false, false), ("1", "[1]", false, false),
        ("1.5", "NaN", false, false), ("0.0", "NaN", false, false), ("Infinity", "NaN", false, false),
        ("[1.5]", "[NaN]", false, false), (r#"{"a": 0.5}"#, r#"{"a": NaN}"#, false, false),
    ];
    for &(left, right, equal, member) in rows {
        let (left_value, right_value) = (parse(left).expect("JSON"), parse(right).expect("JSON"));
        assert_eq!(
            python::equal(&left_value, &right_value),
            equal,
            "{left} == {right}"
        );
        assert_eq!(
            python::equal(&right_value, &left_value),
            equal,
            "{right} == {left}"
        );
        assert_eq!(
            python::same(&left_value, &right_value),
            member,
            "{left} in [{right}]"
        );
        assert_eq!(
            python::same(&right_value, &left_value),
            member,
            "{right} in [{left}]"
        );
    }
}

/// The zero of each run of ten decimal digits of Unicode 13.0: the 65 code points `c` for which
/// Python 3.9.25 gives `int(chr(c)) == 0`. A code point is a digit of that interpreter where it
/// stands in a run.
#[rustfmt::skip]
pub(crate) const ZEROS: [u32; 65] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
    0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
    0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
    0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x16a60, 0x16b50,
    0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e950, 0x1fbf0,
];

/// Each decimal digit of the crate's tables stands in the compiled classes [`python::DIGIT`] and
/// [`python::WORD`] exactly where [`ZEROS`] holds its run, and is a later digit exactly where it
/// holds none: 650 digits are in both classes and 110 in neither. A code point that is no digit of
/// the crate is outside [`python::DIGIT`] and is no later digit.
#[test]
fn the_digit_and_word_classes_hold_each_digit_of_the_recorded_runs_and_no_other() {
    use crate::classes::{compiled, is_digit};
    let digit = compiled(&format!("^{}$", *python::DIGIT));
    let word = compiled(&format!("^{}$", *python::WORD));
    let (mut held, mut later) = (0, 0);
    for code in 0..=0x10_ffff_u32 {
        let Some(c) = char::from_u32(code) else {
            continue;
        };
        let text = c.to_string();
        let recorded = ZEROS.iter().any(|&zero| (zero..zero + 10).contains(&code));
        assert_eq!(digit.is_match(&text), recorded, "U+{code:X} as a digit");
        if is_digit(c) {
            assert_eq!(
                word.is_match(&text),
                recorded,
                "U+{code:X} as a word character"
            );
            assert_eq!(python::is_later_digit(code), !recorded, "U+{code:X}");
            if recorded {
                held += 1;
            } else {
                later += 1;
            }
        } else {
            assert!(!recorded, "U+{code:X} is a digit of the crate");
            assert!(!python::is_later_digit(code), "U+{code:X}");
        }
    }
    assert_eq!((held, later), (650, 110));
}

/// `census` returns the count of the code points `member` holds for, the count of their ranges of
/// adjacent code points, and the SHA-256 of the ranges, one line `low-high` of lowercase hexadecimal
/// each. `census` calls `member` once per Unicode scalar value in ascending order.
fn census(mut member: impl FnMut(char) -> bool) -> (usize, usize, String) {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut members = 0;
    for code in 0..=0x10_ffff_u32 {
        if !char::from_u32(code).is_some_and(&mut member) {
            continue;
        }
        members += 1;
        match ranges.last_mut() {
            Some((_, high)) if *high + 1 == code => *high = code,
            _ => ranges.push((code, code)),
        }
    }
    let lines: String = ranges
        .iter()
        .map(|(low, high)| format!("{low:x}-{high:x}\n"))
        .collect();
    (members, ranges.len(), python::hexdigest(lines.as_bytes()))
}

/// The members of [`python::WORD`] are the members of `\w` in a `str` pattern of Python 3.9.25, whose
/// tables are Unicode 13.0's: 133,023 code points in 707 ranges, and the SHA-256 of the ranges, one
/// line `low-high` of lowercase hexadecimal each, is the digest that interpreter gives for its own.
/// [`python::is_word`] holds for the same code points.
#[test]
fn the_word_class_holds_the_word_characters_of_python_3_9() {
    let word = crate::classes::compiled(&format!("^{}$", *python::WORD));
    let (members, ranges, digest) = census(|c| {
        let member = word.is_match(&c.to_string());
        assert_eq!(python::is_word(c), member, "U+{:X}", u32::from(c));
        member
    });
    assert_eq!((members, ranges), (133_023, 707));
    assert_eq!(
        digest,
        "98b007349f8e8383a4835b0f0baa09b85c9800eba1d6aed83a0ba6662119304f"
    );
}

/// [`python::starts_identifier`] returns `true` exactly when Python 3.9.25 evaluates
/// `chr(c).isidentifier()` to `True`: 131,460 code points in 630 ranges, and the SHA-256 of the
/// ranges (one lowercase hexadecimal `low-high` pair per line) matches Python 3.9.25's digest of
/// the same ranges. `_` and U+00E9 are members. U+00B7, U+0301, U+0663 and U+203F, which continue
/// an identifier, and U+0870, assigned after Unicode 13.0, are outside the class.
#[test]
fn the_identifier_start_class_holds_the_first_characters_of_python_3_9() {
    let (members, ranges, digest) = census(python::starts_identifier);
    assert_eq!((members, ranges), (131_460, 630));
    assert_eq!(
        digest,
        "fedee5563b8f32c3cd2ebd6c8b7703932b876ea3bd535e2e06a3978b9d73f5b8"
    );
    for member in ['a', 'Z', '_', '\u{e9}'] {
        assert!(
            python::starts_identifier(member),
            "U+{:X}",
            u32::from(member)
        );
    }
    for outside in [
        '7', '-', '\u{b7}', '\u{301}', '\u{663}', '\u{203f}', '\u{870}',
    ] {
        assert!(
            !python::starts_identifier(outside),
            "U+{:X}",
            u32::from(outside)
        );
    }
}

/// [`python::continues_identifier`] returns `true` exactly when Python 3.9.25 evaluates
/// `('a' + chr(c)).isidentifier()` to `True`: 134,415 code points in 737 ranges, and the SHA-256
/// of the ranges (one lowercase hexadecimal `low-high` pair per line) matches Python 3.9.25's
/// digest of the same ranges. U+00B7, U+0301 and U+203F are members. U+200C, U+200D, U+30FB and
/// U+FF65, assigned by Unicode 13.0, and U+0870, assigned after it, are outside the class.
#[test]
fn the_identifier_class_holds_the_continuing_characters_of_python_3_9() {
    let (members, ranges, digest) = census(python::continues_identifier);
    assert_eq!((members, ranges), (134_415, 737));
    assert_eq!(
        digest,
        "2fc0a8a380004c5bf76d50e3069304638a347ba2d0b68df6fffdb0685cb6e609"
    );
    for member in ['a', '7', '_', '\u{b7}', '\u{301}', '\u{203f}', '\u{663}'] {
        assert!(
            python::continues_identifier(member),
            "U+{:X}",
            u32::from(member)
        );
    }
    for outside in [
        '-',
        '\u{200c}',
        '\u{200d}',
        '\u{30fb}',
        '\u{ff65}',
        '\u{870}',
        '\u{11f50}',
    ] {
        assert!(
            !python::continues_identifier(outside),
            "U+{:X}",
            u32::from(outside)
        );
    }
}

/// The class of an age holds the code points assigned in that version of Unicode or in one before it,
/// so [`python::WORD`] holds a letter of Unicode 1.1, of 12.0 and of 13.0 and a digit and a number
/// of 13.0 or before, and holds no letter of 14.0, of 15.0 or of 16.0, no number of 15.0 and no
/// digit of 15.0. Python 3.9.25 gives the same answer for each row. Every row but `-` is a word
/// character of the crate's own class.
#[test]
fn the_word_class_holds_a_code_point_assigned_in_unicode_13_or_before() {
    let word = crate::classes::compiled(&format!("^{}$", *python::WORD));
    for (c, assigned, member) in [
        ('a', "1.1", true),
        ('_', "1.1", true),
        ('7', "1.1", true),
        ('\u{663}', "1.1", true),
        ('\u{2160}', "1.1", true),
        ('\u{1e2c0}', "12.0", true),
        ('\u{8be}', "13.0", true),
        ('\u{1fbf0}', "13.0", true),
        ('\u{a7c0}', "14.0", false),
        ('\u{a7c1}', "14.0", false),
        ('\u{1e290}', "14.0", false),
        ('\u{1e4d0}', "15.0", false),
        ('\u{1d2c0}', "15.0", false),
        ('\u{11f50}', "15.0", false),
        ('\u{1e5d0}', "16.0", false),
        ('-', "1.1", false),
    ] {
        let code = u32::from(c);
        assert_eq!(
            word.is_match(&c.to_string()),
            member,
            "U+{code:X} of {assigned}"
        );
        assert_eq!(python::is_word(c), member, "U+{code:X} of {assigned}");
        assert!(crate::classes::is_word(c) || c == '-', "U+{code:X}");
    }
}

/// Two values of `MAX_DEPTH` levels compare on a thread of `SMALL_STACK` bytes, in arrays, in objects
/// and in the two in turn: two of the same text are equal and the same, and two that differ at the
/// innermost level are neither, in either order. Arrays that differ at the innermost level order by
/// that level.
#[test]
fn values_at_the_reader_s_limit_compare_on_a_small_stack() {
    for shape in SHAPES {
        let value = |inner: &str| parse(&nested(shape, MAX_DEPTH, inner)).expect("it parses");
        let (left, right, other) = (value("1"), value("1"), value("2"));
        let found = on_small_stack(|| {
            [
                python::equal(&left, &right),
                python::same(&left, &right),
                python::equal(&left, &other),
                python::same(&left, &other),
                python::equal(&other, &left),
                python::same(&other, &left),
            ]
        });
        assert_eq!(found, [true, true, false, false, false, false], "{shape:?}");
        let (nan, again) = (value("NaN"), value("NaN"));
        let found = on_small_stack(|| [python::equal(&nan, &again), python::same(&nan, &again)]);
        assert_eq!(found, [true, true], "a NaN innermost in {shape:?}");
        let ordered = on_small_stack(|| {
            [
                python::less(&left, &other),
                python::less(&other, &left),
                python::less(&left, &right),
            ]
        });
        let orders = match shape {
            Shape::Arrays => [Some(true), Some(false), Some(false)],
            Shape::Objects | Shape::Alternating => [None; 3],
        };
        assert_eq!(ordered, orders, "{shape:?}");
    }
}

/// Each row holds two texts, then `equal` and `same` of their values, which hold in either order.
/// The rows nest a difference behind members that are the same: after a nested array or object that
/// closes, in a later key of an object whose keys stand in another order, and in a length that
/// differs at the second level.
#[test]
fn equal_and_same_compare_nested_members_in_order() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, bool, bool)] = &[
        (r#"[NaN]"#, r#"[NaN]"#, true, true),
        (r#"NaN"#, r#"NaN"#, false, true),
        (r#"[[1, NaN], 2]"#, r#"[[1, NaN], 2]"#, true, true),
        (r#"[[1, NaN], 2]"#, r#"[[1, NaN], 3]"#, false, false),
        (r#"{"a": [NaN], "b": NaN}"#, r#"{"b": NaN, "a": [NaN]}"#, true, true),
        (r#"[NaN, 1]"#, r#"[1, NaN]"#, false, false),
        (r#"[[NaN]]"#, r#"[[0.0]]"#, false, false),
        (r#"[1, {"a": 2}]"#, r#"[1.0, {"a": 2.0}]"#, true, true),
        (r#"[[true], {"a": [0]}]"#, r#"[[1.0], {"a": [false]}]"#, true, true),
        (r#"[9007199254740993]"#, r#"[9007199254740992.0]"#, false, false),
        (r#"{"a": [1, 2], "b": {"c": null}}"#, r#"{"b": {"c": null}, "a": [1, 2]}"#, true, true),
        (r#"{"a": {"x": 1, "y": 2}, "b": 3}"#, r#"{"b": 3, "a": {"y": 2, "x": 1}}"#, true, true),
        (r#"{"a": {"x": 1, "y": 2}, "b": 3}"#, r#"{"b": 4, "a": {"y": 2, "x": 1}}"#, false, false),
        (r#"{"a": {"x": 1}, "b": 3}"#, r#"{"a": {"x": 1}, "c": 3}"#, false, false),
        (r#"[{"a": 1}]"#, r#"[["a", 1]]"#, false, false),
        (r#"{}"#, r#"[]"#, false, false),
        (r#"[[], {}]"#, r#"[{}, []]"#, false, false),
        (r#"{"a": {}}"#, r#"{"a": []}"#, false, false),
        (r#"[1, [2, 3]]"#, r#"[1, [2, 3], 4]"#, false, false),
        (r#"[[1, 2]]"#, r#"[[1, 2, 3]]"#, false, false),
        (r#"[[1, 2], 3]"#, r#"[[1, 2]]"#, false, false),
        (r#"[[[]]]"#, r#"[[[], []]]"#, false, false),
        (r#"[[1, 2], 3]"#, r#"[[1, 2], 4]"#, false, false),
        (r#"[[1, 2], [3]]"#, r#"[[1, 2], [4]]"#, false, false),
        (r#"[{"a": [1]}, 2]"#, r#"[{"a": [1]}, 3]"#, false, false),
        (r#"[{"a": [1]}, {"b": [2, [3]]}]"#, r#"[{"a": [1]}, {"b": [2, [3]]}]"#, true, true),
        (r#"[{"a": [1]}, {"b": [2, [3]]}]"#, r#"[{"a": [1]}, {"b": [2, [4]]}]"#, false, false),
        (r#"{"a": [[1], [2]], "b": "x"}"#, r#"{"a": [[1], [2]], "b": "y"}"#, false, false),
        (r#"[[["x"]], null]"#, r#"[[["x"]], null]"#, true, true),
        (r#"[[[null]]]"#, r#"[[[false]]]"#, false, false),
        (r#"[[[]], [{}]]"#, r#"[[[]], [{}]]"#, true, true),
        (r#"{"a": {"b": {"c": [1, {"d": NaN}]}}}"#, r#"{"a": {"b": {"c": [true, {"d": NaN}]}}}"#, true, true),
        (r#"{"a": 1, "b": [2]}"#, r#"{"a": 1, "b": [2], "c": 3}"#, false, false),
    ];
    for &(left, right, equal, same) in rows {
        let (left_value, right_value) = (parse(left).expect("JSON"), parse(right).expect("JSON"));
        let found = [
            python::equal(&left_value, &right_value),
            python::equal(&right_value, &left_value),
            python::same(&left_value, &right_value),
            python::same(&right_value, &left_value),
        ];
        assert_eq!(found, [equal, equal, same, same], "{left} and {right}");
    }
}

/// Each row is `json.loads(left) < json.loads(right)` for arrays nested in arrays: the order is that
/// of the first pair of members that differ, at whatever level it stands, `None` where that pair has
/// no order.
#[test]
fn less_orders_nested_arrays_by_their_first_members_that_differ() {
    #[rustfmt::skip]
    let rows: &[(&str, &str, Option<bool>)] = &[
        (r#"[[1], 2]"#, r#"[[1], 3]"#, Some(true)),
        (r#"[[1], 3]"#, r#"[[1], 2]"#, Some(false)),
        (r#"[[[1, 2]]]"#, r#"[[[1, 3]]]"#, Some(true)),
        (r#"[[[1, 3]]]"#, r#"[[[1, 2]]]"#, Some(false)),
        (r#"[[1, [2]]]"#, r#"[[1, [2, 0]]]"#, Some(true)),
        (r#"[[1, [2, 0]]]"#, r#"[[1, [2]]]"#, Some(false)),
        (r#"[[[]]]"#, r#"[[[]]]"#, Some(false)),
        (r#"[[[NaN]]]"#, r#"[[[NaN]]]"#, Some(false)),
        (r#"[[[1, "a"]]]"#, r#"[[[1, 2]]]"#, None),
        (r#"[[[1]]]"#, r#"[[1]]"#, None),
        (r#"[[{"a": 1}, [1]]]"#, r#"[[{"a": 1.0}, [2]]]"#, Some(true)),
        (r#"[[{"a": 1}]]"#, r#"[[{"a": 2}]]"#, None),
        (r#"[[1.0, [true]], 0]"#, r#"[[1, [1]], false]"#, Some(false)),
        (r#"[[], [1]]"#, r#"[[], [1], 0]"#, Some(true)),
        (r#"[["a", ["b"]]]"#, r#"[["a", ["c"]]]"#, Some(true)),
        (r#"[[null]]"#, r#"[[null]]"#, Some(false)),
        (r#"[[null, 1]]"#, r#"[[null, 2]]"#, Some(true)),
        (r#"[[NaN, 1]]"#, r#"[[1, NaN]]"#, Some(false)),
        ("[1, 5]", "[2, 0]", Some(true)),
        ("[2, 0]", "[1, 5]", Some(false)),
        ("[[1, 5], 9]", "[[2, 0], 0]", Some(true)),
        ("[[2, 0], 0]", "[[1, 5], 9]", Some(false)),
    ];
    for &(left, right, less) in rows {
        let (left_value, right_value) = (parse(left).expect("JSON"), parse(right).expect("JSON"));
        assert_eq!(
            python::less(&left_value, &right_value),
            less,
            "{left} < {right}"
        );
    }
}

/// `sorted` reverses the strictly descending run `3, 2, 1` and places `5` and `4` behind it, and places
/// the `3` of the second list by its binary search past the `NaN`, as CPython sorts that list. The
/// third list is one run at the start and stays as it is, where an insertion of each item from the
/// second on would move the `1`. A pair `less` cannot order comes back as the two items themselves,
/// named by their places: one the run at the start compares, behind a descending run and an ascending
/// one, and one the binary search compares. A list of references comes back as the same references in
/// order, and its pair as two of them.
#[test]
fn sorted_takes_cpython_s_steps_and_returns_the_pair_without_an_order_by_its_places() {
    let list = |text: &str| match parse(text).expect("JSON") {
        Value::Array(items) => items,
        other => panic!("{other:?} is a list"),
    };
    let shown = |items: Vec<Value>| repr(&Value::Array(items)).to_string();
    assert_eq!(
        python::sorted(list("[3, 2, 1, 5, 4]")).map(shown),
        Ok("[1, 2, 3, 4, 5]".to_owned())
    );
    assert_eq!(
        python::sorted(list("[1, 5, NaN, 9, 10, 11, 12, 3]")).map(shown),
        Ok("[1, 3, 5, nan, 9, 10, 11, 12]".to_owned())
    );
    assert_eq!(
        python::sorted(list("[NaN, 2, NaN, 1]")).map(shown),
        Ok("[nan, 2, nan, 1]".to_owned())
    );
    let pair = |number: u64| {
        (
            Value::String(Text::from("a")),
            Value::Integer(Integer::from(number)),
        )
    };
    for (unordered, earlier) in [
        (r#"[1, "a"]"#, 1),
        (r#"[3, 2, "a"]"#, 2),
        (r#"[1, 3, 2, "a"]"#, 2),
    ] {
        let (later, earlier) = pair(earlier);
        assert_eq!(
            python::sorted(list(unordered)),
            Err(python::Unordered { later, earlier }),
            "{unordered}"
        );
    }
    let items = list(r#"[1, 3, 2, "a"]"#);
    let unordered = python::sorted(items.iter().collect()).expect_err("a number and a text");
    assert!(std::ptr::eq(unordered.later, &items[3]) && std::ptr::eq(unordered.earlier, &items[2]));
    let items = list("[2, 1, 1.0]");
    let borrowed: Vec<&Value> = items.iter().collect();
    let sorted = python::sorted(borrowed).expect("numbers order");
    let same = |at: usize, item: &Value| std::ptr::eq(sorted[at], item);
    assert!(same(0, &items[1]) && same(1, &items[2]) && same(2, &items[0]));
}

#[test]
fn the_longest_text_of_each_notation_fits_the_float_text() {
    #[rustfmt::skip]
    let rows: &[(&str, u64, &str, usize)] = &[
        ("seventeen digits and an exponent of +308", 0xffefffffffffffff, "-1.7976931348623157e+308", 24),
        ("seventeen digits and an exponent of -308", 0x8010000000000000, "-2.2250738585072014e-308", 24),
        ("seventeen digits and an exponent of +16", 0xc345ee2a2eb5a5c4, "-1.2345678901234568e+16", 23),
        ("seventeen digits and an exponent of -05", 0xbee9e409302678ba, "-1.2345678901234568e-05", 23),
        ("seventeen digits behind three zeros", 0xbf33a92a30553262, "-0.00030000000000000003", 23),
        ("seventeen digits around the point", 0xbff3c0ca428c59fb, "-1.2345678901234567", 19),
        ("seventeen digits, two behind the point", 0xc2dc12218377de6b, "-123456789012345.67", 19),
        ("sixteen whole digits", 0xc340000000000000, "-9007199254740992.0", 19),
        ("the negative infinity", 0xfff0000000000000, "-inf", 4),
    ];
    for &(form, bits, text, length) in rows {
        let written = float_text(f64::from_bits(bits)).map(|written| written.as_str().to_owned());
        assert_eq!(written.as_deref(), Ok(text), "{form}");
        assert_eq!(text.len(), length, "{form}");
    }
    let longest = rows.iter().map(|row| row.3).max();
    assert_eq!(longest, Some(FLOAT_TEXT_BYTES));
    for exponent in -324..=308 {
        for mantissa in ["-1.2345678901234567", "-9.9999999999999989", "-1"] {
            let spelled = format!("{mantissa}e{exponent}");
            let value: f64 = spelled.parse().expect("a float");
            let written = float_text(value).map(|written| written.as_str().len());
            assert!(
                written.is_ok_and(|length| length <= FLOAT_TEXT_BYTES),
                "{spelled}: {written:?}"
            );
        }
    }
}

#[test]
fn a_piece_past_the_float_text_is_an_error_and_leaves_the_text() {
    let mut text = FloatText::EMPTY;
    let full = "-1.7976931348623157e+308";
    assert_eq!(full.len(), FLOAT_TEXT_BYTES);
    assert_eq!(text.write_str(&full[..20]), Ok(()));
    assert_eq!(text.write_str(&full[20..]), Ok(()));
    assert_eq!(text.as_str(), full);
    assert_eq!(text.write_str(""), Ok(()));
    assert_eq!(text.write_str("0"), Err(std::fmt::Error));
    assert_eq!(text.as_str(), full);
    let mut short = FloatText::EMPTY;
    assert_eq!(short.write_str("1.5"), Ok(()));
    assert_eq!(short.write_str(full), Err(std::fmt::Error));
    assert_eq!(short.as_str(), "1.5");
}
