//! The cases of `watch`: each runs the controller's `run` over the case's plane, then `watch`, which
//! polls the stopped target to the run window's end plus the clock error and writes
//! `injection/watch.json`.

use std::cell::Cell;
use std::fs;
use std::rc::Rc;

use kestrike_tools::gameday::{judge, parse_input};
use kestrike_tools::host_stop::{Record, SKEW_SECONDS, Signal};
use kestrike_tools::host_stop_controller::{Command, entry};
use kestrike_tools::json::Value;
use kestrike_tools::python::repr_float;

use super::after_stop::flip;
use super::plane::{Action, CALLER, RECORD, STATUS, State};
use super::sealed::taken_now;
use super::sealing::window_end;
use super::steps::{Step, links};
use super::stop_run::{instance_row, operator_seconds, time};
use super::{Case, member, set, text_of};
use crate::host_stop_support::{TARGET, free_lock, met, tree, value};

/// The eight rules that read the run window to its end.
const OPEN: [&str; 8] = [
    "takeover",
    "others-keep-owner",
    "no-volume-created",
    "no-generation-change",
    "one-owner-per-tenure",
    "origin-load",
    "no-replacement-receipt",
    "changes-hands-once",
];

impl Case {
    pub(crate) fn watch(&mut self) -> u8 {
        self.plane.borrow_mut().deadline = None;
        let command = Command::Watch {
            operator: self.write_operator(),
            evidence: self.evidence.clone().into_os_string(),
        };
        let mut record = Record::new(self.delivered);
        self.in_context_on(&mut record, |cx| entry(&command, cx))
    }

    /// The judge's record of this case's marks beside the held fixture's collections, sealed
    /// behind the run window's end.
    fn record(&mut self) -> Value {
        let root = self.copy(&[], &[]);
        let evidence = self.sealed_load(&root);
        let profiles = fs::read(tree().join("scripts/fis-profiles.json")).expect("the profiles");
        let profiles = parse_input(&profiles, "the profiles").expect("the profiles parse");
        judge(&evidence, &met(), &profiles).unwrap_or_else(|refusal| panic!("{refusal}"))
    }

    /// The last line `watch` printed and the calls it made, for a watch that wrote no mark.
    fn assert_unwritten(&mut self, opening: &str, seen: &str) {
        let (calls, printed) = (self.log().len(), self.stdout().len());
        assert_eq!(self.watch(), 1, "{}", self.output());
        assert!(!self.marks().contains_key("watch"), "{:?}", self.marks());
        let stdout = self.stdout();
        let line = stdout[printed..].trim_end_matches('\n');
        let expected = format!("host-stop-controller: {opening}the watch is unwritten: {seen}");
        assert!(line.starts_with(&expected), "{line}");
        assert_eq!(self.ops()[calls], CALLER, "{line}");
    }
}

fn detail(record: &Value, rule: &str) -> Vec<String> {
    let Value::Array(lines) = member(member(member(record, "rules"), rule), "detail") else {
        panic!("a rule's detail is a list")
    };
    lines.iter().map(super::plain).collect()
}

fn unread(end: f64) -> String {
    format!(
        "no read shows the target stopped at {end}, the run window's end plus the clock error: "
    )
}

