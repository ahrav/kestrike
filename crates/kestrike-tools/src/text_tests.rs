use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use crate::python::say;
use crate::text::{LONE_RETURN, Text, escaped, is_line_break, is_space, lone_return, newlines};

fn text(codes: &[u32]) -> Text {
    Text::from_code_points(codes.iter().copied()).expect("each code point is at most U+10FFFF")
}

#[test]
fn repr_quotes_and_escapes_as_python_writes_a_string() {
    #[rustfmt::skip]
    let rows: &[(&str, &[u32], &str)] = &[

        ("repr('')", &[], "''"),
        ("repr('a')", &[0x61], "'a'"),
        ("repr(\"'\")", &[0x27], "\"'\""),
        ("repr('\"')", &[0x22], "'\"'"),
        ("repr('\\'\"')", &[0x27, 0x22], "'\\'\"'"),
        ("repr(\"a'b\")", &[0x61, 0x27, 0x62], "\"a'b\""),
        ("repr('a\"b')", &[0x61, 0x22, 0x62], "'a\"b'"),
        ("repr('\\\\')", &[0x5c], "'\\\\'"),
        ("repr('\\t\\n\\r')", &[0x9, 0xa, 0xd], "'\\t\\n\\r'"),
        ("repr('\\x00\\x1f\\x7f\\x80\\x9f\\xa0\\xad')", &[0x0, 0x1f, 0x7f, 0x80, 0x9f, 0xa0, 0xad], "'\\x00\\x1f\\x7f\\x80\\x9f\\xa0\\xad'"),
        ("repr('\\xe9')", &[0xe9], "'\u{e9}'"),
        ("repr('\\u2028\\u2029')", &[0x2028, 0x2029], "'\\u2028\\u2029'"),
        ("repr('\\u200b')", &[0x200b], "'\\u200b'"),
        ("repr('\\ue000')", &[0xe000], "'\\ue000'"),
        ("repr('\\u0378')", &[0x378], "'\\u0378'"),
        ("repr('\\U0001f600')", &[0x1f600], "'\u{1f600}'"),
        ("repr('\\U000e0001')", &[0xe0001], "'\\U000e0001'"),
        ("repr('\\U000f0000')", &[0xf0000], "'\\U000f0000'"),
        ("repr('\\U0010fffd')", &[0x10fffd], "'\\U0010fffd'"),
        ("repr('\\U0010ffff')", &[0x10ffff], "'\\U0010ffff'"),
        ("repr('\\ud800')", &[0xd800], "'\\ud800'"),
        ("repr('\\udcff')", &[0xdcff], "'\\udcff'"),
        ("repr('\\udc80x')", &[0xdc80, 0x78], "'\\udc80x'"),
        ("repr('\\u3000 \\xa0')", &[0x3000, 0x20, 0xa0], "'\\u3000 \\xa0'"),
        ("repr('\\ufeff')", &[0xfeff], "'\\ufeff'"),
        ("repr('\\u0600')", &[0x600], "'\\u0600'"),
        ("repr('\\u1680')", &[0x1680], "'\\u1680'"),
    ];
    let unassigned = [0x378, 0x10_ffff];
    for &(expression, codes, python) in rows {
        let found = text(codes).repr();
        if codes.iter().any(|code| unassigned.contains(code)) {
            let raw: String = codes
                .iter()
                .map(|&code| char::from_u32(code).expect("a scalar value"))
                .collect();
            assert_eq!(found, format!("'{raw}'"), "{expression}");
            assert_ne!(found, python, "{expression}");
        } else {
            assert_eq!(found, python, "{expression}");
        }
    }
}

