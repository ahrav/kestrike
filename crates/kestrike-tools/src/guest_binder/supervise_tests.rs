//! Each supervision runs in a process with its own signal state, child waits and stand-in environment.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, LazyLock, mpsc};
use std::time::{Duration, Instant};

use super::check_tests::{args_in, restarted};
use super::supervise::{Completion, NORMAL, Settings};
use super::{
    Args, Ended, Environment, Outcome, Record, Run, Stop, Supervision, TEST, guest_argv,
    namespace_ids,
};
use crate::gameday::test_support::field;
use crate::json::{self, Value};
use crate::measurement_frame::{numbers_support::word, test_support::items};
use crate::paths::tests::Scratch;
use crate::process::{self, GroupStop, GroupStopped, Interrupt};
use crate::restart::started_again;
use crate::sizing_worksheet::evaluate_support::index_of;

pub(super) const ROLE: &str = "GUEST_SUPERVISION_STARTED";
const CHILD_CASE: &str = "supervision_row";
const LINGER: &str =
    "a_qemu_that_outlives_the_grace_period_is_stopped_and_ends_the_run_at_the_deadline";
const REFUSED: &str = "a_console_reader_the_host_refuses_stops_the_guest_and_rejects_the_run";
const FLOOD: &str =
    "an_overlong_console_line_is_cut_at_the_log_bound_and_the_run_is_judged_from_the_log";
const LATE: &str = "a_console_cut_at_the_log_bound_after_a_passing_transcript_is_a_failed_case";
const INTERRUPTED: &str =
    "an_interruption_during_the_grace_wait_after_the_console_closes_is_honored";
const KEPT: &str = "a_backing_the_host_keeps_rejects_the_run";

static ROWS: LazyLock<Value> =
    LazyLock::new(|| json::parse_unique(include_str!("supervise_recorded.json")).unwrap());

fn launch(case: &str, mode: &str) {
    let scratch = Scratch::new("guest-supervision");
    restarted(
        module_path!(),
        CHILD_CASE,
        ROLE,
        &[
            "--ignore-environment",
            "--default-signal=INT,TERM,HUP,CHLD",
            if case == "sigchld" {
                "--ignore-signal=CHLD"
            } else {
                "--ignore-signal=XFSZ"
            },
            "PATH=/usr/bin:/bin",
            &format!("TMPDIR={}", scratch.0.display()),
            &format!("FAKE_GUEST={mode}"),
            &format!("FAKE_STATE={}", scratch.0.display()),
            &format!("FAKE_TEST={TEST}"),
            "FAKE_FLOOD=200000",
            &format!("GUEST_SUPERVISION_ROW={case}"),
        ],
    );
}

#[test]
fn a_qemu_that_outlives_the_grace_period_is_stopped_and_ends_the_run_at_the_deadline() {
    launch(LINGER, "linger");
}
#[test]
fn a_console_reader_the_host_refuses_stops_the_guest_and_rejects_the_run() {
    launch(REFUSED, "stall");
}
#[test]
fn an_overlong_console_line_is_cut_at_the_log_bound_and_the_run_is_judged_from_the_log() {
    launch(FLOOD, "flood");
}
#[test]
fn a_console_cut_at_the_log_bound_after_a_passing_transcript_is_a_failed_case() {
    launch(LATE, "late-flood");
}
#[test]
fn an_interruption_during_the_grace_wait_after_the_console_closes_is_honored() {
    launch(INTERRUPTED, "pass");
    launch(INTERRUPTED, "linger");
}
#[test]
fn a_backing_the_host_keeps_rejects_the_run() {
    launch(KEPT, "pass");
}

#[test]
fn supervision_rows_name_the_current_binder_blob() {
    assert_eq!(word(field(&ROWS, "python")), "3.9.25");
    assert_eq!(
        word(field(&ROWS, "blob")),
        super::decoding_tests::BINDER_BLOB
    );
}

fn checked_stop(
    child: &mut Child,
    stop: &GroupStop<'_>,
    grace: Option<Instant>,
) -> io::Result<GroupStopped> {
    let grace = grace.map(|start| start.elapsed());
    let before = process::held(child.id());
    let result = process::stop_group(child, stop);
    assert!(matches!(
        before,
        Ok(process::Held::Running | process::Held::Ended(_))
    ));
    assert_eq!(process::held(child.id()).unwrap(), process::Held::Gone);
    if let Some(elapsed) = grace {
        assert!(
            (Duration::from_secs(1)..Duration::from_secs(8)).contains(&elapsed),
            "EOF grace: {elapsed:?}"
        );
    }
    result
}

