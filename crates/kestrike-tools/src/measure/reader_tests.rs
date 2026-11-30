use super::{DEPTH, FaultKind, Value, parse};

fn fault(input: &[u8]) -> (usize, FaultKind) {
    let fault = parse(input).expect_err("the input is refused");
    (fault.at(), fault.kind().clone())
}

#[test]
fn every_value_kind_reads_with_members_in_input_order() {
    let value = parse(br#" {"b":[1,-2,0.25,1e3,true,false,null],"a":"x\u00e9\ud83d\ude00\n"} "#)
        .expect("the input reads");
    let expected = Value::Object(vec![
        (
            "b".to_owned(),
            Value::Array(vec![
                Value::Integer(1),
                Value::Decimal("-2".to_owned()),
                Value::Decimal("0.25".to_owned()),
                Value::Decimal("1e3".to_owned()),
                Value::Bool(true),
                Value::Bool(false),
                Value::Null,
            ]),
        ),
        ("a".to_owned(), Value::Text("x\u{e9}\u{1f600}\n".to_owned())),
    ]);
    assert_eq!(value, expected);
}

#[test]
fn the_largest_integer_reads_and_one_more_is_refused_at_its_start() {
    assert_eq!(
        parse(b"[18446744073709551615]"),
        Ok(Value::Array(vec![Value::Integer(u64::MAX)]))
    );
    assert_eq!(fault(b"[18446744073709551616]"), (1, FaultKind::Range));
}

#[test]
fn nesting_to_the_depth_reads_and_one_level_more_is_refused() {
    assert_eq!(DEPTH, 8);
    let deep = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    assert!(parse(deep(DEPTH).as_bytes()).is_ok());
    assert_eq!(fault(deep(DEPTH + 1).as_bytes()), (DEPTH, FaultKind::Depth));
    let objects = format!("{}1{}", "{\"k\":".repeat(DEPTH + 1), "}".repeat(DEPTH + 1));
    assert_eq!(fault(objects.as_bytes()).1, FaultKind::Depth);
}

#[test]
fn a_repeated_key_is_refused_at_the_repeat_even_when_nested() {
    assert_eq!(
        fault(br#"{"a":1,"b":{"c":1,"c":2}}"#),
        (18, FaultKind::RepeatedKey("c".to_owned()))
    );
    assert_eq!(
        fault(br#"{"a":1,"a":1}"#),
        (7, FaultKind::RepeatedKey("a".to_owned()))
    );
}

#[test]
fn bytes_behind_the_value_are_refused_and_white_space_is_not() {
    assert!(parse(b"\t{}\r\n ").is_ok());
    assert_eq!(fault(b"{} x"), (3, FaultKind::Trailing));
    assert_eq!(fault(b"1 2"), (2, FaultKind::Trailing));
    assert_eq!(fault(b"{}{}"), (2, FaultKind::Trailing));
}

#[test]
fn invalid_utf8_is_refused_at_its_first_byte_even_inside_a_string() {
    assert_eq!(fault(b"[\"ab\xff\"]"), (4, FaultKind::NotUtf8));
    assert_eq!(fault(b"[1]\xc3"), (3, FaultKind::NotUtf8));
}

#[test]
fn malformed_numbers_are_refused() {
    for input in [&b"01"[..], b"-", b"1.", b".5", b"1e", b"1e+", b"-01", b"+1"] {
        let kind = fault(input).1;
        assert!(
            matches!(kind, FaultKind::Number | FaultKind::Unexpected(_)),
            "{:?}: {kind:?}",
            String::from_utf8_lossy(input)
        );
    }
    assert_eq!(fault(b"01"), (0, FaultKind::Number));
    assert_eq!(fault(b"[-01]"), (1, FaultKind::Number));
    for token in ["-0", "1e5", "0E+0", "2.50"] {
        assert_eq!(
            parse(token.as_bytes()),
            Ok(Value::Decimal(token.to_owned())),
            "{token}"
        );
    }
}

#[test]
fn malformed_strings_and_escapes_are_refused() {
    assert_eq!(fault(b"\"a\nb\""), (2, FaultKind::Control));
    assert_eq!(fault(br#""\x""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\u12g4""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\ud83d""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\ud83dx""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\ud83dxxde00""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\ud83d\u0041""#), (1, FaultKind::Escape));
    assert_eq!(fault(br#""\ude00""#), (1, FaultKind::Escape));
    assert_eq!(fault(b"\"abc"), (4, FaultKind::End));
}

#[test]
fn truncated_and_misplaced_input_is_refused() {
    assert_eq!(fault(b""), (0, FaultKind::End));
    assert_eq!(fault(b"   "), (3, FaultKind::End));
    assert_eq!(fault(b"[1,"), (3, FaultKind::End));
    assert_eq!(fault(b"[1,]"), (3, FaultKind::Unexpected(b']')));
    assert_eq!(fault(b"{\"a\" 1}"), (5, FaultKind::Unexpected(b'1')));
    assert_eq!(fault(b"{1:2}"), (1, FaultKind::Unexpected(b'1')));
    assert_eq!(fault(b"{\"a\":1,}"), (7, FaultKind::Unexpected(b'}')));
    assert_eq!(fault(b"[1 2]"), (3, FaultKind::Unexpected(b'2')));
    assert_eq!(fault(b"tru"), (3, FaultKind::End));
    assert_eq!(fault(b"nul1"), (3, FaultKind::Unexpected(b'1')));
}

#[test]
fn a_refusal_names_its_byte() {
    let text = parse(b"[1] x").expect_err("refused").to_string();
    assert_eq!(text, "byte 4: bytes behind the value");
    for (input, text) in [
        (&b""[..], "byte 0: the input ends before a whole value"),
        (b"[1,", "byte 3: the input ends before a whole value"),
    ] {
        assert_eq!(parse(input).expect_err("refused").to_string(), text);
    }
}

#[test]
fn a_key_and_its_escaped_spelling_are_one_key() {
    assert_eq!(
        fault(br#"{"a":1,"\u0061":2}"#),
        (7, FaultKind::RepeatedKey("a".to_owned()))
    );
}

#[test]
fn each_simple_escape_decodes_to_its_own_character() {
    let read = parse(br#""\" \\ \/ \b \f \n \r \t""#).expect("the escapes read");
    assert_eq!(read, Value::Text("\" \\ / \u{8} \u{c} \n \r \t".to_owned()));
}

#[test]
fn a_control_character_below_space_is_refused_and_space_reads() {
    assert_eq!(fault(b"\"a\x1fb\""), (2, FaultKind::Control));
    assert_eq!(parse(b"\"a\x20b\""), Ok(Value::Text("a b".to_owned())));
}

#[test]
fn objects_nested_to_the_depth_read() {
    let objects = format!("{}1{}", "{\"k\":".repeat(DEPTH), "}".repeat(DEPTH));
    assert!(parse(objects.as_bytes()).is_ok());
}

#[test]
fn white_space_is_space_tab_line_feed_and_carriage_return_alone() {
    for byte in [0x0b, 0x0c] {
        assert_eq!(fault(&[byte, b'1']), (0, FaultKind::Unexpected(byte)));
        assert_eq!(fault(&[b'1', byte]), (1, FaultKind::Trailing));
        assert_eq!(
            fault(&[b'[', b'1', byte, b']']),
            (2, FaultKind::Unexpected(byte))
        );
    }
    assert_eq!(fault(b"\xef\xbb\xbf{}"), (0, FaultKind::Unexpected(0xef)));
    assert_eq!(fault(b"\xc2\xa0{}"), (0, FaultKind::Unexpected(0xc2)));
}

#[test]
fn a_unicode_escape_reads_hexadecimal_digits_of_either_case() {
    let read = parse(br#""\u00E9\uD83D\uDE00\u00e9""#).expect("the escapes read");
    assert_eq!(read, Value::Text("\u{e9}\u{1f600}\u{e9}".to_owned()));
}
