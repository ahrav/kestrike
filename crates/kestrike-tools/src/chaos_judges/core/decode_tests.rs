use super::super::parse;
use super::{COLON, COMMA, Fault, INLINE, MemberSpan, NAME, Open, Scan, VALUE, fault, members};
use crate::heap::{asked, limited, refusals};
use crate::json::tests::{SHAPES, Shape, nested, on_small_stack};
use crate::json::{MAX_DEPTH, Text};

/// `text` must start with `[` or `{`.
fn walked(text: &str, levels: usize) -> Result<Option<usize>, Fault> {
    let scan = Scan {
        s: text.as_bytes(),
        levels,
    };
    scan.nested(0, None)
}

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
        let (scanned, refused) = refusals(|| {
            limited(limit, || {
                (
                    fault(&outermost, MAX_DEPTH),
                    members(&outermost, MAX_DEPTH),
                    fault(&past, MAX_DEPTH),
                    members(&continues, MAX_DEPTH),
                )
            })
        });
        let walks = limited(limit, || {
            [&outermost, &past, &continues].map(|text| walked(text, MAX_DEPTH))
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
        let (met, stopped) = match limit {
            usize::MAX => (
                0,
                [Err(repeated()), Err(repeated()), Ok(Some(continues.len()))],
            ),
            _ => (4, [Ok(None), Ok(None), Ok(None)]),
        };
        assert_eq!(
            (refused, walks),
            (met, stopped),
            "above {limit} bytes: the refused requests of the four scans, one place for an \
             entry each, and what the walk alone gives for each text"
        );
    }
}

#[test]
fn a_text_asks_the_heap_for_a_place_only_past_the_inline_entries() {
    let entry = size_of::<Open>();
    let arrays = |depth: usize, inner: &str| nested(Shape::Arrays, depth, inner);
    let rows = [
        ("[[[1]]]".to_owned(), 0),
        ("[[[[1]]]]".to_owned(), 4 * entry),
        (arrays(1, "1"), 0),
        (arrays(INLINE, "1"), 0),
        (arrays(INLINE, "[]"), 0),
        (arrays(INLINE, "{}"), 0),
        (arrays(INLINE, "[],{},[]"), 0),
        (arrays(INLINE + 1, "1"), 4 * entry),
        (arrays(INLINE + 4, "[]"), 4 * entry),
        (arrays(INLINE + 5, "1"), 4 * entry + 8 * entry),
    ];
    for (text, bytes) in rows {
        assert_eq!(
            asked(|| fault(&text, MAX_DEPTH)),
            (None, bytes),
            "{text}: the bytes asked of the heap"
        );
    }
}

