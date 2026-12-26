//! The cases of `watch`: each runs the controller's `run` over the case's plane, then `watch`, which
//! polls the stopped target to the run window's end plus the clock error and writes
//! `injection/watch.json`.

use std::fs;

use kestrike_tools::gameday::{judge, parse_input};
use kestrike_tools::host_stop::{Record, Signal};
use kestrike_tools::host_stop_controller::{Command, entry};
use kestrike_tools::json::Value;

use super::plane::{Action, CALLER, RECORD, STATUS, State};
use super::sealing::{judged, window_end};
use super::stop_run::time;
use super::{Case, member, text_of};
use crate::host_stop_support::{TARGET, met, tree};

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
    let _ = judged(&root);
    refused(
        &mut case,
        "injection/collected.json exists: the seal names each mark",
    );
}
