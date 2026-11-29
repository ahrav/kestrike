//! Each constant against `recorded.json`, which a command over the records' rules at the base wrote with
//! Python 3.9.25 and Unicode 13.0.0: a tuple or a list of texts as an array, a set as its sorted array
//! and a table of texts as an object. Equality is the decoded value's own, under which an integer and a
//! float differ and an object's members compare in order.

use sha2::{Digest, Sha256};

use super::*;
use crate::json::{Object, Value};
use crate::measurement_frame::test_support::{document, members, recorded};

fn table(rows: &[(&str, &str)]) -> Value {
    let mut object = Object::new();
    for (key, value) in rows {
        object.insert(*key, string(value));
    }
    assert_eq!(object.len(), rows.len(), "each key of {rows:?} once");
    Value::Object(object)
}

/// Every constant under its name, each in the form of the recorded value.
fn constants() -> Vec<(&'static str, Value)> {
    let labels = {
        let mut object = Object::new();
        for (key, values) in LABELS {
            object.insert(key, strings(&values));
        }
        assert_eq!(object.len(), LABELS.len(), "each key of LABELS once");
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
fn the_statistics_keys_are_the_sorted_prose_rules_and_eight_more() {
    let Value::Object(rules) = &*RULES else {
        panic!("RULES is an object");
    };
    let mut keys: Vec<&str> = ["record", "version"].into_iter().chain(PROSE).collect();
    keys.extend(
        rules
            .iter()
            .map(|(key, _)| key.to_str().expect("a key of ASCII")),
    );
    keys.extend([
        "horizon",
        "familywise_alpha",
        "power",
        "sample_size",
        "plateau_bands",
        "drift_band",
        "budget_bound",
        "comparison_strata",
    ]);
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys, STATISTICS_KEYS);
}

/// The document's first member names the commit it was recorded at and the interpreter's release, whose
/// Unicode tables decide the word class of the recorded patterns.
#[test]
fn the_document_names_its_commit_and_interpreter() {
    let (name, recorded) = document().iter().next().expect("the document has members");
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
