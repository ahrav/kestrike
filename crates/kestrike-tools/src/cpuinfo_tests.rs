//! The recorded rows hold what the Python reproducer's readers gave for each text, machine and
//! processor word.

use std::path::Path;
use std::sync::LazyLock;

use super::{cpu_features, cpu_identity, cpu_model, cpu_records};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("hardware_host/facts_recorded.json"))
        .expect("the recorded document is JSON")
});

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {row:?} holds {key}"))
}

fn text(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        other => panic!("a text, not {other:?}"),
    }
}

fn texts(items: impl IntoIterator<Item = Text>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}

#[test]
fn each_recorded_cpuinfo_text_gives_the_recorded_records_features_identity_and_model() {
    let Value::Object(document) = &*RECORDED else {
        panic!("the recorded document is an object");
    };
    let Some(Value::Array(rows)) = document.get("cpuinfo") else {
        panic!("the recorded document holds cpuinfo rows");
    };
    let proc = Path::new("/nonexistent-proc");
    let mut failed = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let Value::Object(row) = row else {
            panic!("a recorded row is an object");
        };
        let cpuinfo = text(member(row, "text"));
        let machine = text(member(row, "machine"));
        let records = Value::Array(
            cpu_records(&cpuinfo)
                .into_iter()
                .map(|record| {
                    Value::Array(
                        record
                            .into_iter()
                            .map(|(key, value)| texts([key, value]))
                            .collect(),
                    )
                })
                .collect(),
        );
        let identity = cpu_identity(&cpuinfo, &machine).map_or(Value::Null, |lines| {
            let mut identity = Object::new();
            for (name, value) in lines {
                identity.insert(name, Value::String(value));
            }
            Value::Object(identity)
        });
        let model = cpu_model(
            Some(&cpuinfo),
            proc,
            &machine,
            &text(member(row, "processor")),
        )
        .expect("a given text is read");
        let found = [
            ("records", records),
            ("features", texts(cpu_features(&cpuinfo))),
            ("identity", identity),
            ("model", Value::String(model)),
        ];
        for (key, value) in found {
            if *member(row, key) != value {
                failed.push(format!(
                    "row {at} {key}: {value:?}, recorded {:?}",
                    member(row, key)
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(rows.len(), 330);
}