fn check_row(row: &Value, record: &Record, dir: &Path, code: Outcome) {
    let value = record.value();
    let label = format!("{}/{}", word(field(row, "case")), word(field(row, "mode")));
    for key in ["ready", "summary", "reports", "guest_exit", "exit_reports"] {
        assert_eq!(field(&value, key), field(row, key), "{label}: {key}");
    }
    assert_eq!(
        field(&value, "reports_overflow"),
        field(row, "overflow"),
        "{label}: overflow"
    );
    assert_eq!(
        field(field(&value, "cleanup"), "qemu_reaped"),
        field(row, "reaped"),
        "{label}: reap"
    );
    assert_eq!(
        Value::Bool(record.console_truncated),
        *field(row, "cut"),
        "{label}: cut"
    );
    assert!(record.qemu_exit.is_some(), "{label}: missing exit");
    if word(field(row, "case")) != REFUSED {
        assert_eq!(
            field(&value, "qemu_exit"),
            field(row, "qemu_exit"),
            "{label}: exit"
        );
    }
    assert_eq!(
        usize::from(code.exit()),
        index_of(field(row, "code")),
        "{label}"
    );
    let log = fs::read(dir.join("console.log")).unwrap();
    assert_eq!(
        log.len(),
        index_of(field(row, "log_bytes")),
        "{label}: log length"
    );
    assert_eq!(
        crate::python::hexdigest(&log),
        word(field(row, "log_sha256")),
        "{label}: log digest"
    );
    assert!(
        record
            .seconds
            .is_some_and(|s| s >= 0.0 && format!("{s:.3}").parse::<f64>().unwrap() == s),
        "{label}: seconds"
    );
}

#[test]
fn supervision_row() {
    if started_again(ROLE).is_none() {
        return;
    }
    let dir = PathBuf::from(std::env::var_os("FAKE_STATE").unwrap());
    let case = std::env::var("GUEST_SUPERVISION_ROW").unwrap();
    let mode = std::env::var("FAKE_GUEST").unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let args = Args {
        qemu: root.join("tests/guest_binder/qemu"),
        handshake_seconds: 5u64.into(),
        deadline_seconds: 10u64.into(),
        ..args_in(&dir)
    };
    let inventory = json::parse(include_str!("../../../../scripts/test-inventory.json")).unwrap();
    let mut ids = namespace_ids(Some(field(&inventory, "qemu"))).unwrap();
    // The rows were recorded under an inventory of eight namespace cases, which the stand-in reports.
    let recorded = include_str!("supervise_recorded.json");
    ids.retain(|id| recorded.contains(id.to_str().unwrap()));
    assert_eq!(ids.len(), 8);
    let interrupt = Interrupt::new();
    let sup = Supervision {
        handshake: Duration::from_secs(5),
        deadline: Duration::from_secs(10),
        ids: &ids,
        interrupt: &interrupt,
    };
    let grace = Cell::new(None);
    let mark = |_: &Interrupt| grace.set(Some(Instant::now()));
    let mark_signal = |signal: &Interrupt| {
        mark(signal);
        signal.record(libc::SIGTERM);
    };
    let mut settings = Settings {
        stop: &|child, policy| checked_stop(child, policy, grace.take()),
        ..NORMAL
    };
    match case.as_str() {
        LINGER => {
            settings.grace = Duration::from_secs(1);
            settings.at_grace = &mark;
        }
        REFUSED => settings.reader = &|_, _, _| Err(io::Error::other("can't start new thread")),
        FLOOD => settings.limit = 1024,
        LATE => settings.limit = 1 << 14,
        INTERRUPTED => {
            settings.at_grace = &|signal| signal.record(libc::SIGTERM);
            if mode == "linger" {
                settings.grace = Duration::from_secs(1);
                settings.at_grace = &mark_signal;
            }
        }
        KEPT => (),
        _ => return other_row(&case, &dir, &args, sup),
    }
    let rows: Vec<_> = items(field(&ROWS, "rows"))
        .iter()
        .filter(|row| word(field(row, "case")) == case && word(field(row, "mode")) == mode)
        .collect();
    let [row] = rows[..] else {
        panic!("expected one {case}/{mode} row")
    };
    if case == KEPT {
        return kept_backing(dir, args, &sup, &settings, row);
    }
    let backing = dir.join("volume.raw");
    fs::write(&backing, b"").unwrap();
    let mut record = Record::new(&args);
    let result = sup.run(&guest_argv(&args, &backing), &dir, &mut record, &settings);
    let code = match (result, case.as_str(), mode.as_str()) {
        (Err(stop), REFUSED, _) => {
            assert_eq!(
                stop,
                Stop::rejected("the host refused the console reader: can't start new thread")
            );
            stop.outcome()
        }
        (Err(stop), LINGER | INTERRUPTED, "linger") => {
            assert_eq!(
                stop.reason().to_str(),
                Some("QEMU outlived the 1-second grace period after the console closed")
            );
            stop.outcome()
        }
        (Ok(code), FLOOD | LATE | INTERRUPTED, mode) if mode != "linger" => code,
        (other, case, mode) => {
            panic!("unexpected supervision result for {case}/{mode}: {other:?}")
        }
    };
    check_row(row, &record, &dir, code);
    if case == LATE {
        assert!(super::namespace_gaps(&record.reports, &ids).is_empty());
    }
}

