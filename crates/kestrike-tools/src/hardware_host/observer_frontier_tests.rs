//! The tests replay the `frontier` rows in `observer_recorded.json` against the Rust observer. The
//! rows capture the append behavior of `scripts/hardware-lane.py` at the commit the document's
//! `recorded` member names, beside the blob of each file the recorder loaded and the recorder's
//! program. Each row uses a separate scratch directory for its log. The recorder gave the script the
//! two clock readings of [`Fixed`] and wrote `{host}` for the node name, so each row holds the bytes
//! the script appended; a case puts its own host's node name there.
//!
//! A change that departs by intent from a rule the recorded script held removes the rows that rule
//! decides in the same change and names them there with its reason; the repository's history keeps
//! the rows.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::time::Duration;

use super::{EventError, Observer, ObserverError};
use crate::hardware_host::marker::tests::{rows as named_rows, text};
use crate::hardware_host::registry::tests::recording;
use crate::hardware_host::{Clocks, System};
use crate::host_stop::{Delivered, Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const VOLATILE: [&str; 3] = ["monotonic_ns", "wall_diagnostic", "host"];

/// The clock readings the recorder gave the script. A row's lock is free at the first attempt, so
/// an append sleeps at no point.
struct Fixed;

impl Clocks for Fixed {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Ok(1_000_000_007)
    }

    fn wall(&self) -> f64 {
        1_700_000_000.25
    }

    fn sleep(&mut self, _record: &mut Record<'_>, _length: Duration) -> Result<(), Interrupted> {
        panic!("a row's lock is free at the first attempt")
    }
}

fn document() -> Object {
    let document = json::parse(include_str!("observer_recorded.json")).expect("the rows are JSON");
    let Value::Object(document) = document else {
        panic!("the recorded file is an object");
    };
    document
}

fn rows() -> Vec<Object> {
    named_rows(&document(), "frontier")
}

fn member<'a>(row: &'a Object, name: &str) -> &'a Value {
    row.get(name)
        .unwrap_or_else(|| panic!("the row holds no {name}"))
}