#[test]
fn say_writes_one_line_with_controls_and_surrogates_escaped() {
    #[rustfmt::skip]
    let rows: &[(&str, &[u32], &str)] = &[

        ("say('plain')", &[0x70, 0x6c, 0x61, 0x69, 0x6e], "plain\u{a}"),
        ("say('a\\nb')", &[0x61, 0xa, 0x62], "a\\nb\u{a}"),
        ("say('\\r\\t')", &[0xd, 0x9], "\\r\\t\u{a}"),
        ("say('\\x00\\x1b\\x7f\\x85\\x9f')", &[0x0, 0x1b, 0x7f, 0x85, 0x9f], "\\x00\\x1b\\x7f\\x85\\x9f\u{a}"),
        ("say('\\xa0\\u200b')", &[0xa0, 0x200b], "\u{a0}\u{200b}\u{a}"),
        ("say('\\u2028\\u2029')", &[0x2028, 0x2029], "\\u2028\\u2029\u{a}"),
        ("say('\\ud800')", &[0xd800], "\\ud800\u{a}"),
        ("say('\\udcff')", &[0xdcff], "\\udcff\u{a}"),
        ("say('\\'\"\\\\')", &[0x27, 0x22, 0x5c], "'\"\\\u{a}"),
        ("say('\\xe9\\U0001f600')", &[0xe9, 0x1f600], "\u{e9}\u{1f600}\u{a}"),
    ];
    for &(expression, codes, python) in rows {
        let mut out = Vec::new();
        say(&mut out, &text(codes)).expect("a vector takes the line");
        assert_eq!(
            String::from_utf8(out).expect("the line is UTF-8"),
            python,
            "{expression}"
        );
    }
}

#[test]
fn display_writes_a_surrogate_as_a_backslash_escape() {
    #[rustfmt::skip]
    let rows: &[(&str, &[u32], &str)] = &[

        ("sys.stderr.write('\\udcff')", &[0xdcff], "\\udcff"),
        ("sys.stderr.write('a\\ud800b')", &[0x61, 0xd800, 0x62], "a\\ud800b"),
        ("sys.stderr.write('\\n\\xe9')", &[0xa, 0xe9], "\u{a}\u{e9}"),
    ];
    for &(expression, codes, python) in rows {
        assert_eq!(text(codes).to_string(), python, "{expression}");
    }
}

#[test]
fn is_space_holds_for_exactly_the_code_points_python_isspace_takes() {
    let expression = "[hex(c) for c in range(0x110000) if chr(c).isspace()]";
    #[rustfmt::skip]
    let python: &[u32] = &[0x9, 0xa, 0xb, 0xc, 0xd, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x85, 0xa0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200a, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000];
    let found: Vec<u32> = (0..=0x10_ffff).filter(|&code| is_space(code)).collect();
    assert_eq!(found, python, "{expression}");
}

