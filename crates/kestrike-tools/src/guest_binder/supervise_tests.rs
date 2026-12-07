//! Each supervision runs in a process with its own signal state, child waits and stand-in environment.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::check_tests::{args_in, restarted};
use super::supervise::{NORMAL, Settings};
use super::{
    Args, Ended, Environment, Outcome, Record, Run, Stop, Supervision, TEST, guest_argv,
    namespace_ids,
};
use crate::gameday::test_support::field;
use crate::json::{self, Value};
use crate::measurement_frame::{numbers_support::word, test_support::items};
use crate::paths::tests::Scratch;
use crate::process::{self, GroupStop, GroupStopped, Interrupt};
use crate::process_support::Pinned;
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
            "--default-signal=INT,TERM,HUP,CHLD",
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
    let bytes =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/guest-binder.py"))
            .unwrap();
    assert_eq!(
        word(field(&ROWS, "blob")),
        crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes)
    );
}

fn checked_stop(child: &mut Child, stop: &GroupStop<'_>) -> io::Result<GroupStopped> {
    let held = Pinned::child(child);
    assert!(!held.reaped());
    let result = process::stop_group(child, stop);
    let reaped = held.reaped();
    held.released();
    assert!(reaped, "the group stop reaps the pinned leader");
    result
}

