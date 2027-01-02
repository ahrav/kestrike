//! The lane's judge credits a receipt only beside the files it reads from the receipt's place: the
//! two transcripts of
//! each case in the receipt's own directory, and the exit event the case records, in the observer's
//! log `observer/<episode>.jsonl` of the directory that holds that directory. Most cases run the
//! fixture's role to a receipt the judge credits, then change one of those files behind the run
//! and judge the same receipt again, or run the role again with no observer directory and judge
//! the second receipt. Others start from a receipt that the judge refuses as the lane left it,
//! and change that receipt alone: a release that printed no line, a read behind a case that
//! failed, was refused or gave another digest, runs of a role that are mixed in one receipt, and
//! a role the lane ended on a signal. The cases of the helper that sends that signal judge no
//! receipt.
//!
//! A release case ends with no mappings file, and the judge takes the null end digest of its receipt
//! only where the observer's log holds the case's two observations of the record the lane read,
//! between the start event and the exit event the case records, and the case's own transcripts
//! print the line of each of the two observations once with the recorded digest. The release cases
//! run the lane's release role, then change the receipt alone, the log alone or one of the two
//! transcripts alone, or run the role twice under one episode and give the second run's receipt the
//! first run's two events, then its start event and then its exit event too.
//!
//! A release is also held to its own run. The lane writes one word for a run into the run
//! directory, as the file `invocation`, and into each event the run appends, and the judge asks
//! the release's start event, its two observations and its exit event for the word of the
//! receipt's directory; it asks the entry for the two observations as the log holds them, once
//! each among the events the order judge reads; and it asks one transcript that prints both
//! lines for the selection's ahead of the release's. Five cases change one thing behind a run:
//! they give an unobserved run's receipt the events of an observed one, trade the two
//! observations' ordinals or plant the release's name under `ready` beneath a chain that names
//! the release first, trade the two lines of one transcript, and take the word out of the
//! directory, out of the events or out of both. Three cases more run a second, ordinary case
//! in the release's role: the judge holds an event of a release's name in every entry of a
//! role that records a release to the log and to the word, credits a chain by the events that
//! the log holds for each case, and leaves a refusal that stood its sentence.
//!
//! The judge credits a role only where the lane appended its `end` event with the status 0 and
//! with the ordinal of the role's last exit event as its `last_exit`: the
//! lane appends that event, with the role's code, behind the last case and the receipt's last
//! write, and the
//! judge holds the receipt to that event in the log. This holds for a role whose run alone
//! appends to the log: another run of the role that appends at the same time can take a whole
//! run's credit, and gives no credit to a run that ended otherwise. Of the cases of the role's
//! end,
//! one ends a role on a signal behind its last case and rewrites the receipt's two summary
//! lines, one cuts or changes the `end` event of a credited run, one cuts or changes the link
//! of that event, and the others hold the helper
//! that sends that signal: to a process only where it carries the fixture's state, to threads
//! whose masks it has read, and to reads that wait on no FIFO.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::text::Text;

use super::fixture::{ROW, STATE, State, at, parsed, text};
use super::ways_out::{
    KEPT, OTHER_SHA256, RECORD_SHA256, RELEASE, RELEASE_CASE, RELEASES, release_ending,
    release_state, runnable,
};
use super::{integer, member, packages};
use crate::process_support::{Pinned, answered, marker};
use crate::restart::executable;

/// `credited` runs the controller-reset role with its observer directory at the sweep's default
/// place, and returns the state, the case's ID and the receipt's path once the judge has credited
/// the receipt with its transcripts and its exit event as the run left them.
fn credited() -> (State, &'static str, String, PathBuf) {
    let (mut state, profile) = runnable();
    let observer = state.observer();
    let ran = state.lane(profile, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let whole = state.judge(profile, &[&receipt]);
    let line = format!("{profile}: credited on platform row {ROW}\n");
    assert_eq!(whole, (0, line), "the whole receipt");
    let [reset, _] = packages();
    (state, profile, reset.case, receipt)
}

/// Every unlock of a file's lock fails in the role's process, so each append of the lane to
/// the observer's log writes its event's whole line and then fails at its unlock: the start
/// event, the four observations, the exit event and the role's `end` event. An event whose
/// line stands in the log is an event the lane recorded: the role exits 0, the log holds each
/// of the seven events once, and the judge credits the receipt beside that log, which holds
/// the receipt's copy of the start event and of the exit event in every member and the
/// `end` event that names that exit event. A lane that takes such an append for an event it
/// could not record ends this role with the status 2 at its start event, beside a start event
/// in the log, and one that appends such an event again leaves two of a kind there.
#[test]
fn a_run_whose_every_append_failed_at_its_unlock_behind_the_event_s_line_keeps_the_judge_s_credit()
{
    let (mut state, profile) = runnable();
    state.refuse_unlocks();
    let observer = state.observer();
    let ran = state.lane(profile, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let line = format!("{profile}: credited on platform row {ROW}\n");
    assert_eq!(state.judge(profile, &[&receipt]), (0, line));
    let log = PathBuf::from(observer).join("e7.jsonl");
    let log = fs::read_to_string(log).expect("the observer's log reads");
    let kinds: Vec<Value> = log
        .lines()
        .map(|event| member(&parsed(event), "kind"))
        .collect();
    let expected = [
        "start", "observed", "observed", "observed", "observed", "exit", "end",
    ];
    assert_eq!(kinds, expected.map(text));
}

#[test]
fn a_receipt_whose_standard_error_transcript_was_removed_behind_the_run_is_refused() {
    let (mut state, profile, case, receipt) = credited();
    let run = receipt.parent().expect("the receipt stands in a directory");
    let run = fs::canonicalize(run).expect("the run directory resolves");
    let transcript = run.join(format!("{}.stderr", case.replace("::", "-")));
    fs::remove_file(&transcript).expect("the run left the transcript beside its receipt");
    let at = Text::from_os(transcript.as_os_str()).repr();
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} has no standard \
         error transcript at {at}: No such file or directory (os error 2)\n"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, refused),
        "the standard error transcript is removed behind the run"
    );
}

/// The role runs again under the same episode with no observer directory. Its receipt stands in a
/// run directory of its own beside the first, its case records no exit event, and the first run's
/// exit event, of the same status, still stands in the log at the default place. The judge refuses
/// the second receipt: the log must hold the exit event of the receipt's own run, and a judge that
/// takes any exit event of the case's episode, role and status credits here.
#[test]
fn a_receipt_of_a_second_run_with_no_observer_is_refused_beside_the_first_run_s_exit_event() {
    let (mut state, profile, case, first) = credited();
    let ran = state.lane(profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let second = ran.receipt_path();
    assert_ne!(second, first, "the second run has a directory of its own");
    assert_eq!(
        second.parent().and_then(|run| run.parent()),
        first.parent().and_then(|run| run.parent())
    );
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} records no exit \
         event of its run: its end is None\n"
    );
    assert_eq!(
        state.judge(profile, &[&second]),
        (1, refused),
        "the second run wrote no exit event"
    );
}

/// The role runs whole and is then started again under the same episode, where the registry
/// check refuses it: the lane opens no run for the second start and appends the role's `end`
/// event of the status 2 behind the whole run's events, with no start and no exit event. The
/// whole run's receipt, judged alone, keeps its credit: its own `end` event of the status 0
/// stands first behind its last exit event, and a receipt alone is not asked whether the log
/// holds more than one attempt of its role. A judge that takes the role's last `end` event
/// refuses here, and so does one that holds a receipt alone to one `end` event of its role.
#[test]
fn a_whole_run_s_receipt_judged_alone_keeps_its_credit_beside_a_later_refusal_s_end_event() {
    let (mut state, profile, _, receipt) = credited();
    let observer = state.observer();
    let refusal = "the registry was refused: a fixed answer";
    fs::write(state.at("refusal"), refusal).expect("the refusal is written");
    let ran = state.lane(profile, &["--observer", &observer]);
    let line = format!("{profile}/owner: not credited: {refusal}\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (2, line.as_str()),
        "{}",
        ran.err
    );
    let events = fs::read_to_string(log_of(&receipt)).expect("the observer's log reads");
    let events: Vec<Object> = events.lines().map(parsed).collect();
    let ends = events
        .iter()
        .filter(|event| member(event, "kind") == text("end"));
    let statuses: Vec<Value> = ends.map(|end| member(end, "status")).collect();
    assert_eq!(
        statuses,
        [integer(0), integer(2)],
        "the two attempts' end events"
    );
    let last = events.last().expect("the log holds an event");
    assert_eq!(
        member(last, "status"),
        integer(2),
        "the refusal's event stands last"
    );
    let line = format!("{profile}: credited on platform row {ROW}\n");
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (0, line),
        "the whole run's receipt alone, beside the refused attempt's end event"
    );
}

#[test]
fn a_receipt_whose_exit_event_s_status_was_changed_in_the_observer_s_log_is_refused() {
    let (mut state, profile, case, receipt) = credited();
    let log = PathBuf::from(state.observer()).join("e7.jsonl");
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let exit = events
        .lines()
        .find(|line| line.contains(r#""kind": "exit""#));
    let exit = exit.expect("the log holds the case's exit event");
    let changed = exit.replacen(r#""status": 0"#, r#""status": 1"#, 1);
    assert_ne!(changed, exit, "the exit event recorded the status 0");
    fs::write(&log, events.replacen(exit, &changed, 1)).expect("the log is written");
    let refused = format!(
        "{profile}: not credited: role owner uncredited by its run's files: {case} exited 0 by its \
         receipt and 1 by its exit event\n"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, refused),
        "the exit event's status is changed in the observer's log"
    );
}

/// The names of the two events a release case prints, in the case's order.
const RELEASED: [&str; 2] = ["mappings-selected", "mappings-released"];

/// The judge's line for the release role's receipt.
fn release_credited() -> String {
    format!("{RELEASE}: credited on platform row {ROW}\n")
}

/// The judge's line for a release case whose null end digest the observer's log `log` does not
/// bear out, where `event` is the first of the case's two events that the log does not hold in its
/// place.
fn unreleased(log: &Path, event: &str) -> String {
    let log = Text::from_os(log.as_os_str()).repr();
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none: the \
         observer's log {log} does not hold one observation '{event}' of the case with the \
         recorded digest, the selection behind the case's start and ahead of the release, and both \
         ahead of the case's exit\n"
    )
}

/// The judge's line for a release case whose own transcripts do not print the line of the
/// observation `event` once with the recorded digest.
fn unprinted(event: &str) -> String {
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none: the \
         case's transcripts do not print the observation '{event}' once, with the recorded \
         digest\n"
    )
}

/// The observer's log of the episode `e7` as the judge joins its path from `receipt`: from the
/// receipt's own directory, behind every link.
fn log_of(receipt: &Path) -> PathBuf {
    let run = receipt.parent().expect("the receipt stands in a directory");
    let run = fs::canonicalize(run).expect("the run directory resolves");
    run.join("../observer/e7.jsonl")
}

/// The first recorded case of the `hardware` section of the receipt `whole`.
fn first_case(whole: &mut Object) -> &mut Object {
    let Some(Value::Array(cases)) = at(whole, "hardware").get_mut("cases") else {
        panic!("the section holds its cases")
    };
    let Some(Value::Object(case)) = cases.first_mut() else {
        panic!("the section's first case is an object")
    };
    case
}

/// `kept` runs the release role over a stand-in that runs `steps`, as [`release_state`] takes
/// them, and leaves the record at its path behind the release, by [`KEPT`]. The lane credits the
/// role and its read behind the case finds the record, so the entry holds the recorded digest as
/// its `mappings_after` and no `mappings_unread`, and the exit event holds none. `kept` returns
/// the state and the receipt's path.
fn kept(steps: &str) -> (State, PathBuf) {
    let mut state = release_ending(&format!("{}{steps}", KEPT[0]), KEPT[1]);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let case = first_case(&mut whole);
    assert_eq!(member(case, "mappings_after"), text(RECORD_SHA256));
    assert_eq!(case.get("mappings_unread"), None);
    (state, receipt)
}

/// A release case that prints no line leaves a null end digest, an entry with no event and a log
/// with no observation of a record, and the judge refuses its receipt by the pass's own sentence.
/// The receipt alone is then given the release's two events, each an observation of the receipt's
/// role, profile and episode for the case, under an ordinal the log does not hold, with the
/// recorded digest as its detail: the pass over the receipt's own values now finds the release, and
/// the judge still refuses, by the log, which holds neither observation and stands as the run left
/// it. A second run's stand-in prints no line either and leaves the record at its path behind
/// the release, so the lane reads the recorded digest behind the case: the pass finds the two
/// digests equal, and the judge refuses, by the log, in words
/// that name the case a release by its declared inputs, since the manifest declares it one
/// whatever end digest its receipt records. Neither stand-in prints an observation line, though
/// each prints its passing summary, so a judge that holds no release to the log finds no defect
/// of the log and refuses both receipts by
/// the transcripts' line: the case rejects it by the words of the log's line, to which it holds
/// each judgment whole. The rows do not tell every judge that takes the two events from the
/// receipt: the events planted in the first receipt hold ordinals past the run's exit event,
/// and the second receipt holds none, so such a judge that still orders the events gives the
/// log's words for both. The case of the two observations' place in the log, which changes the
/// log alone, tells that judge. A judge that holds a release to neither the log nor its
/// transcripts
/// credits the edited receipt, and one that holds a release to the two only where its end digest
/// is null credits the second run's.
#[test]
fn a_release_s_two_events_written_into_the_receipt_alone_earn_no_credit() {
    let mut state = release_state("");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    let receipt = ran.receipt_path();
    let by_the_pass = format!(
        "{RELEASE}: not credited: role owner uncredited by its evidence: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none\n"
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, by_the_pass),
        "the case printed no line"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    assert!(
        !events.contains("mappings-"),
        "the log holds no observation of a record: {events}"
    );
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let mut whole = parsed(&recorded);
    let case = first_case(&mut whole);
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    let Value::Object(start) = member(case, "start") else {
        panic!("the case records its start event: {case:?}")
    };
    let written = (1000..).zip(RELEASED).map(|(ordinal, name)| {
        let mut event = start.clone();
        event.insert("kind", text("observed"));
        event.insert("ordinal", integer(ordinal));
        event.insert("name", text(name));
        event.insert("detail", text(RECORD_SHA256));
        event.insert("case", text(RELEASE_CASE));
        event.insert("after", Value::Object(Object::new()));
        Value::Object(event)
    });
    case.insert("observed", Value::Array(written.collect()));
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unreleased(&log, RELEASED[0])),
        "the two events stand in the receipt alone"
    );
    let (mut state, receipt) = kept("");
    let log = log_of(&receipt);
    let declared = unreleased(&log, RELEASED[0]).replacen(
        "names a mappings file that has another digest at the case's end than before it, or none",
        "is a release by its declared inputs",
        1,
    );
    assert_ne!(declared, unreleased(&log, RELEASED[0]));
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, declared),
        "the record stands behind a release that printed no line"
    );
}

