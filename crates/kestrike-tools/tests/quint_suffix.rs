#![cfg(target_os = "linux")]
//! These tests compare native suffix CLI runs with recorded Python results for the lane roster and refusals.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::DISPATCH;
use kestrike_tools::temp_dir::make_temp_dir;
use regex::Regex;

use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const DOCUMENT: &str = include_str!("../src/quint_check/suffix_run_recorded.json");
const PROVENANCE: &str = r#"{
    "commit":"55d814257f45cc3fc5cd8444d9f1dc23cfb3da57",
    "python":"3.9.25",
    "command":"python3 -I -B quint/check.py",
    "blobs":{
        "quint/check.py":"8747df080ea10438b2836b802fe1524cc37038d0",
        "quint/suffix_check.py":"affdea84804d1b9c08f43dbb7fddf5cd15fc9aa9",
        "quint/tenure_check.py":"58142041de519358e8daf0b15e22077888bfc561",
        "quint/suffix.qnt":"54c961184b31c8818fe891fbcf13a110dd3d4df9"
    }
}"#;
const ROSTER_LEN: usize = 98;
const LABELS: &[&str] = &[
    "roster",
    "typecheck-nonzero",
    "typecheck-error-word",
    "ok-nonzero",
    "ok-marker-missing",
    "ok-terminal-missing",
    "ok-extra-terminal",
    "violation-zero-exit",
    "violation-marker-missing",
    "violation-wrong-property",
    "violation-extra-terminal",
    "state-summary-missing",
    "state-summary-zero-distinct",
    "nonempty-queue",
    "recipe-stops-early",
    "declared-depth-missed",
    "violation-initial-state",
    "violation-nonconsecutive",
    "violation-foreign-label",
    "violation-non-ascii-label",
    "violation-at-prefix",
    "violation-past-bound",
    "violation-short-trace",
    "violation-long-trace",
    "incomplete-124",
    "incomplete-130",
    "incomplete-137",
    "incomplete-143",
];
const EXECUTIONS: usize = ROSTER_LEN + LABELS.len() - 1;
static PASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS suffix-\S+) \([0-9]+\.[0-9]+s\)$").unwrap());
static UTC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{6})?\+00:00$")
        .unwrap()
});

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected an object")
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(array) = value else {
        panic!("expected an array")
    };
    array
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected a string")
    };
    text.to_str().expect("expected UTF-8")
}

fn number(value: &Value) -> u16 {
    let Value::Integer(number) = value else {
        panic!("expected a count")
    };
    number.to_string().parse().expect("expected a u16")
}

fn field<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn probe_names(row: &Object) -> impl Iterator<Item = &str> {
    array(field(row, "probes"))
        .iter()
        .map(|p| text(field(object(p), "name")))
}