/// The run window ends at 400 with no clock error, and the plane's target was launched at 0. The
/// watch counts each read of a stopped target whose record dates that launch, ends at its first
/// read at or after 400, and its mark turns the judge's eight open rules from unobserved to held.
#[test]
fn watch_reads_the_stopped_target_to_the_run_windows_end_and_writes_its_mark_once() {
    let mut case = Case::new("watch-held");
    assert_eq!(case.run(), 0, "{}", case.output());
    let unwatched = case.record();
    let absent = "no injection/watch.json reads the target stopped to the end of observation 400";
    for rule in OPEN {
        assert_eq!(
            text_of(member(member(&unwatched, "rules"), rule), "result"),
            "unobserved"
        );
        assert_eq!(detail(&unwatched, rule), [absent], "{rule}");
    }
    assert_eq!(text_of(&unwatched, "verdict"), "INCONCLUSIVE");

    let mut case = Case::new("watch-held-watched");
    assert_eq!(case.run(), 0, "{}", case.output());
    let calls = case.log().len();
    assert_eq!(case.watch(), 0, "{}", case.output());
    assert_eq!(case.stderr(), "");
    let marks = case.marks();
    let watch = &marks["watch"];
    let Value::Object(fields) = watch else {
        panic!("the watch is an object")
    };
    let keys: Vec<String> = fields.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["from", "instance", "reads", "state", "to"]);
    assert_eq!(text_of(watch, "instance"), TARGET);
    assert_eq!(text_of(watch, "state"), "stopped");
    let log = case.log();
    let reads: Vec<f64> = log[calls..]
        .iter()
        .filter(|logged| logged.op == STATUS)
        .map(|logged| logged.wall.expect("a status read answered"))
        .collect();
    let (end, error) = window_end();
    let (from, to) = (time_of(watch, "from"), time_of(watch, "to"));
    assert_eq!((from, to), (reads[0], reads[reads.len() - 1]));
    assert!(time(&marks["stopped"]) <= from, "{watch:?}");
    assert!(
        reads[reads.len() - 2] < end + error && end + error <= to,
        "{reads:?}"
    );
    assert_eq!(member(watch, "reads"), &Value::Integer(reads.len().into()));
    let mut expected = vec![CALLER.to_owned()];
    for _ in &reads {
        expected.extend([STATUS.to_owned(), RECORD.to_owned()]);
    }
    assert_eq!(case.ops()[calls..], expected[..]);
    let line = format!(
        "host-stop-controller: {TARGET} read stopped {} times from {from:?} to {to:?}, at or after \
         {end}, the run window's end plus the clock error\n",
        reads.len()
    );
    assert!(case.stdout().ends_with(&line), "{}", case.stdout());
    let (calls, printed) = (case.log().len(), case.output().len());
    assert_eq!(case.watch(), 2, "{}", case.output());
    assert!(
        case.output()[printed..].contains("injection/watch.json exists: the watch is written once"),
        "{}",
        case.output()
    );
    assert_eq!(case.log().len(), calls, "a refused watch makes no call");
    let watched = case.record();
    for rule in OPEN {
        assert_eq!(
            text_of(member(member(&watched, "rules"), rule), "result"),
            "held",
            "{rule}"
        );
    }
    assert_eq!(text_of(&watched, "verdict"), "HELD");
}

fn time_of(mark: &Value, key: &str) -> f64 {
    match member(mark, key) {
        Value::Float(at) => *at,
        other => panic!("{other:?} is a wall reading"),
    }
}

/// A target that reads `running` at the watch's third status read ends the watch with no mark, and
/// so does one that reads `stopped` there with a launch dated behind the stopped report: a watch
/// that read the status alone would count the second.
#[test]
fn a_target_that_ran_again_ends_the_watch_with_no_mark() {
    for (label, state, seen) in [
        ("watch-running", "running", "the target reads {"),
        (
            "watch-relaunched",
            "stopped",
            "the target's record dates its last launch at ",
        ),
    ] {
        let mut case = Case::new(label);
        assert_eq!(case.run(), 0, "{}", case.output());
        let started = Action::Hook(Box::new(move |plane: &mut State| {
            let t = plane.t;
            let target = plane.instances.get_mut(TARGET).expect("the target");
            target.state = state.to_owned();
            target.launched = t;
            Action::Answer
        }));
        case.plane
            .borrow_mut()
            .script(STATUS, vec![Action::Answer, Action::Answer, started]);
        let calls = case.log().len();
        let (end, error) = window_end();
        case.assert_unwritten(&unread(end + error), seen);
        let statuses = case.ops()[calls..]
            .iter()
            .filter(|op| *op == STATUS)
            .count();
        assert_eq!(
            statuses, 3,
            "{label}: the watch ends at the read that shows the start"
        );
    }
}