/// A release case that prints its two lines on the record the lane read is credited with the log
/// as its run left it: one observation of each name with the recorded digest, the selection behind
/// the case's start event and ahead of the release, and both ahead of the case's exit event. Each
/// change of the log alone then takes the credit, by a line that names the log and the first of
/// the two events the log no longer holds in its place: both observations gone; both retold as
/// events of another kind, of another role, of another profile, of another episode or of another
/// case; the release ahead of the selection; either observation with the digest of another record;
/// either observation twice; the release behind the case's exit event; and the selection ahead of
/// the case's start event. A log without the start event the case records takes the credit by a
/// line that names that event, and so does the receipt with its `start` set to null over the log
/// as the run left it. A second run whose stand-in prints the same two lines and leaves the
/// record at its path behind the release records the recorded digest as its end digest and no
/// `mappings_unread`, and keeps the credit: the release's files bear it out
/// whatever end digest the receipt records. The log and the first receipt put back as the run
/// left them credit again. A
/// judge that reads the two events from the receipt credits each changed log, one that reads the
/// log for the two names alone credits the retold events, one that compares no digest credits the
/// other record's, one that reads no order and no count credits the five changes of place and
/// count, one that takes the first selection and counts the release alone credits the selection
/// twice, one that bounds the two by the case's exit alone, or does so where the log holds no
/// start event of the case, credits the changes of the start, and one that skips the bound where
/// the receipt records no start event credits the receipt with the null `start`.
#[test]
fn a_release_keeps_its_credit_only_with_its_two_observations_in_their_place_in_the_log() {
    let mut state = release_state("selected=$(digest)\nreleased=$(digest)\n");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let log = log_of(&receipt);
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let whole = fs::read_to_string(&log).expect("the observer's log reads");
    let line = |holds: &str| {
        let mut lines = whole.lines().filter(|line| line.contains(holds));
        match (lines.next(), lines.next()) {
            (Some(line), None) => line,
            _ => panic!("the log holds one line with {holds}: {whole}"),
        }
    };
    let [selected, released] = RELEASED.map(|name| line(&format!(r#""name": "{name}""#)));
    let exit = line(r#""kind": "exit""#);
    let start = line(r#""kind": "start""#);
    let place = |line: &str| whole.find(line).expect("the line stands in the log");
    assert!(
        place(start) < place(selected)
            && place(selected) < place(released)
            && place(released) < place(exit),
        "the run's own order: {whole}"
    );
    let without = |line: &str| whole.replacen(&format!("{line}\n"), "", 1);
    let retold = |member: &str, recorded: &str, other: &str| {
        let from = format!(r#""{member}": "{recorded}""#);
        let to = format!(r#""{member}": "{other}""#);
        [selected, released]
            .iter()
            .fold(whole.clone(), |log, line| {
                let changed = line.replacen(&from, &to, 1);
                assert_ne!(&changed, line, "the observation holds its {member}");
                log.replacen(line, &changed, 1)
            })
    };
    let of_another_record = |line: &str| {
        let changed = line.replacen(RECORD_SHA256, OTHER_SHA256, 1);
        assert_ne!(changed, line, "the observation holds the recorded digest");
        whole.replacen(line, &changed, 1)
    };
    let other_case = format!("{RELEASE_CASE}_again");
    let changes = [
        (
            "neither observation",
            without(selected).replacen(&format!("{released}\n"), "", 1),
            RELEASED[0],
        ),
        (
            "both of another kind",
            retold("kind", "observed", "noted"),
            RELEASED[0],
        ),
        (
            "both of another role",
            retold("role", "owner", "owner-b"),
            RELEASED[0],
        ),
        (
            "both of another profile",
            retold("profile", RELEASE, "spdk-volume"),
            RELEASED[0],
        ),
        (
            "both of another episode",
            retold("episode", "e7", "e8"),
            RELEASED[0],
        ),
        (
            "both of another case",
            retold("case", RELEASE_CASE, &other_case),
            RELEASED[0],
        ),
        (
            "the release ahead of the selection",
            without(released).replacen(selected, &format!("{released}\n{selected}"), 1),
            RELEASED[1],
        ),
        (
            "the selection of another record",
            of_another_record(selected),
            RELEASED[0],
        ),
        (
            "the release of another record",
            of_another_record(released),
            RELEASED[1],
        ),
        (
            "the selection twice",
            whole.replacen(selected, &format!("{selected}\n{selected}"), 1),
            RELEASED[0],
        ),
        (
            "the release twice",
            whole.replacen(released, &format!("{released}\n{released}"), 1),
            RELEASED[1],
        ),
        (
            "the release behind the exit",
            without(released).replacen(exit, &format!("{exit}\n{released}"), 1),
            RELEASED[1],
        ),
        (
            "the selection ahead of the start",
            without(start).replacen(selected, &format!("{selected}\n{start}"), 1),
            RELEASED[0],
        ),
    ];
    let mut otherwise = Vec::new();
    for (what, changed, missing) in changes {
        assert_ne!(changed, whole, "{what}");
        fs::write(&log, changed).expect("the log is written");
        let judged = state.judge(RELEASE, &[&receipt]);
        if judged != (1, unreleased(&log, missing)) {
            otherwise.push((what, missing, judged));
        }
    }
    assert_eq!(
        otherwise,
        Vec::new(),
        "each change is refused by the log and the first event it no longer holds in its place"
    );
    fs::write(&log, without(start)).expect("the log is written");
    let unstarted = format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none: the \
         observer's log {} does not hold the start event the case records\n",
        Text::from_os(log.as_os_str()).repr()
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unstarted.clone()),
        "the log without the case's start event"
    );
    fs::write(&log, &whole).expect("the log is written");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let mut edited = parsed(&recorded);
    let case = first_case(&mut edited);
    assert!(
        matches!(case.get("start"), Some(Value::Object(_))),
        "the case records its start event: {case:?}"
    );
    case.insert("start", Value::Null);
    fs::write(&receipt, json::text(&Value::Object(edited))).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unstarted),
        "the receipt records no start event"
    );
    let (mut bound, ended) = kept(RELEASES);
    assert_eq!(
        bound.judge(RELEASE, &[&ended]),
        (0, release_credited()),
        "the end digest is the recorded one and every file of the release stands"
    );
    fs::write(&receipt, recorded).expect("the receipt is written");
    fs::write(&log, &whole).expect("the log is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the log and the receipt as the run left them"
    );
}

/// Two runs of the release role under one episode append to one log, each its case's start event,
/// what the case prints and its exit event. The first run releases the record the lane read and
/// prints its two lines; the second, over the record put back, prints none. The first run's
/// receipt is credited, alone and beside the second run. The second's receipt, which the pass
/// refuses as the lane left it, is then given the first run's two events as the log holds them:
/// the pass finds the release, the log holds one observation of each name ahead of the second
/// run's exit event, and the judge still refuses, by the log, since both stand ahead of the start
/// event the second run's case records. The receipt is then given the first run's start event as
/// well, and then its exit event too, so that the receipt's own events bound the two observations
/// in the log: the judge still refuses, by the second run's own transcripts, which print neither
/// line. A judge that bounds the two observations by the case's exit alone, or one that takes any
/// start event of the case, finds no defect of the log in the receipt given the two events: it
/// refuses that receipt by the transcripts' line in the place of the log's, and the case holds the
/// log's refusal by the words of its line. A judge that keeps every check of the log and holds
/// a release to no transcript gives the two further receipts two answers: the one given the
/// first run's start event it refuses, by the first run's `end` event, which stands between
/// that start event and the second run's exit event, and the one given the first run's exit
/// event too it refuses by the word of that start event. The case rejects that judge by either
/// receipt, since it holds both
/// judgments to the transcripts' line.
#[test]
fn a_release_s_two_observations_of_an_earlier_run_earn_a_later_run_of_the_role_no_credit() {
    let once = "if [ ! -e \"$KESTRIKE_RELEASE_STATE_DIR/ran\" ]; then\n    \
                : > \"$KESTRIKE_RELEASE_STATE_DIR/ran\"\n    \
                selected=$(digest)\n    released=$(digest)\nfi\n";
    let mut state = release_state(once);
    let record = fs::read(state.at("state/mappings")).expect("the record reads");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let first = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&first]),
        (0, release_credited()),
        "the first run alone"
    );
    fs::write(state.at("state/mappings"), record).expect("the record is put back");
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let second = ran.receipt_path();
    assert_ne!(second, first, "the second run has a directory of its own");
    let log = log_of(&second);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let marks = [
        r#""kind": "start""#,
        r#""name": "mappings-selected""#,
        r#""name": "mappings-released""#,
        r#""kind": "exit""#,
    ];
    let order: Vec<usize> = events
        .lines()
        .filter_map(|line| marks.iter().position(|mark| line.contains(mark)))
        .collect();
    assert_eq!(
        order,
        [0, 1, 2, 3, 0, 3],
        "the first run's four events, then the second's two: {events}"
    );
    let by_the_pass = format!(
        "{RELEASE}: not credited: role owner uncredited by its evidence: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none\n"
    );
    assert_eq!(
        state.judge(RELEASE, &[&second]),
        (1, by_the_pass),
        "the second run printed no line"
    );
    let recorded =
        |receipt: &Path| parsed(&fs::read_to_string(receipt).expect("the receipt reads"));
    let case_of = |whole: &mut Object| -> Object {
        match at(whole, "hardware").get_mut("cases") {
            Some(Value::Array(cases)) => match cases.first() {
                Some(Value::Object(case)) => case.clone(),
                _ => panic!("the section's first case is an object"),
            },
            _ => panic!("the section holds its cases"),
        }
    };
    let earlier = case_of(&mut recorded(&first));
    let observed = member(&earlier, "observed");
    assert!(
        matches!(&observed, Value::Array(events) if events.len() == 2),
        "the first run's entry holds its two events: {observed:?}"
    );
    let mut whole = recorded(&second);
    let mut case = case_of(&mut whole);
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    let mut given = |name: &str| {
        case.insert(name, member(&earlier, name));
        let cases = Value::Array(vec![Value::Object(case.clone())]);
        at(&mut whole, "hardware").insert("cases", cases);
        let written = json::text(&Value::Object(whole.clone()));
        fs::write(&second, written).expect("the receipt is written");
        state.judge(RELEASE, &[&second])
    };
    assert_eq!(
        given("observed"),
        (1, unreleased(&log, RELEASED[0])),
        "the first run's two events stand in the second run's receipt"
    );
    let edits = [
        ("the first run's start event beside them", given("start")),
        ("the first run's exit event beside the three", given("end")),
    ];
    let untold = (1, unprinted(RELEASED[0]));
    let otherwise: Vec<_> = edits.iter().filter(|edit| edit.1 != untold).collect();
    assert!(
        otherwise.is_empty(),
        "the second run's transcripts print neither line: {otherwise:?}"
    );
    assert_eq!(
        state.judge(RELEASE, &[&first]),
        (0, release_credited()),
        "the first run beside the second"
    );
}

/// Two runs of the release role under one episode append to one log, and the lane ends each
/// role with the status 0. The first run releases the record the lane read and prints its two
/// lines, and a directory then stands at the record's path, so the lane records `failed`. The
/// second, over the record put back, prints no line and leaves no entry, so the lane records
/// `absent`. The judge refuses each receipt as the lane left it, by the pass's sentence. The
/// first run's receipt is then given the second run's exit event as its `end` and that event's
/// word, and nothing else of it changes: it keeps its own start event, its two observations and
/// its transcripts, and the log stands as the runs left it. The pass finds a release under
/// `absent` with its two events, the log holds the exit event the receipt names with the same
/// word, and both observations stand between the start event and that exit event. The judge
/// refuses the receipt by the first run's `end` event, which stands between the two: a judge
/// that finds a case's start event and its exit event in the log each by itself refuses the
/// receipt by the word of that exit event, which is the second run's.
#[test]
fn a_release_given_the_exit_event_and_the_word_of_a_later_run_of_the_role_earns_no_credit() {
    let once = "if [ ! -e \"$KESTRIKE_RELEASE_STATE_DIR/ran\" ]; then\n    \
                : > \"$KESTRIKE_RELEASE_STATE_DIR/ran\"\n    \
                first=1\n    selected=$(digest)\n    released=$selected\nfi\n";
    let mut state = release_ending(once, "[ -z \"$first\" ] || /usr/bin/mkdir \"$record\"\n");
    let record = fs::read(state.at("state/mappings")).expect("the record reads");
    let observer = state.observer();
    let by_the_pass = format!(
        "{RELEASE}: not credited: role owner uncredited by its evidence: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none\n"
    );
    let run = |state: &mut State, word: &str| {
        let ran = state.lane(RELEASE, &["--observer", &observer]);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
        let case = first_case(&mut whole).clone();
        assert_eq!(member(&case, "mappings_unread"), text(word));
        let judged = state.judge(RELEASE, &[&receipt]);
        assert_eq!(judged, (1, by_the_pass.clone()), "the {word} run");
        (receipt, whole, case)
    };
    let (first, mut whole, _) = run(&mut state, "failed");
    fs::remove_dir(state.at("state/mappings")).expect("the directory goes");
    fs::write(state.at("state/mappings"), record).expect("the record is put back");
    let (second, _, later) = run(&mut state, "absent");
    assert_ne!(second, first, "the second run has a directory of its own");
    let log = log_of(&first);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let marks = [
        r#""kind": "start""#,
        r#""name": "mappings-selected""#,
        r#""name": "mappings-released""#,
        r#""kind": "exit""#,
        r#""kind": "end""#,
    ];
    let order: Vec<usize> = events
        .lines()
        .filter_map(|line| marks.iter().position(|mark| line.contains(mark)))
        .collect();
    assert_eq!(
        order,
        [0, 1, 2, 3, 4, 0, 3, 4],
        "the first run's five events, then the second's three: {events}"
    );
    let case = first_case(&mut whole);
    case.insert("end", member(&later, "end"));
    case.insert("mappings_unread", text("absent"));
    fs::write(&first, json::text(&Value::Object(whole))).expect("the receipt is written");
    let at = Text::from_os(log.as_os_str()).repr();
    let reason = format!(
        "{RELEASE_CASE} records a start event and an exit event that are not of one run of the \
         role: the observer's log {at} holds an end event of the role between the two"
    );
    assert_eq!(
        state.judge(RELEASE, &[&first]),
        refused_by_its_files(RELEASE, &reason),
        "the first run's receipt names the second run's exit event"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the runs left it"
    );
}

/// A release case's own transcripts print each of its two lines once with the recorded digest, and
/// the judge credits the run as the lane left it. Each change of one transcript alone, with the
/// receipt and the log as the run left them, then takes the credit by a line that names the
/// observation the transcripts no longer print so: the release's line twice in the standard error
/// transcript, the selection's line there with the digest of another record, and the release's
/// line in the standard output transcript as well. The transcripts put back credit again. A judge
/// that asks for a line of each name and counts none credits the first change, one that compares
/// no digest credits the second, and one that reads the standard error transcript alone credits
/// the third.
#[test]
fn a_release_keeps_its_credit_only_with_each_of_its_two_lines_once_in_its_own_transcripts() {
    let mut state = release_state("selected=$(digest)\nreleased=$(digest)\n");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let run = receipt.parent().expect("the receipt stands in a directory");
    let [output, transcript] = ["stdout", "stderr"]
        .map(|stream| run.join(format!("{}.{stream}", RELEASE_CASE.replace("::", "-"))));
    let printed = fs::read_to_string(&output).expect("the transcript reads");
    let whole = fs::read_to_string(&transcript).expect("the transcript reads");
    let [selected, released] = RELEASED.map(|name| format!("observe: {name} {RECORD_SHA256}\n"));
    let changes = [
        (
            "the release's line twice",
            &transcript,
            whole.replacen(&released, &format!("{released}{released}"), 1),
            RELEASED[1],
        ),
        (
            "the selection's line of another record",
            &transcript,
            whole.replacen(
                &selected,
                &selected.replacen(RECORD_SHA256, OTHER_SHA256, 1),
                1,
            ),
            RELEASED[0],
        ),
        (
            "the release's line in the standard output transcript as well",
            &output,
            format!("{released}{printed}"),
            RELEASED[1],
        ),
    ];
    let mut otherwise = Vec::new();
    for (what, changed_file, changed, missing) in changes {
        assert!(changed != whole && changed != printed, "{what}");
        fs::write(changed_file, changed).expect("the transcript is written");
        let judged = state.judge(RELEASE, &[&receipt]);
        if judged != (1, unprinted(missing)) {
            otherwise.push((what, missing, judged));
        }
        fs::write(&output, &printed).expect("the transcript is written");
        fs::write(&transcript, &whole).expect("the transcript is written");
    }
    assert_eq!(
        otherwise,
        Vec::new(),
        "each change is refused by the transcripts and the observation they no longer print once"
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the transcripts as the run left them"
    );
}

