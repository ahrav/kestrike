//! The gate's self-test under Python 3.9.25 (`python3 -I`) supplies the expected values for fields that
//! `filled` sets and for the constants. The committed manifest supplies the expected values for all
//! remaining fields.

use super::{
    BUILD, CAMPAIGN, CANDIDATE, CELL, DIGEST, MAIN, RATE, REQUESTS, SEED, document, filled,
};
use crate::json::{self, Value};
use crate::python::hexdigest;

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
    let hashed = hexdigest(format!("{DIGEST}/{MAIN}/{CANDIDATE}").as_bytes());
    assert_eq!(
        SEED,
        u64::from_str_radix(&hashed[..16], 16).expect("hex digits")
    );
    assert_eq!(CAMPAIGN, format!("hit-gate-{SEED:016x}"));
    assert_eq!(CELL, ("request-weighted", "idle", 0));
    assert_eq!((RATE, REQUESTS), (2000, 25_000));
    assert_eq!(BUILD, [("CARGO_PROFILE_DEV_OPT_LEVEL", "3")]);
}
