use serde_json::{Value, json};

use super::*;

const NOW: u64 = 100_000;
const INTERVAL: u64 = 60;

fn stored_at(record: &Value, observed: u64) -> Reading {
    Reading {
        object: Object::Read(record.to_string().into_bytes()),
        observed,
    }
}

fn record(outcome: &str, written: u64) -> Value {
    json!({
        "format": 1, "written": written, "interval": INTERVAL, "head": "a".repeat(40),
        "outcome": outcome, "reason": null,
    })
}

fn judged(record: &Value) -> (Value, Raised) {
    let (row, raised) = publisher(&stored_at(record, NOW), NOW);
    (serde_json::to_value(row).expect("a row"), raised)
}

fn missing(reason: &str) -> Raised {
    Raised::Missing(reason.to_owned())
}

#[test]
fn a_publishers_record_is_stale_past_two_intervals_and_one_puts_wait() {
    assert_eq!(publish::stale_after(INTERVAL), 240, "2 * 60 + 120");
    assert_eq!(publish::stale_after(u64::MAX), u64::MAX);
    for outcome in ["published", "current", "running"] {
        for (age, stale) in [(0, false), (INTERVAL, false), (240, false), (241, true)] {
            let (row, raised) = judged(&record(outcome, NOW - age));
            assert_eq!(row["stale"], stale, "{outcome} at age {age}");
            assert_eq!(
                matches!(raised, Raised::Flagged(_)),
                stale,
                "{outcome} at age {age}: {raised:?}"
            );
        }
    }
    let (row, raised) = judged(&record("published", NOW - 241));
    assert_eq!(
        raised,
        Raised::Flagged(json!({
            "head": "a".repeat(40), "outcome": "published", "reason": null, "stale": true,
            "written": NOW - 241,
        }))
    );
    assert_eq!(
        row,
        json!({
            "error": null, "head": "a".repeat(40), "interval": INTERVAL,
            "outcome": "published", "reason": null, "stale": true, "written": NOW - 241,
        })
    );
    let ahead = record("running", NOW + 300);
    let (row, raised) = judged(&ahead);
    assert_eq!(
        (&row["stale"], raised),
        (&json!(false), Raised::Nothing),
        "a record written up to the skew ahead of the clock is of age 0"
    );
}

#[test]
fn a_refused_skipped_or_failed_pass_flags_the_publisher_with_its_reason() {
    for outcome in ["refused", "skipped", "failed"] {
        let mut fresh = record(outcome, NOW);
        fresh["reason"] = json!("the checkout is dirty:  M Cargo.lock");
        let (row, raised) = judged(&fresh);
        assert_eq!(row["outcome"], outcome);
        assert_eq!(
            raised,
            Raised::Flagged(json!({
                "head": "a".repeat(40), "outcome": outcome,
                "reason": "the checkout is dirty:  M Cargo.lock", "stale": false, "written": NOW,
            })),
            "{outcome}"
        );
    }
    let mut headless = record("failed", NOW);
    headless["head"] = Value::Null;
    headless["reason"] = json!("git fetch exited 128");
    let (row, raised) = judged(&headless);
    assert_eq!(
        row["head"],
        Value::Null,
        "a pass that resolved no head names none"
    );
    assert!(matches!(raised, Raised::Flagged(_)), "{raised:?}");
}

#[test]
fn a_bucket_without_a_publishers_record_reads_unknown_and_raises_nothing() {
    let absent = Reading {
        object: Object::Absent,
        observed: NOW,
    };
    let (row, raised) = publisher(&absent, NOW);
    assert_eq!(raised, Raised::Nothing);
    assert_eq!(
        serde_json::to_value(row).expect("a row"),
        json!({
            "error": null, "head": "unknown", "interval": "unknown", "outcome": "unknown",
            "reason": "unknown", "stale": "unknown", "written": "unknown",
        })
    );
}

#[test]
fn an_interval_outside_the_assignments_range_leaves_the_age_unknown() {
    for interval in [0, assignment::SECONDS_MAX + 1, u64::MAX] {
        let mut old = record("published", 0);
        old["interval"] = json!(interval);
        let (row, raised) = judged(&old);
        assert_eq!(
            (&row["stale"], &row["interval"], raised),
            (&json!("unknown"), &json!(interval), Raised::Nothing),
            "{interval}"
        );
        let mut refused = record("refused", NOW);
        refused["interval"] = json!(interval);
        let (_, raised) = judged(&refused);
        assert!(
            matches!(raised, Raised::Flagged(_)),
            "the outcome is judged at any interval: {raised:?}"
        );
    }
    let mut longest = record("published", 0);
    longest["interval"] = json!(assignment::SECONDS_MAX);
    assert_eq!(judged(&longest).0["stale"], false);
}

#[test]
fn a_publishers_record_the_report_cannot_judge_is_missing() {
    let changed = |member: &str, value: Value| {
        let mut changed = record("published", NOW);
        changed[member] = value;
        changed
    };
    let without = |member: &str| {
        let mut without = record("published", NOW);
        without.as_object_mut().expect("a record").remove(member);
        without
    };
    for (record, reason) in [
        (changed("format", json!(2)), "its format is not 1"),
        (without("format"), "its format is not 1"),
        (without("written"), "it holds no written second"),
        (
            changed("written", json!("now")),
            "it holds no written second",
        ),
        (
            changed("written", json!(NOW + 301)),
            "it is written ahead of the report's clock",
        ),
        (
            changed("outcome", json!("stopped")),
            "it holds no outcome of a publisher's record",
        ),
        (
            without("outcome"),
            "it holds no outcome of a publisher's record",
        ),
        (without("interval"), "it holds no interval of whole seconds"),
        (
            changed("interval", json!("60")),
            "it holds no interval of whole seconds",
        ),
        (
            changed("interval", json!(1.5)),
            "it holds no interval of whole seconds",
        ),
    ] {
        let (row, raised) = judged(&record);
        assert_eq!(raised, missing(reason), "{record}");
        assert_eq!(row["error"], reason);
        assert_eq!(
            row["outcome"], "unknown",
            "a missing record prints no member"
        );
    }
    for (bytes, reason) in [
        (&b""[..], "does not parse"),
        (b"[1]", "is not a JSON object"),
        (b"{\"format\": 1", "does not parse"),
        (b"{\"format\": 1, \"format\": 1}", "does not parse"),
    ] {
        let reading = Reading {
            object: Object::Read(bytes.to_vec()),
            observed: NOW,
        };
        let (_, raised) = publisher(&reading, NOW);
        let Raised::Missing(error) = raised else {
            panic!("{bytes:?}: {raised:?}");
        };
        assert!(error.starts_with(reason), "{bytes:?}: {error}");
    }
    let past = Reading {
        object: Object::Unreadable("holds more than 1048576 bytes".into()),
        observed: NOW,
    };
    assert_eq!(
        publisher(&past, NOW).1,
        missing("holds more than 1048576 bytes")
    );
    let observed_late = stored_at(&record("published", NOW + 301), NOW + 1);
    assert_eq!(
        publisher(&observed_late, NOW).1,
        Raised::Nothing,
        "the ahead check reads the clock taken after the download"
    );
}
