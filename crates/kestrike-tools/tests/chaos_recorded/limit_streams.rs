//! The harness and probe must preserve the recorded exit, output bytes and file state under each
//! stream limit, signal disposition and locale. A private PATH confines probe lookups to the fixture.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::{chaos_reach_probe, chaos_run_scenario};

use super::contract_host::{BINARY, Scratch, finished, installed, member, text, unhex};
use super::support::{COMMIT, PYTHON, array, object};
use crate::restart::executable;
use crate::scratch_support::scratch_root;

fn stream(root: &Path, kind: &str) -> Stdio {
    match kind {
        "pipe" => Stdio::piped(),
        "full" => File::options()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into(),
        "file" => File::create_new(root.join("limited")).unwrap().into(),
        "ro" => File::open(root.join("readonly")).unwrap().into(),
        _ => panic!("unexpected stream: {kind}"),
    }
}

fn one(row: &Object, ledger: &str) {
    let scratch = Scratch(make_temp_dir("stream-case-", scratch_root()).unwrap());
    let root = &scratch.0;
    let field = |key| text(member(row, key));
    let flag = |key| match member(row, key) {
        Value::Bool(value) => *value,
        other => panic!("{key}: {other:?}"),
    };
    fs::create_dir(root.join("chaos")).unwrap();
    let script = "chaos/judges/sample/check.py alpha";
    assert_eq!(ledger.matches(script).count(), 1);
    fs::write(
        root.join("chaos/ledger.json"),
        ledger.replace(script, "chaos-judge-validity alpha"),
    )
    .unwrap();
    File::create_new(root.join("readonly")).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    let helpers = object(member(row, "scripts")).unwrap();
    assert_eq!(helpers.len(), 3);
    for name in ["aws", "gh", "id"] {
        let body = text(member(helpers, name));
        executable(&root.join("bin").join(name), &format!("#!/bin/sh\n{body}"));
    }
    let locale = field("locale");
    assert!(installed(locale), "missing locale {locale}");
    let mut cmd = Command::new("/usr/bin/env");
    cmd.arg(if flag("ignore") {
        "--ignore-signal=CHLD"
    } else {
        "--default-signal=CHLD"
    });
    if flag("limit") {
        cmd.args(["/bin/sh", "-c", "ulimit -f 0 && exec \"$@\"", "limit"]);
    }
    let tool = match field("tool") {
        "probe" => chaos_reach_probe::NAME,
        "run" => chaos_run_scenario::NAME,
        other => panic!("unexpected command {other}"),
    };
    cmd.arg(BINARY)
        .arg(root)
        .arg(tool)
        .current_dir(root)
        .env_clear()
        .env("LC_ALL", locale);
    cmd.env(
        "PATH",
        root.join(if flag("absent") { "absent" } else { "bin" }),
    );
    for key in ["LOCPATH", "GCONV_PATH"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for arg in array(member(row, "args")).unwrap() {
        cmd.arg(OsString::from_vec(unhex(text(arg))));
    }
    cmd.stdin(Stdio::null())
        .stdout(stream(root, field("out")))
        .stderr(stream(root, field("err")));
    let (out, err, exit) = finished(cmd.spawn().unwrap(), field("group"));
    let bytes = |key| {
        let data = unhex(field(key));
        let mut result = Vec::new();
        let mut rest = data.as_slice();
        while let Some(at) = rest.windows(6).position(|s| s == b"<tree>") {
            result.extend_from_slice(&rest[..at]);
            result.extend_from_slice(root.as_os_str().as_bytes());
            rest = &rest[at + 6..];
        }
        result.extend_from_slice(rest);
        result
    };
    let expected = match member(row, "exit") {
        Value::Integer(n) => n.to_string().parse::<i32>().unwrap(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        (out, err, exit),
        (bytes("stdout"), bytes("stderr"), Some(expected)),
        "{tool} {locale} {}",
        field("group")
    );
    let mut expected_files = vec!["bin", "chaos", "readonly"];
    if field("out") == "file" || field("err") == "file" {
        expected_files.push("limited");
    }
    if flag("child_file") {
        expected_files.push("child-output");
    }
    let mut names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|p| p.unwrap().file_name())
        .collect();
    expected_files.sort_unstable();
    names.sort_unstable();
    assert_eq!(names, expected_files);
    for name in ["limited", "readonly", "child-output"] {
        if expected_files.contains(&name) {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"");
        }
    }
}

#[test]
fn each_stream_limit_signal_and_locale_matches_the_frozen_exit_and_bytes() {
    let data = json::parse_unique(include_str!("limit_stream_rows.json")).unwrap();
    let doc = object(&data).unwrap();
    assert_eq!(text(member(doc, "commit")), COMMIT);
    assert_eq!(text(member(doc, "python")), PYTHON);
    assert_eq!(
        text(member(doc, "command")),
        "python3 -I -B record_limits.py"
    );
    let ledger = text(member(doc, "ledger"));
    let mut seen = BTreeMap::new();
    for value in array(member(doc, "rows")).unwrap() {
        let row = object(value).unwrap();
        *seen.entry(text(member(row, "group"))).or_insert(0) += 1;
        one(row, ledger);
    }
    assert_eq!(
        seen,
        BTreeMap::from([
            ("answer-limit", 1),
            ("child-signal", 1),
            ("run-limit", 3),
            ("readonly", 6),
            ("child-exit", 2),
            ("missing-exec", 1),
            ("codec-stream", 30),
            ("codec-args", 20)
        ])
    );
}
