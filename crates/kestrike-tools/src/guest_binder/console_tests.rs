use std::cell::Cell;

use super::console::{first_ready, one_exit, over_bound};
use super::{
    Kind, LINE_CHARS, PASSING, REPORT_BOUND, REPORTS, console_entries, console_exit, console_lines,
    console_ready, console_summary, namespace_gaps, namespace_ids, ordered, over_lines, overflowed,
    passing_summary,
};
use crate::json;
use crate::text::Text;

fn padded(frame: &[&str], tail: &[&str]) -> Vec<String> {
    let padding = (0..REPORT_BOUND).map(|index| format!("guest-binder: padding {index}"));
    frame
        .iter()
        .map(|line| (*line).to_owned())
        .chain(padding)
        .chain(tail.iter().map(|line| (*line).to_owned()))
        .collect()
}

fn overflows(lines: &[String]) -> bool {
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    overflowed(&lines)
}

/// The first `ready` is the handshake and each `exit` an exit report; every other report counts, a
/// later `ready` included, and a console of exactly [`REPORT_BOUND`] counted reports stays within it.
#[test]
fn a_console_overflows_past_the_report_bound_as_the_record_counts_it() {
    let frame = [
        "Linux version 6.1.0",
        "guest-binder: ready kernel=6.1.0",
        "running 1 test",
    ];
    assert_eq!(REPORT_BOUND, 256);
    assert!(!overflows(&padded(&frame, &["guest-binder: exit 0"])));
    assert!(!overflows(&padded(
        &frame,
        &["guest-binder: exit 0", "guest-binder: exit 1"]
    )));
    assert!(overflows(&padded(
        &frame,
        &["guest-binder: ready again", "guest-binder: exit 0"]
    )));
    assert!(overflows(&padded(
        &frame,
        &["test x ... guest-binder: one more", "guest-binder: exit 0"]
    )));
    assert!(
        overflows(&padded(&[], &["guest-binder: one more"])),
        "a console without a handshake counts every report"
    );
}

#[test]
fn a_later_ready_behind_a_handshake_of_no_facts_is_the_report_past_the_bound() {
    let lines = padded(&["guest-binder: ready"], &["guest-binder: ready"]);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(console_ready(&lines), Some(""));
    let entries = console_entries(&lines);
    assert_eq!(entries.first(), Some(&(Kind::Ready, "ready")));
    assert_eq!(entries.last(), Some(&(Kind::Report, "ready")));
    assert!(overflowed(&lines));
    assert!(!overflowed(&lines[..lines.len() - 1]));
}

fn drawn<'a>(lines: &'a [&'a str], count: &'a Cell<usize>) -> impl Iterator<Item = &'a str> {
    lines
        .iter()
        .copied()
        .inspect(move |_| count.set(count.get() + 1))
}

/// `drawn` adds one to `count` for each line a query takes, so a line read past the answer shows in
/// the count though the result stays the same.
#[test]
fn the_handshake_the_exit_and_the_overflow_draw_no_line_past_their_answer() {
    let count = Cell::new(0);
    let tail = ["guest-binder: exit 1"; 3];
    let mut lines = vec!["guest-binder: ready kernel=1"];
    lines.extend(tail);
    assert_eq!(first_ready(drawn(&lines, &count)), Some("kernel=1"));
    assert_eq!(count.replace(0), 1);
    assert_eq!(one_exit(drawn(&tail, &count)), None);
    assert_eq!(count.replace(0), 2);
    let malformed = ["guest-binder: exit zero", "guest-binder: exit 0"];
    assert_eq!(one_exit(drawn(&malformed, &count)), None);
    assert_eq!(count.replace(0), 1);
    let single = [
        "guest-binder: exit 0",
        "guest-binder: one",
        "guest-binder: two",
    ];
    assert_eq!(one_exit(drawn(&single, &count)), Some(0));
    assert_eq!(count.replace(0), 3);
    let reports = padded(&[], &["guest-binder: one more", "guest-binder: two more"]);
    let reports: Vec<&str> = reports.iter().map(String::as_str).collect();
    assert!(over_bound(drawn(&reports, &count)));
    assert_eq!(count.replace(0), REPORT_BOUND + 1);
    assert!(!over_bound(drawn(&reports[..REPORT_BOUND], &count)));
    assert_eq!(count.replace(0), REPORT_BOUND);
}