/// The judge's line for a release case that the judge refuses by `reason` over its run's files,
/// behind the pass's words for a null end digest.
fn release_refused(reason: &str) -> String {
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none: {reason}\n"
    )
}

/// The judge's reason for a release whose event `event` in the observer's log `log`, the case's
/// `start event`, one of its two observations or its `exit event`, does not carry the word that
/// the receipt's directory holds.
fn of_another_run(log: &Path, event: &str) -> String {
    let log = Text::from_os(log.as_os_str()).repr();
    format!(
        "the {event} that the observer's log {log} holds for the case carries another word of its \
         run than the receipt's directory, or none"
    )
}

/// The path of the transcript `stream`, `stdout` or `stderr`, of the release case beside
/// `receipt`.
fn release_transcript(receipt: &Path, stream: &str) -> PathBuf {
    let run = receipt.parent().expect("the receipt stands in a directory");
    run.join(format!("{}.{stream}", RELEASE_CASE.replace("::", "-")))
}

/// The two lines a release case prints on the record the lane read, the selection's first.
fn released_lines() -> [String; 2] {
    RELEASED.map(|name| format!("observe: {name} {RECORD_SHA256}\n"))
}

/// Two runs of the release role under one episode each release the record the lane read and
/// print the case's two lines: the first with its observer directory at the sweep's default
/// place, the second, over the record put back, with none, so no observer saw it. The first
/// run's receipt is credited. The second's records no event and is refused as the lane left it.
/// It is then given the first run's start event, its two observations and its exit event, and
/// judged alone in its own directory. The pass finds the release; the log beside the directory
/// holds the whole interval the receipt now names, with the role's `end` event behind it; and
/// the second run's own transcripts print each line once with the recorded digest. The judge
/// refuses the receipt by the case's start event, which carries the first run's word where the
/// receipt's directory holds the second run's. A judge that holds the events of the log to one
/// word among themselves credits the receipt, and so does one that asks the receipt's
/// directory for a word and compares it with no event.
#[test]
fn a_release_given_the_events_of_an_observed_run_of_the_role_earns_no_credit_in_its_own_directory()
{
    let mut state = release_state(RELEASES);
    let record = fs::read(state.at("state/mappings")).expect("the record reads");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let observed = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&observed]),
        (0, release_credited()),
        "the observed run alone"
    );
    fs::write(state.at("state/mappings"), record).expect("the record is put back");
    let ran = state.lane(RELEASE, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let unobserved = ran.receipt_path();
    assert_ne!(
        unobserved.parent(),
        observed.parent(),
        "the second run has a directory of its own"
    );
    let printed = released_lines().concat();
    for receipt in [&observed, &unobserved] {
        let transcript = release_transcript(receipt, "stderr");
        assert_eq!(
            fs::read_to_string(&transcript).expect("the transcript reads"),
            printed,
            "each run printed the two lines"
        );
    }
    let log = log_of(&unobserved);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let kinds: Vec<Value> = events
        .lines()
        .map(|line| member(&parsed(line), "kind"))
        .collect();
    assert_eq!(
        kinds,
        ["start", "observed", "observed", "exit", "end"].map(text),
        "the log holds the first run's five events and none of the second run"
    );
    let recorded =
        |receipt: &Path| parsed(&fs::read_to_string(receipt).expect("the receipt reads"));
    let earlier = first_case(&mut recorded(&observed)).clone();
    let mut whole = recorded(&unobserved);
    let case = first_case(&mut whole);
    assert_eq!(
        ["start", "observed", "end"].map(|name| member(case, name)),
        [Value::Null, Value::Null, Value::Null],
        "the second run recorded no event"
    );
    let by_the_pass = format!(
        "{RELEASE}: not credited: role owner uncredited by its evidence: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none\n"
    );
    assert_eq!(
        state.judge(RELEASE, &[&unobserved]),
        (1, by_the_pass),
        "the second run as the lane left it"
    );
    for name in ["start", "observed", "end"] {
        case.insert(name, member(&earlier, name));
    }
    fs::write(&unobserved, json::text(&Value::Object(whole))).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&unobserved]),
        (1, release_refused(&of_another_run(&log, "start event"))),
        "the second run's receipt names the first run's events"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the first run left it"
    );
    assert_eq!(
        state.judge(RELEASE, &[&observed]),
        (0, release_credited()),
        "the observed run beside the second"
    );
}

/// The judge's reason for a release whose entry does not hold the observation `event` once
/// among the events the order judge reads, under `observed` and as the observer's log `log`
/// holds it.
fn held_otherwise(log: &Path, event: &str) -> String {
    let log = Text::from_os(log.as_os_str()).repr();
    format!(
        "the case's entry does not hold one event named '{event}' among its observed, killed and \
         ready events, under observed and equal in every member to the one the observer's log \
         {log} holds"
    )
}

/// `chained` runs the release role under a profile that declares, ahead of the run, one chain
/// that names the release ahead of the selection. The case selects and then releases, so the
/// judge refuses the receipt as the lane left it, by the chain, which the order judge walks
/// over the receipt's own events by their ordinals. `chained` returns the state and the
/// receipt's path behind that refusal.
fn chained() -> (State, PathBuf) {
    chained_over(release_state(RELEASES))
}

/// `chain` declares one chain for the release profile of `state`: the role `owner`'s events of
/// the two names `names`, in their order.
fn chain(state: &mut State, names: [&str; 2]) {
    let chain = names.map(|name| text(&format!("owner:{name}")));
    at(at(&mut state.manifest, "profiles"), RELEASE).insert(
        "conjunction",
        Value::Array(vec![Value::Array(chain.to_vec())]),
    );
}

/// `chained_over` is [`chained`] over `state`, a state of the release profile whose role may
/// declare other cases than the release alone, by [`staged`]: the role's run prints the
/// selection ahead of the release, and the judge refuses its receipt by the chain.
fn chained_over(mut state: State) -> (State, PathBuf) {
    chain(&mut state, [RELEASED[1], RELEASED[0]]);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unchained()),
        "the run selected ahead of its release"
    );
    (state, receipt)
}

/// The judge's line for a run whose chain names the release ahead of the selection and whose
/// events hold the selection first.
fn unchained() -> String {
    format!(
        "{RELEASE}: not credited: the episode lacks owner:{} after the conjunction's earlier \
         entries\n",
        RELEASED[0]
    )
}

/// A profile's chain names the release ahead of the selection, and the run, which selects
/// first, is refused by it. The two observations then trade their ordinals in the receipt
/// alone: the chain is met by the ordinals, and the log, which stands as the run left it, holds
/// the selection ahead of the release by its lines. The judge refuses the receipt by the
/// selection, whose event in the entry is not the event the log holds: no one execution gave
/// the two events both orders. A judge whose check of a release holds its two observations to
/// the log by their name, case and detail, and compares no ordinal of the entry with the
/// log's there, does not give that sentence: it refuses the receipt by the selection's copy,
/// which the log does not hold.
#[test]
fn a_release_whose_two_observations_trade_their_ordinals_in_the_receipt_alone_earns_no_credit() {
    let (mut state, receipt) = chained();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let Some(Value::Array(observed)) = first_case(&mut whole).get_mut("observed") else {
        panic!("the case records its observations")
    };
    let [Value::Object(selected), Value::Object(released)] = observed.as_mut_slice() else {
        panic!("the case records two observations")
    };
    assert_eq!(
        [member(selected, "name"), member(released, "name")],
        RELEASED.map(text),
        "the selection stands first in the entry"
    );
    let (first, second) = (member(selected, "ordinal"), member(released, "ordinal"));
    assert_ne!(first, second, "the two events hold two ordinals");
    selected.insert("ordinal", second);
    released.insert("ordinal", first);
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[0]))),
        "the two events trade their ordinals in the receipt alone"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
}

/// A profile's chain names the release ahead of the selection, and the run, which selects
/// first, is refused by it. The release's ordinal is then set to `true` in the log's line and
/// in the receipt's copy alike, every line in its place. The order judge reads `true` as 1,
/// below the selection's ordinal, so the chain is met, and the log's lines hold the selection
/// ahead of the release, as the release's own check asks. The judge refuses the receipt by the
/// release, whose event holds no integer as its ordinal: the observer numbers each event it
/// appends with an integer. A judge whose check of the log's order passes over an ordinal
/// that is no integer credits the receipt.
#[test]
fn a_release_whose_ordinal_is_true_in_the_receipt_and_in_the_log_alike_earns_no_credit() {
    let (mut state, receipt) = chained();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let truly = |event: &Value| match event {
        Value::Object(event) if member(event, "name") == text(RELEASED[1]) => {
            let mut event = event.clone();
            event.insert("ordinal", Value::Bool(true));
            Value::Object(event)
        }
        other => other.clone(),
    };
    let told: String = events
        .lines()
        .map(|line| json::line_sorted(&truly(&Value::Object(parsed(line)))) + "\n")
        .collect();
    assert_eq!(
        told.matches(r#""ordinal": true"#).count(),
        1,
        "one line of the log holds the release: {told}"
    );
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let case = first_case(&mut whole);
    let Value::Array(observed) = member(case, "observed") else {
        panic!("the case records its observations")
    };
    case.insert(
        "observed",
        Value::Array(observed.iter().map(truly).collect()),
    );
    fs::write(&log, told).expect("the log is written");
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    let refused = format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: the event '{}' the \
         receipt of role owner records for {RELEASE_CASE} holds no integer as its ordinal\n",
        RELEASED[1]
    );
    assert_eq!(state.judge(RELEASE, &[&receipt]), (1, refused));
}

/// A profile's chain names the release ahead of the selection, and the run, which selects
/// first, is refused by it. The receipt alone is then given a `ready` event of the release's
/// name: a copy of the case's start event, whose ordinal stands below both observations', with
/// the kind `ready` and the name `mappings-released`. The order judge reads an entry's `ready`
/// beside its `observed`, so the chain is met by that event and the selection behind it. The
/// entry's two observations stand as the log holds them, and the log, which stands as the run
/// left it, holds no such event. The judge refuses the receipt by the release, which the entry
/// holds twice among the events the order judge reads. A judge whose check of the two names
/// reads the entry's `observed` alone does not give that sentence: it refuses the receipt by
/// the planted event, which the log does not hold within the case's run.
///
/// A second receipt holds no `ready` and is given the copy under `killed`, with the release's
/// name as its `kind` and no `name`: the order judge reads an entry's `killed` as well and
/// finds an event with no `name` by its `kind`, so the chain is met as before, and the judge
/// refuses by the same sentence. A judge whose check of the two names reads an entry's
/// `ready` and not its `killed`, and one that finds an entry's event there by its `name`
/// alone, do not give that sentence for this receipt: each refuses it by the kill, which the
/// release's role does not declare.
///
/// A third receipt is given the copy under `killed` with the release's name as its `kind` and
/// a `name` that is the empty text, which the order judge passes over for the `kind` as it
/// does an absent one, and beside it a `ready` event of the kind `ready` with no name, at an
/// ordinal of its own. The judge refuses it by the same sentence. A judge that finds an event
/// by its `kind` only where the member `name` is absent does not give that sentence, and
/// neither does one that reads an entry's `killed` only where the entry holds no `ready`. The case
/// sets the planted event's `kind`, takes its `name` away and sets the name it plants, so it
/// asks nothing of the start event it copies but its ordinal.
#[test]
fn a_release_s_name_planted_under_ready_in_the_receipt_alone_earns_no_credit() {
    let (mut state, receipt) = chained();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let planted = |key: &str, kind: &str, name: Option<&str>, neutral: bool| {
        let mut whole = parsed(&recorded);
        let case = first_case(&mut whole);
        let Value::Object(start) = member(case, "start") else {
            panic!("the case records its start event")
        };
        assert_eq!(case.get(key), None, "the run left no {key} event");
        let mut planted = start.clone();
        planted.insert("kind", text(kind));
        planted.remove("name");
        if let Some(name) = name {
            planted.insert("name", text(name));
        }
        case.insert(key, Value::Object(planted));
        if neutral {
            assert_eq!(case.get("ready"), None, "the run left no ready event");
            let mut ready = start;
            ready.insert("kind", text("ready"));
            ready.remove("name");
            ready.insert("ordinal", Value::Integer(1000_u64.into()));
            case.insert("ready", Value::Object(ready));
        }
        json::text(&Value::Object(whole))
    };
    let ready = planted("ready", "ready", Some(RELEASED[1]), false);
    fs::write(&receipt, ready).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[1]))),
        "the release's name stands under ready in the receipt alone"
    );
    let killed = planted("killed", RELEASED[1], None, false);
    fs::write(&receipt, killed).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[1]))),
        "the release's name stands under killed, as the event's kind, in the receipt alone"
    );
    let empty = planted("killed", RELEASED[1], Some(""), true);
    fs::write(&receipt, empty).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[1]))),
        "the release's name stands under killed, as the kind of an event whose name is empty, \
         beside a ready event of another name"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
}

/// A case that names no input, so that it is no release: the committed manifest declares it
/// in the role that holds the release case.
const ORDINARY: [&str; 1] = [
    "storage::device::arena_tests::native_hugepage_arena_initializes_reports_placement_and_releases",
];

/// `staged` returns a state of the release profile whose role `owner` declares `cases` in
/// their order, each an id beside the shell lines its run executes first. [`RELEASE_CASE`]
/// stands for the release case as [`release_state`] declares it and runs it under the steps
/// `steps`, whatever lines stand beside it. Every other id is an ordinary case: a copy of
/// that declaration under the id, with no input and with its own passing line as its one
/// witness, which the stand-in runs by the lines and then by its passing lines. In those
/// lines `${0%/*}` is the state's own directory.
fn staged(steps: &str, cases: &[(&str, &str)]) -> State {
    let mut state = release_state(steps);
    let root = state.path.to_str().expect("UTF-8").to_owned();
    let profile = at(at(&mut state.manifest, "profiles"), RELEASE);
    let Some(Value::Array(declared)) = at(at(profile, "roles"), "owner").get_mut("cases") else {
        panic!("the role holds its cases")
    };
    let Some(Value::Object(release)) = declared.pop() else {
        panic!("the role declares the release case")
    };
    let mut runs = String::new();
    for (id, lines) in cases {
        let mut case = release.clone();
        if *id != RELEASE_CASE {
            let passed = format!("test {id} ... ok");
            case.insert("id", text(id));
            case.insert("inputs", Value::Array(Vec::new()));
            case.insert("witnesses", Value::Array(vec![text(&passed)]));
            runs.push_str(&format!(
                "[ \"$2\" != '{id}' ] || {{\n{lines}echo '{passed}'\necho\necho 'test result: ok. 1 \
                 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s'\n\
                 exit 0\n}}\n"
            ));
        }
        declared.push(Value::Object(case));
    }
    let release = state.at("release-stand-in");
    fs::rename(state.at("kestrike-stand-in"), &release).expect("the release's stand-in moves");
    let stands = format!("#!/bin/sh\n{runs}exec '{root}/release-stand-in' \"$@\"\n");
    executable(&state.at("kestrike-stand-in"), &stands);
    state
}

