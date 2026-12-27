use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use super::{NAMED, NESTED, QUOTE, QUOTED, expect_streams, unframed};
use crate::red_green::evidence::{Readings, STREAMS};
use crate::red_green::options::Options;
use crate::red_green::reasons::tests::options;
use crate::text::Text;

const TEST: &str = "storage::device::table_tests::a_poll_reports_each_completion_once";
const EXPECT: &str = "a poll counts that completion as delivered";
const TWO_LINES: &str = "first payload line\nsecond payload line";
const CHILD: &str = "restart::a_child_case";

/// The quoted block of [`CHILD`]'s standard output that holds `lines`.
fn block(lines: &str) -> String {
    format!("{}{CHILD}\n{lines}", QUOTED[0])
}

fn readings(outputs: Vec<(&str, Vec<u8>)>) -> Readings {
    let output = |stream: &str| {
        outputs
            .iter()
            .find(|(name, _)| *name == stream)
            .map(|(_, data)| data.clone())
    };
    Readings {
        artifact: PathBuf::from("/r/a/artifact.json"),
        data: b"{}\n".to_vec(),
        outputs: STREAMS.map(output),
    }
}

fn framed(line: &str) -> (String, String) {
    (format!("{line}\n"), "\0\n".to_owned())
}

fn kept(line: &str) -> (String, String) {
    (format!("{line}\n"), format!("{line}\n"))
}