/// A signal stored during the poll and status reads that fail to the watch's bound each end the
/// watch at exit 1 with no mark.
#[test]
fn a_signal_and_a_bound_without_a_read_end_the_watch_with_no_mark() {
    let mut case = Case::new("watch-signal");
    assert_eq!(case.run(), 0, "{}", case.output());
    let delivered = case.delivered;
    let signalled = Action::Hook(Box::new(move |_: &mut State| {
        delivered.deliver(Signal::Terminate);
        Action::Answer
    }));
    case.plane
        .borrow_mut()
        .script(STATUS, vec![Action::Answer, signalled]);
    case.assert_unwritten("signal SIGTERM: ", "the target reads {");

    let mut case = Case::new("watch-bound");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.plane
        .borrow_mut()
        .script(STATUS, (0..200).map(|_| Action::Refuse).collect());
    let calls = case.log().len();
    let (end, error) = window_end();
    case.assert_unwritten(&unread(end + error), "a read failed: ");
    let bound = super::stop_run::operator_seconds(&case, "deadline_seconds");
    assert!(
        case.plane.borrow().wall() >= end + error + bound,
        "{}",
        case.output()
    );
    let refused = case.ops()[calls..]
        .iter()
        .filter(|op| *op == STATUS)
        .count();
    assert!(refused < 200, "each status read of the watch was refused");
}

/// `watch` refuses evidence with no shown stop, with a restoration or with a seal, each before any
/// call.
#[test]
fn watch_refuses_evidence_without_a_shown_stop_and_evidence_restored_or_sealed() {
    let refused = |case: &mut Case, reason: &str| {
        let (calls, printed) = (case.log().len(), case.output().len());
        assert_eq!(case.watch(), 2, "{}", case.output());
        let output = case.output();
        assert!(
            output[printed..].contains(reason),
            "{reason:?} in {}",
            &output[printed..]
        );
        assert_eq!(case.log().len(), calls, "a refused watch makes no call");
        assert!(!case.marks().contains_key("watch"));
    };
    let mut case = Case::new("watch-unrun");
    refused(&mut case, "is no directory: no stop to watch");

    let mut case = Case::new("watch-unshown");
    case.plane.borrow_mut().stop_after = None;
    assert_eq!(case.run(), 1, "{}", case.output());
    refused(
        &mut case,
        "injection/stopped.json is missing: watch follows a stop that was shown",
    );

    let mut case = Case::new("watch-restored");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.start_target(0);
    assert_eq!(case.restore(None), 0, "{}", case.output());
    refused(
        &mut case,
        "injection/restoration.json exists: the target was started again",
    );

    let mut case = Case::new("watch-sealed");
    assert_eq!(case.run(), 0, "{}", case.output());
    let root = case.copy(&[], &[]);
    let _ = case.sealed_load(&root);
    fs::copy(
        root.join("injection/collected.json"),
        case.evidence.join("injection/collected.json"),
    )
    .expect("the seal is copied");
    refused(
        &mut case,
        "injection/collected.json exists: the seal names each mark",
    );

    let mut case = Case::new("watch-aborted");
    case.faulted(flip("gd2-guardrail-5", "ALARM"), false);
    assert_eq!(case.run(), 1, "{}", case.output());
    let marks = case.marks();
    assert!(
        marks.contains_key("stopped") && marks.contains_key("abort"),
        "{marks:?}"
    );
    refused(
        &mut case,
        "injection/abort.json exists: watch follows a run that ended with no abort",
    );
}

#[test]
fn watch_reads_the_stop_request_in_the_directory_it_locked() {
    let mut case = Case::new("watch-swapped");
    assert_eq!(case.run(), 0, "{}", case.output());
    let injection = case.evidence.join("injection");
    let first = case.scratch.0.join("injection-first");
    let (at, aside) = (injection.clone(), first.clone());
    let mut swapped = false;
    case.plant(Box::new(move |_, step| {
        if !swapped && matches!(step, Step::OpenDirectory) {
            swapped = true;
            fs::rename(&at, &aside).expect("the run's directory is moved away");
            fs::create_dir(&at).expect("another directory takes the name");
            for mark in ["roles.json", "stopped.json"] {
                fs::copy(aside.join(mark), at.join(mark)).expect("the mark is copied");
            }
        }
        None
    }));
    let (calls, printed) = (case.log().len(), case.output().len());
    assert_eq!(case.watch(), 2, "{}", case.output());
    let output = case.output();
    assert!(
        output[printed..].contains("injection/stop.json"),
        "{}",
        &output[printed..]
    );
    assert_eq!(case.log().len(), calls, "a refused watch makes no call");
    for directory in [&injection, &first] {
        assert!(
            !directory.join("watch.json").exists(),
            "{}",
            directory.display()
        );
    }
}

