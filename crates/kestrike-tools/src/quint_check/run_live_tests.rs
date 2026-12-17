//! Replay compares each case directory with the recorded file inventory.

use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::time::Duration;

use super::super::super::run::Runner;
use super::*;
use crate::environ::{self, Environ};
use crate::fixtures::tests::script;
use crate::process::Interrupt;

#[path = "run_dispatch_fixture.rs"]
pub(super) mod dispatch_fixture;

fn fixture(row: &Object, document: &Object, root: &Path) -> Environ {
    let fault = text(row.get("fault").unwrap());
    let bin = root.join("tools");
    fs::create_dir(&bin).unwrap();
    script(&bin.join("cargo"), text(document.get("cargo").unwrap()));
    if fault != "missing-quint" {
        script(
            &root.join("quint 'stub"),
            text(document.get("quint").unwrap()),
        );
    }
    let report = root.join("report");
    fs::write(&report, text(row.get("report").unwrap())).unwrap();
    let mut path = bin.into_os_string();
    path.push(":/usr/bin:/bin");
    let mut env = vec![
        ("LC_ALL".into(), "C.UTF-8".into()),
        ("PATH".into(), path),
        ("PROBE".into(), text(row.get("probe").unwrap()).into()),
        ("REPORT".into(), report.into_os_string()),
        ("TMPDIR".into(), root.into()),
    ];
    if fault == "missing-path" {
        environ::remove(&mut env, "PATH");
    }
    env
}

static ENDPOINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"127\.0\.0\.1:[0-9]+").unwrap());

fn mask(text: &str, root: &Path, project: &Path) -> String {
    let content = text
        .replace(root.to_str().unwrap(), "{scratch}")
        .replace(project.to_str().unwrap(), "{top}");
    ENDPOINT
        .replace_all(&content, "127.0.0.1:{port}")
        .into_owned()
}

fn observed_files(directory: &Path, mask: &impl Fn(&str) -> String) -> Object {
    let mut files = Object::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(at).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let name = path.strip_prefix(directory).unwrap().to_str().unwrap();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                files.insert(format!("{name}/"), Value::Null);
                pending.push(path);
                continue;
            }
            assert!(meta.is_file(), "unexpected output {name}");
            let bytes = fs::read(&path).unwrap();
            let mut record = Object::new();
            let content = match (path.extension().and_then(|s| s.to_str()), name) {
                (Some("qnt"), _) => {
                    record.insert(
                        "sha256",
                        Value::String(crate::python::hexdigest(&bytes).into()),
                    );
                    Value::Object(record)
                }
                (_, "bin/quint") => {
                    record.insert(
                        "text",
                        Value::String(mask(std::str::from_utf8(&bytes).unwrap()).into()),
                    );
                    record.insert(
                        "mode",
                        Value::Integer(u64::from(meta.permissions().mode() & 0o7777).into()),
                    );
                    Value::Object(record)
                }
                _ => match std::str::from_utf8(&bytes) {
                    Ok(content) => Value::String(mask(content).into()),
                    Err(error) => {
                        let (head, tail) = bytes.split_at(error.valid_up_to());
                        record.insert(
                            "text",
                            Value::String(mask(std::str::from_utf8(head).unwrap()).into()),
                        );
                        record.insert("tail_hex", Value::String(crate::python::hex(tail).into()));
                        Value::Object(record)
                    }
                },
            };
            files.insert(name, content);
        }
    }
    files
}

fn signal_at_marker(
    log: &Path,
    interrupt: &Interrupt,
    signal: i32,
    run: &mpsc::Receiver<()>,
) -> Result<(), String> {
    let ready = |held: Vec<u8>| {
        held.split(|&byte| byte == b'\n')
            .any(|line| line == b"signal-ready")
    };
    loop {
        match crate::process_support::marker(log).map(ready) {
            Ok(true) => {
                interrupt.record(signal);
                return Ok(());
            }
            Ok(false) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("the log is no readable marker: {error}")),
        }
        if run.recv_timeout(Duration::from_millis(2)) != Err(mpsc::RecvTimeoutError::Timeout) {
            return Err("the run ended with no ready line in its log".into());
        }
    }
}

pub(super) fn signaled_at_marker<T>(
    log: &Path,
    interrupt: &Interrupt,
    signal: Option<i32>,
    call: impl FnOnce() -> T,
) -> (T, Result<(), String>) {
    std::thread::scope(|scope| {
        let (running, run) = mpsc::channel::<()>();
        let waiter = signal
            .map(|signal| scope.spawn(move || signal_at_marker(log, interrupt, signal, &run)));
        let returned = call();
        drop(running);
        let signaled = waiter.map_or(Ok(()), |waiter| waiter.join().unwrap());
        (returned, signaled)
    })
}

