use std::path::PathBuf;

use super::{NO_EVIDENCE, base_reason, head_reason, tree_reason};
use crate::red_green::evidence::{Evidence, Readings, STREAMS};
use crate::red_green::options::{DEFAULT_WATCHDOG, Options};
use crate::red_green::record::Leg;
use crate::text::Text;

const TEST: &str = "storage::device::table_tests::a_poll_reports_each_completion_once";
const EXPECT: &str = "a poll counts that completion as delivered";

fn read(outputs: &[(&str, &str)]) -> Evidence {
    let output = |stream: &str| {
        outputs
            .iter()
            .find(|(name, _)| *name == stream)
            .map(|(_, data)| data.as_bytes().to_vec())
    };
    Evidence::Read(Readings {
        artifact: PathBuf::from("/r/a/artifact.json"),
        data: b"{}\n".to_vec(),
        outputs: STREAMS.map(output),
    })
}

pub(crate) fn options(test: &str, expect: &str) -> Options {
    Options {
        package: Text::from("p"),
        target: Text::from("lib"),
        test: Text::from(test),
        expect: Text::from(expect),
        carry: vec![Text::from("t.rs")],
        base: None,
        head: Text::from("HEAD"),
        watchdog: DEFAULT_WATCHDOG,
        artifacts: None,
        cargo: Text::from("cargo"),
        release: false,
    }
}

pub(crate) fn leg(exit: i32, verdict: &str, evidence: Evidence) -> Leg {
    Leg {
        exit,
        verdict: Text::from(verdict),
        seconds: 1.0,
        evidence,
        expect_streams: None,
    }
}

fn both() -> Evidence {
    read(&[("stdout", EXPECT), ("stderr", "")])
}

/// Each row judges a leg that enters with `expect_streams` set, as a leg judged before holds it; the
/// judgment leaves the streams of its own search or `None`. The rows run for the library's target and
/// for an integration target, and the line of an absent test names the one that was asked for.
#[test]
fn base_reason_names_each_outcome_of_the_base_leg() {
    for target in ["lib", "wire"] {
        base_rows(target);
    }
}

/// The rows of the base leg for the target `target`.
fn base_rows(target: &str) {
    let red = "reproduced: on attempt 1";
    let failed = format!("the base leg failed but {NO_EVIDENCE}: {red}");
    let incomplete = |code: i32, verdict: &str| {
        format!("the runner did not complete the base leg: exit {code}, verdict {verdict}")
    };
    #[rustfmt::skip]
    type Row<'a> = (&'a str, i32, &'a str, Evidence, Option<String>, Option<Vec<&'a str>>);
    let rows: Vec<Row> = vec![
        ("a red base", 1, red, both(), None, Some(vec!["stdout"])),
        ("a red base on standard error", 1, red, read(&[("stdout", ""), ("stderr", EXPECT)]), None,
         Some(vec!["stderr"])),
        ("a failure without the text", 1, red, read(&[("stdout", "x"), ("stderr", "")]),
         Some(format!("the test failed on the base without the expected text: {red}; the search skips framing and \
                       backtrace lines")), Some(vec![])),
        ("the text in a framing line alone", 1, red,
         read(&[("stdout", &format!("test result: {EXPECT}\n")), ("stderr", "")]),
         Some(format!("the test failed on the base without the expected text: {red}; the search skips framing and \
                       backtrace lines")), Some(vec![])),
        ("the text behind the opening of the result line", 1, red,
         read(&[("stdout", &format!("test {TEST} ... {EXPECT}\nFAILED\n")), ("stderr", "")]), None,
         Some(vec!["stdout"])),
        ("a failure without evidence", 1, red, Evidence::Absent, Some(failed.clone()), None),
        ("a red base on both streams", 1, red, read(&[("stderr", EXPECT), ("stdout", EXPECT)]), None,
         Some(vec!["stdout", "stderr"])),
        ("a failure after a failed read", 1, red, Evidence::Unreadable(Text::from("x")), Some(failed.clone()), None),
        ("a failure with one stream", 1, red, read(&[("stdout", EXPECT)]), Some(failed), None),
        ("an unreported failure", 1, "Traceback", both(), Some(incomplete(1, "'Traceback'")), None),
        ("a pass", 0, "not reproduced in 1 attempts", both(),
         Some("the test passes on the base: not reproduced in 1 attempts".to_owned()), None),
        ("an unreported pass", 0, "", both(), Some(incomplete(0, "''")), None),
        ("a build failure", 3, "build failure: cargo exited 101", Evidence::Absent,
         Some("the base is red for the wrong reason, a build failure: build failure: cargo exited 101".to_owned()),
         None),
        ("a build failure without a verdict", 3, "", Evidence::Absent,
         Some("the base is red for the wrong reason, a build failure: ".to_owned()), None),
        ("a build failure with its record", 3, "build failure: the build exited 101", read(&[]),
         Some("the base is red for the wrong reason, a build failure: build failure: the build exited 101; the \
               build's output was sent to /r/a/build.stdout and /r/a/build.stderr".to_owned()), None),
        ("an absent test", 2, "rejected input: 'x' matched 0 listed and 0 ignored tests", Evidence::Absent,
         Some(format!("the test is absent on the base in the target {target}, which was built and lists no such \
               case; the head was not listed on this path: rejected input: 'x' matched 0 listed and 0 ignored \
               tests")),
         None),
        ("another rejection", 2, "rejected input: cargo metadata exited 1", Evidence::Absent,
         Some(incomplete(2, "'rejected input: cargo metadata exited 1'")), None),
        ("a crash", 4, "crash: signal 11", Evidence::Absent,
         Some("the test crashed on the base: crash: signal 11".to_owned()), None),
        ("an interruption", 5, "interruption: interrupted by signal 15", Evidence::Absent,
         Some(incomplete(5, "'interruption: interrupted by signal 15'")), None),
        ("a hang", 6, "watchdog expiry: 30.0", Evidence::Absent,
         Some("the test hung on the base: watchdog expiry: 30.0".to_owned()), None),
        ("an unreported hang", 6, "crash", Evidence::Absent, Some(incomplete(6, "'crash'")), None),
        ("a signal death", -9, "", Evidence::Absent, Some(incomplete(-9, "''")), None),
        ("an exit outside the codes", 7, "x\u{2028}'y", Evidence::Absent,
         Some(incomplete(7, "\"x\\u2028'y\"")), None),
    ];
    let options = Options {
        target: Text::from(target),
        ..options(TEST, EXPECT)
    };
    for (name, code, verdict, evidence, reason, streams) in rows {
        let mut judged = Leg {
            expect_streams: Some(vec!["stderr"]),
            ..leg(code, verdict, evidence)
        };
        let found = base_reason(&mut judged, &options);
        assert_eq!(found, reason.map(Text::from), "{target}: {name}");
        assert_eq!(judged.expect_streams, streams, "{target}: {name}");
    }
}

