//! The comparison of a run's end, both of its streams and its case's files with a row that records them,
//! which the replay of the loss family's runs reads.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::super::End;
use super::super::case_tests::{array, object, text};
use super::{rows, top};
use crate::json::{self, Object, Value};

#[path = "run_native_tests.rs"]
mod native;

const FIELDS: &[&str] = &[
    "label", "case", "probe", "fault", "report", "start", "status", "code", "stdout", "stderr",
    "result", "refusal", "made", "files",
];
static PASS_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS [^\n]+ \()[0-9]+\.[0-9]+(s\))$").unwrap());

fn read_rows_with_count(document: &str, expected: usize) -> Result<Vec<Value>, String> {
    let entries = rows(document, "rows")?;
    if entries.len() != expected {
        return Err(format!("expected {expected} rows, got {}", entries.len()));
    }
    let mut labels = BTreeSet::new();
    for entry in &entries {
        let row = object(entry);
        for field in FIELDS {
            if row.get(field).is_none() {
                return Err(format!("row missing {field}"));
            }
        }
        let label = text(row.get("label").unwrap());
        if label.is_empty() || !labels.insert(label) {
            return Err(format!("empty or duplicate row label: {label}"));
        }
        if !text(row.get("fault").unwrap()).is_empty() {
            return Err(format!("{label}: the row records a fault"));
        }
        if row.len() != FIELDS.len() || object(row.get("case").unwrap()).len() != 16 {
            return Err(format!("{label}: unexpected row or case fields"));
        }
        if row.get("result").unwrap() != &Value::Null {
            let files = object(row.get("files").unwrap());
            for file in ["quint.log", "tlc.json"] {
                if files.get(file).is_none() {
                    return Err(format!("{label}: recorded {file} missing"));
                }
            }
        }
    }
    Ok(entries)
}

struct Evidence {
    status: Value,
    stdout: String,
    stderr: String,
    made: bool,
    files: Object,
}

fn refusal(row: &Object) -> (&str, &str) {
    let [kind, message] = array(row.get("refusal").unwrap()) else {
        panic!("expected a refusal class and sentence");
    };
    (text(kind), text(message))
}

fn recorded_status(status: Option<i32>) -> Value {
    status.map_or(Value::Null, |status| {
        json::parse_unique(&status.to_string()).unwrap()
    })
}

fn compare_end(row: &Object, end: End, status: &Value) -> Result<(), String> {
    let expected = row.get("status").unwrap();
    if expected != status {
        return Err(format!(
            "child status differs: recorded {}, observed {}",
            json::dump(expected).trim_end(),
            json::dump(status).trim_end()
        ));
    }
    let code = row.get("code").unwrap();
    let wants_result = row.get("result").unwrap() != &Value::Null;
    let wants_refusal = row.get("refusal").unwrap() != &Value::Null;
    match end {
        End::Passed(Value::Object(mut result)) if wants_result && !wants_refusal => {
            if code != &Value::Integer(0u64.into()) {
                return Err("exit status differs".into());
            }
            if !matches!(result.get("seconds"), Some(Value::Float(n)) if n.is_finite() && *n >= 0.0)
            {
                return Err("result has no finite nonnegative seconds".into());
            }
            result.insert("seconds", Value::String("{float}".into()));
            if result.get("port") != Some(&Value::Null) {
                if !matches!(result.get("port"), Some(Value::Integer(n)) if *n >= 1u64.into() && *n <= 65535u64.into())
                {
                    return Err("result has no valid port".into());
                }
                result.insert("port", Value::String("{port}".into()));
            }
            if row.get("result") != Some(&Value::Object(result)) {
                return Err("result differs".into());
            }
        }
        End::Incomplete(actual) if wants_refusal && !wants_result => {
            if code != &Value::Integer(124u64.into()) {
                return Err("exit status differs".into());
            }
            if refusal(row) != ("Incomplete", actual.as_str()) {
                return Err("incomplete refusal differs".into());
            }
        }
        End::Failed(actual) if wants_refusal && !wants_result => {
            if code != &Value::Integer(1u64.into()) {
                return Err("exit status differs".into());
            }
            let (kind, expected) = refusal(row);
            if matches!(kind, "Incomplete" | "SystemExit") || actual != expected {
                return Err("failure refusal differs".into());
            }
        }
        _ => return Err("result or refusal identity differs".into()),
    }
    Ok(())
}

fn compare_evidence(row: &Object, found: Evidence) -> Result<(), String> {
    let expected = |key| row.get(key).unwrap();
    if PASS_SECONDS.replace_all(&found.stdout, "${1}{seconds}${2}") != text(expected("stdout")) {
        return Err("stdout differs".into());
    }
    if found.stderr != text(expected("stderr")) {
        return Err("stderr differs".into());
    }
    if Value::Bool(found.made) != *expected("made") {
        return Err("case directory presence differs".into());
    }
    let files = object(expected("files"));
    for (name, contents) in files.iter() {
        match found.files.get_text(name) {
            None => return Err(format!("output {name} missing")),
            Some(actual) if actual != contents => return Err(format!("output {name} differs")),
            Some(_) => (),
        }
    }
    if found.files.len() != files.len() {
        return Err("unexpected output files".into());
    }
    Ok(())
}

fn changed(document: &str, change: impl FnOnce(&mut Object, &mut Vec<Value>)) -> String {
    let mut doc = object(&json::parse_unique(document).unwrap()).clone();
    let Value::Array(mut rows) = doc.remove("rows").unwrap() else {
        panic!("expected rows");
    };
    change(&mut doc, &mut rows);
    doc.insert("rows", Value::Array(rows));
    json::indented_in_order_by(&Value::Object(doc), 1)
}
