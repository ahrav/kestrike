//! These tests use the case module's `Bench` to check how `run_case` records each ending in the
//! entry, the custody directory and the observer log.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::thread;

use super::super::case::tests::{Bench, Ran, locked, log, opened_twice, profile, run, waits};
use super::super::kill::tests::{Cue, Group, adopting, alone, answered, fifo, until, writer};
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
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
}

/// A helper thread writes the boot identity to the FIFO for the start sentinel and again for the
/// kill marker after the group marker appears. Before the second write, the thread garbles the log
/// so appending `killed` fails after SIGKILL.
#[test]
fn a_kill_whose_event_the_log_refuses_ends_the_role_as_a_fault_with_the_group_s_marker_left() {
    const NAME: &str =
        "a_kill_whose_event_the_log_refuses_ends_the_role_as_a_fault_with_the_group_s_marker_left";
    if !alone(module_path!(), NAME) {
        return;
    }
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
            // Each answer stays until the lane's read has taken it (`answered`). The start
            // reads the identity twice: for the write of its fence, and for its reading of
            // the custody directory straight ahead of the spawn. The second answer waits for
            // the fence, so the reader that its writer meets is the second read's: the first
            // read is closed by then.
            answered(writer(&boot), line.as_bytes());
            until("the lane writes its fence", || {
                place
                    .markers()
                    .iter()
                    .any(|name| name.starts_with("starting-"))
            });
            answered(writer(&boot), line.as_bytes());
            until("the lane marks the case's group", || {
                group_marker(&place.markers()).is_some()
            });
            let kill = writer(&boot);
            garbled(&log);
            answered(kill, line.as_bytes());
            // The ending step reads the kill marker back ahead of passing the fence's hold on
            // to it, and that reading takes the boot identity once more, behind the marker's
            // write.
            until("the lane writes the kill marker", || {
                place.markers().iter().any(|name| name == "killed-e1.json")
            });
            answered(writer(&boot), line.as_bytes());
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

/// The watch withholds the case's kill for a custody notice, and the case then outlives the
/// grace of the close, with no controller to contain it: two causes, of which the first one
/// left stands. The fence names the withheld kill and holds no `release`, so the reading a
/// sweep makes of the custody directory gives the condition of the start's file for its
/// removal, and the lane holds the stopped group beside it under the text of the timeout.
/// The release by a shown stop of the device functions is that of the file whose cause is
/// the timeout, which [`device_line`] reads.
///
/// The case rejects a lane that gives that release to each file it leaves, and one that
/// gives it to each case that outlived its grace, whatever cause stands first in the file.
#[test]
fn a_kill_withheld_ahead_of_a_grace_that_the_case_outlives_leaves_the_first_cause_and_no_release_by_a_shown_stop()
 {
    let read = "the case's output holds a custody notice";
    let held = profile(
        r#"{"ready":"READY","kill":0}"#,
        r#"{"closes_on_sigterm":true,"grace":0.2}"#,
    );
    let bench = Bench::new("ending-withheld-outlives", held);
    let lines = format!(
        "READY\nkestrike: the case's device may still reach memory; {NOTICE_END}\nkestrike: \
         SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of \
         them proves the device contained\n"
    );
    bench.set("lines", &lines);
    bench.set("out", "");
    let root = bench.root();
    let then = format!(
        "trap '' TERM\necho $$ > '{root}/leader'\n/usr/bin/cat '{root}/lines' >&2\n{}",
        waits(&bench)
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    let group = leader(&bench);
    drop(Group::late(group, &stand_in(&bench)));
    ran.failed(&format!("the::case: kill withheld: {read}"));
    assert_eq!(ran.get("grace"), text("alive after grace"));
    assert_eq!(ran.get("device_stop"), text(UNPROVEN));
    let custody = unproven_custody(&withheld_kill(read));
    let stopped =
        format!("held: process group {group} stopped until an operator contains it; {UNPROVEN}");
    assert_eq!(
        ran.held,
        [
            (0, Text::from(custody.as_str())),
            (group, Text::from(stopped))
        ]
    );
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
    assert_eq!(fence_member(&bench, "custody"), Some(text(&custody)));
    assert_eq!(
        fence_member(&bench, "release"),
        None,
        "the release by a shown stop is the timeout's alone"
    );
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove {root}/custody/{} \
         once its case is contained",
        fence()
    );
    assert_eq!(holding(&bench), [line]);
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
    let [(0, fence_row), (group, _)] = ran.held.as_slice() else {
        panic!(
            "the lane holds the host and the running group: {:?}",
            ran.held
        );
    };
    // No close was attempted for a case whose supervision failed, and the ending step holds
    // its group, so the fence stays.
    assert_eq!(
        fence_row.to_string(),
        unproven_custody("the ending step holds the case's process group")
    );
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
}

/// The sentence a ready case that outlived its grace behind SIGTERM leaves in its entry as
/// `device_stop`, for an entry that names no mappings file.
const UNPROVEN: &str = "the stop of the case's device functions is unproven: the ready case outlived \
                        its grace behind SIGTERM; no mappings file names its port";

/// `device_custody` is the custody text of the lane's fence where it stays for a ready case
/// that outlived its grace, and of its row: it holds a host for the unproven device stop of a
/// case whose process group it does not name.
fn device_custody() -> String {
    format!("unknown: {UNPROVEN}; the host is left for an operator")
}

/// The end of the row of a fence whose cause the ending step could not write into the file.
const OFFLINE: &str =
    "; this cause could not be written into the case's fence, so take this host offline";

/// The name of the lane's fence in a case of this process: the sentinel of the start.
pub(crate) fn fence() -> String {
    format!("starting-{}.json", std::process::id())
}

/// The condition that a reading of the custody directory names for the removal of a fence
/// that stays with the custody text `custody`: the release by a shown stop of the device
/// functions where the cause is the grace that a ready case outlived, as the marker of that
/// timeout named it before the fence, and the condition of the start's file for every other
/// cause.
pub(crate) fn removal(custody: &str) -> &'static str {
    if custody.contains("the ready case outlived its grace behind SIGTERM") {
        "the case's device functions are shown stopped or the host is contained"
    } else {
        "its case is contained"
    }
}

