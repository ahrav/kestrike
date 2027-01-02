use std::any::Any;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::json::{self, Object, Value};
use super::runner::{Seam, document, manifests, plant, planted};
use super::{CHILDREN, CommandLine};

const CATALOG: &str = "verification/obligations.json";
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

/// The Quint declaration marks `GATED` as blocked by an external gate.
const GATED: &str = "model::gated";

const QUINT_RECORD: &str = r#"{"id": "quint-one", "property": "p", "transition": "t",
    "invariant": "i", "job": "quint", "tests": ["model::gated"], "controls": [], "reference": "r"}"#;

pub(super) struct Planted {
    pub(super) top: PathBuf,
    pub(super) work: PathBuf,
    pub(super) _removed: Box<dyn Any>,
}

pub(super) fn recorded_checkout() -> Object {
    let Value::Object(mut recorded) = document(CHILDREN) else {
        panic!("the recorded file holds an object");
    };
    let Some(Value::Object(checkout)) = recorded.remove("checkout") else {
        panic!("the recorded file holds its checkout");
    };
    checkout
}

fn catalog_with_quint_record() -> Object {
    let Some(Value::String(text)) = recorded_checkout().get(CATALOG).cloned() else {
        panic!("the recorded checkout holds its catalog");
    };
    let text = text.to_str().expect("the catalog is UTF-8").to_owned();
    let Ok(Value::Object(mut catalog)) = json::parse(&text) else {
        panic!("the recorded catalog is an object");
    };
    let Some(Value::Array(records)) = catalog.get_mut("records") else {
        panic!("the recorded catalog holds its records");
    };
    records.push(json::parse(QUINT_RECORD).expect("the record is JSON"));
    catalog
}

fn checkout(catalog: &Object, jobs: &[&str]) -> Planted {
    let (scratch, removed) = CommandLine.scratch();
    let (top, work) = (scratch.join("checkout"), scratch.join("work"));
    for directory in [&top, &work] {
        std::fs::create_dir(directory).expect("the scratch directory is made");
    }
    plant(&top, &recorded_checkout()).expect("the recorded checkout is written");
    manifests(&top).expect("the checkout's crate gets its manifest");
    let text = |text: String| Value::String(text.as_str().into());
    planted(
        &top,
        CATALOG,
        text(json::line(&Value::Object(catalog.clone()))),
    );
    let declared =
        format!(r#"{{"tests": ["{GATED}"], "blocked": {{"{GATED}": "an external gate"}}}}"#);
    planted(&top, "verification/quint/expected.json", text(declared));
    let litmus = r#"{"tests": ["sb", "mp"]}"#.to_owned();
    planted(&top, "verification/rc11/expected.json", text(litmus));
    for job in jobs {
        let receipt = format!(
            r#"{{"job": "{job}", "revision": "{REVISION}", "completion": "completed",
                "executions": 1, "ci": {{"GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}}}}"#
        );
        let path = format!("lanes/evidence-{job}-7-1/receipt.json");
        planted(&work, &path, text(receipt));
    }
    Planted {
        top,
        work,
        _removed: removed,
    }
}

fn ran(top: &Path, words: &[OsString]) -> (u8, Object) {
    let environ = [("PATH".into(), "/usr/bin:/bin".into())];
    let (code, stdout, stderr) = CommandLine.run(top, words, &environ);
    let (stdout, stderr) = (
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr),
    );
    let Ok(Value::Object(report)) = json::parse(stdout.trim_end_matches('\n')) else {
        panic!("the run prints a report: {stdout} {stderr}");
    };
    (code, report)
}

pub(super) fn aggregated(planted: &Planted) -> (u8, Object) {
    let lanes = planted.work.join("lanes");
    let words = [
        "aggregate".into(),
        "--lanes".into(),
        lanes.into_os_string(),
        "--event".into(),
        "push".into(),
        "--revision".into(),
        REVISION.into(),
        "--run".into(),
        "7".into(),
        "--run-attempt".into(),
        "1".into(),
    ];
    ran(&planted.top, &words)
}

/// `lane_entry` is the entry of `lane` in the lanes that `report` lists.
pub(super) fn lane_entry<'r>(report: &'r Object, lane: &str) -> &'r Object {
    let Some(Value::Array(lanes)) = report.get("lanes") else {
        panic!("the report lists its lanes: {report:?}");
    };
    let named = |entry: &&Value| {
        matches!(entry, Value::Object(entry)
            if entry.get("lane").map(json::line) == Some(format!("\"{lane}\"")))
    };
    let Some(Value::Object(entry)) = lanes.iter().find(named) else {
        panic!("the report holds the lane {lane}: {report:?}");
    };
    entry
}