/// The recorded case of the id `id` in the `hardware` section of the receipt `whole`.
fn recorded_case<'w>(whole: &'w mut Object, id: &str) -> &'w mut Object {
    let Some(Value::Array(cases)) = at(whole, "hardware").get_mut("cases") else {
        panic!("the section holds its cases")
    };
    let case = cases.iter_mut().find_map(|case| match case {
        Value::Object(case) if member(case, "id") == text(id) => Some(case),
        _ => None,
    });
    case.unwrap_or_else(|| panic!("the section records the case {id}"))
}

/// `planted_beside` gives the entry of the case `holder` in the receipt's text `recorded` the
/// event `event` under `key`, where the run left none, as the one item of a list where the key
/// is `observed`. It returns the receipt's text.
fn planted_beside(recorded: &str, holder: &str, key: &str, event: Value) -> String {
    let mut whole = parsed(recorded);
    let holder = recorded_case(&mut whole, holder);
    assert_eq!(holder.get(key), None, "the run left no {key} event");
    let event = match key {
        "observed" => Value::Array(vec![event]),
        _ => event,
    };
    holder.insert(key, event);
    json::text(&Value::Object(whole))
}

/// An event that a receipt alone is given, as [`plants`] lists it: its road, the key it
/// stands under, and the members it sets in a copy of a start event.
type Plant = (&'static str, &'static str, Vec<(&'static str, Value)>);

/// The events that a receipt alone is given in another case's entry, one for each road by
/// which an event of the release's name reaches the order judge from such an entry: the
/// road's number in the table of the roads and its words, the key the event stands under,
/// and the members that it sets in a copy of the start event of the role's first case, whose
/// ordinal stands below each observation of the role. The order judge reads the items of an
/// entry's `observed` and its truthy `killed` and `ready`, finds an event by its `name` or,
/// where that is missing, null, empty or false, by its `kind`, and reads a boolean ordinal as
/// 0 or 1.
fn plants() -> Vec<Plant> {
    let release = || text(RELEASED[1]);
    let by_kind = |name: Option<Value>| {
        let mut set = vec![("kind", release())];
        set.extend(name.map(|name| ("name", name)));
        set
    };
    let ready = |ordinal: Option<Value>| {
        let mut set = vec![("kind", text("ready")), ("name", release())];
        set.extend(ordinal.map(|ordinal| ("ordinal", ordinal)));
        set
    };
    vec![
        (
            "2: under observed, by its name",
            "observed",
            vec![("name", release())],
        ),
        (
            "4: under observed, by its kind, with no name",
            "observed",
            by_kind(None),
        ),
        (
            "4: under observed, by its kind, with a null name",
            "observed",
            by_kind(Some(Value::Null)),
        ),
        (
            "4: under observed, by its kind, with an empty name",
            "observed",
            by_kind(Some(text(""))),
        ),
        (
            "4: under observed, by its kind, with a false name",
            "observed",
            by_kind(Some(Value::Bool(false))),
        ),
        (
            "6: under killed, by its kind, with an empty name",
            "killed",
            by_kind(Some(text(""))),
        ),
        (
            "8 and 20: under ready, by its name, on the start event's ordinal",
            "ready",
            ready(None),
        ),
        (
            "21: under ready, by its name, on a boolean ordinal",
            "ready",
            ready(Some(Value::Bool(true))),
        ),
    ]
}

/// The start event that the case `starter` records in the receipt's text `recorded`, with each
/// member of `set` in the place of its own.
fn started_as(recorded: &str, starter: &str, set: &[(&str, Value)]) -> Value {
    let start = member(recorded_case(&mut parsed(recorded), starter), "start");
    let Value::Object(mut event) = start else {
        panic!("the case records its start event")
    };
    for (key, value) in set {
        event.insert(*key, value.clone());
    }
    Value::Object(event)
}

/// The judge's line for a role that records a release where the entry of the case `holder`
/// holds, among the events the order judge reads, one named `event` that the observer's log
/// `log` does not hold as an observation of that case with the word of the receipt's directory.
fn unlogged(log: &Path, holder: &str, event: &str) -> String {
    let log = Text::from_os(log.as_os_str()).repr();
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {holder} holds among \
         its observed, killed and ready events one named '{event}' that the observer's log {log} \
         does not hold as an observation of the case, equal in every member and with the word of \
         the receipt's directory, in a role that records a release\n"
    )
}

/// A road of the table of the roads, by its number and its words, with the judge's answer to
/// the receipt that takes it and the refusal that the answer must be.
type Road = (&'static str, (u8, String), (u8, String));

/// The road of a logged event that stands twice: the role runs the release case and then an
/// ordinary case under a chain that names the selection ahead of the release, which the run
/// met, and the judge credits it. The receipt alone is then given, in the ordinary case's
/// entry, a copy of the release's own observation of its name, under the ordinal the log
/// holds: the order judge keeps one event of an ordinal, so the chain reads what it read, and
/// the log holds no such observation of the ordinary case.
fn copied() -> Road {
    let mut state = staged(RELEASES, &[(RELEASE_CASE, ""), (ORDINARY[0], "")]);
    chain(&mut state, RELEASED);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the run as the lane left it, under a chain that it met"
    );
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let observed = member(
        recorded_case(&mut parsed(&recorded), RELEASE_CASE),
        "observed",
    );
    let Value::Array(observed) = observed else {
        panic!("the release records its observations")
    };
    let Some(Value::Object(copy)) = observed.get(1) else {
        panic!("the release records two observations")
    };
    assert_eq!(
        member(copy, "name"),
        text(RELEASED[1]),
        "the second is the release's"
    );
    let copy = Value::Object(copy.clone());
    let planted = planted_beside(&recorded, ORDINARY[0], "observed", copy);
    fs::write(&receipt, planted).expect("the receipt is written");
    (
        "19: a copy of the release's own logged observation, under its ordinal",
        state.judge(RELEASE, &[&receipt]),
        (1, unlogged(&log_of(&receipt), ORDINARY[0], RELEASED[1])),
    )
}

/// The road of another run's event: two runs of the role under one episode append to one log,
/// under a chain that names the release ahead of the selection. In the first an ordinary case
/// prints a line of the release's name and the release case prints none; in the second, over
/// the record put back, the ordinary case prints none and the release case prints its two
/// lines, so the second run is refused by the chain. The second run's receipt alone is then
/// given, in the ordinary case's entry, the first run's observation of that case as the log
/// holds it, whose ordinal stands below the second run's selection: it equals an observation
/// that the log holds for the case in every member, and holds the first run's word.
fn of_an_earlier_run() -> Road {
    let quiet = "[ -e \"$record.quiet\" ] || {\nselected=$(digest)\nreleased=$selected\n}\n";
    let early = format!(
        "[ ! -e \"${{0%/*}}/state/mappings.quiet\" ] || echo 'observe: {} {RECORD_SHA256}' >&2\n",
        RELEASED[1]
    );
    let mut state = staged(quiet, &[(ORDINARY[0], &early), (RELEASE_CASE, "")]);
    chain(&mut state, [RELEASED[1], RELEASED[0]]);
    let record = fs::read(state.at("state/mappings")).expect("the record reads");
    fs::write(state.at("state/mappings.quiet"), "").expect("the first run's mark is written");
    let observer = state.observer();
    state.lane(RELEASE, &["--observer", &observer]);
    fs::remove_file(state.at("state/mappings.quiet")).expect("the first run's mark goes");
    fs::write(state.at("state/mappings"), record).expect("the record is put back");
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unchained()),
        "the second run selected ahead of its release, and its ordinary case printed no line"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let named = |event: &Object| {
        member(event, "case") == text(ORDINARY[0]) && member(event, "name") == text(RELEASED[1])
    };
    let mut logged = events.lines().map(parsed).filter(named);
    let (Some(earlier), None) = (logged.next(), logged.next()) else {
        panic!("the log holds one observation of the ordinary case, the first run's: {events}")
    };
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let planted = planted_beside(&recorded, ORDINARY[0], "observed", Value::Object(earlier));
    fs::write(&receipt, planted).expect("the receipt is written");
    (
        "22: an observation of the case that an earlier run of the role logged",
        state.judge(RELEASE, &[&receipt]),
        (1, unlogged(&log, ORDINARY[0], RELEASED[1])),
    )
}

/// The role runs the release case and then an ordinary case, which prints no observation,
/// under a chain that names the release ahead of the selection, and the run, which selects
/// first, is refused by it. The receipt alone is then given an early event of the release's
/// name in the ordinary case's entry, once for each road of [`plants`]: a copy of the
/// release's start event under that entry's `observed`, `killed` or `ready`. The order judge
/// takes an event from every case of the role, so the chain is met by that event and the
/// selection behind it. The release's own entry stands as the log holds it, and the log,
/// which stands as the run left it, holds no such event of either case. The judge refuses
/// each receipt by the ordinary case, whose entry holds the event. Two roads more, [`copied`]
/// and [`of_an_earlier_run`], give that entry an event that the log does hold, of the release
/// case and of another run, and the judge refuses both by the same sentence.
///
/// The judgments are held to their refusals in one list, each under its road, so a judge
/// that lets some roads through fails the case with each of them named. A judge that holds
/// the two names to the log in the release's own entry alone credits every receipt. One that
/// reads another entry's `ready` and not its `observed` or its `killed`, one that finds an
/// event by its `name` alone or takes a falsy `name` for a name, one that reads a boolean
/// ordinal as none, one that asks the log for an observation of that name of any case, and
/// one that compares no word each credit a road.
#[test]
fn a_release_s_name_planted_in_another_case_s_entry_in_the_receipt_alone_earns_no_credit() {
    let cases = [(RELEASE_CASE, ""), (ORDINARY[0], "")];
    let (mut state, receipt) = chained_over(staged(RELEASES, &cases));
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let mut roads = Vec::new();
    for (road, key, set) in plants() {
        let event = started_as(&recorded, RELEASE_CASE, &set);
        let planted = planted_beside(&recorded, ORDINARY[0], key, event);
        fs::write(&receipt, planted).expect("the receipt is written");
        let judged = state.judge(RELEASE, &[&receipt]);
        roads.push((road, judged, (1, unlogged(&log, ORDINARY[0], RELEASED[1]))));
    }
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
    roads.extend([copied(), of_an_earlier_run()]);
    let judged: Vec<_> = roads
        .iter()
        .map(|(road, judged, _)| (road, judged))
        .collect();
    let refused: Vec<_> = roads
        .iter()
        .map(|(road, _, refused)| (road, refused))
        .collect();
    assert_eq!(
        judged, refused,
        "the release's name stands in the ordinary case's entry, in the receipt alone"
    );
}

/// A refusal that stood before the reads held another case's entry keeps its sentence where
/// the receipt holds an event of the release's name there as well. The role runs the release
/// case and then an ordinary case under a chain that names the release ahead of the
/// selection, and the receipt is given the early event of the release's name under the
/// ordinary case's `ready`, for which alone the judge refuses it by that case. Each of two
/// receipts holds one thing more. The first holds the same event in the release's own entry,
/// which the release's own check refuses. The second holds an exit event of the ordinary case,
/// in the log and in the receipt's copy alike, that reads its host's clock ahead of the case's
/// start event, which the judgment refuses behind the files of its receipts. The judge gives
/// each receipt the sentence of that other check alone. A judge that reports the ordinary
/// case's event ahead of the release's own check gives the first receipt the new sentence,
/// and one that reports it among a receipt's own defects, ahead of what the judgment checks
/// behind them, gives it to the second.
#[test]
fn a_refusal_that_stood_keeps_its_sentence_beside_a_release_s_name_in_another_case_s_entry() {
    let cases = [(RELEASE_CASE, ""), (ORDINARY[0], "")];
    let (mut state, receipt) = chained_over(staged(RELEASES, &cases));
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let ready = [("kind", text("ready")), ("name", text(RELEASED[1]))];
    let event = started_as(&recorded, RELEASE_CASE, &ready);
    let planted = planted_beside(&recorded, ORDINARY[0], "ready", event.clone());
    let both = planted_beside(&planted, RELEASE_CASE, "ready", event);
    fs::write(&receipt, both).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[1]))),
        "the release's own entry holds the event as well"
    );
    let exit = |event: &Object| {
        member(event, "kind") == text("exit") && member(event, "case") == text(ORDINARY[0])
    };
    let ahead = |mut event: Object| {
        if exit(&event) {
            event.insert("monotonic_ns", integer(0));
        }
        Value::Object(event)
    };
    let lines = events
        .lines()
        .map(|line| json::line_sorted(&ahead(parsed(line))) + "\n");
    fs::write(&log, lines.collect::<String>()).expect("the log is written");
    let mut whole = parsed(&planted);
    let ordinary = recorded_case(&mut whole, ORDINARY[0]);
    let Value::Object(end) = member(ordinary, "end") else {
        panic!("the case records its exit event")
    };
    assert!(exit(&end), "the case's end is its exit event: {end:?}");
    ordinary.insert("end", ahead(end));
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    let reversed = format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {} records an exit \
         event that reads its host's clock ahead of its start event\n",
        ORDINARY[0]
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, reversed),
        "the ordinary case's exit event reads its host's clock ahead of its start event"
    );
}

/// A chain is met by the events that the log holds, whichever case of the role logged them,
/// and the judge credits each of two runs as the lane left it. The first runs the release case
/// and then an ordinary case under a chain that names the selection ahead of the release, the
/// order in which the release printed them. The second runs an ordinary case first, which
/// prints a line of the release's name, and then the release case, under a chain that names
/// the release ahead of the selection: the lane's relay wrote the ordinary case's line into
/// the log as an observation of that case, ahead of the release's selection, and the entry
/// holds that event as the log does. A judge that takes an event of the release's name from
/// the release's own entry alone, one that asks each such event of the role for the release
/// case's id, and one that refuses any such event outside the release's entry each refuse the
/// second run, whose chain the run did meet.
#[test]
fn a_chain_over_two_cases_of_a_role_is_met_by_the_events_that_the_log_holds_for_each() {
    let early = format!("echo 'observe: {} {RECORD_SHA256}' >&2\n", RELEASED[1]);
    for (cases, names, logged) in [
        ([(RELEASE_CASE, ""), (ORDINARY[0], "")], RELEASED, 0),
        (
            [(ORDINARY[0], early.as_str()), (RELEASE_CASE, "")],
            [RELEASED[1], RELEASED[0]],
            1,
        ),
    ] {
        let mut state = staged(RELEASES, &cases);
        chain(&mut state, names);
        let observer = state.observer();
        let ran = state.lane(RELEASE, &["--observer", &observer]);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let events = fs::read_to_string(log_of(&receipt)).expect("the observer's log reads");
        let named = |event: &Object| {
            member(event, "case") == text(ORDINARY[0]) && member(event, "name") == text(RELEASED[1])
        };
        let events = events.lines().map(parsed).filter(named);
        let events: Vec<Value> = events.map(Value::Object).collect();
        assert_eq!(events.len(), logged, "the ordinary case's line in the log");
        let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
        let observed = recorded_case(&mut whole, ORDINARY[0]).remove("observed");
        let observed = observed.unwrap_or_else(|| Value::Array(Vec::new()));
        assert_eq!(
            observed,
            Value::Array(events),
            "the entry holds it as the log does"
        );
        assert_eq!(
            state.judge(RELEASE, &[&receipt]),
            (0, release_credited()),
            "the run as the lane left it, under the chain {names:?}"
        );
    }
}

