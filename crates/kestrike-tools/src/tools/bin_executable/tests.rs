use std::ffi::OsString;

use super::{LINE_BYTES, NAME, USAGE, answer};
use crate::tools::json_field::document::Stop;

const MEASURE: &str = "kestrike-measure";
const PATH: &str = "/work/target/release/kestrike-measure";

fn record(kinds: &str, name: &str, executable: &str) -> String {
    format!(
        "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///work/crates/kestrike#0.1.0\",\
         \"target\":{{\"kind\":{kinds},\"crate_types\":[\"bin\"],\"name\":\"{name}\",\"src_path\":\"/work/s.rs\"}},\
         \"executable\":{executable},\"fresh\":false}}\n"
    )
}

fn binary(name: &str, path: &str) -> String {
    record("[\"bin\"]", name, &format!("\"{path}\""))
}

fn read(input: &[u8]) -> Result<String, Stop> {
    answer(&[OsString::from(MEASURE)], input)
}

fn counted(count: usize) -> Stop {
    Stop::refused(format!(
        "read {count} absolute paths of the bin target '{MEASURE}' with no escape, not one"
    ))
}

fn unread(reason: &str) -> Stop {
    Stop {
        code: 2,
        stdout: String::new(),
        stderr: format!("standard input: {reason}"),
        named: true,
    }
}

#[test]
fn one_record_of_the_named_bin_target_prints_its_path_and_a_line_feed() {
    let made = binary(MEASURE, PATH);
    let binder = binary("kestrike-bind", "/work/target/release/kestrike-bind");
    let library = record("[\"lib\"]", "kestrike", "null");
    for (row, input) in [
        ("the record alone", made.clone()),
        (
            "another bin target's record ahead of it",
            format!("{binder}{made}"),
        ),
        ("a library's record behind it", format!("{made}{library}")),
        (
            "a line of the build's own beside it",
            format!("   Compiling kestrike v0.1.0\n{made}"),
        ),
        (
            "a message of another reason beside it",
            format!("{{\"reason\":\"build-finished\",\"success\":true}}\n{made}"),
        ),
    ] {
        assert_eq!(read(input.as_bytes()), Ok(format!("{PATH}\n")), "{row}");
    }
}

#[test]
fn another_count_of_plain_absolute_paths_than_one_exits_1_with_the_count() {
    let made = binary(MEASURE, PATH);
    for (row, input, count) in [
        ("no input", String::new(), 0),
        (
            "another bin target's record alone",
            binary("kestrike-bind", "/work/target/release/kestrike-bind"),
            0,
        ),
        ("two records", format!("{made}{made}"), 2),
        (
            "a relative path",
            binary(MEASURE, "target/release/kestrike-measure"),
            0,
        ),
        ("an option-shaped path", binary(MEASURE, "--help"), 0),
        ("a path with a quote", binary(MEASURE, "/work/a\\\"b"), 0),
        (
            "a path with a backslash",
            binary(MEASURE, "/work/a\\\\b"),
            0,
        ),
        ("a path with a line feed", binary(MEASURE, "/work/a\\nb"), 0),
        ("a path with U+001F", binary(MEASURE, "/work/a\\u001fb"), 0),
        (
            "the name with kinds other than bin alone",
            record("[\"bin\",\"lib\"]", MEASURE, &format!("\"{PATH}\"")),
            0,
        ),
        (
            "the name as a test target",
            record("[\"test\"]", MEASURE, &format!("\"{PATH}\"")),
            0,
        ),
        (
            "an executable that is null",
            record("[\"bin\"]", MEASURE, "null"),
            0,
        ),
        (
            "a plain path beside an escaped one",
            format!("{made}{}", binary(MEASURE, "/work/a\\\"b")),
            1,
        ),
    ] {
        let expected = if count == 1 {
            Ok(format!("{PATH}\n"))
        } else {
            Err(counted(count))
        };
        assert_eq!(read(input.as_bytes()), expected, "{row}");
    }
}

#[test]
fn another_count_of_operands_than_one_exits_2_with_the_usage() {
    let usage = Stop::exit(2, &format!("{NAME}: {USAGE}"));
    let made = binary(MEASURE, PATH);
    let two = [OsString::from(MEASURE), OsString::from("kestrike-bind")];
    assert_eq!(
        answer(&[], made.as_bytes()),
        Err(Stop::exit(2, &format!("{NAME}: {USAGE}")))
    );
    assert_eq!(answer(&two, made.as_bytes()), Err(usage));
}