fn checked_rows(document: &Object) -> Result<&[Value], String> {
    if document.get("recorded") != Some(&json::parse_unique(PROVENANCE).unwrap()) {
        return Err("wrong suffix recording provenance".into());
    }
    let rows = array(field(document, "rows"));
    let labels: Vec<_> = rows
        .iter()
        .map(|r| text(field(object(r), "label")))
        .collect();
    if labels != LABELS {
        return Err("suffix row roster differs".into());
    }
    let loaded = DISPATCH
        .load_cases(&top().join("quint"))
        .map_err(|e| e.to_string())?;
    let names: Vec<_> = loaded
        .cases()
        .iter()
        .map(|c| c.fields())
        .filter(|f| f.family == "suffix")
        .map(|f| f.name.as_str())
        .collect();
    if names.len() != ROSTER_LEN || !probe_names(object(&rows[0])).eq(names.iter().copied()) {
        return Err("suffix lane case roster differs".into());
    }
    for row in &rows[1..] {
        let row = object(row);
        let probes: Vec<_> = probe_names(row).collect();
        if probes.len() != 2
            || probes[0] == probes[1]
            || probes[1] != names[ROSTER_LEN - 1]
            || !names.contains(&probes[0])
        {
            return Err(format!(
                "{}: refusing probe or its follow-up is missing",
                text(field(row, "label"))
            ));
        }
    }
    Ok(rows)
}
// Normalize clock and loopback allocation only after checking their shape and use.
fn normalize_record(value: Value, out: &Path) -> Result<Value, String> {
    let Value::Object(mut record) = value else {
        return Err("results.json is not an object".into());
    };
    let date = record
        .remove("date")
        .ok_or("results.json is missing date")?;
    if !UTC.is_match(text(&date)) {
        return Err("results.json has no UTC date".into());
    }
    let Some(Value::Array(results)) = record.get_mut("results") else {
        return Err("results.json is missing its results array".into());
    };
    for result in results {
        let Value::Object(result) = result else {
            return Err("result is not an object".into());
        };
        if !matches!(result.remove("seconds"), Some(Value::Float(seconds)) if seconds.is_finite() && seconds >= 0.0)
        {
            return Err("result has no finite nonnegative seconds".into());
        }
        let name = text(field(result, "case")).to_owned();
        if *field(result, "port") == Value::Null {
            continue;
        }
        let port = number(field(result, "port"));
        if port == 0 {
            return Err("result has a zero loopback port".into());
        }
        result.insert("port", Value::String("{port}".into()));
        let Some(Value::Array(command)) = result.get_mut("command") else {
            return Err("result is missing its command".into());
        };
        for (flag, expected, masked) in [
            (
                "--server-endpoint",
                format!("127.0.0.1:{port}"),
                "127.0.0.1:{port}".into(),
            ),
            (
                "--tlc-config",
                out.join(&name).join("tlc.json").to_str().unwrap().into(),
                format!("{{out}}/{name}/tlc.json"),
            ),
        ] {
            let at = command
                .iter()
                .position(|word| text(word) == flag)
                .ok_or_else(|| format!("result command is missing {flag}"))?;
            let value = command
                .get_mut(at + 1)
                .ok_or_else(|| format!("{flag} is missing its value"))?;
            if text(value) != expected {
                return Err(format!("{flag} differs from the result's case or port"));
            }
            *value = Value::String(masked.into());
        }
    }
    Ok(Value::Object(record))
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_file(path: &Path, value: &str) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(value.as_bytes()))
        .unwrap();
}

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn tree(out: &Path) -> Result<BTreeMap<String, Value>, String> {
    let mut files = BTreeMap::new();
    let mut pending = vec![out.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let suffix = path.strip_prefix(out).unwrap().to_str().unwrap();
            if suffix == "results.json" {
                continue;
            }
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                files.insert(format!("{suffix}/"), Value::Null);
                pending.push(path);
            } else {
                let bytes = regular(&path).map_err(|e| format!("{suffix}: {e}"))?;
                files.insert(suffix.into(), Value::String(hexdigest(&bytes).into()));
            }
        }
    }
    Ok(files)
}

struct Observation {
    status: Option<i32>,
    stdout: String,
    stderr: String,
    record: Value,
    files: BTreeMap<String, Value>,
}
// A start of python3 leaves a marker even if its caller drops the child's output.
fn observe(document: &Object, row: &Object) -> Result<Observation, String> {
    let scratch =
        Scratch(make_temp_dir("suffix-replay-", &scratch_root().canonicalize().unwrap()).unwrap());
    let base = &scratch.0;
    let probes = base.join("probes");
    fs::create_dir(&probes).unwrap();
    for name in ["quint", "java", "git"] {
        executable(&base.join(name), text(field(document, name)));
    }
    executable(
        &base.join("python3"),
        "#!/bin/sh\n: > \"${SUFFIX_PROBES%/*}/python-started\"\nexit 73\n",
    );
    for value in array(field(row, "probes")) {
        let probe = object(value);
        let at = probes.join(text(field(probe, "name")));
        fs::create_dir(&at).unwrap();
        new_file(&at.join("code"), &number(field(probe, "code")).to_string());
        for stream in ["stdout", "stderr"] {
            new_file(&at.join(stream), text(field(probe, stream)));
        }
    }
    let out = base.join("out");
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    command
        .arg(top())
        .args(["quint-check", "--quint"])
        .arg(base.join("quint"))
        .args(["--workers", "2", "--output"])
        .arg(&out)
        .args(probe_names(row).flat_map(|name| ["--case", name]))
        .current_dir(base)
        .env_clear()
        .env("PATH", base)
        .env("LC_ALL", "C.UTF-8")
        .env("SUFFIX_PROBES", probes);
    let child = bounded(command, Duration::from_secs(45));
    match fs::symlink_metadata(base.join("python-started")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        _ => return Err("the native selection tried to start Python".into()),
    }
    let stdout = String::from_utf8(child.stdout).map_err(|e| e.to_string())?;
    let banner = format!("Evidence: {}\n", out.display());
    let rest = stdout
        .strip_prefix(&banner)
        .ok_or_else(|| format!("wrong evidence banner: {stdout:?}"))?;
    let stdout = format!(
        "Evidence: {{out}}\n{}",
        PASS.replace_all(rest, "${1} ({seconds}s)")
    );
    let stderr = String::from_utf8(child.stderr).map_err(|e| e.to_string())?;
    let bytes = regular(&out.join("results.json")).map_err(|e| format!("results.json: {e}"))?;
    let record = json::parse_unique(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
        .map_err(|e| format!("results.json: {e}"))?;
    Ok(Observation {
        status: child.status.code(),
        stdout,
        stderr,
        record: normalize_record(record, &out)?,
        files: tree(&out)?,
    })
}

fn compare(expected: &Object, actual: &Observation) -> Result<usize, String> {
    let status = number(field(expected, "status"));
    if actual.status != Some(i32::from(status)) {
        return Err(format!(
            "exit differs: expected {status}, got {:?} ({})",
            actual.status, actual.stderr
        ));
    }
    if actual.stdout != text(field(expected, "stdout")) {
        return Err("stdout differs".into());
    }
    // Python prints exception frames and a class tag. The Rust CLI emits the failure reason.
    let tail = text(field(expected, "python_stderr_tail"));
    let stderr = if status == 1 {
        let reason = tail
            .strip_prefix("RuntimeError: ")
            .ok_or("unknown Python refusal class")?;
        format!("quint-check: {reason}\n")
    } else if tail.is_empty() {
        String::new()
    } else {
        return Err("unexpected Python stderr".into());
    };
    if actual.stderr != stderr {
        return Err(format!(
            "stderr differs: expected {stderr:?}, got {:?}",
            actual.stderr
        ));
    }
    let record = field(expected, "record");
    if object(record).get("failure") != object(&actual.record).get("failure") {
        return Err("refusal identity differs".into());
    }
    if *record != actual.record {
        return Err("results.json differs".into());
    }
    let files = object(field(expected, "files"));
    for (name, contents) in files.iter() {
        let name = name.to_str().unwrap();
        match actual.files.get(name) {
            None => return Err(format!("output {name} missing")),
            Some(actual) if actual != contents => return Err(format!("output {name} differs")),
            Some(_) => (),
        }
    }
    if actual.files.len() != files.len() {
        return Err("unexpected output entries".into());
    }
    Ok(actual
        .stdout
        .lines()
        .filter(|line| line.starts_with("RUN  "))
        .count())
}
fn replay(
    document: &Object,
    mut run: impl FnMut(&Object) -> Result<Option<Observation>, String>,
) -> Result<usize, String> {
    let mut executed = 0;
    for value in checked_rows(document)? {
        let row = object(value);
        let label = text(field(row, "label"));
        let count = run(row)
            .and_then(|seen| seen.map_or(Ok(0), |seen| compare(row, &seen)))
            .map_err(|error| format!("{label}: {error}"))?;
        executed += count;
    }
    if executed != EXECUTIONS {
        return Err(format!(
            "executed {executed} suffix cases, expected {EXECUTIONS}"
        ));
    }
    Ok(executed)
}

#[test]
fn native_suffix_matches_each_frozen_python_run() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    assert_eq!(
        replay(document, |row| observe(document, row).map(Some)),
        Ok(EXECUTIONS)
    );
}

