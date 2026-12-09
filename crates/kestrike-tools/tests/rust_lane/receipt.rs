//! Lane fixtures share the live credit step so they follow changes to the workflow's command.

use std::path::Path;

use kestrike_tools::json::{self, Value};

use super::{Lane, own_path};
use crate::rust_lane_workflows::workflow::receipt_credit;

pub(crate) fn credit(lane: &Lane, root: &Path, job: &str) -> Value {
    let mut command = lane.command("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c"])
        .arg(receipt_credit(job))
        .current_dir(root)
        .env("PATH", own_path());
    let run = lane.run(command);
    let output = parsed(&run.stdout);
    for (exit, code) in [(0, 0_u64), (1, 1_u64)] {
        if member(&output, "code") == &Value::Integer(code.into()) {
            assert_eq!(run.code, Some(exit), "{job}: {run:?}");
            return output;
        }
    }
    panic!("{job}: {run:?}");
}

#[track_caller]
pub(crate) fn parsed(text: &str) -> Value {
    json::parse_unique(text).unwrap_or_else(|error| panic!("{error:?}: {text}"))
}

#[track_caller]
pub(crate) fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(fields) => fields
            .get(key)
            .unwrap_or_else(|| panic!("missing {key}: {value:?}")),
        other => panic!("expected an object with {key}: {other:?}"),
    }
}

#[track_caller]
pub(crate) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("expected an array: {other:?}"),
    }
}

#[track_caller]
pub(crate) fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("the value is UTF-8").to_owned(),
        other => panic!("expected a string: {other:?}"),
    }
}

pub(crate) fn words(value: &Value) -> Vec<String> {
    items(value).iter().map(string).collect()
}
