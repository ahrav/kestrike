//! The second judgment starts a judge after every catalog record passes the shape rule.

use std::path::{Path, PathBuf};

use super::{Checkout, Rejudges};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::quint_cases::Runner;
use crate::verify_receipts::rejudge::{Expectation, recredit};
use crate::verify_receipts::starts::Starts;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn record(id: &str, job: &str, tests: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "{job}", "tests": {tests}, "controls": [], "reference": "r"}}"#
    )
}

fn second(records: &str) -> Vec<String> {
    let top = checkout();
    let evidence = Scratch::new("verify-receipts-rejudges");
    let inventory = json::parse(r#"{"qualified": {"fuzz": {"rows": []}}}"#).unwrap();
    let judges = Rejudges {
        checkout: Ok(Checkout {
            top: &top,
            quint: Runner::new(Starts::own(&top)),
            catalog: json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap(),
            inventory: inventory.clone(),
            fuzz: vec![Text::from("fuzz")],
            qualified: Vec::new(),
        }),
        starts: Starts::own(&top),
    };
    let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
    let expected = Expectation {
        top: &top,
        inventory: &inventory,
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let Value::Object(saved) = json::parse(r#"{"job": "fuzz", "module": null}"#).unwrap() else {
        panic!("no receipt");
    };
    recredit(&judges, &expected, &saved, &evidence.0)
        .expect("the lane is judged again")
        .iter()
        .map(|refused| format!("{} {}", refused.code, json::line(&refused.record)))
        .collect()
}

#[test]
fn the_second_judgment_holds_each_catalog_record_to_the_shape_rule_ahead_of_every_judge() {
    // The fuzz lane's record names no test and no control, which the rule admits for a fuzz
    // lane. The empty evidence derives a skipped run, so credit refuses the lane on its own.
    let fuzz = record("R1", "fuzz", "[]");
    let credit = second(&format!("[{fuzz}]"));
    assert!(credit.contains(&"skipped null".to_owned()), "{credit:?}");
    for refused in &credit {
        assert!(
            !refused.starts_with("malformed-record") && !refused.starts_with("uncovered-lane"),
            "{credit:?}"
        );
    }
    let tested = record("R3", "campaigns", r#"["a::one"]"#);
    assert_eq!(second(&format!("[{fuzz}, {tested}]")), credit);
    let bare = record("R2", "campaigns", "[]");
    assert_eq!(
        second(&format!("[{fuzz}, {bare}]")),
        [r#"malformed-record "R2""#]
    );
    assert_eq!(
        second(&format!(r#"[{fuzz}, "a text", {{"id": "R4"}}, {bare}]"#)),
        [
            "malformed-record 1",
            r#"malformed-record "R4""#,
            r#"malformed-record "R2""#
        ]
    );
    assert_eq!(
        second(r#"{"x": 1, "y": 2}"#),
        ["malformed-record 0", "malformed-record 1"]
    );
    // A `records` member that is no list, object or text cannot be read.
    assert_eq!(second("null"), ["unbound-input null"]);
}