/// `device_line` is the line by which `held_custody` reports the fence of a ready case that
/// outlived its grace: the custody text, the fence's path and its release text.
fn device_line(bench: &Bench) -> String {
    format!(
        "an unknown group of host-pair/owner (episode e1): {}; remove {}/custody/{} once the \
         case's device functions are shown stopped or the host is contained",
        device_custody(),
        bench.root(),
        fence()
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
/// the fence and its row under group 0.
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
    assert_eq!(ran.get("grace"), text("alive after grace"));
    assert_eq!(ran.held, [(0, Text::from(device_custody()))]);
    assert_eq!(ran.markers, [fence()]);
    assert_eq!(holding(&bench), [device_line(&bench)]);
}

/// With no controller the lane holds the stopped group, whose row stands behind the fence's,
/// and `run` ends that group as it returns. The next reading of the custody directory
/// drops the group's marker and still holds the host by the fence.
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
    let device = fence();
    assert_eq!(holding(&bench), [device_line(&bench)]);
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
/// removes the fence and holds no row for it, and the group it killed leaves none.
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

/// The boot identity that the lane writes its fence under cannot be read from the case's
/// readiness on, so the ending step cannot write the cause into the fence it leaves for a ready
/// case that outlived its grace. That write is words alone. The fence stands with the words of
/// the start, the row under group 0 reads as it does where the write passes and ends with the
/// instruction to take the host offline, and the role's first failure stays the sentence of the
/// signal that stopped the
/// case. The role's end exits 4 and names the file on its error stream. With no controller the
/// lane holds the stopped group beside the fence.
///
/// The case rejects a lane whose hold of the host rests on a write at the close: with the
/// writer failing no file stands. It
/// rejects a lane that fails the role for the cause's write as well: the verdict line then
/// names that write in the place of the fault that stopped the case. And it rejects a row
/// that says nothing of the write that failed.
#[test]
fn a_cause_that_cannot_be_written_fails_nothing_and_leaves_the_fence_of_the_start() {
    let bench = outliving("ending-device-unmarked");
    bench.set("fence-boot", &format!("{BOOT}\n"));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.boot = bench.at("fence-boot");
    let unread = bench.at("fence-boot");
    let ran = closed_behind(&mut execution, &bench, || {
        fs::write(&unread, "no identity\n").expect("the boot identity is taken away");
    });
    let group = leader(&bench);
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    let stopped =
        format!("held: process group {group} stopped until an operator contains it; {UNPROVEN}");
    assert_eq!(
        ran.held,
        [
            (0, Text::from(device_custody() + OFFLINE)),
            (group, Text::from(stopped))
        ]
    );
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
    assert_eq!(
        fence_custody(&bench),
        text("unknown: the::case was starting when its supervisor ended"),
        "the fence keeps the words of the start"
    );
    assert_eq!(
        fence_member(&bench, "release"),
        None,
        "a file whose cause was never written offers no release by a shown stop"
    );
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): unknown: the::case was starting when \
         its supervisor ended; remove {}/custody/{} once its case is contained",
        bench.root(),
        fence()
    );
    assert_eq!(holding(&bench), [line]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    assert_eq!(code.expect("the role's lines are written"), 4);
    let unwritten = format!(
        "the cause for which the::case leaves the host held could not be written into {} under \
         {root}/custody: the boot identity at {root}/fence-boot is unreadable, so no custody \
         marker can be written\n",
        fence(),
        root = bench.root()
    );
    let err = String::from_utf8(err).expect("the error stream is UTF-8");
    // The error stream holds the receipt's line and that one line, once.
    let noted: Vec<&str> = err.split_inclusive('\n').collect();
    let [receipt, cause] = noted.as_slice() else {
        panic!("the error stream holds two lines: {err}");
    };
    assert!(receipt.starts_with("receipt: "), "{err}");
    assert_eq!(*cause, unwritten, "{err}");
}

/// The `custody` that the fence in the bench's custody directory holds.
fn fence_custody(bench: &Bench) -> Value {
    fence_member(bench, "custody").unwrap_or(Value::Null)
}

/// The member `name` of the fence in the bench's custody directory, or none where the fence
/// holds no such member.
fn fence_member(bench: &Bench, name: &str) -> Option<Value> {
    let fence = fs::read_to_string(bench.place.custody.join(fence())).expect("the fence reads");
    let Value::Object(fence) = crate::json::parse(&fence).expect("the fence is JSON") else {
        panic!("the fence is an object: {fence}");
    };
    fence.get(name).cloned()
}

/// The lane reads the bench's built process table, where a record that is no UTF-8 stands once
/// the case is ready. The stop proof behind the grace fails on that record, so the close returns
/// an error and the ending step's hold another, and the role halts. The fence stands
/// beside the group's marker, with its row, and the lane holds a row for the group as well, whose stop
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
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
}

/// The controller puts a directory that holds an entry at the name of the fence and then
/// answers `contained the::case` with exit 0, so the lane's removal of the fence behind that
/// acknowledgement fails, whatever the lane's privileges, and the entry stands. The lane holds
/// a row under group 0 that names the fence and says that it could not be removed: the role
/// ends with exit 4 and a custody line of it, and the reading a sweep makes of the directory
/// holds the host by the same entry.
///
/// The case rejects an ending step that takes its removal of the fence for made whatever the
/// removal returned: the role then ends with no custody line, and the entry it left holds the
/// next sweep with nothing in the role's lines that names it.
#[test]
fn an_acknowledged_containment_whose_removal_of_the_fence_fails_holds_a_row_that_names_it() {
    let mut bench = outliving("ending-device-kept");
    let contains = format!(
        r#"/bin/sh -c 'rm "$0" && mkdir "$0" && : > "$0/kept"; printf "contained the::case"' '{}/{}'"#,
        bench.place.custody.display(),
        fence()
    );
    bench.args.controller = Some(Text::from(contains));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    let Value::Object(containment) = ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ran.entry);
    };
    assert_eq!(containment.get("acknowledged"), Some(&Value::Bool(true)));
    ran.failed("the::case stopped by lane signal 15; its output is cut off");
    let name = fence();
    let kept = format!(
        "unknown: the fence of the::case, {name}, could not be removed behind an end that lifts \
         it; the host is left for an operator"
    );
    assert_eq!(ran.held, [(0, Text::from(kept.as_str()))]);
    assert_eq!(ran.markers, [name.as_str()]);
    assert!(
        bench.place.custody.join(&name).join("kept").exists(),
        "the entry that the controller put at the fence's name stands"
    );
    let unreadable = format!("{}/custody/{name} (unreadable)", bench.root());
    assert_eq!(holding(&bench), [unreadable]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    assert_eq!(code.expect("the role's lines are written"), 4);
    let said = String::from_utf8(out).expect("the role's lines are UTF-8");
    let line = format!("custody {kept}; contain it before releasing its memory\n");
    assert!(said.ends_with(&line), "{said}");
}

/// The leader of a ready case outlives its grace and is stopped with its group. The controller
/// then lets the group run on and gives the leader its cue, on which the leader exits 0, waits
/// until the leader reads as a zombie and answers for another case. So the leader exits 0 with
/// an empty group behind its grace, and no controller acknowledges its containment: the ending
/// step reaps the leader and leaves the fence, which stands alone with its row under group 0.
///
/// The case rejects a lane that lifts the fence where the leader of a case that outlived its
/// grace has exited 0 with an empty group by the ending step.
#[test]
fn a_fence_outlasts_a_leader_that_exits_0_behind_its_grace() {
    let mut bench = outliving("ending-device-late-exit");
    let cues = format!(
        r#"/bin/sh -c 'read -r leader < "$0/leader"; kill -s CONT -- "-$leader"; echo go > "$0/cue"; until read -r stat < "/proc/$leader/stat" && case "$stat" in *") Z "*) true;; *) false;; esac; do :; done; printf "contained other"' '{}'"#,
        bench.root()
    );
    bench.args.controller = Some(Text::from(cues));
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = closed(&mut execution, &bench);
    assert_eq!(ran.get("grace"), text("alive after grace"));
    assert_eq!(ran.get("reaped"), Value::Integer(Integer::from(0_u64)));
    assert_eq!(ran.held, [(0, Text::from(device_custody()))]);
    assert_eq!(ran.markers, [fence()]);
    assert_eq!(holding(&bench), [device_line(&bench)]);
}