#[test]
fn a_fault_behind_a_refused_place_is_the_fault_of_the_second_reading() {
    let long = "a".repeat(100);
    let named = format!(r#"[[[[{{"{long}":1}}]]]]"#);
    let rows = [
        ("[[[[1 2]]]]", MAX_DEPTH, Some(Fault::Decode(COMMA, 6))),
        ("[[[[?]]]]", MAX_DEPTH, Some(Fault::Decode(VALUE, 4))),
        (
            "[[[[[1]]]]]x",
            MAX_DEPTH,
            Some(Fault::Decode("Extra data", 11)),
        ),
        ("[[[[[1]]]]]", INLINE + 1, Some(Fault::Deep)),
        ("[[[[[1]]]]]", INLINE + 2, None),
        (r#"[[[[{"a":1,"a":2}]]]]"#, 6, Some(Fault::Deep)),
        (
            r#"[[[[{"a":1,"a":2}]]]]"#,
            7,
            Some(Fault::Repeated(Text::from("a"))),
        ),
    ];
    for (text, levels, expected) in rows {
        for limit in [usize::MAX, 256] {
            let ((found, walk), refused) =
                refusals(|| limited(limit, || (fault(text, levels), walked(text, levels))));
            assert_eq!(found, expected, "{text} at {levels} levels above {limit}");
            let stopped = limit == 256;
            assert_eq!(
                (walk == Ok(None), refused),
                (stopped, 2 * usize::from(stopped)),
                "{text} at {levels} levels above {limit}: the walk stops at a refused place"
            );
        }
    }
    // The 100-code-point name requires 400 bytes. At `limit == 300`, `walked` reaches the name
    // and returns `Err(Fault::Memory)`.
    for (limit, stopped) in [(usize::MAX, false), (300, false), (256, true)] {
        let (found, walk) = limited(limit, || {
            (fault(&named, MAX_DEPTH), walked(&named, MAX_DEPTH))
        });
        let expected = (limit != usize::MAX).then_some(Fault::Memory);
        assert_eq!(found, expected, "a name of 400 bytes above {limit}");
        assert_eq!(walk == Ok(None), stopped, "above {limit}");
        if limit == 300 {
            assert_eq!(walk, Err(Fault::Memory));
        }
    }
}

#[test]
fn a_refused_span_or_name_set_is_a_memory_fault_on_either_reading() {
    let repeats = format!(r#"{{"a":[[[[1]]]]{}}}"#, r#","a":1"#.repeat(8));
    let distinct: String = (b'a'..=b'h')
        .map(|name| format!(r#","{}":1"#, char::from(name)))
        .collect();
    let distinct = format!(r#"{{"z":[[[[1]]]]{distinct}}}"#);
    let spans = |text: &str, levels| {
        let scan = Scan {
            s: text.as_bytes(),
            levels,
        };
        let mut spans: Vec<MemberSpan> = Vec::new();
        scan.nested(0, Some(&mut spans))
    };
    let repeated = || Fault::Repeated(Text::from("a"));
    for (limit, kept, walk) in [
        (usize::MAX, Err(repeated()), Err(repeated())),
        (400, Err(Fault::Memory), Err(Fault::Memory)),
        (256, Err(Fault::Memory), Ok(None)),
    ] {
        let found = limited(limit, || {
            (
                members(&repeats, MAX_DEPTH),
                spans(&repeats, MAX_DEPTH),
                fault(&repeats, MAX_DEPTH),
            )
        });
        assert_eq!(
            found,
            (kept, walk, Some(repeated())),
            "the ninth span of nine members under one name, above {limit}"
        );
    }
    for (limit, kept, walk) in [
        (usize::MAX, None, Ok(Some(distinct.len()))),
        (300, Some(Fault::Memory), Err(Fault::Memory)),
        (256, Some(Fault::Memory), Ok(None)),
    ] {
        let found = limited(limit, || {
            (fault(&distinct, MAX_DEPTH), walked(&distinct, MAX_DEPTH))
        });
        assert_eq!(
            found,
            (kept, walk),
            "a name set of nine names above {limit}"
        );
    }
}

#[test]
fn a_text_at_its_budget_of_levels_reads_the_same_behind_a_refused_place() {
    let text = r#"{"a":[[[[[1]]]]],"b":2}"#;
    let spans = vec![(1..4, 5..16), (17..20, 21..22)];
    for limit in [usize::MAX, 256] {
        let found = limited(limit, || {
            (
                members(text, 6),
                members(text, 5),
                fault(text, 6),
                fault(text, 5),
                walked(text, 6) == Ok(None),
            )
        });
        let expected = (
            Ok(Some(spans.clone())),
            Err(Fault::Deep),
            None,
            Some(Fault::Deep),
            limit == 256,
        );
        assert_eq!(found, expected, "each request above {limit} bytes refused");
    }
}

#[test]
fn a_called_constant_takes_one_level_inside_the_open_containers() {
    for word in ["NaN", "Infinity", "-Infinity"] {
        for depth in [0, 1, INLINE, INLINE + 1, INLINE + 2] {
            let text = nested(Shape::Arrays, depth, word);
            for limit in [usize::MAX, 256] {
                let found = limited(limit, || [fault(&text, depth), fault(&text, depth + 1)]);
                assert_eq!(
                    found,
                    [Some(Fault::Deep), None],
                    "{text} at {depth} and {} levels above {limit}",
                    depth + 1
                );
            }
        }
    }
    for word in ["null", "true", "false", "1", "-1"] {
        let text = nested(Shape::Arrays, INLINE + 2, word);
        for limit in [usize::MAX, 256] {
            let found = limited(limit, || fault(&text, INLINE + 2));
            assert_eq!(found, None, "{text} above {limit}");
        }
    }
}

#[test]
fn a_budget_above_the_readers_depth_reads_as_that_depth() {
    let hooked = nested(Shape::Arrays, MAX_DEPTH - 1, "{}");
    let read = nested(Shape::Arrays, MAX_DEPTH, "1");
    let deeper = nested(Shape::Arrays, MAX_DEPTH + 1, "1");
    for levels in [MAX_DEPTH, MAX_DEPTH + 1, usize::MAX] {
        assert_eq!(
            [
                fault(&hooked, levels),
                fault(&read, levels),
                fault(&deeper, levels)
            ],
            [Some(Fault::Deep), None, Some(Fault::Deep)],
            "a budget of {levels} levels"
        );
    }
    assert_eq!(fault(&read, MAX_DEPTH - 1), Some(Fault::Deep));
}

#[test]
fn a_budget_above_the_readers_depth_reads_as_that_depth_behind_a_refused_place() {
    let hooked = nested(Shape::Arrays, MAX_DEPTH - 1, "{}");
    let read = nested(Shape::Arrays, MAX_DEPTH, "1");
    let deeper = nested(Shape::Arrays, MAX_DEPTH + 1, "1");
    let member = |depth| format!(r#"{{"a":{}}}"#, nested(Shape::Arrays, depth, "1"));
    let (held, over) = (member(MAX_DEPTH - 1), member(MAX_DEPTH));
    let spans = vec![(1..4, 5..held.len() - 1)];
    for levels in [MAX_DEPTH, MAX_DEPTH + 1, usize::MAX] {
        for (limit, met) in [(usize::MAX, 0), (256, 5)] {
            let (found, refused) = refusals(|| {
                limited(limit, || {
                    (
                        [
                            fault(&hooked, levels),
                            fault(&read, levels),
                            fault(&deeper, levels),
                        ],
                        [members(&held, levels), members(&over, levels)],
                    )
                })
            });
            assert_eq!(
                found,
                (
                    [Some(Fault::Deep), None, Some(Fault::Deep)],
                    [Ok(Some(spans.clone())), Err(Fault::Deep)]
                ),
                "a budget of {levels} levels above {limit}"
            );
            assert_eq!(
                refused, met,
                "a budget of {levels} levels above {limit}: one refused place for each scan"
            );
        }
    }
    assert_eq!(fault(&read, MAX_DEPTH - 1), Some(Fault::Deep));
}

const INNER: &[&str] = &[
    "1",
    "-1",
    "1.5e3",
    "-",
    "01",
    r#""s""#,
    r#""\u00e9\ud83d\ude00""#,
    r#""\x""#,
    r#""\u12""#,
    r#""open"#,
    "\"\t\"",
    "null",
    "true",
    "false",
    "nul",
    "NaN",
    "Infinity",
    "-Infinity",
    "?",
    "",
    "[]",
    "{}",
    "[",
    "{",
    "[1,2]",
    "[1 2]",
    "[1,]",
    "[NaN]",
    r#"{"a":1}"#,
    r#"{"a":NaN}"#,
    r#"{"a":1,"a":2}"#,
    r#"{"a":1,"a":2,"a":3,"b":4}"#,
    r#"{"a":{"b":1},"a":2}"#,
    r#"{"a":{"b":1,"b":2},"a":2}"#,
    r#"{"a":1 "b":2}"#,
    r#"{"a" 1}"#,
    r#"{"a":"#,
    r#"{"a":1,}"#,
    "{x}",
    r#"{"a":[1,{"b":[2,{"c":NaN}]}],"d":{}}"#,
    r#"[[[[1]]],[[[[2]]]],{"a":[[[3]]],"a":{}},[]]"#,
    r#"[{"a":[{"b":[{"c":[{}]}]}]},{"a":1,"a":2}]"#,
    "[ 1 , 2 ]",
    "[ 1 2 ]",
    "[ [ ] , { } ]",
    r#"{ "a" : 1 , "b" : [ 2 , { "c" : 3 } ] }"#,
    r#"{ "a" : 1 , "a" : 2 }"#,
    r#"{ "a" : 1 "b" : 2 }"#,
    "{ \"a\" :\n[\t1 ,\r\n2 ] }",
];

#[test]
fn the_walk_and_the_recursive_scan_give_one_result_for_each_text_at_each_budget() {
    let mut compared = 0_usize;
    for shape in SHAPES {
        for depth in 0..=INLINE + 3 {
            for inner in INNER {
                let text = nested(shape, depth, inner);
                if !text.starts_with(['[', '{']) {
                    continue;
                }
                for levels in 0..=depth + 8 {
                    let scan = Scan {
                        s: text.as_bytes(),
                        levels,
                    };
                    assert_eq!(
                        scan.nested(0, None),
                        scan.term(0, 0).map(Some),
                        "{text} at {levels} levels"
                    );
                    let (mut walk, mut calls) = (Vec::new(), Vec::new());
                    let walked = scan.nested(0, Some(&mut walk));
                    let called = match text.starts_with('{') && levels > 0 {
                        true => scan.members(1, 1, Some(&mut calls)),
                        false => scan.term(0, 0),
                    };
                    assert_eq!(
                        (walked, walk),
                        (called.map(Some), calls),
                        "{text} at {levels} levels, with the member spans"
                    );
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 5_000, "{compared} texts and budgets compared");
}

#[test]
fn a_spaced_text_behind_leading_white_space_reads_the_same_behind_a_refused_place() {
    let repeats = " \n[ [ [ [ { \"a\" : 1 , \"a\" : 2 } ] ] ] ]";
    let spanned = " \t{ \"a\" : [ [ [ [ 1 , 2 ] ] ] ] , \"b\" : [ 3 ] } ";
    let broken = " { \"a\" : [ [ [ [ 1 2 ] ] ] ] }";
    let read = |limit: usize| {
        refusals(|| {
            limited(limit, || {
                (
                    fault(repeats, MAX_DEPTH),
                    members(spanned, MAX_DEPTH),
                    fault(spanned, MAX_DEPTH),
                    members(broken, MAX_DEPTH),
                )
            })
        })
    };
    let (free, none) = read(usize::MAX);
    assert_eq!(none, 0);
    assert_eq!(free.0, Some(Fault::Repeated(Text::from("a"))));
    let spans = free.1.as_ref().expect("the object reads").as_ref();
    let spans = spans.expect("an object has spans");
    assert_eq!(spans.len(), 2);
    assert_eq!(&spanned[spans[0].0.clone()], "\"a\"");
    assert_eq!(&spanned[spans[0].1.clone()], "[ [ [ [ 1 , 2 ] ] ] ]");
    assert_eq!(&spanned[spans[1].1.clone()], "[ 3 ]");
    assert_eq!(free.2, None);
    assert_eq!(free.3, Err(Fault::Decode(COMMA, broken.len() - 11)));
    let (refused, met) = read(256);
    assert_eq!(
        (refused, met),
        (free, 4),
        "each request above 256 bytes refused"
    );
}

#[test]
fn a_broken_spaced_text_reads_the_same_through_both_scans_behind_a_refused_place() {
    let repeats = " \n[ [ [ [ { \"a\" : 1 , \"a\" : 2 } ] ] ] ]";
    let spanned = " \t{ \"a\" : [ [ [ [ 1 , 2 ] ] ] ] , \"b\" : [ 3 ] } ";
    let broken = " { \"a\" : [ [ [ [ 1 2 ] ] ] ] }";
    let read = |limit: usize| {
        refusals(|| {
            limited(limit, || {
                (
                    fault(repeats, MAX_DEPTH),
                    members(spanned, MAX_DEPTH),
                    fault(spanned, MAX_DEPTH),
                    members(broken, MAX_DEPTH),
                    fault(broken, MAX_DEPTH),
                )
            })
        })
    };
    let (free, none) = read(usize::MAX);
    assert_eq!(none, 0);
    assert_eq!(free.0, Some(Fault::Repeated(Text::from("a"))));
    let spans = free.1.as_ref().expect("the object reads").as_ref();
    let spans = spans.expect("an object has spans");
    assert_eq!(spans.len(), 2);
    assert_eq!(&spanned[spans[0].0.clone()], "\"a\"");
    assert_eq!(&spanned[spans[0].1.clone()], "[ [ [ [ 1 , 2 ] ] ] ]");
    assert_eq!(&spanned[spans[1].1.clone()], "[ 3 ]");
    assert_eq!(free.2, None);
    assert_eq!(free.3, Err(Fault::Decode(COMMA, 19)));
    assert_eq!(free.4, Some(Fault::Decode(COMMA, 19)));
    let (refused, met) = read(256);
    assert_eq!(
        (refused, met),
        (free, 5),
        "each request above 256 bytes refused"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_place_keeps_the_decision_reserve_and_a_refused_name_releases_it() {
    use crate::heap::{with_real_retries, with_retries_refusing};
    use crate::tools::chaos_validate_contract::{fallible, reserve, short};

    const ROLE: &str = "KESTRIKE_DECODE_RESERVE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "a_refused_place_keeps_the_decision_reserve_and_a_refused_name_releases_it",
            ROLE,
        );
        return;
    }
    crate::heap::limit_address_space(libc::RLIM_INFINITY);
    let place = 4 * size_of::<Open>();
    let deep = "[[[[[?]]]]]";
    let value = || Some(Fault::Decode(VALUE, 5));

    reserve();
    let found = with_real_retries(|| fallible(|| fault(deep, MAX_DEPTH)))
        .expect("the thread stands in no scope");
    assert_eq!((found, short()), ((value(), (0, [0; 2])), false));

    reserve();
    let found = with_retries_refusing(place, || fallible(|| fault(deep, MAX_DEPTH)))
        .expect("the thread stands in no scope");
    assert_eq!(
        (found, short()),
        ((value(), (1, [place, 0])), false),
        "the place for the fourth open array, refused once with the reserve kept"
    );

    let named = format!(r#"{{"{}":1}}"#, "a".repeat(100));
    reserve();
    let found = with_retries_refusing(400, || fallible(|| fault(&named, MAX_DEPTH)))
        .expect("the thread stands in no scope");
    assert_eq!(
        (found, short()),
        ((Some(Fault::Memory), (2, [400, 400])), true),
        "the 400 bytes of a name's code points, refused before and behind the reserve's release"
    );

    let growth = 8 * size_of::<Open>();
    let grown = nested(Shape::Arrays, INLINE + 5, "?");
    reserve();
    let found = with_retries_refusing(growth, || fallible(|| fault(&grown, MAX_DEPTH)))
        .expect("the thread stands in no scope");
    assert_eq!(
        (found, short()),
        (
            (Some(Fault::Decode(VALUE, INLINE + 5)), (1, [growth, 0])),
            false
        ),
        "the growth from four entries to eight, refused once with the reserve kept"
    );

    let behind = format!(r#"[[[[{{"{}":1}}]]]]"#, "a".repeat(place / 4));
    reserve();
    let found = with_retries_refusing(place, || fallible(|| fault(&behind, MAX_DEPTH)))
        .expect("the thread stands in no scope");
    assert_eq!(
        (found, short()),
        ((Some(Fault::Memory), (3, [place, place])), true),
        "one reserve: the place refused once, then a name of the same bytes refused, the \
         reserve released for it, and refused again"
    );

    crate::tools::chaos_validate_contract::arm_on(libc::STDERR_FILENO, "armed\n", 3);
    let found = with_retries_refusing(place, || fault(deep, MAX_DEPTH))
        .expect("the thread stands in no scope");
    crate::tools::chaos_validate_contract::disarm();
    assert_eq!(
        found,
        (value(), (1, [place, 0])),
        "an armed thread outside `fallible` gets the place's null back and reads again"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn outside_fallible_a_refused_place_keeps_the_decision_reserve_and_a_refused_name_releases_it() {
    use crate::heap::{Plant, with_retries_planting};
    use crate::tools::chaos_validate_contract::{arm_on, disarm, reserve, short};

    const ROLE: &str = "KESTRIKE_DECODE_RESERVE_OUTSIDE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "outside_fallible_a_refused_place_keeps_the_decision_reserve_and_a_refused_name_releases_it",
            ROLE,
        );
        return;
    }
    crate::heap::limit_address_space(libc::RLIM_INFINITY);
    let every = |size: usize| {
        let left = usize::MAX;
        Some(Plant { size, left })
    };
    let scanned = |plants: [Option<Plant>; 2], text: &str| {
        reserve();
        let found = with_retries_planting(plants, || fault(text, MAX_DEPTH))
            .expect("the thread stands in no scope");
        (found, short())
    };
    let place = 4 * size_of::<Open>();
    let deep = "[[[[[?]]]]]";
    let value = || Some(Fault::Decode(VALUE, 5));

    assert_eq!(scanned([None, None], deep), ((value(), (0, [0; 2])), false));
    assert_eq!(
        scanned([every(place), None], deep),
        ((value(), (1, [place, 0])), false),
        "the place for the fourth open array, refused once with the reserve kept"
    );

    let name = "a".repeat(100);
    let unvalued = format!(r#"{{"{name}":?}}"#);
    assert_eq!(
        scanned([every(400), None], &unvalued),
        ((Some(Fault::Memory), (2, [400, 400])), true),
        "the 400 bytes of a name's code points ahead of a syntax error, refused before and \
         behind the reserve's release"
    );
    let once = Some(Plant { size: 400, left: 1 });
    assert_eq!(
        scanned([once, None], &unvalued),
        ((Some(Fault::Decode(VALUE, 104)), (1, [400, 0])), true),
        "the name's 400 bytes refused once and granted behind the reserve's release: the \
         scan reads on to the syntax error, and the flag holds the release"
    );

    let growth = 8 * size_of::<Open>();
    let grown = nested(Shape::Arrays, INLINE + 5, "?");
    assert_eq!(
        scanned([every(growth), None], &grown),
        (
            (Some(Fault::Decode(VALUE, INLINE + 5)), (1, [growth, 0])),
            false
        ),
        "the growth from four entries to eight, refused once with the reserve kept"
    );
    let inner = format!(r#"{{"{name}":1}}"#);
    let grown = nested(Shape::Arrays, INLINE + 5, &inner);
    assert_eq!(
        scanned([every(growth), every(400)], &grown),
        ((Some(Fault::Memory), (3, [growth, 400])), true),
        "one reserve: the growth refused once, then the name refused, retried behind the \
         release of the mapping the growth left, and refused again"
    );

    let behind = format!("[[[[{inner}]]]]");
    assert_eq!(
        scanned([every(place), every(400)], &behind),
        ((Some(Fault::Memory), (3, [place, 400])), true),
        "one reserve: the place refused once, then the name refused, retried behind the \
         release of the mapping the place left, and refused again"
    );
    let same = format!(r#"[[[[{{"{}":1}}]]]]"#, "a".repeat(place / 4));
    assert_eq!(
        scanned([every(place), None], &same),
        ((Some(Fault::Memory), (3, [place, place])), true),
        "one reserve: the place refused once, then a name of the same bytes refused, the \
         reserve released for it, and refused again"
    );

    arm_on(libc::STDERR_FILENO, "armed\n", 3);
    let armed = (
        scanned([every(place), None], deep),
        scanned([every(400), None], &unvalued),
    );
    disarm();
    assert_eq!(
        armed,
        (
            ((value(), (1, [place, 0])), false),
            ((Some(Fault::Memory), (2, [400, 400])), true)
        ),
        "an armed thread gets the place's null back and reads again, and gets the name's \
         second null back as the scan's memory fault"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_place_releases_the_decision_reserve_where_an_address_space_limit_stands() {
    use crate::heap::{Plant, limit_address_space, with_retries_planting};
    use crate::tools::chaos_validate_contract::{reserve, short};

    const ROLE: &str = "KESTRIKE_DECODE_LIMIT_RESERVE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "a_refused_place_releases_the_decision_reserve_where_an_address_space_limit_stands",
            ROLE,
        );
        return;
    }
    let place = 4 * size_of::<Open>();
    let deep = nested(Shape::Arrays, MAX_DEPTH, "?");
    let found = || (Some(Fault::Decode(VALUE, MAX_DEPTH)), (1, [place, 0]));
    let every = |size: usize| {
        let left = usize::MAX;
        Some(Plant { size, left })
    };
    let scanned = |mapped: bool| {
        if mapped {
            reserve();
        }
        let found = with_retries_planting([every(place), None], || fault(&deep, MAX_DEPTH))
            .expect("the thread stands in no scope");
        (found, short())
    };
    let inner = format!(r#"{{"{}":1}}"#, "a".repeat(100));
    let named = format!("[[[[{inner}]]]]");
    let spanned = format!(r#"{{"k":[[[{inner}]]]}}"#);
    let named_behind = || {
        let plants = [every(place), every(400)];
        let reserved = |scan: &dyn Fn() -> Result<(), Fault>| {
            reserve();
            let read = with_retries_planting(plants, scan).expect("the thread stands in no scope");
            (read, short())
        };
        let fault_read = || fault(&named, MAX_DEPTH).map_or(Ok(()), Err);
        let members_read = || members(&spanned, MAX_DEPTH).map(drop);
        (reserved(&fault_read), reserved(&members_read))
    };
    limit_address_space(libc::RLIM_INFINITY);
    assert_eq!(
        scanned(true),
        (found(), false),
        "with no limit the second reading runs with the reserve mapped"
    );
    assert_eq!(
        named_behind(),
        (
            ((Err(Fault::Memory), (3, [place, 400])), true),
            ((Err(Fault::Memory), (3, [place, 400])), true)
        ),
        "with no limit each scan's walk stops at the fourth container with the reserve kept, and \
         its second reading's name is refused, retried behind the reserve's release and refused \
         again: the place and the name twice for the `fault` read and again for the `members` \
         read"
    );
    limit_address_space(1 << 40);
    assert_eq!(
        scanned(true),
        (found(), true),
        "under a limit of 2^40 bytes the place is refused once, with no retry, and the \
         reserve is released ahead of the second reading"
    );
    assert_eq!(
        scanned(false),
        (found(), false),
        "under the limit with no reserve mapped the flag stays clear"
    );
    assert_eq!(
        named_behind(),
        (
            ((Err(Fault::Memory), (2, [place, 400])), true),
            ((Err(Fault::Memory), (2, [place, 400])), true)
        ),
        "under the limit each scan releases the reserve ahead of its second reading's name, so no \
         name's refusal is retried: a place and a name for the `fault` read and for the \
         `members` read"
    );
}
