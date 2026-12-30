use std::fs;
use std::path::Path;

use super::super::case::tests::{Bench, profile};
use super::super::controller::Left;
use super::{Ending, Execution, relative};
use crate::json::Value;
use crate::text::Text;

#[test]
fn relative_walks_up_from_the_start_and_down_to_the_path() {
    for (path, start, expected) in [
        ("/a/b/art", "/a/b", "art"),
        ("/a/b", "/a/b", "."),
        ("/a/art", "/a/b/c", "../../art"),
        ("/x/y", "/a/b", "../../x/y"),
        ("/", "/a", ".."),
    ] {
        let found = relative(Path::new(path), Path::new(start));
        assert_eq!(found, Path::new(expected), "{path} from {start}");
    }
}

struct Finished {
    code: u8,
    out: String,
    err: String,
    credited: Value,
}

fn credited(err: &str) -> Value {
    let Some(path) = err.lines().find_map(|line| line.strip_prefix("receipt: ")) else {
        return Value::Null;
    };
    let text = fs::read_to_string(path).expect("the receipt");
    let receipt = super::super::kill::tests::parsed(&text);
    match receipt.get("hardware") {
        Some(Value::Object(section)) => section.get("credited").cloned().unwrap_or(Value::Null),
        other => panic!("the receipt holds its section, not {other:?}"),
    }
}

fn finish(
    label: &str,
    ended: Result<u8, Ending>,
    arrange: impl FnOnce(&Bench, &mut Execution<'_>),
) -> Finished {
    let bench = Bench::new(label, profile("{}", "{}"));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    arrange(&bench, &mut execution);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution
        .finish(ended, &mut out, &mut err)
        .expect("the lines are written");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    let err = text(err);
    Finished {
        code,
        out: text(out),
        credited: credited(&err),
        err,
    }
}

#[test]
fn a_role_that_ends_clean_is_credited_on_its_platform_row() {
    let ended = finish("role-credited", Ok(0), |_, _| ());
    assert_eq!(ended.code, 0, "{}{}", ended.out, ended.err);
    assert_eq!(ended.out, "host-pair/owner: credited on platform row row\n");
    assert_eq!(ended.credited, Value::Bool(true));
}

#[test]
fn a_recorded_signal_ends_a_clean_role_uncredited_with_exit_5() {
    let ended = finish("role-interrupted", Ok(0), |bench, _| {
        bench.interrupt.record(libc::SIGTERM);
    });
    assert_eq!(ended.code, 5, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: interrupted by signal 15\n"
    );
    assert_eq!(ended.credited, Value::Bool(false));
}

/// The verdict line is one line whatever the failure's text holds: the writer escapes each control
/// character and each of U+2028 and U+2029, a carriage return and a line feed as `\r\n`, and
/// writes every other code point as it stands, the no-break space U+00A0 among them. A role that
/// writes the line as it stands writes more than one line here. One that replaces a line feed alone
/// leaves the carriage return and U+2028, at each of which a reader of lines ends a line, and one
/// that writes the line through `text::escaped` writes U+00A0 as `\xa0`.
#[test]
fn a_failure_that_holds_a_line_feed_leaves_the_verdict_on_one_line() {
    let ended = finish("role-one-line", Ok(1), |_, execution| {
        execution.fail(Text::from("a\r\nb\u{2028}c\u{a0}d"));
    });
    assert_eq!(ended.code, 1, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: a\\r\\nb\\u2028c\u{a0}d\n"
    );
}

#[test]
fn a_held_group_ends_the_role_with_exit_4_and_its_custody_line() {
    let ended = finish("role-held", Ok(0), |_, execution| {
        let lane = execution.lane.as_mut().expect("the bench makes the lane");
        lane.left(Left {
            custody: Text::from("unknown for the controller's group 7"),
            failure: None,
        });
    });
    assert_eq!(ended.code, 4, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: credited on platform row row\ncustody unknown for the controller's group \
         7; contain it before releasing its memory\n"
    );
}

/// A custody line is one line whatever its text holds. The text and the failure are the ones a
/// controller's failed marker write leaves, which name the custody directory as it stands, and the
/// directory's name holds a carriage return and a line feed, U+2028 and the no-break space U+00A0.
/// A role that writes the custody line as it stands writes more than one line here. One that
/// replaces a line feed alone leaves the carriage return and U+2028, at each of which a reader of
/// lines ends a line, and one that writes the line through `text::escaped` writes U+00A0 as `\xa0`.
#[test]
fn a_custody_text_that_holds_a_line_feed_leaves_the_custody_line_whole() {
    let ended = finish("role-custody-one-line", Ok(1), |_, execution| {
        let lane = execution.lane.as_mut().expect("the bench makes the lane");
        lane.left(Left {
            custody: Text::from(
                "unknown: no answer; the host is left for an operator; its marker could not be \
                 written under /cus\r\nto\u{2028}dy\u{a0}x (the boot identity cannot be read), so \
                 take this host offline",
            ),
            failure: Some(Text::from(
                "the::case's controller marker could not be written under \
                 /cus\r\nto\u{2028}dy\u{a0}x: the boot identity cannot be read",
            )),
        });
    });
    assert_eq!(ended.code, 4, "{}{}", ended.out, ended.err);
    assert_eq!(
        ended.out,
        "host-pair/owner: not credited: the::case's controller marker could not be written under \
         /cus\\r\\nto\\u2028dy\u{a0}x: the boot identity cannot be read\ncustody unknown: no \
         answer; the host is left for an operator; its marker could not be written under \
         /cus\\r\\nto\\u2028dy\u{a0}x (the boot identity cannot be read), so take this host \
         offline; contain it before releasing its memory\n"
    );
}

#[test]
fn a_fatal_end_writes_its_message_and_no_receipt() {
    let fatal = Err(Ending::Fatal("the step failed".to_owned()));
    let ended = finish("role-fatal", fatal, |_, _| ());
    assert_eq!(ended.code, 1);
    assert_eq!(
        (ended.out.as_str(), ended.err.as_str()),
        ("", "hardware-lane: the step failed\n")
    );
}
