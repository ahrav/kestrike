//! These tests use the case module's `Bench` to check how `run_case` records each ending in the
//! entry, the custody directory and the observer log.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;

use super::super::case::tests::{Bench, Ran, locked, log, opened_twice, profile, run, waits};
use super::super::kill::tests::{Cue, Group, fifo, until, writer};
use super::super::lane::tests::BOOT;
use super::super::role::{Ending, Execution, UNCREDITED};
use super::super::supervise::NOTICE_END;
use crate::hardware_host::{Custody, held_custody};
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
/// so the close sends SIGTERM: the leader ends by it and the member holds the group. The leader
/// ended inside its grace with no clean close and no controller contains the case, so the device
/// marker and its row under group 0 stand beside the held group's.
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
    let [(0, device), (group, custody)] = ran.held.as_slice() else {
        panic!("the lane holds the host and the group: {:?}", ran.held);
    };
    assert_eq!(device.to_string(), unproven_custody(UNCLEAN));
    let stands = format!("held: process group {group} stopped until an operator contains it");
    assert_eq!(custody.to_string(), stands);
    assert_eq!(
        ran.markers,
        [format!("{group}.json"), format!("device-e1-{group}.json")]
    );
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

/// The sentence a ready case that outlived its grace behind SIGTERM leaves in its entry as
/// `device_stop`, for an entry that names no mappings file.
const UNPROVEN: &str = "the stop of the case's device functions is unproven: the ready case outlived \
                        its grace behind SIGTERM; no mappings file names its port";

/// `device_custody` is the custody text of the marker `device-<episode>-<pgid>.json`, which
/// holds a host for the unproven device stop of a case whose process group it does not name.
fn device_custody() -> String {
    format!("unknown: {UNPROVEN}; the host is left for an operator")
}

/// `device_line` is the line by which `held_custody` reports the device marker of `group`: the
/// custody text, the marker's path and its release text.
fn device_line(bench: &Bench, group: u32) -> String {
    format!(
        "an unknown group of host-pair/owner (episode e1): {}; remove \
         {}/custody/device-e1-{group}.json once the case's device functions are shown stopped or \
         the host is contained",
        device_custody(),
        bench.root()
    )
}

/// `outliving` is the bench of a ready case that closes on SIGTERM with a grace of 0.2 s. The
/// leader ignores SIGTERM, writes its pid, which is its group's ID, to the file `leader`, prints
/// its readiness line and waits for a cue that no case gives ahead of the grace's end, so its
/// grace always runs out. A leader that is given the cue exits 0.
fn outliving(label: &str) -> Bench {
    let closing = profile(
        r#"{"ready":"READY","closing":"CLOSING"}"#,
        r#"{"closes_on_sigterm":true,"grace":0.2}"#,
    );
    let bench = Bench::new(label, closing);
    bench.set("out", "");
    let then = format!(
        "trap '' TERM\necho $$ > '{}/leader'\necho READY\n{}",
        bench.root(),
        waits(&bench)
    );
    bench.set("then", &then);
    bench
}

fn leader(bench: &Bench) -> u32 {
    let written = fs::read_to_string(bench.at("leader")).expect("the leader wrote its pid");
    written
        .trim()
        .parse()
        .expect("the leader's pid is a number")
}

/// `holding` is the reading a sweep makes of the bench's custody directory before it starts a
/// role, over the kernel's process table and the bench's boot identity.
fn holding(bench: &Bench) -> Vec<String> {
    let held = held_custody(&bench.place.custody, Path::new("/proc"), &bench.place.boot);
    let held = held.expect("the custody directory reads");
    held.iter().map(ToString::to_string).collect()
}

/// `closed_behind` runs the bench's case and records a lane signal once the log holds the
/// `ready` event and `planted` has returned, so the lane closes a ready case. Behind the run,
/// on the thread that alone waits for the case, it binds a guard to the leader, whose pid the
/// file `leader` holds, where that number still names the bench's own case
/// ([`Group::late`]), and drops it: the guard ends a group that the role's end left with no
/// row, and a number that the lane or `run` has given up by a reap is bound to nobody.
fn closed_behind(
    execution: &mut Execution<'_>,
    bench: &Bench,
    planted: impl FnOnce() + Send,
) -> Ran {
    let (log, interrupt) = (log(bench), &bench.interrupt);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane records the readiness", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
            });
            planted();
            interrupt.record(libc::SIGTERM);
        });
        run(execution, bench)
    });
    let pid = fs::read_to_string(bench.at("leader")).expect("the leader wrote its pid");
    let pid = pid.trim().parse().expect("the leader's pid is a number");
    drop(Group::late(pid, &stand_in(bench)));
    ran
}

/// The path of the bench's stand-in, which the command line of the bench's case holds and
/// that of no other process does: the mark by which [`Group::late`] knows the case.
fn stand_in(bench: &Bench) -> String {
    format!("{}/exe", bench.root())
}

fn closed(execution: &mut Execution<'_>, bench: &Bench) -> Ran {
    closed_behind(execution, bench, || ())
}

/// The controller ends the case's group with SIGKILL, waits until the leader reads as a zombie
/// and answers for another case. The ending step then finds a leader that ended with an empty
/// group, which it reaps with no custody, and the group's marker goes. The host stays held by
/// the device marker and its row under group 0.
///
/// The case rejects a hold that rests on the group's life, which ends here with the group, and
/// a release by any answer of a controller.
#[test]
fn a_group_that_ends_ahead_of_the_hold_leaves_the_host_held_for_the_unproven_device_stop() {
    let mut bench = outliving("ending-device-ahead");
    let kills = format!(
        r#"/bin/sh -c 'read -r leader < "$0/leader"; kill -s KILL -- "-$leader"; until read -r stat < "/proc/$leader/stat" && case "$stat" in *") Z "*) true;; *) false;; esac; do :; done; printf "contained other"' '{}'"#,
        bench.root()
    );
    bench.args.controller = Some(Text::from(kills));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    let group = leader(&bench);
    assert_eq!(ran.get("grace"), text("alive after grace"));
    assert_eq!(ran.held, [(0, Text::from(device_custody()))]);
    assert_eq!(ran.markers, [format!("device-e1-{group}.json")]);
    assert_eq!(holding(&bench), [device_line(&bench, group)]);
}