#[test]
fn strip_split_and_splitlines_cut_where_python_cuts() {
    #[rustfmt::skip]
    let strip: &[(&str, &str, &str)] = &[
        ("''.strip()", "", ""),
        ("'  '.strip()", "  ", ""),
        ("' a b '.strip()", " a b ", "a b"),
        ("'\\x1c a\\x1fb\\u3000'.strip()", "\u{1c} a\u{1f}b\u{3000}", "a\u{1f}b"),
        ("'\\x85x\\xa0'.strip()", "\u{85}x\u{a0}", "x"),
        ("'a\\x0bb\\x0cc'.strip()", "a\u{b}b\u{c}c", "a\u{b}b\u{c}c"),
        ("'\\u200bx\\u200b'.strip()", "\u{200b}x\u{200b}", "\u{200b}x\u{200b}"),
    ];
    for &(expression, given, python) in strip {
        assert_eq!(Text::from(given).strip(), python, "{expression}");
    }
    #[rustfmt::skip]
    let split: &[(&str, &str, &[&str])] = &[
        ("''.split()", "", &[]),
        ("'  '.split()", "  ", &[]),
        ("' a  b '.split()", " a  b ", &["a", "b"]),
        ("'a\\x1cb\\x1dc\\x1ed\\x1fe'.split()", "a\u{1c}b\u{1d}c\u{1e}d\u{1f}e", &["a", "b", "c", "d", "e"]),
        ("'a\\u2028b\\xa0c\\u200bd'.split()", "a\u{2028}b\u{a0}c\u{200b}d", &["a", "b", "c\u{200b}d"]),
        ("'\\t\\n\\x0b\\x0c\\r x'.split()", "\u{9}\u{a}\u{b}\u{c}\u{d} x", &["x"]),
    ];
    for &(expression, given, python) in split {
        assert_eq!(Text::from(given).split(), python, "{expression}");
    }
    #[rustfmt::skip]
    let lines: &[(&str, &str, &[&str])] = &[
        ("''.splitlines()", "", &[]),
        ("'\\n'.splitlines()", "\u{a}", &[""]),
        ("'a\\n'.splitlines()", "a\u{a}", &["a"]),
        ("'a\\nb'.splitlines()", "a\u{a}b", &["a", "b"]),
        ("'a\\r\\nb'.splitlines()", "a\u{d}\u{a}b", &["a", "b"]),
        ("'a\\r\\rb'.splitlines()", "a\u{d}\u{d}b", &["a", "", "b"]),
        ("'\\r\\n\\n'.splitlines()", "\u{d}\u{a}\u{a}", &["", ""]),
        ("'a\\x0bb\\x0cc\\x1cd\\x1de\\x1ef\\x1fg'.splitlines()", "a\u{b}b\u{c}c\u{1c}d\u{1d}e\u{1e}f\u{1f}g", &["a", "b", "c", "d", "e", "f\u{1f}g"]),
        ("'a\\x85b\\u2028c\\u2029d'.splitlines()", "a\u{85}b\u{2028}c\u{2029}d", &["a", "b", "c", "d"]),
        ("'a\\n\\n'.splitlines()", "a\u{a}\u{a}", &["a", ""]),
    ];
    for &(expression, given, python) in lines {
        assert_eq!(Text::from(given).splitlines(), python, "{expression}");
    }
}

#[test]
fn an_undecodable_byte_reads_as_a_surrogate_and_writes_back_as_the_byte() {
    let bytes = b"a\xff\xc3\xa9\xed\xa0\x80".to_vec();
    let expression = "os.fsdecode(b'a\\xff\\xc3\\xa9\\xed\\xa0\\x80')";
    let python = "'a\\udcff\u{e9}\\udced\\udca0\\udc80'";
    let read = Text::from_os(OsStr::from_bytes(&bytes));
    assert_eq!(read.repr(), python, "{expression}");
    assert_eq!(read.to_os(), Some(OsString::from_vec(bytes)));
    assert_eq!(read.to_str(), None);
    assert_eq!(
        text(&[0xd800]).to_os(),
        None,
        "os.fsencode('\\ud800') raises UnicodeEncodeError"
    );
    for code in [0xdc00, 0xdc7f, 0xdd00, 0xdfff] {
        assert_eq!(
            text(&[code]).to_os(),
            None,
            "os.fsencode(chr({code:#x})) raises UnicodeEncodeError"
        );
    }
    assert_eq!(
        text(&[0xdc80, 0xdcff]).to_os(),
        Some(OsString::from_vec(b"\x80\xff".to_vec())),
        "os.fsencode('\\udc80\\udcff') == b'\\x80\\xff'"
    );
    assert_eq!(Text::from("\u{e9}").to_str(), Some("\u{e9}"));
    assert_eq!(text(&[0x61, 0xdcff]).len(), 2);
}

#[test]
fn texts_order_by_code_point() {
    let expression = "sorted(['\\ue000', '\\ud800', '\\ud7ff', '\\U00010000', 'z', '\\xe9'])";
    #[rustfmt::skip]
    let python: &[u32] = &[0x7a, 0xe9, 0xd7ff, 0xd800, 0xe000, 0x10000];
    let mut found: Vec<Text> = [0xe000, 0xd800, 0xd7ff, 0x10000, 0x7a, 0xe9]
        .iter()
        .map(|&code| text(&[code]))
        .collect();
    found.sort();
    let expected: Vec<Text> = python.iter().map(|&code| text(&[code])).collect();
    assert_eq!(found, expected, "{expression}");
}

