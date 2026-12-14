//! Python 3.9.25 under `python3 -I -B` supplied each expected text: `str(error)` for the exception that
//! `json.loads(document)` or `data.decode('utf-8')` raises and for the instance
//! `OSError(code, os.strerror(code), name)`, with `type(error).__name__` for a class.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;

use super::*;

const DOCUMENTS: &[(&str, &str)] = &[
    ("", "Expecting value: line 1 column 1 (char 0)"),
    (" ", "Expecting value: line 1 column 2 (char 1)"),
    ("\n\n  ", "Expecting value: line 3 column 3 (char 4)"),
    ("[", "Expecting value: line 1 column 2 (char 1)"),
    ("[1", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
    ("[1,", "Expecting value: line 1 column 4 (char 3)"),
    ("[1,]", "Expecting value: line 1 column 4 (char 3)"),
    ("[1 2]", "Expecting ',' delimiter: line 1 column 4 (char 3)"),
    (
        "{",
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
    ),
    (
        "{\"a\"",
        "Expecting ':' delimiter: line 1 column 5 (char 4)",
    ),
    ("{\"a\":", "Expecting value: line 1 column 6 (char 5)"),
    (
        "{\"a\":1",
        "Expecting ',' delimiter: line 1 column 7 (char 6)",
    ),
    (
        "{\"a\":1,",
        "Expecting property name enclosed in double quotes: line 1 column 8 (char 7)",
    ),
    (
        "{\"a\":1,}",
        "Expecting property name enclosed in double quotes: line 1 column 8 (char 7)",
    ),
    (
        "{\"a\" 1}",
        "Expecting ':' delimiter: line 1 column 6 (char 5)",
    ),
    (
        "{1:2}",
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
    ),
    (
        "{,}",
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
    ),
    (
        "{\"a\":1 \"b\":2}",
        "Expecting ',' delimiter: line 1 column 8 (char 7)",
    ),
    (
        "\"abc",
        "Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    (
        "\"abc\\",
        "Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    (
        "\"a\tb\"",
        "Invalid control character at: line 1 column 3 (char 2)",
    ),
    ("\"a\\qb\"", "Invalid \\escape: line 1 column 3 (char 2)"),
    (
        "\"\\u12\"",
        "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
    ),
    (
        "\"\\u12zz\"",
        "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
    ),
    (
        "\"\\u0041",
        "Invalid \\uXXXX escape: line 1 column 3 (char 2)",
    ),
    (
        "\"\\ud800\\udc00",
        "Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        "\"\\ud800\\u00\"",
        "Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        "\"\\ud800\\u00zz\"",
        "Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        "\"\\ud800\\u0041",
        "Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    (
        "\"x\\\\u0041",
        "Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    ("1 2", "Extra data: line 1 column 3 (char 2)"),
    ("{} x", "Extra data: line 1 column 4 (char 3)"),
    ("01", "Extra data: line 1 column 2 (char 1)"),
    ("-", "Expecting value: line 1 column 1 (char 0)"),
    ("-x", "Expecting value: line 1 column 1 (char 0)"),
    ("1.", "Extra data: line 1 column 2 (char 1)"),
    ("1.5e", "Extra data: line 1 column 4 (char 3)"),
    ("nul", "Expecting value: line 1 column 1 (char 0)"),
    ("tru", "Expecting value: line 1 column 1 (char 0)"),
    ("-Infinit", "Expecting value: line 1 column 1 (char 0)"),
    (
        "\u{feff}{}",
        "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
    ),
    (" \u{feff}{}", "Expecting value: line 1 column 2 (char 1)"),
    ("\u{e9}", "Expecting value: line 1 column 1 (char 0)"),
    (
        "[\"\u{e9}\", }",
        "Expecting value: line 1 column 7 (char 6)",
    ),
    (
        "[\"\u{e9}\u{1f600}\",\n \"b\"\n  x]",
        "Expecting ',' delimiter: line 3 column 3 (char 14)",
    ),
    (
        "{\"k\n",
        "Invalid control character at: line 1 column 4 (char 3)",
    ),
    (
        "\n\n[\"a\\x\"]",
        "Invalid \\escape: line 3 column 4 (char 5)",
    ),
    (
        "{\"\u{e9}\": \"\u{1f600}\", \"b\" 2}",
        "Expecting ':' delimiter: line 1 column 16 (char 15)",
    ),
    (
        "[1,\r\n2,\r\n}",
        "Expecting value: line 3 column 1 (char 9)",
    ),
    (
        "\"\\",
        "Unterminated string starting at: line 1 column 1 (char 0)",
    ),
    (
        "{\"a\":\"b\\u00e9",
        "Invalid \\uXXXX escape: line 1 column 9 (char 8)",
    ),
    ("[[[", "Expecting value: line 1 column 4 (char 3)"),
    (
        "{\"a\":{\"b\":[1,{\"c\":}]}}",
        "Expecting value: line 1 column 19 (char 18)",
    ),
    ("NaN x", "Extra data: line 1 column 5 (char 4)"),
    ("[tru]", "Expecting value: line 1 column 2 (char 1)"),
    (
        "\"a\u{0}b\"",
        "Invalid control character at: line 1 column 3 (char 2)",
    ),
    (
        "\"a\u{1f}b\"",
        "Invalid control character at: line 1 column 3 (char 2)",
    ),
    ("\"\u{7f}\" 1", "Extra data: line 1 column 5 (char 4)"),
    (
        "[\"\\ud800\", \"\\udc00\" 1]",
        "Expecting ',' delimiter: line 1 column 21 (char 20)",
    ),
    ("'a'", "Expecting value: line 1 column 1 (char 0)"),
    ("{\"a\":1}}", "Extra data: line 1 column 8 (char 7)"),
    ("\t[1]\n,", "Extra data: line 2 column 1 (char 5)"),
];

#[test]
fn each_refused_document_reads_as_json_loads_words_it() {
    for (document, expected) in DOCUMENTS {
        let error = json::parse(document).expect_err(document);
        assert_eq!(
            json_decode_text(document, &error).as_deref(),
            Some(*expected),
            "{document:?}: {error}"
        );
    }
}

#[test]
fn a_refusal_python_has_no_decode_message_for_gives_none() {
    let deep = "[".repeat(100_000);
    let error = json::parse(&deep).expect_err("nesting past the reader's bound");
    assert_eq!(error.reason(), json::DEPTH_REASON);
    assert_eq!(json_decode_text(&deep, &error), None);
    let long = "1".repeat(100_000);
    let error = json::parse(&long).expect_err("an integer past the reader's bound");
    assert_eq!(error.reason(), json::DIGITS_REASON);
    assert_eq!(json_decode_text(&long, &error), None);
    let error = json::member_spans("[]", 0).expect_err("no object");
    assert_eq!(json_decode_text("[]", &error), None);
}

const CODES: &[(i32, &str, &str)] = &[
    (
        2,
        "FileNotFoundError",
        "[Errno 2] No such file or directory: '/a/b'",
    ),
    (21, "IsADirectoryError", "[Errno 21] Is a directory: '/a/b'"),
    (
        20,
        "NotADirectoryError",
        "[Errno 20] Not a directory: '/a/b'",
    ),
    (
        13,
        "PermissionError",
        "[Errno 13] Permission denied: '/a/b'",
    ),
    (
        1,
        "PermissionError",
        "[Errno 1] Operation not permitted: '/a/b'",
    ),
    (
        40,
        "OSError",
        "[Errno 40] Too many levels of symbolic links: '/a/b'",
    ),
    (36, "OSError", "[Errno 36] File name too long: '/a/b'"),
    (6, "OSError", "[Errno 6] No such device or address: '/a/b'"),
    (17, "FileExistsError", "[Errno 17] File exists: '/a/b'"),
    (22, "OSError", "[Errno 22] Invalid argument: '/a/b'"),
    (5, "OSError", "[Errno 5] Input/output error: '/a/b'"),
    (28, "OSError", "[Errno 28] No space left on device: '/a/b'"),
    (24, "OSError", "[Errno 24] Too many open files: '/a/b'"),
    (
        11,
        "BlockingIOError",
        "[Errno 11] Resource temporarily unavailable: '/a/b'",
    ),
    (
        4,
        "InterruptedError",
        "[Errno 4] Interrupted system call: '/a/b'",
    ),
    (32, "BrokenPipeError", "[Errno 32] Broken pipe: '/a/b'"),
    (
        10,
        "ChildProcessError",
        "[Errno 10] No child processes: '/a/b'",
    ),
    (3, "ProcessLookupError", "[Errno 3] No such process: '/a/b'"),
    (
        110,
        "TimeoutError",
        "[Errno 110] Connection timed out: '/a/b'",
    ),
    (
        111,
        "ConnectionRefusedError",
        "[Errno 111] Connection refused: '/a/b'",
    ),
    (
        104,
        "ConnectionResetError",
        "[Errno 104] Connection reset by peer: '/a/b'",
    ),
    (
        103,
        "ConnectionAbortedError",
        "[Errno 103] Software caused connection abort: '/a/b'",
    ),
    (
        108,
        "BrokenPipeError",
        "[Errno 108] Cannot send after transport endpoint shutdown: '/a/b'",
    ),
    (
        114,
        "BlockingIOError",
        "[Errno 114] Operation already in progress: '/a/b'",
    ),
    (
        115,
        "BlockingIOError",
        "[Errno 115] Operation now in progress: '/a/b'",
    ),
    (9, "OSError", "[Errno 9] Bad file descriptor: '/a/b'"),
    (30, "OSError", "[Errno 30] Read-only file system: '/a/b'"),
    (0, "OSError", "[Errno 0] Success: '/a/b'"),
    (9999, "OSError", "[Errno 9999] Unknown error 9999: '/a/b'"),
    (-1, "OSError", "[Errno -1] Unknown error -1: '/a/b'"),
];

#[test]
fn each_error_number_has_pythons_class_and_words() {
    let name = Text::from("/a/b");
    for (code, class, expected) in CODES {
        assert_eq!(os_error_class(*code), *class, "{code}");
        assert_eq!(os_error_text(*code, Some(&name)), *expected, "{code}");
    }
    assert_eq!(
        os_error_text(libc::ENOENT, None),
        "[Errno 2] No such file or directory"
    );
}

const NAMES: &[(&[u8], &str)] = &[
    (b"a", "[Errno 2] No such file or directory: 'a'"),
    (b"", "[Errno 2] No such file or directory: ''"),
    (b"it's", "[Errno 2] No such file or directory: \"it's\""),
    (
        b"say \"hi\"",
        "[Errno 2] No such file or directory: 'say \"hi\"'",
    ),
    (
        b"both ' and \"",
        "[Errno 2] No such file or directory: 'both \\' and \"'",
    ),
    (b"a\nb", "[Errno 2] No such file or directory: 'a\\nb'"),
    (b"a\\b", "[Errno 2] No such file or directory: 'a\\\\b'"),
    (b"\xc3\xa9", "[Errno 2] No such file or directory: '\u{e9}'"),
    (b"\xff", "[Errno 2] No such file or directory: '\\udcff'"),
    (
        b"tab\there",
        "[Errno 2] No such file or directory: 'tab\\there'",
    ),
    (b"\x7f", "[Errno 2] No such file or directory: '\\x7f'"),
    (
        b"\xe0\xa1\xb0",
        "[Errno 2] No such file or directory: '\\u0870'",
    ),
    (
        b"\xf0\x9f\x98\x80",
        "[Errno 2] No such file or directory: '\u{1f600}'",
    ),
    (b"\xc2\xa0", "[Errno 2] No such file or directory: '\\xa0'"),
    (
        b"\xe2\x80\xa8",
        "[Errno 2] No such file or directory: '\\u2028'",
    ),
];

#[test]
fn a_file_name_reads_as_its_repr() {
    for (name, expected) in NAMES {
        let name = Text::from_os(OsStr::from_bytes(name));
        assert_eq!(os_error_text(libc::ENOENT, Some(&name)), *expected);
    }
}

#[test]
fn a_failed_open_carries_the_number_the_words_are_made_from() {
    let error = std::fs::File::open("/nonexistent/x").expect_err("no such file");
    let code = error.raw_os_error().expect("a system error");
    assert_eq!(os_error_class(code), "FileNotFoundError");
    assert_eq!(
        os_error_text(code, Some(&Text::from("/nonexistent/x"))),
        "[Errno 2] No such file or directory: '/nonexistent/x'"
    );
}

const UNDECODED: &[(&[u8], &str)] = &[
    (b"\x80", "byte 0x80 in position 0: invalid start byte"),
    (b"a\x80b", "byte 0x80 in position 1: invalid start byte"),
    (b"\xff", "byte 0xff in position 0: invalid start byte"),
    (b"\xc0\x80", "byte 0xc0 in position 0: invalid start byte"),
    (b"\xc1\xbf", "byte 0xc1 in position 0: invalid start byte"),
    (b"\xc2", "byte 0xc2 in position 0: unexpected end of data"),
    (b"ab\xc2", "byte 0xc2 in position 2: unexpected end of data"),
    (
        b"\xc2\x20",
        "byte 0xc2 in position 0: invalid continuation byte",
    ),
    (b"\xe0", "byte 0xe0 in position 0: unexpected end of data"),
    (
        b"\xe0\x80",
        "byte 0xe0 in position 0: invalid continuation byte",
    ),
    (
        b"\xe0\x80\x80",
        "byte 0xe0 in position 0: invalid continuation byte",
    ),
    (b"\xe0\xa0", "bytes in position 0-1: unexpected end of data"),
    (
        b"\xe0\xa0\x20",
        "bytes in position 0-1: invalid continuation byte",
    ),
    (b"\xe2\x82", "bytes in position 0-1: unexpected end of data"),
    (
        b"\xe2\x82\x28",
        "bytes in position 0-1: invalid continuation byte",
    ),
    (
        b"\xe2\x28\xa1",
        "byte 0xe2 in position 0: invalid continuation byte",
    ),
    (
        b"\xed\xa0\x80",
        "byte 0xed in position 0: invalid continuation byte",
    ),
    (b"\xed\x9f", "bytes in position 0-1: unexpected end of data"),
    (b"\xef\xbf", "bytes in position 0-1: unexpected end of data"),
    (b"\xf0", "byte 0xf0 in position 0: unexpected end of data"),
    (
        b"\xf0\x80",
        "byte 0xf0 in position 0: invalid continuation byte",
    ),
    (b"\xf0\x90", "bytes in position 0-1: unexpected end of data"),
    (
        b"\xf0\x90\x80",
        "bytes in position 0-2: unexpected end of data",
    ),
    (
        b"\xf0\x90\x80\x20",
        "bytes in position 0-2: invalid continuation byte",
    ),
    (
        b"\xf0\x90\x20",
        "bytes in position 0-1: invalid continuation byte",
    ),
    (
        b"\xf4\x90\x80\x80",
        "byte 0xf4 in position 0: invalid continuation byte",
    ),
    (
        b"\xf4\x8f\xbf",
        "bytes in position 0-2: unexpected end of data",
    ),
    (
        b"\xf5\x80\x80\x80",
        "byte 0xf5 in position 0: invalid start byte",
    ),
    (
        b"\xf8\x88\x80\x80\x80",
        "byte 0xf8 in position 0: invalid start byte",
    ),
    (
        b"ok \xc3\xa9 then \xfe",
        "byte 0xfe in position 11: invalid start byte",
    ),
    (
        b"\xc3\xa9\xc3",
        "byte 0xc3 in position 2: unexpected end of data",
    ),
    (
        b"\n\n\xe9",
        "byte 0xe9 in position 2: unexpected end of data",
    ),
    (
        b"{\"a\": \"\xe9\"}",
        "byte 0xe9 in position 7: invalid continuation byte",
    ),
    (
        b"\xef\xbb\xbf\xff",
        "byte 0xff in position 3: invalid start byte",
    ),
    (
        b"\xf1\x80\x80",
        "bytes in position 0-2: unexpected end of data",
    ),
    (
        b"\xf1\x80\x80\xe0",
        "bytes in position 0-2: invalid continuation byte",
    ),
    (
        b"\xf3\xbf\xbf",
        "bytes in position 0-2: unexpected end of data",
    ),
    (b"\xee\x80", "bytes in position 0-1: unexpected end of data"),
];

#[test]
fn each_undecoded_sequence_reads_as_the_utf_8_codec_words_it() {
    for (bytes, expected) in UNDECODED {
        assert_eq!(
            unicode_decode_text(bytes),
            Some(format!("'utf-8' codec can't decode {expected}")),
            "{bytes:?}"
        );
    }
    for decoded in [&b""[..], b"plain", "\u{e9}\u{1f600}\u{feff}".as_bytes()] {
        assert_eq!(unicode_decode_text(decoded), None, "{decoded:?}");
    }
}