/// A release case prints its two lines on standard error, the selection's ahead of the
/// release's, and the judge credits the run as the lane left it. The two whole lines then
/// trade places in that transcript alone: each still stands once with the recorded digest, and
/// the receipt and the log stand as the run left them. The lane's relay reads one stream in
/// its order, so no run printed that transcript and left that log, and the judge refuses the
/// receipt by the transcript. The release's line is then moved to the head of standard output,
/// with the selection's alone on standard error: the judge reads no order across the two
/// streams and credits the receipt. A judge that counts each line once and reads no order
/// credits the first change, and one that reads the two streams as one text, standard output
/// first, refuses the second.
#[test]
fn a_release_whose_one_transcript_prints_the_release_ahead_of_the_selection_earns_no_credit() {
    let mut state = release_state(RELEASES);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let [output, transcript] =
        ["stdout", "stderr"].map(|stream| release_transcript(&receipt, stream));
    let printed = fs::read_to_string(&output).expect("the transcript reads");
    let [selected, released] = released_lines();
    assert_eq!(
        fs::read_to_string(&transcript).expect("the transcript reads"),
        format!("{selected}{released}"),
        "the case printed the selection ahead of the release"
    );
    fs::write(&transcript, format!("{released}{selected}")).expect("the transcript is written");
    let disordered = format!(
        "the case's standard error transcript prints the observation '{}' ahead of the \
         observation '{}'",
        RELEASED[1], RELEASED[0]
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&disordered)),
        "the two lines trade places in the standard error transcript"
    );
    fs::write(&output, format!("{released}{printed}")).expect("the transcript is written");
    fs::write(&transcript, &selected).expect("the transcript is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the two lines stand in two streams"
    );
}

/// The judge's reason for a release whose receipt stands in a directory that holds no file of
/// the run's word at `word`.
fn wordless(word: &Path) -> String {
    let word = Text::from_os(word.as_os_str()).repr();
    format!(
        "the receipt's directory holds no word of its run at {word}: No such file or directory \
         (os error 2)"
    )
}

/// The object `event` without its member `invocation`, the word of its run.
fn unworded(event: &Value) -> Value {
    let Value::Object(event) = event else {
        panic!("an event is an object, not {event:?}")
    };
    let mut event = event.clone();
    event.remove("invocation");
    Value::Object(event)
}

/// The observer's log `events` and the receipt `recorded` of one run of the release role, each
/// with the word of one of the case's events alone changed: the log's line of the event of kind
/// `kind` and, for an observation, of the name `name`, and the receipt's copy of that event,
/// which is the case's `start`, an item of its `observed` or, for the exit event, its `end`.
/// The event holds
/// `word` as its member `invocation`, and no such member for no word. Every other line of the
/// log and every other member of the receipt stand as the lane wrote them, so the receipt
/// still names its own events in the log.
fn with_one_word(
    events: &str,
    recorded: &str,
    (kind, name): (&str, Option<&str>),
    word: Option<&str>,
) -> [String; 2] {
    let named = |event: &Value| match event {
        Value::Object(event) => {
            member(event, "kind") == text(kind)
                && name.is_none_or(|name| member(event, "name") == text(name))
        }
        _ => false,
    };
    let lone = |event: &Value| match (unworded(event), word) {
        _ if !named(event) => event.clone(),
        (Value::Object(mut event), Some(word)) => {
            event.insert("invocation", text(word));
            Value::Object(event)
        }
        (event, _) => event,
    };
    let log: String = events
        .lines()
        .map(|line| match Value::Object(parsed(line)) {
            event if named(&event) => json::line_sorted(&lone(&event)) + "\n",
            _ => format!("{line}\n"),
        })
        .collect();
    let mut whole = parsed(recorded);
    let case = first_case(&mut whole);
    case.insert("start", lone(&member(case, "start")));
    case.insert("end", lone(&member(case, "end")));
    let Value::Array(observed) = member(case, "observed") else {
        panic!("the case records its observations")
    };
    case.insert(
        "observed",
        Value::Array(observed.iter().map(lone).collect()),
    );
    [log, json::text(&Value::Object(whole))]
}

/// The judge's line for the release case of a run that left the record at its path, whose
/// entry holds the recorded digest as its end digest, where the run's files leave the defect
/// `reason`.
fn kept_refused(reason: &str) -> String {
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} is a \
         release by its declared inputs: {reason}\n"
    )
}

/// The observer's log `events` and the receipt `recorded` of one run of the release role, each
/// without the member `invocation` in any event: every line of the log, and the receipt's
/// copies of the case's start event, its observations and its exit event, so that the receipt
/// still names its own events in the log.
fn with_no_word(events: &str, recorded: &str) -> [String; 2] {
    let log: String = events
        .lines()
        .map(|line| json::line_sorted(&unworded(&Value::Object(parsed(line)))) + "\n")
        .collect();
    let mut whole = parsed(recorded);
    let case = first_case(&mut whole);
    for name in ["start", "end"] {
        case.insert(name, unworded(&member(case, name)));
    }
    let Value::Array(observed) = member(case, "observed") else {
        panic!("the case records its observations")
    };
    case.insert(
        "observed",
        Value::Array(observed.iter().map(unworded).collect()),
    );
    [log, json::text(&Value::Object(whole))]
}

/// Another word of a run than `word`, the one line of a run's file: the same digits behind
/// another first digit.
fn another_word(word: &str) -> String {
    let first = if word.starts_with('0') { '1' } else { '0' };
    format!("{first}{}", &word.trim_end_matches('\n')[1..])
}

/// The judge's answers over eight rows that change the word of one event alone of the run whose
/// log is `events` and whose receipt is `recorded`, by [`with_one_word`]: the start event, each
/// of the two
/// observations and then the exit event, once without the member and once with `other`.
/// Beside them stand the refusals the case expects, each by `refused` over the sentence that
/// names the row's event. The log and the receipt are left as the last row wrote them.
fn one_word_rows(
    state: &mut State,
    receipt: &Path,
    [events, recorded]: [&str; 2],
    other: &str,
    refused: fn(&str) -> String,
) -> [Vec<(u8, String)>; 2] {
    let log = log_of(receipt);
    let rows = [
        ("start", None),
        ("observed", Some(RELEASED[0])),
        ("observed", Some(RELEASED[1])),
        ("exit", None),
    ];
    let (mut judged, mut expected) = (Vec::new(), Vec::new());
    for (kind, name) in rows {
        for given in [None, Some(other)] {
            let [lone_log, lone_receipt] = with_one_word(events, recorded, (kind, name), given);
            fs::write(&log, lone_log).expect("the log is written");
            fs::write(receipt, lone_receipt).expect("the receipt is written");
            judged.push(state.judge(RELEASE, &[receipt]));
            let event = match name {
                Some(name) => format!("observation '{name}'"),
                None => format!("{kind} event"),
            };
            expected.push((1, refused(&of_another_run(&log, &event))));
        }
    }
    [judged, expected]
}

/// A release is credited only where its run left its word: the file `invocation` in the run
/// directory and the member `invocation` of four events of the log, the start event and the
/// exit event the case records and the observation of each of the two names. The rows stand
/// over a role that ran its case: a role that ends ahead of its first case draws no word and
/// records no release. A run of the release
/// role is credited as the lane left it, and each of its five events, the role's `end` event
/// among them, holds the one line of its directory's file. The case reads that line from the
/// file and predicts no word. Three forms of the same run are then
/// refused. In the
/// first the file is gone from the run directory. In the second every event of the log and the
/// receipt's copies of the case's events are without the member, and the file stands. The third
/// has neither, as a lane that writes no word leaves a run. The receipt's copies change with
/// the log's events so that the receipt still names its own events there; nothing else of the
/// run changes. A judge that asks for the word only where the directory holds the file credits
/// the first and the third form, one that passes over an event that holds no member credits the
/// second, and one that holds a release to its word only where the directory or an event holds
/// one credits the third.
///
/// Eight rows more hold the judge to each of the four events by itself, over each of
/// two runs: the run above, which unlinks its record and ends on a null digest, and a second
/// run of the role that leaves the record at its path, by [`kept`], so that its entry holds the
/// recorded digest as its end digest and the judge names the case a release by its declared
/// inputs. Each run is credited as the lane left it. In each row the directory holds its file
/// and the word of one event alone is changed, in the log's
/// line and in the receipt's copy of it alike, by [`with_one_word`]: the start event, the
/// observation of each of
/// the two names and the exit event, each once without the member and once with another word
/// of the same digits. Each row is refused by the sentence that names its event. The case reads
/// the run's word from the directory's file to make the other word and predicts none. Of the
/// three forms above, the case asserts for the first and the third the refusal by the file
/// that the directory lacks, and for the second the refusal by the start event, which the
/// case of the run that is given another run's events asserts as well: in those two the word
/// of all four events differs from the directory's, and the start event is the first the
/// judge asks. So a judge
/// that compares the directory's word with the start event alone refuses them all; it credits
/// the twelve rows of the three events behind the start event. A judge that holds each event to
/// the word only where the end digest
/// is the recorded one, and the start event alone where it is null, credits six rows of
/// the run that unlinks its record. A judge that passes over one of
/// the four events credits that event's rows, one that passes over the start event
/// refuses the second form by another sentence than the start event's, and one that passes
/// over the start event only where the entry keeps its end digest credits the start event's
/// two rows of the run that left its record.
///
/// The run that left its record, put back as the lane left it, is credited again, and is
/// refused by the file that the directory lacks once that file is gone, and still where no
/// event of the log and of the receipt holds the member either, as a lane that wrote no word
/// left a release that kept its record: a judge that asks for the file only where the end
/// digest is null credits both. With the link of the role's `end` event cut from that log as
/// well, the judge refuses by that event, whose defect stands ahead of the release's.
#[test]
fn a_release_of_a_run_that_left_no_word_of_its_own_earns_no_credit() {
    let mut state = release_state(RELEASES);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::canonicalize(run)
        .expect("the run directory resolves")
        .join("invocation");
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let [unworded_log, unworded_receipt] = with_no_word(&events, &recorded);
    let held = fs::read(&word);
    let _ = fs::remove_file(&word);
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&wordless(&word))),
        "the run directory holds no word"
    );
    let held = held.expect("the lane wrote the run's word into its directory");
    let written = String::from_utf8(held.clone()).expect("the word is text");
    let carried: Vec<Value> = events
        .lines()
        .map(|line| member(&parsed(line), "invocation"))
        .collect();
    assert_eq!(
        carried,
        vec![text(written.trim_end_matches('\n')); 5],
        "each of the run's five events holds the one line of the directory's file"
    );
    fs::write(&word, held).expect("the word is put back");
    let other = another_word(&written);
    let [judged, refused] = one_word_rows(
        &mut state,
        &receipt,
        [&events, &recorded],
        &other,
        release_refused,
    );
    assert_eq!(
        judged, refused,
        "over the run that unlinked its record, one event alone holds no word, and then another \
         word, in the log and in the receipt's copy: the start event, each observation, then \
         the exit event"
    );
    fs::write(&log, &unworded_log).expect("the log is written");
    fs::write(&receipt, &unworded_receipt).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&of_another_run(&log, "start event"))),
        "no event holds the word"
    );
    fs::remove_file(&word).expect("the word goes");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&wordless(&word))),
        "neither the directory nor an event holds the word"
    );
    let (mut state, receipt) = kept(RELEASES);
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release that left its record, as the lane left the run"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::canonicalize(run)
        .expect("the run directory resolves")
        .join("invocation");
    let other = another_word(&fs::read_to_string(&word).expect("the run's word reads"));
    let [judged, refused] = one_word_rows(
        &mut state,
        &receipt,
        [&events, &recorded],
        &other,
        kept_refused,
    );
    assert_eq!(
        judged, refused,
        "over the run that left its record, one event alone holds no word, and then another \
         word, in the log and in the receipt's copy: the start event, each observation, then \
         the exit event"
    );
    fs::write(&log, &events).expect("the log is put back");
    fs::write(&receipt, &recorded).expect("the receipt is put back");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release that left its record, put back as the lane left the run"
    );
    fs::remove_file(&word).expect("the word goes");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, kept_refused(&wordless(&word))),
        "the directory of the run that left its record holds no word"
    );
    let [old_log, old_receipt] = with_no_word(&events, &recorded);
    fs::write(&log, &old_log).expect("the log is written");
    fs::write(&receipt, old_receipt).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, kept_refused(&wordless(&word))),
        "neither the directory nor an event of the run that left its record holds a word"
    );
    let ends = |event: &Object| member(event, "kind") == text("end");
    let end = old_log.lines().map(parsed).rfind(ends);
    let end = end.expect("the log holds the role's end event");
    let link = format!(
        r#""last_exit": {}, "#,
        json::text(&member(&end, "last_exit"))
    );
    let unlinked = old_log.replacen(&link, "", 1);
    assert_ne!(unlinked, old_log, "the end event names its last exit event");
    fs::write(&log, unlinked).expect("the log is written");
    let reason = format!(
        "the observer's log {} holds an end event of the role behind its last case's exit event \
         that does not name that exit event",
        Text::from_os(log.as_os_str()).repr()
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        refused_by_its_files(RELEASE, &reason),
        "and the role's end event names no exit event"
    );
}

/// The judge holds the receipt's copy of each of a release's two observations to the log's
/// event in every member, the word of its run among them. A run of the release role is
/// credited as the lane left it. The receipt's copy of the selection alone is then given
/// another word of the same digits: the directory's file, the log and the copy's ordinal stand
/// as the run left them. The judge refuses the receipt by the selection, whose event in the
/// entry is not the event the log holds. A judge that holds a copy to the log's event by its
/// name and its ordinal alone does not give that sentence.
#[test]
fn a_release_whose_receipt_alone_gives_its_selection_another_word_earns_no_credit() {
    let mut state = release_state(RELEASES);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::read_to_string(run.join("invocation")).expect("the run's word reads");
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let Some(Value::Array(observed)) = first_case(&mut whole).get_mut("observed") else {
        panic!("the case records its observations")
    };
    let Some(Value::Object(selected)) = observed.first_mut() else {
        panic!("the case records its selection")
    };
    assert_eq!(
        [member(selected, "name"), member(selected, "invocation")],
        [text(RELEASED[0]), text(word.trim_end_matches('\n'))],
        "the selection stands first in the entry and holds the run's word"
    );
    selected.insert("invocation", text(&another_word(&word)));
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&held_otherwise(&log, RELEASED[0]))),
        "the receipt's copy of the selection alone holds another word"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
}

