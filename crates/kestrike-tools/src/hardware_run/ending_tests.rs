//! These tests use the case module's `Bench` to check how `run_case` records each ending in the
//! entry, the custody directory and the observer log.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::thread;

use super::super::case::tests::{Bench, locked, log, opened_twice, profile, run, waits};
use super::super::kill::tests::{Cue, fifo, until, writer};
use super::super::lane::tests::BOOT;
use super::super::supervise::NOTICE_END;
use crate::json::{Integer, Value};
use crate::text::Text;

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn negative(signal: i32) -> Value {
    let digits = signal.unsigned_abs().to_string();
    Value::Integer(Integer::from_digits(true, &digits).expect("decimal digits"))
}

/// `garbled` appends a line that is no JSON to the observer log, so the next append fails as an
/// error of the case.
fn garbled(log: &Path) {
    let mut file = OpenOptions::new()
        .append(true)
        .open(log)
        .expect("the log opens");
    file.write_all(b"no event\n").expect("the line is written");
}

fn group_marker(markers: &[String]) -> Option<u32> {
    let group = |name: &String| name.strip_suffix(".json")?.parse::<u32>().ok();
    markers.iter().find_map(group)
}

/// The start event's append blocks on the log's lock, which the test holds until a second thread
/// sees the lane's descriptor of the log. A signal that thread records before it releases the lock
/// arrives after the lane's pre-append signal check.
#[test]
fn a_signal_recorded_during_the_start_event_s_append_starts_no_case() {
    for signalled in [false, true] {
        let bench = Bench::new("ending-signal", profile("{}", "{}"));
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let (lock, log, interrupt) = (locked(&bench), log(&bench), &bench.interrupt);
        let ran = thread::scope(|scope| {
            scope.spawn(move || {
                until("the lane waits for the log's lock", || opened_twice(&log));
                if signalled {
                    interrupt.record(libc::SIGTERM);
                }
                drop(lock);
            });
            run(&mut execution, &bench)
        });
        let output = bench
            .at("artifacts/ci-7-1-hardware-host-pair-owner")
            .join("the-case.stdout");
        assert!(
            matches!(ran.get("start"), Value::Object(_)),
            "{:?}",
            ran.entry
        );
        if signalled {
            ran.failed("interrupted by signal 15 before the::case started");
            assert_eq!(ran.kinds, ["start"]);
            assert_eq!(ran.entry.get("exit"), None);
            assert_eq!(ran.entry.get("seconds"), None);
            assert!(!output.exists(), "no case wrote {}", output.display());
            assert!(ran.markers.is_empty(), "{:?}", ran.markers);
        } else {
            assert_eq!((ran.halt, ran.failure.as_deref()), (None, None));
            assert_eq!(ran.kinds, ["start", "exit"]);
            assert!(output.exists(), "the case wrote {}", output.display());
        }
    }
}

/// The leader starts a member that ignores SIGTERM and prints its readiness line once the member
/// has written to the FIFO `armed`. A second thread records a lane signal behind the `ready` event,
/// so the close sends SIGTERM: the leader ends by it and the member holds the group.
#[test]
fn a_leader_that_ended_under_the_close_in_a_held_group_records_its_wait_status() {
    let closing = profile(
        r#"{"ready":"READY","closing":"CLOSING"}"#,
        r#"{"closes_on_sigterm":true}"#,
    );
    let bench = Bench::new("ending-reaped", closing);
    fifo(&bench.at("armed"));
    bench.set("out", "");
    let then = format!(
        "(trap '' TERM; echo armed > '{0}/armed'; exec /usr/bin/sleep 30) > /dev/null 2>&1 &\nread \
         line < '{0}/armed'\necho READY\n{1}",
        bench.root(),
        waits(&bench)
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let (log, interrupt) = (log(&bench), &bench.interrupt);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane records the readiness", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
            });
            interrupt.record(libc::SIGTERM);
        });
        run(&mut execution, &bench)
    });
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    assert_eq!(ran.get("grace"), text("exited within grace"));
    assert_eq!(ran.get("reaped"), negative(libc::SIGTERM));
    let [(group, custody)] = ran.held.as_slice() else {
        panic!("the lane holds the group: {:?}", ran.held);
    };
    let stands = format!("held: process group {group} stopped until an operator contains it");
    assert_eq!(custody.to_string(), stands);
    assert_eq!(ran.markers, [format!("{group}.json")]);
}