#[test]
fn head_reason_names_each_outcome_of_the_head_leg() {
    let green = "not reproduced in 1 attempts";
    let passed = format!("the head leg passed but {NO_EVIDENCE}: {green}");
    #[rustfmt::skip]
    let rows: Vec<(&str, i32, &str, Evidence, Option<String>)> = vec![
        ("a green head", 0, green, both(), None),
        ("a pass without evidence", 0, green, Evidence::Absent, Some(passed.clone())),
        ("a pass with one stream", 0, green, read(&[("stderr", "")]), Some(passed.clone())),
        ("a pass with standard output alone", 0, green, read(&[("stdout", "")]), Some(passed)),
        ("a failure", 1, "reproduced: on attempt 1", both(),
         Some("the test fails on the head: reproduced: on attempt 1".to_owned())),
        ("an unreported failure", 1, "", both(), Some("the head leg did not pass: exit 1, verdict ''".to_owned())),
        ("an unreported pass", 0, "", both(), Some("the head leg did not pass: exit 0, verdict ''".to_owned())),
        ("a hang", 6, "watchdog expiry: 30.0", Evidence::Absent,
         Some("the head leg did not pass: exit 6, verdict 'watchdog expiry: 30.0'".to_owned())),
        ("a signal death", -15, "", Evidence::Absent,
         Some("the head leg did not pass: exit -15, verdict ''".to_owned())),
        ("a build failure", 3, "build failure: the build exited 101", read(&[]),
         Some("the head leg did not pass: exit 3, verdict 'build failure: the build exited 101'; the build's output \
               was sent to /r/a/build.stdout and /r/a/build.stderr".to_owned())),
        ("a build failure without its record", 3, "build failure: the build exited 101", Evidence::Absent,
         Some("the head leg did not pass: exit 3, verdict 'build failure: the build exited 101'".to_owned())),
    ];
    for (name, code, verdict, evidence, reason) in rows {
        assert_eq!(
            head_reason(&leg(code, verdict, evidence)),
            reason.map(Text::from),
            "{name}"
        );
    }
}

#[test]
fn tree_reason_quotes_the_leg_and_the_path() {
    let tail = "; Git configuration such as a filter or a line-ending conversion changes what a checkout writes";
    let rows = [
        (
            "base",
            Text::from("a.txt"),
            format!("the base leg's tree differs from its commit at 'a.txt'{tail}"),
        ),
        (
            "head",
            Text::from_os(std::os::unix::ffi::OsStrExt::from_bytes(b"n\xff")),
            format!("the head leg's tree differs from its commit at 'n\\udcff'{tail}"),
        ),
    ];
    for (leg, path, expected) in rows {
        assert_eq!(tree_reason(leg, &path), Text::from(expected));
    }
}
