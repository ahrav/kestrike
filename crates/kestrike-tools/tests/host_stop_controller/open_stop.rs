//! After an abort without `stopped.json`, `restore` interprets the target's last launch time using
//! the `injection/abort.json` detail prefix.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::python::repr_float;

use super::plane::{ALARMS, Action, CHANGES, RECORD, STATUS, STOP, State, string};
use super::restore::shorten_bounds;
use super::restoring::{digest, write_json};
use super::steps::links;
use super::stop_run::{names, time};
use super::{Case, tail, text_of};
use crate::host_stop_support::{TARGET, json};

const SKEW: f64 = 5.0;

pub(crate) fn open_end(aborted: f64) -> String {
    format!(
        "; a stop request left or may have left by the opening of injection/abort.json's detail \
         and no stopped.json stands, so until a read shows a launch more than 5 s after the abort \
         at {}, which the run dated behind that request, the stop's outcome is open: if AWS \
         dates the instance's last launch (LaunchTime) more than 5 s after that abort, run \
         restore again; otherwise see the instance stop and start it, or stop and start it by \
         hand, starting it more than 11 s after that abort on this host's clock, then run \
         restore again\n",
        repr_float(aborted)
    )
}

/// `open_line` gives the expected final diagnostic at the 15 s restore deadline.
pub(crate) fn open_line(launched: f64, aborted: f64) -> String {
    format!(
        "host-stop-controller: the restoration was not shown within 15 s, so it is unrecorded and \
         the evidence is not to be judged as it stands: the target's record dates its last launch \
         at {}, not more than 5 s after the abort at {}, so it shows no start after the stop \
         request{}",
        repr_float(launched),
        repr_float(aborted),
        open_end(aborted)
    )
}

/// `held_stop` simulates a lost reply to a stop request whose effect the plane defers. It returns
/// the case, with a 15 s restore deadline, and the path of the reviewed record.
pub(crate) fn held_stop(label: &str, call: f64) -> (Case, PathBuf) {
    let mut case = Case::new(label);
    {
        let mut plane = case.plane.borrow_mut();
        plane.call_seconds = call;
        plane.hold_stop = true;
        plane.script(STOP, vec![Action::Lose]);
    }
    assert_eq!(case.run(), 1, "{}", case.output());
    assert_eq!(names(&case), ["abort", "roles", "stop"]);
    let detail = text_of(&case.marks()["abort"], "detail");
    let lost = "a stop request may have left and its outcome is unknown: ec2 stop-instances gave \
                no answer: the reply was lost; ";
    assert!(detail.starts_with(lost), "{detail}");
    shorten_bounds(&mut case, 15);
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    (case, path)
}

fn launch(case: &Case, launched: f64) {
    case.plane
        .borrow_mut()
        .instances
        .get_mut(TARGET)
        .expect("the target")
        .launched = launched;
}

/// `assert_open` expects `line` as the final diagnostic at the 15 s restore deadline.
pub(crate) fn assert_open(case: &mut Case, path: &Path, line: &str, name: &str) {
    let calls = case.log().len();
    assert_eq!(case.restore(Some(path)), 1, "{name}: {}", case.output());
    assert!(!case.marks().contains_key("restoration"), "{name}");
    assert!(case.stdout().ends_with(line), "{name}: {}", case.stdout());
    let ops = &case.ops()[calls..];
    let records = ops.iter().filter(|op| *op == RECORD).count();
    assert!(
        records > 1,
        "{name}: the poll goes on to its bound: {ops:?}"
    );
    assert!(
        !ops.iter().any(|op| CHANGES.contains(&op.as_str())),
        "{name}: {ops:?}"
    );
}

