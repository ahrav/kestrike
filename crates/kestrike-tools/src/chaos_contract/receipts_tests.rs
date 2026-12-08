use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Object, Value};

/// 2026-11-20T22:58:00Z.
fn fixed() -> i64 {
    1_795_215_480
}

fn object(source: &str) -> Object {
    let Value::Object(object) = json::parse(source).expect("JSON") else {
        panic!("an object");
    };
    object
}

#[test]
fn a_probe_record_refuses_with_any_integer_status_but_zero_and_no_boolean() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(fixed);
    let wanted = object(r#"{"expect": "denied"}"#);
    let record = |status: &str| {
        object(&format!(
            r#"{{"exit_status": {status}, "refused": true, "ran": "2026-11-20T22:58:00Z", "output": "access denied"}}"#
        ))
    };
    let refused = |status: &str| {
        checker
            .refused(&record(status), &wanted)
            .expect("no refusal")
    };
    assert!(refused("1"));
    assert!(refused("-1"));
    assert!(refused("123456789012345678901234567890"));
    assert!(!refused("0"));
    assert!(!refused("true"));
    assert!(!refused("1.0"));
    assert!(!refused("\"1\""));
    let late = object(
        r#"{"exit_status": 1, "refused": true, "ran": "2026-11-22T22:58:01Z", "output": "access denied"}"#,
    );
    assert!(!checker.refused(&late, &wanted).expect("no refusal"));
}
