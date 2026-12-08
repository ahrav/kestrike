//! The recorded digests verify that committed traces reproduce the frozen loss writer's Quint input bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::fixture_writers::{BINARY, Scratch, parsed, top, write_script};
use crate::scratch_support::scratch_root;

const RECORD: &str = include_str!("../../src/quint_check/loss_writer_recorded.json");
const TRACES: &str = "crates/kestrike/src/failover/loss_replay_fixtures";
const TOOL: &str = "loss_fixtures";
const ROWS: &[&str] = &[
    "writes",
    "writes-empty",
    "nonempty",
    "output-file",
    "invalid-jobs",
    "missing",
    "child",
    "timeout",
    "short",
    "malformed",
    "no-loss-state",
    "equal-states",
    "left-out-retirement",
    "left-out-naming",
    "left-out-provision",
    "left-out-version",
    "left-out-spare",
    "left-out-flip",
];

fn object(value: &Value) -> &Object {
    let Value::Object(value) = value else {
        panic!("expected an object")
    };
    value
}

fn items(value: &Value) -> &[Value] {
    let Value::Array(value) = value else {
        panic!("expected an array")
    };
    value
}

fn text(value: &Value) -> &str {
    let Value::String(value) = value else {
        panic!("expected text")
    };
    value.to_str().expect("recorded text is UTF-8")
}

fn at<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("recording lacks {key}"))
}

fn word<'a>(row: &'a Object, key: &str) -> &'a str {
    text(at(row, key))
}

fn number(row: &Object, key: &str) -> usize {
    let Value::Integer(value) = at(row, key) else {
        panic!("expected integer for {key}")
    };
    value
        .to_string()
        .parse()
        .expect("recorded count fits usize")
}

fn corpus(document: &Object) -> Result<(&[Value], &[Value]), String> {
    let provenance = object(at(document, "recorded"));
    let expected = parsed(
        r#"{"commit":"a5acb7e7615a30e733759207906ebf1d15e907b8","blobs":{"quint/loss_fixtures.py":"6090775aae059e5aebc25f1fd39c11fddb252a50","quint/loss_check.py":"47e32e7f68c9d1109f5c1d6a5da2e90470361a27","quint/loss.qnt":"e053180de18c8f7d23685331719eb6c6ba670652","crates/kestrike-tools/src/fixtures/loss_recorded.json":"3ee71e97713f73344b1aaf64449e9684e8588c1c"},"fixtures_tree":"2afd50f344762b4a3b8d90e72b23df1a4d8ce806","python":"3.9.25","locale":"C.UTF-8","command":"LC_ALL=C.UTF-8 python3 -I -B -c \"$RECORDER\""}"#,
    );
    if provenance != &expected {
        return Err("wrong frozen writer provenance".into());
    }
    let jobs = items(at(document, "jobs"));
    let rows = items(at(document, "rows"));
    if jobs.len() != 118
        || jobs
            .iter()
            .map(|j| word(object(j), "name"))
            .collect::<BTreeSet<_>>()
            .len()
            != 118
    {
        return Err("the recording must declare 118 distinct jobs".into());
    }
    if rows
        .iter()
        .map(|r| word(object(r), "id"))
        .ne(ROWS.iter().copied())
    {
        return Err("the recording lacks the required ordered cases".into());
    }
    Ok((jobs, rows))
}

