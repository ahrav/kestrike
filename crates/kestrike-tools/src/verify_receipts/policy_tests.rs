//! The tests vary one lane at a time while all other lanes retain results that the event policy accepts.

use super::test_support::{ascii_or_utf8, event_jobs, execute, field, items, object};
use crate::json::{self, Object, Value};

const EVENTS: [(&str, &str); 4] = [
    ("pull_request", "opened"),
    ("push", ""),
    ("schedule", ""),
    ("workflow_dispatch", ""),
];
fn args<'a>(event: &'a str, action: &'a str) -> [&'a str; 5] {
    ["gate", "--event", event, "--action", action]
}
fn verdict(event: &str, action: &str, jobs: Object) -> (u8, String, String) {
    execute(
        &args(event, action),
        Some(json::text(&Value::Object(jobs)).as_bytes()),
    )
}
fn lane(
    event: &str,
    action: &str,
    name: &str,
    replacement: Option<Value>,
    actual: &str,
    expected: &str,
    pass: bool,
) {
    let mut jobs = event_jobs(event);
    if let Some(member) = replacement {
        jobs.insert(name, member);
    } else {
        jobs.remove(name).unwrap();
    }
    let observed = jobs.get(name).map(|v| match v {
        Value::Object(o) => o.get("result").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    });
    let (code, out, err) = verdict(event, action, jobs);
    let doc = json::parse(&out).unwrap();
    assert_eq!(field(&doc, "credited"), &Value::Bool(pass));
    assert_eq!(object(field(&doc, "actual")).get(name), observed.as_ref());
    let wanted = expected
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .map(|s| Value::String(s.into()));
    assert_eq!(object(field(&doc, "expected")).get(name), wanted.as_ref());
    if !pass {
        let [row] = items(field(&doc, "refusals")) else {
            panic!("one refused lane")
        };
        assert_eq!(field(row, "record"), &Value::String(name.into()));
    }
    assert_eq!(
        code,
        u8::from(!pass),
        "{event} {action} {name} {actual}: {err}"
    );
    let err_expected = if pass {
        String::new()
    } else {
        format!(
            "verify-receipts: lane-result: {name} is {actual}, the {event} policy needs {expected}\n"
        )
    };
    assert_eq!(err, err_expected, "{event} {action}");
}
fn state(event: &str, action: &str, name: &str, result: &str, wanted: &str, pass: bool) {
    let mut member = Object::new();
    member.insert("result", Value::String(result.into()));
    lane(
        event,
        action,
        name,
        Some(Value::Object(member)),
        &format!("'{result}'"),
        &format!("'{wanted}'"),
        pass,
    );
}

#[test]
fn selected_lanes_must_succeed_for_each_event() {
    for (event, action) in EVENTS.into_iter().chain([
        ("pull_request", "synchronize"),
        ("pull_request", "reopened"),
    ]) {
        let jobs = event_jobs(event);
        assert_eq!(verdict(event, action, jobs.clone()).0, 0);
        for (name, member) in jobs.iter() {
            let name = name.to_str().unwrap();
            let wanted = ascii_or_utf8(field(member, "result"));
            for result in ["success", "skipped", "failure", "cancelled"] {
                if result != wanted {
                    state(
                        event,
                        action,
                        name,
                        result,
                        wanted,
                        name == "asan" && wanted == "success" && result != "skipped",
                    );
                }
            }
        }
    }
}

#[test]
fn an_advisory_lane_that_failed_leaves_the_heavy_gate_green_and_a_ran_one_on_a_push_red() {
    for event in ["schedule", "workflow_dispatch"] {
        for result in ["failure", "cancelled", "skipped"] {
            state(event, "", "asan", result, "success", result != "skipped");
        }
    }
    for (event, action) in &EVENTS[..2] {
        state(event, action, "asan", "success", "skipped", false);
    }
}

#[test]
fn gate_rejects_missing_extra_or_invalid_events() {
    for (event, action) in [
        ("pull_request", "closed"),
        ("pull_request", "edited"),
        ("pull_request", ""),
        ("merge_group", ""),
        ("", ""),
    ] {
        let (code, _, err) = verdict(event, action, event_jobs("push"));
        let reason = if event == "pull_request" {
            format!("pull request action '{action}'")
        } else {
            format!("CI event '{event}'")
        };
        assert_eq!(
            (code, err),
            (
                1,
                format!("verify-receipts: unsupported-event: unsupported {reason}\n")
            )
        );
    }
    for (event, action) in EVENTS {
        for (name, member) in event_jobs(event).iter() {
            lane(
                event,
                action,
                name.to_str().unwrap(),
                None,
                "None",
                &format!("'{}'", ascii_or_utf8(field(member, "result"))),
                false,
            );
        }
        for raw in ["null", "{}", r#"{"result":null}"#] {
            lane(
                event,
                action,
                "unexpected",
                Some(json::parse(raw).unwrap()),
                "None",
                "None",
                false,
            );
        }
        lane(
            event,
            action,
            "unexpected",
            Some(json::parse(r#"{"result":"success"}"#).unwrap()),
            "'success'",
            "None",
            false,
        );
    }
    let (code, out, _) = execute(&args("push", ""), Some(b"not json"));
    assert_eq!(code, 2);
    assert!(out.contains("JSONDecodeError: expected a value at byte 0"));
}

#[test]
fn gate_fails_closed_on_malformed_results() {
    for (event, action) in EVENTS {
        for (raw, reason) in [
            ("", "JSONDecodeError: expected a value at byte 0"),
            ("{", "JSONDecodeError: expected a key at byte 1"),
            (
                "null",
                "AttributeError: 'NoneType' object has no attribute 'items'",
            ),
            (
                "[]",
                "AttributeError: 'list' object has no attribute 'items'",
            ),
            (
                "\"success\"",
                "AttributeError: 'str' object has no attribute 'items'",
            ),
        ] {
            let (code, out, _) = execute(&args(event, action), Some(raw.as_bytes()));
            assert_eq!(code, 2);
            assert_eq!(
                ascii_or_utf8(field(&json::parse(&out).unwrap(), "crash")),
                reason
            );
        }
        for (name, member) in event_jobs(event).iter() {
            for (raw, repr) in [
                ("{}", "None"),
                ("null", "None"),
                ("\"success\"", "None"),
                (r#"{"result":null}"#, "None"),
                (r#"{"result":"unknown"}"#, "'unknown'"),
            ] {
                lane(
                    event,
                    action,
                    name.to_str().unwrap(),
                    Some(json::parse(raw).unwrap()),
                    repr,
                    &format!("'{}'", ascii_or_utf8(field(member, "result"))),
                    false,
                );
            }
        }
    }
}
