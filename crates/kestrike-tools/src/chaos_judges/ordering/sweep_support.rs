#![cfg(target_os = "linux")]

use crate::chaos_judges::core::evidence_support::{Run, merged, object};
use crate::chaos_judges::core::{Evidence, row_digest};
use crate::json::{Object, Text, Value};

/// A scenario row that sweeps the two planted ordering controls `order-1` and `order-2`.
pub(crate) fn scenario() -> Object {
    object(
        r#"{"id": "s-ord", "load": {"reference": "order-1,order-2; the controls", "workers": 2, "batch_s": 5,
            "for_s": 10, "count_restarts": 3}, "deadline_s": 900, "invariants": ["i-ord"],
            "load_delivery": {"min_runs_per_profile": 2}}"#,
    )
}

/// The figure's row: a floor of 4 eligible runs, a confidence of 95% and each control's depth, n and k.
pub(crate) fn row() -> Object {
    object(
        r#"{"id": "i-ord", "control": {"expect": "the rule"},
            "threshold": {"min_runs_per_control": 4, "confidence": 0.95,
                "order-1.depth": 1, "order-1.n": 20, "order-1.k": 12,
                "order-2.depth": 2, "order-2.n": 20, "order-2.k": 12}}"#,
    )
}

const RECORD: &str = r#"{"scenario": "s-ord", "profiles": ["order-1", "order-2"],
    "runs": {"alpha": null, "order-1": {"first": 0, "next": 10}, "order-2": {"first": 0, "next": 8}},
    "listing": {"alpha": null, "order-1": {"class": "control", "cluster": true, "fails": null},
        "order-2": {"class": "control", "cluster": true, "fails": null}},
    "commands": {"sweep": ["/c", "sweep", "--root", "/roots/r", "--archive", "/a", "--campaign", "r-one",
        "--profiles", "order-1,order-2", "--workers", "2", "--batch", "5", "--for", "10", "--set",
        "restarts=3"]}}"#;

const STATUS: &str = r#"{"profiles": {"alpha": null,
    "order-1": {"control": true, "runs": 10, "caught": 4, "missed": 0, "replays": 1,
        "faults_delivered": 3, "next": 10, "suspects": 0, "suspect_keys": {},
        "uncredited": {"unsuccessful: the control's plant took no effect": 5, "limit: wall": 1},
        "caught_rules": {"the rule": 4}},
    "order-2": {"control": true, "runs": 8, "caught": 1, "missed": 0, "replays": 1,
        "faults_delivered": 2, "next": 8, "suspects": 0, "suspect_keys": {},
        "uncredited": {"unsuccessful: the control's plant took no effect": 7},
        "caught_rules": {"the rule": 1}}},
    "controls": {"profiles": 2, "runs": 18, "caught": 5, "missed": 0, "no_effect": 12, "other": 1},
    "histories": {"profiles": 0, "ran": 0, "runs": 0}}"#;

/// `sweep` is the evidence of a sound sweep of [`scenario`], in which `order-1` was caught in 4 of 10
/// runs and `order-2` in 1 of 8, with `record` and `status` merged into its record and status and
/// `suspects` as its suspect lines.
pub(crate) fn sweep(record: &str, status: &str, suspects: &str) -> (Run, Evidence) {
    sweep_with(record, status, suspects, [10, 8])
}

/// `sweep_with` is [`sweep`] with `next` as the two controls' next run numbers in the history.
pub(crate) fn sweep_with(
    record: &str,
    status: &str,
    suspects: &str,
    next: [u64; 2],
) -> (Run, Evidence) {
    sweep_of(&scenario(), [record, status, suspects], next, ("", "{}"))
}

pub(crate) const WIDE: &str = "18446744073709551616";

/// `wide` is [`sweep`] with 2^64 runs of `order-1` in its status entry, its run range and its history
/// line. The controls' total of runs is 2^64 - 1.
pub(crate) fn wide() -> (Run, Evidence) {
    let range = format!(r#"{{"runs": {{"order-1": {{"next": {WIDE}}}}}}}"#);
    let status = format!(
        r#"{{"profiles": {{"order-1": {{"runs": {WIDE}, "next": {WIDE}}}}},
            "controls": {{"runs": 18446744073709551615}}}}"#
    );
    let files = [range.as_str(), status.as_str(), ""];
    let line = format!(r#"{{"runs": {{"next": {WIDE}}}}}"#);
    sweep_of(&scenario(), files, [10, 8], ("order-1", &line))
}

/// `sweep_of` is [`sweep_with`] for the scenario row `row`, whose digest the run record names, with
/// `files` as the record changes, the status changes and the suspect lines, and with `history.1`
/// merged into the history line of the profile `history.0`.
pub(crate) fn sweep_of(
    row: &Object,
    files: [&str; 3],
    next: [u64; 2],
    history: (&str, &str),
) -> (Run, Evidence) {
    let [record, status, suspects] = files;
    let run = Run::new("r-one");
    let status = merged(&merged(&run.status(), &object(STATUS)), &object(status));
    let mut lines = String::new();
    for (profile, next) in [("order-1", next[0]), ("order-2", next[1])] {
        let mut line = object(&run.history(profile, next));
        if profile == history.0 {
            line = merged(&line, &object(history.1));
        }
        lines.push_str(&crate::json::line(&Value::Object(line)));
        lines.push('\n');
    }
    run.fill(&status, &lines, suspects, r#"{"findings": []}"#);
    let mut record = merged(&merged(&run.record(), &object(RECORD)), &object(record));
    let digest = Value::String(Text::from(row_digest(row)));
    record.insert("scenario_row", digest);
    let evidence = run.opened(&record);
    (run, evidence)
}
