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
    for (input, id) in [
        ("scripts/verify-receipts.py", blob),
        (
            "scripts/test-inventory.json",
            "1f2cbda455125d9f6ae4ee1ec1dea054e6effdb6",
        ),
        (
            "scripts/rust-lane.sh",
            "6317962a640b27c4fd9409834ab7e61f0e76aa01",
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
