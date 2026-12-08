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
            Err(_) => return true,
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
    let run = ran(
        "echo $$ > pids; sleep 60 & echo $! >> pids; exit 0",
        (LONG, SHORT),
        &Interrupt::new(),
        &mut |_, _| (),
    );
    assert_eq!(run.ended, Ok(Bounded::Exited(0)));
    let [group, child] = run.pids()[..] else {
        panic!("two ids")
    };
    assert!(!gone_now(child), "the child runs on behind its leader");
    let group = libc::pid_t::try_from(group).unwrap();
    // SAFETY: `killpg` takes two integers; `group` is the id of the session this case's run made.
    assert_eq!(unsafe { libc::killpg(group, libc::SIGKILL) }, 0);
    assert!(gone(child));
}

#[test]
fn the_conclusion_takes_a_fault_then_a_signal_then_the_deadline_then_the_status() {
    let program = OsStr::new("quint");
    let reaped = || Ok(GroupStopped::Reaped(ExitStatus::from_raw(15)));
    let unread = || Err(io::Error::other("unread"));
    let failed = || Err(io::Error::other("refused"));
    let conclude = |waited, stopped, signal| concluded(program, waited, stopped, signal);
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
}

#[test]
fn a_free_port_is_one_no_socket_holds() {
    let held = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    for _ in 0..20 {
        let drawn = free_port().unwrap();
        assert_ne!(drawn, 0);
        assert_ne!(drawn, port);
    }
    drop(held);
}

#[test]
fn a_claimed_port_makes_the_next_claim_draw_again_and_a_closed_claim_frees_it() {
    let (port, claim) = claim_port().unwrap();
    let mut drawn = vec![port];
    let mut draw = || Ok(drawn.pop().unwrap_or_else(|| free_port().unwrap()));
    let (other, second) = claim_drawn(&mut draw).unwrap();
    assert_ne!(other, port);
    drop(second);
    drop(claim);
    let mut once = Some(port);
    let mut redraw = || {
        Ok(once
            .take()
            .expect("the freed number is claimed at its first draw"))
    };
    let (again, third) = claim_drawn(&mut redraw).unwrap();
    assert_eq!(again, port);
    drop(third);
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
