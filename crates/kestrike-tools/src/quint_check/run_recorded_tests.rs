//! Replay compares each `RunCase` end, both streams and the case's files against the recording.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};
use std::sync::LazyLock;

use regex::Regex;

use super::super::case_tests::{array, fields, object, text};
use super::super::{Case, DISPATCH, End, RunCase};
use super::{blobs, checked_head, rows, top};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;

#[path = "run_live_tests.rs"]
mod live;
#[path = "run_native_tests.rs"]
mod native;

const DOCUMENT: &str = include_str!("run_recorded.json");
const ROWS: usize = 170;
const BLOBS: usize = 403;
const BASE: &str = "6fc6858b1b03e3c5c25a80d961eb9adbf3566b1c";
const FIELDS: &[&str] = &[
    "label", "case", "probe", "fault", "report", "start", "status", "code", "stdout", "stderr",
    "result", "refusal", "made", "files",
];
static PASS_SECONDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(PASS [^\n]+ \()[0-9]+\.[0-9]+(s\))$").unwrap());

fn check_provenance(document: &str, top: &Path) -> Result<(), String> {
    let parsed = json::parse_unique(document).map_err(|error| error.to_string())?;
    let (head, script) = checked_head(object(&parsed), "recorded")?;
    if head.get("python").map(text) != Some("3.9.25") || head.get("commit").map(text) != Some(BASE)
    {
        return Err("recording revision or interpreter differs".into());
    }
    let inputs = blobs(document)?;
    if inputs.len() != BLOBS {
        return Err(format!(
            "expected {BLOBS} input blobs, got {}",
            inputs.len()
        ));
    }
    for (path, expected) in std::iter::once(("quint/check.py".into(), script.into())).chain(inputs)
    {
        let relative = Path::new(&path);
        if !(relative.starts_with("quint") || relative.starts_with("crates"))
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(format!("invalid recording input path: {path}"));
        }
        let bytes = fs::read(top.join(relative)).map_err(|error| format!("{path}: {error}"))?;
        let actual = blob_id::<sha1::Sha1>(&bytes);
        if actual != expected {
            return Err(format!("{path} is blob {actual}, recorded {expected}"));
        }
    }
    Ok(())
}