/// When the run aborts before sending the stop request, `restore` dates the restoration at the
/// abort even if the launch predates the request by more than 5 s. If reads fail through the
/// 15 s deadline, `restore` reports the timeout followed by the last read failure.
#[test]
fn after_an_abort_ahead_of_the_stop_request_an_older_launch_dates_the_restoration_at_the_abort() {
    let mut case = Case::new("restore-unsent");
    case.plant(Box::new(|state, step| {
        if links(step, "stop.json") {
            state.flip("gd2-guardrail-2", "ALARM");
        }
        None
    }));
    assert_eq!(case.run(), 1, "{}", case.output());
    assert_eq!(names(&case), ["abort", "roles", "stop"]);
    assert!(case.stops().is_empty());
    let marks = case.marks();
    let detail = text_of(&marks["abort"], "detail");
    assert!(detail.starts_with("no stop request was sent; "), "{detail}");
    let launched = case.plane.borrow().instances[TARGET].launched;
    assert!(launched + SKEW < time(&marks["stop"]), "{launched}");
    case.plane.borrow_mut().t += 1.0;
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    shorten_bounds(&mut case, 15);
    case.plane
        .borrow_mut()
        .script(RECORD, (0..200).map(|_| Action::Lose).collect());
    assert_eq!(case.restore(Some(&path)), 1, "{}", case.output());
    let unread = "host-stop-controller: the restoration was not shown within 15 s, so it is \
                  unrecorded and the evidence is not to be judged as it stands: a read failed: ec2 \
                  describe-instances gave no answer: the reply was lost\n";
    assert!(case.stdout().ends_with(unread), "{}", case.stdout());
    case.plane.borrow_mut().script(RECORD, Vec::new());
    let calls = case.log().len();
    assert_eq!(case.restore(Some(&path)), 0, "{}", case.output());
    let marks = case.marks();
    assert!(!marks.contains_key("stopped"));
    assert_eq!(time(&marks["restoration"]), time(&marks["abort"]));
    assert_eq!(
        text_of(&marks["restoration"], "reviewed_sha256"),
        digest(&path)
    );
    let ops = &case.ops()[calls..];
    assert!(
        !ops.iter().any(|op| CHANGES.contains(&op.as_str())),
        "{ops:?}"
    );
}

/// A run that aborted ahead of its stop request stopped nothing, so the exit-0 line of its `restore` names a start
/// only where the record dates a launch more than 5 s after the abort.
#[test]
fn the_exit_0_line_behind_an_unsent_stop_request_names_a_start_only_where_the_record_dates_one() {
    let rows = [
        ("the launch ahead of the run", None, false),
        ("a launch the skew behind the abort", Some(SKEW), false),
        (
            "a launch more than the skew behind the abort",
            Some(SKEW + 0.25),
            true,
        ),
    ];
    for (name, later, started) in rows {
        let mut case = Case::new("restore-unsent-line");
        case.plane.borrow_mut().call_seconds = 0.25;
        case.plant(Box::new(|state, step| {
            if links(step, "stop.json") {
                state.flip("gd2-guardrail-2", "ALARM");
            }
            None
        }));
        assert_eq!(case.run(), 1, "{name}: {}", case.output());
        assert!(case.stops().is_empty(), "{name}");
        let aborted = time(&case.marks()["abort"]);
        if let Some(later) = later {
            launch(&case, aborted + later);
        }
        case.plane.borrow_mut().t += 2.0 * SKEW;
        let path = case.scratch.0.join("reviewed.json");
        write_json(&path, &case.review());
        assert_eq!(case.restore(Some(&path)), 0, "{name}: {}", case.output());
        let line = if started {
            format!(
                "host-stop-controller: {TARGET} runs again with both status checks ok; a new run \
                 takes a new export of the snapshot, cut after this start\n"
            )
        } else {
            format!(
                "host-stop-controller: {TARGET} runs with both status checks ok; no stop request \
                 was sent and its record dates its last launch not more than 5 s after the abort at \
                 {}, so the restoration holds the abort's time and dates no start; a new run takes \
                 a new export of the snapshot, cut after that abort\n",
                repr_float(aborted)
            )
        };
        assert!(case.stdout().ends_with(&line), "{name}: {}", case.stdout());
    }
}

