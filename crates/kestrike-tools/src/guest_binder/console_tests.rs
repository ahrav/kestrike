use super::{
    Fault, REPORT_BOUND, console_exit, console_lines, console_ready, namespace_ids, overflowed,
};
use crate::json::{self, Value};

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

fn fault_of(qemu: &str) -> Fault {
    let inventory = json::parse(&format!("{{\"qemu\": {qemu}}}")).expect("the inventory is JSON");
    let Value::Object(inventory) = inventory else {
        panic!("the inventory is an object");
    };
    namespace_ids(inventory.get("qemu")).expect_err("the entry gives no ids")
}

#[test]
fn a_fault_names_the_member_and_what_stands_there() {
    assert_eq!(
        namespace_ids(None).unwrap_err().to_string(),
        "the inventory's qemu is absent"
    );
    for (qemu, member, found) in [
        ("null", "qemu", "null"),
        ("[]", "qemu", "an array"),
        ("{}", "qemu.namespace_cases", "absent"),
        (
            r#"{"namespace_cases": 5}"#,
            "qemu.namespace_cases",
            "a number",
        ),
        (
            r#"{"namespace_cases": true}"#,
            "qemu.namespace_cases",
            "a boolean",
        ),
        (
            r#"{"namespace_cases": "ab"}"#,
            "qemu.namespace_cases",
            "a text",
        ),
        (
            r#"{"namespace_cases": {"id": "a"}}"#,
            "qemu.namespace_cases",
            "an object",
        ),
        (
            r#"{"namespace_cases": [{"id": "a"}, 5]}"#,
            "qemu.namespace_cases[1]",
            "a number",
        ),
        (
            r#"{"namespace_cases": [{"id": "a"}, {}]}"#,
            "qemu.namespace_cases[1].id",
            "absent",
        ),
    ] {
        let fault = fault_of(qemu);
        assert_eq!((fault.member(), fault.found()), (member, found), "{qemu}");
    }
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
    assert_eq!(console_exit(&["guest-binder: exit \u{ff11}"]), None);
}