fn read_rows(document: &str) -> Result<Vec<Value>, String> {
    read_rows_with_count(document, ROWS)
}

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
        End::Stopped(actual) if wants_refusal && !wants_result => {
            if code != &Value::Integer(u64::from(actual).into()) {
                return Err("exit status differs".into());
            }
            if refusal(row) != ("SystemExit", actual.to_string().as_str()) {
                return Err("signal refusal differs".into());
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

type Call<'a> = dyn FnMut(&mut RunCase<'_>) + 'a;

fn replay(
    document: &str,
    mut prepare: impl FnMut(&Object, &Path, &mut Call<'_>) -> Option<Evidence>,
) -> Result<usize, String> {
    let top = top();
    check_provenance(document, &top)?;
    let entries = read_rows(document)?;
    let source = top.join("quint");
    let loaded = DISPATCH.load_cases(&source).map_err(|e| e.to_string())?;
    let workers = Integer::from(2u64);
    let mut executed = 0;
    for value in &entries {
        let row = object(value);
        let label = text(row.get("label").unwrap());
        let case = Case::try_from(fields(row.get("case").unwrap()))
            .map_err(|e| format!("{label}: {e}"))?;
        let scratch = Scratch::new("quint-run-corpus");
        let out = scratch.0.join("out");
        let quint = scratch.0.join("quint 'stub");
        fs::create_dir(&out).map_err(|e| format!("{label}: {e}"))?;
        let mut end = None;
        let evidence = prepare(row, &scratch.0, &mut |runner| {
            assert!(end.is_none(), "{label}: the runner may be called once");
            end = Some(runner(
                &loaded,
                &case,
                &source,
                &out,
                quint.as_os_str(),
                &workers,
            ));
            executed += 1;
        });
        match (end, evidence) {
            (Some(end), Some(evidence)) => compare_end(row, end, &evidence.status)
                .and_then(|()| compare_evidence(row, evidence))
                .map_err(|error| format!("{label}: {error}"))?,
            (None, None) => (),
            (None, Some(_)) => {
                return Err(format!("{label}: evidence without a RunCase invocation"));
            }
            (Some(_), None) => return Err(format!("{label}: missing evidence after RunCase")),
        }
    }
    if executed != entries.len() {
        return Err(format!("executed {executed} of {} rows", entries.len()));
    }
    Ok(executed)
}

fn stand_in(row: &Object, scratch: &Path, call: &mut Call<'_>) -> Evidence {
    let get = |key| row.get(key).unwrap();
    let end = if let Value::Object(result) = get("result") {
        let mut result = result.clone();
        assert_eq!(result.get("seconds").map(text), Some("{float}"));
        result.insert("seconds", Value::Float(0.01));
        if result.get("port") != Some(&Value::Null) {
            assert_eq!(result.get("port").map(text), Some("{port}"));
            result.insert("port", Value::Integer(32768u64.into()));
        }
        End::Passed(Value::Object(result))
    } else {
        let (kind, message) = refusal(row);
        match kind {
            "Incomplete" => End::Incomplete(message.into()),
            "SystemExit" => End::Stopped(message.parse().unwrap()),
            "RuntimeError" | "ValueError" | "KeyError" | "UnicodeDecodeError"
            | "FileExistsError" | "FileNotFoundError" => End::Failed(message.into()),
            _ => panic!("unknown refusal class: {kind}"),
        }
    };
    let mut single = Some(end);
    call(&mut |_, selected, source, out, binary, workers| {
        assert_eq!(selected.fields(), &fields(get("case")));
        assert_eq!(source, top().join("quint"));
        assert_eq!(out, scratch.join("out"));
        assert_eq!(binary, scratch.join("quint 'stub").as_os_str());
        assert_eq!(*workers, 2u64.into());
        single.take().unwrap()
    });
    Evidence {
        status: get("status").clone(),
        stdout: text(get("stdout")).replace("{seconds}", "0.01"),
        stderr: text(get("stderr")).into(),
        made: *get("made") == Value::Bool(true),
        files: object(get("files")).clone(),
    }
}

fn recorded_stand_in(
    mut inspect: impl FnMut(&Object, &mut Evidence),
) -> impl FnMut(&Object, &Path, &mut Call<'_>) -> Option<Evidence> {
    let mut next = read_rows(DOCUMENT).unwrap().into_iter();
    move |expected, scratch, call| {
        let input = next.next().expect("the requested row has a stand-in");
        let input = object(&input);
        assert_eq!(input.get("label"), expected.get("label"));
        let mut evidence = stand_in(input, scratch, call);
        inspect(input, &mut evidence);
        Some(evidence)
    }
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

#[test]
fn every_recorded_end_and_its_evidence_pass_through_run_case() {
    assert_eq!(replay(DOCUMENT, recorded_stand_in(|_, _| {})), Ok(ROWS));
}

#[test]
fn a_missing_row_or_output_and_zero_calls_are_refused() {
    let missing_row = changed(DOCUMENT, |_, rows| {
        rows.pop().unwrap();
    });
    assert_eq!(
        replay(&missing_row, |_, _, _| panic!(
            "an incomplete corpus must not run"
        )),
        Err("expected 170 rows, got 169".into())
    );
    assert_eq!(
        replay(
            DOCUMENT,
            recorded_stand_in(|row, evidence| {
                if row.get("label").map(text) == Some("typecheck") {
                    evidence.files.remove("quint.log").unwrap();
                }
            })
        ),
        Err("typecheck: output quint.log missing".into())
    );
    assert_eq!(
        replay(DOCUMENT, |_, _, _| None),
        Err("executed 0 of 170 rows".into())
    );
    assert_eq!(
        replay(DOCUMENT, |_, _, _| Some(Evidence {
            status: Value::Null,
            stdout: String::new(),
            stderr: String::new(),
            made: false,
            files: Object::new(),
        })),
        Err("typecheck: evidence without a RunCase invocation".into())
    );
}

#[test]
fn a_wrong_script_blob_is_refused_before_any_case_runs() {
    let bad = changed(DOCUMENT, |doc, _| {
        let mut head = object(doc.get("recorded").unwrap()).clone();
        head.insert("blob", Value::String("0".repeat(40).into()));
        doc.insert("recorded", Value::Object(head));
    });
    let error = replay(&bad, |_, _, _| panic!("wrong provenance must not run")).unwrap_err();
    assert!(error.starts_with("quint/check.py is blob "), "{error}");
    assert!(
        error.ends_with(&format!(", recorded {}", "0".repeat(40))),
        "{error}"
    );
}

#[test]
fn an_altered_expected_verdict_fails_after_the_case_runs() {
    let unchanged = changed(DOCUMENT, |_, _| {});
    assert_eq!(replay(&unchanged, recorded_stand_in(|_, _| {})), Ok(ROWS));
    let changed = changed(DOCUMENT, |_, rows| {
        let mut row = object(&rows[0]).clone();
        assert_eq!(row.get("label").map(text), Some("typecheck"));
        let mut result = object(row.get("result").unwrap()).clone();
        result.insert("returncode", Value::Integer(1u64.into()));
        row.insert("result", Value::Object(result));
        rows[0] = Value::Object(row);
    });
    let mut ran = false;
    let error = replay(&changed, recorded_stand_in(|_, _| ran = true)).unwrap_err();
    assert!(ran);
    assert_eq!(error, "typecheck: result differs");
}

#[test]
fn recorded_shells_observe_the_start_for_typecheck_tlc_and_both_replay_shims() {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use crate::fixtures::tests::script;
    use crate::process::{self, GroupStop};

    let document = json::parse_unique(DOCUMENT).unwrap();
    let entries = read_rows(DOCUMENT).unwrap();
    for label in ["typecheck", "safety", "connect-replay", "creation-replay"] {
        let row = entries
            .iter()
            .map(object)
            .find(|row| row.get("label").map(text) == Some(label))
            .unwrap();
        let get = |key| row.get(key).unwrap();
        let scratch = Scratch::new("quint-run-shell");
        let root = scratch.0.to_str().unwrap();
        let top = scratch.0.join("top");
        fs::create_dir(&top).unwrap();
        let expand = |s: &str| {
            s.replace("{top}", top.to_str().unwrap())
                .replace("{scratch}", root)
                .replace("{port}", "32768")
        };
        let start = object(get("start"));
        let argv = array(start.get("argv").unwrap());
        let cwd = expand(text(start.get("cwd").unwrap()));
        let env = object(start.get("environment").unwrap());
        let case_dir = scratch.0.join("out").join(label);
        fs::create_dir_all(&case_dir).unwrap();
        fs::create_dir(scratch.0.join("tools")).unwrap();
        fs::write(scratch.0.join("report"), text(get("report"))).unwrap();
        script(
            &scratch.0.join("quint 'stub"),
            text(object(&document).get("quint").unwrap()),
        );
        script(
            &scratch.0.join("tools/cargo"),
            text(object(&document).get("cargo").unwrap()),
        );
        let files = object(get("files"));
        if let Some(shim) = files.get("bin/quint") {
            fs::create_dir(case_dir.join("bin")).unwrap();
            script(
                &case_dir.join("bin/quint"),
                &expand(text(object(shim).get("text").unwrap())),
            );
        }
        let logfile = case_dir.join("quint.log");
        let log = fs::File::create_new(&logfile).unwrap();
        let mut child = Command::new(expand(text(&argv[0])))
            .args(argv[1..].iter().map(|v| expand(text(v))))
            .current_dir(&cwd)
            .env_clear()
            .envs(
                env.iter()
                    .map(|(name, value)| (name.to_str().unwrap(), expand(text(value)))),
            )
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let status = match process::exited_within(&mut child, Duration::from_secs(5), None) {
            Ok(Some(status)) => status,
            other => {
                let stop = GroupStop::new(Duration::from_secs(1), None, None, process::POLL);
                let stopped = process::stop_group(&mut child, &stop);
                panic!("{label}: shell did not exit: {other:?}; cleanup: {stopped:?}");
            }
        };
        let expected = super::super::case_tests::count(get("status")).unwrap();
        assert_eq!(
            process::exit_code(status).to_string(),
            expected.to_string(),
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(logfile).unwrap(),
            expand(text(files.get("quint.log").unwrap())),
            "{label}"
        );
    }
}