/// With no controller the lane holds the stopped group, whose row stands beside the device
/// marker's, and `run` ends that group as it returns. The next reading of the custody directory
/// drops the group's marker and still holds the host by the device marker.
///
/// The case rejects a marker that names the group, which that reading drops with the group, and
/// a hold written only where no group lives.
#[test]
fn a_group_that_ends_behind_the_hold_leaves_the_host_held_for_the_unproven_device_stop() {
    let bench = outliving("ending-device-behind");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    let group = leader(&bench);
    let device = format!("device-e1-{group}.json");
    assert_eq!(holding(&bench), [device_line(&bench, group)]);
    assert_eq!(bench.place.markers(), [device.as_str()]);
    let stopped =
        format!("held: process group {group} stopped until an operator contains it; {UNPROVEN}");
    assert_eq!(
        ran.held,
        [
            (0, Text::from(device_custody())),
            (group, Text::from(stopped))
        ]
    );
    assert_eq!(ran.markers, [format!("{group}.json"), device]);
}

/// A controller that answers `contained the::case` with exit 0 releases the hold: the lane
/// removes the device marker and holds no row for it, and the group it killed leaves none.
///
/// The case rejects a close that leaves the release out, which holds the host of a contained
/// case until an operator removes the file.
#[test]
fn an_acknowledged_containment_releases_the_hold_of_the_unproven_device_stop() {
    let mut bench = outliving("ending-device-contained");
    let contains = r#"/bin/sh -c 'printf "contained the::case"'"#;
    bench.args.controller = Some(Text::from(contains));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    assert_eq!(ran.get("device_stop"), text(UNPROVEN));
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    assert!(ran.held.is_empty(), "{:?}", ran.held);
    assert!(ran.markers.is_empty(), "{:?}", ran.markers);
    assert!(holding(&bench).is_empty());
}

/// The boot path of the lane's marks names a file that holds no boot identity, so the device
/// marker cannot be written. The role's first failure names that write, ahead of the sentence
/// of the signal that stopped the case, and the row under group 0 says to take the host
/// offline. With no controller the lane holds the stopped group beside it.
#[test]
fn a_device_marker_that_cannot_be_written_fails_the_role_and_says_to_take_the_host_offline() {
    let bench = outliving("ending-device-unmarked");
    bench.set("no-identity", "no identity\n");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.marks.boot = bench.at("no-identity");
    let ran = closed(&mut execution, &bench);
    let group = leader(&bench);
    ran.failed(
        "the::case's device marker could not be written under {root}/custody: the boot identity \
         at {root}/no-identity is unreadable, so no custody marker can be written",
    );
    let offline = format!(
        "{}; its marker could not be written under {1}/custody (the boot identity at \
         {1}/no-identity is unreadable, so no custody marker can be written), so take this host \
         offline",
        device_custody(),
        ran.root
    );
    let stopped =
        format!("held: process group {group} stopped until an operator contains it; {UNPROVEN}");
    assert_eq!(
        ran.held,
        [(0, Text::from(offline)), (group, Text::from(stopped))]
    );
    assert_eq!(ran.markers, [format!("{group}.json")]);
}

/// The lane reads the bench's built process table, where a record that is no UTF-8 stands once
/// the case is ready. The stop proof behind the grace fails on that record, so the close returns
/// an error and the ending step's hold another, and the role halts. The device marker stands
/// beside the group's, with its row, and the lane holds a row for the group as well, whose stop
/// the hold did not prove.
///
/// The case rejects a row that the close adds only behind a containment that returned.
#[test]
fn a_close_that_fails_behind_the_grace_leaves_the_host_held_for_the_unproven_device_stop() {
    let bench = outliving("ending-device-error");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], &bench.place.proc);
    let record = bench.place.proc.join("1");
    let ran = closed_behind(&mut execution, &bench, || {
        fs::create_dir(&record).expect("the record's directory is made");
        fs::write(record.join("stat"), b"1 (init) \xff").expect("the record is written");
    });
    let group = leader(&bench);
    assert_eq!(ran.halt, Some(2), "{:?}", ran.failure);
    let unproven = format!("{}; {UNPROVEN}", unproven_stop(&bench, group));
    assert_eq!(
        ran.held,
        [
            (0, Text::from(device_custody())),
            (group, Text::from(unproven))
        ]
    );
    assert_eq!(
        ran.markers,
        [format!("{group}.json"), format!("device-e1-{group}.json")]
    );
}

/// The device marker cannot be written, since the boot path of the lane's marks names a file
/// that holds no boot identity, and the controller answers `contained the::case` with exit 0.
/// The acknowledgement leaves neither the row nor the failure of the write: the lane holds no
/// row, no device marker stands, and the role's first failure is the sentence of the signal
/// that stopped the case.
///
/// The case rejects a close that records the write's failure where the write fails, ahead of
/// the containment, which fails the role of a contained case with the write's sentence though
/// nothing is held.
#[test]
fn an_acknowledged_containment_leaves_no_failure_of_a_device_marker_that_cannot_be_written() {
    let mut bench = outliving("ending-device-unmarked-contained");
    bench.set("no-identity", "no identity\n");
    let contains = r#"/bin/sh -c 'printf "contained the::case"'"#;
    bench.args.controller = Some(Text::from(contains));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.marks.boot = bench.at("no-identity");
    let ran = closed(&mut execution, &bench);
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    assert!(ran.held.is_empty(), "{:?}", ran.held);
    assert!(ran.markers.is_empty(), "{:?}", ran.markers);
}