/// The custody text of a fence that stays for an unproven device stop whose cause is `why`, for
/// an entry that names no mappings file.
fn unproven_custody(why: &str) -> String {
    format!(
        "unknown: the stop of the case's device functions is unproven: {why}; no mappings file \
         names its port; the host is left for an operator"
    )
}

/// The cause the fence names for a case whose kill the watch withheld at its kill point
/// for what it `read` of the case's output.
fn withheld_kill(read: &str) -> String {
    format!("the case's kill was withheld at its kill point: {read}")
}

/// The cause the fence names for a ready case that ended inside its grace with no clean
/// close.
const UNCLEAN: &str = "the ready case ended inside its grace behind SIGTERM with no clean close";

/// `held_for_the_device` requires what the end of a case leaves where the stop of its device
/// functions is unproven and no containment was acknowledged. The fence stands alone in the
/// custody directory, so the end of the case's group lifted it with nothing: it
/// names no group, and holds the case and `custody`. The lane holds one row, under group 0,
/// with that text, and the reading a sweep makes of the directory holds the host by the fence.
/// The entry holds neither `device_stop` nor `killed`, the log holds the events `start`,
/// `ready` and `exit` and no other, and no
/// kill marker stands. The role's end then exits 4, the status of a held host, whatever code
/// its cases gave it. `row` names the case's row in each failure.
fn held_for_the_device(
    bench: &Bench,
    execution: Execution<'_>,
    ran: &Ran,
    custody: &str,
    row: &str,
) {
    let name = fence();
    assert_eq!(ran.held, [(0, Text::from(custody))], "{row}");
    assert_eq!(ran.markers, [name.as_str()], "{row}");
    let marker = fs::read_to_string(bench.place.custody.join(&name)).expect("the marker reads");
    let Value::Object(marker) = crate::json::parse(&marker).expect("the marker is JSON") else {
        panic!("the marker is an object: {marker}");
    };
    assert_eq!(marker.get("pgid"), Some(&Value::Null));
    assert_eq!(marker.get("case"), Some(&text("the::case")));
    assert_eq!(marker.get("custody"), Some(&text(custody)));
    assert_eq!(
        marker.get("release"),
        None,
        "{row}: the release by a shown stop is the timeout's alone"
    );
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {custody}; remove \
         {}/custody/{name} once {}",
        bench.root(),
        removal(custody)
    );
    assert_eq!(holding(bench), [line]);
    assert_eq!(ran.entry.get("device_stop"), None, "{row}");
    assert_eq!(ran.entry.get("killed"), None, "{row}");
    assert_eq!(ran.kinds, ["start", "ready", "exit"], "{row}");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    assert_eq!(code.expect("the role's lines are written"), 4, "{row}");
}

/// A kill that the watch withheld for the case's output leaves the host held by the fence,
/// whatever then ends the case, with no controller to contain it. Each row's role has
/// its kill point at its readiness and its case closes on SIGTERM with a grace of 5 s. In the
/// first row the leader writes the readiness line and a custody notice to standard error in
/// one write and ends by the close's SIGTERM, inside its grace. In the second the leader moves
/// the file of its standard output away ahead of its readiness line, so the watch cannot read
/// its output, and ends by the SIGTERM as well. In the third the leader writes the notice and
/// exits 0 on the SIGTERM with an empty group, a clean close inside its grace.
///
/// The case rejects a lane that holds the host only where the leader outlives its grace: each
/// row then ends with no fence and no row, the role ends with the host free, and the next
/// sweep starts on a host where the case's device may still reach memory. The second row rejects a hold that
/// follows the notice's sentence alone, and the third a hold that a clean exit lifts or that
/// stands only where the close was no clean one.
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
        held_for_the_device(&bench, execution, &ran, &custody, label);
    }
}

/// A ready case that ends inside its grace with no clean close, and whose containment no
/// controller acknowledges, leaves the host held by the fence. The leader prints its
/// readiness line and ends by the close's SIGTERM, inside its grace of 5 s, and the controller
/// answers for another case with exit 0, which is no acknowledgement.
///
/// The case rejects a lane that holds the host only where the leader outlives its grace: the
/// leader's end then leaves no fence and no row, and the role ends with the host free. It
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
    held_for_the_device(&bench, execution, &ran, &custody, "ending-unclean");
}

/// A ready case whose leader exits 0 inside its grace behind a census of its group that fails
/// is not shown to have closed cleanly. The lane reads the bench's built process table, where
/// a record that is no UTF-8 stands once the case is ready, so the census behind the exit is an
/// error. The close leaves the cause of an end with no clean close ahead of that
/// error's return. The ending step's hold fails on the same record, so the
/// role halts with the fence beside the group's marker, with its row, and the lane holds a row for the group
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
    assert_eq!(ran.markers, [format!("{group}.json"), fence()]);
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
    /// What `finish` wrote to the error stream.
    pub(crate) noted: String,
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
    /// The boot identity that the lane writes its fence under cannot be read from the set-up
    /// on, so the ending step cannot write a cause into the fence it leaves.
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

/// The cause the fence names where the containment at the close returned `error`.
pub(crate) fn unstopped(error: &str) -> String {
    format!("the containment of the case's process group ended with an error: {error}")
}

/// The cause the fence names where no controller acknowledged the case's containment.
pub(crate) const UNACKNOWLEDGED: &str = "no controller acknowledged the case's containment";

/// How the case of the role that [`ended_role`] runs is stopped and what its containment
/// meets, beside the faults of its reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Road {
    /// A lane signal stops the case behind the set-up. A controller is named: the close does
    /// not ask it where its proof is refused, and it answers for another case otherwise.
    Signal,
    /// The case's own deadline of 5 s stops it, and no lane signal is recorded.
    Deadline,
    /// A lane signal stops the case, and the lane's table holds a member of the case's group
    /// that reads as running at every walk, so the close's stop proof runs to its limit with
    /// that member listed and asks no controller.
    Runners,
    /// A lane signal stops the case, and no controller is named.
    Uncontrolled,
}

/// The cause the fence names where the stop proof of a containment ran to its limit with
/// members of the group still running.
pub(crate) const RUNNING: &str =
    "members of the case's process group still ran at the limit of its stop proof";

/// `refused_proof` runs a role to its end as [`ended_role`] does, with a lane signal as the
/// case's stop.
pub(crate) fn refused_proof(label: &str, faults: Faults) -> Finished {
    ended_role(label, faults, Road::Signal)
}