fn actual(
    row: &Object,
    document: &Object,
    top: &Path,
    loaded: &super::super::super::LoadedCases<'_>,
) -> (End, Evidence) {
    let case = Case::try_from(fields(row.get("case").unwrap())).unwrap();
    let root = Scratch::new("quint-run-live");
    let output = root.0.join("out");
    fs::create_dir(&output).unwrap();
    let directory = output.join(&case.fields().name);
    if text(row.get("fault").unwrap()) == "occupied" {
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("kept"), "untouched\n").unwrap();
    }
    let binary = root.0.join("quint 'stub");
    let env = fixture(row, document, &root.0);
    let interrupt = Interrupt::new();
    let mut stdout = Vec::new();
    let probe = text(row.get("probe").unwrap());
    let source = top.join("quint");
    let substitute = dispatch_fixture::dispatch_for(&case, loaded.dispatch())
        .map(|dispatch| dispatch.load_cases(&source).unwrap());
    let loaded = substitute.as_ref().unwrap_or(loaded);
    let fault = text(row.get("fault").unwrap());
    let source = dispatch_fixture::fault_source(&case, fault, top, &root.0).unwrap_or(source);
    let signal = match probe {
        "signal-TERM" => Some(libc::SIGTERM),
        "signal-INT" => Some(libc::SIGINT),
        _ => None,
    };
    let seconds = match (probe, signal) {
        ("deadline", _) => 1,
        (_, Some(_)) => 600,
        _ => 10,
    };
    let mut runner =
        Runner::new(&env, &interrupt, &mut stdout).with_bounds(seconds, Duration::from_secs(1));
    let run_case: &mut RunCase<'_> = &mut |loaded, case, source, output, quint, workers| {
        runner.run_case(loaded, case, source, output, quint, workers)
    };
    let log = directory.join("quint.log");
    let (end, signaled) = signaled_at_marker(&log, &interrupt, signal, || {
        run_case(
            loaded,
            &case,
            &source,
            &output,
            binary.as_os_str(),
            &2u64.into(),
        )
    });
    if let Err(reason) = signaled {
        panic!("{}: {reason}", text(row.get("label").unwrap()));
    }
    let mask = |content: &str| mask(content, &root.0, top);
    let made = directory.exists();
    let mut files = if made {
        observed_files(&directory, &mask)
    } else {
        Object::new()
    };
    if let Some(Value::String(log)) = files.get("quint.log") {
        let log = log.to_str().unwrap();
        if log.contains("exec={scratch}/tools/cargo\n") {
            let start = "exec={scratch}/tools/cargo\narg=test\narg=--locked\n";
            assert_eq!(log.matches("arg=--locked\n").count(), 1);
            assert!(log.contains(start));
            files.insert(
                "quint.log",
                Value::String(
                    log.replacen(start, "exec={scratch}/tools/cargo\narg=test\n", 1)
                        .into(),
                ),
            );
        }
    }
    let end = match end {
        End::Failed(reason) => End::Failed(mask(&reason)),
        End::Incomplete(reason) => End::Incomplete(mask(&reason)),
        End::Passed(result) => {
            End::Passed(json::parse_unique(&mask(&json::dump(&result))).unwrap())
        }
        end => end,
    };
    (
        end,
        Evidence {
            status: recorded_status(runner.child_status()),
            stdout: mask(std::str::from_utf8(&stdout).unwrap()),
            stderr: String::new(),
            made,
            files,
        },
    )
}

pub(super) fn compare(row: &Object, end: &End, status: &Value) -> Result<(), String> {
    let label = text(row.get("label").unwrap());
    let expected_native = match label {
        "occupied" => "{scratch}/out/typecheck: File exists (os error 17)",
        "missing-quint" => {
            "typecheck: the case command cannot start: No such file or directory (os error 2)"
        }
        "unreadable-log" => {
            "{scratch}/out/typecheck/quint.log: invalid utf-8 sequence of 1 bytes from index "
        }
        "missing-input" => {
            "{scratch}/out/typecheck/session.qnt: No such file or directory (os error 2)"
        }
        "unreadable-trace" => {
            "create_then_replay: fixture is malformed: invalid utf-8 sequence of 1 bytes from index 0"
        }
        "malformed-trace" => {
            "create_then_replay: fixture is malformed: the trace holds no #meta object"
        }
        "lasso-missing-state" => "the trace holds no state 2",
        _ => return compare_end(row, end.clone(), status),
    };
    let End::Failed(observed) = end else {
        return Err("expected a failed end".into());
    };
    let matches = if label == "unreadable-log" {
        observed
            .strip_prefix(expected_native)
            .is_some_and(|offset| offset.parse::<usize>().is_ok())
    } else {
        observed == expected_native
    };
    if !matches {
        return Err(format!("expected native failure {expected_native:?}"));
    }
    compare_end(row, End::Failed(refusal(row).1.into()), status)
}

