use super::*;
use crate::environ::Environ;
use crate::process::Interrupt;
use crate::test_run::Request;

/// Python's `str.splitlines` ends a line at `\v`, `\f`, `\x1c` to `\x1e`, `\x85`, U+2028 and U+2029
/// as well as `\n` and `\r`; it treats `\r\n` as one line break.
#[test]
fn a_listed_line_counts_where_it_equals_the_wanted_line_alone() {
    let wanted = Text::from("a::b: test");
    for (output, count) in [
        ("a::b: test\n", 1),
        ("a::b: test", 1),
        ("a::b: test\r\na::b: test\r", 2),
        ("x\u{b}a::b: test\u{c}a::b: test\u{1c}", 2),
        ("x\u{85}a::b: test\u{2028}y\u{2029}a::b: test\u{1e}", 2),
        ("a::b: test\u{1d}a::b: test\u{1d}", 2),
        (
            "a::b: test \n a::b: test\na::b: bench\na::b:test\nA::B: TEST\n",
            0,
        ),
        ("", 0),
    ] {
        assert_eq!(counted(&Text::from(output), &wanted), count, "{output:?}");
    }
}

pub(crate) fn request() -> Request {
    Request {
        test: Text::from("t"),
        package: Text::from("p"),
        cargo: "cargo".into(),
        artifacts: "/nonexistent".into(),
        run_id: None,
        lane: "lane".to_owned(),
    }
}

#[test]
fn a_selection_ahead_of_open_is_a_fault_and_saves_nothing() {
    let interrupt = Interrupt::new();
    let environ = Environ::new();
    let mut run = Run::new(request(), &interrupt, &environ);
    let wanted = Stop::Fault(Text::from("select: the run has no directory"));
    assert_eq!(select(&mut run, Path::new("/bin/true")), Err(wanted));
    assert_eq!(run.record().get("ignored"), None);
}