fn replaced(injection: &std::path::Path, aside: &std::path::Path) {
    fs::rename(injection, aside).expect("the locked directory is moved away");
    fs::create_dir(injection).expect("another directory takes the name");
    for mark in ["roles.json", "stop.json", "stopped.json"] {
        fs::copy(aside.join(mark), injection.join(mark)).expect("the mark is copied");
    }
}

#[test]
fn watch_writes_its_mark_in_the_directory_it_locked() {
    let mut case = Case::new("watch-moved");
    assert_eq!(case.run(), 0, "{}", case.output());
    let injection = case.evidence.join("injection");
    let first = case.scratch.0.join("injection-first");
    let (at, aside) = (injection.clone(), first.clone());
    let moved = Action::Hook(Box::new(move |_: &mut State| {
        replaced(&at, &aside);
        Action::Answer
    }));
    case.plane
        .borrow_mut()
        .script(STATUS, vec![Action::Answer, moved]);
    let command = Command::Watch {
        operator: case.write_operator(),
        evidence: case.evidence.clone().into_os_string(),
    };
    let mut record = Record::new(case.delivered);
    let code = case.in_context_on(&mut record, |cx| entry(&command, cx));
    assert_eq!(code, 0, "{}", case.output());
    assert!(first.join("watch.json").exists(), "{}", case.output());
    assert!(!injection.join("watch.json").exists(), "{}", case.output());
}

#[test]
fn watch_looks_its_marks_up_in_the_directory_it_locked() {
    let mut case = Case::new("watch-redirected");
    assert_eq!(case.run(), 0, "{}", case.output());
    let injection = case.evidence.join("injection");
    fs::write(injection.join("collected.json"), b"{}\n").expect("a seal stands");
    let first = case.scratch.0.join("injection-first");
    let (at, aside) = (injection.clone(), first.clone());
    let mut swapped = false;
    case.plant(Box::new(move |_, step| {
        let looked = matches!(step, Step::Lstat(path) if path.ends_with("watch.json"));
        if !swapped && looked {
            swapped = true;
            replaced(&at, &aside);
            fs::remove_file(at.join("collected.json")).ok();
        }
        None
    }));
    let (calls, printed) = (case.log().len(), case.output().len());
    let command = Command::Watch {
        operator: case.write_operator(),
        evidence: case.evidence.clone().into_os_string(),
    };
    let mut record = Record::new(case.delivered);
    let code = case.in_context_on(&mut record, |cx| entry(&command, cx));
    let output = case.output();
    assert_eq!(code, 2, "{output}");
    assert!(
        output[printed..].contains("injection/collected.json exists"),
        "{}",
        &output[printed..]
    );
    assert_eq!(case.log().len(), calls, "a refused watch makes no call");
    for directory in [&injection, &first] {
        assert!(
            !directory.join("watch.json").exists(),
            "{}",
            directory.display()
        );
    }
}

fn status_reads(case: &Case, calls: usize) -> Vec<f64> {
    case.log()[calls..]
        .iter()
        .filter(|logged| logged.op == STATUS)
        .map(|logged| logged.wall.expect("a status read answered"))
        .collect()
}