fn kept_backing(dir: PathBuf, args: Args, sup: &Supervision<'_>, settings: &Settings, row: &Value) {
    fs::write(&args.kernel, b"kernel").unwrap();
    fs::write(&args.initrd, b"initrd").unwrap();
    let env = Environment {
        run_id: Some("supervised".into()),
        run_attempt: Some("1".into()),
        tmpdir: Some(dir.into_os_string()),
        ..Environment::of_process()
    };
    let mut run = Run::new(args);
    let mut kept = Vec::new();
    let result = run.guest(
        &env,
        |run, argv| {
            let dir = run.dir().unwrap().to_owned();
            let code = sup.run(argv, &dir, run.record_mut(), settings)?;
            check_row(row, run.record(), &dir, code);
            let close_error = || io::Error::from_raw_os_error(libc::EIO);
            assert_eq!(
                sup.finish(Err(close_error()), Ok(None), run.record()),
                Err(Stop::resource(&close_error()))
            );
            let mut faulty = run.record().clone();
            faulty.console_error = Some("reader error".into());
            for outcome in [
                Ok(None),
                Ok(Some(Outcome::Deadline)),
                Err(Stop::rejected("prior refusal")),
            ] {
                assert_eq!(
                    sup.finish(Err(close_error()), outcome, &faulty),
                    Err(Stop::resource(&close_error()))
                );
            }
            Ok(code)
        },
        |path| kept.push(path.to_owned()),
    );
    let Err(Ended::Stopped(stop)) = result else {
        panic!("{result:?}")
    };
    let backing = &run.record().backing.as_ref().unwrap().0;
    let private = Path::new(backing.to_str().unwrap()).parent().unwrap();
    assert_eq!(kept, [private]);
    assert_eq!(
        stop,
        Stop::rejected(format!(
            "the host kept the backing under {}",
            private.display()
        ))
    );
    assert_eq!(run.record().backing_removed, Some(false));
}

#[test]
fn start_failures_and_preexisting_interrupts_leave_the_record_unstarted() {
    launch("start", "pass");
}
#[test]
fn deadlines_apply_before_the_next_line_and_only_the_first_ready_opens_the_run() {
    launch("deadlines", "pass");
}
#[test]
fn a_write_error_refuses_a_closed_console_but_keeps_the_grace_refusal() {
    launch("write", "pass");
}
#[test]
fn a_failed_group_stop_settles_only_the_held_leader() {
    launch("member", "pass");
}
#[test]
fn merged_streams_preserve_report_order_and_caps() {
    launch("lines", "pass");
}

fn shell(body: &str) -> Vec<OsString> {
    ["/bin/bash", "-c", body].map(OsString::from).into()
}

fn other_row(case: &str, dir: &Path, args: &Args, sup: Supervision<'_>) {
    match case {
        "start" => unstarted(dir, args, &sup),
        "deadlines" => deadlines(dir, args, sup),
        "lines" => merged_lines(dir, args, &sup),
        "write" => write_error(dir, args, &sup),
        "member" => group_member(dir, args, &sup),
        "pending" | "pending-cut" => delayed_reader(dir, args, sup, case == "pending-cut"),
        "signals" | "sigchld" => signal_row(dir, args, &sup, case),
        "terminal" => terminal_rows(dir, args, &sup),
        "statuses" => missing_status(dir, args, &sup),
        "foreign" => foreign_group(dir, args, &sup),
        _ => panic!("unknown row {case}"),
    }
}

