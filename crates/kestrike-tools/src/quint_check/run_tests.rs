use std::ffi::OsStr;
use std::fs;
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::LazyLock;
use std::thread;

use super::*;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{object, text};
use crate::quint_check::recorded_tests;
use crate::red_green::tree::blob_id;

#[path = "run_case_tests.rs"]
mod cases;

const SHIMS: &str = include_str!("run_shims_recorded.json");
const SHORT: Duration = Duration::from_secs(1);
const LONG: Duration = Duration::from_secs(60);

static SHIM_ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(SHIMS, "rows").unwrap());

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

struct Ran {
    scratch: Scratch,
    ended: Result<Bounded, String>,
    took: Duration,
}

fn ran(
    script: &str,
    limits: (Duration, Duration),
    interrupt: &Interrupt,
    started: &mut dyn FnMut(&Child, &Path),
) -> Ran {
    let scratch = Scratch::new("quint-run");
    let log = File::create(scratch.0.join("quint.log")).unwrap();
    let argv = ["/bin/sh", "-c", script].map(OsString::from);
    let environ: Environ = std::env::vars_os().collect();
    let at = Instant::now();
    let directory = scratch.0.clone();
    let mut started = |child: &Child| started(child, &directory);
    let ended = bounded(
        &argv,
        &scratch.0,
        &environ,
        &log,
        limits,
        interrupt,
        &mut started,
    );
    Ran {
        scratch,
        ended,
        took: at.elapsed(),
    }
}

impl Ran {
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).unwrap()
    }

    fn pids(&self) -> Vec<u32> {
        self.read("pids")
            .lines()
            .map(|line| line.parse().unwrap())
            .collect()
    }
}

