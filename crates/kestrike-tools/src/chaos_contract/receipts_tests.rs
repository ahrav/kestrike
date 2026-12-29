use std::sync::atomic::{AtomicUsize, Ordering};

use crate::chaos_contract::support_tests::{fixed, object};
use crate::chaos_contract::{Arguments, Checker};
use crate::json::Object;

static READS: AtomicUsize = AtomicUsize::new(0);

/// Only [`reads_the_clock_only_behind_the_status_and_the_flag`] uses `counting`, so `READS` counts
/// that test's clock reads alone.
fn counting() -> i64 {
    READS.fetch_add(1, Ordering::SeqCst);
    fixed()
}

fn record(status: &str, refused: &str, output: &str) -> Object {
    object(&format!(
        r#"{{"exit_status": {status}, "refused": {refused}, "ran": "2026-11-20T22:58:00Z", "output": {output}}}"#
    ))
}

/// A command that exited has a status from 0 to 255, and a refused probe exits with another
/// status than 0. So an `exit_status` from 1 to 255 alone is a refused probe's: a negative number
/// or one above 255 is the status of no command that exited.
#[test]
fn a_probe_record_refuses_with_an_integer_status_from_1_to_255_alone_and_no_boolean() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(fixed);
    let wanted = object(r#"{"expect": "denied"}"#);
    let refused = |status: &str| {
        checker
            .refused(&record(status, "true", r#""access denied""#), &wanted)
            .expect("no refusal")
    };
    assert!(refused("1"));
    assert!(refused("255"));
    assert!(!refused("0"));
    assert!(!refused("-1"));
    assert!(!refused("256"));
    assert!(!refused("123456789012345678901234567890"));
    assert!(!refused("true"));
    assert!(!refused("1.0"));
    assert!(!refused("\"1\""));
    let late = object(
        r#"{"exit_status": 1, "refused": true, "ran": "2026-11-22T22:58:01Z", "output": "access denied"}"#,
    );
    assert!(!checker.refused(&late, &wanted).expect("no refusal"));
}

#[test]
fn a_probe_record_refuses_only_with_a_true_flag_and_the_expected_text_in_its_output() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(fixed);
    let denied = object(r#"{"expect": "denied"}"#);
    let refused =
        |record: &Object, wanted: &Object| checker.refused(record, wanted).expect("no refusal");
    assert!(refused(&record("1", "true", r#""access denied""#), &denied));
    assert!(!refused(&record("1", "1", r#""access denied""#), &denied));
    assert!(!refused(
        &record("1", "false", r#""access denied""#),
        &denied
    ));
    let five = object(r#"{"expect": "5"}"#);
    assert!(!refused(&record("1", "true", "5"), &five));
    assert!(refused(&record("1", "true", r#""5""#), &five));
    assert!(!refused(
        &record("1", "true", r#""access granted""#),
        &denied
    ));
    let blank = object(r#"{"expect": " "}"#);
    assert!(!refused(&record("1", "true", r#""access denied""#), &blank));
    assert!(!refused(
        &record("1", "true", r#""access denied""#),
        &Object::new()
    ));
}

#[test]
fn reads_the_clock_only_behind_the_status_and_the_flag() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(counting);
    let wanted = object(r#"{"expect": "denied"}"#);
    let reads = |record: &Object| {
        let before = READS.load(Ordering::SeqCst);
        checker.refused(record, &wanted).expect("no refusal");
        READS.load(Ordering::SeqCst) - before
    };
    assert_eq!(reads(&record("0", "true", r#""access denied""#)), 0);
    assert_eq!(reads(&record("true", "true", r#""access denied""#)), 0);
    assert_eq!(reads(&record("1", "1", r#""access denied""#)), 0);
    assert_eq!(reads(&record("1", "false", r#""access denied""#)), 0);
    assert_eq!(reads(&record("1", "true", "5")), 1);
    assert_eq!(reads(&record("1", "true", r#""access denied""#)), 1);
}