fn unstarted(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    let mut record = Record::new(args);
    let before = record.clone();
    let missing = [dir.join("absent").into_os_string()];
    let ready = shell("printf 'guest-binder: ready ok\\n'");
    let err = sup.supervise(&missing, dir, &mut record).unwrap_err();
    assert_eq!(
        err,
        Stop::rejected(format!(
            "the host refused a harness resource: {}",
            io::Error::from_raw_os_error(libc::ENOENT)
        ))
    );
    assert_eq!(record, before);
    let log = dir.join("console.log");
    assert_eq!(fs::read(&log).unwrap(), b"");
    fs::write(&log, [b'x'; 80]).unwrap();
    let alias = dir.join("alias");
    fs::hard_link(&log, &alias).unwrap();
    assert_eq!(
        sup.supervise(&ready, dir, &mut record),
        Ok(Outcome::Crashed)
    );
    assert_eq!(fs::read(&log).unwrap(), b"guest-binder: ready ok\n");
    assert_eq!(fs::read(alias).unwrap(), b"guest-binder: ready ok\n");
    fs::remove_file(&log).unwrap();
    record = before.clone();
    log_refusals(dir, args, sup);
    sup.interrupt.record(libc::SIGINT);
    assert_eq!(
        sup.supervise(&ready, dir, &mut record),
        Ok(Outcome::Interrupted)
    );
    assert_eq!(record, before);
    assert_eq!(
        fs::metadata(log).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

fn with_bounds(args: &Args, sup: &Supervision<'_>) -> Record {
    Record::new(&Args {
        handshake_seconds: sup.handshake.as_secs().into(),
        deadline_seconds: sup.deadline.as_secs().into(),
        ..args.clone()
    })
}

fn deadlines(dir: &Path, args: &Args, mut sup: Supervision<'_>) {
    let interrupt = sup.interrupt;
    let settings = Settings {
        grace: Duration::from_millis(50),
        ..NORMAL
    };
    let body = "exec /usr/bin/sleep 30";
    sup.handshake = Duration::ZERO;
    sup.deadline = Duration::ZERO;
    let mut record = with_bounds(args, &sup);
    assert_eq!(
        sup.run(&shell(body), dir, &mut record, &settings),
        Ok(Outcome::Handshake)
    );
    assert!(matches!(record.qemu_exit, Some(s) if s == -libc::SIGTERM || s == -libc::SIGKILL));
    sup.handshake = Duration::from_secs(2);
    sup.deadline = Duration::from_secs(2);
    record = with_bounds(args, &sup);
    let ready = shell("printf 'guest-binder: ready seen\\n'; exec /usr/bin/sleep 30");
    let began = Instant::now();
    assert_eq!(
        sup.run(&ready, dir, &mut record, &settings),
        Ok(Outcome::Deadline)
    );
    assert_eq!(record.ready.as_deref(), Some("seen"));
    assert!((2.0..=began.elapsed().as_secs_f64() + 0.001).contains(&record.seconds.unwrap()));
    sup.handshake = Duration::from_secs(30);
    sup.deadline = Duration::from_secs(30);
    record = with_bounds(args, &sup);
    std::thread::scope(|scope| {
        let named = dir.join("started");
        scope.spawn(move || {
            let until = Instant::now() + Duration::from_secs(10);
            while !named.exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(named.exists());
            interrupt.record(libc::SIGTERM);
        });
        let cmd = shell(": > \"$FAKE_STATE/started\"; exec /usr/bin/sleep 30");
        assert_eq!(
            sup.run(&cmd, dir, &mut record, &settings),
            Ok(Outcome::Interrupted)
        );
    });
    assert_eq!(record.qemu_reaped, Some(true));
}

fn merged_lines(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    use std::os::fd::AsRawFd;
    let (input, _writer) = io::pipe().unwrap();
    // SAFETY: `input` owns the source descriptor; this isolated role reserves descriptor zero.
    assert_eq!(unsafe { libc::dup2(input.as_raw_fd(), 0) }, 0);
    let body = "read -r pid comm state ppid group sid rest </proc/self/stat; [[ $pid == $$ && $group == $$ && $sid == $$ ]] || exit 98; [[ $(/usr/bin/readlink /proc/self/fd/0) == /dev/null ]] || exit 99; printf 'running 1 test\\nguest-binder: ready first\\n'; printf 'guest-binder: ready second\\n' >&2; printf 'guest-binder: exit -7\\n'; for i in {1..5}; do printf 'test result: %d\\n' \"$i\"; done; for ((i=1;i<=$1;i++)); do printf 'guest-binder: %d\\n' \"$i\"; done";
    for (extra, exit, count) in [
        ("", Some(-7), 1),
        ("; echo 'guest-binder: exit 0'", None, 2),
    ] {
        let mut record = Record::new(args);
        let n = if count == 1 { 255 } else { 256 };
        let mut cmd = shell(&format!("{body}{extra}"));
        cmd.extend([OsString::from("guest"), n.to_string().into()]);
        assert_eq!(
            sup.supervise(&cmd, dir, &mut record),
            Ok(if count == 1 {
                Outcome::Failed
            } else {
                Outcome::Crashed
            })
        );
        assert_eq!(record.qemu_exit, Some(0));
        assert_eq!(record.ready.as_deref(), Some("first"));
        assert_eq!(
            record.summary,
            [
                "running 1 test",
                "test result: 1",
                "test result: 2",
                "test result: 3"
            ]
        );
        assert_eq!((record.exit_reports, record.guest_exit), (count, exit));
        assert_eq!(record.reports.len(), super::REPORT_BOUND);
        let expected: Vec<_> = std::iter::once("ready second".to_owned())
            .chain((1..=255).map(|i| i.to_string()))
            .collect();
        assert_eq!(record.reports, expected);
        assert_eq!(record.reports_overflow, n == 256);
    }
    let mut malformed = Record::new(args);
    let cmd = shell("printf 'guest-binder: ready first\\nguest-binder: exit +0\\n'");
    assert_eq!(
        sup.supervise(&cmd, dir, &mut malformed),
        Ok(Outcome::Crashed)
    );
    assert_eq!((malformed.exit_reports, malformed.guest_exit), (1, None));
}

fn log_refusals(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    use std::os::unix::fs::{OpenOptionsExt, symlink};
    let log = dir.join("console.log");
    let target = dir.join("target");
    let cmd = shell("echo changed");
    fs::write(&target, b"retained").unwrap();
    symlink(&target, &log).unwrap();
    let before = Record::new(args);
    let mut record = before.clone();
    assert_eq!(
        sup.supervise(&cmd, dir, &mut record),
        Err(Stop::resource(&io::Error::from_raw_os_error(libc::ELOOP)))
    );
    assert_eq!(fs::read(&target).unwrap(), b"retained");
    assert_eq!(record, before);
    fs::remove_file(&log).unwrap();
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(&log)
        .output()
        .unwrap();
    assert!(made.status.success());
    let _read = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&log)
        .unwrap();
    assert_eq!(
        sup.supervise(&cmd, dir, &mut record),
        Err(Stop::resource(&"console.log is not a regular file"))
    );
    assert_eq!(record, before);
    fs::remove_file(log).unwrap();
}

#[test]
fn child_mask_and_dispositions_control_the_guest_start() {
    launch("signals", "pass");
    launch("sigchld", "pass");
}

fn signal_row(dir: &Path, args: &Args, sup: &Supervision<'_>, case: &str) {
    let mut record = Record::new(args);
    let cmd = ["/usr/bin/cat".into(), "/proc/self/status".into()];
    let result = process::blocked(|| sup.supervise(&cmd, dir, &mut record)).unwrap();
    let log = fs::read_to_string(dir.join("console.log")).unwrap();
    if case == "sigchld" {
        assert_eq!(result, Err(Stop::rejected(process::SIGCHLD_IGNORED)));
        assert_eq!(record, Record::new(args));
        assert_eq!(log, "");
    } else {
        assert_eq!(result, Ok(Outcome::Handshake));
        assert_eq!(record.qemu_exit, Some(0));
        let mask = |field: &str| {
            u64::from_str_radix(
                log.lines()
                    .find_map(|s| s.strip_prefix(field))
                    .unwrap()
                    .trim(),
                16,
            )
            .unwrap()
        };
        for signal in process::SIGNALS {
            assert_eq!(mask("SigBlk:") & (1 << (signal - 1)), 0);
        }
        assert_eq!(mask("SigIgn:") & (1 << (libc::SIGXFSZ - 1)), 0);
    }
}

#[test]
fn interruption_and_expired_bounds_win_over_already_queued_lines() {
    let scratch = Scratch::new("guest-turn");
    let args = args_in(&scratch.0);
    let bound = Duration::from_secs(1);
    for ready in [false, true] {
        for signalled in [false, true] {
            let interrupt = Interrupt::new();
            if signalled {
                interrupt.record(libc::SIGTERM);
            }
            let sup = Supervision {
                handshake: bound,
                deadline: bound,
                ids: &[],
                interrupt: &interrupt,
            };
            let mut record = with_bounds(&args, &sup);
            record.ready = ready.then(|| "first".into());
            let (tx, lines) = mpsc::channel();
            let line = if ready {
                "guest-binder: exit 0"
            } else {
                "guest-binder: ready first"
            };
            tx.send(line.to_owned()).unwrap();
            drop(tx);
            let before = record.clone();
            let expected = if signalled {
                Outcome::Interrupted
            } else if ready {
                Outcome::Deadline
            } else {
                Outcome::Handshake
            };
            assert_eq!(
                sup.follow(
                    &lines,
                    Instant::now() - bound - Duration::from_secs(1),
                    &mut record
                ),
                Some(expected)
            );
            assert_eq!(lines.try_recv().unwrap(), line);
            assert_eq!(record, before);
            assert_eq!(sup.expiry(bound, ready), None);
            assert_eq!(
                sup.expiry(bound + Duration::from_nanos(1), ready),
                Some(if ready {
                    Outcome::Deadline
                } else {
                    Outcome::Handshake
                })
            );
        }
    }
    assert_eq!(
        super::supervise::seconds(Duration::from_micros(1_234_678)),
        1.235
    );
    assert_eq!(super::supervise::LINE_WAIT, Duration::from_millis(100));
    assert_eq!(super::supervise::READER_WAIT, Duration::from_secs(10));
    assert_eq!(NORMAL.grace, Duration::from_secs(10));
}

fn write_error(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    let mut settings = NORMAL;
    settings.reader = &|pipe, _, limit| {
        (NORMAL.reader)(
            pipe,
            fs::OpenOptions::new().write(true).open("/dev/full")?.into(),
            limit,
        )
    };
    let refused = Settings {
        reader: &|_, _, _| Err(io::Error::other("reader unavailable")),
        stop: &|child, policy| {
            let sent = fs::write(dir.join("during-stop"), b"");
            let until = Instant::now() + Duration::from_secs(5);
            while sent.is_ok() && !dir.join("pipe-wrote").exists() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(2));
            }
            process::stop_group(child, policy)
        },
        ..NORMAL
    };
    let guest = shell(
        "while [[ ! -f $FAKE_STATE/during-stop && $SECONDS -lt 6 ]]; do /usr/bin/sleep 0.01; done; echo data && : > \"$FAKE_STATE/pipe-wrote\"",
    );
    let mut record = Record::new(args);
    assert_eq!(
        sup.run(&guest, dir, &mut record, &refused),
        Err(Stop::rejected(
            "the host refused the console reader: reader unavailable"
        ))
    );
    assert!(dir.join("pipe-wrote").is_file());
    let resume = |_: &Interrupt| {
        if fs::write(dir.join("resume"), b"").is_err() {
            return;
        }
        let until = Instant::now() + Duration::from_secs(5);
        while !dir.join("wrote").exists() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    for linger in [false, true] {
        let mut record = Record::new(args);
        settings.grace = if linger {
            Duration::from_millis(50)
        } else {
            NORMAL.grace
        };
        let body = if linger {
            settings.at_grace = &resume;
            "echo text; for ((n=0;n<500 && SECONDS<7;n++)); do [[ -f $FAKE_STATE/resume ]] && break; /usr/bin/sleep 0.01; done; [[ -f $FAKE_STATE/resume ]] || exit 92; echo more || exit 91; : > \"$FAKE_STATE/wrote\"; exec /usr/bin/sleep 30"
        } else {
            "echo text"
        };
        let stop = sup
            .run(&shell(body), dir, &mut record, &settings)
            .unwrap_err();
        let error = record.console_error.as_deref().unwrap();
        assert_eq!(
            error,
            io::Error::from_raw_os_error(libc::ENOSPC).to_string()
        );
        if linger {
            assert!(dir.join("wrote").is_file());
            assert!(
                matches!(record.qemu_exit, Some(s) if s == -libc::SIGTERM || s == -libc::SIGKILL)
            );
            assert_eq!(
                stop,
                Stop::new(
                    Outcome::Deadline,
                    "QEMU outlived the 0.05-second grace period after the console closed"
                )
            );
        } else {
            assert_eq!(
                stop,
                Stop::rejected(format!("the console log refused a write: {error}"))
            );
        }
        assert_eq!(record.qemu_reaped, Some(true));
    }
}