fn check_row(row: &Value, record: &Record, dir: &Path, code: Outcome) {
    let value = record.value();
    for key in ["ready", "summary", "reports", "guest_exit", "exit_reports"] {
        assert_eq!(field(&value, key), field(row, key), "{key}");
    }
    assert_eq!(field(&value, "reports_overflow"), field(row, "overflow"));
    assert_eq!(
        field(field(&value, "cleanup"), "qemu_reaped"),
        field(row, "reaped")
    );
    assert_eq!(Value::Bool(record.console_truncated), *field(row, "cut"));
    assert!(record.qemu_exit.is_some());
    if word(field(row, "case")) != REFUSED {
        assert_eq!(field(&value, "qemu_exit"), field(row, "qemu_exit"));
    }
    assert_eq!(usize::from(code.exit()), index_of(field(row, "code")));
    let log = fs::read(dir.join("console.log")).unwrap();
    assert_eq!(log.len(), index_of(field(row, "log_bytes")));
    assert_eq!(
        crate::python::hexdigest(&log),
        word(field(row, "log_sha256"))
    );
    assert!(
        record
            .seconds
            .is_some_and(|s| s >= 0.0 && format!("{s:.3}").parse::<f64>().unwrap() == s)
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
        ..args_in(&dir)
    };
    let inventory = json::parse(include_str!("../../../../scripts/test-inventory.json")).unwrap();
    let ids = namespace_ids(Some(field(&inventory, "qemu"))).unwrap();
    let interrupt = Interrupt::new();
    let sup = Supervision {
        handshake: Duration::from_secs(5),
        deadline: Duration::from_secs(10),
        ids: &ids,
        interrupt: &interrupt,
    };
    let mut settings = Settings {
        stop: checked_stop,
        ..NORMAL
    };
    match case.as_str() {
        LINGER => settings.grace = Duration::from_secs(1),
        REFUSED => settings.reader = |_, _, _| Err(io::Error::other("can't start new thread")),
        FLOOD => settings.limit = 1024,
        LATE => settings.limit = 1 << 14,
        INTERRUPTED => {
            if mode == "linger" {
                settings.grace = Duration::from_secs(1);
            }
            settings.at_grace = |signal| signal.record(libc::SIGTERM);
        }
        KEPT => (),
        _ => return other_row(&case, &dir, &args, sup, &interrupt),
    }
    let rows: Vec<_> = items(field(&ROWS, "rows"))
        .iter()
        .filter(|row| word(field(row, "case")) == case && word(field(row, "mode")) == mode)
        .collect();
    let [row] = rows[..] else {
        panic!("expected one {case}/{mode} row")
    };
    if case == KEPT {
        fs::write(&args.kernel, b"kernel").unwrap();
        fs::write(&args.initrd, b"initrd").unwrap();
        let env = Environment {
            tmpdir: Some(dir.clone().into_os_string()),
            ..Environment::of_process()
        };
        let mut run = Run::new(args);
        let mut kept = Vec::new();
        let result = run.guest(
            &env,
            |run, argv| {
                let dir = run.dir().unwrap().to_owned();
                let code = sup.run(argv, &dir, run.record_mut(), &settings)?;
                check_row(row, run.record(), &dir, code);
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
    } else {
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

fn other_row(case: &str, dir: &Path, args: &Args, mut sup: Supervision<'_>, interrupt: &Interrupt) {
    let mut record = Record::new(args);
    let mut settings = Settings {
        grace: Duration::from_millis(50),
        ..NORMAL
    };
    match case {
        "start" => {
            let before = record.clone();
            let missing = [dir.join("absent").into_os_string()];
            let ready = shell("printf 'guest-binder: ready ok\\n'");
            let err = sup.supervise(&missing, dir, &mut record).unwrap_err();
            assert!(
                err.reason()
                    .to_str()
                    .unwrap()
                    .contains("No such file or directory")
            );
            assert_eq!(record, before);
            let log = dir.join("console.log");
            assert_eq!(fs::read(&log).unwrap(), b"");
            fs::write(&log, b"stale console").unwrap();
            assert_eq!(
                sup.supervise(&ready, dir, &mut record),
                Ok(Outcome::Crashed)
            );
            assert_eq!(fs::read(&log).unwrap(), b"guest-binder: ready ok\n");
            fs::remove_file(&log).unwrap();
            record = before.clone();
            interrupt.record(libc::SIGINT);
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
        "deadlines" => {
            let body = "exec /usr/bin/sleep 30";
            sup.handshake = Duration::ZERO;
            sup.deadline = Duration::ZERO;
            assert_eq!(
                sup.run(&shell(body), dir, &mut record, &settings),
                Ok(Outcome::Handshake)
            );
            assert_eq!(record.qemu_exit, Some(-libc::SIGTERM));
            record = Record::new(args);
            sup.handshake = Duration::from_secs(5);
            sup.deadline = Duration::from_secs(2);
            let ready = shell("printf 'guest-binder: ready seen\\n'; exec /usr/bin/sleep 30");
            assert_eq!(
                sup.run(&ready, dir, &mut record, &settings),
                Ok(Outcome::Deadline)
            );
            assert_eq!(record.ready.as_deref(), Some("seen"));
            assert!(record.seconds.unwrap() >= 2.0);
            record = Record::new(args);
            sup.deadline = Duration::from_secs(30);
            std::thread::scope(|scope| {
                let marker = dir.join("started");
                let named = marker.clone();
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
        "lines" => {
            let body = "read -r pid comm state ppid group sid rest </proc/self/stat; [[ $pid == $$ && $group == $$ && $sid == $$ ]] || exit 98; [[ $(/usr/bin/readlink /proc/self/fd/0) == /dev/null ]] || exit 99; printf 'running 1 test\\nguest-binder: ready first\\n'; printf 'guest-binder: ready second\\n' >&2; printf 'guest-binder: exit -7\\n'; for i in {1..5}; do printf 'test result: %d\\n' \"$i\"; done; for i in {1..256}; do printf 'guest-binder: %d\\n' \"$i\"; done";
            for (extra, exit, count) in [
                ("", Some(-7), 1),
                ("; echo 'guest-binder: exit 0'", None, 2),
            ] {
                record = Record::new(args);
                assert_eq!(
                    sup.supervise(&shell(&format!("{body}{extra}")), dir, &mut record),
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
                assert_eq!(record.reports[0], "ready second");
                assert_eq!(record.reports.last().unwrap(), "255");
                assert!(record.reports_overflow);
            }
        }
        "write" => write_error(dir, args, &sup, &mut settings),
        "member" => group_member(dir, args, &sup),
        "pending" => delayed_reader(dir, args, sup),
        "statuses" => missing_status(dir, args, &sup),
        _ => panic!("unknown row {case}"),
    }
}

fn write_error(dir: &Path, args: &Args, sup: &Supervision<'_>, settings: &mut Settings) {
    settings.reader = |pipe, _, limit| {
        (NORMAL.reader)(
            pipe,
            fs::OpenOptions::new().write(true).open("/dev/full")?,
            limit,
        )
    };
    for linger in [false, true] {
        let mut record = Record::new(args);
        let body = if linger {
            "echo text; exec >&- 2>&-; exec /usr/bin/sleep 30"
        } else {
            "echo text"
        };
        let stop = sup
            .run(&shell(body), dir, &mut record, settings)
            .unwrap_err();
        let error = record.console_error.as_deref().unwrap();
        assert_eq!(
            error,
            io::Error::from_raw_os_error(libc::ENOSPC).to_string()
        );
        if linger {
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

fn delayed_reader(dir: &Path, args: &Args, mut sup: Supervision<'_>) {
    use std::io::Write;
    static OUTPUT: Mutex<Option<io::PipeWriter>> = Mutex::new(None);
    let settings = Settings {
        limit: 1,
        reader: |_, log, limit| {
            let (input, output) = io::pipe()?;
            *OUTPUT.lock().unwrap() = Some(output);
            (NORMAL.reader)(input, log, limit)
        },
        ..NORMAL
    };
    let mut record = Record::new(args);
    sup.deadline = Duration::ZERO;
    let result = sup.run(&shell("exit 0"), dir, &mut record, &settings);
    assert_eq!(result, Ok(Outcome::Deadline));
    assert!(record.seconds.unwrap() >= 10.0);
    assert!(!record.console_truncated);
    assert_eq!(record.console_error, None);
    let mut output = OUTPUT.lock().unwrap().take().unwrap();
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

fn missing_status(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    for elsewhere in [false, true] {
        let mut record = Record::new(args);
        let mut settings = NORMAL;
        let reason = if elsewhere {
            settings.stop = |_, _| Ok(GroupStopped::ReapedElsewhere);
            "QEMU was reaped elsewhere"
        } else {
            settings.stop = |_, _| Ok(GroupStopped::Running);
            "QEMU is still running"
        };
        let result = sup.run(&shell("exit 7"), dir, &mut record, &settings);
        assert_eq!(result, Err(Stop::resource(&reason)));
        assert_eq!(record.qemu_exit, Some(7));
        assert_eq!(record.qemu_reaped, Some(true));
    }
}

fn group_member(dir: &Path, args: &Args, sup: &Supervision<'_>) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    adopt();
    for (refused, ending) in [(false, "exit 0"), (false, "wait"), (true, "wait")] {
        let mut record = Record::new(args);
        let mut settings = Settings {
            grace: Duration::from_millis(50),
            ..NORMAL
        };
        if refused {
            settings.stop = |_, _| Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        let body = format!(
            "trap '' TERM; cd -- \"$FAKE_STATE\" || exit 41; /usr/bin/mkfifo go || exit 42; exec 3<>go; (read -r -t 30 <&3 && exit 23; exit 24) >/dev/null 2>&1 & echo $! > member; exec >&- 2>&-; {ending}"
        );
        let result = sup.run(&shell(&body), dir, &mut record, &settings);
        let member = fs::read_to_string(dir.join("member"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if refused {
            assert_eq!(
                result,
                Err(Stop::resource(&io::Error::from_raw_os_error(libc::EPERM)))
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
        } else if ending == "wait" {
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
