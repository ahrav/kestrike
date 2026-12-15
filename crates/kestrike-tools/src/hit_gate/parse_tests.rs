//! Each script value is the parse's at the base under Python 3.9.25 (`python3 -I`) for the same bytes and
//! `what` of `x`: the value as `json.dumps` writes it, or the refusal's sentence. Where the script's
//! sentence holds the interpreter's text after `is not JSON: `, a row holds the parse's sentence too.
//! Where the script reads bytes as UTF-16, UTF-32 or UTF-8 with a surrogate, and where its parser stops
//! near 990 levels of nesting, the row holds the parse's refusal or value, a stated difference.

use super::{parse, parse_command};
use crate::hit_gate::{Kind, Refusal};
use crate::json;
use crate::text::Text;

/// The stack of a thread that parses input nested 1,000 levels deep, whatever the build's profile.
const DEEP_STACK: usize = 32 << 20;

/// The script's outcome for a row's bytes: the value written by `json.dumps`, or the refusal.
type Outcome<'a> = Result<&'a str, &'a str>;

/// The parse of `data` on a thread with [`DEEP_STACK`] bytes of stack, written as `json.dumps` writes a
/// value, or the refusal's sentence.
fn parsed(data: Vec<u8>) -> Result<String, String> {
    std::thread::Builder::new()
        .stack_size(DEEP_STACK)
        .spawn(move || {
            parse(&data, &Text::from("x"))
                .map(|value| json::line(&value))
                .map_err(|refusal| match refusal.kind() {
                    Kind::Refused => refusal.to_string(),
                    Kind::Fault => format!("a fault: {refusal}"),
                })
        })
        .expect("the thread starts")
        .join()
        .expect("the parse returns")
}