#[test]
fn the_drain_result_is_available_as_soon_as_the_line_channel_closes() {
    use std::io::Write;
    let (input, mut output) = io::pipe().unwrap();
    output.write_all(b"error\n").unwrap();
    drop(output);
    let file = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let reader = (NORMAL.reader)(input.into(), file.into(), 200).unwrap();
    assert_eq!(
        reader.lines.recv_timeout(Duration::from_secs(5)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    let (cut, result, log) = reader
        .end
        .wait(Duration::ZERO)
        .expect("drain result available at observed EOF");
    assert!(!cut);
    assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ENOSPC));
    for early in [false, true] {
        let (publish, end) = Completion::pair();
        let result = (
            true,
            Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            log.clone(),
        );
        let delivered = if early {
            publish(result).unwrap();
            end.wait(Duration::ZERO).unwrap()
        } else {
            assert_eq!(
                end.wait(Duration::ZERO).unwrap_err(),
                mpsc::RecvTimeoutError::Timeout
            );
            let returned = publish(result).expect_err("the live receiver cancelled delivery");
            drop(end);
            returned
        };
        assert!(delivered.0);
        assert_eq!(delivered.1.unwrap_err().raw_os_error(), Some(libc::ENOSPC));
        assert!(Arc::ptr_eq(&delivered.2, &log));
    }
    crate::fixtures::close(Arc::into_inner(log).unwrap()).unwrap();
}