fn raws(scratch: &Path, jobs: &[Value]) {
    fs::create_dir(scratch.join("raw")).unwrap();
    for job in jobs.iter().map(object) {
        let name = word(job, "name");
        let file = top().join(TRACES).join(format!("{name}.itf.json"));
        let bytes = fs::read(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        assert_eq!(
            hexdigest(&bytes),
            word(job, "published"),
            "{name}: committed bytes"
        );
        let mut clean = parsed(std::str::from_utf8(&bytes).unwrap());
        let format = at(object(at(&clean, "#meta")), "format").clone();
        let mut meta = Object::new();
        meta.insert("format", format);
        clean.insert("#meta", Value::Object(meta));
        let raw = json::dump(&Value::Object(clean));
        assert_eq!(
            hexdigest(raw.as_bytes()),
            word(job, "raw"),
            "{name}: Quint input bytes"
        );
        fs::write(scratch.join("raw").join(name), raw).unwrap();
    }
}

fn digest(path: &Path) -> Result<String, String> {
    fs::read(path)
        .map(|bytes| hexdigest(&bytes))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn compare_result(row: &Object, out: &Path, fault: &str, actual: &Output) -> Result<(), String> {
    let id = word(row, "id");
    let exit = i32::try_from(number(row, "exit")).unwrap();
    if actual.status.code() != Some(exit) || actual.stdout != word(row, "stdout").as_bytes() {
        return Err(format!("{id}: unexpected exit or stdout: {actual:?}"));
    }
    let stderr = std::str::from_utf8(&actual.stderr).map_err(|error| error.to_string())?;
    let stderr = stderr.replace(out.to_str().unwrap(), "{out}");
    let head = word(row, "child_stderr");
    let Some(diagnostic) = stderr.strip_prefix(head) else {
        return Err(format!("{id}: missing Quint stderr: {stderr:?}"));
    };
    let frozen = word(row, "stderr");
    let words = diagnostic.strip_suffix('\n').unwrap_or(diagnostic);
    let invalid = format!("{fault}: Quint wrote no readable trace: ");
    let matches = match id {
        "writes" | "writes-empty" => stderr == frozen,
        "invalid-jobs" => frozen.split_once(": error: ").is_some_and(|(_, reason)| {
            let mut lines = diagnostic.lines();
            lines.next() == Some("usage: loss_fixtures [-h] --quint QUINT --output OUTPUT [--jobs JOBS] [--timeout TIMEOUT]")
                && lines.next().is_some_and(|line| line.strip_prefix("loss_fixtures: error: ") == Some(reason))
                && lines.next().is_none()
        }),
        "output-file" => frozen.starts_with("NotADirectoryError: [Errno 20] Not a directory: ")
            && words == "loss_fixtures: {out}: Not a directory (os error 20)",
        "missing" => frozen.starts_with(&format!("ValueError: {invalid}[Errno 2] No such file or directory: "))
            && words == format!("loss_fixtures: {invalid}No such file or directory (os error 2)"),
        "malformed" => frozen.starts_with(&format!("ValueError: {invalid}Expecting property name enclosed in double quotes:"))
            && words == format!("loss_fixtures: {invalid}expected a key at byte 2"),
        "no-loss-state" => frozen == format!("ValueError: {fault}: the trace holds no loss state: KeyError('lossCase::loss::st')")
            && words == format!("loss_fixtures: {fault}: the trace holds no loss state: no key 'lossCase::loss::st'"),
        "child" => frozen == format!("CalledProcessError: {fault}: exit status 9")
            && words == format!("loss_fixtures: {fault}: Quint ended with exit status: 9"),
        "timeout" => frozen == format!("TimeoutExpired: {fault}: timed out after 1 seconds")
            && words == format!("loss_fixtures: {fault}: Quint ran past 1 seconds and was sent SIGKILL"),
        _ => frozen.strip_prefix("ValueError: ").is_some_and(|wanted| {
            words.strip_prefix("loss_fixtures: ") == Some(wanted)
        }),
    };
    if !matches || (!stderr.is_empty() && !stderr.ends_with('\n')) {
        return Err(format!("{id}: stderr {stderr:?} disagrees with {frozen:?}"));
    }
    Ok(())
}

fn listed(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    entries
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| error.to_string())
        })
        .collect()
}

fn published(out: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    match fs::symlink_metadata(out) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.to_string()),
        Ok(meta) if meta.is_file() => {
            files.insert(String::new(), digest(out)?);
        }
        Ok(meta) if meta.is_dir() => {
            for path in listed(out)? {
                let kind = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
                if !kind.is_dir() {
                    if !kind.is_file() {
                        return Err(format!("{}: expected a regular file", path.display()));
                    }
                    files.insert(
                        path.file_name().unwrap().to_str().unwrap().into(),
                        digest(&path)?,
                    );
                }
            }
        }
        Ok(_) => return Err("output has another type".into()),
    }
    Ok(files)
}

fn expected_files(row: &Object, jobs: &[Value]) -> BTreeMap<String, String> {
    match at(row, "files") {
        Value::Null => jobs
            .iter()
            .map(object)
            .map(|job| {
                (
                    format!("{}.itf.json", word(job, "name")),
                    word(job, "published").to_owned(),
                )
            })
            .collect(),
        files => object(files)
            .iter()
            .map(|(name, hash)| (name.to_str().unwrap().into(), text(hash).into()))
            .collect(),
    }
}

