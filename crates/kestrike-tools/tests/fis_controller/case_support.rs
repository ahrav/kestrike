use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::Value;

use crate::fis_support::process::{Fixture, Ran, volume};
use crate::fis_support::role_aws::{get, object, string};
use crate::fis_support::value;

pub(crate) fn script(path: &Path, text: &str) -> PathBuf {
    crate::stand_in::executable_private(path, text);
    path.to_path_buf()
}

pub(crate) fn observe(names: &[&str]) -> Value {
    observe_with(names, Vec::new())
}

pub(crate) fn observe_with(names: &[&str], extra: Vec<(&str, Value)>) -> Value {
    let names = names.iter().map(|name| string(name)).collect();
    let mut members = vec![("observe", Value::Array(names))];
    members.extend(extra);
    object(members)
}

pub(crate) fn verdict(ran: &Ran) -> (Option<i32>, String) {
    let verdict = match ran.get("verdict") {
        Some(Value::String(text)) => text.to_string(),
        other => format!("{other:?}"),
    };
    (ran.code, verdict)
}

pub(crate) fn held() -> (Option<i32>, String) {
    (Some(0), "HELD".to_owned())
}

pub(crate) fn read_json(path: &Path) -> Value {
    value(&fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

pub(crate) fn text(document: &Value, key: &str) -> String {
    match get(document, key) {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("{key} is a string, not {other:?}"),
    }
}

pub(crate) fn plan_on_the_volume(fixture: &Fixture, aws: Vec<(&str, Value)>, lane: Value) {
    let mut members = vec![("volumes", Value::Array(vec![volume(&[])]))];
    members.extend(aws);
    fixture.plan(Some(object(members)), Some(lane));
}
