//! Lane fixtures run the workflow's credit arguments with Cargo's `kestrike-tools` binary.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};

use super::{Lane, own_path};
use crate::restart::shell_word;
use crate::rust_lane_workflows::workflow::receipt_credit;

const CREDIT: Duration = Duration::from_secs(120);

/// A lane that ran in a scratch tree with no repository wrote no `commit.txt`, and the verifier reads the
/// checkout at `top`: the record names that checkout's commit.
fn recorded(lane: &Lane, top: &Path) {
    let evidence = lane.path("evidence");
    if !evidence.is_dir() {
        return;
    }
    let mut head = lane.command("git");
    head.arg("-C").arg(top).args(["rev-parse", "HEAD"]);
    let head = lane.run(head);
    assert_eq!(head.code, Some(0), "{head:?}");
    let record = evidence.join("commit.txt");
    fs::write(record, head.stdout).expect("the lane's commit is written");
}

/// The verifier uses `own_path()` for `PATH` even when `env` supplies a `PATH` value.
pub(crate) fn credit_command(lane: &Lane, job: &str, env: &[(&str, OsString)]) -> Command {
    let root = lane.dir();
    let launcher = root
        .join("scripts/tool.sh")
        .canonicalize()
        .expect("the fixture's launcher resolves");
    let top = launcher
        .parent()
        .and_then(Path::parent)
        .expect("the launcher is under the checkout's scripts directory");
    recorded(lane, top);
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
        .envs(env.iter().cloned())
        .env("PATH", own_path());
    command
}

#[test]
fn verifier_path_takes_precedence_over_the_lane_environment() {
    use std::ffi::OsStr;
    use std::os::unix::fs::symlink;

    use crate::pre_push_checks::push::top;

    let lane = Lane::new();
    symlink(top().join("scripts"), lane.path("scripts")).expect("link the checkout's scripts");
    let guest = [
        ("PATH", OsString::from("/guest-bin")),
        ("RUNNER_TEMP", OsString::from("/guest-tmp")),
    ];
    let host_path = own_path();
    for overlay in [&[][..], &guest[..]] {
        let command = credit_command(&lane, "workspace", overlay);
        let actual = |key: &str| {
            command
                .get_envs()
                .find(|(name, _)| *name == key)
                .and_then(|(_, value)| value)
        };
        assert_eq!(actual("PATH"), Some(host_path.as_os_str()));
        if !overlay.is_empty() {
            assert_eq!(actual("RUNNER_TEMP"), Some(OsStr::new("/guest-tmp")));
        }
    }
}

pub(crate) fn credit(lane: &Lane, job: &str) -> Value {
    let run = lane.run_at_work(credit_command(lane, job, &[]), CREDIT);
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