/// `ended_role` runs a role to its end whose stop proof is refused at its close, at its
/// ending step or at both, as `faults` says, on the road `road`. The lane reads the bench's built process table,
/// and the lane's custody, which makes the ending step's hold, reads a second built table,
/// `held-table`. The case declares no close on SIGTERM and reports no readiness, so its
/// close requests no grace. A helper thread waits for the group's marker, which the lane
/// writes behind the census of its start, so that no read of the start meets a planted fault.
/// It then binds a guard to the leader's identity, links the leader's entry of the kernel's
/// table into both built ones, so the leader's record reads, plants the faults and, on every
/// road but that of the deadline, records a lane signal, which stops the case: the stop comes
/// behind the set-up on every run. On the deadline's road the case's deadline of 5 s stops
/// it, which the set-up precedes by that margin.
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
/// fault the lane writes its fence under the boot identity of the file `fence-boot`, which
/// holds one at the case's start and none once the thread has set the faults up, so the
/// ending step cannot write a cause into the fence, while the group's marker, which reads
/// another path, can be written.
///
/// `ended_role` then ends the role through `finish` with the halt the case gave, and ends
/// the case's group where the role's end left it. It requires nothing of what the role left:
/// each case that calls it does.
pub(crate) fn ended_role(label: &str, faults: Faults, road: Road) -> Finished {
    let declared = if road == Road::Deadline {
        r#"{"deadline":5}"#
    } else {
        "{}"
    };
    let mut bench = Bench::new(label, profile("{}", declared));
    let asked = bench.at("asked");
    let answer = if faults.close { "the::case" } else { "other" };
    let contains = format!(
        r#"/bin/sh -c 'echo asked > "$0"; printf "contained {answer}"' '{}'"#,
        asked.display()
    );
    if road != Road::Uncontrolled {
        bench.args.controller = Some(Text::from(contains));
    }
    bench.set("out", "");
    bench.set("then", &waits(&bench));
    bench.set("fence-boot", &format!("{BOOT}\n"));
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
    let fence_boot = bench.at("fence-boot");
    if faults.boot {
        lane.boot.clone_from(&fence_boot);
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
            if faults.boot {
                fs::write(&fence_boot, "no identity\n").expect("the boot identity is taken away");
            }
            if road == Road::Runners {
                let member = tables[0].join("7");
                fs::create_dir(&member).expect("the member's directory is made");
                fs::write(member.join("stat"), format!("7 (member) R 1 {group}\n"))
                    .expect("the member's record is written");
            }
            if road != Road::Deadline {
                interrupt.record(libc::SIGTERM);
            }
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
        noted: String::from_utf8(err).expect("the error stream is UTF-8"),
        group,
        asked: asked.exists(),
        bench,
    }
}

/// `unwritten_at_a_clean_close` runs a role to its end whose kill the watch withheld for a
/// custody notice, whose close then read clean and whose ending step passed, with the writer
/// of the fence's cause failing. The role's kill point stands at its readiness and its case
/// closes on SIGTERM with a grace of 5 s. The lane writes its fence under the boot identity
/// of the file `identity`, which holds one at the case's start. On the SIGTERM the leader
/// puts a text that is no boot identity into that file and exits 0 with an empty group, so
/// the close reads clean and the file reads as no identity from then on. The ending step
/// reaps the leader and passes, and cannot write the cause into the fence it leaves.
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
    bench.set("identity", &format!("{BOOT}\n"));
    let root = bench.root();
    let then = format!(
        "trap 'echo no identity > \"{root}/identity\"; exit 0' TERM\necho $$ > '{root}/leader'\n\
         /usr/bin/cat '{root}/lines' >&2\nwhile :; do /usr/bin/sleep 0.05; done\n"
    );
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.boot = bench.at("identity");
    let ran = run(&mut execution, &bench);
    let group = leader(&bench);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
    Finished {
        ran,
        code: code.expect("the role's lines are written"),
        said: String::from_utf8(out).expect("the role's lines are UTF-8"),
        noted: String::from_utf8(err).expect("the error stream is UTF-8"),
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
/// not shown its group stopped, so what the group holds is not known. The close leaves the
/// cause with the case: its containment ended with the close's error. The ending step's hold
/// holds a row for the group that names the hold's error, and the step leaves the fence with
/// the close's cause, the first, in the file and in its row under group 0. The role
/// ends with exit 4, the status of a held host. The role's first failure is the close's
/// error, and `finish` prints it in the verdict line ahead of the two custody lines. The
/// close recorded neither `stopped` nor `containment`, and no controller was asked.
///
/// The case rejects an ending step that returns the hold's error with no row: the role then
/// exits 2 with the group's marker standing, and a sweep takes that exit for a host on which
/// it may start its next role. It rejects a group's row that names the close's error, a
/// second row under group 0 for the hold's error, and a fence whose cause names the hold's
/// error in the place of the close's.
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
        [format!("{}.json", ended.group), fence()]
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
/// ending step leaves the fence, with the close's error as its cause in the file and in its
/// row under group 0, ahead of the row of the group that the step holds. The role ends with
/// exit 4, and the fence stands beside the group's marker.
///
/// The case rejects a lane that lifts the fence behind a close whose proof returned an error
/// where no grace was requested: the group's marker is then the only one, and it goes with
/// the group.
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
        [format!("{}.json", ended.group), fence()]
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
/// acknowledged, and whose ending step's hold is then refused has shown nothing of the
/// case's device functions. The hold holds a row for the group that names its error, and the
/// step leaves the fence, whose cause is the first that a road left: no controller
/// acknowledged the case's containment. The role ends
/// with exit 4, and its first failure is the hold's error. The hold is refused by a record
/// that is no UTF-8 in one row, and in the other by a record that cannot be read, a directory
/// at its name, whose error names the record's path.
///
/// The case rejects a lane that lifts the fence where the close's proof passed:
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
        let device = unproven_custody(UNACKNOWLEDGED);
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
            [format!("{}.json", ended.group), fence()]
        );
        assert_eq!(ended.code, 4, "{hold}");
        assert_eq!(
            ended.ran.held,
            [
                (0, Text::from(device.as_str())),
                (ended.group, Text::from(custody.as_str()))
            ]
        );
        assert_eq!(ended.said, lines(&hold, &[&device, &custody]));
    }
}

/// The line that the role's end writes to its error stream where the ending step could not
/// write the cause into the fence of the bench at `root`, because the boot identity at
/// `<root>/<boot>` does not read.
fn unwritten_cause(root: &str, boot: &str) -> String {
    format!(
        "the cause for which the::case leaves the host held could not be written into {} under \
         {root}/custody: the boot identity at {root}/{boot} is unreadable, so no custody marker \
         can be written\n",
        fence()
    )
}

