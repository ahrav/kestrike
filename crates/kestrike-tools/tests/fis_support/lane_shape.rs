use kestrike_tools::hardware_lane::{ENVELOPE_FIELDS, MAPPINGS_FORMAT, identity_lines};
use kestrike_tools::json::{Object, Text, Value};

use super::role_aws::{object, string};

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

pub(crate) fn mappings_format() -> String {
    MAPPINGS_FORMAT[1].to_owned()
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
