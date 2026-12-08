use super::seconds;
use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Object, Text, Value};

/// 2026-11-20T22:58:00Z.
fn fixed() -> i64 {
    1_795_215_480
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

#[test]
fn seconds_counts_from_the_epoch_through_leap_days_and_before_it() {
    assert_eq!(seconds("1970-01-01T00:00:00Z"), 0);
    assert_eq!(seconds("2026-11-20T22:58:00Z"), fixed());
    assert_eq!(
        seconds("2024-03-01T00:00:00Z") - seconds("2024-02-28T00:00:00Z"),
        2 * 86_400
    );
    assert_eq!(seconds("1969-12-31T23:59:59Z"), -1);
    assert_eq!(seconds("0001-01-01T00:00:00Z"), -62_135_596_800);
}

#[test]
fn stamp_takes_a_time_one_day_ahead_of_the_clock_and_refuses_one_second_more() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(fixed);
    assert!(checker.stamp(&string("2026-11-21T22:58:00Z")));
    assert!(!checker.stamp(&string("2026-11-21T22:58:01Z")));
    assert!(checker.stamp(&string("0001-01-01T00:00:00Z")));
    assert!(!checker.stamp(&string("9999-12-31T23:59:59Z")));
    assert!(!checker.stamp(&string("2026-02-29T00:00:00Z")));
}

#[test]
fn stale_ends_the_check_for_a_mapped_path_with_a_nul() {
    let ledger = r#"{"scenarios": [{"id": "s", "judge": "j.py", "invariants": []}]}"#;
    let Value::Object(doc) = json::parse(ledger).expect("JSON") else {
        panic!("an object");
    };
    let args = Arguments {
        root: Some(Text::from("/")),
        ..Arguments::default()
    };
    let mut checker = Checker::new(doc.clone(), args);
    let row = checker
        .scenarios()
        .get(&Text::from("s"))
        .expect("the row")
        .clone();
    let receipt = format!(
        r#"{{"scenario": "s", "rows": {{"s": "{}"}}, "command": ["j.py"],
            "judge": {{"a\u0000b": "{}", "j.py": "{}"}}, "harness": {{}}}}"#,
        crate::chaos_judges::core::row_digest(&row),
        "0".repeat(64),
        "0".repeat(64)
    );
    let Value::Object(receipt) = json::parse(&receipt).expect("JSON") else {
        panic!("an object");
    };
    let refused = checker
        .stale(&Text::from("s"), &receipt)
        .expect_err("a NUL in a mapped path");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte"
    );
}
