//! The tests replay the `frontier` rows in `observer_recorded.json` against the Rust observer. The
//! rows capture the append behavior of `scripts/hardware-lane.py`. Each row uses a separate scratch
//! directory for its log, and each append reads the system's clocks, whose readings and the node
//! name the rows leave out.

use std::ffi::OsStr;
use std::fs;
use std::time::Duration;

use super::{EventError, Observer, ObserverError};
use crate::hardware_host::System;
use crate::hardware_host::marker::tests::{rows as named_rows, text};
use crate::host_stop::{Delivered, Record};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const VOLATILE: [&str; 3] = ["monotonic_ns", "wall_diagnostic", "host"];

fn rows() -> Vec<Object> {
    let document = json::parse(include_str!("observer_recorded.json")).expect("the rows are JSON");
    let Value::Object(document) = document else {
        panic!("the recorded file is an object");
    };
    named_rows(&document, "frontier")
}

fn stable(event: &Object) -> Object {
    let mut event = event.clone();
    for member in VOLATILE {
        event.remove(member);
    }
    event
}

/// `fault` maps the script's exception `class` and message `said` to the expected `EventError`.
fn fault(class: &str, said: &str, log: &str) -> EventError {
    match (class, said) {
        ("AttributeError", _) => EventError::NotObject(json::parse("[1]").expect("JSON")),
        ("KeyError", "'role'") => EventError::Missing("role"),
        ("KeyError", "'ordinal'") => EventError::Missing("ordinal"),
        ("TypeError", _) => EventError::Role(role_of_another_kind(log)),
        other => panic!("no fault maps the script's {other:?}"),
    }
}

fn role_of_another_kind(log: &str) -> Value {
    log.lines()
        .filter_map(|line| match json::parse(line) {
            Ok(Value::Object(event)) => event.get("role").cloned(),
            _ => None,
        })
        .find(|role| !matches!(role, Value::String(_)))
        .expect("the log holds a role of another kind")
}

/// The script makes a key of a numeric, boolean or null role and writes the key as text. Rust
/// requires a text role; both implementations reject list and object roles.
const KEYED_ROLES: [&str; 3] = [
    "a role that is a number",
    "a role that is a boolean",
    "a role that is null",
];

#[test]
fn every_recorded_frontier_row_gives_the_script_s_event_or_its_fault() {
    for row in rows() {
        let name = text(&row, "name");
        let scratch = Scratch::new("observer-frontier");
        let log = scratch.0.join("e1.jsonl");
        let before = text(&row, "log");
        fs::write(&log, &before).expect("the log is written");
        let observer = Observer::new(
            scratch.0.as_os_str(),
            OsStr::new("e1"),
            Text::from("host-pair"),
            Text::from("client"),
            Duration::from_secs(5),
        );
        let mut fields = Object::new();
        fields.insert("name", Value::String(Text::from("n")));
        fields.insert("detail", Value::String(Text::from("d")));
        fields.insert("case", Value::String(Text::from("the::case")));
        if let Some(Value::Object(extra)) = row.get("fields") {
            for (key, value) in extra.iter() {
                fields.insert(key.clone(), value.clone());
            }
        }
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let appended = observer.append_after(&mut System, &mut record, "observed", fields);
        let expected = match (row.get("result"), row.get("raises")) {
            _ if KEYED_ROLES.contains(&name.as_str()) => {
                Err(EventError::Role(role_of_another_kind(&before)))
            }
            (Some(Value::Object(event)), _) => Ok(event.clone()),
            (_, Some(Value::String(class))) => Err(fault(
                class.to_str().expect("UTF-8"),
                &text(&row, "text"),
                &before,
            )),
            other => panic!("{name}: the row holds a result or a fault, not {other:?}"),
        };
        let written = fs::read_to_string(&log).expect("the log reads");
        match (appended, expected) {
            (Ok(Some(event)), Ok(expected)) => {
                assert_eq!(stable(&event), expected, "{name}");
                let line = json::line_sorted(&Value::Object(event));
                assert_eq!(written, format!("{before}{line}\n"), "{name}: the line");
            }
            (Err(ObserverError::Event(error)), Err(expected)) => {
                assert_eq!(error, expected, "{name}");
                assert_eq!(written, before, "{name}: a refused append writes nothing");
            }
            (appended, expected) => panic!("{name}: {appended:?} where the row gives {expected:?}"),
        }
    }
}

const DEEP_AFTER: &str = "hardware_host::observer::frontier::deep_after_probe";

#[test]
fn deep_after_probe() {
    use crate::hardware_host::probe::{chosen, finished};
    let Some(directory) = chosen(DEEP_AFTER) else {
        return;
    };
    let log = directory.clone();
    // SAFETY: `mallopt` takes two integers; the probe runs alone in its process, so every thread's
    // allocations stand in the main arena that `mallinfo2` reads.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, 1) };
    let appends = move || {
        let fields = || {
            let mut fields = Object::new();
            let deep = (0..100_000).fold(Value::Null, |value, _| Value::Array(vec![value]));
            fields.insert("after", deep);
            fields.insert("name", Value::String(Text::from("n")));
            fields
        };
        let surrogate = || {
            let key = Text::from_code_points([0xdc80]).expect("a code point");
            let mut after = Object::new();
            after.insert(
                key,
                (0..100_000).fold(Value::Null, |value, _| Value::Array(vec![value])),
            );
            let mut fields = Object::new();
            fields.insert("after", Value::Object(after));
            fields
        };
        // SAFETY: `mallinfo2` reads the allocator's counters and takes no argument.
        let used = || unsafe { libc::mallinfo2() }.uordblks;
        let observer = |directory: &OsStr| {
            Observer::new(
                directory,
                OsStr::new("e1"),
                Text::from("host-pair"),
                Text::from("client"),
                Duration::from_secs(5),
            )
        };
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let logged =
            observer(log.as_os_str()).append_after(&mut System, &mut record, "observed", fields());
        let unlogged =
            observer(OsStr::new("")).append_after(&mut System, &mut record, "observed", fields());
        let after = match logged {
            Ok(Some(event)) => format!("{:?}", event.get("after")),
            other => format!("{other:?}"),
        };
        let before = used();
        let replaced = observer(OsStr::new("")).append_after(
            &mut System,
            &mut record,
            "observed",
            surrogate(),
        );
        let kept = used().saturating_sub(before);
        format!(
            "{after}\nno log: {}\nsurrogate: {} {}",
            matches!(unlogged, Ok(None)),
            matches!(replaced, Ok(None)),
            kept < 1 << 20
        )
    };
    let outcome = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(appends)
        .expect("the thread starts")
        .join()
        .expect("the appends return");
    fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
    finished(&directory);
}

#[test]
fn a_deep_after_of_the_caller_is_replaced_without_recursion() {
    let scratch = Scratch::new("observer-deep-after");
    crate::hardware_host::probe::alone(DEEP_AFTER, &scratch.0, None);
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    let empty = Value::Object(Object::new());
    assert_eq!(
        outcome,
        format!("{:?}\nno log: true\nsurrogate: true true", Some(&empty))
    );
}