/// The stop proof is refused at the close and at the ending step's hold, and the cause
/// cannot be written into the fence that the step leaves: the boot identity that the lane
/// writes its fence under does not read by then. The close's error is the first fault, and
/// the role's verdict line names it. The write of the cause fails nothing: the fence stands
/// beside the group's marker with the words of the start, the one row under group 0 holds
/// the cause of the close's error with no instruction, and the role's error stream names
/// the file.
///
/// The case rejects a lane that records the failure of a write behind the error of the
/// close: the verdict line then names the write, and the fault that left the stop unproven
/// stands nowhere in the role's lines. It rejects a lane whose hold of the host needs that
/// write as well: no file then stands beside the group's marker.
#[test]
fn a_refused_close_is_the_role_s_failure_where_the_fence_s_cause_cannot_be_written() {
    let faults = Faults {
        close: true,
        hold: true,
        boot: true,
        unread: false,
    };
    let ended = refused_proof("ending-proof-refused-unmarked", faults);
    let root = ended.bench.root();
    let custody = unproven_group(ended.group, &undecoded(root));
    let device = unproven_custody(&unstopped(&unread_at_the_close(root))) + OFFLINE;
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.failure.as_deref(),
        Some(unread_at_the_close(root).as_str())
    );
    assert_eq!(
        ended.ran.markers,
        [format!("{}.json", ended.group), fence()]
    );
    assert_eq!(
        fence_custody(&ended.bench),
        text("unknown: the::case was starting when its supervisor ended"),
        "the fence keeps the words of the start"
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
        lines(&unread_at_the_close(root), &[&device, &custody])
    );
    let unwritten = unwritten_cause(root, "fence-boot");
    assert!(ended.noted.ends_with(&unwritten), "{}", ended.noted);
}

/// The watch withholds the kill of a case for its custody notice, the close then reads clean
/// and the ending step passes, while the cause cannot be written into the fence, as
/// `unwritten_at_a_clean_close` runs it. A custody notice says that the stop of the case's
/// device functions is not shown, whatever the case's process then does, so the ending step
/// leaves the fence: the lane holds its one row, which names the withheld kill, the role
/// ends with exit 4, and the reading a sweep makes of the directory holds the host by the
/// fence, with the words of the start. The role's error stream names the file whose cause
/// could not be written.
///
/// The case rejects a lane that lifts the fence behind a close that read clean whatever the
/// watch read of the case's output, and one whose hold of the host behind a withheld kill
/// needs a write at the close: with that writer failing, nothing holds the next sweep of
/// the boot.
#[test]
fn a_withheld_kill_leaves_the_fence_behind_a_clean_close_whose_cause_cannot_be_written() {
    let ended = unwritten_at_a_clean_close("ending-withheld-unwritten");
    let read = "the case's output holds a custody notice";
    let withheld = format!("the::case: kill withheld: {read}");
    let custody = unproven_custody(&withheld_kill(read)) + OFFLINE;
    let name = fence();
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
        "an unknown group of host-pair/owner (episode e1): unknown: the::case was starting when \
         its supervisor ended; remove {}/custody/{name} once its case is contained",
        ended.bench.root()
    );
    assert_eq!(holding(&ended.bench), [line]);
    assert_eq!(ended.code, 4);
    assert_eq!(ended.said, lines(&withheld, &[&custody]));
    let unwritten = unwritten_cause(ended.bench.root(), "identity");
    assert!(ended.noted.ends_with(&unwritten), "{}", ended.noted);
}

/// `survivor_refused` runs a role to its end whose case exits 0 by itself and leaves a member
/// of its group, and whose direct containment of that group is then refused. The lane reads
/// the bench's built process table and its custody a second, empty one. The leader starts a
/// member that ignores SIGTERM, writes the member's pid to the file `member` and waits for its
/// cue. A helper thread waits for the group's marker, links the leader's and the member's
/// entries of the kernel's table into the lane's table, so the lane reads the member as alive
/// in the group, puts a directory at the name of the record of process 1 there and gives the
/// cue. The leader exits 0 beside its member, and the walk of the containment's stop proof
/// fails on the directory: the containment returns that error with the group stopped, no
/// `stopped` recorded and no controller asked. The ending step's hold reads the empty table,
/// finds no member, records its own proof under `stopped` and holds no row, and the step's
/// probe of the kernel behind the leader's reap finds the member and fails.
///
/// `survivor_refused` then ends the role through `finish` and ends the group, whose number
/// the member keeps in use, through a guard bound to the member.
pub(crate) fn survivor_refused(label: &str) -> Finished {
    let mut bench = Bench::new(label, profile("{}", "{}"));
    // A controller is configured that would write the file `asked` and acknowledge the
    // case: the containment whose stop proof is refused does not start it.
    let asked = bench.at("asked");
    let contains = format!(
        r#"/bin/sh -c 'echo asked > "$0"; printf "contained the::case"' '{}'"#,
        asked.display()
    );
    bench.args.controller = Some(Text::from(contains));
    bench.set("out", "");
    let root = bench.root();
    let then = format!(
        "(trap '' TERM; while :; do /usr/bin/sleep 0.05; done) &\necho $! > '{root}/member'\n\
         read line < '{root}/cue'\nexit 0\n"
    );
    bench.set("then", &then);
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
    let (place, cue, written) = (&bench.place, &bench.cue, bench.at("member"));
    let (ran, group, member) = thread::scope(|scope| {
        let set = scope.spawn(move || {
            until("the lane marks the case's group", || {
                group_marker(&place.markers()).is_some()
            });
            let group = group_marker(&place.markers()).expect("the group's marker stands");
            until("the leader writes its member's pid", || {
                fs::read_to_string(&written).is_ok_and(|pid| pid.ends_with('\n'))
            });
            let member = fs::read_to_string(&written).expect("the member's pid reads");
            let member: u32 = member.trim().parse().expect("the member's pid is a number");
            for pid in [group, member] {
                std::os::unix::fs::symlink(
                    format!("/proc/{pid}"),
                    place.proc.join(pid.to_string()),
                )
                .expect("the entry is linked");
            }
            fs::create_dir_all(place.proc.join("1/stat")).expect("the directory is made");
            cue.give();
            (group, member)
        });
        let ran = run(&mut execution, &bench);
        let (group, member) = set.join().expect("the set-up ends");
        (ran, group, member)
    });
    // The thread that alone waits for the case binds the guard, behind the run. The case
    // runs in a process of its own that is a subreaper, so the member that the reaped
    // leader left is a child of this process, which alone can wait for it.
    let bound = Group::late_member(group, member, &stand_in(&bench));
    assert!(
        bound.is_some(),
        "the member is bound as a child of this process"
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let halt = ran
        .halt
        .map_or(Ok(UNCREDITED), |code| Err(Ending::Halt(code)));
    let code = execution.finish(halt, &mut out, &mut err);
    drop(bound);
    // The member ends by the guard's SIGKILL: its entry goes, or reads as a zombie until
    // whatever took it over reaps it.
    until("the member ends", || {
        fs::read_to_string(format!("/proc/{member}/stat")).map_or(true, |record| {
            record
                .rsplit_once(") ")
                .is_some_and(|(_, fields)| fields.starts_with('Z'))
        })
    });
    Finished {
        ran,
        code: code.expect("the role's lines are written"),
        said: String::from_utf8(out).expect("the role's lines are UTF-8"),
        noted: String::from_utf8(err).expect("the error stream is UTF-8"),
        group,
        asked: asked.exists(),
        bench,
    }
}

/// The row the lane holds for `group` where the ending step held the stopped group.
fn held_group(group: u32) -> String {
    format!("held: process group {group} stopped until an operator contains it")
}

/// A case that exits 0 by itself and leaves a member of its group takes the direct
/// containment, whose stop proof is refused, as `survivor_refused` runs it. The containment
/// recorded no `containment` and asked no controller. The ending step's hold, whose table
/// shows no member, records its own proof under `stopped` and holds no row for the group.
/// The step leaves the fence, whose cause names the containment's error, and the role ends
/// with exit 4.
///
/// The case rejects a lane that lifts the fence of a case that ended by itself whatever its
/// containment returned: the role then ends with exit 2 and no row, and once the member has
/// gone nothing holds the host.
#[test]
fn a_survivor_whose_direct_containment_is_refused_leaves_the_host_held() {
    const NAME: &str = "a_survivor_whose_direct_containment_is_refused_leaves_the_host_held";
    if !alone(module_path!(), NAME) {
        return;
    }
    adopting();
    let ended = survivor_refused("ending-survivor-refused");
    let device = unproven_custody(&unstopped(&unread_at_the_close(ended.bench.root())));
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.get("descendants"),
        text("left running after the case exited")
    );
    assert_eq!(
        ended.ran.get("stopped"),
        text("every member stopped before custody was reported"),
        "the hold's proof alone stands: the containment's was refused"
    );
    assert_eq!(ended.ran.entry.get("containment"), None);
    assert!(!ended.asked, "no controller is asked");
    assert_eq!(ended.ran.held, [(0, Text::from(device.as_str()))]);
    assert_eq!(
        ended.ran.markers,
        [format!("{}.json", ended.group), fence()]
    );
    assert_eq!(ended.code, 4);
    let line = format!("custody {device}; contain it before releasing its memory\n");
    assert!(ended.said.ends_with(&line), "{}", ended.said);
}