fn gone(pid: u32) -> bool {
    let limit = Instant::now() + Duration::from_secs(5);
    while Instant::now() < limit {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return true,
            Err(error) => panic!("/proc/{pid}/stat: {error}"),
            Ok(stat)
                if stat
                    .rsplit_once(") ")
                    .is_some_and(|(_, rest)| rest.starts_with('Z')) =>
            {
                return true;
            }
            Ok(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

fn lines(path: &Path, count: usize) -> bool {
    let limit = Instant::now() + Duration::from_secs(10);
    while Instant::now() < limit {
        let read = fs::read_to_string(path).unwrap_or_default();
        if read.ends_with('\n') && read.lines().count() >= count {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

fn gone_now(pid: u32) -> bool {
    fs::metadata(format!("/proc/{pid}")).is_err()
}

fn leader_of(child: &str) -> String {
    format!("echo $$ > pids; {child} & echo $! >> pids; wait")
}

#[test]
fn both_streams_go_to_one_log_in_turn_and_the_status_is_the_leader_s() {
    let run = ran(
        "echo out; echo err >&2; echo again; exit 3",
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(3)));
    assert_eq!(
        run.read("quint.log"),
        ["out", "err", "again", ""].join("\n")
    );
}

#[test]
fn a_leader_ended_by_a_signal_gives_the_negated_number() {
    let run = ran(
        "kill -9 $$",
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(-9)));
}

#[test]
fn the_deadline_stops_the_leader_and_its_child() {
    let run = ran(
        &leader_of("sleep 60"),
        (SHORT, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Expired));
    assert!(run.took < SHORT * 10);
    let pids = run.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
}

#[test]
fn the_deadline_kills_a_descendant_that_ignores_sigterm() {
    let child = "sh -c 'trap \"\" TERM; sleep 60'";
    let run = ran(
        &leader_of(child),
        (SHORT, LONG),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Expired));
    assert!(run.took < LONG, "the grace ends at the leader's exit");
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn the_deadline_kills_a_leader_that_ignores_sigterm_behind_the_grace() {
    let script = format!("trap '' TERM; {}", leader_of("sleep 60"));
    let run = ran(&script, (SHORT, SHORT), &Interrupt::new(), &mut |_, _| ());
    assert_eq!(run.ended, Ok(Bounded::Expired));
    assert!(
        run.took >= SHORT * 2,
        "the deadline and the grace both pass"
    );
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn a_signal_recorded_before_the_call_starts_no_child() {
    let script = "echo started > marker";
    let interrupt = Interrupt::new();
    let control = ran(script, (LONG, SHORT), &interrupt, &mut |_, _| ());
    assert_eq!(control.ended, Ok(Bounded::Exited(0)));
    assert!(control.scratch.0.join("marker").exists());
    interrupt.record(libc::SIGTERM);
    let mut spawned = false;
    let run = ran(script, (LONG, SHORT), &interrupt, &mut |_, _| {
        spawned = true
    });
    assert_eq!(run.ended, Ok(Bounded::Signalled(libc::SIGTERM)));
    assert!(!spawned);
    assert!(!run.scratch.0.join("marker").exists());
}

#[test]
fn a_signal_recorded_during_the_start_stops_the_group_of_a_leader_that_exits_at_once() {
    let interrupt = Interrupt::new();
    let script = "sleep 60 & echo $! > pids; exit 0";
    let run = ran(script, (LONG, SHORT), &interrupt, &mut |_, directory| {
        assert!(lines(&directory.join("pids"), 1));
        interrupt.record(libc::SIGINT);
    });
    assert_eq!(run.ended, Ok(Bounded::Signalled(libc::SIGINT)));
    assert!(run.pids().into_iter().all(gone));
}

#[test]
fn a_signal_recorded_during_the_wait_stops_the_group() {
    let interrupt = Interrupt::new();
    let run = thread::scope(|scope| {
        let interrupt = &interrupt;
        ran(
            &leader_of("sleep 60"),
            (LONG, SHORT),
            interrupt,
            &mut |child, directory| {
                let pid = child.id();
                let pids = directory.join("pids");
                scope.spawn(move || {
                    assert!(lines(&pids, 2));
                    assert!(!gone_now(pid));
                    interrupt.record(libc::SIGTERM);
                });
            },
        )
    });
    assert_eq!(run.ended, Ok(Bounded::Signalled(libc::SIGTERM)));
    assert!(run.took < LONG);
    let pids = run.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
}

#[test]
fn a_leader_that_exits_leaves_its_child_running() {
    let child = "(i=0; while [ ! -e release ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; \
                 [ -e release ] && echo seen > ack)";
    let run = ran(
        &format!("echo $$ > pids; {child} & echo $! >> pids; exit 0"),
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(0)));
    assert!(!run.scratch.0.join("ack").exists());
    fs::write(run.scratch.0.join("release"), b"").unwrap();
    assert!(
        lines(&run.scratch.0.join("ack"), 1),
        "the child acts on a request made behind the run's return"
    );
}

#[test]
fn the_conclusion_takes_a_fault_then_a_signal_then_the_deadline_then_the_status() {
    let program = OsStr::new("quint");
    let reaped = || Ok(GroupStopped::Reaped(ExitStatus::from_raw(15)));
    let unread = || Err(io::Error::other("unread"));
    let failed = || Err(io::Error::other("refused"));
    let signalled = Interrupt::new();
    signalled.record(2);
    let quiet = Interrupt::new();
    let conclude = |waited, stopped: io::Result<GroupStopped>, signal: Option<i32>| {
        let interrupt = if signal.is_some() { &signalled } else { &quiet };
        concluded(program, waited, || stopped, interrupt)
    };
    assert_eq!(
        concluded(
            program,
            Ok(Leader::Reaped),
            || panic!("a leader reaped elsewhere is stopped"),
            &signalled
        ),
        Err("another waiter reaped the leader quint".into())
    );
    assert_eq!(
        conclude(unread(), failed(), Some(2)),
        Err("the group of quint cannot be stopped: refused".into())
    );
    assert_eq!(
        conclude(
            Ok(Leader::Running),
            Ok(GroupStopped::ReapedElsewhere),
            Some(2)
        ),
        Err("another waiter reaped the leader quint".into())
    );
    assert_eq!(
        conclude(Ok(Leader::Running), Ok(GroupStopped::Running), Some(2)),
        Err("the leader quint outlived its stop".into())
    );
    assert_eq!(
        conclude(unread(), reaped(), Some(2)),
        Err("the state of the leader quint cannot be read: unread".into())
    );
    assert_eq!(
        conclude(Ok(Leader::Running), reaped(), Some(2)),
        Ok(Bounded::Signalled(2))
    );
    assert_eq!(
        conclude(Ok(Leader::Running), reaped(), None),
        Ok(Bounded::Expired)
    );
    assert_eq!(
        conclude(Ok(Leader::Exited), reaped(), None),
        Ok(Bounded::Exited(-15))
    );
}

#[test]
fn a_start_that_fails_is_a_sentence_with_the_program() {
    let scratch = Scratch::new("quint-run");
    let log = File::create(scratch.0.join("quint.log")).unwrap();
    let argv = [OsString::from("/nonexistent/quint")];
    let ended = run_bounded(
        &argv,
        &scratch.0,
        &Environ::new(),
        &log,
        LONG,
        SHORT,
        &Interrupt::new(),
    );
    let sentence = ended.unwrap_err();
    assert!(
        sentence.starts_with("/nonexistent/quint cannot be started: "),
        "{sentence}"
    );
    let empty = run_bounded(
        &[],
        &scratch.0,
        &Environ::new(),
        &log,
        LONG,
        SHORT,
        &Interrupt::new(),
    );
    let sentence = empty.unwrap_err();
    assert!(sentence.starts_with(" cannot be started: "), "{sentence}");
}

#[test]
fn a_failed_draw_ends_the_claim_with_its_error() {
    let mut draw = || Err(io::Error::other("no draw"));
    let claimed = claim_drawn(&mut draw, &Interrupt::new()).unwrap_err();
    assert_eq!(claimed.to_string(), "no draw");
}

#[test]
fn a_free_port_is_one_no_socket_holds() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    for _ in 0..20 {
        let drawn = free_port().unwrap();
        assert_ne!(drawn, 0);
        assert_ne!(drawn, port);
        if let Err(error) = TcpListener::bind(("127.0.0.1", drawn)) {
            assert_eq!(error.kind(), io::ErrorKind::AddrInUse, "{drawn}");
        }
    }
    drop(held);
}

#[test]
fn a_failed_conclusion_kills_and_reaps_the_leader_its_child_still_holds() {
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("60")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let said = released(&mut child, "refused".to_owned());
    assert_eq!(
        said,
        "refused; the leader's group cannot be killed: No such process (os error 3); \
         the leader was killed and reaped"
    );
    let status = child.try_wait().unwrap().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    assert_eq!(released(&mut child, "again".to_owned()), "again");
}

#[test]
fn a_failed_conclusion_kills_the_group_of_a_leader_the_kernel_still_holds() {
    let member = "(i=0; while [ ! -e release ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; \
                  [ -e release ] && echo seen > ack)";
    let script = leader_of(member);
    let argv = ["/bin/sh", "-c", script.as_str()].map(OsString::from);
    let environ: Environ = std::env::vars_os().collect();
    let led = Scratch::new("quint-released");
    let log = File::create(led.0.join("quint.log")).unwrap();
    let (out, err) = (log.try_clone().unwrap(), log);
    let started = start_opened(&argv, out, err, Some(&led.0), &environ);
    let mut leader = started.unwrap().unwrap();
    assert!(lines(&led.0.join("pids"), 2));
    let said = released(&mut leader, "refused".to_owned());
    assert_eq!(
        said,
        "refused; the group was sent SIGKILL and the leader was reaped"
    );
    let read = fs::read_to_string(led.0.join("pids")).unwrap();
    let pids: Vec<u32> = read.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(gone));
    fs::write(led.0.join("release"), b"").unwrap();

    let plain = Scratch::new("quint-released");
    let mut ungrouped = std::process::Command::new("/bin/sh")
        .args(["-c", script.as_str()])
        .current_dir(&plain.0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    assert!(lines(&plain.0.join("pids"), 2));
    let said = released(&mut ungrouped, "refused".to_owned());
    assert_eq!(
        said,
        "refused; the leader's group cannot be killed: No such process (os error 3); \
         the leader was killed and reaped"
    );
    fs::write(plain.0.join("release"), b"").unwrap();
    assert!(
        lines(&plain.0.join("ack"), 1),
        "a member outside the leader's group runs on"
    );
    assert!(!led.0.join("ack").exists());
}

#[test]
fn the_log_opens_a_regular_file_of_one_link_and_empties_it() {
    let scratch = Scratch::new("quint-log");
    let log = scratch.0.join("quint.log");
    fs::write(&log, b"stale").unwrap();
    drop(log_opened(&log).unwrap());
    assert_eq!(fs::read(&log).unwrap(), b"");
    let linked = scratch.0.join("other");
    fs::hard_link(&log, &linked).unwrap();
    fs::write(&log, b"kept").unwrap();
    let refused = log_opened(&log).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "the entry is no regular file of one link"
    );
    assert_eq!(fs::read(&linked).unwrap(), b"kept");
    fs::remove_file(&linked).unwrap();
    fs::remove_file(&log).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&log)
        .output()
        .unwrap();
    assert!(made.status.success());
    let fifo = log_opened(&log).unwrap_err();
    assert_eq!(fifo.raw_os_error(), Some(libc::ENXIO));
    fs::remove_file(&log).unwrap();
    std::os::unix::fs::symlink(&linked, &log).unwrap();
    let link = log_opened(&log).unwrap_err();
    assert_eq!(link.raw_os_error(), Some(libc::ELOOP));
    assert!(!linked.exists());
}

#[test]
fn an_input_name_given_twice_keeps_the_first_bytes() {
    let scratch = Scratch::new("quint-input");
    let path = scratch.0.join("session.qnt");
    created(&path, b"first").unwrap();
    let again = created(&path, b"second").unwrap_err();
    assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"first");
}