#[test]
fn a_wall_clock_set_back_behind_the_stop_mark_dates_an_unsent_abort_behind_that_mark() {
    let mut case = Case::new("restore-unsent-stepped");
    case.plant(Box::new(|state, step| {
        if links(step, "stop.json") {
            state.step = -8.0;
        }
        None
    }));
    assert_eq!(case.run(), 1, "{}", case.output());
    assert_eq!(names(&case), ["abort", "roles", "stop"]);
    assert!(case.stops().is_empty());
    let marks = case.marks();
    assert_eq!(text_of(&marks["abort"], "cause"), "deadline");
    let detail = text_of(&marks["abort"], "detail");
    assert!(detail.starts_with("no stop request was sent; "), "{detail}");
    let (checked, aborted) = (time(&marks["stop"]), time(&marks["abort"]));
    let (stepped, unstepped) = {
        let plane = case.plane.borrow();
        (plane.wall(), plane.t)
    };
    assert!(
        stepped < checked && checked < unstepped,
        "premise: the wall reads before the stop mark's time at the abort: {stepped} {checked}"
    );
    assert!(
        (aborted - unstepped).abs() < 1e-6,
        "the abort mark is dated on the clock of the stop mark's time: {aborted} {unstepped}"
    );
    {
        let mut plane = case.plane.borrow_mut();
        plane.step = 0.0;
        plane.t += 1.0;
    }
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    assert_eq!(case.restore(Some(&path)), 0, "{}", case.output());
    assert_eq!(time(&case.marks()["restoration"]), aborted);
}

/// When the plane still holds a stop request whose reply was lost, `restore` leaves the stop
/// outcome unresolved if the target's launch predates the request by more than 5 s.
#[test]
fn after_an_abort_whose_stop_request_may_have_left_an_older_launch_dates_no_restoration() {
    let (mut case, path) = held_stop("restore-open", 0.2);
    let aborted = time(&case.marks()["abort"]);
    let first = case.plane.borrow().instances[TARGET].launched;
    assert_open(
        &mut case,
        &path,
        &open_line(first, aborted),
        "the first launch",
    );
    assert!(case.plane.borrow().held.is_some());
}

#[test]
fn after_an_abort_whose_stop_request_may_have_left_a_launch_behind_the_request_dates_the_restoration()
 {
    let (mut case, path) = held_stop("restore-open-started", 0.2);
    let aborted = time(&case.marks()["abort"]);
    let first = case.plane.borrow().instances[TARGET].launched;
    assert_open(
        &mut case,
        &path,
        &open_line(first, aborted),
        "the first launch",
    );
    case.plane.borrow_mut().carry_out();
    assert_eq!(case.plane.borrow().instances[TARGET].state, "stopping");
    case.start_target(200);
    let launched = case.plane.borrow().instances[TARGET].launched;
    assert!(launched - SKEW > aborted, "{launched} {aborted}");
    let calls = case.log().len();
    assert_eq!(case.restore(Some(&path)), 1, "{}", case.output());
    assert!(!case.marks().contains_key("restoration"));
    let starting = format!(
        "host-stop-controller: the restoration was not shown within 15 s, so it is unrecorded and \
         the evidence is not to be judged as it stands: the target reads {{'state': 'running', \
         'instance': 'initializing', 'system': 'ok'}}{}",
        open_end(aborted)
    );
    assert!(case.stdout().ends_with(&starting), "{}", case.stdout());
    let ops = &case.ops()[calls..];
    assert!(!ops.iter().any(|op| op == RECORD), "{ops:?}");
    assert!(
        !ops.iter().any(|op| CHANGES.contains(&op.as_str())),
        "{ops:?}"
    );
    {
        let mut plane = case.plane.borrow_mut();
        plane.script(STATUS, Vec::new());
        plane.instances.get_mut(TARGET).expect("the target").checks = "ok".to_owned();
    }
    assert_eq!(case.restore(Some(&path)), 0, "{}", case.output());
    let marks = case.marks();
    assert!(!marks.contains_key("stopped"));
    let restored = time(&marks["restoration"]);
    assert!((restored - (launched - SKEW)).abs() < 1e-3, "{restored}");
    assert_eq!(
        text_of(&marks["restoration"], "reviewed_sha256"),
        digest(&path)
    );
}