fn compare_jobs(root: &Path, out: &Path, row: &Object, jobs: &[Value]) -> Result<(), String> {
    let calls = root.join("calls");
    let names = fs::read_to_string(calls.join("_order"))
        .or_else(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Ok(String::new())
            } else {
                Err(error)
            }
        })
        .map_err(|error| error.to_string())?;
    let ran = number(row, "runs");
    let jobs = jobs.get(..ran).ok_or("run count exceeds declaration")?;
    if names
        .lines()
        .ne(jobs.iter().map(|job| word(object(job), "name")))
    {
        return Err(format!("unexpected job order: {names:?}"));
    }
    let expected_dirs: BTreeSet<_> = jobs.iter().map(|job| word(object(job), "name")).collect();
    let dirs: BTreeSet<_> = if out.is_dir() {
        listed(out)?
            .into_iter()
            .filter(|path| path.is_dir())
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect()
    } else {
        BTreeSet::new()
    };
    if dirs.iter().map(String::as_str).ne(expected_dirs) {
        return Err(format!("unexpected job directories: {dirs:?}"));
    }
    for (index, job) in jobs.iter().map(object).enumerate() {
        let name = word(job, "name");
        let directory = out.join(name);
        let got = fs::read_to_string(calls.join(name)).map_err(|error| error.to_string())?;
        if got.lines().ne(items(at(job, "argv")).iter().map(text)) {
            return Err(format!("{name}: argv differs: {got:?}"));
        }
        if digest(&directory.join("case.qnt"))? != word(job, "case")
            || digest(&directory.join("loss.qnt"))? != word(job, "copy")
        {
            return Err(format!("{name}: the case or model bytes differ"));
        }
        let fault = if index == 1 {
            word(row, "mode")
        } else {
            "none"
        };
        let raw = directory.join("quint.itf.json");
        match fault {
            "missing" | "child" | "timeout" if raw.exists() => {
                return Err(format!("{name}: unexpected raw trace"));
            }
            "missing" | "child" | "timeout" => (),
            "override" if digest(&raw)? != hexdigest(word(row, "override").as_bytes()) => {
                return Err(format!("{name}: the raw fault bytes differ"));
            }
            "override" => (),
            _ if digest(&raw)? != word(job, "raw") => {
                return Err(format!("{name}: the raw trace differs"));
            }
            _ => (),
        }
        let mut expected = BTreeSet::from(["case.qnt".to_owned(), "loss.qnt".to_owned()]);
        if !matches!(fault, "missing" | "child" | "timeout") {
            expected.insert("quint.itf.json".to_owned());
        }
        let id = word(row, "id");
        if id == "equal-states" || (number(row, "exit") == 1 && index == 0) {
            expected.insert(format!("{name}.itf.json.new"));
        }
        let mut actual = BTreeSet::new();
        for path in listed(&directory)? {
            if !fs::symlink_metadata(&path)
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err(format!("{}: expected a regular job file", path.display()));
            }
            actual.insert(path.file_name().unwrap().to_str().unwrap().to_owned());
        }
        if actual != expected {
            return Err(format!("{name}: unexpected job files: {actual:?}"));
        }
    }
    Ok(())
}

fn replay(root: &Path, document: &Object, row: &Object, jobs: &[Value]) -> Result<PathBuf, String> {
    let quint = root.join("quint");
    let calls = root.join("calls");
    let out = root.join(word(row, "id"));
    fs::create_dir(&calls).unwrap();
    match at(row, "initial") {
        Value::Null => (),
        initial => match text(initial) {
            "empty" => fs::create_dir(&out).unwrap(),
            "entry" => {
                fs::create_dir(&out).unwrap();
                fs::write(out.join("already-there"), "keep these bytes\n").unwrap();
            }
            "file" => fs::write(&out, "keep these bytes\n").unwrap(),
            other => return Err(format!("unknown output preparation {other}")),
        },
    }
    if !quint.exists() {
        write_script(&quint, word(document, "quint"));
    }
    fs::write(root.join("override"), word(row, "override")).unwrap();
    let fault = word(object(&jobs[1]), "name");
    let result = Command::new(BINARY)
        .arg(top())
        .arg(TOOL)
        .arg("--quint")
        .arg(quint)
        .arg("--output")
        .arg(&out)
        .args(items(at(row, "args")).iter().map(text))
        .env("LOSS_FAULT", word(row, "mode"))
        .env("LOSS_FAULT_JOB", fault)
        .output()
        .expect("the fixture tool starts");
    compare_result(row, &out, fault, &result)?;
    compare_jobs(root, &out, row, jobs)?;
    fs::remove_dir_all(calls).unwrap();
    Ok(out)
}

fn compare_published(out: &Path, row: &Object, jobs: &[Value]) -> Result<(), String> {
    let expected = expected_files(row, jobs);
    if published(out)? != expected {
        return Err(format!("{}: published files differ", word(row, "id")));
    }
    if matches!(at(row, "files"), Value::Null) {
        let committed = top().join(TRACES);
        for name in expected.keys() {
            let read = |path: PathBuf| {
                fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))
            };
            if read(out.join(name))? != read(committed.join(name))? {
                return Err(format!("{name}: differs from the committed bytes"));
            }
        }
    }
    Ok(())
}