/// The controller takes the write permission from the custody directory and then answers
/// `contained the::case` with exit 0, so the lane's removal of the device marker behind that
/// acknowledgement fails and the file stands. The lane keeps the marker's row under group 0
/// while the file stands: the role ends with exit 4 and a custody line of the marker, and
/// the reading a sweep makes of the directory holds the host by the same marker. The
/// group's marker stands as well, since its removal fails in the same directory, and that
/// reading drops it with the group.
///
/// The case rejects a close that drops the row behind an acknowledgement whatever the
/// removal returned: the role then ends with no custody line, and the file it left holds the
/// next sweep with nothing in the role's lines that names it.
#[test]
fn an_acknowledged_containment_whose_removal_of_the_marker_fails_keeps_the_marker_s_row() {
    let mut bench = outliving("ending-device-kept");
    let contains = format!(
        r#"/bin/sh -c 'chmod a-w "$0"; printf "contained the::case"' '{}'"#,
        bench.place.custody.display()
    );
    bench.args.controller = Some(Text::from(contains));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    fs::set_permissions(&bench.place.custody, fs::Permissions::from_mode(0o755))
        .expect("the custody directory takes its mode back");
    let group = leader(&bench);
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    assert_eq!(ran.held, [(0, Text::from(device_custody()))]);
    assert_eq!(
        ran.markers,
        [format!("{group}.json"), format!("device-e1-{group}.json")]
    );
    assert_eq!(holding(&bench), [device_line(&bench, group)]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    assert_eq!(code.expect("the role's lines are written"), 4);
}

/// `state` is the state of the process `pid` in the kernel's process table: the field behind
/// the command of its `stat` record.
fn state(pid: u32) -> char {
    let record = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the record reads");
    let (_, fields) = record
        .rsplit_once(") ")
        .expect("the record names its command");
    fields.chars().next().expect("a state follows the command")
}

/// The boot path of the lane's marks names a FIFO, so the lane's write of the device marker
/// waits in its read of the boot identity until a second thread writes it. That thread first
/// reads the leader's state, which shows the leader neither stopped nor ended: the lane writes
/// the marker ahead of the group's SIGSTOP, and so ahead of every step of the containment. The
/// thread then gives the cue, on which the leader exits 0, waits until the leader reads as a
/// zombie and writes the identity. So the leader exits 0 with an empty group behind its grace,
/// and no controller acknowledges its containment: the row under group 0 stands, and the
/// device marker stands alone.
///
/// The case rejects a close that writes the marker behind the group's stop or behind the
/// containment's return, and a close that releases the hold where the leader has exited 0
/// with an empty group.
#[test]
fn a_marker_written_ahead_of_the_stop_outlasts_a_leader_that_exits_0_behind_its_grace() {
    let bench = outliving("ending-device-late-exit");
    let boot = bench.at("boot-fifo");
    fifo(&boot);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.marks.boot.clone_from(&boot);
    let (log, written) = (log(&bench), bench.at("leader"));
    let (interrupt, cue) = (&bench.interrupt, &bench.cue);
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            until("the lane records the readiness", || {
                fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
            });
            interrupt.record(libc::SIGTERM);
            let mut identity = writer(&boot);
            let leader = fs::read_to_string(&written).expect("the leader wrote its pid");
            let leader: u32 = leader.trim().parse().expect("the leader's pid is a number");
            let found = state(leader);
            assert!(
                matches!(found, 'S' | 'R'),
                "the leader is in state {found} while the lane writes the device marker"
            );
            cue.give();
            until("the leader exits", || state(leader) == 'Z');
            let line = format!("{BOOT}\n");
            identity.write_all(line.as_bytes()).expect("the identity");
        });
        run(&mut execution, &bench)
    });
    let group = leader(&bench);
    assert_eq!(ran.get("grace"), text("alive after grace"));
    assert_eq!(ran.get("reaped"), Value::Integer(Integer::from(0_u64)));
    assert_eq!(ran.held, [(0, Text::from(device_custody()))]);
    assert_eq!(ran.markers, [format!("device-e1-{group}.json")]);
}

/// The custody text of the device marker for an unproven device stop whose cause is `why`, for
/// an entry that names no mappings file.
fn unproven_custody(why: &str) -> String {
    format!(
        "unknown: the stop of the case's device functions is unproven: {why}; no mappings file \
         names its port; the host is left for an operator"
    )
}

/// The cause the device marker names for a case whose kill the watch withheld at its kill point
/// for what it `read` of the case's output.
fn withheld_kill(read: &str) -> String {
    format!("the case's kill was withheld at its kill point: {read}")
}

/// The cause the device marker names for a ready case that ended inside its grace with no clean
/// close.
const UNCLEAN: &str = "the ready case ended inside its grace behind SIGTERM with no clean close";

/// `held_for_the_device` requires what a close leaves where the stop of a case's device
/// functions is unproven and no containment was acknowledged. The device marker of `group`
/// stands alone in the custody directory, so the end of the group lifted it with nothing: it
/// names no group, and holds the case and `custody`. The lane holds one row, under group 0,
/// with that text, and the reading a sweep makes of the directory holds the host by the marker.
/// The entry holds neither `device_stop` nor `killed`, the log holds the events `start`,
/// `ready` and `exit` and no other, and no
/// kill marker stands. The role's end then exits 4, the status of a held host, whatever code
/// its cases gave it. `row` names the case's row in each failure.
fn held_for_the_device(
    bench: &Bench,
    execution: Execution<'_>,
    ran: &Ran,
    (group, custody): (u32, &str),
    row: &str,
) {
    let name = format!("device-e1-{group}.json");
    assert_eq!(ran.held, [(0, Text::from(custody))], "{row}");
    assert_eq!(ran.markers, [name.as_str()], "{row}");
    let marker = fs::read_to_string(bench.place.custody.join(&name)).expect("the marker reads");
    let Value::Object(marker) = crate::json::parse(&marker).expect("the marker is JSON") else {
        panic!("the marker is an object: {marker}");
    };
    assert_eq!(marker.get("pgid"), Some(&Value::Null));
    assert_eq!(marker.get("case"), Some(&text("the::case")));
    assert_eq!(marker.get("custody"), Some(&text(custody)));
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove \
         {}/custody/{name} once the case's device functions are shown stopped or the host is \
         contained",
        bench.root()
    );
    assert_eq!(holding(bench), [line]);
    assert_eq!(ran.entry.get("device_stop"), None, "{row}");
    assert_eq!(ran.entry.get("killed"), None, "{row}");
    assert_eq!(ran.kinds, ["start", "ready", "exit"], "{row}");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    assert_eq!(code.expect("the role's lines are written"), 4, "{row}");
}