/// The judge takes the file of a run's word in one form: at most 128 bytes of UTF-8 whose
/// last is one line feed, ahead of it a text that is not empty and holds no line feed and no
/// carriage return. A run of the release role is credited as the lane left it, and the case
/// reads its file through the bounded reader of a regular file and holds it to that form. The
/// file alone is then rewritten, with the log and the receipt as the run left them: the word
/// with a carriage return ahead of its line feed, the word with no line feed, the word twice
/// on two lines, a line feed alone, no byte, and the word with a byte that is no UTF-8. Each is
/// refused by the sentence of a directory that holds no word of its run, which names the file's
/// form. A judge that takes the file's first line as the word credits the first and the third.
///
/// The bound stands on the file's bytes. With a word of 127 bytes in the file, ahead of its
/// line feed, and in each event of the log and of the receipt, the run is credited; with one
/// of 128 bytes in all of them it is refused by the file's form. A judge that reads a line of
/// any length credits the second. The same two lengths are then made of characters of two
/// bytes, so that the word of 128 bytes holds 80 characters: a judge that bounds the file by
/// its characters credits it.
#[test]
fn a_release_beside_a_file_of_its_word_in_another_form_earns_no_credit() {
    let mut state = release_state(RELEASES);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::canonicalize(run)
        .expect("the run directory resolves")
        .join("invocation");
    let held = marker(&word).expect("the run's word reads as a bounded regular file");
    let written = String::from_utf8(held).expect("the word is text");
    let payload = written
        .strip_suffix('\n')
        .expect("a line feed ends the file");
    assert!(
        !payload.is_empty() && !payload.contains(['\n', '\r']) && written.len() <= 128,
        "the lane wrote one line of text within the judge's bound: {written:?}"
    );
    let form = format!(
        "the receipt's directory holds no word of its run at {}: the file is no one line of text \
         within 128 bytes",
        Text::from_os(word.as_os_str()).repr()
    );
    let mut not_text = payload.as_bytes().to_vec();
    not_text.extend([0xff, b'\n']);
    let forms: [(&str, Vec<u8>); 6] = [
        (
            "a carriage return ahead of the line feed",
            format!("{payload}\r\n").into_bytes(),
        ),
        ("no line feed", payload.as_bytes().to_vec()),
        (
            "the word on two lines",
            format!("{payload}\n{payload}\n").into_bytes(),
        ),
        ("a line feed alone", b"\n".to_vec()),
        ("no byte", Vec::new()),
        ("a byte that is no UTF-8", not_text),
    ];
    for (form_of, bytes) in forms {
        fs::write(&word, bytes).expect("the word's file is written");
        assert_eq!(
            state.judge(RELEASE, &[&receipt]),
            (1, release_refused(&form)),
            "{form_of}"
        );
    }
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let carried = events.matches(payload).count();
    assert_eq!(
        carried, 5,
        "each of the run's five events holds the word once"
    );
    let of_length = |length: usize| format!("{payload}{}", "0".repeat(length - payload.len()));
    // A word of as many bytes in fewer characters: U+00E9 takes two bytes.
    let wide = |length: usize| {
        let more = length - payload.len();
        format!(
            "{payload}{}{}",
            "\u{e9}".repeat(more / 2),
            "0".repeat(more % 2)
        )
    };
    let mut judged = Vec::new();
    for long in [of_length(127), of_length(128), wide(127), wide(128)] {
        fs::write(&word, format!("{long}\n")).expect("the word's file is written");
        fs::write(&log, events.replace(payload, &long)).expect("the log is written");
        fs::write(&receipt, recorded.replace(payload, &long)).expect("the receipt is written");
        judged.push((long.len(), state.judge(RELEASE, &[&receipt])));
    }
    assert!(
        wide(128).chars().count() < 127,
        "the wide word of 128 bytes holds fewer characters"
    );
    let credited = (0, release_credited());
    let refused = (1, release_refused(&form));
    assert_eq!(
        judged,
        [
            (127, credited.clone()),
            (128, refused.clone()),
            (127, credited),
            (128, refused)
        ],
        "a word of 127 bytes and one of 128, in the file and in every event, of one byte a \
         character and then of two"
    );
}

/// The reads hold each observation a receipt records to the log, a release's two and every
/// other: the controller-reset case names `KESTRIKE_MAPPINGS`, ends on the digest the lane read
/// ahead of it and relays its `observe: ` lines, and its receipt earns no credit over a log from
/// which every observation is gone. The judge refuses it by the first observation the case
/// records, which the log does not hold within the case's run.
/// An event of one of the two names in an entry of a role that records a release is held to the
/// log and to the word of the run, as the case of a release's name in another case's entry
/// holds.
/// A judge that holds a release's two observations to the log and no other credits here.
#[test]
fn a_case_that_releases_nothing_earns_no_credit_over_a_log_with_no_observation() {
    let (mut state, profile, case, receipt) = credited();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let observed = r#""kind": "observed""#;
    let first = events.lines().find(|line| line.contains(observed));
    let first = first.expect("the run relayed its observations");
    let name = first.split(r#""name": ""#).nth(1);
    let name = name.and_then(|rest| rest.split('"').next());
    let name = name.expect("an observation holds its name");
    let kept: String = events
        .lines()
        .filter(|line| !line.contains(observed))
        .map(|line| format!("{line}\n"))
        .collect();
    fs::write(&log, kept).expect("the log is written");
    let at = Text::from_os(log.as_os_str()).repr();
    let reason = format!(
        "{case} records the event '{name}' that the observer's log {at} does not hold between \
         the case's start event and its exit event"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &reason),
        "every observation is cut from the observer's log"
    );
}

/// In a role that records a release, what the reads of an entry's own events find of an event
/// of a release's name is given last of a judgment, where the check of such an event in every
/// entry stands, and behind that check's own sentence. The role runs an ordinary case, which
/// prints a line of the release's name, and then the release case, under a chain that names
/// the release ahead of the selection: the ordinary case's logged event meets the chain, and
/// the judge credits the run as the lane left it, and again with its log and its ordinary
/// entry laid anew from the log's own lines. Three receipts follow.
///
/// In the first the observation holds another word than the run's, in its line of the log and
/// in the entry's copy. The log holds it within the ordinary case's run, so the reads of that
/// entry find nothing, and the check of a release's name refuses the receipt by its own
/// sentence. In the second the observation and the case's start event trade their ordinals
/// and their lines, in the log and in the entry alike: the log holds every recorded event
/// under its ordinal, in their order, and holds the observation, with the run's word, ahead
/// of the start event the case records. The check of a release's name finds it in the log as
/// an observation of the case and leaves no reason, and the judge refuses the receipt by the
/// sentence of the entry's reads: the log does not hold the event within the case's run. The
/// third is the second with an event of the release's name under `ready` in the release's
/// own entry as well, and the judge gives the sentence of the release's own check alone.
///
/// A judge that compares no word credits the first receipt. One that holds an event of a
/// release's name to the log's observations wherever they stand, and not to its case's run,
/// credits the second, and one that gives the finding of the entry's reads at the entry's
/// place, ahead of the release's own check, gives the third that sentence.
#[test]
fn a_release_s_name_that_the_log_holds_for_an_ordinary_case_is_held_to_the_word_and_to_that_case_s_run()
 {
    let printed = format!("echo 'observe: {} {RECORD_SHA256}' >&2\n", RELEASED[1]);
    let mut state = staged(RELEASES, &[(ORDINARY[0], &printed), (RELEASE_CASE, "")]);
    chain(&mut state, [RELEASED[1], RELEASED[0]]);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the run as the lane left it, under a chain that the ordinary case's event met"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::read_to_string(run.join("invocation")).expect("the run's word reads");
    let lines: Vec<Object> = events.lines().map(parsed).collect();
    let place = |kind: &str| {
        let own = |event: &Object| {
            member(event, "case") == text(ORDINARY[0]) && member(event, "kind") == text(kind)
        };
        let place = lines.iter().position(own);
        place.unwrap_or_else(|| panic!("the log holds the ordinary case's {kind} event"))
    };
    let (started, observed) = (place("start"), place("observed"));
    assert_eq!(
        [
            member(&lines[observed], "name"),
            member(&lines[observed], "invocation")
        ],
        [text(RELEASED[1]), text(word.trim_end_matches('\n'))],
        "the ordinary case's observation is of the release's name and holds the run's word"
    );
    assert!(
        started < observed,
        "the lane appended the observation behind the case's start event"
    );
    // `laid` writes `lines` as the log and gives the ordinary case's entry, in the receipt the
    // lane left, the start event and the observation that stand at the two places of `lines`.
    let laid = |lines: &[Object], [started, observed]: [usize; 2]| {
        let event = |at: usize| Value::Object(lines[at].clone());
        let log_lines = (0..lines.len()).map(|at| json::line_sorted(&event(at)) + "\n");
        fs::write(&log, log_lines.collect::<String>()).expect("the log is written");
        let mut whole = parsed(&recorded);
        let ordinary = recorded_case(&mut whole, ORDINARY[0]);
        ordinary.insert("start", event(started));
        ordinary.insert("observed", Value::Array(vec![event(observed)]));
        fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    };
    laid(&lines, [started, observed]);
    let anew = state.judge(RELEASE, &[&receipt]);
    let mut reworded = lines.clone();
    reworded[observed].insert("invocation", text(&another_word(&word)));
    laid(&reworded, [started, observed]);
    let of_another_word = state.judge(RELEASE, &[&receipt]);
    let ordinals = [started, observed].map(|at| member(&lines[at], "ordinal"));
    let mut traded = lines.clone();
    traded[started].insert("ordinal", ordinals[1].clone());
    traded[observed].insert("ordinal", ordinals[0].clone());
    traded.swap(started, observed);
    // The start event now stands at the observation's place, and the observation at its.
    laid(&traded, [observed, started]);
    let outside_its_run = state.judge(RELEASE, &[&receipt]);
    let ready = [("kind", text("ready")), ("name", text(RELEASED[1]))];
    let event = started_as(&recorded, RELEASE_CASE, &ready);
    let traded = fs::read_to_string(&receipt).expect("the receipt reads");
    let both = planted_beside(&traded, RELEASE_CASE, "ready", event);
    fs::write(&receipt, both).expect("the receipt is written");
    let beside_the_release_s_own = state.judge(RELEASE, &[&receipt]);
    let at = Text::from_os(log.as_os_str()).repr();
    let outside = format!(
        "{} records the event '{}' that the observer's log {at} does not hold between the \
         case's start event and its exit event",
        ORDINARY[0], RELEASED[1]
    );
    assert_eq!(
        [
            anew,
            of_another_word,
            outside_its_run,
            beside_the_release_s_own
        ],
        [
            (0, release_credited()),
            (1, unlogged(&log, ORDINARY[0], RELEASED[1])),
            refused_by_its_files(RELEASE, &outside),
            (1, release_refused(&held_otherwise(&log, RELEASED[1])))
        ],
        "the log and the ordinary entry laid anew; the observation of another word; the \
         observation ahead of its case's start event; and that beside the release's own check"
    );
}

/// A release records a third observation, of another name than the release's two, which the
/// log holds behind the role's `end` event under the next ordinal: every recorded event stands
/// in the log, in the order of the ordinals, and the release's own two stand in their place.
/// The judge refuses the receipt by that observation, which the log does not hold between the
/// case's start event and its exit event. With the word of the run then gone from the
/// receipt's directory as well, the judge gives the word's sentence and not the
/// observation's: a release's own checks stand ahead of the defect of an event that the log
/// does not hold within the case's run. A judge that holds a release to its own checks alone
/// credits the first receipt, and one that reports the event ahead of the release's own
/// checks gives the other sentence for the second.
#[test]
fn a_release_s_further_observation_behind_its_exit_event_earns_no_credit() {
    let mut state = release_state(RELEASES);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "the release run as the lane left it"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let ordinals: Vec<Value> = events
        .lines()
        .map(|line| member(&parsed(line), "ordinal"))
        .collect();
    assert_eq!(
        ordinals,
        (1..=5).map(integer).collect::<Vec<Value>>(),
        "the run's five events"
    );
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let case = first_case(&mut whole);
    let Value::Array(mut observed) = member(case, "observed") else {
        panic!("the case records its observations")
    };
    let Some(Value::Object(mut further)) = observed.last().cloned() else {
        panic!("the case records its release")
    };
    further.insert("name", text("further"));
    further.insert("ordinal", integer(6));
    let line = json::line_sorted(&Value::Object(further.clone()));
    observed.push(Value::Object(further));
    case.insert("observed", Value::Array(observed));
    fs::write(&log, format!("{events}{line}\n")).expect("the log is written");
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    let at = Text::from_os(log.as_os_str()).repr();
    let outside = format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} \
         records the event 'further' that the observer's log {at} does not hold between the \
         case's start event and its exit event\n"
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, outside),
        "a third observation behind the role's end event"
    );
    let run = receipt.parent().expect("the receipt stands in a directory");
    let word = fs::canonicalize(run)
        .expect("the run directory resolves")
        .join("invocation");
    fs::remove_file(&word).expect("the lane wrote the run's word into its directory");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, release_refused(&wordless(&word))),
        "the directory holds no word either"
    );
}

/// The judge's line for a release case whose entry records `recorded` as the lane's word of its
/// read behind the case, `the word '<word>'` or `no word`, where the exit event the case records
/// holds `logged`.
fn reworded(recorded: &str, logged: &str) -> String {
    format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} records \
         {recorded} of its read behind the case, and its exit event holds {logged}\n"
    )
}

/// An edit of a receipt, by one of the three functions below.
type Edit = fn(&mut Object);

/// The receipt `whole` with the lane's word of its read behind the first case set to `absent`.
fn worded_absent(whole: &mut Object) {
    first_case(whole).insert("mappings_unread", text("absent"));
}

/// The receipt `whole` with its role credited by its two summary fields.
fn summed_as_credited(whole: &mut Object) {
    let section = at(whole, "hardware");
    section.insert("credited", Value::Bool(true));
    section.insert("first_failure", Value::Null);
}

/// The receipt `whole` with the recorded digest as its first case's end digest and the lane's
/// word beside the null taken out.
fn ended_with_no_word(whole: &mut Object) {
    let case = first_case(whole);
    case.insert("mappings_after", text(RECORD_SHA256));
    case.remove("mappings_unread")
        .expect("the lane's word stands beside the null");
}