#[test]
fn repr_escapes_each_unprintable_range_up_to_its_bounds() {
    let expression = "bad = [c for c in range(0x110000) if unicodedata.category(chr(c)) != 'Cn' and not chr(c).isprintable()]; \
        ranges = [(bad[0], bad[0])]; \
        [ranges.__setitem__(-1, (ranges[-1][0], c)) if c == ranges[-1][1] + 1 else ranges.append((c, c)) for c in bad[1:]]; \
        [(c, chr(c).isprintable()) for c in sorted({c for low, high in ranges for c in (low - 1, low, high, high + 1) if 0 <= c <= 0x10ffff}) if unicodedata.category(chr(c)) != 'Cn']";
    #[rustfmt::skip]
    let python: &[(u32, bool)] = &[(0x0, false), (0x1f, false), (0x20, true), (0x7e, true), (0x7f, false), (0xa0, false), (0xa1, true), (0xac, true), (0xad, false), (0xae, true), (0x600, false), (0x605, false), (0x606, true), (0x61b, true), (0x61c, false), (0x6dc, true), (0x6dd, false), (0x6de, true), (0x70f, false), (0x710, true), (0x8e1, true), (0x8e2, false), (0x8e3, true), (0x167f, true), (0x1680, false), (0x1681, true), (0x180d, true), (0x180e, false), (0x2000, false), (0x200f, false), (0x2010, true), (0x2027, true), (0x2028, false), (0x202f, false), (0x2030, true), (0x205e, true), (0x205f, false), (0x2064, false), (0x2066, false), (0x206f, false), (0x2070, true), (0x3000, false), (0x3001, true), (0xd800, false), (0xf8ff, false), (0xf900, true), (0xfeff, false), (0xfff9, false), (0xfffb, false), (0xfffc, true), (0x110bc, true), (0x110bd, false), (0x110be, true), (0x110cd, false), (0x13430, false), (0x13438, false), (0x1bc9f, true), (0x1bca0, false), (0x1bca3, false), (0x1d172, true), (0x1d173, false), (0x1d17a, false), (0x1d17b, true), (0xe0001, false), (0xe0020, false), (0xe007f, false), (0xf0000, false), (0xffffd, false), (0x100000, false), (0x10fffd, false)];
    for &(code, printable) in python {
        let found = text(&[code]).repr();
        assert_eq!(
            !found.starts_with("'\\"),
            printable,
            "{expression}: U+{code:04X} gives {found}"
        );
    }
}

#[test]
fn splitlines_breaks_at_exactly_the_code_points_python_breaks_at() {
    let expression =
        "[hex(c) for c in range(0x110000) if len(('a' + chr(c) + 'b').splitlines()) == 2]";
    #[rustfmt::skip]
    let python: &[u32] = &[0xa, 0xb, 0xc, 0xd, 0x1c, 0x1d, 0x1e, 0x85, 0x2028, 0x2029];
    let found: Vec<u32> = (0..=0x10_ffff)
        .filter(|&code| text(&[0x61, code, 0x62]).splitlines().len() == 2)
        .collect();
    assert_eq!(found, python, "{expression}");
}

#[test]
fn a_surrogate_pair_of_code_points_stays_two_surrogates() {
    let expression = "'\\U0001f600' == '\\ud83d\\ude00'";
    let pair = text(&[0xd83d, 0xde00]);
    assert_ne!(pair, Text::from("\u{1f600}"), "{expression} is False");
    assert_eq!(pair.repr(), "'\\ud83d\\ude00'", "repr('\\ud83d\\ude00')");
    let mut grown = Text::from("a");
    assert_eq!(
        grown.push_code_point(0x11_0000),
        None,
        "chr(0x110000) raises ValueError"
    );
    assert_eq!(grown, "a");
}