fn restarted_ahead(label: &str, later: f64, back: f64, fires: Option<&'static str>) -> Case {
    let mut case = Case::new(label);
    {
        let mut plane = case.plane.borrow_mut();
        plane.hold_stop = true;
        let lost = Action::Hook(Box::new(move |state: &mut State| {
            state.step = -back;
            if let Some(alarm) = fires {
                state.flip(alarm, "ALARM");
            }
            Action::Lose
        }));
        plane.script(STOP, vec![lost]);
        plane.fault = Some(Box::new(move |state, op| {
            let marked = state
                .log
                .last()
                .is_some_and(|read| read.marks.iter().any(|mark| mark == "stop"));
            (op == ALARMS && marked && state.stops().is_empty()).then(|| {
                Action::Hook(Box::new(move |state: &mut State| {
                    let restarted = (state.t + later).ceil();
                    state
                        .instances
                        .get_mut(TARGET)
                        .expect("the target")
                        .launched = restarted;
                    Action::Delay(later + 1.5)
                }))
            })
        }));
    }
    assert_eq!(case.run(), 1, "{}", case.output());
    assert_eq!(names(&case), ["abort", "roles", "stop"]);
    case
}

#[test]
fn a_launch_between_the_stop_marks_time_and_the_request_dates_no_restoration() {
    let mut case = restarted_ahead("restore-open-restarted", SKEW + 1.0, 0.0, None);
    let marks = case.marks();
    let (checked, aborted) = (time(&marks["stop"]), time(&marks["abort"]));
    let launched = case.plane.borrow().instances[TARGET].launched;
    let left = case.stops()[0].start;
    assert!(
        checked + SKEW < launched && launched < left && left < aborted,
        "{checked} {launched} {left} {aborted}"
    );
    shorten_bounds(&mut case, 15);
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    assert_open(
        &mut case,
        &path,
        &open_line(launched, aborted),
        "a launch ahead of the request",
    );
    case.plane.borrow_mut().carry_out();
    assert_eq!(case.plane.borrow().instances[TARGET].state, "stopping");
    case.start_target(0);
    let started = case.plane.borrow().instances[TARGET].launched;
    assert!(started - SKEW > aborted, "{started} {aborted}");
    assert_eq!(case.restore(Some(&path)), 0, "{}", case.output());
    let restored = time(&case.marks()["restoration"]);
    assert!((restored - (started - SKEW)).abs() < 1e-3, "{restored}");
}

#[test]
fn a_wall_clock_set_back_behind_the_stop_call_dates_the_abort_behind_the_request() {
    let mut case = restarted_ahead("restore-open-stepped", 20.0, 55.0, None);
    let stepped = case.plane.borrow().wall();
    let marks = case.marks();
    let checked = time(&marks["stop"]);
    let launched = case.plane.borrow().instances[TARGET].launched;
    let left = case.stops()[0].start;
    assert!(
        checked + 1.0 <= stepped && stepped + SKEW < launched && launched < left,
        "{checked} {stepped} {launched} {left}"
    );
    case.plane.borrow_mut().step = 0.0;
    shorten_bounds(&mut case, 15);
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    let aborted = time(&marks["abort"]);
    assert_open(
        &mut case,
        &path,
        &open_line(launched, aborted),
        "a launch ahead of the request",
    );
    assert!(left < aborted, "{left} {aborted}");
}

#[test]
fn a_guardrail_abort_behind_a_held_stop_and_a_wall_clock_set_back_dates_no_restoration() {
    let alarm = Some("gd2-guardrail-1");
    let mut case = restarted_ahead("restore-open-guardrail", 20.0, 10.0, alarm);
    let stepped = case.plane.borrow().wall();
    let marks = case.marks();
    assert_eq!(text_of(&marks["abort"], "cause"), "guardrail");
    let (checked, aborted) = (time(&marks["stop"]), time(&marks["abort"]));
    let launched = case.plane.borrow().instances[TARGET].launched;
    let left = case.stops()[0].start;
    assert!(
        checked <= stepped && stepped + SKEW < launched && launched < left,
        "premise: the launch lies ahead of the request and more than the skew behind the wall \
         reading at the abort, which lies behind the stop mark's time: {checked} {stepped} \
         {launched} {left}"
    );
    case.plane.borrow_mut().step = 0.0;
    shorten_bounds(&mut case, 15);
    let path = case.scratch.0.join("reviewed.json");
    write_json(&path, &case.review());
    assert_open(
        &mut case,
        &path,
        &open_line(launched, aborted),
        "a launch ahead of the request",
    );
    assert!(left < aborted, "{left} {aborted}");
}

