//! Replay compares each case directory with the recorded file inventory.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::super::super::run::Runner;
use super::*;
use crate::environ::{self, Environ};
use crate::fixtures::tests::script;
use crate::process::Interrupt;

#[path = "run_dispatch_fixture.rs"]
pub(super) mod dispatch_fixture;

struct Progress<'a> {
    lines: &'a mut Vec<u8>,
    shim: std::path::PathBuf,
    installed: Option<u64>,
}

impl std::io::Write for Progress<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.lines.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.installed.is_none()
            && let Ok(text) = fs::read(&self.shim)
        {
            let mode = fs::metadata(&self.shim)?.permissions().mode() & 0o7777;
            crate::stand_in::install(&self.shim, &text, mode, |_| {})?;
            self.installed = Some(fs::metadata(&self.shim)?.ino());
        }
        Ok(())
    }
}

pub(super) fn stub(document: &Object) -> String {
    const RECORDED: &str = "exec sleep 5 ;;";
    let recorded = text(document.get("quint").unwrap());
    assert_eq!(
        recorded.matches(RECORDED).count(),
        2,
        "the recorded stub sleeps in its deadline arm and in its signal arm"
    );
    recorded.replace(RECORDED, "exec sleep 3600 ;;")
}

fn fixture(row: &Object, document: &Object, root: &Path) -> Environ {
    let fault = text(row.get("fault").unwrap());
    let bin = root.join("tools");
    fs::create_dir(&bin).unwrap();
    script(&bin.join("cargo"), text(document.get("cargo").unwrap()));
    if fault != "missing-quint" {
        script(&root.join("quint 'stub"), &stub(document));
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

const ABSENT: &str = "the run ended with no ready line in its log";
const LATE: &str = "the run ended ahead of the waiter's reading of its ready line";

fn signal_at_marker(
    mut read: impl FnMut() -> std::io::Result<Vec<u8>>,
    interrupt: &Interrupt,
    signal: i32,
    run: &mpsc::Receiver<()>,
) -> Result<(), String> {
    let ready = |held: Vec<u8>| {
        held.split_inclusive(|&byte| byte == b'\n')
            .any(|line| line == b"signal-ready\n")
    };
    loop {
        let ended = run.try_recv() != Err(mpsc::TryRecvError::Empty);
        let held = match read().map(ready) {
            Ok(held) => held,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("the log is no readable marker: {error}")),
        };
        match (held, ended) {
            (true, false) => {
                interrupt.record(signal);
                return Ok(());
            }
            (true, true) => return Err(LATE.into()),
            (false, true) => return Err(ABSENT.into()),
            (false, false) => {
                let _ = run.recv_timeout(Duration::from_millis(2));
            }
        }
    }
}

pub(super) fn signal_of(probe: &str) -> Option<i32> {
    match probe {
        "signal-TERM" => Some(libc::SIGTERM),
        "signal-INT" => Some(libc::SIGINT),
        _ => None,
    }
}

const WAITER: Duration = Duration::from_secs(30);

/// For a `deadline` row with a nonempty recorded `quint.log`, the start hook `wait` waits up
/// to `LONG` for the stub's log to reach the recorded line count.
pub(super) struct Logged {
    lines: usize,
    read: std::cell::Cell<Option<std::io::Result<bool>>>,
}

impl Logged {
    pub(super) fn of(row: &Object) -> Self {
        let lines = match (text(row.get("probe").unwrap()), row.get("files")) {
            ("deadline", Some(Value::Object(files))) => match files.get("quint.log") {
                Some(Value::String(log)) => log.to_str().unwrap().lines().count(),
                _ => 0,
            },
            _ => 0,
        };
        Self {
            lines,
            read: std::cell::Cell::new(None),
        }
    }

    pub(super) fn wait(&self, directory: &Path) {
        use crate::quint_check::run::tests::{LONG, lines_within};
        if self.lines > 0 {
            let log = directory.join("quint.log");
            self.read.set(Some(lines_within(&log, self.lines, LONG)));
        }
    }

    pub(super) fn checked(self, label: &str) {
        let read = self.read.take();
        assert!(
            self.lines == 0 || matches!(read, Some(Ok(true))),
            "{label}: the stub writes its {} lines ahead of the cutoff: {read:?}",
            self.lines
        );
    }
}

pub(super) fn signaled_at_marker<T>(
    log: &Path,
    interrupt: &Arc<Interrupt>,
    signal: Option<i32>,
    call: impl FnOnce() -> T,
) -> (T, Result<(), String>) {
    let (running, run) = mpsc::channel::<()>();
    let waiter = signal.map(|signal| {
        let (gives, given) = mpsc::channel();
        let (log, interrupt) = (log.to_owned(), Arc::clone(interrupt));
        std::thread::spawn(move || {
            let read = || crate::process_support::marker(&log);
            gives.send(signal_at_marker(read, &interrupt, signal, &run))
        });
        given
    });
    let returned = call();
    drop(running);
    let signaled = waiter.map_or(Ok(()), |given| match given.recv_timeout(WAITER) {
        Ok(signaled) => signaled,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "the waiter did not end {} s behind its run's end",
            WAITER.as_secs()
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("the waiter ended with no answer".into()),
    });
    (returned, signaled)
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
    let interrupt = Arc::new(Interrupt::new());
    let mut stdout = Vec::new();
    let probe = text(row.get("probe").unwrap());
    let source = top.join("quint");
    let substitute = dispatch_fixture::dispatch_for(&case, loaded.dispatch())
        .map(|dispatch| dispatch.load_cases(&source).unwrap());
    let loaded = substitute.as_ref().unwrap_or(loaded);
    let fault = text(row.get("fault").unwrap());
    let source = dispatch_fixture::fault_source(&case, fault, top, &root.0).unwrap_or(source);
    let signal = signal_of(probe);
    let seconds = if signal.is_some() { 600 } else { 10 };
    let shim = directory.join("bin/quint");
    let mut progress = Progress {
        lines: &mut stdout,
        shim: shim.clone(),
        installed: None,
    };
    let logged = Logged::of(row);
    let hook = |directory: &Path| logged.wait(directory);
    let mut runner = Runner::new(&env, &interrupt, &mut progress)
        .with_bounds(seconds, Duration::from_secs(1))
        .with_start_hook(&hook);
    let log = directory.join("quint.log");
    let (end, signaled) = signaled_at_marker(&log, &interrupt, signal, || {
        runner.run_case(
            loaded,
            &case,
            &source,
            &output,
            binary.as_os_str(),
            &2u64.into(),
        )
    });
    if let Err(reason) = signaled {
        panic!("{}: {reason}: {end:?}", text(row.get("label").unwrap()));
    }
    let status = runner.child_status();
    logged.checked(text(row.get("label").unwrap()));
    if status.is_some() {
        let standing = fs::metadata(&shim).ok().map(|shim| shim.ino());
        assert_eq!(
            progress.installed,
            standing,
            "{}: the shim a child met is the one the stand-in writer installed",
            text(row.get("label").unwrap())
        );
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
            status: recorded_status(status),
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
    use crate::gameday::test_support::within_deadline;

    let scratch = Scratch::new("quint-run-live-marker");
    let log = scratch.0.join("quint.log");
    let ended = || {
        let (running, run) = mpsc::channel::<()>();
        drop(running);
        run
    };
    let quiet = Interrupt::new();
    let waited = |run: &mpsc::Receiver<()>| {
        let reads = std::cell::Cell::new(0_u32);
        let read = || {
            let read = reads.replace(reads.get() + 1);
            assert_eq!(read, 0, "an ended run gets one reading of its log");
            crate::process_support::marker(&log)
        };
        signal_at_marker(read, &quiet, libc::SIGTERM, run)
    };
    let absent = Err(ABSENT.to_owned());
    assert_eq!(waited(&ended()), absent, "no log stands");
    fs::write(&log, "probe=signal-ready\nsignal-ready and more\n").unwrap();
    assert_eq!(waited(&ended()), absent, "no line equals the marker");
    fs::write(&log, "arg=session.qnt\nsignal-ready").unwrap();
    assert_eq!(
        waited(&ended()),
        absent,
        "an unterminated marker is no line"
    );
    fs::write(&log, "arg=session.qnt\nsignal-ready\n").unwrap();
    let late = Err(LATE.to_owned());
    assert_eq!(waited(&ended()), late, "a line read behind the run's end");
    let ending = || {
        let (running, run) = mpsc::channel::<()>();
        let mut running = Some(running);
        let mut reads = ["arg=session.qnt\n", "arg=session.qnt\nsignal-ready\n"].into_iter();
        let read = || {
            running.take();
            Ok(reads.next().expect("two readings").as_bytes().to_vec())
        };
        let unheard = Interrupt::new();
        let missed = signal_at_marker(read, &unheard, libc::SIGTERM, &run);
        (missed, unheard.recorded())
    };
    let missed = within_deadline("the waiter's readings of a run that ends at a miss", ending);
    assert_eq!(
        missed,
        (late, None),
        "a run that ends at a miss, with the line behind it"
    );
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    let unread = waited(&ended()).expect_err("a directory is no marker");
    assert!(
        unread.starts_with("the log is no readable marker: "),
        "{unread}"
    );
    assert_eq!(quiet.recorded(), None);
    let (running, run) = mpsc::channel::<()>();
    let readings = move || {
        let mut reads = [
            Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            Ok(b"arg=session.qnt\n".to_vec()),
            Ok(b"arg=session.qnt\nsignal-ready".to_vec()),
            Ok(b"arg=session.qnt\nsignal-ready\n".to_vec()),
        ]
        .into_iter();
        let read = || {
            reads
                .next()
                .expect("the waiter reads no log behind the line")
        };
        let heard = Interrupt::new();
        let signaled = signal_at_marker(read, &heard, libc::SIGINT, &run);
        (signaled, reads.len(), heard.recorded())
    };
    let (signaled, unread, recorded) =
        within_deadline("the waiter's readings of a run that is running", readings);
    assert_eq!(signaled, Ok(()), "the wait lasts while its run is running");
    assert_eq!(unread, 0, "each reading ahead of the line is a miss");
    assert_eq!(recorded, Some(libc::SIGINT));
    drop(running);
}

#[test]
fn a_row_s_wait_records_a_line_written_in_its_run_and_ends_at_the_run_s_end() {
    use crate::gameday::test_support::within_deadline;

    let scratch = Scratch::new("quint-run-live-wait");
    let log = scratch.0.join("quint.log");
    let written = log.clone();
    let (signaled, recorded) = within_deadline("a run that writes its ready line", move || {
        let interrupt = Arc::new(Interrupt::new());
        let ((), signaled) = signaled_at_marker(&written, &interrupt, Some(libc::SIGINT), || {
            fs::write(&written, "arg=session.qnt\nsignal-ready\n").unwrap();
            let bound = std::time::Instant::now() + Duration::from_secs(20);
            while interrupt.recorded().is_none() && std::time::Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        (signaled, interrupt.recorded())
    });
    assert_eq!(signaled, Ok(()), "a line written in the run is read");
    assert_eq!(recorded, Some(libc::SIGINT));
    fs::remove_file(&log).unwrap();
    let (ended, plain, recorded) = within_deadline("a run with no ready line", move || {
        let interrupt = Arc::new(Interrupt::new());
        let ended = signaled_at_marker(&log, &interrupt, Some(libc::SIGTERM), || 7);
        let plain = signaled_at_marker(&log, &interrupt, None, || 8);
        (ended, plain, interrupt.recorded())
    });
    assert_eq!(ended, (7, Err(ABSENT.to_owned())));
    assert_eq!(plain, (8, Ok(())));
    assert_eq!(recorded, None);
}