/// The lane writes its word of a read that gave no digest into the case's exit event as into the
/// case's entry, and the judge holds the entry's word to the event the log holds. The stand-in
/// releases the record the lane read and prints its two lines, and then a directory, or a file
/// one byte past the format's byte limit, stands at the record's path, so the lane records
/// `failed`, or `refused` with the role turned down. Each receipt is then changed alone, the log
/// and the transcripts standing as the run left them: the word set to `absent`; the word set to
/// `absent` and the two summary fields rewritten; and the recorded digest set as the end digest
/// with the word taken out, which the pass over the receipt's own values takes. The judge refuses
/// each by the exit event, whose word the receipt no longer holds. A judge that reads the word
/// from the receipt alone credits the first and the third, and refuses the second by another
/// line, that of the role's `end` event, which holds the status 1. A fourth receipt has its word
/// set to `absent` in the entry and in the entry's own copy of the exit event: the log holds no
/// such event, and the judge refuses it by that. A fifth starts from a release the judge
/// credits, whose read behind the case found the record, so neither its entry nor its exit
/// event holds a word. Its entry alone is given a null end digest and the word `absent`, which
/// the pass takes beside the release's two events, and the judge refuses it by the exit event,
/// which holds none: a judge that compares the two words only where the exit event holds one
/// credits it.
#[test]
fn a_word_of_the_read_behind_a_case_changed_in_the_receipt_alone_earns_no_credit() {
    let past = super::past_the_limit();
    let directory = "/usr/bin/mkdir \"$record\"\n";
    let grown = format!("/usr/bin/truncate -s {past} \"$record\"\n");
    let absent: Edit = worded_absent;
    let rows = [
        (directory, "failed", 0, vec![absent], "the word 'absent'"),
        (
            grown.as_str(),
            "refused",
            1,
            vec![absent, summed_as_credited],
            "the word 'absent'",
        ),
        (
            directory,
            "failed",
            0,
            vec![ended_with_no_word as Edit],
            "no word",
        ),
    ];
    let judged = rows.map(|(behind, word, code, edits, recorded)| {
        let mut state = release_ending(RELEASES, behind);
        let observer = state.observer();
        let ran = state.lane(RELEASE, &["--observer", &observer]);
        assert_eq!(ran.code, code, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let log = log_of(&receipt);
        let events = fs::read_to_string(&log).expect("the observer's log reads");
        let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
        assert_eq!(
            member(first_case(&mut whole), "mappings_unread"),
            text(word)
        );
        for edit in edits {
            edit(&mut whole);
        }
        fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
        let judged = state.judge(RELEASE, &[&receipt]);
        assert_eq!(
            fs::read_to_string(&log).expect("the observer's log reads"),
            events,
            "the log stands as the run left it"
        );
        let exits = events.lines().map(parsed);
        let mut exits = exits.filter(|event| member(event, "kind") == text("exit"));
        let exit = exits.next().expect("the log holds the case's exit event");
        let logged = (word, exit.get("mappings_unread").cloned());
        (judged, reworded(recorded, &format!("'{word}'")), logged)
    });
    let lines = judged.each_ref().map(|(judged, ..)| judged.clone());
    let refused = judged
        .each_ref()
        .map(|(_, refused, _)| (1, refused.clone()));
    assert_eq!(lines, refused, "the receipt alone is changed");
    let logged = judged.map(|(.., logged)| logged);
    let written = ["failed", "refused", "failed"].map(|word| (word, Some(text(word))));
    assert_eq!(logged, written, "each exit event holds the lane's word");
    let mut state = release_ending(RELEASES, directory);
    let observer = state.observer();
    let receipt = state
        .lane(RELEASE, &["--observer", &observer])
        .receipt_path();
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    worded_absent(&mut whole);
    let Some(Value::Object(end)) = first_case(&mut whole).get_mut("end") else {
        panic!("the case records its exit event")
    };
    assert_eq!(member(end, "mappings_unread"), text("failed"));
    end.insert("mappings_unread", text("absent"));
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    let log = Text::from_os(log_of(&receipt).as_os_str()).repr();
    let unlogged = format!(
        "{RELEASE}: not credited: role owner uncredited by its run's files: {RELEASE_CASE} records \
         an exit event that is not in the observer's log {log}\n"
    );
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, unlogged),
        "the entry's exit event is changed to match its word"
    );
    let (mut state, receipt) = kept(RELEASES);
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (0, release_credited()),
        "a release with no word in its entry and none in its exit event"
    );
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    assert!(
        !events.contains("mappings_unread"),
        "the log holds no word: {events}"
    );
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let case = first_case(&mut whole);
    case.insert("mappings_after", Value::Null);
    case.insert("mappings_unread", text("absent"));
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, reworded("the word 'absent'", "none")),
        "a null end digest and a word in the entry alone"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
}

/// The lane writes the digest of its read behind a case into the case's exit event where it is
/// another than the digest it read ahead of the case, and the judge refuses a case whose exit
/// event holds it. The reset role's stand-in rewrites its mappings file within the format's byte
/// limit while its case runs, and the release role's writes another record at the record's path
/// behind its release. Each role ends credited by the lane, which fails nothing where its two
/// digests differ, and its
/// entry records both digests and no `mappings_unread`; the judge refuses the receipt as the
/// lane left it by the pass's sentence on the digest at the case's end. The receipt's
/// `mappings_after` alone is then set back to the digest ahead of the case, the log and the
/// transcripts standing as the run left them: the pass finds two equal digests and no word, the
/// release's two observations stand in the log and in its transcripts, and the judge refuses by
/// the exit event, which holds the second digest. So it does the receipt as the lane left it
/// with its `mappings.sha256` alone set to the second digest, where the entry's two digests
/// and the event's are one. A judge that takes the entry's two digests
/// credits each edited receipt, one that compares the entry's `mappings_after` with the
/// event's member credits the second edit of the reset role, and a lane that writes the member
/// for a release alone, or for no case, leaves the reset role's credited.
#[test]
fn an_end_digest_set_back_in_the_receipt_alone_earns_no_credit_beside_the_exit_event_s_digest() {
    let (state, reset, root) = super::reset_role();
    let before = fs::read_to_string(state.at("mappings")).expect("the mappings file reads");
    let after = before.replace("nvme.kind=ebs", "nvme.kind=hdd");
    assert_ne!(after, before, "the rewrite changes the bytes");
    fs::write(state.at("next"), &after).expect("the second bytes are planted");
    let rewrite = format!("/usr/bin/cat '{root}/next' > '{root}/mappings'\n");
    fs::write(state.at("plan.then"), rewrite).expect("the stand-in's rewrite is planned");
    let digests = [&before, &after].map(|bytes| hexdigest(bytes.as_bytes()));
    let rewritten = (state, reset.profile, reset.case, digests);
    let digests = [RECORD_SHA256, OTHER_SHA256].map(str::to_owned);
    let replaced = release_ending(RELEASES, "replace\n");
    let replaced = (replaced, RELEASE, RELEASE_CASE.to_owned(), digests);
    for (mut state, profile, case, [first, second]) in [rewritten, replaced] {
        let observer = state.observer();
        let ran = state.lane(profile, &["--observer", &observer]);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let by_the_pass = format!(
            "{profile}: not credited: role owner uncredited by its evidence: {case} names a \
             mappings file that has another digest at the case's end than before it, or none\n"
        );
        assert_eq!(
            state.judge(profile, &[&receipt]),
            (1, by_the_pass),
            "{profile}: the receipt as the lane left it"
        );
        let log = log_of(&receipt);
        let events = fs::read_to_string(&log).expect("the observer's log reads");
        let left = fs::read_to_string(&receipt).expect("the receipt reads");
        let mut whole = parsed(&left);
        let entry = first_case(&mut whole);
        let Value::Object(mappings) = member(entry, "mappings") else {
            panic!("the case records the mappings file it started over: {entry:?}")
        };
        let recorded = (
            member(&mappings, "sha256"),
            member(entry, "mappings_after"),
            entry.get("mappings_unread").cloned(),
        );
        assert_eq!(recorded, (text(&first), text(&second), None), "{profile}");
        entry.insert("mappings_after", text(&first));
        fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
        let reason = format!(
            "{case} ended on another mappings digest than it started on: its exit event holds \
             '{second}'"
        );
        assert_eq!(
            state.judge(profile, &[&receipt]),
            refused_by_its_files(profile, &reason),
            "{profile}: the end digest alone is set back"
        );
        let mut whole = parsed(&left);
        let Some(Value::Object(mappings)) = first_case(&mut whole).get_mut("mappings") else {
            panic!("the case records the mappings file it started over")
        };
        mappings.insert("sha256", text(&second));
        fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
        assert_eq!(
            state.judge(profile, &[&receipt]),
            refused_by_its_files(profile, &reason),
            "{profile}: the digest ahead of the case alone is set to the second"
        );
        assert_eq!(
            fs::read_to_string(&log).expect("the observer's log reads"),
            events,
            "the log stands as the run left it"
        );
        let exits = events.lines().map(parsed);
        let mut exits = exits.filter(|event| member(event, "kind") == text("exit"));
        let exit = exits.next().expect("the log holds the case's exit event");
        assert_eq!(
            exit.get("mappings_changed"),
            Some(&text(&second)),
            "{profile}: the exit event holds the second digest"
        );
    }
}

/// The lane writes the digest that both of its reads of a case's mappings file gave into the
/// case's exit event, and the judge holds the entry's two digests to it. The reset role runs to
/// a credited receipt, and its exit event in the log holds the digest of the mappings file's
/// bytes as `mappings_unchanged`. With the entry's `mappings.sha256` and its `mappings_after`
/// both set to another digest in the receipt alone, the log and the transcripts standing as
/// the run left them, the pass finds two equal digests, and the judge refuses by the exit
/// event. A judge that takes the entry's two digests credits the edited receipt, and so does
/// the judge beside a lane that writes a digest only where its two reads differ.
#[test]
fn a_case_s_two_digests_changed_in_the_receipt_alone_earn_no_credit_beside_the_exit_event_s_digest()
{
    let (mut state, profile, case, receipt) = credited();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let bytes = fs::read(state.at("mappings")).expect("the mappings file reads");
    let digest = text(&hexdigest(&bytes));
    let exits = events.lines().map(parsed);
    let mut exits = exits.filter(|event| member(event, "kind") == text("exit"));
    let exit = exits.next().expect("the log holds the case's exit event");
    let held = ["mappings_unchanged", "mappings_changed"].map(|member| exit.get(member));
    assert_eq!(held, [Some(&digest), None], "the exit event's digest");
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let entry = first_case(&mut whole);
    let other = text(OTHER_SHA256);
    assert_eq!(member(entry, "mappings_after"), digest, "the end digest");
    entry.insert("mappings_after", other.clone());
    let Some(Value::Object(mappings)) = entry.get_mut("mappings") else {
        panic!("the case records the mappings file it started over")
    };
    assert_eq!(mappings.get("sha256"), Some(&digest), "the digest ahead");
    mappings.insert("sha256", other);
    fs::write(&receipt, json::text(&Value::Object(whole))).expect("the receipt is written");
    let reason = format!(
        "{case} records another mappings digest than the lane read: its exit event holds '{}'",
        hexdigest(&bytes)
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &reason),
        "both digests changed in the receipt alone"
    );
    assert_eq!(
        fs::read_to_string(&log).expect("the observer's log reads"),
        events,
        "the log stands as the run left it"
    );
}

/// The judge's line for the owner's receipt of `profile` refused by `reason` over its run's files.
fn refused_by_its_files(profile: &str, reason: &str) -> (u8, String) {
    let line =
        format!("{profile}: not credited: role owner uncredited by its run's files: {reason}\n");
    (1, line)
}

/// The count of the threads whose mask does not block SIGTERM, among `statuses`: each thread's
/// status record, or the error of its read. A thread that ended between the listing and the
/// read, whose read fails with `ENOENT` or `ESRCH`, is not counted.
///
/// # Panics
///
/// A read that fails with another error, a status with no `SigBlk` line and a mask that is no
/// hexadecimal number: each is a thread that lives and whose mask the scan did not read, which
/// counted as blocking would let the caller's count of one pass beside a second open thread.
fn unblocked(statuses: impl Iterator<Item = io::Result<String>>) -> usize {
    let open = |status: io::Result<String>| {
        let status = match status {
            Ok(status) => status,
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
                return None;
            }
            Err(error) => panic!("a thread's status cannot be read: {error}"),
        };
        let blocked = status.lines().find_map(|line| line.strip_prefix("SigBlk:"));
        let blocked = blocked.expect("a thread's status holds its SigBlk line");
        let blocked = u64::from_str_radix(blocked.trim(), 16).expect("a hexadecimal mask");
        (blocked & (1 << (libc::SIGTERM - 1)) == 0).then_some(())
    };
    statuses.filter_map(open).count()
}

/// The threads of the process `pid` whose mask does not block SIGTERM, by the `SigBlk` line of
/// each thread's status, as [`unblocked`] counts them. The count is of one listing: it does not
/// show that no other thread opens to the signal behind it.
fn open_to_sigterm(pid: libc::pid_t) -> usize {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).expect("the lane's threads list");
    let status = |task: io::Result<fs::DirEntry>| {
        fs::read_to_string(task.expect("a thread's entry").path().join("status"))
    };
    unblocked(tasks.map(status))
}

/// The thread scan counts a thread it could not read as neither open nor blocking: beside one
/// status that leaves SIGTERM unblocked, a status that blocks it and the reads of two threads
/// that ended, by `ENOENT` and by `ESRCH`, give the count 1, and a read that fails with `EACCES`
/// and a status with no `SigBlk` line each end the scan with a panic. A scan that drops every
/// status it cannot read returns 1 for both, and the interrupter then sends its signal beside a
/// thread whose mask it did not read. Two listings hold other numbers of open and of blocking
/// threads: blocking threads alone give 0, and two open threads beside one blocking thread give
/// 2. A scan that counts the blocking threads gives 2 and 1 for them, and one that stops at its
/// first open thread gives 1 for the second.
#[test]
fn the_thread_scan_refuses_a_living_thread_whose_mask_it_did_not_read() {
    let masked = |mask: &str| -> io::Result<String> {
        Ok(format!("Name:\tlane\nSigBlk:\t{mask}\nSigIgn:\t0\n"))
    };
    let gone = |code: i32| -> io::Result<String> { Err(io::Error::from_raw_os_error(code)) };
    let (open, blocking) = ("0000000000000000", "0000000000004000");
    let ended = [
        masked(open),
        masked(blocking),
        gone(libc::ENOENT),
        gone(libc::ESRCH),
    ];
    assert_eq!(unblocked(ended.into_iter()), 1, "two threads that ended");
    let blocked = [masked(blocking), masked(blocking)];
    assert_eq!(unblocked(blocked.into_iter()), 0, "blocking threads alone");
    let opened = [masked(open), masked(blocking), masked(open)];
    assert_eq!(unblocked(opened.into_iter()), 2, "two open threads");
    let unread = [
        ("a read refused", gone(libc::EACCES)),
        ("no SigBlk line", Ok("Name:\tlane\nSigIgn:\t0\n".to_owned())),
    ];
    for (what, status) in unread {
        let scan = AssertUnwindSafe(move || unblocked([masked(open), status].into_iter()));
        let scanned = panic::catch_unwind(scan);
        assert!(scanned.is_err(), "{what}: the scan gave {scanned:?}");
    }
}

/// Whether the process `pid` holds a descriptor of the file that stands at `log`, by the device
/// and inode of each entry of its descriptor table, as a lane does from its open of the log to
/// the close behind its append, the wait for the log's lock included.
fn holds_open(pid: libc::pid_t, log: &Path) -> bool {
    let Ok(wanted) = fs::metadata(log) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    let same = |entry: fs::DirEntry| {
        let open = fs::metadata(entry.path());
        open.is_ok_and(|open| (open.dev(), open.ino()) == (wanted.dev(), wanted.ino()))
    };
    entries.filter_map(Result::ok).any(same)
}

