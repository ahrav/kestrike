//! Each row compares the exit and the two streams independently.

use super::test_support::{DOCUMENT, ascii_or_utf8, execute, field, items, object};
use crate::json::Value;
use std::collections::BTreeSet;

fn byte(v: &Value) -> u8 {
    let Value::Integer(n) = v else {
        panic!("expected byte")
    };
    n.to_string().parse().unwrap()
}

fn observation(v: &Value) -> Option<(u8, &str, &str)> {
    let obj = object(v);
    Some((
        byte(obj.get("code")?),
        ascii_or_utf8(obj.get("stdout")?),
        ascii_or_utf8(obj.get("stderr")?),
    ))
}

#[test]
fn an_observation_requires_both_streams_and_ignores_member_order() {
    let parse = |s| crate::json::parse(s).unwrap();
    let complete = parse(r#"{"code":1,"stdout":"out","stderr":"err"}"#);
    let reordered = parse(r#"{"stderr":"err","code":1,"stdout":"out"}"#);
    assert_eq!(observation(&complete), Some((1, "out", "err")));
    assert_eq!(observation(&complete), observation(&reordered));
    assert_eq!(observation(&parse(r#"{"code":1,"stdout":"out"}"#)), None);
}

#[test]
fn every_recorded_command_has_its_exit_and_streams() {
    let mut names = BTreeSet::new();
    for r in items(field(&DOCUMENT, "rows")) {
        let name = ascii_or_utf8(field(r, "name"));
        assert!(names.insert(name), "duplicate {name}");
        let words: Vec<_> = items(field(r, "args")).iter().map(ascii_or_utf8).collect();
        let raw = match field(r, "results") {
            Value::Null => None,
            Value::Array(bytes) => Some(bytes.iter().map(byte).collect()),
            text => Some(ascii_or_utf8(text).as_bytes().to_vec()),
        };
        let (code, out, err) = execute(&words, raw.as_deref());
        let reference = observation(field(r, "script")).expect("incomplete script observation");
        let expected = match (object(r).get("difference"), object(r).get("tool")) {
            (None, None) => reference,
            (Some(reason), Some(tool)) => {
                assert!(!ascii_or_utf8(reason).is_empty(), "{name}");
                let tool = observation(tool).expect("incomplete tool observation");
                assert_ne!(tool, reference, "{name}");
                assert!(
                    reference.0 == 0 || tool.0 != 0,
                    "{name} changes a refusal to a pass"
                );
                tool
            }
            _ => panic!("incomplete difference in {name}"),
        };
        assert_eq!(code, expected.0, "{name}");
        assert_eq!(out, expected.1, "{name}: stdout");
        assert_eq!(err, expected.2, "{name}: stderr");
    }
    assert_eq!(names.len(), 133);
}

#[test]
fn recorder_identifies_the_script_and_its_inputs() {
    let header = field(&DOCUMENT, "recorded");
    let blob = "ea99c4eb169da489477a3c1d69978220d9025f2f";
    assert_eq!(
        ascii_or_utf8(field(header, "commit")),
        "021577719611a59aeb115293ef7c083f12c83857"
    );
    assert_eq!(ascii_or_utf8(field(header, "script")), blob);
    assert_eq!(
        ascii_or_utf8(field(
            field(header, "modules"),
            "scripts/verify-receipts.py"
        )),
        blob
    );
    assert_eq!(ascii_or_utf8(field(header, "python")), "3.9.25");
    for (input, id) in [
        ("scripts/verify-receipts.py", blob),
        (
            "scripts/test-inventory.json",
            "f0c35d3f366f69e6a1480c6a960c8b08156a788c",
        ),
        (
            "scripts/rust-lane.sh",
            "fa72b2ad9d02a92af8f00fe91d8350d41d859d09",
        ),
    ] {
        assert_eq!(ascii_or_utf8(field(field(header, "inputs"), input)), id);
    }
    let command = ascii_or_utf8(field(header, "command"));
    assert!(
        command
            .starts_with("env -i PATH=/usr/bin:/bin python3 -I -B recorder.py OUT COMMIT SCRATCH")
    );
    assert!(command.contains("RESULTS"));
    assert!(ascii_or_utf8(field(header, "program")).contains("'git', '--no-replace-objects'"));
}

/// A held text runs from the one line that starts with its head to the next line that starts at column 0.
const HELD: [&str; 12] = [
    "EVENT_HEAVY = ",
    "PULL_REQUEST_ACTIONS = ",
    "FAST_JOBS = ",
    "HEAVY_JOBS = ",
    "ADVISORY_JOBS = ",
    "ADVISORY_RESULTS = ",
    "PENDING_JOBS = ",
    "ADMITTED, REFUSED, CRASHED = ",
    "def selected_jobs(",
    "def gate_command(",
    "def emit(",
    "def main(",
];

fn held_text(lines: &[&str], head: &str) -> String {
    let mut starts = (0..lines.len()).filter(|&at| lines[at].starts_with(head));
    let (Some(at), None) = (starts.next(), starts.next()) else {
        panic!("{head} starts no line or several")
    };
    let indented = |line: &&&str| line.is_empty() || line.starts_with([' ', '\t']);
    let end = at + 1 + lines[at + 1..].iter().take_while(indented).count();
    lines[at..end]
        .iter()
        .flat_map(|line| [*line, "\n"])
        .collect()
}

#[test]
fn the_checkout_holds_the_gate_text_the_rows_ran_through() {
    let script = include_str!("../../../../scripts/verify-receipts.py");
    let lines: Vec<_> = script.split('\n').collect();
    let joined: String = HELD.iter().map(|head| held_text(&lines, head)).collect();
    assert_eq!(
        crate::python::hexdigest(joined.as_bytes()),
        ascii_or_utf8(field(field(&DOCUMENT, "recorded"), "gate_text")),
        "a held text of scripts/verify-receipts.py differs from the script the rows ran through"
    );
}