#[test]
fn push_text_appends_the_code_points_of_another_text() {
    let mut joined = Text::from("a/");
    joined.push_text(&text(&[0xdcff, 0x62]));
    joined.push_text(&Text::from("\u{1f600}"));
    assert_eq!(
        joined.code_points().collect::<Vec<_>>(),
        [0x61, 0x2f, 0xdcff, 0x62, 0x1f600]
    );
    assert_eq!(joined.repr(), "'a/\\udcffb\u{1f600}'");
}

/// `join` puts the separator between each two items alone, takes an empty separator, and copies an item's
/// surrogates as they are.
#[test]
fn join_separates_each_two_items() {
    let odd = Text::from_os(OsStr::from_bytes(b"\xff"));
    let rows: &[(&str, Vec<Text>, &str)] = &[
        (", ", vec![], "''"),
        (", ", vec![Text::from("a")], "'a'"),
        (
            ", ",
            vec![Text::from("a"), Text::from("b"), Text::from("c")],
            "'a, b, c'",
        ),
        ("", vec![Text::from("a"), Text::from("b")], "'ab'"),
        ("/", vec![Text::from("a"), odd], "'a/\\udcff'"),
    ];
    for (separator, items, expected) in rows {
        assert_eq!(Text::join(separator, items).repr(), *expected, "{items:?}");
    }
}

/// A text is printable when no code point is one that `repr` escapes for being nonprintable: a space and a
/// letter outside ASCII are, a tab, a no-break space, a zero-width space, DEL and a lone surrogate are not,
/// and an empty text is.
#[test]
fn is_printable_holds_where_repr_escapes_no_code_point() {
    for (codes, printable) in [
        (&[0x61, 0x20, 0x62][..], true),
        (&[0xe9], true),
        (&[], true),
        (&[0x9], false),
        (&[0xa0], false),
        (&[0x200b], false),
        (&[0x7f], false),
        (&[0xdcff], false),
    ] {
        assert_eq!(text(codes).is_printable(), printable, "{codes:x?}");
    }
}

/// `starts_with`, `ends_with` and `replace` match whole code points, a lone surrogate included, as
/// `str.startswith`, `str.endswith` and `str.replace` do; an empty pattern leaves the text as it is, where
/// `str.replace` writes the replacement before each code point and at the end.
#[test]
fn texts_match_and_replace_by_code_points() {
    let surrogate = text(&[0x61, 0xdc80, 0x62]);
    assert!(surrogate.starts_with(&text(&[0x61, 0xdc80])));
    assert!(surrogate.ends_with(&text(&[0xdc80, 0x62])));
    assert!(!surrogate.starts_with(&text(&[0x61, 0xdc81])));
    assert!(Text::from("ab").starts_with(&Text::new()));
    let rows: &[(&str, &str, &str, &str)] = &[
        ("/w/a /w/b", "/w", "<work>", "<work>/a <work>/b"),
        ("aaa", "aa", "b", "ba"),
        ("abc", "x", "y", "abc"),
        ("abc", "", "y", "abc"),
        ("é/w", "/w", "!", "é!"),
    ];
    for (whole, from, to, replaced) in rows {
        let got = Text::from(*whole).replace(&Text::from(*from), &Text::from(*to));
        assert_eq!(
            got,
            Text::from(*replaced),
            "{whole:?}.replace({from:?}, {to:?})"
        );
    }
    let replaced = surrogate.replace(&text(&[0xdc80]), &Text::from("-"));
    assert_eq!(replaced, Text::from("a-b"));
    let contains: &[(Text, Text, bool)] = &[
        (Text::from("abc"), Text::new(), true),
        (Text::new(), Text::new(), true),
        (Text::from("ab"), Text::from("abc"), false),
        (Text::from("aab"), Text::from("ab"), true),
        (surrogate.clone(), text(&[0xdc80]), true),
        (surrogate, text(&[0xdc81]), false),
        (Text::from("caf\u{e9}"), text(&[0x63, 0x61, 0x66]), true),
        (Text::from("caf\u{e9}"), text(&[0x66, 0xdcc3]), false),
    ];
    for (whole, part, expected) in contains {
        assert_eq!(whole.contains(part), *expected, "{whole:?} holds {part:?}");
    }
}