#[test]
fn a_fault_names_the_member_and_what_stands_there() {
    assert_eq!(
        namespace_ids(None).unwrap_err().to_string(),
        "the inventory's qemu is absent"
    );
}

/// One U+3000 ahead of `ready` counts among the five code points the facts drop, so `y` stays in them.
#[test]
fn the_handshake_s_facts_drop_five_code_points_and_the_exit_counts_one_report() {
    assert_eq!(
        console_ready(&["guest-binder: \u{3000}ready kernel=1"]),
        Some("y kernel=1")
    );
    assert_eq!(console_exit(&["guest-binder: exit 0"]), Some(0));
    assert_eq!(
        console_exit(&["guest-binder: exit 0", "guest-binder: exit zero"]),
        None
    );
}

#[test]
fn a_passing_summary_is_exactly_the_running_line_and_a_passing_result() {
    let result = format!("{PASSING} 0 filtered out");
    assert!(passing_summary(&["running 1 test", result.as_str()]));
    let third = ["running 1 test", result.as_str(), "test result: ok.", "x"];
    let summary = console_summary(&third);
    assert_eq!(summary, third[..3]);
    assert!(!passing_summary(&summary));
    assert!(!passing_summary(&[
        "running 1 test",
        result.as_str(),
        result.as_str()
    ]));
    let inner = format!("test result: {PASSING}");
    assert!(!passing_summary(&["running 1 test", inner.as_str()]));
    assert!(!passing_summary(&[result.as_str(), result.as_str()]));
}

fn ids(ids: &[&str]) -> Vec<Text> {
    ids.iter().map(|id| Text::from(*id)).collect()
}

const RELEASE_GAP: &str = "namespace witnesses must follow binder release";

#[test]
fn every_expected_witness_stands_behind_the_first_released() {
    let ids = ids(&["a"]);
    let late = ["namespace a passed", "released", "namespace tools ready"];
    assert_eq!(namespace_gaps(&late, &ids), [RELEASE_GAP]);
    let early = ["released", "namespace a passed", "namespace tools ready"];
    assert!(namespace_gaps(&early, &ids).is_empty());
}

/// The namespace reports hold the expected texts and the expected count of reports, so the mismatch
/// shows only in how often each text stands.
#[test]
fn the_namespace_witnesses_compare_with_their_repeats() {
    let ids = ids(&["a", "a"]);
    let twice = [
        "released",
        "namespace tools ready",
        "namespace tools ready",
        "namespace a passed",
    ];
    assert_eq!(
        namespace_gaps(&twice, &ids),
        [
            "namespace witnesses differ: expected ['namespace tools ready', 'namespace a passed', \
          'namespace a passed'], got ['namespace tools ready', 'namespace tools ready', \
          'namespace a passed']"
        ]
    );
    let passing = [
        "released",
        "namespace tools ready",
        "namespace a passed",
        "namespace a passed",
    ];
    assert!(namespace_gaps(&passing, &ids).is_empty());
}

#[test]
fn a_witness_matches_a_whole_report() {
    assert!(ordered(&REPORTS));
    for (at, near) in [
        (6, "released early"),
        (6, "released "),
        (6, "released\r"),
        (0, " default refused"),
        (0, "x default refused"),
    ] {
        let mut reports = REPORTS;
        reports[at] = near;
        assert!(!ordered(&reports), "{near:?}");
    }
    let ids = ids(&["a"]);
    for release in ["released early", "released ", "released\r"] {
        let near = [release, "namespace tools ready", "namespace a passed"];
        assert_eq!(namespace_gaps(&near, &ids), [RELEASE_GAP], "{release:?}");
    }
    let lookalikes = [
        " namespace a passed",
        "xnamespace tools ready",
        "released",
        "namespace tools ready",
        "namespace a passed",
    ];
    assert!(namespace_gaps(&lookalikes, &ids).is_empty());
}