/// A helper thread writes the boot identity to the FIFO for the start sentinel and again for the
/// kill marker after the group marker appears. Before the second write, the thread garbles the log
/// so appending `killed` fails after SIGKILL.
#[test]
fn a_kill_whose_event_the_log_refuses_ends_the_role_as_a_fault_with_the_group_s_marker_left() {
    let bench = Bench::new(
        "ending-marker",
        profile(r#"{"ready":"READY","kill":0}"#, "{}"),
    );
    bench.set("out", "READY\n");
    bench.set("then", &waits(&bench));
    let boot = bench.at("boot-fifo");
    fifo(&boot);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.boot.clone_from(&boot);
    let (log, place) = (log(&bench), &bench.place);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            let line = format!("{BOOT}\n");
            let mut sentinel = writer(&boot);
            sentinel.write_all(line.as_bytes()).expect("the identity");
            drop(sentinel);
            until("the lane marks the case's group", || {
                group_marker(&place.markers()).is_some()
            });
            let mut kill = writer(&boot);
            garbled(&log);
            kill.write_all(line.as_bytes()).expect("the identity");
        });
        run(&mut execution, &bench)
    });
    assert_eq!(ran.halt, Some(2));
    let refused = unread(&bench);
    assert_eq!(ran.failure.as_deref(), Some(refused.as_str()));
    let group = group_marker(&ran.markers).expect("the group's marker stands");
    assert_eq!(
        ran.markers,
        [format!("{group}.json"), "killed-e1.json".to_owned()]
    );
    assert!(ran.held.is_empty(), "{:?}", ran.held);
    assert_eq!(ran.entry.get("killed"), None);
}

fn unread(bench: &Bench) -> String {
    format!(
        "a line of the observer log {} is no JSON: expected a value at byte 0",
        log(bench).display()
    )
}

/// The leader sets SIGTERM ignored, as an owner case does outside its serving loop, and then hands
/// standard error the readiness line and a custody notice in one write: the stream an owner's
/// banner and a park's notice both go to. The role's kill point stands at its readiness, the case
/// declares a close, and the controller acknowledges a containment.
///
/// The lane sends no SIGKILL at the kill point: the entry holds no `killed`, the custody directory
/// holds no kill marker, and the log holds no `killed` event. The case takes the close in its
/// place: SIGTERM, which the leader outlives through its grace, the stop proof, and the request
/// the controller acknowledges, behind which alone the group gets its SIGKILL. The role fails with
/// the withheld kill's sentence, which the entry's `stop` holds.
///
/// The case rejects a lane that kills such a case at its kill point: its entry holds `killed`, its
/// custody directory the kill marker, and its role no failure.
#[test]
fn a_kill_withheld_for_a_custody_notice_takes_the_close_and_records_no_kill() {
    let withheld = "kill withheld: the case's output holds a custody notice";
    let held = profile(
        r#"{"ready":"READY","kill":0}"#,
        r#"{"closes_on_sigterm":true,"grace":0.2}"#,
    );
    let mut bench = Bench::new("ending-held", held);
    bench.args.controller = Some(Text::from("/bin/sh -c 'echo contained the::case'"));
    let lines = format!(
        "READY\nkestrike: the case's device may still reach memory; {NOTICE_END}\nkestrike: \
         SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of \
         them proves the device contained\n"
    );
    bench.set("lines", &lines);
    bench.set("out", "");
    let then = format!(
        "trap '' TERM\n/usr/bin/cat '{}/lines' >&2\n{}",
        bench.root(),
        waits(&bench)
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    assert_eq!(ran.get("killed"), Value::Null, "{:?}", ran.entry);
    assert!(ran.markers.is_empty(), "{:?}", ran.markers);
    assert_eq!(ran.kinds, ["start", "ready", "exit"]);
    ran.failed(&format!("the::case: {withheld}"));
    assert_eq!(ran.get("stop"), text(withheld));
    assert_eq!(ran.get("grace"), text("alive after grace"));
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the close asks containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    assert_eq!(ran.get("reaped"), negative(libc::SIGKILL));
    assert_eq!(ran.get("exit"), Value::Null);
    assert!(ran.held.is_empty(), "{:?}", ran.held);
}

/// The leader waits to print `READY` until the helper thread has garbled the log after `start`.
/// The resulting `ready` append error fails the role while the leader runs.
#[test]
fn an_error_of_the_supervision_is_the_role_s_failure_in_its_own_sentence() {
    let bench = Bench::new("ending-error", profile(r#"{"ready":"READY"}"#, "{}"));
    let second = Cue::new(bench.at("cue2"));
    bench.set("out", "");
    let then = format!(
        "{}echo READY\nread line < '{}/cue2'\n",
        waits(&bench),
        bench.root()
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let (log, cue) = (log(&bench), &bench.cue);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane records the start", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"start\""))
            });
            garbled(&log);
            cue.give();
        });
        run(&mut execution, &bench)
    });
    drop(second);
    assert_eq!(ran.halt, Some(2));
    let refused = unread(&bench);
    assert_eq!(ran.failure.as_deref(), Some(refused.as_str()));
    assert_eq!(ran.get("stop"), text("lane error"));
    let [(group, _)] = ran.held.as_slice() else {
        panic!("the lane holds the running group: {:?}", ran.held);
    };
    assert_eq!(ran.markers, [format!("{group}.json")]);
}