/// The stop proof of a close runs to its limit with a member of the case's group still
/// running, so the close records the member, asks no controller and returns with no error, as
/// [`ended_role`] runs it on the road of the runners. The ending step then holds the stopped
/// group. Nothing showed the case's device functions stopped: the step leaves the fence, with
/// the members that still ran as its cause, ahead of the row of the group it holds.
///
/// The case rejects a lane that leaves the fence only where a step returned an error: a stop
/// proof that runs out returns none, and once the group has gone nothing holds the host.
#[test]
fn a_stop_proof_that_runs_to_its_limit_with_a_member_running_leaves_the_host_held() {
    let faults = Faults {
        close: false,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = ended_role("ending-runners", faults, Road::Runners);
    assert_eq!(
        ended.ran.get("stopped"),
        text("members [7] still running 10.0 s after SIGSTOP")
    );
    let Value::Object(containment) = ended.ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ended.ran.entry);
    };
    assert_eq!(
        containment.get("answer"),
        Some(&text("not asked: the group had not stopped"))
    );
    assert!(!ended.asked, "no controller is asked");
    let device = unproven_custody(RUNNING);
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(device.as_str())),
            (ended.group, Text::from(held_group(ended.group)))
        ]
    );
    assert_eq!(ended.code, 4);
}

/// A close whose stop proof passes with no controller named asks nobody to contain the case,
/// as [`ended_role`] runs it on the road with no controller, and the ending step holds the
/// stopped group. The step leaves the fence, whose cause says that no controller acknowledged
/// the case's containment, ahead of the row of the group it holds.
///
/// The case rejects a lane that takes a group it holds for the whole of what the host owes:
/// the group's marker goes with the group, and nothing then holds the host for the device.
#[test]
fn a_close_with_no_controller_leaves_the_host_held_for_the_device() {
    let faults = Faults {
        close: false,
        hold: false,
        boot: false,
        unread: false,
    };
    let ended = ended_role("ending-uncontrolled", faults, Road::Uncontrolled);
    let Value::Object(containment) = ended.ran.get("containment") else {
        panic!("the entry records the containment: {:?}", ended.ran.entry);
    };
    assert_eq!(containment.get("answer"), Some(&text("no controller")));
    let device = unproven_custody(UNACKNOWLEDGED);
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(device.as_str())),
            (ended.group, Text::from(held_group(ended.group)))
        ]
    );
    assert_eq!(ended.code, 4);
}

/// A role whose case its own deadline stopped, with no lane signal recorded, and whose stop
/// proof is refused at the close and at the ending step's hold ends with exit 4 and its two
/// rows, as [`ended_role`] runs it on the deadline's road. The role halts with the code of a
/// fault, and its end gives the status of a held host for the rows the lane holds: no signal
/// stands that would set another code in the halt's place.
///
/// The case rejects a role's end that gives a held host its status only where a lane signal
/// stopped the case: a role that a deadline stopped then ends with exit 2 beside its rows,
/// and a sweep takes that exit for a host on which it may start its next role.
#[test]
fn a_role_that_its_deadline_stopped_ends_held_with_its_rows_where_its_stop_proof_is_refused() {
    let faults = Faults {
        close: true,
        hold: true,
        boot: false,
        unread: false,
    };
    let ended = ended_role("ending-deadline-refused", faults, Road::Deadline);
    let root = ended.bench.root();
    let custody = unproven_group(ended.group, &undecoded(root));
    let device = unproven_custody(&unstopped(&unread_at_the_close(root)));
    assert_eq!(ended.ran.get("stop"), text("deadline"));
    assert_eq!(ended.ran.halt, Some(2), "{:?}", ended.ran.failure);
    assert_eq!(
        ended.ran.failure.as_deref(),
        Some(unread_at_the_close(root).as_str())
    );
    assert!(!ended.asked, "no controller is asked");
    assert_eq!(
        ended.ran.held,
        [
            (0, Text::from(device.as_str())),
            (ended.group, Text::from(custody.as_str()))
        ]
    );
    assert_eq!(ended.code, 4);
    assert_eq!(
        ended.said,
        lines(&unread_at_the_close(root), &[&device, &custody])
    );
}

/// A stream that takes `room` whole lines and refuses each write behind them, as an error
/// log with room for so many lines and no more.
struct Room {
    text: Vec<u8>,
    room: usize,
}