/// A kill that the watch withheld for the case's output leaves the host held by the device
/// marker, whatever then ends the case, with no controller to contain it. Each row's role has
/// its kill point at its readiness and its case closes on SIGTERM with a grace of 5 s. In the
/// first row the leader writes the readiness line and a custody notice to standard error in
/// one write and ends by the close's SIGTERM, inside its grace. In the second the leader moves
/// the file of its standard output away ahead of its readiness line, so the watch cannot read
/// its output, and ends by the SIGTERM as well. In the third the leader writes the notice and
/// exits 0 on the SIGTERM with an empty group, a clean close inside its grace.
///
/// The case rejects a close that marks the host only where the leader outlives its grace: each
/// row then ends with no marker and no row, the role ends with the host free, and the next
/// sweep starts on a host where the case's device may still reach memory. The second row rejects a mark that
/// follows the notice's sentence alone, and the third a mark that a clean exit lifts or that
/// is written only where the close was no clean one.
#[test]
fn a_kill_withheld_for_the_case_s_output_leaves_the_host_held_however_the_case_ends() {
    const NOTICED: &str = "the case's output holds a custody notice";
    const UNREAD: &str = "the case's output cannot be read";
    for (label, read, clean) in [
        ("ending-withheld-dies", NOTICED, false),
        ("ending-withheld-unread", UNREAD, false),
        ("ending-withheld-clean", NOTICED, true),
    ] {
        let held = profile(
            r#"{"ready":"READY","kill":0}"#,
            r#"{"closes_on_sigterm":true,"grace":5}"#,
        );
        let bench = Bench::new(label, held);
        let lines = format!(
            "READY\nkestrike: the case's device may still reach memory; {NOTICE_END}\nkestrike: \
             SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none \
             of them proves the device contained\n"
        );
        bench.set("lines", &lines);
        bench.set("out", "");
        let root = bench.root();
        let written = if read == NOTICED {
            format!("/usr/bin/cat '{root}/lines' >&2\n")
        } else {
            let stdout = "artifacts/ci-7-1-hardware-host-pair-owner/the-case.stdout";
            format!("/usr/bin/mv '{root}/{stdout}' '{root}/moved'\necho READY >&2\n")
        };
        let then = if clean {
            format!(
                "trap 'exit 0' TERM\necho $$ > '{root}/leader'\n{written}while :; do \
                 /usr/bin/sleep 0.05; done\n"
            )
        } else {
            format!("echo $$ > '{root}/leader'\n{written}{}", waits(&bench))
        };
        bench.set("then", &then);
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let ran = run(&mut execution, &bench);
        ran.failed(&format!("the::case: kill withheld: {read}"));
        assert_eq!(ran.get("grace"), text("exited within grace"), "{label}");
        let (reaped, containment) = if clean {
            (Value::Integer(Integer::from(0_u64)), Value::Null)
        } else {
            let mut asked = crate::json::Object::new();
            asked.insert("acknowledged", Value::Bool(false));
            asked.insert("answer", text("no controller"));
            (negative(libc::SIGTERM), Value::Object(asked))
        };
        assert_eq!(ran.get("reaped"), reaped, "{label}");
        let mut found = ran.get("containment");
        if let Value::Object(found) = &mut found {
            found.remove("requested");
        }
        assert_eq!(found, containment, "{label}");
        // The lane judges no output it cannot read, and a clean close asks no containment.
        let unjudged = [
            "closed",
            "executed",
            "missing_witnesses",
            "summary",
            "witness_counts",
        ];
        let mut more = JUDGED.to_vec();
        if read == UNREAD {
            more.retain(|key| !unjudged.contains(key));
        }
        if !clean {
            more.extend(["containment", "stopped"]);
        }
        assert_eq!(ran.names(), keys(&more), "{label}");
        let custody = unproven_custody(&withheld_kill(read));
        let held = (leader(&bench), custody.as_str());
        held_for_the_device(&bench, execution, &ran, held, label);
    }
}