fn lane_reason(report: &Object, lane: &str) -> String {
    match lane_entry(report, lane).get("reason") {
        Some(Value::String(reason)) => reason.to_string(),
        other => panic!("the lane {lane} holds a reason: {other:?}"),
    }
}

fn quint_gates(report: &Object) -> String {
    let Some(Value::Array(lanes)) = report.get("lanes") else {
        panic!("the report lists its lanes: {report:?}");
    };
    let blocked = lanes.iter().find_map(|entry| match entry {
        Value::Object(entry) => entry.get("blocked"),
        _ => None,
    });
    blocked.map_or_else(|| panic!("no lane lists its gates: {report:?}"), json::line)
}

const GATES: &str = r#"{"quint-one": {"model::gated": "an external gate"}}"#;

fn with_text_item(mut catalog: Object) -> Object {
    let Some(Value::Array(records)) = catalog.get_mut("records") else {
        panic!("the catalog holds its records");
    };
    records.push(Value::String("a text".into()));
    catalog
}

#[test]
fn the_aggregate_reports_each_lane_and_the_quint_gates_over_a_catalog_with_a_failing_record() {
    let jobs = ["workspace", "quint"];
    let sound = catalog_with_quint_record();
    let (code, report) = aggregated(&checkout(&sound, &jobs));
    assert_eq!(code, 1, "{report:?}");
    let judged = lane_reason(&report, "workspace");
    assert!(
        judged.starts_with("credit refused: ") && !judged.contains("malformed-record"),
        "{judged}"
    );
    assert_eq!(quint_gates(&report), GATES);

    let (code, report) = aggregated(&checkout(&with_text_item(sound), &jobs));
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        lane_reason(&report, "workspace"),
        "credit refused: ['malformed-record']"
    );
    assert_eq!(quint_gates(&report), GATES);
}

fn credited(planted: &Planted, job: &str) -> (u8, Object) {
    let evidence = planted.work.join("evidence");
    let words = [
        "credit".into(),
        "--job".into(),
        job.into(),
        "--evidence".into(),
        evidence.into_os_string(),
        "--revision".into(),
        REVISION.into(),
    ];
    ran(&planted.top, &words)
}

fn malformed(report: &Object) -> Vec<(String, String)> {
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists its refusals: {report:?}");
    };
    let member = |refusal: &Object, name: &str| refusal.get(name).map(json::line);
    let rows = refusals.iter().filter_map(|refusal| match refusal {
        Value::Object(refusal)
            if member(refusal, "code").as_deref() == Some("\"malformed-record\"") =>
        {
            member(refusal, "record").zip(member(refusal, "reason"))
        }
        _ => None,
    });
    rows.collect()
}

#[test]
fn credit_of_the_quint_lane_reports_a_failing_record_by_its_code_and_the_gates() {
    let planted = checkout(&with_text_item(catalog_with_quint_record()), &[]);
    let (code, report) = credited(&planted, "quint");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(malformed(&report).len(), 1, "{report:?}");
    assert_eq!(
        report.get("blocked").map(json::line).as_deref(),
        Some(GATES)
    );
}

#[test]
fn the_second_judgment_refuses_a_catalog_with_no_records_by_the_catalog_s_code() {
    let mut bare = catalog_with_quint_record();
    assert!(bare.remove("records").is_some());
    let (code, report) = aggregated(&checkout(&bare, &["workspace", "quint"]));
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        lane_reason(&report, "workspace"),
        "credit refused: ['malformed-record']"
    );
    assert_eq!(quint_gates(&report), "{}");
}

#[test]
fn credit_refuses_a_catalog_with_no_records_under_a_null_record_and_admits_an_empty_list() {
    let mut bare = catalog_with_quint_record();
    assert!(bare.remove("records").is_some());
    let (code, report) = credited(&checkout(&bare, &[]), "workspace");
    assert_eq!(code, 1, "{report:?}");
    let refused = (
        "null".to_owned(),
        "\"the catalog holds no records\"".to_owned(),
    );
    assert_eq!(malformed(&report), [refused]);
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists its refusals: {report:?}");
    };
    let first = refusals.first().map(json::line).unwrap_or_default();
    assert!(
        first.contains("malformed-record"),
        "the first refusal: {first}"
    );

    bare.insert("records", Value::Array(Vec::new()));
    let (code, report) = credited(&checkout(&bare, &[]), "workspace");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(malformed(&report), []);
}
