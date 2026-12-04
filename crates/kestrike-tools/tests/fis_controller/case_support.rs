use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::json::Value;

use crate::fis_support::process::{Fixture, Ran, volume};
use crate::fis_support::role_aws::{get, object, string};
use crate::fis_support::value;

pub(crate) fn script(path: &Path, text: &str) -> PathBuf {
    let mut writer = Command::new("/bin/sh")
        .args([
            "-c",
            r#"set -C; umask 077; /bin/cat > "$1" && /bin/chmod 700 "$1""#,
            "sh",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let sent = writer
        .stdin
        .take()
        .expect("the writer's input is piped")
        .write_all(text.as_bytes());
    let written = writer.wait_with_output().expect("the writer ends");
    let shown = String::from_utf8_lossy(&written.stderr);
    assert!(
        sent.is_ok() && written.status.success(),
        "{} is written: {sent:?}, {:?}: {shown}",
        path.display(),
        written.status
    );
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
