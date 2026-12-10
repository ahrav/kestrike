//! Lane fixtures run the workflow's credit arguments with Cargo's `kestrike-tools` binary.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};

use super::{Lane, own_path};
use crate::restart::shell_word;
use crate::rust_lane_workflows::workflow::receipt_credit;

const CREDIT: Duration = Duration::from_secs(120);

/// Bash expands the workflow's arguments in the fixture directory. The directory above the resolved
/// launcher's directory supplies the checkout argument.
///
/// # Panics
///
/// Panics if canonicalizing `root/scripts/tool.sh` fails, the resolved path has fewer than two
/// ancestors above it, or `receipt_credit(job)` returns a command missing the `bash scripts/tool.sh ` prefix.
pub(crate) fn credit_command(lane: &Lane, root: &Path, job: &str) -> Command {
    let launcher = root
        .join("scripts/tool.sh")
        .canonicalize()
        .expect("the fixture's launcher resolves");
    let top = launcher
        .parent()
        .and_then(Path::parent)
        .expect("the launcher is under the checkout's scripts directory");
    let credit = receipt_credit(job);
    let arguments = credit
        .strip_prefix("bash scripts/tool.sh ")
        .expect("the workflow's credit step starts through the launcher");
    let binary = Path::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    let mut command = lane.command("bash");
    command
        .args(["--noprofile", "--norc", "-eo", "pipefail", "-c"])
        .arg(format!(
            "{} {} {arguments}",
            shell_word(binary),
            shell_word(top)
        ))
        .current_dir(root)
        .env("PATH", own_path());
    command
}

pub(crate) fn credit(lane: &Lane, root: &Path, job: &str) -> Value {
    let run = lane.run_within(credit_command(lane, root, job), CREDIT);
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