#[test]
fn rejects_wrong_provenance_missing_row_and_zero_executions() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let original = object(&parsed);
    let mut changed = original.clone();
    let Some(Value::Object(header)) = changed.get_mut("recorded") else {
        panic!("recording header")
    };
    header.insert(
        "commit",
        Value::String("1111111111111111111111111111111111111111".into()),
    );
    assert_eq!(
        replay(&changed, |_| panic!("wrong provenance must not run")),
        Err("wrong suffix recording provenance".into())
    );
    let mut changed = original.clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows")
    };
    assert!(rows.pop().is_some());
    assert_eq!(
        replay(&changed, |_| panic!("missing row must not run")),
        Err("suffix row roster differs".into())
    );
    assert_eq!(
        replay(original, |_| Ok(None)),
        Err("executed 0 suffix cases, expected 125".into())
    );
}

#[test]
fn rejects_a_missing_observed_output() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    let row = object(&checked_rows(document).unwrap()[0]);
    let mut actual = observe(document, row).unwrap();
    assert_eq!(compare(row, &actual), Ok(ROSTER_LEN));
    assert!(actual.files.remove("suffix-typecheck/quint.log").is_some());
    let mut actual = Some(actual);
    assert_eq!(
        replay(document, |_| Ok(actual.take())),
        Err("roster: output suffix-typecheck/quint.log missing".into())
    );
}

#[test]
fn replay_rejects_a_removed_expected_refusal() {
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let mut changed = object(&parsed).clone();
    let Some(Value::Array(rows)) = changed.get_mut("rows") else {
        panic!("recording rows")
    };
    let row = rows
        .iter_mut()
        .find_map(|row| match row {
            Value::Object(row) if text(field(row, "label")) == "typecheck-error-word" => Some(row),
            _ => None,
        })
        .unwrap();
    let Some(Value::Object(record)) = row.get_mut("record") else {
        panic!("recording verdict")
    };
    record.insert("failure", Value::Null);
    assert_eq!(
        replay(&changed, |row| observe(&changed, row).map(Some)),
        Err("typecheck-error-word: refusal identity differs".into())
    );
}