#[test]
fn the_document_names_its_recording_and_holds_the_frontier_rows_alone() {
    let document = document();
    recording(member(&document, "recorded"), &["KEYED_ROLES", "fault"]).expect("the head holds");
    let families: Vec<&str> = document
        .iter()
        .map(|(name, _)| name.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(families, ["recorded", "frontier"]);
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
fn every_recorded_frontier_row_gives_the_script_s_event_and_line_or_its_fault() {
    let rows = rows();
    assert_eq!(rows.len(), 22);
    let (mut appended_rows, mut faults, mut keyed) = (0, 0, 0);
    for row in rows {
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
        let Value::Object(extra) = member(&row, "fields") else {
            panic!("{name}: the row's fields are an object");
        };
        for (key, value) in extra.iter() {
            fields.insert(key.clone(), value.clone());
        }
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let appended = observer.append_after(&mut Fixed, &mut record, "observed", fields);
        let line = text(&row, "appended");
        let expected = match (
            member(&row, "result"),
            member(&row, "raises"),
            member(&row, "text"),
        ) {
            (Value::Object(_), Value::Null, Value::Null)
                if KEYED_ROLES.contains(&name.as_str()) =>
            {
                keyed += 1;
                assert!(line.ends_with('\n'), "{name}: the script appended a line");
                Err(EventError::Role(role_of_another_kind(&before)))
            }
            (Value::Object(event), Value::Null, Value::Null) => {
                appended_rows += 1;
                Ok(event.clone())
            }
            (Value::Null, Value::String(class), Value::String(said)) => {
                faults += 1;
                assert_eq!(line, "", "{name}: the script appended nothing");
                Err(fault(
                    class.to_str().expect("UTF-8"),
                    said.to_str().expect("UTF-8"),
                    &before,
                ))
            }
            other => panic!("{name}: the row holds a result or a fault, not {other:?}"),
        };
        let written = fs::read_to_string(&log).expect("the log reads");
        match (appended, expected) {
            (Ok(Some(event)), Ok(expected)) => {
                assert_eq!(stable(&event), expected, "{name}");
                let host = event.get("host").expect("the event names its host");
                let line = line.replace("\"{host}\"", &json::line_sorted(host));
                assert_eq!(written, format!("{before}{line}"), "{name}: the line");
            }
            (Err(ObserverError::Event(error)), Err(expected)) => {
                assert_eq!(error, expected, "{name}");
                assert_eq!(written, before, "{name}: a refused append writes nothing");
            }
            (appended, expected) => panic!("{name}: {appended:?} where the row gives {expected:?}"),
        }
    }
    assert_eq!((appended_rows, faults, keyed), (13, 6, 3));
}

/// `over_an_ordinal_of` appends as role `client` behind one line of role `owner` in this profile
/// whose `ordinal` nests `levels` arrays, and returns the append's result with the log's text
/// before and after it.
fn over_an_ordinal_of(levels: usize) -> (Result<Option<Object>, ObserverError>, String, String) {
    let scratch = Scratch::new("observer-frontier-depth");
    let log = scratch.0.join("e1.jsonl");
    let ordinal = format!("{}0{}", "[".repeat(levels), "]".repeat(levels));
    let before =
        format!("{{\"profile\": \"host-pair\", \"role\": \"owner\", \"ordinal\": {ordinal}}}\n");
    fs::write(&log, &before).expect("the log is written");
    let observer = Observer::new(
        scratch.0.as_os_str(),
        OsStr::new("e1"),
        Text::from("host-pair"),
        Text::from("client"),
        Duration::from_secs(5),
    );
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let appended = observer.append_after(&mut System, &mut record, "observed", Object::new());
    let written = fs::read_to_string(&log).expect("the log reads");
    (appended, before, written)
}

#[test]
fn a_frontier_at_the_reader_s_depth_is_refused_and_one_level_less_is_appended() {
    let (refused, before, written) = over_an_ordinal_of(json::MAX_DEPTH - 1);
    match refused {
        Err(ObserverError::Depth { key }) => assert_eq!(key, Text::from("after")),
        Err(error) => panic!("the frontier's depth is refused, not {error}"),
        Ok(_) => panic!("the frontier's depth is refused, not appended"),
    }
    assert_eq!(written, before, "a refused append writes nothing");
    let (appended, before, written) = over_an_ordinal_of(json::MAX_DEPTH - 2);
    let event = match appended {
        Ok(Some(event)) => event,
        other => panic!("one level less is appended, not {other:?}"),
    };
    let Ok(Value::Object(earlier)) = json::parse(before.trim_end_matches('\n')) else {
        panic!("the earlier line is an object");
    };
    let ordinal = earlier.get("ordinal").expect("the earlier line's ordinal");
    let owner = |event: &Object| match event.get("after") {
        Some(Value::Object(after)) => after.get("owner").cloned(),
        _ => None,
    };
    assert_eq!(owner(&event).as_ref(), Some(ordinal), "the returned event");
    let line = written
        .strip_prefix(before.as_str())
        .expect("the earlier line stands");
    let Ok(Value::Object(appended)) = json::parse(line.trim_end_matches('\n')) else {
        panic!("the appended line reads again as an object");
    };
    assert_eq!(
        owner(&appended).as_ref(),
        Some(ordinal),
        "the appended line"
    );
}

#[cfg(target_env = "gnu")]
const DEEP_AFTER: &str = "hardware_host::observer::frontier::deep_after_probe";

/// The probe counts the allocator's bytes in use through glibc's `mallinfo2`, so it is compiled for
/// glibc targets. Its last arm keeps a value of the replaced one's size across the two readings,
/// where the count rises by that size.
#[cfg(target_env = "gnu")]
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
        let before = used();
        let standing = surrogate();
        let risen = used().saturating_sub(before);
        super::discard(Value::Object(standing));
        format!(
            "{after}\nno log: {}\nsurrogate: {} {}\nkept: {}",
            matches!(unlogged, Ok(None)),
            matches!(replaced, Ok(None)),
            kept < 1 << 20,
            risen >= 1 << 20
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

#[cfg(target_env = "gnu")]
#[test]
fn a_deep_after_of_the_caller_is_replaced_without_recursion() {
    let scratch = Scratch::new("observer-deep-after");
    crate::hardware_host::probe::alone(DEEP_AFTER, &scratch.0, None);
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    let empty = Value::Object(Object::new());
    assert_eq!(
        outcome,
        format!(
            "{:?}\nno log: true\nsurrogate: true true\nkept: true",
            Some(&empty)
        )
    );
}
