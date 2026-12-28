//! The recorded digests verify that committed traces reproduce the frozen loss writer's Quint input bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::fixture_writers::{BINARY, parsed, top, write_script};
use crate::paths::tests::Scratch;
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
    "child-after-trace",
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
    // The note states what was recorded after `commit`; every other member is held to the literal below.
    let mut provenance = object(at(document, "recorded")).clone();
    if !matches!(provenance.remove("note"), Some(Value::String(_))) {
        return Err("wrong frozen writer provenance".into());
    }
    let expected = parsed(
        r#"{"commit":"a5acb7e7615a30e733759207906ebf1d15e907b8","blobs":{"quint/loss_fixtures.py":"6090775aae059e5aebc25f1fd39c11fddb252a50","quint/loss_check.py":"47e32e7f68c9d1109f5c1d6a5da2e90470361a27","quint/loss.qnt":"5f3e877efa59bdb0665177218468ee5906710bfe","crates/kestrike-tools/src/fixtures/loss_recorded.json":"3ee71e97713f73344b1aaf64449e9684e8588c1c"},"fixtures_tree":"8a6f72835452616a84d5cee96d20926509b0cb52","python":"3.9.25","locale":"C.UTF-8","command":"LC_ALL=C.UTF-8 python3 -I -B -c \"$RECORDER\""}"#,
    );
    if provenance != expected {
        return Err("wrong frozen writer provenance".into());
    }
    if hexdigest(word(document, "quint").as_bytes())
        != "584162d10d183dfaa66e2391bfc16c3771d788b9595547c728ee2b274684a650"
    {
        return Err("the recorded Quint stand-in differs".into());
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
    use kestrike_tools::quint_check::{Case, CaseFields, Command as CaseCommand};
    let case = Case::try_from(CaseFields {
        family: "loss".into(),
        command: CaseCommand::Replay,
        ..CaseFields::new("loss-replay")
    })
    .map_err(|error| error.to_string())?;
    let declared = kestrike_tools::quint_check::DISPATCH
        .replay_traces(&case)
        .map_err(|error| error.to_string())?
        .ok_or("no loss declaration")?;
    if jobs
        .iter()
        .map(|job| word(object(job), "name"))
        .ne(declared.traces().iter().map(|trace| trace.name()))
    {
        return Err("recorded jobs differ from the loss declaration".into());
    }
    if rows
        .iter()
        .map(|r| word(object(r), "id"))
        .ne(ROWS.iter().copied())
    {
        return Err("the recording lacks the required ordered cases".into());
    }
    for row in rows.iter().map(object) {
        args(row)?;
    }
    check_credit_rows(rows, jobs)?;
    Ok((jobs, rows))
}

