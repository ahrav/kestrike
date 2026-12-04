use std::fs;

use kestrike_tools::hardware_lane::{ENVELOPE_FIELDS, identity_lines};
use kestrike_tools::json::{Object, Text, Value};

use super::role_aws::{object, string};
use super::tree;

pub(crate) const BDF: &str = "0000:00:1f.0";

pub(crate) fn envelope() -> Value {
    object(vec![
        ("version", Value::Integer(1u64.into())),
        ("section", string("hardware")),
    ])
}

pub(crate) fn case_arguments(id: &str) -> [String; 5] {
    [
        "--exact".to_owned(),
        id.to_owned(),
        "--test-threads=1".to_owned(),
        "--ignored".to_owned(),
        "--nocapture".to_owned(),
    ]
}

/// The mappings format the checkout's lane judges, as `scripts/hardware-lane.py` states it.
pub(crate) fn mappings_format() -> String {
    let path = tree().join("scripts/hardware-lane.py");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} does not read: {error}", path.display()));
    quoted_format(&text).unwrap_or_else(|fault| panic!("{} {fault}", path.display()))
}

/// The text between the quotes of the one line of `text` that starts `MAPPINGS_FORMAT = "`.
fn quoted_format(text: &str) -> Result<String, String> {
    const START: &str = "MAPPINGS_FORMAT = \"";
    let lines: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix(START))
        .collect();
    let [rest] = lines[..] else {
        return Err(format!(
            "holds {} lines that start `{START}`, not one",
            lines.len()
        ));
    };
    match rest.split_once('"') {
        Some((format, _)) => Ok(format.to_owned()),
        None => Err(format!(
            "holds a line that starts `{START}` and closes no quote"
        )),
    }
}

#[test]
fn the_mappings_format_is_the_quoted_text_of_the_one_line_that_states_it() {
    assert_eq!(
        quoted_format("A = 1\nMAPPINGS_FORMAT = \"4\"\nB = 2\n"),
        Ok("4".to_owned())
    );
    assert_eq!(
        quoted_format("MAPPINGS_FORMAT = \"3\"  # a note\n"),
        Ok("3".to_owned())
    );
    for (text, fault) in [
        ("A = 1\n", "holds 0 lines"),
        (" MAPPINGS_FORMAT = \"3\"\n", "holds 0 lines"),
        (
            "MAPPINGS_FORMAT = \"3\"\nMAPPINGS_FORMAT = \"4\"\n",
            "holds 2 lines",
        ),
        ("MAPPINGS_FORMAT = \"3\n", "closes no quote"),
    ] {
        let error = quoted_format(text).expect_err(text);
        assert!(error.contains(fault), "{text:?}: {error}");
    }
}

pub(crate) fn approved_envelope(machine: &Text) -> Value {
    let mut envelope = Object::new();
    for field in ENVELOPE_FIELDS {
        envelope.insert(field, string(&format!("test {field}")));
    }
    envelope.insert("cpu_features", Value::Array(vec![string("fpu")]));
    let mut family = Object::new();
    for line in identity_lines(machine) {
        family.insert(*line, string(&format!("test {line}")));
    }
    envelope.insert("cpu_family", Value::Object(family));
    envelope.insert("devices", object(vec![(BDF, string("0x1d0f:0x8061"))]));
    Value::Object(envelope)
}