#[test]
fn a_claimed_port_makes_the_next_claim_draw_again_and_a_closed_claim_frees_it() {
    let quiet = Interrupt::new();
    let (port, claim) = claim_port(&quiet).unwrap().unwrap();
    let mut drawn = vec![port];
    let mut draw = || Ok(drawn.pop().unwrap_or_else(|| free_port().unwrap()));
    let (other, second) = claim_drawn(&mut draw, &quiet).unwrap().unwrap();
    assert_ne!(other, port);
    drop(second);
    drop(claim);
    // A child that another test thread forks holds a copy of the claim's socket until its `execve`
    // closes it, so `port` can remain bound after `drop(claim)`.
    let mut redraws = 0;
    let mut redraw = || {
        redraws += 1;
        assert!(redraws <= 500, "the freed number stays taken");
        if redraws > 1 {
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(port)
    };
    let (again, third) = claim_drawn(&mut redraw, &quiet).unwrap().unwrap();
    assert_eq!(again, port);
    drop(third);
}

#[test]
fn a_signal_recorded_while_the_claim_draws_again_ends_the_claim_with_its_number() {
    let held = std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    let interrupt = Interrupt::new();
    let mut draws = 0;
    let mut draw = || {
        draws += 1;
        assert!(
            draws <= 3,
            "the claim draws again behind the recorded signal"
        );
        if draws == 3 {
            interrupt.record(libc::SIGTERM);
        }
        Ok(port)
    };
    let claimed = claim_drawn(&mut draw, &interrupt).unwrap();
    assert_eq!(claimed.err(), Some(libc::SIGTERM));
    assert_eq!(draws, 3);
    drop(held);
}

#[test]
fn a_replay_starts_in_the_lexical_parent_of_its_source() {
    let rows = [
        ("quint", "."),
        ("quint/", "."),
        (".", "."),
        ("", "."),
        ("./quint", "."),
        ("a/quint", "a"),
        ("/top/quint", "/top"),
        ("/", "/"),
    ];
    for (source, parent) in rows {
        assert_eq!(
            replay_directory(Path::new(source)),
            Path::new(parent),
            "{source}"
        );
    }
}

#[test]
fn a_name_in_the_case_s_directory_is_one_plain_file_name() {
    let base = Path::new("/out");
    for plain in ["session.qnt", "witness²", "typecheck"] {
        assert_eq!(within(base, plain), Some(base.join(plain)), "{plain}");
    }
    for refused in ["", ".", "..", "/etc", "a/b", "a/", "../x"] {
        assert_eq!(within(base, refused), None, "{refused}");
    }
}

#[test]
fn the_shims_hold_the_recorded_bytes_of_each_path() {
    assert_eq!(SHIM_ROWS.len(), 10);
    for row in SHIM_ROWS.iter() {
        let row = object(row);
        let path = unhex(text(row.get("path").unwrap()));
        let quint = OsStr::from_bytes(&path);
        for (shim, made) in [
            ("session", session_shim(quint)),
            ("family", family_shim(quint)),
        ] {
            if let Value::String(bytes) = row.get(shim).unwrap() {
                let recorded = unhex(bytes.to_str().unwrap());
                assert_eq!(made.as_bytes(), recorded, "{shim} of {path:?}");
                continue;
            }
            let raised = row.get(&format!("{shim}_raised")).unwrap();
            assert_eq!(text(raised), "UnicodeEncodeError");
            assert!(std::str::from_utf8(&path).is_err());
            let quoted = [b"'", &path[..], b"'"].concat();
            let held = made.as_bytes().windows(quoted.len()).any(|w| w == quoted);
            assert!(held, "{shim} of {path:?}");
        }
    }
}

#[test]
fn the_shim_rows_name_the_tree_s_runner() {
    let Value::Object(document) = crate::json::parse_unique(SHIMS).unwrap() else {
        panic!("the document is an object")
    };
    let head = object(document.get("recorded").unwrap());
    assert_eq!(text(head.get("python").unwrap()), "3.9.25");
    let runner = include_bytes!("../../../../quint/check.py");
    assert_eq!(
        blob_id::<sha1::Sha1>(runner),
        text(head.get("blob").unwrap())
    );
    assert!(!SHIMS.contains("/home/") && !SHIMS.contains("/data/"));
}
