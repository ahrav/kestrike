use super::super::parse;
use super::{COLON, COMMA, Fault, INLINE, NAME, fault, members};
use crate::json::tests::{SHAPES, Shape, nested, on_small_stack};
use crate::json::{MAX_DEPTH, Text};

/// `DIGITS` encodes a JSON array containing a 4301-digit integer, one digit above Python's 4300-digit
/// conversion limit.
const DIGITS: &[u8] = &{
    let mut text = [b'1'; 4303];
    text[0] = b'[';
    text[4302] = b']';
    text
};
const MINUS: &[u8] = &{
    let mut text = [b'1'; 4302];
    text[0] = b'-';
    text
};

/// Each row is a planted ledger and what `chaos/judges/core/validity.py` printed for it behind
/// `chaos/ledger.json is unreadable: ` under `python3 -I -B`, Python 3.9.25: the number of `[` ahead
/// of the text and of `]` behind it, the text, and the class and words.
const RECORDED: &[(usize, &[u8], &str)] = &[
    (
        0,
        b"",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b" ",
        "JSONDecodeError: Expecting value: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"{",
        "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"{\"a\"",
        "JSONDecodeError: Expecting ':' delimiter: line 1 column 5 (char 4)",
    ),
    (
        0,
        b"{\"a\":",
        "JSONDecodeError: Expecting value: line 1 column 6 (char 5)",
    ),
    (
        0,
        b"{\"a\":1",
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 7 (char 6)",
    ),
    (
        0,
        b"{\"a\":1,",
        "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 8 (char 7)",
    ),
    (
        0,
        b"{\"a\":1,}",
        "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 8 (char 7)",
    ),
    (
        0,
        b"[1,]",
        "JSONDecodeError: Expecting value: line 1 column 4 (char 3)",
    ),
    (
        0,
        b"[1 2]",
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 4 (char 3)",
    ),
    (
        0,
        b"{1}",
        "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"\"abc",
        "JSONDecodeError: Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"\"a\\q\"",
        "JSONDecodeError: Invalid \\escape: line 1 column 3 (char 2)",
    ),
    (
        0,
        b"\"\\u12\"",
        "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 3 (char 2)",
    ),
    (
        0,
        b"\"\\u12G4\"",
        "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 3 (char 2)",
    ),
    (
        0,
        b"\"\\ud800\\u12\"",
        "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        0,
        b"\"\\ud800\\u12G4 \"",
        "JSONDecodeError: Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        0,
        b"\"a\x01\"",
        "JSONDecodeError: Invalid control character at: line 1 column 3 (char 2)",
    ),
    (
        0,
        b"nul",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"tru",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"-",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"-x",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"01",
        "JSONDecodeError: Extra data: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"1.",
        "JSONDecodeError: Extra data: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"1e",
        "JSONDecodeError: Extra data: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"[1.e5]",
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 3 (char 2)",
    ),
    (
        0,
        b"NaN1",
        "JSONDecodeError: Extra data: line 1 column 4 (char 3)",
    ),
    (
        0,
        b"[1]]",
        "JSONDecodeError: Extra data: line 1 column 4 (char 3)",
    ),
    (
        0,
        b"\xef\xbb\xbf{}",
        "JSONDecodeError: Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
    ),
    (
        0,
        b"{\"a\":1,\"a\":2}",
        "ValueError: the member 'a' stands twice in one object",
    ),
    (
        0,
        b"{\"\xc3\xa9\":1,\"\xc3\xa9\":2}",
        "ValueError: the member '\\xe9' stands twice in one object",
    ),
    (
        0,
        b"{\"\\u00e9\":1,\"\xc3\xa9\":2}",
        "ValueError: the member '\\xe9' stands twice in one object",
    ),
    (
        0,
        b"{\"\xf3\xa0\x82\x80\":1,\"\xf3\xa0\x82\x80\":2}",
        "ValueError: the member '\\U000e0080' stands twice in one object",
    ),
    (
        0,
        DIGITS,
        "ValueError: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit",
    ),
    (
        0,
        MINUS,
        "ValueError: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit",
    ),
    (
        0,
        b"{\"a\":1}\x0a\x0a x",
        "JSONDecodeError: Extra data: line 3 column 2 (char 10)",
    ),
    (
        0,
        b"\xc3\xa9\"",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"[\"\xc3\xa9\", ?]",
        "JSONDecodeError: Expecting value: line 1 column 7 (char 6)",
    ),
    (
        0,
        b"{\"a\":\x0a[1,\x0a 2,\x0a ?]}",
        "JSONDecodeError: Expecting value: line 4 column 2 (char 15)",
    ),
    (
        0,
        b"Infinit",
        "JSONDecodeError: Expecting value: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"[-Infinity, Infinity, NaN, x]",
        "JSONDecodeError: Expecting value: line 1 column 28 (char 27)",
    ),
    (
        0,
        b"\"\\ud83d\\ude00\" x",
        "JSONDecodeError: Extra data: line 1 column 16 (char 15)",
    ),
    (
        0,
        b"\"\\",
        "JSONDecodeError: Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    (
        0,
        b"[\"a\\",
        "JSONDecodeError: Unterminated string starting at: line 1 column 2 (char 1)",
    ),
    (
        0,
        b"{\"a\" 1}",
        "JSONDecodeError: Expecting ':' delimiter: line 1 column 6 (char 5)",
    ),
    (
        0,
        b"[1,\x0d\x0a\x092 3]",
        "JSONDecodeError: Expecting ',' delimiter: line 2 column 4 (char 8)",
    ),
    (
        0,
        b"\xff",
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte",
    ),
    (
        0,
        b"{\"a\":\"\xe4\xb8\"}",
        "UnicodeDecodeError: 'utf-8' codec can't decode bytes in position 6-7: invalid continuation byte",
    ),
    (
        0,
        b"\xe4\xb8",
        "UnicodeDecodeError: 'utf-8' codec can't decode bytes in position 0-1: unexpected end of data",
    ),
    (
        0,
        b"\xe0\x80",
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xe0 in position 0: invalid continuation byte",
    ),
    (
        0,
        b"\xf4\x90\x80\x80",
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xf4 in position 0: invalid continuation byte",
    ),
    (
        0,
        b"ab\xf0\x9f\x98",
        "UnicodeDecodeError: 'utf-8' codec can't decode bytes in position 2-4: unexpected end of data",
    ),
    (
        0,
        b"\xed\xa0\x80",
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xed in position 0: invalid continuation byte",
    ),
    (
        0,
        b"a\xf0\x9f\x98a",
        "UnicodeDecodeError: 'utf-8' codec can't decode bytes in position 1-3: invalid continuation byte",
    ),
    (991, b"[]", "TypeError: the ledger is no JSON object"),
    (
        992,
        b"[]",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (990, b"{}", "TypeError: the ledger is no JSON object"),
    (
        991,
        b"{}",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        989,
        b"[1 2]",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        988,
        b"[1 2]",
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 992 (char 991)",
    ),
    (
        991,
        b"[?]",
        "JSONDecodeError: Expecting value: line 1 column 993 (char 992)",
    ),
    (
        990,
        b"{\"a\":1,\"a\":2}",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        989,
        b"{\"a\":1,\"a\":2}",
        "ValueError: the member 'a' stands twice in one object",
    ),
    (
        991,
        DIGITS,
        "ValueError: Exceeds the limit (4300) for integer string conversion: value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit",
    ),
    (
        989,
        b"[\"a",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        988,
        b"[\"a",
        "JSONDecodeError: Unterminated string starting at: line 1 column 990 (char 989)",
    ),
    (
        989,
        b"{1}",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        988,
        b"{1}",
        "JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 990 (char 989)",
    ),
    (
        992,
        b"[1 2]",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        991,
        b"[1]]",
        "JSONDecodeError: Extra data: line 1 column 1986 (char 1985)",
    ),
    (
        992,
        b"NaN",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (991, b"NaN", "TypeError: the ledger is no JSON object"),
    (
        992,
        b"Infinity",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (
        992,
        b"-Infinity",
        "ValueError: the document nests deeper than the parser reads",
    ),
    (991, b"-Infinity", "TypeError: the ledger is no JSON object"),
    (992, b"null", "TypeError: the ledger is no JSON object"),
    (992, b"1", "TypeError: the ledger is no JSON object"),
];

#[test]
fn a_planted_ledger_reads_or_fails_with_the_class_and_words_the_script_printed() {
    for (open, inner, printed) in RECORDED {
        let text = [&b"[".repeat(*open), *inner, &b"]".repeat(*open)].concat();
        let said = match parse(&text) {
            Ok(_) => "TypeError: the ledger is no JSON object".to_owned(),
            Err(error) => {
                let words = crate::json::Text::from(format!("{}: {error}", error.class()));
                super::super::judge::ascii(&words)
            }
        };
        let shown = String::from_utf8_lossy(&text[..text.len().min(60)]).into_owned();
        assert_eq!(said, *printed, "{open} levels around {shown}");
    }
}

#[test]
fn a_text_nested_to_the_budget_is_scanned_on_a_small_stack() {
    let twice = r#"{"a":1,"a":2}"#;
    for shape in SHAPES {
        let deepest = match shape {
            Shape::Objects => MAX_DEPTH - 1,
            Shape::Arrays | Shape::Alternating => MAX_DEPTH,
        };
        let (read, deeper) = (nested(shape, deepest, "1"), nested(shape, deepest + 1, "1"));
        let scanned = on_small_stack(|| {
            (
                fault(&read, MAX_DEPTH),
                fault(&deeper, MAX_DEPTH),
                members(&read, MAX_DEPTH),
            )
        });
        let spans = match shape {
            Shape::Arrays => None,
            Shape::Objects | Shape::Alternating => Some(vec![(1..4, 5..read.len() - 1)]),
        };
        assert_eq!(
            scanned,
            (None, Some(Fault::Deep), Ok(spans)),
            "{shape:?} read {deepest} levels deep, where an object closes with one call level \
             for the hook"
        );
        let (named, hooked) = (
            nested(shape, MAX_DEPTH - 3, twice),
            nested(shape, MAX_DEPTH - 2, twice),
        );
        let repeated = on_small_stack(|| [fault(&named, MAX_DEPTH), fault(&hooked, MAX_DEPTH)]);
        assert_eq!(
            repeated,
            [Some(Fault::Repeated(Text::from("a"))), Some(Fault::Deep)],
            "{shape:?} around an object that closes with two call levels for the hook"
        );
    }
}

#[test]
fn arrays_to_the_budget_and_a_first_name_are_scanned_with_every_reservation_refused() {
    let arrays = [2, INLINE, INLINE + 1, MAX_DEPTH].map(|depth| nested(Shape::Arrays, depth, "1"));
    let scanned = crate::heap::limited(0, || {
        (
            [
                fault("[]", 1),
                fault(&arrays[0], MAX_DEPTH),
                fault(&arrays[1], MAX_DEPTH),
                fault(&arrays[2], MAX_DEPTH),
                fault(&arrays[3], MAX_DEPTH),
            ],
            fault("{}", 1),
            members("{}", 2),
            fault("{x}", 4),
        )
    });
    let expected = (
        [None, None, None, None, None],
        Some(Fault::Deep),
        Ok(Some(Vec::new())),
        Some(Fault::Decode(NAME, 1)),
    );
    assert_eq!(scanned, expected);
}

#[test]
fn an_object_keeps_its_names_across_a_member_that_is_an_array_or_an_object() {
    for text in [r#"{"a":{"b":1},"a":2}"#, r#"{"a":[1],"a":2}"#] {
        let repeated = Fault::Repeated(Text::from("a"));
        assert_eq!(
            fault(text, 4),
            Some(Fault::Repeated(Text::from("a"))),
            "{text}"
        );
        assert_eq!(members(text, 4), Err(repeated), "{text}");
    }
}

#[test]
fn an_error_behind_a_closed_member_counts_the_containers_still_open() {
    let rows = [
        ("{\"\u{e9}\":[[]] \"b\":0}", COMMA, 11),
        ("[{\"\u{e9}\":[]} 0]", COMMA, 11),
        (r#"{"a":1,x}"#, NAME, 7),
        (r#"{"a":1,"b" 2}"#, COLON, 11),
        (r#"{"a":1 "b":2}"#, COMMA, 7),
    ];
    for (text, message, at) in rows {
        assert_eq!(fault(text, 3), Some(Fault::Deep), "{text}");
        assert_eq!(fault(text, 4), Some(Fault::Decode(message, at)), "{text}");
        if text.starts_with('{') {
            assert_eq!(members(text, 3), Err(Fault::Deep), "{text}");
            assert_eq!(members(text, 4), Err(Fault::Decode(message, at)), "{text}");
        }
    }
}

#[test]
fn an_object_keeps_its_names_and_its_spans_where_a_place_for_an_open_container_is_refused() {
    // Each text opens five or more containers past the inline entries, inside an object that then
    // repeats a name or goes on to a further member; that object is the outermost container or
    // the first one past the inline entries. With no limit those containers stand on the heap.
    // Where each request above 400 bytes is refused the second reservation for them fails, and
    // above 256 bytes the first, and from there the scan starts the text again with a call for
    // each level. The last text closes a member ahead of the refusal, which the second start
    // records once.
    let deep = nested(Shape::Arrays, INLINE + 5, "1");
    let repeats = format!(r#"{{"a":{deep},"a":2}}"#);
    let (outermost, past) = (repeats.clone(), nested(Shape::Arrays, INLINE, &repeats));
    let continues = format!(r#"{{"a":1,"b":{deep},"c":[1]}}"#);
    let value = 11..11 + deep.len();
    let spans = vec![
        (1..4, 5..6),
        (7..10, value.clone()),
        (value.end + 1..value.end + 4, value.end + 5..value.end + 8),
    ];
    for limit in [usize::MAX, 400, 256] {
        let scanned = crate::heap::limited(limit, || {
            (
                fault(&outermost, MAX_DEPTH),
                members(&outermost, MAX_DEPTH),
                fault(&past, MAX_DEPTH),
                members(&continues, MAX_DEPTH),
            )
        });
        let repeated = || Fault::Repeated(Text::from("a"));
        assert_eq!(
            scanned,
            (
                Some(repeated()),
                Err(repeated()),
                Some(repeated()),
                Ok(Some(spans.clone()))
            ),
            "each request above {limit} bytes refused"
        );
    }
}
