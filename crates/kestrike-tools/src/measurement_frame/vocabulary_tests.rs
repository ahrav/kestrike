//! Each constant against `recorded.json`, which a command over the records' rules at the base wrote with
//! Python 3.9.25 and Unicode 13.0.0: a tuple or a list of texts as an array, a set as its sorted array
//! and a table of texts as an object. Equality is the decoded value's own, under which an integer and a
//! float differ and an object's members compare in order.

use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use super::*;
use crate::hit_gate::MAX_RUNS;
use crate::json::{self, Object, Value};

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("recorded.json")).expect("the recorded document is JSON") {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

/// The recorded document's member `name`, which each section of the document holds.
pub(crate) fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

/// The members of an object of the recorded document.
pub(crate) fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

/// The members of an array of the recorded document.
pub(crate) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn table(rows: &[(&str, &str)]) -> Value {
    let mut object = Object::new();
    for (key, value) in rows {
        object.insert(*key, string(value));
    }
    Value::Object(object)
}

/// Every constant under its name, each in the form of the recorded value.
fn constants() -> Vec<(&'static str, Value)> {
    let labels = {
        let mut object = Object::new();
        for (key, values) in LABELS {
            object.insert(key, strings(&values));
        }
        Value::Object(object)
    };
    vec![
        ("RECORDS_PATH", string(RECORDS_PATH)),
        ("KINDS", strings(&KINDS)),
        ("ENVELOPE", ENVELOPE.clone()),
        ("EVIDENCE", strings(&EVIDENCE)),
        ("CLASSES", table(&CLASSES)),
        ("COLD", string(COLD)),
        ("PARENTS", table(&PARENTS)),
        ("SOURCES", strings(&SOURCES)),
        ("HANDOFF", string(HANDOFF)),
        ("LABELS", labels),
        ("UNITS", strings(&UNITS)),
        ("TIMING", strings(&TIMING)),
        ("H", string(H)),
        ("F", string(F)),
        ("RETAINED", string(RETAINED)),
        ("TAIL", string(TAIL)),
        ("READERS", strings(&READERS)),
        ("FAMILY", strings(&FAMILY)),
        ("WARM", strings(&WARM)),
        ("STAGES", strings(&STAGES)),
        ("CONTROLS", table(&CONTROLS)),
        ("CONTRASTS", strings(&CONTRASTS)),
        ("SETS", strings(&SETS)),
        ("ORDERS", strings(&ORDERS)),
        ("COLUMNS", table(&COLUMNS)),
        ("PASS", string(PASS)),
        ("REGRESSION", string(REGRESSION)),
        ("UNDECIDED", string(UNDECIDED)),
        ("VERDICTS", strings(&VERDICTS)),
        ("VERDICT_NAMES", strings(&VERDICT_NAMES)),
        ("COMPARISON_KEYS", strings(&COMPARISON_KEYS)),
        ("SIZING", string(SIZING)),
        ("DERIVED", strings(&DERIVED)),
        ("WARM_ONLY", strings(&WARM_ONLY)),
        ("PROPERTIES", strings(&PROPERTIES)),
        ("IDENTITY", strings(&IDENTITY)),
        ("ENVELOPE_KEYS", strings(&ENVELOPE_KEYS)),
        ("MEASURED", strings(&MEASURED)),
        ("HEADER", HEADER.clone()),
        ("FLOORS", FLOORS.clone()),
        ("NO_PATCH", string(NO_PATCH)),
        ("GATE_PROVENANCE", strings(&GATE_PROVENANCE)),
        ("FLOOR_EXAMPLE", FLOOR_EXAMPLE.clone()),
        ("RETIRED", RETIRED.clone()),
        ("R6", R6.clone()),
        ("PROVISIONAL", PROVISIONAL.clone()),
        ("RULES", RULES.clone()),
        ("PROSE", strings(&PROSE)),
        ("READINESS", strings(&READINESS)),
        ("FRAME_KEYS", strings(&FRAME_KEYS)),
        ("ARRIVAL_KEYS", strings(&ARRIVAL_KEYS)),
        ("STATISTICS_KEYS", strings(&STATISTICS_KEYS)),
        ("POLICY_KEYS", strings(&POLICY_KEYS)),
        ("CAMPAIGN_KEYS", strings(&CAMPAIGN_KEYS)),
        ("FIELD_KEYS", strings(&FIELD_KEYS)),
        ("FIXED", table(&FIXED)),
        ("KEYWORD", string(&format!("({})", KEYWORD.join("|")))),
        ("MAX_HOSTS", integer(MAX_HOSTS)),
        ("MAX_CELLS", integer(MAX_CELLS)),
    ]
}

/// Each constant equals its recorded value, in member order wherever the value has one.
#[test]
fn each_constant_is_the_recorded_value() {
    let recorded = members(recorded("constants"));
    for (name, value) in constants() {
        let expected = recorded
            .get(name)
            .unwrap_or_else(|| panic!("{name} is recorded"));
        assert_eq!(&value, expected, "{name}");
    }
}

/// The case above holds every recorded constant but the six patterns and the header's tests, whose
/// cases hold them by their recorded results.
#[test]
fn the_constants_case_holds_every_other_recorded_constant() {
    let held = [
        "COMMIT",
        "TICKET",
        "SNAKE",
        "DECLARATION",
        "VARIANT",
        "PATHED",
        "VALUES",
    ];
    let recorded: Vec<&str> = members(recorded("constants"))
        .iter()
        .filter_map(|(name, _)| name.to_str())
        .filter(|name| !held.contains(name))
        .collect();
    let names: Vec<&str> = constants().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, recorded);
}

#[test]
fn no_patch_is_the_sha256_of_no_bytes() {
    let hex: String = Sha256::digest(b"")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(NO_PATCH, hex);
}

#[test]
fn the_host_and_cell_bounds_are_the_gates_run_bound() {
    assert_eq!((MAX_HOSTS, MAX_CELLS), (MAX_RUNS, MAX_RUNS));
}

/// The document's first member names the commit it was recorded at and the interpreter's release, whose
/// Unicode tables decide the word class of the recorded patterns.
#[test]
fn the_document_names_its_commit_and_interpreter() {
    let (name, recorded) = RECORDED.iter().next().expect("the document has members");
    assert_eq!(*name, "recorded");
    let recorded = members(recorded);
    let commit = match recorded.get("commit") {
        Some(Value::String(commit)) => commit,
        other => panic!("a commit, not {other:?}"),
    };
    assert!(super::super::COMMIT.fullmatch(commit), "{commit}");
    assert_eq!(recorded.get("python"), Some(&string("3.9.25")));
    assert_eq!(recorded.get("unicode"), Some(&string("13.0.0")));
}
