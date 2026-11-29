//! The support against the values of the gate's self-test, recorded at the base under Python 3.9.25
//! (`python3 -I`): the members the filled manifest sets, every other member the committed manifest's read
//! in place, and each constant; and the committed catalog's ids against a plain walk of the file.

use std::collections::BTreeSet;

use super::{
    BUILD, CAMPAIGN, CANDIDATE, CELL, DIGEST, MAIN, RATE, REQUESTS, SEED, document, filled, ids,
};
use crate::hit_gate::OBLIGATIONS;
use crate::json::{self, Value};
use crate::text::Text;

/// The `/`-joined path of each member `filled` sets, with its value as `json.dumps` writes it.
#[rustfmt::skip]
const SET: [(&str, &str); 6] = [
    ("platforms/x86_64-nitro-ebs/supported", "true"),
    ("qualification/offered_rate", "2000"),
    ("qualification/build_environment", r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "3"}"#),
    ("qualification/protocol", r#"{"null_blocks": 2, "blocks": 2, "repeats": 1, "requests": 25000, "max_lag_us": 1000, "position_hits": 1000, "max_non_hits": 100, "band_coverage": 0.5, "tolerance_ms": {"p90": 0.05, "p99": 0.2}}"#),
    ("qualification/recovery/n_max", "268435456"),
    ("qualification/preservation/qualified", "true"),
];

fn at<'a>(value: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('/').fold(value, |value, key| match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{path} stands")),
        other => panic!("{path} reads an object, not {other:?}"),
    })
}

/// `filled` sets each recorded member to its recorded value in place, removes `blocked` from each
/// workload, and leaves every other member of the committed manifest as it stands.
#[test]
fn the_support_holds_the_self_tests_values() {
    let found = filled();
    let mut expected = document();
    for (path, value) in SET {
        *at(&mut expected, path) = json::parse(value).expect("a recorded value is JSON");
    }
    let Value::Object(workloads) = at(&mut expected, "qualification/workloads") else {
        panic!("the workloads are an object");
    };
    let names: Vec<String> = workloads
        .iter()
        .map(|(name, _)| name.to_str().expect("a name is UTF-8").to_owned())
        .collect();
    for name in names {
        let Some(Value::Object(workload)) = workloads.get_mut(&name) else {
            panic!("workload {name} is an object");
        };
        workload
            .remove("blocked")
            .unwrap_or_else(|| panic!("workload {name} is blocked"));
    }
    assert_eq!(found, expected);
    for (path, value) in SET {
        let mut found = found.clone();
        assert_eq!(json::line(at(&mut found, path)), value, "{path}");
    }
    assert_eq!(MAIN, "a".repeat(40));
    assert_eq!(CANDIDATE, "b".repeat(40));
    assert_eq!(DIGEST, "d".repeat(64));
    assert_eq!(SEED, 16_124_867_073_825_663_251);
    assert_eq!(CAMPAIGN, "hit-gate-dfc7092ba1c56913");
    assert_eq!(CELL, ("request-weighted", "idle", 0));
    assert_eq!((RATE, REQUESTS), (2000, 25_000));
    assert_eq!(BUILD, [("CARGO_PROFILE_DEV_OPT_LEVEL", "3")]);
    let catalog = std::fs::read(super::top().join(OBLIGATIONS)).expect("the catalog reads");
    let catalog = json::parse(std::str::from_utf8(&catalog).expect("UTF-8")).expect("JSON");
    let Some(Value::Array(records)) = (match &catalog {
        Value::Object(top) => top.get("records"),
        _ => None,
    }) else {
        panic!("the catalog holds an array of records");
    };
    let text = |id: &Value| match id {
        Value::String(text) => text.clone(),
        other => panic!("a committed id is a string, not {other:?}"),
    };
    let walked: BTreeSet<Text> = records
        .iter()
        .map(|record| match record {
            Value::Object(record) => text(record.get("id").expect("a record holds an id")),
            other => panic!("a record is an object, not {other:?}"),
        })
        .collect();
    let found: BTreeSet<Text> = ids().iter().map(text).collect();
    assert_eq!(found, walked);
    assert_eq!(ids().len(), walked.len(), "each id is one member");
}