#[test]
fn live_case_replay() {
    let top = top().canonicalize().unwrap();
    check_provenance(DOCUMENT, &top).unwrap();
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let loaded = DISPATCH.load_cases(&top.join("quint")).unwrap();
    let mut rejected = Vec::new();
    let mut count = 0;
    for row in &read_rows(DOCUMENT).unwrap() {
        let row = object(row);
        let (end, evidence) = actual(row, object(&parsed), &top, &loaded);
        let end_result = compare(row, &end, &evidence.status);
        let files_result = compare_evidence(row, evidence);
        if end_result.is_err() || files_result.is_err() {
            let label = text(row.get("label").unwrap());
            eprintln!(
                "{label}: {end_result:?}; {files_result:?}{}",
                match &end {
                    End::Failed(reason) => format!("; {reason}"),
                    _ => String::new(),
                }
            );
            rejected.push(label.to_owned());
        }
        count += 1;
    }
    assert_eq!(count, ROWS);
    assert!(rejected.is_empty(), "{} rows differ", rejected.len());
    eprintln!("verified {count} of {ROWS} native RunCase ends and their evidence");
}

#[test]
fn live_case_replay_rejects_a_changed_child_status() {
    let top = top().canonicalize().unwrap();
    check_provenance(DOCUMENT, &top).unwrap();
    let loaded = DISPATCH.load_cases(&top.join("quint")).unwrap();
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let mut row = object(&read_rows(DOCUMENT).unwrap()[0]).clone();
    assert_eq!(row.get("label").map(text), Some("typecheck"));
    let (end, actual) = actual(&row, object(&parsed), &top, &loaded);
    compare(&row, &end, &actual.status).unwrap();
    row.insert("status", Value::Integer(1u64.into()));
    assert_eq!(
        compare(&row, &end, &actual.status),
        Err("child status differs: recorded 1, observed 0".into())
    );
    row.insert("status", Value::Integer(0u64.into()));
    let mut result = object(row.get("result").unwrap()).clone();
    result.insert("returncode", Value::Integer(1u64.into()));
    row.insert("result", Value::Object(result));
    assert_eq!(
        compare(&row, &end, &actual.status),
        Err("result differs".into())
    );
    compare_evidence(&row, actual).unwrap();
}

#[test]
fn a_signal_is_recorded_at_the_ready_line_and_none_once_the_run_has_ended() {
    let scratch = Scratch::new("quint-run-live-marker");
    let log = scratch.0.join("quint.log");
    let ended = || {
        let (running, run) = mpsc::channel::<()>();
        drop(running);
        run
    };
    let quiet = Interrupt::new();
    let waited = |run: &mpsc::Receiver<()>| signal_at_marker(&log, &quiet, libc::SIGTERM, run);
    let absent = Err("the run ended with no ready line in its log".to_owned());
    assert_eq!(waited(&ended()), absent, "no log stands");
    fs::write(&log, "probe=signal-ready\nsignal-ready and more\n").unwrap();
    assert_eq!(waited(&ended()), absent, "no line equals the marker");
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    let unread = waited(&ended()).expect_err("a directory is no marker");
    assert!(
        unread.starts_with("the log is no readable marker: "),
        "{unread}"
    );
    assert_eq!(quiet.recorded(), None);
    fs::remove_dir(&log).unwrap();
    let interrupt = Interrupt::new();
    let (running, run) = mpsc::channel::<()>();
    let signaled = std::thread::scope(|scope| {
        let (log, interrupt) = (&log, &interrupt);
        let waiter = scope.spawn(move || signal_at_marker(log, interrupt, libc::SIGINT, &run));
        fs::write(log, "arg=session.qnt\nsignal-ready\n").unwrap();
        waiter.join().unwrap()
    });
    assert_eq!(signaled, Ok(()), "the wait lasts while its run is running");
    assert_eq!(interrupt.recorded(), Some(libc::SIGINT));
    drop(running);
}
