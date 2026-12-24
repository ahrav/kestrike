use super::*;
use crate::environ::Environ;
use crate::process::Interrupt;
use crate::test_run::select::tests::request;

#[test]
fn the_summary_patterns_match_as_the_python_patterns_match() {
    let passing = [
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
            true,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; \u{663} measured; \u{661}\u{664} \
             filtered out; finished",
            true,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; \u{1e4f0} measured; 0 filtered out;",
            false,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; \u{b2} measured; 0 filtered out;",
            false,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; \u{ff11} measured; 0 filtered out;",
            true,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored;  measured; 0 filtered out;",
            false,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
            false,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;  filtered out;",
            false,
        ),
        (
            "test result: ok. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out;",
            false,
        ),
        (
            "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out;",
            false,
        ),
        (
            "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
            false,
        ),
        (
            " test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;",
            false,
        ),
    ];
    for (line, wanted) in passing {
        assert_eq!(passed(&Text::from(line)), wanted, "{line:?}");
    }
    let failing = [
        ("test result: FAILED. 0 passed; 1 failed;", true),
        ("test result: FAILED. 0 passed; 0 failed;", false),
        ("test result: FAILED. 0 passed; 01 failed;", false),
        ("test result: FAILED. 0 passed; 10 failed;", true),
        ("test result: FAILED. 0 passed; \u{661} failed;", false),
        ("test result: FAILED. 0 passed; 1\u{661} failed;", true),
        ("test result: FAILED. \u{660} passed; 1 failed;", true),
        ("test result: FAILED. 0 passed; 1 failed", false),
        ("test result: FAILED.  passed; 1 failed;", false),
        ("test result: ok. 0 passed; 1 failed;", false),
    ];
    for (line, wanted) in failing {
        assert_eq!(failed(&Text::from(line)), wanted, "{line:?}");
    }
}

/// A summary is a line that opens with `test result:` behind a line break of
/// [`Text::line_ranges`] or at the start. An output that holds a surrogate gives no summary,
/// whatever its lines hold.
#[test]
fn summaries_are_the_lines_that_open_with_the_words_and_none_of_a_text_with_a_surrogate() {
    const SUMMARY: &str = "test result: ok. 1 passed;";
    let output = format!("{SUMMARY}\n test result: x\r\n| {SUMMARY}\u{b}{SUMMARY} more\n");
    assert_eq!(
        summaries(&Text::from(output.as_str())),
        [Text::from(SUMMARY), Text::from(format!("{SUMMARY} more"))]
    );
    let mut surrogate = Text::from(output);
    surrogate
        .push_code_point(0xdc80)
        .expect("a surrogate is a code point of a text");
    assert_eq!(summaries(&surrogate), Vec::<Text>::new());
    for result_line in [
        "test result::holds ... ok",
        "test result::holds - should panic ... FAILED",
        "test result:",
    ] {
        assert_eq!(
            summaries(&Text::from(result_line)),
            Vec::<Text>::new(),
            "{result_line:?}"
        );
    }
}

#[test]
fn an_attempt_of_a_test_in_a_module_named_result_is_judged_by_its_one_summary() {
    const COUNTS: &str = "0 ignored; 0 measured; 3 filtered out; finished in 0.00s";
    let scratch = crate::paths::tests::Scratch::new("test-run-attempt-result-module");
    let out = scratch.0.join("attempt-1.stdout");
    let test = Text::from("result::holds");
    let judge = |line: &str, summary: &str, status: i32| {
        let output = format!("\nrunning 1 test\n{line}\n\n{summary}; {COUNTS}\n\n");
        std::fs::write(&out, output).expect("the attempt's output is written");
        judged(&mut Object::new(), "attempt-1", 1, &test, status, &out)
    };
    assert_eq!(
        judge(
            "test result::holds ... ok",
            "test result: ok. 1 passed; 0 failed",
            0
        ),
        Ok(())
    );
    assert_eq!(
        judge(
            "test result::holds ... FAILED",
            "test result: FAILED. 0 passed; 1 failed",
            101
        ),
        Err(Stop::refused(
            REPRODUCED,
            Text::from("reproduced on attempt 1")
        ))
    );
}

/// The values are those of Python's `round(ended - started, 3)` on the same floats.
#[test]
fn seconds_are_the_difference_rounded_to_three_places() {
    for (started, ended, wanted) in [
        (10.0, 10.0015, 0.002),
        (1_700_000_000.0, 1_700_000_000.123_456_7, 0.123),
        (0.0, 0.0005, 0.001),
        (0.0, 2.000_499_9, 2.0),
        (0.0, 1e-9, 0.0),
    ] {
        assert_eq!(
            elapsed(started, ended),
            Value::Float(wanted),
            "{ended} - {started}"
        );
    }
}

#[test]
fn a_watchdog_or_a_run_that_cannot_start_an_attempt_adds_no_entry() {
    let interrupt = Interrupt::new();
    let environ = Environ::new();
    let mut run = Run::new(request(), &interrupt, &environ);
    for (watchdog, shown) in [
        (0.0, "0.0"),
        (-1.0, "-1.0"),
        (f64::NAN, "nan"),
        (f64::INFINITY, "inf"),
    ] {
        let outcome = attempt(&mut run, Path::new("/bin/true"), 1, false, watchdog);
        let wanted =
            format!("attempt-1: the watchdog {shown} is no positive finite number of seconds");
        assert_eq!(outcome, Err(Stop::Fault(Text::from(wanted))));
    }
    let outcome = attempt(&mut run, Path::new("/bin/true"), 2, true, 1.0);
    let wanted = Text::from("attempt-2: the run has no directory");
    assert_eq!(outcome, Err(Stop::Fault(wanted)));
    assert_eq!(
        run.record().get("attempts"),
        Some(&Value::Array(Vec::new()))
    );
}