/// `unframed` preserves the shuffle-seed line so its text remains searchable.
#[test]
fn unframed_replaces_each_framing_and_backtrace_line_with_a_nul() {
    let mut rows: Vec<(String, String)> = [
        "running 1 test".to_owned(),
        "running 12 tests".to_owned(),
        format!("test {TEST} ... FAILED"),
        format!("test {TEST} - should panic ... ok"),
        "FAILED".to_owned(),
        "FAILED (time limit exceeded)".to_owned(),
        "FAILED <0.250s>".to_owned(),
        "FAILED (time limit exceeded) <61.000s>".to_owned(),
        "\u{1b}[31mFAILED\u{1b}(B\u{1b}[m".to_owned(),
        "test result: FAILED. 0 passed; 1 failed".to_owned(),
        "failures:".to_owned(),
        "successes:".to_owned(),
        format!("---- {TEST} stdout ----"),
        format!("---- {TEST} stderr ----"),
        format!("    {TEST}"),
        format!("thread '{TEST}' panicked at src/a.rs:9:5:"),
        format!("thread '{TEST}' (4242) panicked at src/a.rs:9:5:"),
        "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace".to_owned(),
        "note: Some details are omitted, run with `RUST_BACKTRACE=full` for a verbose backtrace."
            .to_owned(),
        "note: panic did not contain expected string".to_owned(),
        "note: expected panic with string value,".to_owned(),
        "      panic message: `\"lost\"`,".to_owned(),
        " expected substring: `\"kept\"`".to_owned(),
        "  found non-string value: 7".to_owned(),
        format!("\u{1c}{TEST}"),
        format!("\u{85}{TEST}"),
        "running \u{661} test".to_owned(),
        format!("\u{3000}{TEST}"),
        format!("test {TEST} ... "),
        format!("test {TEST} - should panic ... "),
        format!("test {TEST} ... ok <0.001s>"),
        format!("test {TEST} ... FAILED <12.250s>"),
        format!("test {TEST} ... FAILED (time limit exceeded)"),
        format!("test {TEST} ... FAILED (time limit exceeded) <61.000s>"),
        format!("test {TEST} ... ignored"),
        format!("test {TEST} ... ignored, a reason the attribute gives"),
        format!("test {TEST} ... ignored, a reason that ends in FAILED"),
        format!("test {TEST} ... \u{1b}[31mFAILED\u{1b}(B\u{1b}[m"),
        format!("test {TEST} ... \u{1b}[32mok\u{1b}(B\u{1b}[m\u{1b}[33m <0.001s>\u{1b}[m"),
        format!("test {TEST} ... bench:          10.00 ns/iter (+/- 1.00)"),
        format!("test {TEST} ... bench:       1,234.50 ns/iter (+/- 12.25) = 512 MB/s"),
        format!("test {TEST} - should panic ... FAILED"),
        format!("test {TEST} ... failures:"),
        format!("test {TEST} ... test result: ok. 1 passed; 0 failed"),
        format!("test {TEST} ... thread '{TEST}' panicked at src/a.rs:9:5:"),
        format!("test {TEST} ...     {TEST}"),
        format!("test {TEST} - should panic ... ---- {TEST} stdout ----"),
    ]
    .iter()
    .map(|line| framed(line))
    .collect();
    rows.extend(
        [
            "running 1 tests (shuffle seed: 7)".to_owned(),
            format!("\u{1c}{TEST}x"),
            format!("test {TEST}x ... ok"),
            "FAILED here".to_owned(),
            "FAILED (time limit exceeded) here".to_owned(),
            "FAILED <0.25s>".to_owned(),
            "ok".to_owned(),
            "left: OK, right: FAILED".to_owned(),
            "error: failures:".to_owned(),
            "x running 1 test".to_owned(),
            "note: test did not panic as expected".to_owned(),
            "thread 'other' panicked at src/a.rs:9:".to_owned(),
            format!("\u{3000}\u{3000}{TEST}x"),
            format!("test {TEST}"),
            format!("test {TEST} ..."),
            format!("test {TEST} - should panic"),
            format!("test {TEST} - should panic ...ok"),
            format!(" test {TEST} ... ok"),
            format!("test  {TEST} ... ok"),
        ]
        .iter()
        .map(|line| kept(line)),
    );
    rows.extend(
        [
            "trace hash differs",
            "ok ",
            "okay",
            "FAILED ",
            "FAILED (time limit exceeded",
            "ignored,",
            "ignored: a reason",
            "bench:",
            "bench: trace hash differs",
            "bench:          10 ns/iter (+/- 1)",
            "ok <0.001s",
            "ok <0.01s>",
            "ok <s>",
            "ok <\u{661}.\u{660}\u{660}\u{661}s>",
            "failures: none",
            "\u{1b}[1mtrace hash differs\u{1b}[m",
            "\u{1b}[31mFAILED\u{1b}[",
        ]
        .iter()
        .flat_map(|rest| {
            ["", " - should panic"].map(|mode| {
                (
                    format!("test {TEST}{mode} ... {rest}\n"),
                    format!("\0{rest}\n"),
                )
            })
        }),
    );
    rows.extend(
        [
            ("trace hash differsFAILED", "trace hash differs"),
            ("trace hash differsok", "trace hash differs"),
            ("a line that ends in ok", "a line that ends in "),
            (" ok", " "),
            ("the test result: ok", "the test result: "),
            ("xFAILED (time limit exceeded)", "x"),
            ("xFAILED <0.250s>", "x"),
            ("xok <12.001s>", "x"),
            ("x bench:          10.00 ns/iter (+/- 1.00)", "x "),
            ("x\u{1b}[31mFAILED\u{1b}(B\u{1b}[m", "x"),
            ("x\u{1b}[1;32mok\u{1b}[0m <0.001s>", "x"),
        ]
        .iter()
        .flat_map(|(rest, kept)| {
            ["\n", "\r\n"].map(|end| {
                (
                    format!("test {TEST} ... {rest}{end}"),
                    format!("\0{kept}\0{end}"),
                )
            })
        }),
    );
    rows.extend([
        (
            format!("running 1 test\r\n{EXPECT}\r\n"),
            format!("\0\n{EXPECT}\r\n"),
        ),
        (
            format!("running 1 test\r\r\n{EXPECT}\r"),
            format!("running 1 test\r\r\n{EXPECT}\r"),
        ),
        (
            format!(
                "test {TEST} ... ok\r\nFAILED\r\n---- {TEST} stdout ----\r\n    {TEST}\r\n\
                 test result: ok. 1 passed\r\n"
            ),
            "\0\n\0\n\0\n\0\n\0\n".to_owned(),
        ),
        (
            "stack backtrace:\n   0: f\n             at a.rs:1\nafter\n   1: g\n".to_owned(),
            "\0\n\0\n\0\nafter\n   1: g\n".to_owned(),
        ),
        (
            "stack backtrace:\r\n   0: f\r\nafter\r\n".to_owned(),
            "\0\n\0\nafter\r\n".to_owned(),
        ),
        (
            "stack backtrace: tail\n   0: f\npayload\n".to_owned(),
            "\0\n\0\npayload\n".to_owned(),
        ),
        (
            "stack backtrace:\n\tpayload line\n".to_owned(),
            "\0\n\tpayload line\n".to_owned(),
        ),
        (format!("failures:\n{EXPECT}"), format!("\0\n{EXPECT}")),
        (
            format!("x\n{TWO_LINES}\ny\n"),
            format!("x\n{TWO_LINES}\ny\n"),
        ),
        (
            "first payload line\nfailures:\nsecond payload line\n".to_owned(),
            "first payload line\n\0\nsecond payload line\n".to_owned(),
        ),
        (
            format!("| running 1 test\n| {EXPECT}\n| test result: FAILED. 0 passed; 1 failed\n"),
            format!("| running 1 test\n| {EXPECT}\n| test result: FAILED. 0 passed; 1 failed\n"),
        ),
        (
            block(&format!(
                "| running 1 test\n| {EXPECT}\n| test result: FAILED. 0 passed; 1 failed\n"
            )),
            format!("\0\n\0\n{EXPECT}\n\0\n\0\n"),
        ),
        (
            block(&format!(
                "| test {CHILD} ... FAILED\n| ---- {CHILD} stdout ----\n|     {CHILD}\n\
                 | thread '{CHILD}' (7) panicked at src/a.rs:9:5:\n| {EXPECT}"
            )),
            format!("\0\n\0\n\0\n\0\n\0\n{EXPECT}"),
        ),
        (
            block(&format!(
                "| test {TEST} ... FAILED\n| ---- {TEST} stdout ----\n|     {TEST}\n"
            )),
            format!("\0\ntest {TEST} ... FAILED\n---- {TEST} stdout ----\n    {TEST}\n\0\n"),
        ),
        (
            format!("test {CHILD} ... FAILED\n    {CHILD}\n"),
            format!("test {CHILD} ... FAILED\n    {CHILD}\n"),
        ),
        (
            format!(
                "{}{CHILD}\n| first payload line\n{}{CHILD}\n| second payload line\n",
                QUOTED[0], QUOTED[1]
            ),
            "\0\nfirst payload line\n\0\n\0\nsecond payload line\n\0\n".to_owned(),
        ),
        (
            block("| a\u{b}| b\r\n| c\r| d\u{2028}| \n| x\u{85}| test result: ok\n"),
            "\0\na\u{b}b\r\nc\rd\u{2028}\nx\u{85}test result: ok\n\0\n".to_owned(),
        ),
        (
            block("| a\u{b}b\n| c\n"),
            "\0\n\0\n| a\u{b}b\n| c\n".to_owned(),
        ),
        (block("| a\u{b}\n"), "\0\n\0\n| a\u{b}\n".to_owned()),
        (block("| a\r\r\n"), "\0\n\0\n| a\r\r\n".to_owned()),
        (
            block("| a\u{b}\u{b}| b\n"),
            "\0\n\0\n| a\u{b}\u{b}| b\n".to_owned(),
        ),
        (block("\u{b}| a\n"), "\0\n\0\n\u{b}| a\n".to_owned()),
        (
            block("| a\r| \r\n| \n|\n| b\n"),
            "\0\na\r\r\n\n\0\n|\n| b\n".to_owned(),
        ),
        (
            block("| first payload line\nsecond payload line\n| failures:\n"),
            "\0\nfirst payload line\n\0\nsecond payload line\n| failures:\n".to_owned(),
        ),
        (
            format!(
                "stack backtrace:\n   0: f\n{}|    1: g\n| stack backtrace:\n|    0: h\n   1: i\n",
                block("")
            ),
            "\0\n\0\n\0\n   1: g\n\0\n\0\n\0\n   1: i\n".to_owned(),
        ),
        (
            format!("{}{CHILD}\r\n| failures:\r\n| x\r\n", QUOTED[1]),
            "\0\n\0\nx\r\n\0\n".to_owned(),
        ),
        (
            format!(
                "{}\n| failures:\nquoted stdin of {CHILD}\n| failures:\n {}{CHILD}\n| failures:\n",
                QUOTED[0], QUOTED[0]
            ),
            format!(
                "{}\n| failures:\nquoted stdin of {CHILD}\n| failures:\n {}{CHILD}\n| failures:\n",
                QUOTED[0], QUOTED[0]
            ),
        ),
        (
            block(&format!(
                "| {}a::b\n| | test a::b ... ok\n| test a::b ... ok\n",
                QUOTED[0]
            )),
            "\0\n\0\n\0\n\0\ntest a::b ... ok\n\0\n".to_owned(),
        ),
        (
            block(&format!(
                "| {}a::b\n| | running 1 test\n| | {EXPECT}\n| | test a::b ... FAILED\n\
                 | | test {CHILD} ... FAILED\n| | test result: FAILED. 0 passed; 1 failed\n\
                 | {}a::b\n| | x\n| | | y\n| after\n",
                QUOTED[0], QUOTED[1]
            )),
            format!(
                "\0\n\0\n\0\n{EXPECT}\n\0\ntest {CHILD} ... FAILED\n\0\n\0\n\0\nx\n| y\n\0\nafter\n\0\n"
            ),
        ),
        (
            block(&format!("| {}a::b\n| | x\ny\n", QUOTED[0])),
            "\0\n\0\nx\n\0\n\0\ny\n".to_owned(),
        ),
        (
            block(&format!(
                "| {}a::b\n| | stack backtrace:\n| |    0: f\n|    1: g\n",
                QUOTED[0]
            )),
            "\0\n\0\n\0\n\0\n\0\n   1: g\n\0\n".to_owned(),
        ),
        (
            block(&format!(
                "| {}a::b\n| | a\u{b}| | b\r\n| | c\u{b}| d\n",
                QUOTED[0]
            )),
            "\0\n\0\na\u{b}b\r\n\0\n| c\u{b}d\n\0\n".to_owned(),
        ),
        (
            block(&format!(
                "| test {CHILD} ... {EXPECT}\n| test {TEST} ... {EXPECT}\n"
            )),
            format!("\0\n\0{EXPECT}\ntest {TEST} ... {EXPECT}\n\0\n"),
        ),
        (
            format!("test {TEST} ... \r\ntest {TEST} ... {EXPECT}\r\n"),
            format!("\0\n\0{EXPECT}\r\n"),
        ),
        (
            format!("test {TEST} ... stack backtrace:\n   0: f\nafter\n"),
            "\0\n\0\nafter\n".to_owned(),
        ),
        (
            format!("stack backtrace:\n   0: f\ntest {TEST} ...    1: g\n   2: h\n"),
            "\0\n\0\n\0   1: g\n   2: h\n".to_owned(),
        ),
        (
            block(&format!(
                "| {}worker\u{b}| trace hash differs\n| | x\n",
                QUOTED[0]
            )),
            format!(
                "\0\n{}worker\u{b}trace hash differs\n| x\n\0\n",
                QUOTED[0]
            ),
        ),
        (
            format!("{}a\u{2028}b\n| x\n{}a\r\r\n| y\n", QUOTED[0], QUOTED[1]),
            format!("{}a\u{2028}b\n| x\n{}a\r\r\n| y\n", QUOTED[0], QUOTED[1]),
        ),
        (
            format!(
                "test {TEST} ... {}a::b\n| x\n| test a::b ... ok\n| test result: ok\nafter\n",
                QUOTED[1]
            ),
            "\0\nx\n\0\n\0\n\0\nafter\n".to_owned(),
        ),
        (
            block(&format!(
                "| test {CHILD} ... {}a::b\n| | x\n| | test result: ok\n| y\n",
                QUOTED[0]
            )),
            "\0\n\0\nx\n\0\n\0\ny\n\0\n".to_owned(),
        ),
    ]);
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    let bytes = |data: &[u8]| Text::from_os(OsStr::from_bytes(data));
    let invalid = unframed(b"a\xff\n\xc3\nfailures:\n", &Text::from(TEST), STREAMS[0]);
    assert_eq!(
        invalid,
        bytes(b"a\xff\n\xc3\n\0\n"),
        "bytes outside UTF-8 stand as they are"
    );
    for end in ["\n", "\r\n"] {
        let later = unframed(
            format!("test {TEST} ... first{end}secondFAILED{end}").as_bytes(),
            &Text::from(TEST),
            STREAMS[0],
        );
        assert_eq!(
            later,
            Text::from(format!("\0first{end}secondFAILED{end}")),
            "an outcome appended to a later line of the print behind an opening stays in that line"
        );
    }
    let test = bytes(b"t\xff");
    let framed = unframed(
        b"---- t\xff stdout ----\n---- t\xfe stdout ----\n",
        &test,
        STREAMS[0],
    );
    assert_eq!(
        framed,
        bytes(b"\0\n---- t\xfe stdout ----\n"),
        "a test ID outside UTF-8 frames its own lines"
    );
    let any = unframed(
        b"test t\xff ... \xff lost\ntest t\xff ... ok\n\xff t\xff\n",
        &test,
        STREAMS[0],
    );
    assert_eq!(
        any,
        bytes(b"\0\xff lost\n\0\n\xff t\xff\n"),
        "a byte outside UTF-8 stands behind an opening and is no white space ahead of the ID"
    );
    let summarized = unframed(
        b"test result: child ... trace hash differs\ntest result: FAILED. 0 passed; 1 failed\n",
        &Text::from("result: child"),
        STREAMS[0],
    );
    assert_eq!(
        summarized,
        Text::from("\0trace hash differs\n\0\n"),
        "an opening for an ID that begins as a summary line does"
    );
    let summary = unframed(
        b"test result: \xff\nthread '\xff' panicked at \xff:1:2:\nnote: run with \xff\n",
        &test,
        STREAMS[0],
    );
    assert_eq!(
        summary,
        Text::from("\0\n\0\n\0\n"),
        "a byte outside UTF-8 stands under `.` of a shape"
    );
    let reason = unframed(
        b"test t\xff ... ignored, \xff\ntest t\xff ... ignored, caf\xc3\xa9\n",
        &test,
        STREAMS[0],
    );
    assert_eq!(
        reason,
        bytes(b"\0ignored, \xff\n\0\n"),
        "an ignore reason is text in UTF-8"
    );
    let quoted = unframed(
        b"quoted stdout of t\xff\n| ---- t\xff stdout ----\n| ---- t\xfe stdout ----\n| \xff",
        &Text::from(TEST),
        STREAMS[0],
    );
    assert_eq!(
        quoted,
        bytes(b"\0\n\0\n---- t\xfe stdout ----\n\xff"),
        "a header names a test ID outside UTF-8"
    );
    let dotted = unframed(
        b"---- a.b stdout ----\n---- axb stdout ----\n",
        &Text::from("a.b"),
        STREAMS[0],
    );
    assert_eq!(
        dotted,
        Text::from("\0\n---- axb stdout ----\n"),
        "a dot of the test ID stands for itself"
    );
}

