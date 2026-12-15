#![cfg(target_os = "linux")]

use super::super::core::evidence_support::{Run, merged, object, told};
use super::super::core::values::named;
use super::super::core::{Code, Evidence, Family, row_digest};
use crate::json::{Object, Text, Value};

pub(crate) const RULE: &str = "each required event is reached";
pub(crate) const LABEL: &str = "requires-invalidated-of-cluster-pressure";
pub(crate) const NONE: &str = "excused pairs reached: none";

pub(crate) fn scenario() -> Object {
    object(
        r#"{"id": "s-reach", "load": {"reference": "cluster-swarm,cluster-broad,cluster-pressure; the table's rows",
            "workers": 2, "batch_s": 5, "for_s": 10, "count_restarts": 3}, "deadline_s": 900,
            "invariants": ["i-reach"], "fault": {"kind": "link-faults"}, "reach": {"faults": 1},
            "load_delivery": {"min_covered_per_profile": 64}}"#,
    )
}

pub(crate) fn row() -> Object {
    object(
        r#"{"id": "i-reach", "property": {"text": "each required event is reached"},
            "threshold": {"min_covered_passes": 64, "min_reaching_passes": 1},
            "witness": {"expect": "required events reached"},
            "control": {"defect": "requires-invalidated-of-cluster-pressure",
                        "expect": "each required event is reached"}}"#,
    )
}

const RECORD: &str = r#"{"scenario": "s-reach", "profiles": ["cluster-swarm", "cluster-broad", "cluster-pressure"],
    "runs": {"alpha": null, "cluster-swarm": {"first": 0, "next": 100},
        "cluster-broad": {"first": 0, "next": 100}, "cluster-pressure": {"first": 0, "next": 100}},
    "listing": {"alpha": null, "cluster-swarm": {"class": "live", "cluster": true, "fails": null},
        "cluster-broad": {"class": "live", "cluster": true, "fails": null},
        "cluster-pressure": {"class": "live", "cluster": true, "fails": null}},
    "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one",
        "--profiles", "cluster-swarm,cluster-broad,cluster-pressure", "--workers", "2", "--batch", "5",
        "--for", "10", "--set", "restarts=3"]}}"#;

pub(crate) const ENTRY: &str = r#"{"control": false, "runs": 100, "pass": 90, "covered": 80, "caught": 0, "replays": 1,
    "missed": 0, "next": 100, "suspects": 0, "suspect_keys": {}, "uncredited": {}, "caught_rules": {},
    "reached": {"published": {"runs": 60, "total": 90}, "hits": {"runs": 50, "total": 50},
        "misses": {"runs": 40, "total": 40}, "refused": {"runs": 30, "total": 30},
        "invalidated": {"runs": 20, "total": 20}, "cancelled": {"runs": 10, "total": 10},
        "cross": {"runs": 9, "total": 9}, "reused": {"runs": 8, "total": 8},
        "healthy": {"runs": 60, "total": 60}, "faults": {"runs": 5, "total": 500}}}"#;

const PRESSURE: &str = r#"{"reached": {"invalidated": {"runs": 0, "total": 0}, "cancelled": {"runs": 0, "total": 0}}}"#;

/// The status of a sound sweep of [`scenario`] with exit 0: each profile has 100 runs, 80 covered
/// passes and a reaching pass for each counter, except that `cluster-pressure` reached neither of its
/// excused events. Each counter has at most 60 reaching passes.
fn status(run: &Run) -> Object {
    let mut profiles = Object::new();
    for profile in ["cluster-swarm", "cluster-broad"] {
        profiles.insert(profile, Value::Object(object(ENTRY)));
    }
    let pressure = merged(&object(ENTRY), &object(PRESSURE));
    profiles.insert("cluster-pressure", Value::Object(pressure));
    let mut status = run.status();
    status.insert("profiles", Value::Object(profiles));
    let histories = r#"{"profiles": 0, "ran": 0, "runs": 0, "missed": 0}"#;
    status.insert("histories", Value::Object(object(histories)));
    status
}

/// `sweep` merges `record` into the sweep record and `changes` into the status, uses `suspects` as
/// the suspect lines, and writes one history line for each swept profile of the record.
pub(crate) fn sweep(record: &str, changes: &str, suspects: &str) -> (Run, Evidence) {
    sweep_of(&scenario(), record, changes, suspects)
}

pub(crate) fn sweep_of(
    scenario: &Object,
    record: &str,
    changes: &str,
    suspects: &str,
) -> (Run, Evidence) {
    let run = Run::new("r-one");
    let status = merged(&status(&run), &object(changes));
    let mut record = merged(&merged(&run.record(), &object(RECORD)), &object(record));
    let digest = Value::String(Text::from(row_digest(scenario)));
    record.insert("scenario_row", digest);
    let swept = match record.get("profiles") {
        Some(Value::Array(swept)) => swept.clone(),
        other => panic!("{other:?} is no list of swept profiles"),
    };
    let mut history = String::new();
    for (at, profile) in swept.iter().enumerate() {
        if !swept[..at].contains(profile) {
            history.push_str(&run.history(&named(profile).to_string(), 100));
        }
    }
    run.fill(&status, &history, suspects, r#"{"findings": []}"#);
    let evidence = run.opened(&record);
    (run, evidence)
}

/// The record and status changes of a control run of [`scenario`] whose table requires
/// `invalidated` of `cluster-pressure`: the sweep lists the pair under `unreached` and exits 1.
pub(crate) const CONTROL: (&str, &str) = (
    r#"{"mode": "control", "defect": "requires-invalidated-of-cluster-pressure", "sweep_exit": 1}"#,
    r#"{"unreached": {"cluster-pressure": ["invalidated"]}}"#,
);

/// `judged` is the code and detail a family gives for `row` on the sweep, a refusal ahead of the
/// decision included. The run record stands as read once the family returns.
pub(crate) fn judged(
    family: &mut dyn Family,
    row: &Object,
    record: &str,
    status: &str,
    suspects: &str,
) -> (Code, String) {
    judged_on(family, row, &scenario(), [record, status, suspects])
}

pub(crate) fn judged_on(
    family: &mut dyn Family,
    row: &Object,
    scenario: &Object,
    [record, status, suspects]: [&str; 3],
) -> (Code, String) {
    let (_run, mut evidence) = sweep_of(scenario, record, status, suspects);
    let read = evidence.full_run().unwrap().into_owned();
    evidence.read_as(family.frames());
    let decided = family.decide(row, scenario, &mut evidence);
    assert_eq!(*evidence.full_run().unwrap(), read);
    match decided {
        Ok((code, detail)) => (code, detail.to_string()),
        Err(verdict) => told(&verdict),
    }
}