#[test]
fn terminal_reader_results_take_precedence_only_over_normal_loop_outcomes() {
    for mode in ["pass", "full", "lost", "shared", "both"] {
        launch("terminal", mode);
    }
}

fn terminal_rows(dir: &Path, args: &Args, normal: &Supervision<'_>) {
    use std::io::Write;
    let signal = Interrupt::new();
    let pending = Cell::new(None);
    let mode = std::env::var("FAKE_GUEST").unwrap();
    if matches!(mode.as_str(), "lost" | "shared" | "both") {
        let extra = Cell::new(None);
        let mut settings = Settings {
            reader: &|pipe, log, limit| {
                if mode != "lost" {
                    extra.set(Some(log.clone()));
                    return (NORMAL.reader)(pipe, log, limit);
                }
                let mut reader = (NORMAL.reader)(pipe, log, limit)?;
                reader.end = Completion::pair().1;
                Ok(reader)
            },
            ..NORMAL
        };
        if mode == "both" {
            settings.stop = &|child, policy| {
                process::stop_group(child, policy)?;
                Err(io::Error::other("stop failed"))
            };
        }
        let backing = dir.join("volume.raw");
        fs::write(&backing, b"").unwrap();
        let mut record = Record::new(args);
        let code = normal.run(&guest_argv(args, &backing), dir, &mut record, &settings);
        assert_eq!(record.judge(normal.ids), Outcome::Passed);
        assert_eq!(record.qemu_reaped, Some(true));
        assert_eq!(record.console_error, None);
        let reason = if mode == "lost" {
            Stop::rejected("the console reader ended without a result")
        } else {
            assert!(extra.take().is_some());
            Stop::resource(&if mode == "both" {
                "stop failed"
            } else {
                "completed console log is still shared"
            })
        };
        assert_eq!(code, Err(reason), "{mode}");
        return;
    }
    let settings = Settings {
        reader: &|_, log, limit| {
            let (input, output) = io::pipe()?;
            let full = mode == "full";
            let writer = if full {
                fs::OpenOptions::new().write(true).open("/dev/full")?.into()
            } else {
                log
            };
            let mut reader = (NORMAL.reader)(Arc::new(input), writer, limit)?;
            let (tx, rx) = mpsc::channel();
            reader.lines = rx;
            pending.set(Some((tx, output)));
            Ok(reader)
        },
        stop: &|child, policy| {
            let (tx, mut output) = pending.take().unwrap();
            let disconnected = tx.send("too late".into()).is_err();
            let wrote = output.write_all(b"late\nsecond\nlast\n");
            drop(output);
            signal.record(libc::SIGTERM);
            let stopped = process::stop_group(child, policy);
            assert!(disconnected);
            wrote.unwrap();
            stopped
        },
        ..NORMAL
    };
    let sup = Supervision {
        handshake: Duration::from_secs(30),
        deadline: Duration::ZERO,
        ids: &[],
        interrupt: &signal,
    };
    let mut record = with_bounds(args, &sup);
    let code = sup.run(&shell("exit 0"), dir, &mut record, &settings);
    assert_eq!(record.qemu_reaped, Some(true));
    if mode == "full" {
        let error = io::Error::from_raw_os_error(libc::ENOSPC).to_string();
        assert_eq!(record.console_error.as_deref(), Some(error.as_str()));
        assert_eq!(
            code,
            Err(Stop::rejected(format!(
                "the console log refused a write: {error}"
            )))
        );
    } else {
        assert_eq!(code, Ok(Outcome::Deadline));
        assert_eq!(signal.recorded(), Some(libc::SIGTERM));
        assert_eq!(record.console_error, None);
        assert_eq!(
            fs::read(dir.join("console.log")).unwrap(),
            b"late\nsecond\nlast\n"
        );
    }
}

fn adopt() {
    let (one, zero): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: The four variadic arguments have the unsigned long type required by prctl.
    let status = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, one, zero, zero, zero) };
    assert_eq!(status, 0);
}