#[test]
fn each_input_gives_the_scripts_value_or_refusal() {
    let nested = |depth: usize| [b"[".repeat(depth), b"]".repeat(depth)].concat();
    let deep = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
    let digits = "1".repeat(4300);
    #[rustfmt::skip]
    let rows: Vec<(Vec<u8>, Outcome<'_>, Option<Outcome<'_>>)> = vec![
        (br#"{"a": 1, "a": 2, "b": [true, null]}"#.to_vec(), Ok(r#"{"a": 2, "b": [true, null]}"#), None),
        (b"\xef\xbb\xbf[1]".to_vec(), Ok("[1]"), None),
        (b"NaN".to_vec(), Ok("NaN"), None),
        (b"[-Infinity, 1e400, -0]".to_vec(), Ok("[-Infinity, Infinity, 0]"), None),
        (br#""\ud800""#.to_vec(), Ok(r#""\ud800""#), None),
        (b" \t\n\r7 ".to_vec(), Ok("7"), None),
        (b"1".repeat(4300), Ok(digits.as_str()), None),
        (b"\xef\xbb\xbf\xef\xbb\xbf[1]".to_vec(), Err("x is not JSON: Expecting value: line 1 column 1 (char 0)"),
            Some(Err("x is not JSON: expected a value at byte 3"))),
        (b"\xef\xbb\xbf\xff".to_vec(), Err("x is not JSON: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte"),
            Some(Err("x is not JSON: the bytes are not UTF-8 from byte 3"))),
        (b"\xff".to_vec(), Err("x is not JSON: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte"),
            Some(Err("x is not JSON: the bytes are not UTF-8 from byte 0"))),
        (b"[1,".to_vec(), Err("x is not JSON: Expecting value: line 1 column 4 (char 3)"),
            Some(Err("x is not JSON: expected a value at byte 3"))),
        (b"1 2".to_vec(), Err("x is not JSON: Extra data: line 1 column 3 (char 2)"),
            Some(Err("x is not JSON: text after the value at byte 2"))),
        (b"".to_vec(), Err("x is not JSON: Expecting value: line 1 column 1 (char 0)"),
            Some(Err("x is not JSON: expected a value at byte 0"))),
        (br#"{"a" 1}"#.to_vec(), Err("x is not JSON: Expecting ':' delimiter: line 1 column 6 (char 5)"),
            Some(Err("x is not JSON: expected ':' at byte 5"))),
        (b"[01]".to_vec(), Err("x is not JSON: Expecting ',' delimiter: line 1 column 3 (char 2)"),
            Some(Err("x is not JSON: expected ',' or ']' at byte 2"))),
        (b"\"\x01\"".to_vec(), Err("x is not JSON: Invalid control character at: line 1 column 2 (char 1)"),
            Some(Err("x is not JSON: a control character in a string at byte 1"))),
        (b"1".repeat(4301), Err("x is not JSON: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit"),
            Some(Err("x is not JSON: an integer of more digits than the reader takes at byte 0"))),
        (nested(1001), Err("x is not JSON: maximum recursion depth exceeded while decoding a JSON array from a unicode string"),
            Some(Err("x is not JSON: nesting deeper than the reader takes at byte 1000"))),
        (nested(1000), Err("x is not JSON: maximum recursion depth exceeded while decoding a JSON array from a unicode string"),
            Some(Ok(deep.as_str()))),
        (b"\x00\x00\x001".to_vec(), Ok("1"), Some(Err("x is not JSON: expected a value at byte 0"))),
        (b"\"\xed\xa0\x80\"".to_vec(), Ok(r#""\ud800""#), Some(Err("x is not JSON: the bytes are not UTF-8 from byte 1"))),
        (b"[\x001\x00]\x00".to_vec(), Ok("[1]"), Some(Err("x is not JSON: expected a value at byte 1"))),
        (b"\xff\xfe[\x001\x00]\x00".to_vec(), Ok("[1]"), Some(Err("x is not JSON: the bytes are not UTF-8 from byte 0"))),
        (b"\xfe\xff\x00[\x001\x00]".to_vec(), Ok("[1]"), Some(Err("x is not JSON: the bytes are not UTF-8 from byte 0"))),
        (b"1\x00\x00\x00".to_vec(), Ok("1"), Some(Err("x is not JSON: text after the value at byte 1"))),
    ];
    for (data, script, tool) in rows {
        let shown = String::from_utf8_lossy(&data[..data.len().min(16)]).into_owned();
        let expected = tool.unwrap_or(script);
        assert_eq!(
            parsed(data),
            expected.map(str::to_owned).map_err(str::to_owned),
            "parse({shown:?}, 'x')"
        );
    }
}

/// The refusal for bytes that are no UTF-8 fires on its own: the same bytes with the invalid byte
/// replaced by a digit parse.
#[test]
fn bytes_that_are_no_utf8_are_refused_as_no_json() {
    assert_eq!(
        parsed(b"[1, \xc3]".to_vec()),
        Err("x is not JSON: the bytes are not UTF-8 from byte 4".to_owned())
    );
    assert_eq!(parsed(b"[1, 2]".to_vec()), Ok("[1, 2]".to_owned()));
}

#[test]
fn the_syntax_error_precedes_a_bracket_the_reader_cannot_enter() {
    let what = Text::from("input");
    let open = "[".repeat(901);
    for (input, reason) in [
        (format!("\u{feff}!{open}"), "expected a value at byte 3"),
        (format!("{{}}{open}"), "text after the value at byte 2"),
        (
            format!("{}0[", "[".repeat(900)),
            "expected ',' or ']' at byte 901",
        ),
    ] {
        let refusal = parse_command(input.as_bytes(), &what).expect_err("syntax error");
        assert_eq!(refusal.to_string(), format!("input is not JSON: {reason}"));
    }
}

#[test]
fn the_command_bounds_the_prefix_of_an_unfinished_deep_value() {
    let refusal = parse_command(&vec![b'['; 100_000], &Text::from("input"))
        .expect_err("too many open containers");
    assert_eq!(
        refusal.to_string(),
        "input is not JSON: nesting deeper than 900 levels"
    );
}

#[test]
fn number_tokens_count_the_sign_fraction_and_exponent_toward_the_limit() {
    let what = Text::from("input");
    let digits = |count| "1".repeat(count);
    for (at_limit, over_limit) in [
        (digits(64), digits(65)),
        (format!("-{}", digits(63)), format!("-{}", digits(64))),
        (format!("0.{}", digits(62)), format!("0.{}", digits(63))),
        (format!("{}e+0", digits(61)), format!("{}e+0", digits(64))),
        (format!("0E-{}", digits(61)), format!("0E-{}", digits(62))),
    ] {
        assert_eq!(at_limit.len(), 64);
        let wrapped = format!("[{at_limit}]");
        assert!(
            parse_command(wrapped.as_bytes(), &what).is_ok(),
            "{at_limit}"
        );
        assert!(parse(over_limit.as_bytes(), &what).is_ok(), "{over_limit}");
        let refusal = parse_command(over_limit.as_bytes(), &what).expect_err("overlength number");
        assert_eq!(
            refusal,
            Refusal::refused(Text::from(
                "input is not JSON: a number token longer than 64 bytes"
            )),
            "{over_limit}"
        );
    }
}

#[test]
fn the_number_cap_checks_decoded_values_in_syntax_order() {
    let what = Text::from("input");
    let over = "1".repeat(65);
    let quoted = json::Value::String(Text::from(format!("\\\"{over}")));
    assert_eq!(
        parse_command(json::text(&quoted).as_bytes(), &what),
        Ok(quoted)
    );
    let repeated = format!(r#"{{"x":{over},"x":0}}"#);
    assert_eq!(
        parse_command(repeated.as_bytes(), &what),
        Err(Refusal::refused(Text::from(
            "input is not JSON: a number token longer than 64 bytes"
        ))),
        "the discarded number exceeds the limit"
    );
    for malformed in [
        format!("!{over}"),
        format!("{{}}{over}"),
        format!("0{over}"),
        format!("{}e+", "1".repeat(64)),
        format!("{}.", "1".repeat(64)),
    ] {
        let reference = parse(malformed.as_bytes(), &what).expect_err("syntax error");
        assert_eq!(
            parse_command(malformed.as_bytes(), &what),
            Err(reference),
            "{malformed}"
        );
    }
}

#[test]
fn the_command_counts_containers_in_the_input_before_duplicate_keys_are_replaced() {
    let what = Text::from("input");
    let literal = json::Value::String(Text::from("\\\"{[".repeat(950)));
    let quoted = json::text(&literal);
    assert_eq!(parse_command(quoted.as_bytes(), &what), Ok(literal));
    let hidden = format!(
        "{{\"value\": {}0{}, \"value\": 1}}",
        "[".repeat(900),
        "]".repeat(900)
    );
    assert_eq!(
        parsed(hidden.as_bytes().to_vec()),
        Ok("{\"value\": 1}".to_owned())
    );
    let refusal =
        parse_command(hidden.as_bytes(), &what).expect_err("the earlier value reaches depth 901");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.to_string(),
        "input is not JSON: nesting deeper than 900 levels"
    );
}