/// A ready case that ends inside its grace with no clean close, and whose containment no
/// controller acknowledges, leaves the host held by the device marker. The leader prints its
/// readiness line and ends by the close's SIGTERM, inside its grace of 5 s, and the controller
/// answers for another case with exit 0, which is no acknowledgement.
///
/// The case rejects a close that marks the host only where the leader outlives its grace: the
/// leader's end then leaves no marker and no row, and the role ends with the host free. It
/// rejects a release by any answer of a controller as well.
#[test]
fn a_ready_case_that_ends_inside_its_grace_with_no_clean_close_leaves_the_host_held() {
    let closing = profile(
        r#"{"ready":"READY","closing":"CLOSING"}"#,
        r#"{"closes_on_sigterm":true,"grace":5}"#,
    );
    let mut bench = Bench::new("ending-unclean", closing);
    bench.args.controller = Some(Text::from(r#"/bin/sh -c 'printf "contained other"'"#));
    bench.set("out", "");
    let then = format!(
        "echo $$ > '{}/leader'\necho READY\n{}",
        bench.root(),
        waits(&bench)
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    assert_eq!(ran.get("grace"), text("exited within grace"));
    assert_eq!(ran.get("reaped"), negative(libc::SIGTERM));
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the close asks containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(false)));
    assert_eq!(
        containment.get("answer"),
        Some(&text("exit 0: contained other"))
    );
    let more: &[&str] = &["containment", "stopped"];
    assert_eq!(ran.names(), keys(&[&JUDGED, more].concat()));
    let custody = unproven_custody(UNCLEAN);
    let held = (leader(&bench), custody.as_str());
    held_for_the_device(&bench, execution, &ran, held, "ending-unclean");
}

/// A ready case whose leader exits 0 inside its grace behind a census of its group that fails
/// is not shown to have closed cleanly. The lane reads the bench's built process table, where
/// a record that is no UTF-8 stands once the case is ready, so the census behind the exit is an
/// error. The close writes the device marker for an end with no clean close ahead of that
/// error's return and holds its row. The ending step's hold fails on the same record, so the
/// role halts with the device marker beside the group's, and the lane holds a row for the group
/// whose stop the hold did not prove.
///
/// The case rejects a close that returns the census's error ahead of the marker: the marker is
/// then the ending step's, laid at its refused hold behind the group's row, and its cause
/// names the hold's error and no end inside the grace.
#[test]
fn a_census_that_fails_behind_an_exit_0_inside_the_grace_leaves_the_host_held() {
    let closing = profile(
        r#"{"ready":"READY","closing":"CLOSING"}"#,
        r#"{"closes_on_sigterm":true,"grace":5}"#,
    );
    let bench = Bench::new("ending-unclean-census", closing);
    bench.set("out", "");
    let then = format!(
        "trap 'exit 0' TERM\necho $$ > '{}/leader'\necho READY\nwhile :; do /usr/bin/sleep 0.05; \
         done\n",
        bench.root()
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], &bench.place.proc);
    let record = bench.place.proc.join("1");
    let ran = closed_behind(&mut execution, &bench, || {
        fs::create_dir(&record).expect("the record's directory is made");
        fs::write(record.join("stat"), b"1 (init) \xff").expect("the record is written");
    });
    let group = leader(&bench);
    assert_eq!(ran.halt, Some(2), "{:?}", ran.failure);
    assert_eq!(ran.get("grace"), text("exited within grace"));
    assert_eq!(ran.entry.get("containment"), None);
    assert_eq!(ran.entry.get("stopped"), None);
    assert_eq!(ran.names(), keys(&["close_requested", "ready"]));
    assert_eq!(ran.kinds, ["start", "ready"]);
    assert_eq!(
        ran.held,
        [
            (0, Text::from(unproven_custody(UNCLEAN))),
            (group, Text::from(unproven_stop(&bench, group)))
        ]
    );
    assert_eq!(
        ran.markers,
        [format!("{group}.json"), format!("device-e1-{group}.json")]
    );
}

/// The row the lane holds for `group` where the ending step's hold fails on the record of
/// process 1 in the bench's built process table, which is no UTF-8.
fn unproven_stop(bench: &Bench, group: u32) -> String {
    format!(
        "unknown: the stop of process group {group} is not proven: {}/proc/1/stat is no UTF-8; \
         the group is left for an operator",
        bench.root()
    )
}

/// What the end of a role left: the case as `run` left it, the exit of the role's `finish`,
/// the lines `finish` wrote to standard output, the case's process group, which has ended,
/// whether the controller was asked, and the bench the role ran in, whose directory stands
/// while this value does.
pub(crate) struct Finished {
    pub(crate) ran: Ran,
    pub(crate) code: u8,
    pub(crate) said: String,
    pub(crate) group: u32,
    pub(crate) asked: bool,
    pub(crate) bench: Bench,
}

/// Which reads fail at the end of the role that [`refused_proof`] runs.
#[derive(Clone, Copy)]
pub(crate) struct Faults {
    /// The walk of the close's stop proof meets a directory at a record's name.
    pub(crate) close: bool,
    /// The walk of the ending step's hold meets a record that it cannot take: one that is no
    /// UTF-8, or, with `unread`, a directory at the record's name.
    pub(crate) hold: bool,
    /// The file that the device marker's write reads for the boot identity holds none.
    pub(crate) boot: bool,
    /// The hold's fault is a directory at the record's name, whose read fails with an error
    /// that is no absence, in the place of a record that is no UTF-8.
    pub(crate) unread: bool,
}

/// The sentence of a walk of the stop proof that meets a directory at the name of the record of
/// process 1 in the lane's table of the bench at `root`: the fault of the close's proof in
/// `refused_proof`.
pub(crate) fn unread_at_the_close(root: &str) -> String {
    format!("{root}/proc/1/stat cannot be read: Is a directory (os error 21)")
}

/// The sentence of a walk of the stop proof that meets a record of process 1 that is no UTF-8
/// in the table `held-table` of the bench at `root`: the fault of the ending step's hold in
/// `refused_proof`.
pub(crate) fn undecoded(root: &str) -> String {
    format!("{root}/held-table/1/stat is no UTF-8")
}

/// The sentence of a walk of the stop proof that meets a directory at the name of the record of
/// process 1 in the table `held-table` of the bench at `root`: the fault of the ending step's
/// hold in `refused_proof` with `unread`.
pub(crate) fn unread_at_the_hold(root: &str) -> String {
    format!("{root}/held-table/1/stat cannot be read: Is a directory (os error 21)")
}

/// The cause the device marker names where the close's own stop proof returned `error`.
pub(crate) fn unstopped(error: &str) -> String {
    format!("the close did not prove the stop of the case's process group: {error}")
}

/// The cause the device marker names where the ending step's hold returned `error` and no
/// written marker stood for the case.
fn unheld(error: &str) -> String {
    format!("the ending step did not prove the stop of the case's process group: {error}")
}