/// `text!` writes a path outside UTF-8 as `Text::from_os` decodes it, each stray byte a surrogate.
#[test]
fn text_writes_a_path_as_its_decoded_text() {
    let unencoded = OsStr::from_bytes(b"a\xff");
    assert_eq!(crate::text::text!(unencoded, "/b"), {
        let mut joined = Text::from_os(unencoded);
        joined.push_str("/b");
        joined
    });
}

/// `escaped` writes each scalar value as `repr` writes it inside its quotes, apart from a backslash, which it
/// keeps single, so a field of printable code points keeps its bytes.
#[test]
fn escaped_writes_each_scalar_value_as_repr_writes_it_inside_its_quotes() {
    for code in (0..=0x10_ffff).filter_map(char::from_u32) {
        let alone = code.to_string();
        let quoted = Text::from(alone.as_str()).repr();
        let inside = &quoted[1..quoted.len() - 1];
        let expected = if code == '\\' { "\\" } else { inside };
        assert_eq!(escaped(&alone), expected, "U+{:04X}", u32::from(code));
    }
    let printable = "a'b\"c\\'d";
    assert_eq!(escaped(printable), printable);
}

#[test]
fn lone_return_gives_the_line_of_the_first_carriage_return_no_line_feed_follows() {
    let rows: [(&str, Option<usize>); 14] = [
        ("", None),
        ("a\nb\n", None),
        ("a\r\nb\r\n", None),
        ("\r\n", None),
        ("\r", Some(1)),
        ("a\r", Some(1)),
        ("a\nb\r", Some(2)),
        ("a\rb\n", Some(1)),
        ("a\r\nb\rc\n", Some(2)),
        ("a\r\r\nb\n", Some(1)),
        ("a\r\n\rb\n", Some(2)),
        ("a\n\n// b\r/*\n", Some(3)),
        ("a\r\nb\r\nc\rd\n\re\n", Some(3)),
        ("\u{e9}\n\u{2028}\u{85}\r", Some(2)),
    ];
    for (text, line) in rows {
        assert_eq!(lone_return(text), line, "{text:?}");
        assert_eq!(
            lone_return(&newlines(text.to_owned())),
            None,
            "{text:?} with its line ends read as line feeds"
        );
    }
    assert_eq!(LONE_RETURN, "a carriage return with no line feed behind it");
}

#[test]
fn partition_cuts_at_the_first_separator_as_python_partitions_a_string() {
    let rows: [(&str, &str, u8, &str, &str); 9] = [
        ("'a:b'.partition(':')", "a:b", b':', "a", "b"),
        ("':ab'.partition(':')", ":ab", b':', "", "ab"),
        ("'ab:'.partition(':')", "ab:", b':', "ab", ""),
        ("'a:b:c'.partition(':')", "a:b:c", b':', "a", "b:c"),
        ("'a::b'.partition(':')", "a::b", b':', "a", ":b"),
        ("'abc'.partition(':')", "abc", b':', "abc", ""),
        ("''.partition(':')", "", b':', "", ""),
        (
            "'\u{e9}:\u{fc}'.partition(':')",
            "\u{e9}:\u{fc}",
            b':',
            "\u{e9}",
            "\u{fc}",
        ),
        (
            "'s_membership/recovery'.partition('/')",
            "s_membership/recovery",
            b'/',
            "s_membership",
            "recovery",
        ),
    ];
    for (expression, whole, separator, before, behind) in rows {
        let (head, tail) = Text::from(whole).partition(separator);
        assert_eq!(
            (head.to_str(), tail.to_str()),
            (Some(before), Some(behind)),
            "{expression}"
        );
    }
    let cut = text(&[0x61, 0xdc80, 0x3a, 0xd800]).partition(b':');
    assert_eq!(
        cut,
        (text(&[0x61, 0xdc80]), text(&[0xd800])),
        "lone surrogates on both sides"
    );
    assert_eq!(
        Text::from("a:b:c").rpartition(b':'),
        (Text::from("a:b"), Text::from("c")),
        "rpartition cuts at the last separator"
    );
}