impl Write for Room {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let lines = self.text.iter().filter(|byte| **byte == b'\n').count();
        if lines >= self.room {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A role that holds the row of its fence ends with exit 4 whichever of its lines a stream
/// refuses. The role is that of a ready case that outlived its grace with no controller and
/// whose cause could not be written into its fence, so its end has one line more for the
/// error stream behind the receipt's. In the first row the error stream takes the receipt's
/// line and refuses that one line more; in the second it refuses the receipt's line; in the
/// third standard output refuses the verdict line. The exit is 4 in each: another program
/// reads that exit as the hold.
///
/// The case rejects an end that returns the write's error ahead of the status of a held
/// host: the tool then exits 1, which a sweep and the FIS controller read as no hold.
#[test]
fn a_line_that_a_stream_refuses_leaves_the_exit_of_a_held_host() {
    for (out_room, err_room) in [(usize::MAX, 1), (usize::MAX, 0), (0, usize::MAX)] {
        let bench = outliving("ending-refused-line");
        bench.set("fence-boot", &format!("{BOOT}\n"));
        let host = bench.host();
        let mut execution = bench.execution(&host, &[], Path::new("/proc"));
        let lane = execution.lane.as_mut().expect("the bench makes the lane");
        lane.boot = bench.at("fence-boot");
        let unread = bench.at("fence-boot");
        let ran = closed_behind(&mut execution, &bench, || {
            fs::write(&unread, "no identity\n").expect("the boot identity is taken away");
        });
        assert_eq!(ran.held.first().map(|(group, _)| *group), Some(0));
        let mut out = Room {
            text: Vec::new(),
            room: out_room,
        };
        let mut err = Room {
            text: Vec::new(),
            room: err_room,
        };
        let code = execution.finish(Ok(UNCREDITED), &mut out, &mut err);
        let noted = String::from_utf8(err.text).expect("the error stream is UTF-8");
        if (out_room, err_room) == (usize::MAX, 1) {
            assert!(
                noted.starts_with("receipt: ") && noted.matches('\n').count() == 1,
                "the error stream took the receipt's line alone: {noted}"
            );
        }
        assert_eq!(
            code.ok(),
            Some(4),
            "room for {out_room} lines of output and {err_room} of the error stream"
        );
    }
}

/// A ready case outlives its grace behind a group marker that the start could not write.
/// The lane's custody reads a process table that cannot be listed, so the census of the
/// start fails, the group's marker is not written, the role fails for it and the watch goes
/// on. A lane signal then stops the case, which ignores SIGTERM and outlives its grace, and
/// no controller is configured. The fence is the one file of the case, and it keeps the
/// condition of the start's file: a reading of the custody directory names its removal
/// `once its case is contained`, and the file holds no `release`.
///
/// The case rejects a lane that writes the release by a shown stop of the device functions
/// into each fence whose cause is the grace that the case outlived: an operator who shows
/// the stop alone then removes the one file of a case whose group was never recorded.
#[test]
fn a_timeout_behind_a_group_marker_that_was_not_written_keeps_the_condition_of_the_start() {
    let bench = outliving("ending-unmarked-timeout");
    let no_table = bench.at("no-table");
    fs::write(&no_table, "").expect("a file takes the table's name");
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let lane = execution.lane.as_mut().expect("the bench makes the lane");
    lane.custody = Custody::new(
        &lane.directory,
        &no_table,
        &lane.boot,
        lane.marks.episode.clone(),
        lane.marks.profile.clone(),
        lane.marks.role.clone(),
    );
    let ran = closed(&mut execution, &bench);
    assert_eq!(ran.markers, [fence()], "the fence is the one file");
    let custody = fence_custody(&bench);
    assert_eq!(custody, text(&device_custody()), "the cause is the timeout");
    assert_eq!(
        fence_member(&bench, "release"),
        None,
        "the one file of a case whose group was not recorded offers no release by a shown stop"
    );
    let line = format!(
        "an unknown group of host-pair/owner (episode e1): {}; remove {}/custody/{} once its \
         case is contained",
        device_custody(),
        bench.root(),
        fence()
    );
    assert_eq!(holding(&bench), [line]);
}

/// The twentieth field behind the command of the kernel's record of `pid`: its start time.
fn started_at(pid: u32) -> u64 {
    let record = fs::read_to_string(format!("/proc/{pid}/stat")).expect("the record reads");
    let (_, fields) = record
        .rsplit_once(") ")
        .expect("the record holds a command");
    let started = fields
        .split(' ')
        .nth(19)
        .expect("the record holds a start time");
    started.parse().expect("the start time is a number")
}

/// `moved_member` runs a role whose case starts a member that leaves the case's group for a
/// session of its own and lives on. A helper thread writes the member into the group's
/// marker, with its start time, as the census of the start records a member that stood in
/// the group then. With `closing` false the leader then exits 0 by itself on a cue. With
/// `closing` true the case is ready and closes on SIGTERM: a lane signal stops it, and the
/// leader exits 0 inside its grace. On either road both reads of the group and the kernel's
/// probe find the group empty behind the leader's end. It returns what the run left and the
/// member's process ID; the caller ends the member.
fn moved_member(label: &str, closing: bool) -> (Ran, Bench, u32) {
    let declared = if closing {
        profile(
            r#"{"ready":"READY","closing":"CLOSING"}"#,
            r#"{"closes_on_sigterm":true,"grace":5}"#,
        )
    } else {
        profile("{}", "{}")
    };
    let bench = Bench::new(label, declared);
    bench.set("out", "");
    let root = bench.root();
    let member = format!(
        "/usr/bin/setsid /bin/sh -c 'while :; do /usr/bin/sleep 0.05; done' '{root}/exe' &\n\
         echo $! > '{root}/member'\n"
    );
    let then = if closing {
        format!("trap 'exit 0' TERM\n{member}echo READY\nwhile :; do /usr/bin/sleep 0.05; done\n")
    } else {
        format!("{member}read line < '{root}/cue'\nexit 0\n")
    };
    bench.set("then", &then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let (place, cue, interrupt) = (&bench.place, &bench.cue, &bench.interrupt);
    let (written, log) = (bench.at("member"), log(&bench));
    let (ran, member) = thread::scope(|scope| {
        let set = scope.spawn(move || {
            until("the lane marks the case's group", || {
                group_marker(&place.markers()).is_some()
            });
            let group = group_marker(&place.markers()).expect("the group's marker stands");
            until("the leader writes its member's pid", || {
                fs::read_to_string(&written).is_ok_and(|pid| pid.ends_with('\n'))
            });
            let member = fs::read_to_string(&written).expect("the member's pid reads");
            let member: u32 = member.trim().parse().expect("the member's pid is a number");
            until("the member leads a group of its own", || {
                fs::read_to_string(format!("/proc/{member}/stat")).is_ok_and(|record| {
                    record.rsplit_once(") ").is_some_and(|(_, fields)| {
                        fields.split(' ').nth(2) == Some(member.to_string().as_str())
                    })
                })
            });
            let marker = place.custody.join(format!("{group}.json"));
            let recorded = fs::read_to_string(&marker).expect("the group's marker reads");
            let Value::Object(mut record) =
                crate::json::parse(&recorded).expect("the group's marker is JSON")
            else {
                panic!("the group's marker is an object: {recorded}");
            };
            let Some(Value::Object(members)) = record.get_mut("members") else {
                panic!("the group's marker records its members: {recorded}");
            };
            members.insert(
                member.to_string().as_str(),
                Value::Integer(Integer::from(started_at(member))),
            );
            let line = crate::json::line_sorted(&Value::Object(record)) + "\n";
            fs::write(&marker, line).expect("the group's marker is written");
            if closing {
                until("the lane records the readiness", || {
                    fs::read_to_string(&log).is_ok_and(|log| log.contains("\"ready\""))
                });
                interrupt.record(libc::SIGTERM);
            } else {
                cue.give();
            }
            member
        });
        let ran = run(&mut execution, &bench);
        (ran, set.join().expect("the set-up ends"))
    });
    drop(execution);
    (ran, bench, member)
}

/// A member that the start recorded and that left the case's group holds the host behind an
/// end that would lift the fence: the leader's own exit 0 in the first row, a clean close in
/// the second. Both reads of the group and the kernel's probe find the group empty. The
/// lane gives the group's marker the judgment of an admission ahead of the release: the
/// recorded member lives, under its recorded start time, in a group of its own. The marker
/// stays, the lane holds a row for the group, the fence stays with its row under group 0,
/// and a reading of the custody directory holds the host by both files.
///
/// The case rejects a lane that lifts the fence and removes the group's marker where its
/// two reads of the group find it empty: the member then holds the case's memory with no
/// file on the host.
#[test]
fn a_recorded_member_that_left_the_group_holds_the_host_behind_an_end_that_would_lift() {
    const NAME: &str =
        "a_recorded_member_that_left_the_group_holds_the_host_behind_an_end_that_would_lift";
    if !alone(module_path!(), NAME) {
        return;
    }
    adopting();
    for closing in [false, true] {
        let (ran, bench, member) = moved_member("ending-moved-member", closing);
        let group = group_marker(&ran.markers);
        let bound = Group::late(member, &stand_in(&bench));
        assert!(bound.is_some(), "closing {closing}: the member lives");
        let held: Vec<u32> = ran.held.iter().map(|(group, _)| *group).collect();
        let lines = holding(&bench);
        drop(bound);
        let group = group.unwrap_or_else(|| panic!("the marker stays: {:?}", ran.markers));
        assert_eq!(
            ran.markers,
            [format!("{group}.json"), fence()],
            "closing {closing}"
        );
        assert_eq!(held, [0, group], "closing {closing}: {:?}", ran.held);
        assert_eq!(lines.len(), 2, "closing {closing}: {lines:?}");
        assert!(
            lines[0].starts_with(&format!("process group {group} of host-pair/owner")),
            "closing {closing}: {lines:?}"
        );
    }
}

/// `ended_by_itself` runs a role to its end whose one case ends by itself as the script
/// `then` says, with no stop of the watch. With `answer` a controller is configured that
/// writes the file `asked` and answers `contained <answer>` with exit 0; with none no
/// controller is configured. It ends the role through `finish` with the halt the case
/// gave. It requires nothing of what the role left: each case that calls it does.
pub(crate) fn ended_by_itself(label: &str, then: &str, answer: Option<&str>) -> Finished {
    let mut bench = Bench::new(label, profile("{}", "{}"));
    let asked = bench.at("asked");
    if let Some(answer) = answer {
        let contains = format!(
            r#"/bin/sh -c 'echo asked > "$0"; printf "contained {answer}"' '{}'"#,
            asked.display()
        );
        bench.args.controller = Some(Text::from(contains));
    }
    bench.set("out", "");
    bench.set("then", then);
    let host = bench.host();
    let mut execution = bench.execution(&host, &[], Path::new("/proc"));
    let ran = run(&mut execution, &bench);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let halt = ran
        .halt
        .map_or(Ok(UNCREDITED), |code| Err(Ending::Halt(code)));
    let code = execution.finish(halt, &mut out, &mut err);
    Finished {
        ran,
        code: code.expect("the role's lines are written"),
        said: String::from_utf8(out).expect("the role's lines are UTF-8"),
        noted: String::from_utf8(err).expect("the error stream is UTF-8"),
        group: 0,
        asked: asked.exists(),
        bench,
    }
}

/// A case that ends by itself with another status than 0, or by a signal, and leaves no
/// member of its group shows nothing of its device functions. No controller is configured,
/// so nothing is asked. The ending step reaps the leader and passes, the fence stays with a
/// cause that names the end, the lane holds its row under group 0, and the role ends with
/// exit 4. A sweep of another episode that then asks admission with the role's custody
/// directory is refused for the fence, which is the one file left there.
///
/// The case rejects a lane that lifts the fence of each case for which no close and no
/// containment was attempted where the ending step passes: the role then ends with exit 1,
/// no file stands, and the next sweep starts on the host.
#[test]
fn a_case_that_ends_by_itself_with_another_status_than_0_leaves_the_host_held() {
    let rows = [
        (
            "exit 3\n",
            "the case ended by itself with status 3, which shows no stop",
        ),
        (
            "kill -KILL $$\n",
            "the case died by signal 9, which shows no stop",
        ),
    ];
    for (then, why) in rows {
        let ended = ended_by_itself("ending-by-itself", then, None);
        let custody = unproven_custody(why);
        assert_eq!(ended.ran.halt, None, "{then}: {:?}", ended.ran.failure);
        assert_eq!(
            ended.ran.held,
            [(0, Text::from(custody.as_str()))],
            "{then}"
        );
        assert_eq!(ended.ran.markers, [fence()], "{then}");
        assert_eq!(ended.code, 4, "{then}: {}", ended.said);
        assert!(!ended.asked, "{then}: no controller is configured");
        crate::hardware_run::sweep::tests::fenced_at(ended.bench.root(), Some(why));
    }
}

/// A case that ends by itself with another status than 0 asks the configured controller for
/// its containment, as a case that exits with a member left does. In the first row the
/// controller acknowledges the case: the fence is lifted, the lane holds no row, the role
/// ends with exit 1 by its failure, and a reading of the custody directory holds the host
/// for nothing. In the second row the controller answers for another case: the fence stays
/// with the cause that no controller acknowledged the containment, and the role ends with
/// exit 4.
///
/// The case rejects a lane that asks no controller behind such an end, and one that lifts
/// the fence whatever the controller answered.
#[test]
fn an_exit_other_than_0_asks_the_controller_whose_acknowledgement_alone_lifts_the_fence() {
    let acknowledged = ended_by_itself(
        "ending-by-itself-acknowledged",
        "exit 3\n",
        Some("the::case"),
    );
    assert!(acknowledged.asked, "the controller is asked");
    assert!(
        acknowledged.ran.held.is_empty(),
        "{:?}: {}",
        acknowledged.ran.held,
        acknowledged.said
    );
    assert_eq!(acknowledged.ran.markers, Vec::<String>::new());
    assert_eq!(acknowledged.code, 1, "{}", acknowledged.said);
    assert_eq!(holding(&acknowledged.bench), Vec::<String>::new());
    let other = ended_by_itself("ending-by-itself-unacknowledged", "exit 3\n", Some("other"));
    assert!(other.asked, "the controller is asked");
    let custody = unproven_custody(UNACKNOWLEDGED);
    assert_eq!(other.ran.held, [(0, Text::from(custody.as_str()))]);
    assert_eq!(other.code, 4, "{}", other.said);
    crate::hardware_run::sweep::tests::fenced_at(other.bench.root(), Some(UNACKNOWLEDGED));
}