/// `refused_proof` runs a role to its end whose stop proof is refused at its close, at its
/// ending step or at both, as `faults` says. The lane reads the bench's built process table,
/// and the lane's custody, which makes the ending step's hold, reads a second built table,
/// `held-table`. The case declares no close on SIGTERM and reports no readiness, so its
/// close requests no grace. A helper thread waits for the group's marker, which the lane
/// writes behind the census of its start, so that no read of the start meets a planted fault.
/// It then binds a guard to the leader's identity, links the leader's entry of the kernel's
/// table into both built ones, so the leader's record reads, plants the faults and records a
/// lane signal, which stops the case: the stop comes behind the set-up on every run.
///
/// For the close's fault a directory stands at the name of the record of process 1, which is
/// no member of the case's group, in the lane's table from the start: the walk of the close's
/// stop proof fails on it, the close returns that error, records neither `stopped` nor
/// `containment`, and the controller, which would write the file `asked` and acknowledge, is
/// not started. With no fault of the close the proof passes and the controller is asked; it
/// then answers for another case, which acknowledges nothing, so the group stands for the
/// ending step. For the hold's fault the thread plants a record of process 1 that is no UTF-8
/// in the second table, or with `unread` a directory at that record's name: the ending step's
/// hold fails on it and the step returns its error.
/// With no fault of the hold the step holds the stopped group and passes. For the boot's
/// fault the boot path of the lane's marks names a file that holds no boot identity, so no
/// device marker can be written, while the group's marker, which reads another path, can.
///
/// `refused_proof` then ends the role through `finish` with the halt the case gave, and ends
/// the case's group where the role's end left it. It requires nothing of what the role left:
/// each case that calls it does.
pub(crate) fn refused_proof(label: &str, faults: Faults) -> Finished {
    let mut bench = Bench::new(label, profile("{}", "{}"));
    let asked = bench.at("asked");
    let answer = if faults.close { "the::case" } else { "other" };
    let contains = format!(
        r#"/bin/sh -c 'echo asked > "$0"; printf "contained {answer}"' '{}'"#,
        asked.display()
    );
    bench.args.controller = Some(Text::from(contains));
    bench.set("out", "");
    bench.set("then", &waits(&bench));
    bench.set("no-identity", "no identity\n");
    if faults.close {
        fs::create_dir_all(bench.place.proc.join("1/stat")).expect("the directory is made");
    }
    let held_table = bench.at("held-table");
    fs::create_dir(&held_table).expect("the second table is made");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], &bench.place.proc);
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.custody = Custody::new(
        &lane.directory,
        &held_table,
        &lane.boot,
        lane.marks.episode.clone(),
        lane.marks.profile.clone(),
        lane.marks.role.clone(),
    );
    if faults.boot {
        lane.marks.boot = bench.at("no-identity");
    }
    let (place, tables) = (&bench.place, [&bench.place.proc, &held_table]);
    let interrupt = &bench.interrupt;
    let (ran, group) = thread::scope(|scope| {
        let set = scope.spawn(move || {
            until("the lane marks the case's group", || {
                group_marker(&place.markers()).is_some()
            });
            let group = group_marker(&place.markers()).expect("the group's marker stands");
            for table in tables {
                std::os::unix::fs::symlink(format!("/proc/{group}"), table.join(group.to_string()))
                    .expect("the leader's entry is linked");
            }
            if faults.hold {
                let record = tables[1].join("1");
                fs::create_dir(&record).expect("the record's directory is made");
                if faults.unread {
                    fs::create_dir(record.join("stat"))
                        .expect("a directory takes the record's name");
                } else {
                    fs::write(record.join("stat"), b"1 (init) \xff")
                        .expect("the record is written");
                }
            }
            interrupt.record(libc::SIGTERM);
            group
        });
        let ran = run(&mut execution, &bench);
        (ran, set.join().expect("the set-up ends"))
    });
    // The thread that alone waits for the case binds the guard, behind the run.
    let bound = Group::late(group, &stand_in(&bench));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let halt = ran
        .halt
        .map_or(Ok(UNCREDITED), |code| Err(Ending::Halt(code)));
    let code = execution.finish(halt, &mut out, &mut err);
    drop(bound);
    Finished {
        ran,
        code: code.expect("the role's lines are written"),
        said: String::from_utf8(out).expect("the role's lines are UTF-8"),
        group,
        asked: asked.exists(),
        bench,
    }
}