#[test]
fn a_line_the_reader_cannot_take_exits_2_and_names_the_line() {
    let made = binary(MEASURE, PATH);
    let long = "x".repeat(LINE_BYTES as usize + 1);
    for (row, input, reason) in [
        (
            "a last line with no line feed",
            made.trim_end_matches('\n').as_bytes().to_vec(),
            "line 1 ends with no line feed".to_owned(),
        ),
        (
            "a line with no line feed behind a whole one",
            format!("{made}{{\"reason\"").into_bytes(),
            "line 2 ends with no line feed".to_owned(),
        ),
        (
            "a line over the limit",
            format!("{long}\n").into_bytes(),
            format!("line 1 holds more than {LINE_BYTES} bytes"),
        ),
        (
            "a line that is no UTF-8",
            b"{\"reason\":\"\xff\"}\n".to_vec(),
            "line 1 is no UTF-8".to_owned(),
        ),
        (
            "a target that is no object",
            b"{\"reason\":\"compiler-artifact\",\"target\":\"kestrike-measure\"}\n".to_vec(),
            "line 1: the artifact's target is no object".to_owned(),
        ),
        (
            "an artifact with no target",
            b"{\"reason\":\"compiler-artifact\"}\n".to_vec(),
            "line 1: the artifact's target is no object".to_owned(),
        ),
        (
            "a target whose kind is no list",
            record("\"bin\"", MEASURE, &format!("\"{PATH}\"")).into_bytes(),
            "line 1: the artifact's target holds no list of kinds or no name that is a string"
                .to_owned(),
        ),
        (
            "an executable that is a list",
            record("[\"bin\"]", MEASURE, &format!("[\"{PATH}\"]")).into_bytes(),
            format!("line 1: the executable of '{MEASURE}' is a list"),
        ),
        (
            "an executable that is a number",
            record("[\"bin\"]", MEASURE, "7").into_bytes(),
            format!("line 1: the executable of '{MEASURE}' is a int"),
        ),
    ] {
        assert_eq!(read(&input), Err(unread(&reason)), "{row}");
    }
    let exact = "x".repeat(LINE_BYTES as usize);
    assert_eq!(
        read(format!("{exact}\n{made}").as_bytes()),
        Ok(format!("{PATH}\n")),
        "a line of the limit's bytes ahead of its line feed is read"
    );
}

#[test]
fn a_line_that_opens_as_a_message_and_is_no_json_object_with_unique_members_exits_2() {
    let made = binary(MEASURE, PATH);
    for (row, line) in [
        (
            "a cut message",
            "{\"reason\":\"compiler-artifact\",\n".to_owned(),
        ),
        ("text behind a brace", "{ not json }\n".to_owned()),
        (
            "a repeated member",
            made.replacen(
                "\"fresh\":false",
                "\"fresh\":false,\"executable\":\"/other\"",
                1,
            ),
        ),
        (
            "a repeated member of the target",
            made.replacen(
                "\"src_path\":",
                "\"name\":\"kestrike-bind\",\"src_path\":",
                1,
            ),
        ),
    ] {
        let ended = read(format!("{made}{line}").as_bytes()).expect_err(row);
        assert_eq!((ended.code, ended.named), (2, true), "{row}: {ended:?}");
        assert!(
            ended.stderr.starts_with("standard input: line 2: "),
            "{row}: {}",
            ended.stderr
        );
        assert!(ended.stdout.is_empty(), "{row}: {}", ended.stdout);
    }
}

/// An input whose first read fails the case.
struct Unread;

impl std::io::Read for Unread {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        panic!("the input is read")
    }
}

impl std::io::BufRead for Unread {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        panic!("the input is read")
    }

    fn consume(&mut self, _: usize) {}
}

/// A help word is answered with the help text ahead of the first read. The case rejects the tool
/// that takes the word as a bin target's name: it reads the input to its end, which a terminal
/// does not give, and then counts no path of that target.
#[test]
fn a_help_word_returns_the_help_text_and_reads_no_input() {
    let help = "usage: bin-executable NAME\n\
                Reads the JSON messages of a Cargo build on standard input and prints the executable path of\n\
                the bin target NAME. Exit 1 unless exactly one message gives that target an absolute path that\n\
                needs no escape.\n";
    for word in ["-h", "--help"] {
        assert_eq!(
            answer(&[OsString::from(word)], Unread),
            Ok(help.to_owned()),
            "{word}"
        );
    }
}