fn check_credit_rows(rows: &[Value], jobs: &[Value]) -> Result<(), String> {
    let archived = include_str!("../../src/fixtures/loss_recorded.json");
    use kestrike_tools::red_green::tree::blob_id;
    if blob_id::<sha1::Sha1>(archived.as_bytes()) != "3ee71e97713f73344b1aaf64449e9684e8588c1c" {
        return Err("the archived loss histories differ".into());
    }
    let source = parsed(archived);
    let histories = items(at(&source, "calls"));
    let job = object(&jobs[1]);
    let count = number(object(at(job, "fields")), "steps")
        .checked_add(1)
        .unwrap();
    for (rule, at_source) in [
        ("retirement", 3),
        ("naming", 27),
        ("provision", 15),
        ("version", 17),
        ("spare", 19),
        ("flip", 21),
    ] {
        let id = format!("left-out-{rule}");
        let row = rows
            .iter()
            .map(object)
            .find(|row| word(row, "id") == id)
            .unwrap();
        let source = object(&histories[at_source]);
        let states = items(at(source, "states"));
        let pad = count.checked_sub(states.len()).unwrap();
        let mut expected = Object::new();
        expected.insert("#meta", Value::Object(parsed(r#"{"format":"ITF"}"#)));
        let states = std::iter::repeat_n(&states[0], pad)
            .chain(states.iter())
            .cloned()
            .collect();
        expected.insert("states", Value::Array(states));
        let (at_state, reason) = word(source, "result")
            .strip_prefix("state ")
            .unwrap()
            .split_once(": ")
            .unwrap();
        let at_state = at_state.parse::<usize>().unwrap().checked_add(pad).unwrap();
        let diagnostic = format!(
            "ValueError: {}: the replay leaves this trace out: state {at_state}: {reason}",
            word(job, "name")
        );
        if word(row, "override") != json::dump(&Value::Object(expected))
            || word(row, "stderr") != diagnostic
        {
            return Err(format!("{id}: does not match its archived refusal"));
        }
    }
    Ok(())
}

fn args(row: &Object) -> Result<&'static [&'static str], String> {
    let id = word(row, "id");
    let expected: &[_] = match id {
        "invalid-jobs" => &["--jobs", "0"],
        "timeout" => &["--jobs", "1", "--timeout", "1"],
        _ => &["--jobs", "1", "--timeout", "0"],
    };
    if items(at(row, "args"))
        .iter()
        .map(text)
        .ne(expected.iter().copied())
    {
        return Err(format!("{id}: recorded writer options differ"));
    }
    Ok(expected)
}

fn fault_index(row: &Object) -> usize {
    usize::from(word(row, "id") != "timeout")
}

fn raws(scratch: &Path, jobs: &[Value]) -> BTreeMap<String, Vec<u8>> {
    let mut committed = BTreeMap::new();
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
        committed.insert(format!("{name}.itf.json"), bytes);
    }
    committed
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
        "child" | "child-after-trace" => frozen == format!("CalledProcessError: {fault}: exit status 9")
            && words == format!("loss_fixtures: {fault}: Quint ended with exit status: 9"),
        "timeout" => frozen == format!("TimeoutExpired: {fault}: timed out after 1 seconds")
            && words == format!(
                "loss_fixtures: {fault}: Quint ran past 1 seconds{}",
                if cfg!(target_os = "linux") {
                    "; its leader ended and its process group was sent the stop's signals"
                } else {
                    " and was sent SIGKILL"
                }
            ),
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

fn published(out: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let read = |path: &Path| fs::read(path).map_err(|error| format!("{}: {error}", path.display()));
    match fs::symlink_metadata(out) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.to_string()),
        Ok(meta) if meta.is_file() => {
            files.insert(String::new(), read(out)?);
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
                        read(&path)?,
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
    let mut call_names: BTreeSet<_> = jobs
        .iter()
        .map(|job| calls.join(word(object(job), "name")))
        .collect();
    if ran > 0 {
        call_names.insert(calls.join("_order"));
    }
    if listed(&calls)?.into_iter().collect::<BTreeSet<_>>() != call_names {
        return Err("unexpected Quint call log files".into());
    }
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
        let got = fs::read(calls.join(name)).map_err(|error| error.to_string())?;
        let expected = argv_bytes(items(at(job, "argv")).iter().map(text));
        if got != expected {
            return Err(format!("{name}: argv differs: {got:?}"));
        }
        if digest(&directory.join("case.qnt"))? != word(job, "case")
            || digest(&directory.join("loss.qnt"))? != word(job, "copy")
        {
            return Err(format!("{name}: the case or model bytes differ"));
        }
        let fault = if index == fault_index(row) {
            word(row, "mode")
        } else {
            "none"
        };
        let raw = directory.join("quint.itf.json");
        match fault {
            "missing" | "child" | "timeout" => (),
            "override" if word(row, "id") == "equal-states" => {
                if digest(&raw)? != word(object(&jobs[3]), "raw") {
                    return Err(format!("{name}: the duplicate raw trace differs"));
                }
            }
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

fn argv_bytes<'a>(args: impl Iterator<Item = &'a str>) -> Vec<u8> {
    args.flat_map(|arg| arg.bytes().chain(std::iter::once(0)))
        .collect()
}

fn replay(
    root: &Path,
    raw_root: &Path,
    document: &Object,
    row: &Object,
    jobs: &[Value],
) -> Result<PathBuf, String> {
    let extra = args(row)?;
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
    write_script(&quint, word(document, "quint"));
    if word(row, "id") == "equal-states" {
        fs::copy(
            raw_root.join(word(object(&jobs[3]), "name")),
            root.join("override"),
        )
        .unwrap();
    } else {
        fs::write(root.join("override"), word(row, "override")).unwrap();
    }
    let fault = word(object(&jobs[fault_index(row)]), "name");
    let result = Command::new(BINARY)
        .arg(top())
        .arg(TOOL)
        .arg("--quint")
        .arg(quint)
        .arg("--output")
        .arg(&out)
        .args(extra)
        .env("LOSS_RAW", raw_root)
        .env("LOSS_FAULT", word(row, "mode"))
        .env("LOSS_FAULT_JOB", fault)
        .output()
        .expect("the fixture tool starts");
    compare_result(row, &out, fault, &result)?;
    compare_jobs(root, &out, row, jobs)?;
    Ok(out)
}

fn compare_published(
    out: &Path,
    row: &Object,
    jobs: &[Value],
    committed: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    if word(row, "id") == "invalid-jobs" {
        match fs::symlink_metadata(out) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.to_string()),
            Ok(_) => return Err("invalid-jobs: output path exists".into()),
        }
    }
    let expected = expected_files(row, jobs);
    let actual = published(out)?;
    if actual.keys().ne(expected.keys()) {
        return Err(format!("{}: published files differ", word(row, "id")));
    }
    for (name, bytes) in actual {
        if matches!(at(row, "files"), Value::Null) && committed.get(&name) != Some(&bytes) {
            return Err(format!("{name}: differs from the committed bytes"));
        }
        if hexdigest(&bytes) != expected[&name] {
            return Err(format!("{name}: differs from the recorded publication"));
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
    let scratch = Scratch::within(scratch_root(), "test");
    let runs = rows
        .iter()
        .map(|row| number(object(row), "runs"))
        .max()
        .unwrap();
    let committed = raws(&scratch.0, &jobs[..runs]);
    let mut executed = 0;
    for row in rows.iter().map(object) {
        let row_root = Scratch::within(&scratch.0, "test");
        let out = replay(&row_root.0, &scratch.0.join("raw"), document, row, jobs)
            .map_err(|error| format!("{}: {error}", word(row, "id")))?;
        compare_published(&out, row, jobs, &committed)?;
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
    let scratch = Scratch::within(scratch_root(), "test");
    let committed = raws(&scratch.0, jobs);
    let first = object(&rows[0]);
    let row_root = Scratch::within(&scratch.0, "test");
    let out = replay(&row_root.0, &scratch.0.join("raw"), &original, first, jobs).unwrap();
    compare_published(&out, first, jobs, &committed).unwrap();
    fs::remove_file(out.join(format!("{}.itf.json", word(object(&jobs[1]), "name")))).unwrap();
    assert_eq!(
        compare_published(&out, first, jobs, &committed),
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
        at(
            rows.iter()
                .map(object)
                .find(|row| word(row, "id") == "left-out-version")
                .unwrap(),
            "stderr",
        )
        .clone(),
    );
    let error = replay_rows(&original, jobs, &[Value::Object(false_reason)]).unwrap_err();
    assert!(
        error.contains("clears the spare it retired")
            && error.contains("a shard write precedes the settling write"),
        "{error}"
    );
}

fn loss_run(output: &Path) -> String {
    let result = Command::new(BINARY)
        .arg(top())
        .args([TOOL, "--quint", "missing-quint", "--jobs", "1", "--output"])
        .arg(output)
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    String::from_utf8(result.stderr).unwrap()
}

#[test]
fn loss_writer_refuses_an_occupied_output_ahead_of_its_jobs() {
    let scratch = Scratch::within(scratch_root(), "test");
    let old = scratch.0.join("run_host_loss.itf.json");
    let before = b"keep these bytes\n";
    fs::write(&old, before).unwrap();
    assert_eq!(
        loss_run(&scratch.0),
        format!(
            "{TOOL}: {}: the output directory holds entries\n",
            scratch.0.display()
        )
    );
    assert_eq!(listed(&scratch.0).unwrap(), std::slice::from_ref(&old));
    assert_eq!(fs::read(&old).unwrap(), before);
}

#[test]
fn loss_writer_publishes_no_trace_when_its_quint_does_not_start() {
    let scratch = Scratch::within(scratch_root(), "test");
    let stderr = loss_run(&scratch.0);
    let start = format!("{TOOL}: run_host_loss: Quint did not start: ");
    assert!(stderr.starts_with(&start), "{stderr}");
    assert!(
        !scratch.0.join("run_host_loss.itf.json").exists(),
        "the writer published a trace"
    );
    if cfg!(target_os = "linux") {
        assert_eq!(
            stderr,
            format!("{start}No such file or directory (os error 2)\n")
        );
        assert_eq!(
            listed(&scratch.0).unwrap(),
            [scratch.0.join("run_host_loss")]
        );
        assert!(scratch.0.join("run_host_loss").is_dir());
    }
}

#[test]
fn loss_writer_rejects_corpus_drift_before_replay() {
    let document = recording();
    let (jobs, rows) = corpus(&document).unwrap();
    let mut changed = document.clone();
    let mut swapped = jobs.to_vec();
    swapped.swap(0, 1);
    changed.insert("jobs", Value::Array(swapped));
    assert_eq!(
        corpus(&changed).unwrap_err(),
        "recorded jobs differ from the loss declaration"
    );

    let mut changed = document.clone();
    let mut bad_name = jobs.to_vec();
    let mut job = object(&bad_name[0]).clone();
    job.insert("name", Value::String("../outside".into()));
    bad_name[0] = Value::Object(job);
    changed.insert("jobs", Value::Array(bad_name));
    assert_eq!(
        corpus(&changed).unwrap_err(),
        "recorded jobs differ from the loss declaration"
    );

    let mut changed = document.clone();
    changed.insert("quint", Value::String("exit 0\n".into()));
    assert_eq!(
        corpus(&changed).unwrap_err(),
        "the recorded Quint stand-in differs"
    );

    let mut changed = document.clone();
    let mut edited = rows.to_vec();
    let mut row = object(&edited[0]).clone();
    row.insert(
        "args",
        Value::Array(
            ["--output", "outside"]
                .map(|arg| Value::String(arg.into()))
                .into(),
        ),
    );
    edited[0] = Value::Object(row);
    changed.insert("rows", Value::Array(edited));
    assert_eq!(
        corpus(&changed).unwrap_err(),
        "writes: recorded writer options differ"
    );

    let mut changed = document;
    let mut edited = items(at(&changed, "rows")).to_vec();
    let find = |id| {
        edited
            .iter()
            .position(|row| word(object(row), "id") == id)
            .unwrap()
    };
    let index = find("left-out-spare");
    let mut wrong = object(&edited[index]).clone();
    let other = object(&edited[find("left-out-version")]);
    wrong.insert("override", at(other, "override").clone());
    wrong.insert("stderr", at(other, "stderr").clone());
    edited[index] = Value::Object(wrong);
    changed.insert("rows", Value::Array(edited));
    assert_eq!(
        corpus(&changed).unwrap_err(),
        "left-out-spare: does not match its archived refusal"
    );
}

#[test]
fn loss_writer_replay_distinguishes_argument_boundaries_and_output_absence() {
    let original = recording();
    let (jobs, rows) = corpus(&original).unwrap();
    let invalid = rows
        .iter()
        .map(object)
        .find(|row| word(row, "id") == "invalid-jobs")
        .unwrap();
    let scratch = Scratch::within(scratch_root(), "test");
    let raw = scratch.0.join("raw");
    let out = replay(&scratch.0, &raw, &original, invalid, jobs).unwrap();
    let calls = scratch.0.join("calls");
    let no_committed = BTreeMap::new();
    compare_published(&out, invalid, jobs, &no_committed).unwrap();
    fs::create_dir(&out).unwrap();
    assert_eq!(
        compare_published(&out, invalid, jobs, &no_committed),
        Err("invalid-jobs: output path exists".into())
    );
    fs::write(calls.join("run_host_loss"), b"phantom call").unwrap();
    assert_eq!(
        compare_jobs(&scratch.0, &out, invalid, jobs),
        Err("unexpected Quint call log files".into())
    );
    let exact = argv_bytes(["--step", "recipe"].into_iter());
    assert_ne!(exact, argv_bytes(["--step\nrecipe"].into_iter()));
    assert_ne!(exact, argv_bytes(["--step", "recipe\r"].into_iter()));
}