/// `unwritten_at_a_clean_close` runs a role to its end whose kill the watch withheld for a
/// custody notice and whose device marker could not be written at the close's start. The
/// role's kill point stands at its readiness and its case closes on SIGTERM with a grace of
/// 5 s. The boot path of the lane's marks names the file `identity`, which holds no boot
/// identity while the close's start writes the marker, ahead of SIGTERM. On the SIGTERM the
/// leader writes the boot identity to that file and exits 0 with an empty group, so the close
/// reads clean and the file reads from then on. The ending step reaps the leader and passes.
/// `unwritten_at_a_clean_close` then ends the role through `finish`.
pub(crate) fn unwritten_at_a_clean_close(label: &str) -> Finished {
    let held = profile(
        r#"{"ready":"READY","kill":0}"#,
        r#"{"closes_on_sigterm":true,"grace":5}"#,
    );
    let bench = Bench::new(label, held);
    let lines = format!(
        "READY\nkestrike: the case's device may still reach memory; {NOTICE_END}\nkestrike: \
         SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of \
         them proves the device contained\n"
    );
    bench.set("lines", &lines);
    bench.set("out", "");
    bench.set("identity", "no identity\n");
    let root = bench.root();
    let then = format!(
        "trap 'echo {BOOT} > \"{root}/identity\"; exit 0' TERM\necho $$ > '{root}/leader'\n\
         /usr/bin/cat '{root}/lines' >&2\nwhile :; do /usr/bin/sleep 0.05; done\n"
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.marks.boot = bench.at("identity");
    let ran = run(&mut execution, &bench);
    let group = leader(&bench);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    Finished {
        ran,
        code: code.expect("the role's lines are written"),
        said: String::from_utf8(out).expect("the role's lines are UTF-8"),
        group,
        asked: false,
        bench,
    }
}

/// The verdict line and the custody lines that `finish` writes for a role that is not
/// credited for `failure` and holds the rows `rows`.
fn lines(failure: &str, rows: &[&str]) -> String {
    let mut lines = format!("host-pair/owner: not credited: {failure}\n");
    for row in rows {
        lines.push_str(&format!(
            "custody {row}; contain it before releasing its memory\n"
        ));
    }
    lines
}

/// The row the lane holds for `group` where the ending step's hold returned `error`.
fn unproven_group(group: u32, error: &str) -> String {
    format!(
        "unknown: the stop of process group {group} is not proven: {error}; the group is left \
         for an operator"
    )
}

/// The keys that the entry of a ready case holds beside those of [`keys`] where the lane
/// closed it behind SIGTERM, reaped its leader and judged its output.
const JUDGED: [&str; 11] = [
    "close_requested",
    "closed",
    "end",
    "executed",
    "exit",
    "mappings_after",
    "missing_witnesses",
    "ready",
    "reaped",
    "summary",
    "witness_counts",
];

/// The keys of the entry of a case that the lane closed: those that every such entry holds,
/// with `more` among them, in their order.
fn keys(more: &[&str]) -> Vec<String> {
    let every = [
        "command",
        "expected",
        "grace",
        "id",
        "ignored",
        "inputs",
        "listed",
        "mappings",
        "registry_cause",
        "restoration",
        "seconds",
        "start",
        "stop",
    ];
    let mut keys: Vec<String> = every.iter().chain(more).map(ToString::to_string).collect();
    keys.sort();
    keys
}

/// A role whose stop proof is refused at the close and again at the ending step's hold has
/// not shown its group stopped, so what the group holds is not known. The close lays the
/// device marker at its refused proof, with a cause that names the close's error, and holds
/// its row under group 0; the ending step's hold holds a row for the group that names the
/// hold's error and writes the marker no second time, since a written one stands. The role
/// ends with exit 4, the status of a held host. The role's first failure is the close's
/// error, and `finish` prints it in the verdict line ahead of the two custody lines. The
/// close recorded neither `stopped` nor `containment`, and no controller was asked.
///
/// The case rejects an ending step that returns the hold's error with no row: the role then
/// exits 2 with the group's marker standing, and a sweep takes that exit for a host on which
/// it may start its next role. It rejects a group's row that names the close's error, a
/// second device row for the hold's error, and a marker whose cause names the hold's error in
/// the place of the close's.
#[test]
fn a_stop_proof_refused_at_the_close_and_at_the_hold_ends_the_role_held_with_its_error_printed() {
    let faults = Faults {
        close: true,
        hold: true,
        boot: false,
        unread: false,
    };
    let ended = refused_proof("ending-proof-refused", faults);
    let custody = unproven_group(ended.group, &undecoded(ended.bench.root()));
    let device = unproven_custody(&unstopped(&unread_at_the_close(ended.bench.root())));
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.failure.as_deref(),
        Some(unread_at_the_close(ended.bench.root()).as_str())
    );
    assert_eq!(ended.ran.get("stop"), text("lane signal 15"));
    assert_eq!(ended.ran.names(), keys(&[]));
    assert_eq!(ended.ran.kinds, ["start"]);
    assert!(!ended.asked, "no controller is asked");
    assert_eq!(
        ended.ran.markers,
        [
            format!("{}.json", ended.group),
            format!("device-e1-{}.json", ended.group)
        ]
    );
    assert_eq!(ended.code, 4);
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(device.as_str())),
            (ended.group, Text::from(custody.as_str()))
        ]
    );
    assert_eq!(
        ended.said,
        lines(
            &unread_at_the_close(ended.bench.root()),
            &[&device, &custody]
        )
    );
}

/// A role whose stop proof is refused at the close, with no grace requested, and whose
/// ending step then holds the stopped group and passes has not shown the stop of the case's
/// device functions: the close recorded no `stopped` of its own and asked no controller. The
/// close lays the device marker at its refused proof and holds its row under group 0, beside
/// the row of the group that the ending step holds. The role ends with exit 4, and the
/// marker stands beside the group's.
///
/// The case rejects a close that returns its proof's error with no marker where no grace was
/// requested: the group's marker is then the only one, and it goes with the group.
#[test]
fn a_stop_proof_refused_at_the_close_alone_leaves_the_host_held_for_the_device() {
    let faults = Faults {
        close: true,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = refused_proof("ending-close-refused", faults);
    let device = unproven_custody(&unstopped(&unread_at_the_close(ended.bench.root())));
    let stopped = format!(
        "held: process group {} stopped until an operator contains it",
        ended.group
    );
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.failure.as_deref(),
        Some(unread_at_the_close(ended.bench.root()).as_str())
    );
    assert_eq!(ended.ran.names(), keys(&["custody", "stopped"]));
    assert_eq!(
        ended.ran.get("stopped"),
        text("every member stopped before custody was reported")
    );
    assert_eq!(ended.ran.kinds, ["start"]);
    assert!(!ended.asked, "no controller is asked");
    assert_eq!(
        ended.ran.markers,
        [
            format!("{}.json", ended.group),
            format!("device-e1-{}.json", ended.group)
        ]
    );
    assert_eq!(ended.code, 4);
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(device.as_str())),
            (ended.group, Text::from(stopped.as_str()))
        ]
    );
    assert_eq!(
        ended.said,
        lines(
            &unread_at_the_close(ended.bench.root()),
            &[&device, &stopped]
        )
    );
}