#[test]
fn a_record_of_another_state_ends_the_watch_whether_or_not_it_dates_a_launch() {
    let mut case = Case::new("watch-pending");
    assert_eq!(case.run(), 0, "{}", case.output());
    let pending = |mut reply: Value| {
        let row = instance_row(&mut reply);
        row.insert("State", value(r#"{"Code": 0, "Name": "pending"}"#));
        row.remove("LaunchTime");
        reply
    };
    case.plane.borrow_mut().shape(
        RECORD,
        vec![Box::new(|reply: Value| reply), Box::new(pending)],
    );
    let calls = case.log().len();
    let (end, error) = window_end();
    case.assert_unwritten(&unread(end + error), "the target's record reads pending");
    assert_eq!(status_reads(&case, calls).len(), 2, "{}", case.output());
}

#[test]
fn a_wall_reading_that_is_not_at_or_after_the_stopped_report_ends_the_watch() {
    for (label, step, shown) in [
        (
            "watch-nan",
            f64::NAN,
            " at nan, not at or after the stopped report at ",
        ),
        (
            "watch-back",
            -1000.0,
            ", not at or after the stopped report at ",
        ),
    ] {
        let mut case = Case::new(label);
        assert_eq!(case.run(), 0, "{}", case.output());
        let stepped = Action::Hook(Box::new(move |plane: &mut State| {
            plane.step = step;
            Action::Answer
        }));
        let back = Action::Hook(Box::new(|plane: &mut State| {
            plane.step = 0.0;
            Action::Answer
        }));
        case.plane
            .borrow_mut()
            .script(STATUS, vec![Action::Answer, stepped, back]);
        let calls = case.log().len();
        let (end, error) = window_end();
        case.assert_unwritten(&unread(end + error), "the target reads {");
        assert!(case.stdout().contains(shown), "{label}: {}", case.stdout());
        let statuses = case.ops()[calls..]
            .iter()
            .filter(|op| *op == STATUS)
            .count();
        assert_eq!(statuses, 2, "{label}: {}", case.output());
    }
}

#[test]
fn a_launch_is_before_the_stopped_report_where_its_whole_second_ends_the_skew_ahead_of_it() {
    let skew = SKEW_SECONDS as f64;
    for (label, ahead, counted) in [
        ("watch-launch-edge", skew + 1.0, true),
        ("watch-launch-inside", skew + 0.75, false),
    ] {
        let mut case = Case::new(label);
        case.plane.borrow_mut().call_seconds = 0.25;
        assert_eq!(case.run(), 0, "{}", case.output());
        let stopped = time(&case.marks()["stopped"]);
        case.plane
            .borrow_mut()
            .instances
            .get_mut(TARGET)
            .expect("the target")
            .launched = stopped - ahead;
        let calls = case.log().len();
        if counted {
            assert_eq!(case.watch(), 0, "{label}: {}", case.output());
            assert!(case.marks().contains_key("watch"), "{label}");
            continue;
        }
        let (end, error) = window_end();
        let seen = format!(
            "the target's record dates its last launch at {}, less than {} s before the stopped \
             report at {}",
            repr_float(stopped - ahead),
            SKEW_SECONDS + 1,
            repr_float(stopped)
        );
        case.assert_unwritten(&unread(end + error), &seen);
        assert_eq!(status_reads(&case, calls).len(), 1, "{}", case.output());
    }
}

#[test]
fn the_watch_ends_at_the_exact_sum_of_the_run_windows_end_and_the_clock_error() {
    let mut case = Case::new("watch-exact");
    case.repackage(|p| set(p, &["clock_error_seconds"], value("0.10000000000000002")));
    assert_eq!(case.run(), 0, "{}", case.output());
    let mut moved = false;
    case.plane.borrow_mut().after = Some(Box::new(move |state: &mut State, op: &str| {
        if op == STATUS && !moved && state.t >= 394.0 {
            moved = true;
            state.t = 400.1;
        }
    }));
    let calls = case.log().len();
    assert_eq!(case.watch(), 0, "{}", case.output());
    let reads = status_reads(&case, calls);
    let at = reads
        .iter()
        .position(|read| *read == 400.1)
        .expect("a status read dated 400.1");
    assert_eq!(reads.len(), at + 2, "{reads:?}");
    assert_eq!(time_of(&case.marks()["watch"], "to"), reads[at + 1]);
}

#[test]
fn a_watch_started_behind_the_cutoff_ends_within_deadline_seconds_of_its_start() {
    let (end, error) = window_end();
    let mut case = Case::new("watch-late");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.advance_to(end + error + 50.0);
    let start = case.plane.borrow().t;
    {
        let mut plane = case.plane.borrow_mut();
        plane.script(CALLER, vec![Action::Delay(20.0)]);
        plane.script(STATUS, (0..200).map(|_| Action::Refuse).collect());
    }
    case.assert_unwritten(&unread(end + error), "a read failed: ");
    let bound = operator_seconds(&case, "deadline_seconds");
    let ended = case.plane.borrow().t;
    assert!(
        start + bound <= ended && ended < start + bound + 1.0,
        "the watch started at {start} and ended at {ended} under a bound of {bound} s"
    );

    let mut case = Case::new("watch-late-read");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.advance_to(end + error + 50.0);
    assert_eq!(case.watch(), 0, "{}", case.output());
    let marks = case.marks();
    let watch = &marks["watch"];
    assert_eq!(member(watch, "reads"), &Value::Integer(1_usize.into()));
    assert_eq!(time_of(watch, "from"), time_of(watch, "to"));
}

#[test]
fn a_wall_clock_stepped_ahead_ends_no_watch_before_the_monotonic_clock_nears_the_cutoff() {
    let mut case = Case::new("watch-stepped");
    assert_eq!(case.run(), 0, "{}", case.output());
    let stepped = Action::Hook(Box::new(|plane: &mut State| {
        plane.step = 300.0;
        Action::Answer
    }));
    case.plane
        .borrow_mut()
        .script(STATUS, vec![Action::Answer, stepped]);
    assert_eq!(case.watch(), 0, "{}", case.output());
    let (end, error) = window_end();
    let ended = case.plane.borrow().t;
    assert!(
        ended >= end + error - SKEW_SECONDS as f64,
        "the watch ended at {ended} on the plane's clock"
    );
}

fn refused_before(case: &mut Case, calls: &[&str], reason: &str) {
    let (made, printed) = (case.log().len(), case.output().len());
    assert_eq!(case.watch(), 2, "{}", case.output());
    let output = case.output();
    assert!(
        output[printed..].contains(reason),
        "{reason:?} in {}",
        &output[printed..]
    );
    assert_eq!(case.ops()[made..], *calls, "{output}");
    assert!(!case.marks().contains_key("watch"), "{output}");
}

#[test]
fn watch_holds_the_lock_and_refuses_another_caller_and_another_package() {
    let mut case = Case::new("watch-held-lock");
    assert_eq!(case.run(), 0, "{}", case.output());
    let injection = case.evidence.join("injection");
    let held = free_lock(&injection);
    case.contended.set(true);
    refused_before(
        &mut case,
        &[],
        "is held by a run, watch, restore or seal that has not ended",
    );
    case.contended.set(false);
    drop(held);
    let (probed, taken) = (injection.clone(), Rc::new(Cell::new(None)));
    let seen = Rc::clone(&taken);
    case.plant(Box::new(move |_, step| {
        if links(step, "watch.json") {
            seen.set(Some(taken_now(&probed)));
        }
        None
    }));
    assert_eq!(case.watch(), 0, "{}", case.output());
    assert_eq!(
        taken.get(),
        Some(true),
        "the lock is held at the mark's link"
    );
    drop(free_lock(&injection));

    let mut case = Case::new("watch-caller");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.plane.borrow_mut().arn = "arn:another".to_owned();
    refused_before(&mut case, &[CALLER], "the caller is arn:another, not ");

    let mut case = Case::new("watch-roles-digest");
    assert_eq!(case.run(), 0, "{}", case.output());
    let roles = case.evidence.join("injection/roles.json");
    let other = fs::read_to_string(&roles)
        .expect("the roles mark reads")
        .replacen("\"package_sha256\": \"3", "\"package_sha256\": \"4", 1);
    fs::write(&roles, other).expect("the roles mark is rewritten");
    refused_before(
        &mut case,
        &[],
        "injection/roles.json names another package than the approval's",
    );

    let mut case = Case::new("watch-package");
    assert_eq!(case.run(), 0, "{}", case.output());
    let copy = case.evidence.join("package.json");
    let mut bytes = fs::read(&copy).expect("the copy reads");
    bytes.push(b'\n');
    fs::write(&copy, bytes).expect("the copy is rewritten");
    refused_before(
        &mut case,
        &[],
        "package.json holds other bytes than the approval's package",
    );
}

#[test]
fn a_stopped_report_dated_behind_watchs_start_is_refused_in_watchs_name() {
    let mut case = Case::new("watch-start");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.plane.borrow_mut().step = -1000.0;
    refused_before(&mut case, &[], ", after watch's start ");
}

#[test]
fn a_watch_whose_marks_write_fails_ends_at_exit_1_with_no_mark() {
    let mut case = Case::new("watch-unwritten");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.fail_once(libc::EIO, |step| links(step, "watch.json"));
    let printed = case.stderr().len();
    assert_eq!(case.watch(), 1, "{}", case.output());
    assert_eq!(
        case.stderr()[printed..],
        *"host-stop-controller: watch.json is unwritten: [Errno 5] Input/output error\n"
    );
    assert!(!case.marks().contains_key("watch"), "{:?}", case.marks());
    assert_eq!(
        case.watch(),
        0,
        "a second watch writes the mark: {}",
        case.output()
    );
}
