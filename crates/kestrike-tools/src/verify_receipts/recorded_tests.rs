//! Each row compares the exit and the two streams independently.

use super::test_support::*;
use crate::json::Value;
use std::collections::BTreeSet;

fn byte(v: &Value) -> u8 {
    let Value::Integer(n) = v else {
        panic!("expected byte")
    };
    n.to_string().parse().unwrap()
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
        let reference = field(r, "script");
        let expected = match (object(r).get("difference"), object(r).get("tool")) {
            (None, None) => reference,
            (Some(reason), Some(tool)) => {
                assert!(!ascii_or_utf8(reason).is_empty(), "{name}");
                assert_ne!(tool, reference, "{name}");
                tool
            }
            _ => panic!("incomplete difference in {name}"),
        };
        assert_eq!(code, byte(field(expected, "code")), "{name}");
        assert_eq!(
            out,
            ascii_or_utf8(field(expected, "stdout")),
            "{name}: stdout"
        );
        assert_eq!(
            err,
            ascii_or_utf8(field(expected, "stderr")),
            "{name}: stderr"
        );
    }
    assert_eq!(names.len(), 67);
}

#[test]
fn recorder_identifies_the_script_and_its_inputs() {
    let header = field(&DOCUMENT, "recorded");
    let blob = "8fff930e2d2b78ac0d9b951514e846dfb4b4e927";
    assert_eq!(
        ascii_or_utf8(field(header, "commit")),
        "04b143d843a23450d71120aa60df7e1cd2470d64"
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
    let command = ascii_or_utf8(field(header, "command"));
    assert!(
        command
            .starts_with("env -i PATH=/usr/bin:/bin python3 -I -B recorder.py OUT COMMIT SCRATCH")
    );
    assert!(command.contains("RESULTS"));
    assert!(ascii_or_utf8(field(header, "program")).contains("'git', '--no-replace-objects'"));
}