#[test]
#[should_panic(expected = "the separator is one ASCII byte")]
fn partition_refuses_a_separator_that_is_no_ascii_byte() {
    let _ = Text::from("\u{e9}").partition(0xc3);
}

/// The range cases cover all four encoded widths, including a lone surrogate, to check that
/// `push_range` interprets its offsets as byte positions.
#[cfg(target_os = "linux")]
#[test]
fn push_range_appends_the_code_points_between_its_two_offsets() {
    let codes = [0x61, 0xe9, 0xd800, 0x1_f600, 0x62];
    let whole = text(&codes);
    for (range, held) in [
        (0..11, &codes[..]),
        (1..10, &codes[1..4]),
        (3..6, &codes[2..3]),
        (6..6, &codes[..0]),
        (11..11, &codes[..0]),
    ] {
        let mut grown = Text::from("x");
        grown.push_range(&whole, range.clone());
        let mut expected = vec![0x78];
        expected.extend(held);
        assert_eq!(
            grown.code_points().collect::<Vec<_>>(),
            expected,
            "{range:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
#[should_panic(expected = "the range starts and ends between two code points")]
fn push_range_refuses_a_range_that_starts_inside_a_code_point() {
    Text::new().push_range(&text(&[0x61, 0xe9, 0x62]), 2..4);
}

#[cfg(target_os = "linux")]
#[test]
#[should_panic(expected = "the range starts and ends between two code points")]
fn push_range_refuses_a_range_that_ends_inside_a_code_point() {
    Text::new().push_range(&text(&[0x61, 0x1_f600, 0x62]), 0..3);
}

/// The text holds four bytes. The slice of the text's bytes panics for the range, whose two offsets
/// are 1 (a code-point boundary) and 5 (one byte past the text's end).
#[cfg(target_os = "linux")]
#[test]
#[should_panic]
fn push_range_refuses_a_range_that_reaches_past_the_texts_end() {
    Text::new().push_range(&text(&[0x61, 0xe9, 0x62]), 1..5);
}

#[cfg(target_os = "linux")]
#[test]
#[should_panic]
fn push_range_refuses_a_range_that_starts_behind_its_own_end() {
    let reversed = std::ops::Range { start: 3, end: 1 };
    Text::new().push_range(&text(&[0x61, 0xe9, 0x62]), reversed);
}

fn lines_of(codes: &[u32]) -> Vec<Vec<u32>> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut at = 0;
    while at < codes.len() {
        if is_line_break(codes[at]) {
            lines.push(std::mem::take(&mut line));
            if codes[at] == 0xd && codes.get(at + 1) == Some(&0xa) {
                at += 1;
            }
        } else {
            line.push(codes[at]);
        }
        at += 1;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The alphabet holds every line break and covers all four encoded widths, so each ordered pair of
/// breaks stands side by side in some text, and `lines_of` splits by code points alone.
#[test]
fn the_line_ranges_hold_the_lines_of_every_text_of_up_to_four_code_points() {
    let mut alphabet = vec![0x61, 0xe9, 0xd800, 0x1_f600];
    alphabet.extend((0..=0x10_ffff).filter(|&code| is_line_break(code)));
    assert_eq!(alphabet.len(), 14);
    for length in 0..=4 {
        for number in 0..alphabet.len().pow(length) {
            let codes: Vec<u32> = (0..length)
                .map(|place| alphabet[number / alphabet.len().pow(place) % alphabet.len()])
                .collect();
            let whole = text(&codes);
            let lines = whole.splitlines();
            let found: Vec<Vec<u32>> = lines
                .iter()
                .map(|line| line.code_points().collect())
                .collect();
            assert_eq!(found, lines_of(&codes), "{whole:?}");
            let ranges: Vec<&[u8]> = whole
                .line_ranges()
                .map(|line| &whole.as_bytes()[line])
                .collect();
            let bytes: Vec<&[u8]> = lines.iter().map(Text::as_bytes).collect();
            assert_eq!(ranges, bytes, "{whole:?}");
        }
    }
}

/// Empty ranges select identical byte slices, so the case checks their offsets. `a`, `b`, `c` and
/// `d` take one byte, U+00E9 and U+0085 two and U+2028 three; an empty line follows a line feed,
/// CR LF, a lone carriage return and U+0085.
#[test]
fn each_line_range_stands_at_its_own_offsets() {
    let ranges = |codes: &[u32]| text(codes).line_ranges().collect::<Vec<_>>();
    let empty = |at: usize| at..at;
    assert_eq!(ranges(&[0xa]), [empty(0)]);
    assert_eq!(ranges(&[0xd, 0xa]), [empty(0)]);
    assert_eq!(ranges(&[0xa, 0xa]), [0..0, 1..1]);
    assert_eq!(ranges(&[0x61, 0xa, 0xa]), [0..1, 2..2]);
    assert_eq!(
        ranges(&[0x61, 0xd, 0xa, 0xd, 0xa, 0x62]),
        [0..1, 3..3, 5..6]
    );
    assert_eq!(
        ranges(&[
            0x61, 0xa, 0xa, 0x62, 0xd, 0xa, 0xd, 0xa, 0xe9, 0xa, 0xa, 0x63, 0xd, 0xd, 0x85, 0x2028,
            0x64
        ]),
        [
            0..1,
            2..2,
            3..4,
            6..6,
            8..10,
            11..11,
            12..13,
            14..14,
            15..15,
            17..17,
            20..21
        ]
    );
}

#[test]
fn a_reservation_makes_room_for_the_bytes_or_leaves_the_text() {
    let mut text = Text::from("ab");
    let ((), bytes) = crate::heap::asked(|| {
        text.try_reserve(4096).expect("4 KiB fit");
    });
    assert!(bytes >= 4096, "{bytes} bytes asked for");
    let run = "d".repeat(4096);
    let ((), pushed) = crate::heap::asked(|| text.push_str(&run));
    assert_eq!(pushed, 0, "a push into reserved room");
    assert!(
        text.try_reserve(usize::MAX).is_err(),
        "a capacity past the largest"
    );
    assert_eq!(text, Text::from(format!("ab{run}")));
}

/// `lines_within` gives the lines of `splitlines` up to its bound and nothing past it, and a text
/// past the bound asks the allocator for no byte. `lines` yields the lines of `splitlines`.
#[test]
fn lines_within_splits_a_text_at_its_bound_and_none_past_it() {
    let three = Text::from("a\r\nb\n\nc");
    let lines = three.splitlines();
    assert_eq!(lines, ["a", "b", "", "c"].map(Text::from));
    assert_eq!(three.lines().collect::<Vec<_>>(), lines);
    assert_eq!(three.lines_within(4), Some(lines.clone()));
    assert_eq!(three.lines_within(5), Some(lines));
    assert_eq!(three.lines_within(3), None);
    assert_eq!(Text::new().lines_within(0), Some(Vec::new()));
    assert_eq!(Text::from("a").lines_within(0), None);
    let flooded = Text::from("\n".repeat(1_000_000));
    let (lines, asked) = crate::heap::asked(|| flooded.lines_within(1024));
    assert_eq!((lines, asked), (None, 0));
}