/// `interrupt_behind_the_case` arranges that the lane takes SIGTERM behind its last case and
/// ahead of the check at the role's end, and measures neither: under the lock it holds no
/// append writes its line, and an append that gives up at the lock's limit fails the caller's
/// assertions. It waits until the observer's
/// log `log` holds the case's start event and an event of kind `observed` for each
/// `observe: ` line of the stand-in's `plan.err` under `root`, so that the lane's relay has no
/// event left to append, and until the stand-in has named the lane's process in the file
/// `lane` under `root`. It pins that process where it carries `root` as the fixture's state.
/// It then takes the log's exclusive lock and makes the file `go` under `root`, for which the
/// stand-in waits, so the case ends and the lane's append of the case's exit event meets
/// that lock. Once the pinned process holds the log open, by [`holds_open`], the helper sends
/// it SIGTERM where one thread of it alone, the role's, does not block the signal, and only
/// then frees the lock: no append of the lane wrote its line between the lock's taking and
/// the send. It waits until the role has written its exit code or `returned`
/// has lost its sender, which the caller drops where the lane's call returns or unwinds. Each
/// wait ends, with a panic, two minutes after the call, and a panic ahead of the role's exit
/// code kills the pinned process. The log and the stand-in's file are each read through
/// [`marker`], which opens without waiting for a FIFO's writer, requires a regular file and
/// bounds its length: a read of either that fails is a file that does not hold its text yet,
/// so the deadline and the lane's return end those waits as well.
fn interrupt_behind_the_case(root: &Path, log: &Path, returned: &Receiver<()>) {
    let deadline = Instant::now() + Duration::from_secs(120);
    let over = || matches!(returned.try_recv(), Err(TryRecvError::Disconnected));
    let pause = |what: &str| {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(2));
    };
    let planned = fs::read_to_string(root.join("plan.err")).unwrap_or_default();
    let planned = planned.matches("observe: ").count();
    let relayed = || {
        let Ok(events) = marker(log) else {
            return false;
        };
        let events = String::from_utf8_lossy(&events);
        let observed = events.matches(r#""kind": "observed""#).count();
        events.contains(r#""kind": "start""#) && observed >= planned
    };
    while !relayed() {
        assert!(!over(), "the lane returned with no start event in the log");
        pause("the log holds the case's start event and its observations");
    }
    let named = || marker(&root.join("lane"));
    while named().is_err() {
        assert!(!over(), "the stand-in named the lane");
        pause("the stand-in names the lane");
    }
    let lane = named().expect("the stand-in named the lane");
    let lane = String::from_utf8(lane).expect("the stand-in's file is UTF-8");
    let pid = lane.lines().next().expect("the lane's process");
    let pid: libc::pid_t = pid.parse().expect("a process id");
    let lane = Pinned::carrying(pid, STATE, root.as_os_str())
        .expect("the process the stand-in named carries the lane's state");
    let lock = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(log)
        .expect("the log opens");
    while lock.try_lock().is_err() {
        pause("the log's lock is free");
    }
    fs::write(root.join("go"), "").expect("the stand-in is let go");
    while !holds_open(pid, log) {
        assert!(
            !over(),
            "the lane returned ahead of its wait for the log's lock"
        );
        pause("the lane waits for the log's lock");
    }
    assert_eq!(open_to_sigterm(pid), 1, "one thread takes SIGTERM");
    let sent = lane.signal(libc::SIGTERM).expect("the signal is sent");
    assert!(sent, "the lane takes the signal");
    drop(lock);
    while !root.join("code").exists() && !over() {
        pause("the role ends");
    }
    lane.released();
}

/// The lane ends a role uncredited for a cause that leaves nothing in a case's entry: a signal
/// behind the last case. The stand-in case names the lane's process and waits for a file of the
/// state. The role's process starts with SIGTERM blocked, which leaves the role's thread as the
/// one that takes it. A thread of this case takes the log's lock, lets the case end, waits
/// until the lane's process holds the log open, as it does while its append of the case's exit
/// event waits on that lock, sends the lane SIGTERM and only then frees the lock: the thread
/// arranges that the role takes the signal behind its last case and ahead of the check at its
/// end, and the case asserts the outcome. The lane exits 5
/// with the signal as the role's first failure, and the last line
/// of the log is the role's `end` event with the
/// status 5. The judge refuses the receipt as the lane left it by the pass's sentence. The
/// receipt's `credited` line and its `first_failure` line are then rewritten as text, and no other
/// line: the pass over the receipt's own values leaves no reason, and the judge refuses by the
/// role's `end` event. A judge that reads no `end` event credits the rewritten receipt, and so
/// does one that asks only that an `end` event of the role stands.
#[test]
fn a_role_the_lane_ended_on_a_signal_behind_its_last_case_stays_refused_with_its_summary_rewritten()
{
    let (mut state, profile) = runnable();
    let observer = state.observer();
    let root = state.path.clone();
    let then = format!(
        "printf '%s\\n' \"$PPID\" > '{0}/lane.new' || exit 9\n\
         /usr/bin/mv '{0}/lane.new' '{0}/lane' || exit 9\n\
         while [ ! -e '{0}/go' ]; do /usr/bin/sleep 0.01; done\n",
        root.to_str().expect("UTF-8")
    );
    fs::write(state.at("plan.then"), then).expect("the stand-in's wait is planned");
    let log = PathBuf::from(&observer).join("e7.jsonl");
    state.term_blocked = true;
    let (returns, returned) = mpsc::channel::<()>();
    let ran = thread::scope(|scope| {
        let (root, log) = (&root, &log);
        let interrupter = scope.spawn(move || interrupt_behind_the_case(root, log, &returned));
        let ran = {
            let _returns = returns;
            state.lane(profile, &["--observer", &observer])
        };
        interrupter.join().expect("the lane is interrupted");
        ran
    });
    let interrupted = "interrupted by signal 15";
    let verdict = format!("{profile}/owner: not credited: {interrupted}\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (5, verdict.as_str()),
        "{}",
        ran.err
    );
    let receipt = ran.receipt_path();
    let left = fs::read_to_string(&receipt).expect("the receipt reads");
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let end = parsed(events.lines().last().expect("the log holds a line"));
    assert_eq!(
        (member(&end, "kind"), member(&end, "status")),
        (text("end"), integer(5)),
        "the log ends with the role's end event: {events}"
    );
    let by_the_pass = format!("{profile}: not credited: role owner uncredited: {interrupted}\n");
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (1, by_the_pass),
        "the receipt as the lane left it"
    );
    let rewritten = left
        .replacen(r#""credited": false"#, r#""credited": true"#, 1)
        .replacen(
            &format!(r#""first_failure": "{interrupted}""#),
            r#""first_failure": null"#,
            1,
        );
    let differing = left.lines().zip(rewritten.lines());
    let differing = differing.filter(|(left, rewritten)| left != rewritten);
    assert_eq!(
        (differing.count(), rewritten.lines().count()),
        (2, left.lines().count()),
        "two lines are rewritten and no other"
    );
    fs::write(&receipt, rewritten).expect("the receipt is written");
    let at = Text::from_os(log_of(&receipt).as_os_str()).repr();
    let reason = format!(
        "the role ended with the status 5, not 0, by its end event in the observer's log {at}"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &reason),
        "the two summary lines are rewritten behind a role the lane ended with the status 5"
    );
}

/// The interrupter signals a process only where it carries this fixture's state. With the id of a
/// process that does not, a `sleep` this case starts, in the file the stand-in writes, the helper
/// ends with the panic of its refusal of that process, by the words of a living process whose
/// environment was read and lacks the state, and the process lives on: a refusal for another
/// cause, as an environment that could not be read, is not this one. The `sleep`
/// starts with SIGTERM at its default action and unblocked, whatever this process inherited, and
/// the case then sends it one through the child's own pidfd and reads the status of a process
/// that the signal ended: the process that lived on is one that a SIGTERM ends. A helper that
/// signals the id it reads ends the process ahead of that, also where this process ignores or
/// blocks SIGTERM, and its later panic, at its wait for a lane that holds the log open, is not the
/// refusal's.
#[test]
fn the_interrupter_signals_no_process_that_lacks_the_lane_s_state() {
    use std::os::unix::process::ExitStatusExt as _;
    let state = State::new();
    let root = &state.path;
    let log = root.join("log.jsonl");
    fs::write(&log, "{\"kind\": \"start\"}\n").expect("the log is written");
    let mut stray = Command::new("/usr/bin/sleep");
    stray.arg("60");
    crate::chaos_receipt_replay::defaulted(&mut stray, &[libc::SIGTERM]);
    let mut stray = stray.spawn().expect("the stray process starts");
    let lane = format!("{}\n{}\n", stray.id(), root.display());
    fs::write(root.join("lane"), lane).expect("the stray process is named");
    let (_held, returned) = mpsc::channel::<()>();
    let helped = thread::scope(|scope| {
        let log = &log;
        let helper = scope.spawn(move || interrupt_behind_the_case(root, log, &returned));
        helper.join()
    });
    let waited = |stray: &mut std::process::Child, bound: Duration| {
        let deadline = Instant::now() + bound;
        let mut ended = None;
        while ended.is_none() && Instant::now() < deadline {
            ended = stray.try_wait().expect("the stray process's status reads");
            thread::sleep(Duration::from_millis(2));
        }
        ended
    };
    let ended = waited(&mut stray, Duration::from_millis(500));
    let mut taken = None;
    if ended.is_none() {
        let held = Pinned::child(&stray);
        if held.signal(libc::SIGTERM).is_ok_and(|sent| sent) {
            taken = waited(&mut stray, Duration::from_secs(10));
        }
    }
    let _ = stray.kill();
    let _ = stray.wait();
    let refusal = helped.expect_err("the helper refuses the process");
    let said = panic_text(&*refusal);
    let lacking = format!(
        "the process {} is no process of this case: it carries no token",
        stray.id()
    );
    assert!(
        said.starts_with("the process the stand-in named carries the lane's state")
            && said.contains(&lacking),
        "the helper's panic is its refusal of a process that lacks the state: {said}"
    );
    assert_eq!(ended, None, "the stray process took no signal");
    assert_eq!(
        taken.and_then(|status| status.signal()),
        Some(libc::SIGTERM),
        "a SIGTERM sent to the stray process ends it"
    );
}

/// The words of a panic's payload, and none for a payload that is no text.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
    let text = payload.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default()
}

/// The interrupter opens neither of its two files in a way that waits for a FIFO's writer. With
/// a FIFO that has no writer at the log's path and the lane's call returned, it ends with the
/// panic of a lane that returned with no start event; with a log that holds a start event and
/// such a FIFO in the place of the stand-in's file, it ends with the panic of that file's read.
/// Each helper runs in a thread of its own and has ten seconds to answer, by [`answered`]:
/// behind them this case opens the FIFO for writing, again and again for up to twenty seconds
/// more, which lets an open that waits on it go on, and then fails by those ten seconds. It
/// joins a helper only once the helper has answered or ended, and a helper that has done
/// neither at that bound stays detached. A helper that opens
/// either file with a blocking open waits there for a writer, past its own deadline and past
/// the lane's return.
#[test]
fn the_interrupter_waits_on_no_fifo_in_the_place_of_the_log_or_of_the_stand_in_s_file() {
    let state = State::new();
    let root = &state.path;
    let started = root.join("started.jsonl");
    fs::write(&started, "{\"kind\": \"start\"}\n").expect("the log is written");
    let rows = [
        (
            root.join("log.fifo"),
            root.join("log.fifo"),
            "the lane returned with no start event in the log",
        ),
        (root.join("lane"), started, "the stand-in named the lane"),
    ];
    for (fifo, log, refusal) in rows {
        let made = Command::new("/usr/bin/mkfifo").arg(&fifo).status();
        assert!(made.is_ok_and(|made| made.success()), "the FIFO is made");
        let (returns, returned) = mpsc::channel::<()>();
        drop(returns);
        let (ends, ended) = mpsc::channel();
        let helper = {
            let root = root.clone();
            thread::spawn(move || {
                let helped = panic::catch_unwind(AssertUnwindSafe(|| {
                    interrupt_behind_the_case(&root, &log, &returned);
                }));
                let said = helped.err().map(|payload| panic_text(&*payload).to_owned());
                let _ = ends.send(said);
            })
        };
        let (said, released) = answered(&fifo, &ended);
        if released {
            helper.join().expect("the helper's thread ends");
        }
        let said = said.expect("the helper waits on no FIFO");
        let said = said.expect("the helper ends with a panic");
        assert!(said.contains(refusal), "{said}, not {refusal}");
    }
}

/// A credited run's log holds the role's one `end` event, with the status 0, as its last line.
/// With that line cut from the log the judge refuses the receipt, which the lane wrote as
/// credited, by a reason that names the log; with the line's status changed to 1 it refuses by
/// that status; with the line whole but for its line feed, as a write that failed ahead of the
/// line feed leaves it, it refuses as for a log with no such event; and with the log put back as
/// the run left it the receipt credits again. A judge that reads no `end` event credits each
/// changed log, one that takes a log without the event credits the first, one that asks only
/// that the event stands credits the second, and one that takes an event whose line has no end
/// credits the third.
#[test]
fn a_receipt_whose_role_s_end_event_was_cut_from_the_observer_s_log_or_changed_there_is_refused() {
    let (mut state, profile, _, receipt) = credited();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let mut ends = events
        .lines()
        .filter(|line| line.contains(r#""kind": "end""#));
    let (Some(end), None) = (ends.next(), ends.next()) else {
        panic!("the log holds the role's one end event: {events}")
    };
    let cut = events
        .strip_suffix(&format!("{end}\n"))
        .expect("the end event is the log's last line");
    let at = Text::from_os(log.as_os_str()).repr();
    fs::write(&log, cut).expect("the log is written");
    let gone = format!(
        "the observer's log {at} holds no end event of the role behind its last case's exit event"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &gone),
        "the role's end event is cut from the observer's log"
    );
    let changed = end.replacen(r#""status": 0"#, r#""status": 1"#, 1);
    assert_ne!(changed, end, "the end event recorded the status 0");
    fs::write(&log, format!("{cut}{changed}\n")).expect("the log is written");
    let reason = format!(
        "the role ended with the status 1, not 0, by its end event in the observer's log {at}"
    );
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &reason),
        "the end event's status is changed in the observer's log"
    );
    let unended = events
        .strip_suffix('\n')
        .expect("the log ends with a line feed");
    fs::write(&log, unended).expect("the log is written");
    assert_eq!(
        state.judge(profile, &[&receipt]),
        refused_by_its_files(profile, &gone),
        "the end event's line holds no line feed"
    );
    fs::write(&log, &events).expect("the log is written");
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (0, format!("{profile}: credited on platform row {ROW}\n")),
        "the log as the run left it"
    );
}

/// A role's `end` event names the run it ends. The lane writes into it, as `last_exit`, the
/// `ordinal` of the exit event that the role's last case records, which its observer gave that
/// event under the log's lock: an integer, and the ordinal of the log's last exit event and of
/// the receipt's copy alike. The judge credits the receipt beside that log. With the member
/// cut from the event's line, and with it set to the next ordinal, the judge refuses the
/// receipt by a reason that names the log, and with the log put back as the run left it the
/// receipt credits again. A lane that writes no such member fails the first comparison, and a
/// judge that takes the first `end` event behind the last exit event by its place credits
/// both changed logs.
#[test]
fn a_credited_role_s_end_event_names_its_last_exit_event_and_the_judge_holds_it_to_that() {
    let (mut state, profile, _, receipt) = credited();
    let log = log_of(&receipt);
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let of_kind = |kind: &str| {
        let mut each = events.lines().map(parsed);
        let last = each.rfind(|event| member(event, "kind") == text(kind));
        last.unwrap_or_else(|| panic!("the log holds an event of kind {kind}: {events}"))
    };
    let (exit, end) = (of_kind("exit"), of_kind("end"));
    let ordinal = member(&exit, "ordinal");
    assert!(matches!(ordinal, Value::Integer(_)), "{exit:?}");
    assert_eq!(
        member(&end, "last_exit"),
        ordinal,
        "the end event names the last exit event: {end:?}"
    );
    let mut whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    let recorded = at(first_case(&mut whole), "end");
    assert_eq!(member(recorded, "ordinal"), ordinal, "the receipt's copy");
    let Value::Integer(named) = &ordinal else {
        unreachable!("the ordinal is an integer")
    };
    let link = format!(r#""last_exit": {named}, "#);
    let next: u64 = named.to_string().parse().expect("an ordinal is a count");
    let next = format!(r#""last_exit": {}, "#, next + 1);
    let at = Text::from_os(log.as_os_str()).repr();
    let reason = format!(
        "the observer's log {at} holds an end event of the role behind its last case's exit event \
         that does not name that exit event"
    );
    for (what, linked) in [
        ("the link is cut from the end event", ""),
        ("the end event names the next ordinal", next.as_str()),
    ] {
        let changed = events.replacen(&link, linked, 1);
        assert_ne!(changed, events, "the log holds {link}");
        fs::write(&log, changed).expect("the log is written");
        assert_eq!(
            state.judge(profile, &[&receipt]),
            refused_by_its_files(profile, &reason),
            "{what}"
        );
    }
    fs::write(&log, &events).expect("the log is written");
    assert_eq!(
        state.judge(profile, &[&receipt]),
        (0, format!("{profile}: credited on platform row {ROW}\n")),
        "the log as the run left it"
    );
}