/// `namespace_ids` keeps U+0378 literal in array and object ids; an interpreter on Unicode 13.0
/// tables, where U+0378 is unassigned, escapes it as `\u0378`.
#[test]
fn an_unassigned_code_point_of_an_id_that_is_no_text_stands_as_itself() {
    let qemu =
        json::parse("{\"namespace_cases\": [{\"id\": [\"\u{378}\"]}, {\"id\": {\"\u{378}\": 1}}]}")
            .expect("the entry is JSON");
    let found = namespace_ids(Some(&qemu)).expect("the entry gives ids");
    assert_eq!(found, ids(&["['\u{378}']", "{'\u{378}': 1}"]));
    let literal = [
        "released",
        "namespace tools ready",
        "namespace ['\u{378}'] passed",
        "namespace {'\u{378}': 1} passed",
    ];
    assert!(namespace_gaps(&literal, &found).is_empty());
    let escaped = [
        "released",
        "namespace tools ready",
        "namespace ['\\u0378'] passed",
        "namespace {'\\u0378': 1} passed",
    ];
    let gaps = namespace_gaps(&escaped, &found);
    assert!(
        gaps.len() == 1 && gaps[0].starts_with("namespace witnesses differ: "),
        "{gaps:?}"
    );
}

/// The mismatch sentence lists the first 32 reports that start with `namespace ` in the reports'
/// order and counts the rest, and it lists every expected witness.
#[test]
fn a_namespace_mismatch_lists_32_reports_and_counts_the_rest() {
    let ids = [Text::from("a")];
    let strays = |count: usize| -> Vec<String> {
        (0..count)
            .map(|at| format!("namespace stray {at}"))
            .collect()
    };
    let got = |listed: usize, rest: &str| {
        let quoted: Vec<String> = strays(listed)
            .iter()
            .map(|stray| format!("'{stray}'"))
            .collect();
        vec![format!(
            "namespace witnesses differ: expected ['namespace tools ready', 'namespace a \
             passed'], got [{}]{rest}",
            quoted.join(", ")
        )]
    };
    assert_eq!(namespace_gaps(&strays(32), &ids), got(32, ""));
    assert_eq!(namespace_gaps(&strays(33), &ids), got(32, " and 1 more"));
    assert_eq!(
        namespace_gaps(&strays(100_000), &ids),
        got(32, " and 99968 more")
    );
    let mut mixed = vec!["released".to_owned(), "bound".to_owned()];
    mixed.extend(strays(33));
    mixed.push("claimed".to_owned());
    assert_eq!(namespace_gaps(&mixed, &ids), got(32, " and 1 more"));

    let many: Vec<Text> = (0..40).map(|at| Text::from(format!("m{at}"))).collect();
    let expected: Vec<String> = std::iter::once("'namespace tools ready'".to_owned())
        .chain((0..40).map(|at| format!("'namespace m{at} passed'")))
        .collect();
    let gaps = namespace_gaps(&strays(33), &many);
    let opening = format!(
        "namespace witnesses differ: expected [{}], got ['namespace stray 0', ",
        expected.join(", ")
    );
    assert!(gaps[0].starts_with(&opening), "{}", gaps[0]);
    assert!(
        gaps[0].ends_with("'namespace stray 31'] and 1 more"),
        "{}",
        gaps[0]
    );
}

/// `over_lines` holds from one line past 1,048,576 on. It counts the lines of `console_lines`, a
/// line cut at its character bound among them, and asks the allocator for no byte.
#[test]
fn over_lines_holds_one_line_past_the_bound_and_keeps_no_line() {
    const LINES: usize = 1_048_576;
    let counted = |text: &str| crate::heap::asked(|| over_lines(text));
    let at = "\n".repeat(LINES);
    assert_eq!(console_lines(&at).len(), LINES);
    assert_eq!(counted(&at), (false, 0));
    assert_eq!(counted(&format!("{at}x")), (true, 0));
    let cut = |feeds: usize| format!("{}{}", "x".repeat(2 * LINE_CHARS), "\n".repeat(feeds));
    assert_eq!(console_lines(&cut(LINES - 2)).len(), LINES);
    assert_eq!(counted(&cut(LINES - 2)), (false, 0));
    assert_eq!(counted(&cut(LINES - 1)), (true, 0));
    assert_eq!(counted(""), (false, 0));
}