/// The reset that libtest writes behind a colored word ends in SI on a terminal whose `sgr0` is
/// `ESC [ m SI`.
#[test]
fn an_outcome_reads_the_same_with_a_reset_that_ends_in_si() {
    let rows = [
        (
            "\u{1b}[31mFAILED\u{1b}[m\u{f}\n".to_owned(),
            "\0\n".to_owned(),
        ),
        (
            format!("test {TEST} ... \u{1b}[31mFAILED\u{1b}[m\u{f}\n"),
            "\0\n".to_owned(),
        ),
        (
            format!("test {TEST} ... \u{1b}[32mok\u{1b}[m\u{f}\u{1b}[33m <0.001s>\u{1b}[m\u{f}\n"),
            "\0\n".to_owned(),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[31mFAILED\u{1b}[m\u{f}\n"),
            format!("\0{EXPECT}\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{f}\n"),
            format!("\0{EXPECT}\u{f}\n"),
        ),
        (
            format!("test {TEST} ... payload\n\u{1b}[31mFAILED\u{1b}[m\u{f}\n"),
            "\0payload\n\0\n".to_owned(),
        ),
        (
            block(&format!(
                "| test {CHILD} ... \u{1b}[31mFAILED\u{1b}[m\u{f}\n"
            )),
            "\0\n\0\n\0\n".to_owned(),
        ),
        (
            format!("test {TEST} ... FAILED\u{f}\n"),
            "\0FAILED\u{f}\n".to_owned(),
        ),
        kept("FAILED\u{f}"),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
}

/// libtest colors the word `bench` alone, so its reset stands between that word and the colon.
#[test]
fn a_colored_benchmark_record_is_an_outcome() {
    let xterm = "\u{1b}[36mbench\u{1b}(B\u{1b}[m:          10.00 ns/iter (+/- 1.00)";
    let screen = "\u{1b}[36mbench\u{1b}[m\u{f}:       1,234.50 ns/iter (+/- 12.25) = 512 MB/s";
    let near = "\u{1b}[36mbench\u{1b}(B\u{1b}[m trace hash differs";
    let rows = [
        framed(&format!("test {TEST} ... {xterm}")),
        framed(&format!("test {TEST} ... {screen}")),
        (
            format!("test {TEST} ... {EXPECT}{xterm}\n"),
            format!("\0{EXPECT}\0\n"),
        ),
        (format!("test {TEST} ... {near}\n"), format!("\0{near}\n")),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
}

/// `written` uses a minimum field width of 14 for the right-aligned median.
#[test]
fn a_benchmark_record_and_a_time_hold_the_numbers_libtest_writes() {
    let written = [
        "bench:           0.25 ns/iter (+/- 0.01)",
        "bench:          10.00 ns/iter (+/- 1.00)",
        "bench:         999.99 ns/iter (+/- 0.00)",
        "bench:        1000.00 ns/iter (+/- 0.00)",
        "bench:       1,234.50 ns/iter (+/- 12.25) = 512 MB/s",
        "bench:      1,1000.00 ns/iter (+/- 0.00)",
        "bench:  12,345,678.90 ns/iter (+/- 1,234,567.89)",
        "bench: 123,456,789.00 ns/iter (+/- 0.00)",
        "bench: 1,234,567,890.12 ns/iter (+/- 0.00)",
        "bench: 1234,567,890,123.45 ns/iter (+/- 0.00) = 3 MB/s",
        "bench:       1,000.00 ns/iter (+/- 1,000,000.00)",
        "bench:           0.00 ns/iter (+/- 0.00)",
    ];
    let other = [
        "bench:        1,,2.00 ns/iter (+/- 1.00)",
        "bench:        12,3.45 ns/iter (+/- 1.00)",
        "bench:        0012.00 ns/iter (+/- 1.00)",
        "bench:        1234.50 ns/iter (+/- 1.00)",
        "bench:       0,234.50 ns/iter (+/- 1.00)",
        "bench:      1,2345.00 ns/iter (+/- 1.00)",
        "bench:      1,1000.50 ns/iter (+/- 1.00)",
        "bench:          10.00 ns/iter (+/- 1,,2.00)",
        "bench:          10.00 ns/iter (+/- 01.00)",
        "bench:          10.00 ns/iter (+/- 1.00) = 0 MB/s",
        "bench:          10.00 ns/iter (+/- 1.00) = 012 MB/s",
        "bench: 10.00 ns/iter (+/- 1.00)",
        "bench:           10.00 ns/iter (+/- 1.00)",
        "bench:  1,234,567,890.12 ns/iter (+/- 0.00)",
    ];
    let read = |output: String| unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
    for record in written {
        let whole = read(format!("test {TEST} ... {record}\n"));
        assert_eq!(whole, Text::from("\0\n"), "{record:?}");
        let appended = read(format!("test {TEST} ... {EXPECT}{record}\n"));
        assert_eq!(
            appended,
            Text::from(format!("\0{EXPECT}\0\n")),
            "{record:?}"
        );
    }
    for record in other {
        let whole = read(format!("test {TEST} ... {record}\n"));
        assert_eq!(whole, Text::from(format!("\0{record}\n")), "{record:?}");
        let behind = read(format!("test {TEST} ... bad metric {record}\n"));
        assert_eq!(
            behind,
            Text::from(format!("\0bad metric {record}\n")),
            "{record:?}"
        );
    }
    for clock in ["FAILED <000.250s>", "ok <01.000s>", "ok <00.001s>"] {
        let whole = read(format!("test {TEST} ... {clock}\n"));
        assert_eq!(whole, Text::from(format!("\0{clock}\n")), "{clock:?}");
        let behind = read(format!("test {TEST} ... bad clock {clock}\n"));
        assert_eq!(
            behind,
            Text::from(format!("\0bad clock {clock}\n")),
            "{clock:?}"
        );
    }
    let alone = read("FAILED <000.250s>\nFAILED <10.250s>\n".to_owned());
    assert_eq!(alone, Text::from("FAILED <000.250s>\n\0\n"));
}

/// libtest prefixes a colored outcome with one color selection, so a reset preceding an outcome
/// is the test's own text.
#[test]
fn a_reset_ahead_of_an_appended_outcome_stays_text() {
    let colored = "\u{1b}[31mFAILED\u{1b}(B\u{1b}[m";
    let rows = [
        (
            format!("test {TEST} ... \u{1b}[1mtrace hash differs\u{1b}[0mFAILED\n"),
            "\0\u{1b}[1mtrace hash differs\u{1b}[0m\0\n".to_owned(),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}(B\u{1b}[mFAILED\n"),
            format!("\0{EXPECT}\u{1b}(B\u{1b}[m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[m\u{f}ok <0.001s>\n"),
            format!("\0{EXPECT}\u{1b}[m\u{f}\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[0mbench:          10.00 ns/iter (+/- 1.00)\n"),
            format!("\0{EXPECT}\u{1b}[0m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[0m{colored}\n"),
            format!("\0{EXPECT}\u{1b}[0m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[1m{colored}\n"),
            format!("\0{EXPECT}\u{1b}[1m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}{colored}\n"),
            format!("\0{EXPECT}\0\n"),
        ),
        (
            format!("test {TEST} ... \u{1b}[0mFAILED\n"),
            "\0\u{1b}[0m\0\n".to_owned(),
        ),
        kept("\u{1b}[0mFAILED"),
        kept("\u{1b}(B\u{1b}[mFAILED (time limit exceeded) <61.000s>"),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
}

/// libtest heads its list of the tests that ran past their time limit with
/// `failures (time limit exceeded):`.
#[test]
fn the_heading_of_the_timed_failures_is_framing() {
    let rows = [
        framed("failures (time limit exceeded):"),
        framed(&format!("test {TEST} ... failures (time limit exceeded):")),
        kept("failures (time limit exceeded)"),
        kept("failures (time limit exceeded): none"),
        kept("failures  (time limit exceeded):"),
        kept("successes (time limit exceeded):"),
        (
            block("| failures (time limit exceeded):\n| x\n"),
            "\0\n\0\nx\n\0\n".to_owned(),
        ),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    let report = |test: &str| {
        format!(
            "\nrunning 1 test\ntest {test} ... FAILED (time limit exceeded) <0.005s>\n\n\
             failures (time limit exceeded):\n\n---- {test} stdout ----\nready\n\n\n\
             failures (time limit exceeded):\n    {test}\n\n\
             test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; \
             finished in 0.01s\n\n"
        )
    };
    let read = "\n\0\n\0\n\n\0\n\n\0\nready\n\n\n\0\n\0\n\n\0\n\n";
    let raw = unframed(report(TEST).as_bytes(), &Text::from(TEST), STREAMS[0]);
    assert_eq!(raw, Text::from(read), "the report of a timed failure");
    let child = report(CHILD);
    let lines: String = child[..child.len() - 1]
        .split('\n')
        .map(|line| format!("{QUOTE}{line}\n"))
        .collect();
    let quoted = unframed(
        format!("{}\n", block(&lines)).as_bytes(),
        &Text::from(TEST),
        STREAMS[0],
    );
    assert_eq!(
        quoted,
        Text::from(format!("\0\n{read}\0\n\n")),
        "the quoted report of a timed failure"
    );
}

/// When the header's test ID is [`NAMED`] bytes long, `unframed` preserves the quoted `EXPECT`
/// line. At `NAMED + 1` bytes, `unframed` replaces each quoted line in the block with a NUL.
#[test]
fn a_block_of_a_test_id_past_the_bound_keeps_no_line() {
    let lines = format!("| {EXPECT}\n| failures:\n| \n");
    for (length, kept) in [(NAMED, EXPECT), (NAMED + 1, "\0")] {
        let long = "m".repeat(length);
        let output = format!("{}{long}\n| test {long} ... ok\n{lines}{EXPECT}", QUOTED[0]);
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        let blank = if length > NAMED { "\0" } else { "" };
        assert_eq!(
            found,
            Text::from(format!("\0\n\0\n{kept}\n\0\n{blank}\n\0\n{EXPECT}")),
            "{length}"
        );
    }
    assert_eq!(
        (NAMED, NESTED),
        (4096, 8),
        "the bounds the help text states"
    );
    let long = "\u{e9}".repeat(NAMED / 2 + 1);
    assert_eq!(long.len(), 4098, "the bound counts bytes");
    let inside = format!(
        "{}{long}\n| {}a::b\n| | {EXPECT}\n{EXPECT}",
        QUOTED[0], QUOTED[0]
    );
    assert_eq!(
        unframed(inside.as_bytes(), &Text::from(TEST), STREAMS[0]),
        Text::from(format!("\0\n\0\n\0\n\0\n{EXPECT}")),
        "a header inside a block past the bound opens no block"
    );
    let nested = block(&format!(
        "| {}{long}\n| | {EXPECT}\n| {EXPECT}\n",
        QUOTED[1]
    ));
    assert_eq!(
        unframed(nested.as_bytes(), &Text::from(TEST), STREAMS[0]),
        Text::from(format!("\0\n\0\n\0\n\0\n{EXPECT}\n\0\n")),
        "a header past the bound inside a block"
    );
}

/// When a header opens a block inside [`NESTED`] open blocks, `unframed` replaces each quoted line
/// of the new block with a NUL, including nested headers.
#[test]
fn a_block_inside_the_most_open_blocks_keeps_no_line() {
    let mut output = String::new();
    for level in 0..=NESTED {
        output.push_str(&format!("{}{}t{level}\n", QUOTE.repeat(level), QUOTED[0]));
    }
    let (inner, outer) = (QUOTE.repeat(NESTED + 1), QUOTE.repeat(NESTED));
    output.push_str(&format!(
        "{inner}{EXPECT}\n{inner}{}a::b\n{inner}{QUOTE}{EXPECT}\n{outer}{EXPECT}\n{EXPECT}",
        QUOTED[0]
    ));
    let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
    let expected = format!(
        "{}{EXPECT}\n{}{EXPECT}",
        "\0\n".repeat(NESTED + 5),
        "\0\n".repeat(NESTED)
    );
    assert_eq!(found, Text::from(expected));
}

/// The one-second budget of thread CPU time covers the entire `unframed` call with a
/// [`NAMED`]-byte test ID of white space ending in `x`. Both quoted payloads begin with 256 KiB
/// of spaces; the second appends the test ID.
#[test]
fn a_header_s_test_id_of_white_space_costs_a_long_line_no_more_than_its_bytes() {
    let test = format!("{}x", " ".repeat(NAMED - 1));
    let spaces = " ".repeat(256 * 1024);
    let output = format!("{}{test}\n| {spaces}\n| {spaces}{test}\n", QUOTED[0]);
    let (found, spent) = crate::json::tests::with_cpu_time(|| {
        unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0])
    });
    assert_eq!(found, Text::from(format!("\0\n{spaces}\n\0\n\0\n")));
    assert!(
        spent < std::time::Duration::from_secs(1),
        "the two lines took {spent:?} of the thread's CPU time"
    );
}

/// A test ID of 120,000 bytes frames its own lines.
#[test]
fn a_test_id_of_120_000_bytes_frames_its_lines() {
    let long = "m".repeat(120_000);
    let output = format!("---- {long} stdout ----\n{EXPECT}\ntest {long} ... FAILED\n");
    let found = unframed(output.as_bytes(), &Text::from(long.as_str()), STREAMS[0]);
    assert_eq!(found, Text::from(format!("\0\n{EXPECT}\n\0\n")));
    let outputs = vec![("stdout", output.into_bytes()), ("stderr", Vec::new())];
    assert_eq!(
        expect_streams(&readings(outputs), &options(&long, EXPECT)),
        ["stdout"]
    );
}

/// The search compares code points: an expected text that ends inside a UTF-8 sequence of the output
/// misses it, and a byte outside UTF-8 matches the same byte. An expected text that holds a NUL matches
/// the NUL a framing line leaves.
#[test]
fn expect_streams_lists_the_streams_whose_kept_lines_hold_the_text() {
    let stdout = |data: &str| vec![("stdout", data.as_bytes().to_vec()), ("stderr", Vec::new())];
    let opened = format!("... {EXPECT}");
    type Row<'a> = (&'a str, Vec<(&'a str, Vec<u8>)>, &'a [u8], &'a [&'a str]);
    let rows: Vec<Row> = vec![
        (
            "standard output alone",
            stdout(EXPECT),
            EXPECT.as_bytes(),
            &["stdout"],
        ),
        (
            "standard error alone",
            vec![
                ("stdout", Vec::new()),
                ("stderr", format!("x\n{EXPECT}\n").into_bytes()),
            ],
            EXPECT.as_bytes(),
            &["stderr"],
        ),
        (
            "both streams",
            vec![("stdout", EXPECT.into()), ("stderr", EXPECT.into())],
            EXPECT.as_bytes(),
            &["stdout", "stderr"],
        ),
        ("neither stream", stdout("failures:\n"), b"failures:", &[]),
        (
            "inside a framing line alone",
            stdout(&format!("---- {TEST} stdout ----\n")),
            b"stdout",
            &[],
        ),
        (
            "two lines across kept lines",
            stdout(TWO_LINES),
            TWO_LINES.as_bytes(),
            &["stdout"],
        ),
        (
            "two lines across a framing line",
            stdout("first payload line\nFAILED\nsecond payload line\n"),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "a quoted summary line",
            stdout(&block(
                "| test result: FAILED. 0 passed; 1 failed; 0 ignored\n",
            )),
            b"test result: FAILED",
            &[],
        ),
        (
            "a summary line behind the prefix outside a block",
            stdout("| test result: FAILED. 0 passed; 1 failed; 0 ignored\n"),
            b"| test result: FAILED",
            &["stdout"],
        ),
        (
            "the quoted test's own result line",
            stdout(&block(&format!("| test {CHILD} ... FAILED\n"))),
            b"a_child_case ... FAILED",
            &[],
        ),
        (
            "the quoted test's own panic header",
            stdout(&block(&format!(
                "| thread '{CHILD}' (7) panicked at src/a.rs:9:5:\n"
            ))),
            b"a_child_case",
            &[],
        ),
        (
            "two lines across quoted lines",
            stdout(&block("| first payload line\n| second payload line\n")),
            TWO_LINES.as_bytes(),
            &["stdout"],
        ),
        (
            "two lines across a quoted framing line",
            stdout(&block(
                "| first payload line\n| failures:\n| second payload line\n",
            )),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "two lines across two blocks",
            stdout(&format!(
                "{}{CHILD}\n| first payload line\n{}{CHILD}\n| second payload line\n",
                QUOTED[0], QUOTED[1]
            )),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "two lines across the end of a block",
            stdout(&block("| first payload line\nsecond payload line\n")),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "a header and the line behind it",
            stdout(&block("| first payload line\n")),
            b"a_child_case\nfirst payload line",
            &[],
        ),
        (
            "a quoted line with its prefix",
            stdout(&block("| first payload line\n")),
            b"| first payload line",
            &[],
        ),
        (
            "a text across a break the quoted test printed",
            stdout(&block("| first payload line\u{b}| second payload line\n")),
            "first payload line\u{b}second payload line".as_bytes(),
            &["stdout"],
        ),
        (
            "a nested block's summary line",
            stdout(&block(&format!(
                "| {}a::b\n| | test result: FAILED. 0 passed; 1 failed; 0 ignored\n",
                QUOTED[0]
            ))),
            b"test result: FAILED",
            &[],
        ),
        (
            "a nested block's result line of its own test",
            stdout(&block(&format!(
                "| {}a::b\n| | test a::b ... FAILED\n",
                QUOTED[0]
            ))),
            b"a::b ... FAILED",
            &[],
        ),
        (
            "a nested block's header",
            stdout(&block(&format!("| {}a::b\n| | x\n", QUOTED[0]))),
            b"of a::b",
            &[],
        ),
        (
            "two lines across quoted lines of a nested block",
            stdout(&block(&format!(
                "| {}a::b\n| | first payload line\n| | second payload line\n",
                QUOTED[0]
            ))),
            TWO_LINES.as_bytes(),
            &["stdout"],
        ),
        (
            "two lines across the end of a nested block",
            stdout(&block(&format!(
                "| {}a::b\n| | first payload line\n| second payload line\n",
                QUOTED[0]
            ))),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "a text behind the opening of the test's result line",
            stdout(&format!("test {TEST} ... {EXPECT}\nFAILED\n")),
            EXPECT.as_bytes(),
            &["stdout"],
        ),
        (
            "a text behind the opening of the quoted test's result line",
            stdout(&block(&format!("| test {CHILD} ... {EXPECT}\n| FAILED\n"))),
            EXPECT.as_bytes(),
            &["stdout"],
        ),
        (
            "the opening of a result line with the text behind it",
            stdout(&format!("test {TEST} ... {EXPECT}\n")),
            opened.as_bytes(),
            &[],
        ),
        (
            "two lines across the opening of a result line",
            stdout(&format!(
                "first payload line\ntest {TEST} ... second payload line\n"
            )),
            TWO_LINES.as_bytes(),
            &[],
        ),
        (
            "the outcome libtest appends to a text behind the opening",
            stdout(&format!("test {TEST} ... {EXPECT}FAILED\n")),
            b"FAILED",
            &[],
        ),
        (
            "a text behind the opening ahead of an appended outcome",
            stdout(&format!("test {TEST} ... {EXPECT}FAILED\n")),
            EXPECT.as_bytes(),
            &["stdout"],
        ),
        (
            "the outcome libtest appends to a later line of the print behind the opening",
            stdout(&format!("test {TEST} ... first\nsecondFAILED\n")),
            b"FAILED",
            &["stdout"],
        ),
        (
            "the summary of a block whose header stands behind the opening",
            stdout(&format!(
                "test {TEST} ... {}a::b\n| test result: FAILED. 0 passed; 1 failed\n",
                QUOTED[0]
            )),
            b"test result: FAILED",
            &[],
        ),
        (
            "the outcome behind the opening of a result line",
            stdout(&format!("test {TEST} ... ok\n")),
            b"ok",
            &[],
        ),
        (
            "the code points before a non-ASCII one",
            stdout("caf\u{e9}"),
            b"caf",
            &["stdout"],
        ),
        (
            "part of a UTF-8 sequence",
            stdout("caf\u{e9}"),
            b"caf\xc3",
            &[],
        ),
        (
            "a byte outside UTF-8",
            vec![("stdout", b"x\xffy\n".to_vec()), ("stderr", Vec::new())],
            b"\xff",
            &["stdout"],
        ),
        ("an empty text", stdout("x"), b"", &["stdout", "stderr"]),
        (
            "a NUL for the text over a framing line",
            stdout("FAILED\n"),
            b"\0",
            &["stdout"],
        ),
    ];
    for (name, outputs, expect, expected) in rows {
        assert_eq!(
            expect_streams(
                &readings(outputs),
                &Options {
                    expect: Text::from_os(OsStr::from_bytes(expect)),
                    ..options(TEST, "")
                }
            ),
            expected,
            "{name}"
        );
    }
}

/// libtest wraps a colored word in a color selection and a reset, so a sequence ahead of a word
/// with no sequence behind the word is the test's text.
#[test]
fn a_sequence_ahead_of_an_outcome_with_none_behind_the_word_stays_text() {
    let samples = "bench:          10.00 ns/iter (+/- 1.00)";
    let mut rows = Vec::new();
    for own in [
        "\u{1b}[39m",
        "\u{1b}[0;10m",
        "\u{1b}[39;49m",
        "\u{1b}[22m",
        "\u{1b}[31m",
    ] {
        rows.extend([
            (
                format!("test {TEST} ... trace hash differs{own}FAILED\n"),
                format!("\0trace hash differs{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {own}FAILED\n"),
                format!("\0{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {EXPECT}{own}FAILED (time limit exceeded)\n"),
                format!("\0{EXPECT}{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {EXPECT}{own}ok <0.001s>\n"),
                format!("\0{EXPECT}{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {EXPECT}{own}FAILED <0.250s>\u{1b}[m\n"),
                format!("\0{EXPECT}{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {EXPECT}{own}{samples}\n"),
                format!("\0{EXPECT}{own}\0\n"),
            ),
            (
                format!("test {TEST} ... {own}ignored\n"),
                format!("\0{own}ignored\n"),
            ),
            kept(&format!("{own}FAILED")),
            kept(&format!("{own}FAILED (time limit exceeded) <61.000s>")),
        ]);
    }
    rows.extend([
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[39mFAILED\u{1b}[m\n"),
            format!("\0{EXPECT}\u{1b}[39m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[39;49mFAILED\u{1b}[m\u{f}$<2>\n"),
            format!("\0{EXPECT}\u{1b}[39;49m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[0;49mok\u{1b}[m\n"),
            format!("\0{EXPECT}\u{1b}[0;49m\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[1;39mFAILED\u{1b}[m\n"),
            format!("\0{EXPECT}\0\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}\u{1b}[32mok\u{1b}[0;10m\n"),
            format!("\0{EXPECT}\0\n"),
        ),
        framed(&format!(
            "test {TEST} ... \u{1b}[33mignored, a reason\u{1b}(B\u{1b}[m"
        )),
        framed("\u{1b}[31mFAILED\u{1b}[0;10m <0.250s>"),
    ]);
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    let least = unframed(
        b"test t ... trace hash differs\x1b[39mFAILED\n",
        &Text::from("t"),
        STREAMS[0],
    );
    assert_eq!(least, Text::from("\0trace hash differs\u{1b}[39m\0\n"));
}

/// libtest writes its reset between a colored `bench` and the colon, so a color selection or two
/// resets between them leave the line as the test's text.
#[test]
fn the_reset_alone_stands_between_a_colored_bench_and_its_colon() {
    let samples = ":          10.00 ns/iter (+/- 1.00)";
    let mut rows = Vec::new();
    for reset in [
        "\u{1b}[m",
        "\u{1b}[0m",
        "\u{1b}[m\u{f}",
        "\u{1b}[0m\u{f}",
        "\u{1b}(B\u{1b}[m",
        "\u{1b}[m\u{1b}(B",
        "\u{1b}[0;10m",
    ] {
        rows.extend([
            framed(&format!("test {TEST} ... \u{1b}[36mbench{reset}{samples}")),
            framed(&format!("test {TEST} ... bench{reset}{samples}")),
            (
                format!("test {TEST} ... {EXPECT}\u{1b}[36mbench{reset}{samples}\n"),
                format!("\0{EXPECT}\0\n"),
            ),
        ]);
    }
    for other in [
        "\u{1b}[31m",
        "\u{1b}[0;31m",
        "\u{1b}[31m\u{1b}[m",
        "\u{1b}[m\u{1b}[m",
        "\u{1b}(B",
        "\u{1b}[0;10m\u{f}",
        "\u{1b}[39;49m",
    ] {
        let record = format!("bench{other}{samples}");
        rows.extend([
            (
                format!("test {TEST} ... x {record}\n"),
                format!("\0x {record}\n"),
            ),
            (
                format!("test {TEST} ... \u{1b}[36m{record}\n"),
                format!("\0\u{1b}[36m{record}\n"),
            ),
        ]);
    }
    rows.push((
        format!("test {TEST} ... \u{1b}[36mbench{samples}\n"),
        "\0\u{1b}[36m\0\n".to_owned(),
    ));
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    let least = unframed(
        b"test t ... x bench\x1b[31m:          10.00 ns/iter (+/- 1.00)\n",
        &Text::from("t"),
        STREAMS[0],
    );
    assert_eq!(
        least,
        Text::from("\0x bench\u{1b}[31m:          10.00 ns/iter (+/- 1.00)\n")
    );
}

/// The SI byte ends the reset `ESC [ m` or `ESC [ 0 m`, so behind another sequence it is the
/// test's text.
#[test]
fn si_behind_a_sequence_other_than_the_plain_reset_stays_text() {
    let mut rows = vec![
        framed(&format!("test {TEST} ... \u{1b}[31mFAILED\u{1b}[0m\u{f}")),
        framed("\u{1b}[31mFAILED\u{1b}[0m\u{f}"),
    ];
    for rest in [
        "FAILED\u{1b}[31m\u{f}",
        "payload FAILED\u{1b}[31m\u{f}",
        "\u{1b}[31mFAILED\u{1b}[0;10m\u{f}",
        "FAILED\u{1b}(B\u{f}",
        "\u{1b}[32mok\u{1b}[m\u{f}\u{1b}[33m\u{f} <0.001s>\u{1b}[m\u{f}",
        "ok <0.001s>\u{1b}[00m\u{f}",
    ] {
        rows.extend([
            (format!("test {TEST} ... {rest}\n"), format!("\0{rest}\n")),
            kept(rest),
        ]);
    }
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    for (output, expected) in [
        (
            "test t ... FAILED\u{1b}[31m\u{f}\n",
            "\0FAILED\u{1b}[31m\u{f}\n",
        ),
        (
            "test t ... payload FAILED\u{1b}[31m\u{f}\n",
            "\0payload FAILED\u{1b}[31m\u{f}\n",
        ),
    ] {
        let found = unframed(output.as_bytes(), &Text::from("t"), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
}

/// The panic hook writes `stack backtrace:` as a whole line, so behind an opening a longer text
/// that begins with those words is the test's own print and the lines behind it stay.
#[test]
fn a_backtrace_behind_an_opening_starts_at_the_whole_heading() {
    let rows = [
        (
            format!(
                "test {TEST} ... stack backtrace: unavailable\n  indented diagnostic\nFAILED\n"
            ),
            "\0stack backtrace: unavailable\n  indented diagnostic\n\0\n".to_owned(),
        ),
        (
            format!("test {TEST} - should panic ... stack backtrace: \n   0: f\n"),
            "\0stack backtrace: \n   0: f\n".to_owned(),
        ),
        (
            format!("test {TEST} ... stack backtrace:FAILED\n   0: f\n"),
            "\0stack backtrace:\0\n   0: f\n".to_owned(),
        ),
        (
            format!("test {TEST} ... stack backtrace:\n   0: f\n  indented\nafter\n"),
            "\0\n\0\n\0\nafter\n".to_owned(),
        ),
        (
            format!("test {TEST} ... stack backtrace:\r\n   0: f\r\nafter\r\n"),
            "\0\n\0\nafter\r\n".to_owned(),
        ),
        (
            block(&format!(
                "| test {CHILD} ... stack backtrace: unavailable\n|   indented diagnostic\n"
            )),
            "\0\n\0stack backtrace: unavailable\n  indented diagnostic\n\0\n".to_owned(),
        ),
        (
            "stack backtrace: unavailable\n  indented diagnostic\n".to_owned(),
            "\0\n\0\n".to_owned(),
        ),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
    let least = b"test t ... stack backtrace: unavailable\n  indented diagnostic\nFAILED\n";
    assert_eq!(
        unframed(least, &Text::from("t"), STREAMS[0]),
        Text::from("\0stack backtrace: unavailable\n  indented diagnostic\n\0\n")
    );
    let outputs = vec![("stdout", least.to_vec()), ("stderr", Vec::new())];
    assert_eq!(
        expect_streams(&readings(outputs), &options("t", "indented diagnostic")),
        ["stdout"]
    );
}

/// On standard error, a failing outcome on its own line is the test's text. On standard output it
/// counts as framing after the captured-output header only when the text after
/// `test {TEST} ... ` differs from libtest's record.
#[test]
fn a_failing_outcome_on_its_own_line_is_framing_where_libtest_writes_it() {
    let colored = "\u{1b}[31mFAILED\u{1b}(B\u{1b}[m";
    let shapes = [
        "FAILED",
        "FAILED (time limit exceeded)",
        "FAILED <0.250s>",
        "FAILED (time limit exceeded) <61.000s>",
        colored,
    ];
    let read = |output: &str, stream: &str| unframed(output.as_bytes(), &Text::from(TEST), stream);
    for shape in shapes {
        let alone = format!("{shape}\n");
        assert_eq!(read(&alone, STREAMS[0]), Text::from("\0\n"), "{shape:?}");
        assert_eq!(read(&alone, STREAMS[1]), Text::from(alone), "{shape:?}");
        let captured = format!("---- {TEST} stdout ----\nready\n{shape}\nmore\n\n");
        assert_eq!(
            read(&captured, STREAMS[0]),
            Text::from(format!("\0\nready\n{shape}\nmore\n\n")),
            "{shape:?}"
        );
        let ahead = format!("{shape}\n---- {TEST} stderr ----\n{shape}\r\n");
        assert_eq!(
            read(&ahead, STREAMS[0]),
            Text::from(format!("\0\n\0\n{shape}\r\n")),
            "{shape:?}"
        );
        let owed = format!("test {TEST} ... first\n---- {TEST} stdout ----\n{shape}\n");
        assert_eq!(
            read(&owed, STREAMS[0]),
            Text::from("\0first\n\0\n\0\n"),
            "{shape:?}"
        );
        let appended = format!("test {TEST} ... firstok\n---- {TEST} stdout ----\n{shape}\n");
        assert_eq!(
            read(&appended, STREAMS[0]),
            Text::from("\0first\0\n\0\n\0\n"),
            "{shape:?}"
        );
        let whole = format!("test {TEST} ... ignored\n---- {TEST} stdout ----\n{shape}\n");
        assert_eq!(
            read(&whole, STREAMS[0]),
            Text::from(format!("\0\n\0\n{shape}\n")),
            "{shape:?}"
        );
        let direct = format!(
            "test {TEST} ... \nready\n{shape}\n\nfailures:\n\n---- {TEST} stdout ----\n{shape}\n"
        );
        assert_eq!(
            read(&direct, STREAMS[0]),
            Text::from("\0\nready\n\0\n\n\0\n\n\0\n\0\n"),
            "{shape:?}"
        );
        let other = format!("---- {CHILD} stdout ----\n{shape}\n");
        assert_eq!(
            read(&other, STREAMS[0]),
            Text::from(format!("---- {CHILD} stdout ----\n\0\n")),
            "{shape:?}"
        );
    }
    let error = format!(
        "FAILED <0.250s>\nfailures:\ntest {TEST} ... FAILED\ntest {TEST} ... first\nFAILED\n\
         stack backtrace:\n   0: f\ntest result: FAILED. 0 passed; 1 failed\n"
    );
    assert_eq!(
        read(&error, STREAMS[1]),
        Text::from("FAILED <0.250s>\n\0\n\0\n\0first\nFAILED\n\0\n\0\n\0\n"),
        "the other framing lines of standard error"
    );
    let report = format!(
        "\nrunning 1 test\ntest {TEST} ... FAILED\n\nfailures:\n\n---- {TEST} stdout ----\n\
         ready\nFAILED (time limit exceeded)\nmore\n\n\nfailures:\n    {TEST}\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n\n"
    );
    assert_eq!(
        read(&report, STREAMS[0]),
        Text::from(
            "\n\0\n\0\n\n\0\n\n\0\nready\nFAILED (time limit exceeded)\nmore\n\n\n\0\n\0\n\n\0\n\n"
        ),
        "the report of a captured failure"
    );
    let blocks = format!(
        "{}{CHILD}\n| test {CHILD} ... first\n| FAILED\n\n{}{CHILD}\n| FAILED <0.250s>\n\n",
        QUOTED[0], QUOTED[1]
    );
    for stream in STREAMS {
        assert_eq!(
            read(&blocks, stream),
            Text::from("\0\n\0first\n\0\n\0\n\n\0\nFAILED <0.250s>\n\0\n\n"),
            "a block is read as the stream its header names, in {stream}"
        );
    }
    let inside = format!(
        "---- {TEST} stdout ----\n{}{CHILD}\n| FAILED\n| ---- {CHILD} stdout ----\n| FAILED\n\n\
         FAILED\n",
        QUOTED[0]
    );
    assert_eq!(
        read(&inside, STREAMS[0]),
        Text::from("\0\n\0\n\0\n\0\nFAILED\n\0\n\nFAILED\n"),
        "each block and the output around it hold their own captured output"
    );
    let least = "---- t stdout ----\nready\nFAILED (time limit exceeded)\nmore\n\n";
    assert_eq!(
        unframed(least.as_bytes(), &Text::from("t"), STREAMS[0]),
        Text::from("\0\nready\nFAILED (time limit exceeded)\nmore\n\n")
    );
    type Row<'a> = (&'a str, &'a str, &'a str, &'a [&'a str]);
    let rows: [Row; 4] = [
        ("FAILED <0.250s>\n", "", "FAILED <0.250s>", &[]),
        ("", "FAILED <0.250s>\n", "FAILED <0.250s>", &["stderr"]),
        (
            least,
            "",
            "ready\nFAILED (time limit exceeded)\nmore",
            &["stdout"],
        ),
        (
            "",
            least,
            "ready\nFAILED (time limit exceeded)\nmore",
            &["stderr"],
        ),
    ];
    for (stdout, stderr, expect, expected) in rows {
        let outputs = vec![("stdout", stdout.into()), ("stderr", stderr.into())];
        assert_eq!(
            expect_streams(&readings(outputs), &options("t", expect)),
            expected,
            "{stdout:?} {stderr:?}"
        );
    }
}

#[test]
fn a_quoted_prefix_and_an_outcome_behind_an_opening_keep_the_print_and_open_the_block() {
    let test = Text::from(TEST);
    for (suffix, wanted) in [
        ("quoted stdout of FAILED", "\0quoted stdout of \0"),
        ("quoted stderr of ok", "\0quoted stderr of \0"),
        ("quoted stdout of FAILED <0.250s>", "\0quoted stdout of \0"),
        ("quoted stdout of a::look", "\0"),
        ("quoted stdout of ignored", "\0"),
        ("quoted stdout of  FAILED", "\0"),
    ] {
        let output = format!("test {TEST} ... {suffix}");
        assert_eq!(
            unframed(output.as_bytes(), &test, STREAMS[0]),
            Text::from(wanted),
            "{suffix:?}"
        );
    }
    let child =
        format!("test {TEST} ... quoted stdout of ok\n| test ok ... FAILED\n| kept\n\n| outside\n");
    assert_eq!(
        unframed(child.as_bytes(), &test, STREAMS[0]),
        Text::from("\0\n\0\nkept\n\0\n\n| outside\n"),
        "the lines of a child whose ID is an outcome's word are read for that ID"
    );
    for (behind, wanted) in [
        ("| quoted stdout of ", "\0\nquoted stdout of "),
        (
            "quoted stdout of ",
            "\0quoted stdout of \0\n\0\nquoted stdout of ",
        ),
        ("| | twice", "\0\n| twice"),
    ] {
        let output = format!("test {TEST} ... quoted stdout of FAILED\n{behind}");
        assert_eq!(
            unframed(output.as_bytes(), &test, STREAMS[0]),
            Text::from(wanted),
            "{behind:?}"
        );
    }
}

#[test]
fn a_line_behind_an_opening_is_copied_into_one_buffer_of_its_final_size() {
    const LONG: usize = 8 << 20;
    let test = Text::from(TEST);
    let warm = format!("test {TEST} ... xFAILED");
    assert_eq!(
        unframed(warm.as_bytes(), &test, STREAMS[0]),
        Text::from("\0x\0")
    );
    let output = format!("test {TEST} ... {}FAILED", "x".repeat(LONG));
    let (kept, asked) = crate::heap::asked(|| unframed(output.as_bytes(), &test, STREAMS[0]));
    assert_eq!(kept.len(), LONG + 2);
    assert!(
        asked < 9 * LONG / 2,
        "{asked} bytes asked for a kept line of {LONG} bytes"
    );
}

#[test]
fn an_outcome_reads_the_same_under_a_padded_reset_and_under_the_8_bit_csi() {
    let test = Text::from(TEST);
    let opening = format!("test {TEST} ... ");
    let samples = b":           0.36 ns/iter (+/- 0.00)";
    let text = |bytes: &[u8]| Text::from_os(OsStr::from_bytes(bytes));
    let rows: [(&[u8], &[u8], &[u8]); 11] = [
        (opening.as_bytes(), b"FAILED\x1b[m\x0f$<2>", b"\0"),
        (opening.as_bytes(), b"ok\x1b[m\x0f$<2>", b"\0"),
        (b"", b"FAILED\x1b[m\x0f$<2>", b"\0"),
        (
            opening.as_bytes(),
            b"trace\x1b[m\x0f$<2>",
            b"\0trace\x1b[m\x0f$<2>",
        ),
        (opening.as_bytes(), b"\x9b31mFAILED\x9b0m\x1b(B", b"\0"),
        (opening.as_bytes(), b"\x9b32mok\x9b0m\x1b(B", b"\0"),
        (b"", b"\x9b31mFAILED\x9b0m\x1b(B", b"\0"),
        (opening.as_bytes(), b"bench\x1b[m\x0f$<2>", b"\0"),
        (opening.as_bytes(), b"\x9b36mbench\x9b0m\x1b(B", b"\0"),
        (opening.as_bytes(), b"\x9b36mbench\x9b0m", b"\0"),
        (opening.as_bytes(), b"\x1b[36mbench\x1b[0m\x1b(B", b"\0"),
    ];
    for (at, (opening, outcome, wanted)) in rows.into_iter().enumerate() {
        let sampled: &[u8] = if at < 7 { b"" } else { samples };
        let output = [opening, outcome, sampled].concat();
        assert_eq!(
            unframed(&output, &test, STREAMS[0]),
            text(wanted),
            "{output:?}"
        );
    }
    let appended = [opening.as_bytes(), b"trace\x9b31mFAILED\x9b0m\x1b(B"].concat();
    assert_eq!(unframed(&appended, &test, STREAMS[0]), text(b"\0trace\0"));
    let selected = [opening.as_bytes(), b"trace\x9b39mFAILED"].concat();
    assert_eq!(
        unframed(&selected, &test, STREAMS[0]),
        text(b"\0trace\x9b39m\0")
    );
    for reset in [&b"\x1b[0;10m"[..], b"\x1b[10m", b"\x9b0;10m"] {
        let printed = [opening.as_bytes(), b"trace", reset, b"FAILED\x1b[0;10m"].concat();
        let kept = [b"\0trace", reset, b"\0"].concat();
        assert_eq!(
            unframed(&printed, &test, STREAMS[0]),
            text(&kept),
            "{printed:?}"
        );
    }
}

#[test]
fn a_time_behind_an_ignored_test_or_a_benchmark_record_is_the_test_s_text() {
    let record = "bench:          10.00 ns/iter (+/- 1.00)";
    let rows = [
        framed(&format!("test {TEST} ... ok <0.001s>")),
        framed(&format!("test {TEST} ... ignored, a reason <0.001s>")),
        (
            format!("test {TEST} ... ignored <0.250s>\n"),
            "\0ignored <0.250s>\n".to_owned(),
        ),
        (
            format!("test {TEST} ... {record} <2.000s>\n"),
            format!("\0{record} <2.000s>\n"),
        ),
        (
            format!("test {TEST} ... {EXPECT}{record} <2.000s>\n"),
            format!("\0{EXPECT}{record} <2.000s>\n"),
        ),
    ];
    for (output, expected) in rows {
        let found = unframed(output.as_bytes(), &Text::from(TEST), STREAMS[0]);
        assert_eq!(found, Text::from(expected), "{output:?}");
    }
}