fn recording() -> Object {
    object(&json::parse_unique(RECORD).expect("the recording is strict JSON")).clone()
}

fn replay_rows(document: &Object, jobs: &[Value], rows: &[Value]) -> Result<usize, String> {
    if rows.is_empty() {
        return Err("no writer cases executed".into());
    }
    let scratch = Scratch::beneath(scratch_root());
    raws(&scratch.0, jobs);
    let mut executed = 0;
    for row in rows.iter().map(object) {
        let out = replay(&scratch.0, document, row, jobs)
            .map_err(|error| format!("{}: {error}", word(row, "id")))?;
        compare_published(&out, row, jobs)?;
        executed += 1;
    }
    Ok(executed)
}

#[test]
fn loss_writer_replays_the_frozen_command() {
    let document = recording();
    let (jobs, rows) = corpus(&document).unwrap();
    assert_eq!(replay_rows(&document, jobs, rows).unwrap(), ROWS.len());
}

#[test]
fn loss_writer_refuses_an_occupied_output_before_quint_starts() {
    let document = recording();
    let (jobs, rows) = corpus(&document).unwrap();
    let row = rows
        .iter()
        .find(|row| word(object(row), "id") == "nonempty")
        .unwrap();
    assert_eq!(
        replay_rows(&document, jobs, std::slice::from_ref(row)),
        Ok(1)
    );
}

#[test]
fn loss_writer_replay_rejects_missing_rows_output_and_wrong_provenance() {
    let original = recording();
    let (jobs, rows) = corpus(&original).unwrap();
    let mut wrong = original.clone();
    let mut provenance = object(at(&original, "recorded")).clone();
    provenance.insert(
        "commit",
        Value::String("0000000000000000000000000000000000000001".into()),
    );
    wrong.insert("recorded", Value::Object(provenance));
    assert_eq!(
        corpus(&wrong).unwrap_err(),
        "wrong frozen writer provenance"
    );
    let mut missing = original.clone();
    missing.insert("rows", Value::Array(rows[1..].to_vec()));
    assert_eq!(
        corpus(&missing).unwrap_err(),
        "the recording lacks the required ordered cases"
    );
    assert_eq!(
        replay_rows(&original, jobs, &[]),
        Err("no writer cases executed".into())
    );
    let scratch = Scratch::beneath(scratch_root());
    raws(&scratch.0, jobs);
    let first = object(&rows[0]);
    let out = replay(&scratch.0, &original, first, jobs).unwrap();
    compare_published(&out, first, jobs).unwrap();
    fs::remove_file(out.join(format!("{}.itf.json", word(object(&jobs[1]), "name")))).unwrap();
    assert_eq!(
        compare_published(&out, first, jobs),
        Err("writes: published files differ".into())
    );
}

#[test]
fn loss_writer_replay_rejects_a_false_refusal_identity() {
    let original = recording();
    let (jobs, rows) = corpus(&original).unwrap();
    let row = rows
        .iter()
        .map(object)
        .find(|row| word(row, "id") == "left-out-spare")
        .unwrap();
    let mut false_reason = row.clone();
    false_reason.insert(
        "stderr",
        Value::String("ValueError: a different rule refused".into()),
    );
    let error = replay_rows(&original, jobs, &[Value::Object(false_reason)]).unwrap_err();
    assert!(
        error.contains("disagrees with \"ValueError: a different rule refused\""),
        "{error}"
    );
}

#[test]
fn loss_writer_refuses_a_trace_destination_before_lookup() {
    let scratch = Scratch::beneath(scratch_root());
    let old = scratch.0.join("run_host_loss.itf.json");
    let before = b"keep these bytes\n";
    fs::write(&old, before).unwrap();
    let run = || {
        let result = Command::new(BINARY)
            .arg(top())
            .args([TOOL, "--quint", "missing-quint", "--output"])
            .arg(&scratch.0)
            .env("PATH", "")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        String::from_utf8(result.stderr).unwrap()
    };
    assert_eq!(
        run(),
        format!(
            "{TOOL}: {}: the output directory holds entries\n",
            scratch.0.display()
        )
    );
    assert_eq!(listed(&scratch.0).unwrap(), std::slice::from_ref(&old));
    assert_eq!(fs::read(&old).unwrap(), before);
    fs::remove_file(old).unwrap();
    assert_eq!(
        run(),
        format!("{TOOL}: missing-quint: no executable of that name on PATH\n")
    );
    assert!(listed(&scratch.0).unwrap().is_empty());
}
