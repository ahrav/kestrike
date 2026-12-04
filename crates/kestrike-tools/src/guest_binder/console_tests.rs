use super::{
    PASSING, REPORT_BOUND, REPORTS, console_exit, console_lines, console_ready, namespace_gaps,
    namespace_ids, ordered, overflowed, passing_summary,
};
use crate::json::{self, Value};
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
fn a_fault_names_the_member_and_what_stands_there() {
    assert_eq!(
        namespace_ids(None).unwrap_err().to_string(),
        "the inventory's qemu is absent"
    );
}

/// The cut after [`super::LINE_CHARS`] characters counts code points: 65,536 characters of four bytes
/// each and a line feed are one full line and an empty one.
#[test]
fn a_line_is_cut_after_its_character_bound_in_code_points() {
    let wide = "\u{1f600}".repeat(super::LINE_CHARS);
    let text = format!("{wide}\n");
    assert_eq!(console_lines(&text), [wide.as_str(), ""]);
    let shorter = format!("{}\n", &wide[4..]);
    assert_eq!(console_lines(&shorter), [&wide[4..]]);
}

#[test]
fn the_handshake_s_facts_drop_five_code_points_and_the_exit_counts_one_report() {
    assert_eq!(
        console_ready(&["guest-binder: \u{3000}ready kernel=1"]),
        Some("y kernel=1")
    );
    assert_eq!(console_exit(&["guest-binder: exit -0"]), Some(0));
    assert_eq!(console_exit(&["guest-binder: exit 007"]), Some(7));
    assert_eq!(
        console_exit(&["guest-binder: exit 0", "guest-binder: exit 0"]),
        None
    );
    assert_eq!(console_exit(&["guest-binder: exit 0"]), Some(0));
    assert_eq!(
        console_exit(&["guest-binder: exit 0", "guest-binder: exit zero"]),
        None
    );
    assert_eq!(console_exit(&["guest-binder: exit \u{ff11}"]), None);
}

#[test]
fn a_passing_summary_is_exactly_the_running_line_and_a_passing_result() {
    let result = format!("{PASSING} 0 filtered out");
    assert!(passing_summary(&["running 1 test", result.as_str()]));
    assert!(!passing_summary(&[
        "running 1 test",
        result.as_str(),
        "test result: ok."
    ]));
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

#[test]
fn a_witness_matches_a_whole_report() {
    assert!(ordered(&REPORTS));
    for (at, near) in [
        (6, "released early"),
        (0, " default refused"),
        (0, "x default refused"),
    ] {
        let mut reports = REPORTS;
        reports[at] = near;
        assert!(!ordered(&reports), "{near:?}");
    }
    let ids = ids(&["a"]);
    let near = [
        "released early",
        "namespace tools ready",
        "namespace a passed",
    ];
    assert_eq!(namespace_gaps(&near, &ids), [RELEASE_GAP]);
}

/// `namespace_ids` keeps U+0378 literal in array and object ids; an interpreter on Unicode 13.0
/// tables, where U+0378 is unassigned, escapes it as `\u0378`.
#[test]
fn an_unassigned_code_point_of_an_id_that_is_no_text_stands_as_itself() {
    let inventory = json::parse(
        "{\"qemu\": {\"namespace_cases\": [{\"id\": [\"\u{378}\"]}, {\"id\": {\"\u{378}\": 1}}]}}",
    )
    .expect("the inventory is JSON");
    let Value::Object(inventory) = inventory else {
        panic!("the inventory is an object");
    };
    let found = namespace_ids(inventory.get("qemu")).expect("the entry gives ids");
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