#[test]
fn a_stop_request_that_may_have_left_admits_a_launch_more_than_the_skew_behind_the_abort_alone() {
    let rows = [
        ("a launch at the abort's time", 0.0, false),
        ("a launch the skew behind the abort", SKEW, false),
        (
            "a launch more than the skew behind the abort",
            SKEW + 0.25,
            true,
        ),
    ];
    for (name, later, dated) in rows {
        let (mut case, path) = held_stop("restore-open-skew", 0.25);
        let aborted = time(&case.marks()["abort"]);
        let launched = aborted + later;
        launch(&case, launched);
        case.plane.borrow_mut().t += 2.0 * SKEW;
        if dated {
            assert_eq!(case.restore(Some(&path)), 0, "{name}: {}", case.output());
            let restored = time(&case.marks()["restoration"]);
            assert!((restored - (launched - SKEW)).abs() < 1e-3, "{name}");
        } else {
            assert_open(&mut case, &path, &open_line(launched, aborted), name);
        }
    }
}

/// Each `WRITTEN` entry pairs an abort cause and detail prefix with the expected decision for a
/// pre-request launch.
const WRITTEN: [(&str, &str, bool); 4] = [
    (
        "stop-not-shown",
        "no stop request was sent; the stop request never left: ec2 stop-instances has no time \
         left before its window ends",
        true,
    ),
    (
        "stop-not-shown",
        "the stop request was sent and answered; the stop was not shown within 60 s: a read \
         failed: cloudwatch describe-alarms gave no answer: timed out after 0.2 seconds",
        false,
    ),
    (
        "stop-not-shown",
        "a stop request may have left and its outcome is unknown: ec2 stop-instances gave no \
         answer: the reply was lost; the stop was not shown within 60 s: a read failed: \
         cloudwatch describe-alarms gave no answer: timed out after 0.2 seconds",
        false,
    ),
    (
        "signal",
        "a stop request may have left and its outcome is unknown; signal SIGINT",
        false,
    ),
];

/// `as_written` produces the controller's abort-mark format for the compatibility test.
fn as_written(cause: &str, detail: &str, time: f64) -> String {
    format!(
        "{{\n \"cause\": {},\n \"detail\": {},\n \"guardrail\": null,\n \"time\": {}\n}}\n",
        json(&string(cause)),
        json(&string(detail)),
        repr_float(time)
    )
}

/// `restore` admits a launch from before the request for a `WRITTEN` detail that opens with no
/// request sent. For the remaining prefixes and digest-only details, a launch more than 5 s
/// before the request leaves the stop outcome unresolved.
#[test]
fn restore_reads_the_opening_of_an_abort_mark_written_before_it_read_one() {
    let none = ("stop-not-shown", "", false);
    for (cause, detail, admitted) in WRITTEN.into_iter().chain([none]) {
        let (mut case, path) = held_stop("restore-written", 0.2);
        let mark = case.evidence.join("injection/abort.json");
        let marks = case.marks();
        let aborted = time(&marks["abort"]);
        let own = text_of(&marks["abort"], "detail");
        assert_eq!(
            fs::read_to_string(&mark).expect("abort.json reads"),
            as_written("stop-not-shown", &own, aborted),
            "{own}"
        );
        fs::remove_file(&mark).expect("the mark is removed");
        let whole = format!("{detail}{}", tail());
        fs::write(&mark, as_written(cause, &whole, aborted)).expect("the mark is written");
        write_json(&path, &case.review());
        let first = case.plane.borrow().instances[TARGET].launched;
        if admitted {
            assert_eq!(case.restore(Some(&path)), 0, "{detail}: {}", case.output());
            assert_eq!(time(&case.marks()["restoration"]), aborted, "{detail}");
        } else {
            assert_open(&mut case, &path, &open_line(first, aborted), detail);
        }
    }
}