fn polled(pid: i32) -> io::Result<Option<i32>> {
    assert!(pid > 1);
    let mut status = 0;
    // SAFETY: `status` provides writable storage throughout the call to waitpid.
    match unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(None),
        p => {
            assert_eq!(p, pid);
            Ok(Some(status))
        }
    }
}

#[test]
fn a_reader_that_outlives_its_wait_keeps_the_pipe_and_log() {
    launch("pending", "pass");
}

#[test]
fn a_cut_before_reader_timeout_stays_out_of_the_record() {
    launch("pending-cut", "pass");
}

fn delayed_reader(dir: &Path, args: &Args, mut sup: Supervision<'_>, early: bool) {
    use std::io::Write;
    let writer = Cell::new(None);
    let after_stop = Cell::new(None);
    let settings = Settings {
        limit: 1,
        stop: &|child, policy| {
            let result = process::stop_group(child, policy);
            after_stop.set(Some(Instant::now()));
            result
        },
        reader: &|_, log, limit| {
            let (input, mut output) = io::pipe()?;
            if early {
                output.write_all(b"xy\n")?;
            }
            writer.set(Some(output));
            let reader = (NORMAL.reader)(Arc::new(input), log, limit)?;
            if early {
                assert_eq!(
                    reader.lines.recv_timeout(Duration::from_secs(5)).unwrap(),
                    "x"
                );
            }
            Ok(reader)
        },
        ..NORMAL
    };
    sup.deadline = Duration::ZERO;
    let mut record = with_bounds(args, &sup);
    let result = sup.run(&shell("exit 0"), dir, &mut record, &settings);
    assert_eq!(result, Ok(Outcome::Deadline));
    let wait = after_stop.take().unwrap().elapsed();
    assert!(
        (Duration::from_secs(10)..Duration::from_secs(19)).contains(&wait),
        "reader wait: {wait:?}"
    );
    assert!(record.seconds.unwrap() >= 10.0);
    assert!(!record.console_truncated);
    assert_eq!(record.console_error, None);
    let mut output = writer.take().unwrap();
    if early {
        assert_eq!(fs::read(dir.join("console.log")).unwrap(), b"x");
        return;
    }
    output.write_all(b"xy\n").unwrap();
    drop(output);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if fs::read(dir.join("console.log")).unwrap() == b"x" {
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_stop_without_a_status_refuses_even_when_the_leader_has_exited() {
    launch("statuses", "pass");
}

/// A failed read of the leader's state enters the stop unless `getpgid` of the leader's id names
/// another group. The tested arm differs from the control arms in the group alone: the control arms
/// give the leader's own id, a failed `getpgid` or the answer of `NORMAL.group`.
#[test]
fn a_failed_grace_read_of_an_id_in_another_group_enters_no_stop() {
    launch("foreign", "pass");
}

fn foreign_group(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    let unread = || io::Error::new(io::ErrorKind::InvalidData, "names the process group 1");
    let entered = Cell::new(0);
    let counted = |child: &mut Child, policy: &GroupStop<'_>| {
        entered.set(entered.get() + 1);
        process::stop_group(child, policy)
    };
    let other = |_: u32| Ok(1);
    let own = |pid: u32| Ok(pid);
    let failed = |_: u32| Err(io::Error::from_raw_os_error(libc::ESRCH));
    type Group<'g> = &'g dyn Fn(u32) -> io::Result<u32>;
    let arms: [(Group<'_>, bool); 4] = [
        (&other, false),
        (&own, true),
        (&failed, true),
        (NORMAL.group, true),
    ];
    for (group, stops) in arms {
        entered.set(0);
        let mut record = Record::new(args);
        let settings = Settings {
            left: &|_, _| Err(unread()),
            group,
            stop: &counted,
            ..NORMAL
        };
        let result = sup.run(&shell("exit 7"), dir, &mut record, &settings);
        assert_eq!(entered.get(), usize::from(stops));
        if stops {
            assert_eq!(result, Err(Stop::resource(&unread())));
            assert_eq!(
                (record.qemu_exit, record.qemu_reaped),
                (Some(7), Some(true))
            );
        } else {
            assert_eq!(result, Err(Stop::resource(&"QEMU was reaped elsewhere")));
            assert_eq!((record.qemu_exit, record.qemu_reaped), (None, Some(false)));
            let pid = record.qemu_pid.unwrap().try_into().unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while polled(pid).unwrap().is_none() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn missing_status(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    fn outside(child: &Child) {
        let status = polled(child.id().try_into().unwrap())
            .unwrap()
            .expect("an exited leader");
        assert!(libc::WIFEXITED(status));
        assert_eq!(libc::WEXITSTATUS(status), 7);
    }
    let mut record = Record::new(args);
    let before_stop = Settings {
        at_grace: &|_| {
            let pid = fs::read_to_string(dir.join("ended"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let bound = Instant::now() + Duration::from_secs(5);
            while polled(pid).unwrap().is_none() {
                assert!(Instant::now() < bound);
                std::thread::yield_now();
            }
        },
        stop: &|_, _| panic!("stop entered after observed outside reap"),
        ..NORMAL
    };
    let ended = shell("echo $$ > \"$FAKE_STATE/ended\"; exit 7");
    assert_eq!(
        sup.run(&ended, dir, &mut record, &before_stop),
        Err(Stop::resource(&"QEMU was reaped elsewhere"))
    );
    assert_eq!((record.qemu_exit, record.qemu_reaped), (None, Some(false)));
    assert!(record.seconds.is_some());
    for (lost, elsewhere) in [(false, false), (true, true), (true, false)] {
        let mut record = Record::new(args);
        let mut settings = NORMAL;
        let reason = if elsewhere {
            settings.stop = &|child, _| {
                outside(child);
                Ok(GroupStopped::ReapedElsewhere)
            };
            "QEMU was reaped elsewhere".to_owned()
        } else if lost {
            settings.stop = &|child, _| {
                outside(child);
                Err(io::Error::other("status lost"))
            };
            format!(
                "status lost; settling QEMU: {}",
                io::Error::from_raw_os_error(libc::ECHILD)
            )
        } else {
            settings.stop = &|_, _| Err(io::Error::other("failed group stop"));
            "failed group stop".to_owned()
        };
        let result = sup.run(&shell("exit 7"), dir, &mut record, &settings);
        assert_eq!(result, Err(Stop::resource(&reason)));
        assert_eq!(record.qemu_exit, (!lost).then_some(7));
        assert_eq!(record.qemu_reaped, Some(!lost));
        assert!(record.seconds.is_some());
    }
    let mut record = Record::new(args);
    use std::os::unix::process::ExitStatusExt;
    let bad = Settings {
        stop: &|child, _| {
            assert_eq!(child.wait()?.code(), Some(7));
            Ok(GroupStopped::Reaped(std::process::ExitStatus::from_raw(
                (libc::SIGSTOP << 8) | 0x7f,
            )))
        },
        ..NORMAL
    };
    let result = sup.run(&shell("exit 7"), dir, &mut record, &bad);
    assert_eq!(
        result,
        Err(Stop::resource(&"QEMU reported a nonterminal wait status"))
    );
    assert_eq!((record.qemu_exit, record.qemu_reaped), (None, Some(false)));
    record = Record::new(args);
    let settings = Settings {
        grace: Duration::ZERO,
        stop: &|_, _| Ok(GroupStopped::Running),
        ..NORMAL
    };
    let result = sup.run(
        &shell("exec >&- 2>&-; exec /usr/bin/sleep 30"),
        dir,
        &mut record,
        &settings,
    );
    assert_eq!(result, Err(Stop::resource(&"QEMU is still running")));
    assert_eq!(record.qemu_exit, Some(-libc::SIGKILL));
    assert_eq!(record.qemu_reaped, Some(true));
}

fn group_member(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    adopt();
    const SLEEP: &str = "exec /usr/bin/sleep 30";
    for (refused, ending) in [(false, "exit 0"), (false, SLEEP), (true, SLEEP)] {
        let mut record = Record::new(args);
        let mut settings = Settings {
            grace: Duration::from_millis(50),
            ..NORMAL
        };
        if ending != SLEEP {
            settings.grace = NORMAL.grace;
        }
        if ending == SLEEP && !refused {
            settings.stop = &|child, policy| {
                let began = Instant::now();
                let result = process::stop_group(child, policy);
                let elapsed = began.elapsed();
                assert!(
                    (Duration::from_millis(50)..Duration::from_secs(8)).contains(&elapsed),
                    "TERM grace: {elapsed:?}"
                );
                result
            };
        }
        if refused {
            settings.stop = &|child, _| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("pidfd_open for leader {}: refused", child.id()),
                ))
            };
        }
        let body = format!(
            "trap '' TERM; cd -- \"$FAKE_STATE\" || exit 41; /usr/bin/mkfifo go || exit 42; exec 3<>go; echo $$ > leader; (read -r -t 30 <&3 && exit 23; exit 24) >/dev/null 2>&1 & echo $! > member; exec >&- 2>&-; {ending}"
        );
        let result = sup.run(&shell(&body), dir, &mut record, &settings);
        let leader: u32 = fs::read_to_string(dir.join("leader"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(record.qemu_pid, Some(leader));
        let member = fs::read_to_string(dir.join("member"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if refused {
            assert_eq!(
                result,
                Err(Stop::resource(&format_args!(
                    "pidfd_open for leader {leader}: refused"
                )))
            );
            assert_eq!(record.qemu_exit, Some(-libc::SIGKILL));
            assert_eq!(polled(member).unwrap(), None);
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(dir.join("go"))
                .unwrap()
                .write_all(b"done\n")
                .unwrap();
        } else if ending == SLEEP {
            assert_eq!(result.unwrap_err().outcome(), Outcome::Deadline);
            assert_eq!(record.qemu_exit, Some(-libc::SIGKILL));
        } else {
            assert_eq!(result, Ok(Outcome::Handshake));
            assert_eq!(record.qemu_exit, Some(0));
        }
        assert_eq!(record.qemu_reaped, Some(true));
        assert_eq!(
            polled(record.qemu_pid.unwrap().try_into().unwrap())
                .unwrap_err()
                .raw_os_error(),
            Some(libc::ECHILD)
        );
        let until = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(status) = polled(member).unwrap() {
                break status;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        if refused {
            assert!(libc::WIFEXITED(status));
            assert_eq!(libc::WEXITSTATUS(status), 23);
        } else {
            assert!(libc::WIFSIGNALED(status));
            assert_eq!(libc::WTERMSIG(status), libc::SIGKILL);
        }
        fs::remove_file(dir.join("go")).unwrap();
    }
}
