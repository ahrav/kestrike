//! For class `panic` and a key starting with `panic: `, `test_source_panic` recognizes `tests` and
//! `*_tests` directories anywhere in the path, checkout ancestors included, and the file names `tests.rs`
//! and `*_tests.rs`.

use std::fs;
use std::path::Path;

use super::test_source_panic;
use crate::json::{self, Value};
use crate::text::Text;

const ROWS: &[(&str, &str, bool)] = &[
    (
        "panic",
        "panic: crates/kestrike-tools/tests/plant_runner/fixture.rs:10:5",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike-tools/src/plant_runner/fixture.rs:10:5",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history_tests/fleet/cycles.rs:1631:9",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history/fleet/cycles.rs:1631:9",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/tests.rs:12:3",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/unwind.rs:12:3",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put.rs:130:39",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/storage/owner_fixture.rs:482:10",
        false,
    ),
    (
        "panic",
        "panic: /home/tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: /srv/a_tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    ("panic", "panic: crates/kestrike/src/contests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/contests/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/testsuite/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests_of/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs.bak:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs.bak:1:1",
        false,
    ),
    ("panic", "panic: tests/put.rs:1:1", true),
    ("panic", "panic: a_tests/put.rs:1:1", true),
    ("panic", "panic: tests.rs:1:1", true),
    ("panic", "panic: put_tests.rs:1:1", true),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests_data/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_test.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/test.rs:1:1", false),
    ("panic", "panic: crates/kestrike/test/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/put_test/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/Tests/put.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/Put_Tests/put.rs:1:1",
        false,
    ),
    ("panic", "panic: crates/kestrike/src/Tests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_Tests.rs:1:1",
        false,
    ),
    (
        "panic",
        "crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    ("panic", "tests/put.rs:1:1", false),
    ("panic", "panic: /build:ci/tests/check.rs:17:4", false),
    ("panic", "panic: an unknown location", false),
    ("panic", "panic: h", false),
    ("panic", "panic: ", false),
    ("panic", "panic: crates/kestrike/src/net/", false),
    ("panic", "panic: crates/kestrike-tools/", false),
    ("panic", "panic: crates/kestrike-tools/te", false),
    ("panic", "panic: crates/kestrike-tools/tests", false),
    ("panic", "panic: crates/kestrike-tools/tests/", true),
    ("panic", "panic: crates/kestrike/src/net/put_tests.rs", true),
    ("panic", "panic: crates/kestrike/src/net/put_te", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests.r", false),
    ("panic", "panic: crates/kestrike/src/tests.r", false),
    ("panic", "other", false),
    (
        "panic",
        "violation: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "violation: crates/kestrike-tools/tests/plants.rs",
        false,
    ),
    ("violation", "violation: reads stale bytes", false),
];

#[test]
fn each_key_reads_its_source() {
    for &(class, key, test_source) in ROWS {
        assert_eq!(
            test_source_panic(class.as_bytes(), key.as_bytes()),
            test_source,
            "{class} {key}"
        );
    }
}

fn caught_in_a_test_source(score: &str) -> Vec<Text> {
    let Ok(Value::Object(score)) = json::parse_unique(score) else {
        panic!("the score is one JSON object");
    };
    let Some(Value::Array(plants)) = score.get("plants") else {
        panic!("the score lists its plants");
    };
    let mut ids = Vec::new();
    for plant in plants {
        let Value::Object(plant) = plant else {
            panic!("each entry is an object");
        };
        if !matches!(plant.get("result"), Some(Value::String(result)) if *result == "caught") {
            continue;
        }
        let Some(Value::Object(suspect)) = plant.get("suspect") else {
            panic!("a caught entry holds its suspect");
        };
        let (Some(Value::String(id)), Some(Value::String(key))) =
            (plant.get("id"), suspect.get("key"))
        else {
            panic!("a caught entry holds its id and its suspect's key");
        };
        let class_ahead_of_colon = key
            .as_bytes()
            .split(|byte| *byte == b':')
            .next()
            .unwrap_or_default();
        if test_source_panic(class_ahead_of_colon, key.as_bytes()) {
            ids.push(id.clone());
        }
    }
    ids
}

#[test]
fn no_stored_catch_is_a_panic_in_a_test_source() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/plants/score.json");
    let stored = fs::read_to_string(&path).expect("the stored score reads");
    assert_eq!(caught_in_a_test_source(&stored), Vec::<Text>::new());
    let caught = |id: &str, key: &str| {
        format!(r#"{{"id": "{id}", "result": "caught", "suspect": {{"key": "{key}"}}}}"#)
    };
    let planted = format!(
        r#"{{"plants": [{}, {}, {}, {{"id": "missed", "result": "missed"}}]}}"#,
        caught(
            "fixture",
            "panic: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
        caught("production", "panic: crates/kestrike/src/net/put.rs:130:39"),
        caught(
            "violation",
            "violation: crates/kestrike/src/net/put_tests.rs:130:39"
        ),
    );
    assert_eq!(caught_in_a_test_source(&planted), [Text::from("fixture")]);
}