/// A role whose close proved the group stopped, with no grace requested and no containment
/// acknowledged, and whose ending step's hold is then refused has left no device marker at
/// its close. The hold holds a row for the group that names its error and lays the device
/// marker, whose cause names that error as well, with its row under group 0. The role ends
/// with exit 4, and its first failure is the hold's error. The hold is refused by a record
/// that is no UTF-8 in one row, and in the other by a record that cannot be read, a directory
/// at its name, whose error names the record's path.
///
/// The case rejects a hold that lays the device marker only where one was attempted before:
/// the role then ends with the group's marker and a row alone, and the marker goes with the
/// group. It rejects a hold that returns its error ahead of its row as well: the role then
/// ends with exit 2, the status of a fault, while the custody of its group is not settled.
#[test]
fn a_stop_proof_refused_at_the_hold_alone_leaves_the_host_held_for_the_device() {
    for unread in [false, true] {
        let faults = Faults {
            close: false,
            hold: true,
            boot: false,
            unread,
        };
        let ended = refused_proof("ending-hold-refused", faults);
        let hold = if unread {
            unread_at_the_hold(ended.bench.root())
        } else {
            undecoded(ended.bench.root())
        };
        let custody = unproven_group(ended.group, &hold);
        let device = unproven_custody(&unheld(&hold));
        assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
        assert_eq!(ended.ran.failure.as_deref(), Some(hold.as_str()));
        assert_eq!(ended.ran.names(), keys(&["containment", "stopped"]));
        assert_eq!(
            ended.ran.get("stopped"),
            text("every member stopped before the controller was asked")
        );
        assert_eq!(ended.ran.kinds, ["start"]);
        assert!(ended.asked, "the controller is asked behind the proof");
        assert_eq!(
            ended.ran.markers,
            [
                format!("{}.json", ended.group),
                format!("device-e1-{}.json", ended.group)
            ]
        );
        assert_eq!(ended.code, 4, "{hold}");
        assert_eq!(
            ended.ran.held,
            [
                (ended.group, Text::from(custody.as_str())),
                (0, Text::from(device.as_str()))
            ]
        );
        assert_eq!(ended.said, lines(&hold, &[&custody, &device]));
    }
}

/// The stop proof is refused at the close and at the ending step's hold, and the device
/// marker cannot be written at either: the boot path of the lane's marks names a file that
/// holds no boot identity. The close's error is the first fault, and the role's verdict line
/// names it. The failed write stands on a custody line of its own: one row under group 0,
/// the row of the write that the ending step made once more at its end, in the place of the
/// first, with the cause of the close's error and the instruction to take the host
/// offline. No device marker stands.
///
/// The case rejects a lane that records the failure of the marker's write ahead of the error
/// of the close that the marker was laid for: the verdict line then names the write, and the
/// fault that left the stop unproven stands nowhere in the role's lines. It rejects a row
/// for each attempt of the write as well.
#[test]
fn a_refused_close_is_the_role_s_failure_ahead_of_its_marker_s_failed_write() {
    let faults = Faults {
        close: true,
        hold: true,
        boot: true,
        unread: false,
    };
    let ended = refused_proof("ending-proof-refused-unmarked", faults);
    let root = ended.bench.root();
    let custody = unproven_group(ended.group, &undecoded(root));
    let offline = format!(
        "{}; its marker could not be written under {root}/custody (the boot identity at \
         {root}/no-identity is unreadable, so no custody marker can be written), so take this \
         host offline",
        unproven_custody(&unstopped(&unread_at_the_close(ended.bench.root())))
    );
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.failure.as_deref(),
        Some(unread_at_the_close(ended.bench.root()).as_str())
    );
    assert_eq!(ended.ran.markers, [format!("{}.json", ended.group)]);
    assert_eq!(ended.code, 4);
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(offline.as_str())),
            (ended.group, Text::from(custody.as_str()))
        ]
    );
    assert_eq!(
        ended.said,
        lines(
            &unread_at_the_close(ended.bench.root()),
            &[&offline, &custody]
        )
    );
}

/// The watch withholds the kill of a case for its custody notice, the close's write of the
/// device marker at its start fails, the close then reads clean and the ending step passes,
/// as `unwritten_at_a_clean_close` runs it. The boot identity reads from the leader's exit
/// on, and the ending step writes the marker once more though it passes: the marker names
/// the withheld kill, its row takes the place of the row of the write that failed, and the
/// reading a sweep makes of the directory holds the host by it. The role ends with exit 4.
///
/// The case rejects an ending step that writes an outstanding marker only where it fails or
/// holds the group: the role then ends with the row of the write that failed and no file,
/// and nothing holds the next sweep of the boot.
#[test]
fn a_passing_ending_step_writes_a_withheld_kill_s_marker_whose_first_write_failed() {
    let ended = unwritten_at_a_clean_close("ending-withheld-unwritten");
    let read = "the case's output holds a custody notice";
    let withheld = format!("the::case: kill withheld: {read}");
    let custody = unproven_custody(&withheld_kill(read));
    let name = format!("device-e1-{}.json", ended.group);
    ended.ran.failed(&withheld);
    assert_eq!(ended.ran.get("grace"), text("exited within grace"));
    assert_eq!(
        ended.ran.get("reaped"),
        Value::Integer(Integer::from(0_u64))
    );
    assert_eq!(ended.ran.entry.get("containment"), None);
    assert_eq!(ended.ran.held, [(0, Text::from(custody.as_str()))]);
    assert_eq!(ended.ran.markers, [name.as_str()]);
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove \
         {}/custody/{name} once the case's device functions are shown stopped or the host is \
         contained",
        ended.bench.root()
    );
    let held = held_custody(
        &ended.bench.place.custody,
        Path::new("/proc"),
        &ended.bench.at("identity"),
    );
    let held = held.expect("the custody directory reads");
    let held: Vec<String> = held.iter().map(ToString::to_string).collect();
    assert_eq!(held, [line]);
    assert_eq!(ended.code, 4);
    assert_eq!(ended.said, lines(&withheld, &[&custody]));
}
