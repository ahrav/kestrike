use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::fis_controller::{Failure, Judged};
use kestrike_tools::host_stop::{Interrupted, Signal};
use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::python::hexdigest;

use crate::fis_support::ending::{Closing, DIGESTS, Ended, How};
use crate::fis_support::episode::{
    CREATED, PROFILES_SHA256, Scene, T0, create, describe, described, describes, multi_attach,
    volume,
};
use crate::fis_support::fis::{Fis, LanePlan, Lost, Plan};
use crate::fis_support::service::{Cleaned, Run};
use crate::fis_support::{delivered, hardware_manifest, member};

const STOP: &str = "fis stop-experiment";

const STOPPING: &str = "fis-family-stop";

const LATENCY: &str = "fis-read-latency";

fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn whole(number: i64) -> Value {
    crate::fis_support::value(&number.to_string())
}

fn credit() -> Vec<Judged> {
    vec![Judged::Reasons(Vec::new())]
}

fn observing(observe: &[&'static str]) -> LanePlan {
    LanePlan {
        observe: observe.to_vec(),
        ..LanePlan::default()
    }
}

fn stopping() -> LanePlan {
    LanePlan {
        seconds: 1.0,
        ..observing(&["timeout", "stop"])
    }
}

struct Told {
    ended: Ended,
    scene: Scene,
    fis: Fis,
}

fn told(
    label: &str,
    profile: &str,
    sets: &[(&str, &str)],
    plan: Plan,
    lane: LanePlan,
    close: impl FnOnce(&mut Closing),
    answers: Vec<Judged>,
) -> Told {
    let mut scene = Scene::new(label, profile);
    for (key, new) in sets {
        scene.profile_set(key, new);
    }
    told_on(scene, plan, lane, close, answers)
}

fn told_on(
    mut scene: Scene,
    plan: Plan,
    lane: LanePlan,
    close: impl FnOnce(&mut Closing),
    answers: Vec<Judged>,
) -> Told {
    let mut closing = Closing::of(&lane);
    close(&mut closing);
    let mut fis = scene.fis(plan, lane);
    for answer in answers {
        scene.plane.judges.answer(answer);
    }
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    Told { ended, scene, fis }
}

impl Told {
    fn credited(&self) {
        let ended = &self.ended;
        let bytes = fs::read(&ended.receipt).expect("the lane receipt reads");
        assert_eq!(ended.judged.len(), 1, "{:?}", ended.section);
        let asked = &ended.judged[0];
        assert_eq!(asked.receipt, bytes);
        assert_eq!(Some(&asked.identity), ended.identity.as_ref());
        assert_eq!(asked.hardware_manifest, hardware_manifest());
        assert_eq!(asked.top, crate::fis_support::tree());
        assert_eq!(ended.digests(), DIGESTS, "{:?}", ended.section);
        assert_eq!(ended.text("lane_receipt_sha256"), hexdigest(&bytes));
        let manifest = fs::read(hardware_manifest()).expect("the hardware manifest reads");
        let path = hardware_manifest().canonicalize().expect("it resolves");
        let named = format!(
            r#"{{"path": "{}", "sha256": "{}"}}"#,
            path.display(),
            hexdigest(&manifest)
        );
        assert_eq!(
            ended.get("hardware_manifest"),
            Some(&crate::fis_support::value(&named))
        );
        assert_eq!(ended.text("fis_profiles_sha256"), PROFILES_SHA256);
        let name = self.scene.name.to_str().expect("UTF-8");
        let row = member(&self.scene.profiles, &["profiles", name]);
        assert_eq!(
            ended.text("profile_sha256"),
            hexdigest(json::text_sorted(row).as_bytes())
        );
    }

    fn uncredited(&self, asked: usize) {
        assert_eq!(self.ended.judged.len(), asked, "{:?}", self.ended.section);
        assert_eq!(self.ended.digests(), [""; 0], "{:?}", self.ended.section);
    }

    fn outcome(&self) -> (String, String) {
        (self.ended.verdict(), self.ended.text("status"))
    }

    fn receipt_recorded(&self) {
        let path = self.ended.receipt.display().to_string();
        assert_eq!(self.ended.get("lane_receipt"), Some(&string(&path)));
    }
}

#[test]
fn an_early_stop_the_case_proves_halts_the_experiment_and_holds() {
    let sets = [("duration_seconds", "10")];
    let plan = Plan::default();
    let told = told(
        "end-early-stop",
        STOPPING,
        &sets,
        plan,
        stopping(),
        |_| {},
        credit(),
    );
    assert_eq!(told.outcome(), ("HELD".into(), "HALTED".into()));
    assert_eq!(told.ended.text("abort"), "stopped");
    assert!(told.ended.get("stop_under_fault").is_some());
    assert!(told.ended.proof());
    assert_eq!(told.ended.exit(), Some(whole(0)));
    told.credited();
    told.receipt_recorded();
}

#[test]
fn a_stop_the_case_proves_only_after_the_fault_ended_earns_no_credit() {
    for (after_end, proven) in [(vec!["stop"], false), (vec!["restored"], true)] {
        let observe: &[&'static str] = if proven {
            &["timeout", "restored"]
        } else {
            &["timeout", "stop"]
        };
        let close = |closing: &mut Closing| {
            closing.observe = observe.to_vec();
            closing.after_end = after_end;
        };
        let lane = observing(&["timeout"]);
        let plan = Plan {
            run_seconds: Some(1.0),
            ..Plan::default()
        };
        let told = told("end-late-stop", STOPPING, &[], plan, lane, close, credit());
        assert_eq!(told.ended.text("status"), "COMPLETED");
        assert_eq!(told.ended.get("abort"), Some(&Value::Null));
        assert_eq!(told.ended.proof(), proven);
        if proven {
            assert_eq!(told.ended.verdict(), "HELD");
        } else {
            assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
            assert!(told.ended.failure().contains("proven stop"));
        }
        told.credited();
    }
}

fn stop_behind_the_fault(label: &str, plan: Plan) {
    let lane = LanePlan {
        after_started_seconds: vec![("stop", 2.5)],
        ..observing(&["timeout", "stop"])
    };
    let sets = [("duration_seconds", "2")];
    let told = told(label, STOPPING, &sets, plan, lane, |_| {}, credit());
    assert_eq!(told.outcome(), ("INCONCLUSIVE".into(), "COMPLETED".into()));
    assert!(told.ended.failure().contains("proven stop"));
    assert_eq!(told.ended.get("abort"), Some(&Value::Null));
    assert!(told.ended.get("stop_under_fault").is_none());
    assert!(!told.ended.proof());
    assert!(!told.fis.calls().contains(&STOP.to_owned()));
    told.credited();
}

#[test]
fn a_stop_proven_after_the_action_ended_but_before_its_terminal_report_earns_no_credit() {
    let plan = Plan {
        terminal_lag_seconds: 2.0,
        ..Plan::default()
    };
    stop_behind_the_fault("end-stop-lag", plan);
}

#[test]
fn a_stop_proven_while_the_api_still_reports_the_ended_action_running_earns_no_credit() {
    let plan = Plan {
        action_lag_seconds: 1.5,
        terminal_lag_seconds: 1.5,
        ..Plan::default()
    };
    stop_behind_the_fault("end-stop-action-lag", plan);
}

#[test]
fn a_case_that_aborted_under_the_fault_is_disproven() {
    let close = |closing: &mut Closing| {
        closing.credited = "false";
        closing.aborted = true;
        closing.exit = 1;
    };
    let lane = observing(&["timeout"]);
    let told = told(
        "end-aborted",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        close,
        vec![],
    );
    assert_eq!(told.ended.verdict(), "DISPROVEN");
    assert_eq!(
        told.ended.failure(),
        "the case's lane receipt is uncredited and its case died by signal 6"
    );
    assert_eq!(told.ended.exit(), Some(whole(1)));
    assert!(!told.ended.proof());
    told.uncredited(0);
}

#[test]
fn a_timeout_appended_just_before_the_terminal_poll_still_counts() {
    let plan = Plan {
        run_seconds: Some(100.0),
        terminal_on_timeout: true,
        ..Plan::default()
    };
    let lane = LanePlan::default();
    let told = told(
        "end-terminal-poll",
        LATENCY,
        &[],
        plan,
        lane,
        |_| {},
        credit(),
    );
    assert_eq!(told.outcome(), ("HELD".into(), "COMPLETED".into()));
    assert!(told.ended.get("first_timeout").is_some());
    assert!(told.ended.proof());
    told.credited();
}

fn unready(label: &str, profile: &str) -> Scene {
    let mut scene = Scene::new(label, profile);
    scene.profile_set("ready_seconds", "1");
    scene.replies(vec![describes(&volume(&[]))]);
    scene
}

#[test]
fn a_case_without_restored_bytes_or_a_receipt_or_readiness_earns_no_credit() {
    let lane = observing(&["timeout"]);
    let told1 = told(
        "end-no-restored",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        |_| {},
        credit(),
    );
    assert_eq!(told1.outcome(), ("INCONCLUSIVE".into(), "COMPLETED".into()));
    assert_eq!(
        told1.ended.failure(),
        "the case observed no restored bytes after the fault ended or proven stop under it"
    );
    assert!(!told1.ended.proof());
    told1.credited();

    let close = |closing: &mut Closing| closing.no_receipt = true;
    let lane = LanePlan::default();
    let told2 = told(
        "end-no-receipt",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        close,
        vec![],
    );
    assert_eq!(told2.ended.verdict(), "INCONCLUSIVE");
    assert_eq!(
        told2.ended.failure(),
        "the case wrote no readable lane receipt"
    );
    assert_eq!(told2.ended.get("lane_receipt"), Some(&Value::Null));
    assert!(told2.ended.proof());
    told2.uncredited(0);

    let mut scene = unready("end-no-readiness", LATENCY);
    let ended = scene.left(Closing::of(&LanePlan::default()));
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.verdict(), "INCONCLUSIVE");
    assert!(ended.failure().contains("before its readiness"));
    assert_eq!(ended.exit(), Some(whole(1)));
    assert!(ended.judged.is_empty() && ended.digests().is_empty());
    assert!(!ended.proof());
    assert!(ended.signals.is_empty());
    assert!(
        !ended.abandoned_mark,
        "the settled case's abandon mark is removed"
    );
}

fn failed_case(closing: &mut Closing) {
    closing.credited = "false";
    closing.failed = true;
    closing.exit = 1;
}

#[test]
fn a_case_that_fails_under_the_fault_before_its_restoration_is_disproven() {
    let lane = observing(&["timeout"]);
    let plan = Plan::default();
    let told = told("end-failed", LATENCY, &[], plan, lane, failed_case, vec![]);
    assert_eq!(told.ended.verdict(), "DISPROVEN");
    assert_eq!(
        told.ended.failure(),
        "the case's lane receipt is uncredited and its test failed"
    );
    assert_eq!(told.ended.exit(), Some(whole(1)));
    told.uncredited(0);
}

#[test]
fn a_case_that_fails_under_a_partial_fault_leaves_the_row_invalid() {
    let plan = Plan {
        partial_on_terminal: true,
        ..Plan::default()
    };
    let close = |closing: &mut Closing| closing.failed_before_abandon = true;
    let lane = LanePlan::default();
    let told = told("end-partial", LATENCY, &[], plan, lane, close, vec![]);
    assert_eq!(told.ended.verdict(), "INVALID");
    assert!(told.ended.failure().contains("partially"));
    assert_eq!(told.ended.exit(), Some(whole(1)));
    assert!(told.ended.get("diagnostic").is_none());
    assert!(!told.ended.abandoned_mark);
    told.receipt_recorded();
    told.uncredited(0);
}

#[test]
fn a_case_that_fails_after_the_fault_started_without_a_timeout_is_disproven() {
    let plan = Plan {
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let lane = observing(&[]);
    let told = told(
        "end-failed-early",
        LATENCY,
        &[],
        plan,
        lane,
        failed_case,
        vec![],
    );
    assert_eq!(told.ended.verdict(), "DISPROVEN");
    assert!(told.ended.failure().contains("uncredited"));
    let diagnostic = told.ended.text("diagnostic");
    assert!(
        diagnostic.contains("before the case observed a timeout")
            || diagnostic.contains("without an observed timeout"),
        "{diagnostic}"
    );
    let Some(Value::Object(window)) = told.ended.get("effect_window") else {
        panic!("the fault started: {:?}", told.ended.section);
    };
    assert!(window.get("start_ordinal").is_some());
    assert!(told.ended.get("first_timeout").is_none());
    assert!(
        told.ended.signals.is_empty(),
        "the ended case gets no signal"
    );
    assert!(!told.ended.abandoned_mark);
    told.uncredited(0);
}

#[test]
fn a_passing_case_the_lane_leaves_uncredited_is_inconclusive_with_the_lane_reason() {
    let close = |closing: &mut Closing| {
        closing.credited = "false";
        closing.first_failure = r#""Inconclusive: platform row unsupported: x86_64-nitro-ebs""#;
        closing.exit = 1;
    };
    let lane = LanePlan::default();
    let told = told(
        "end-unsupported",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        close,
        vec![],
    );
    assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
    assert_eq!(
        told.ended.failure(),
        "the case's lane receipt is uncredited with its test passing: \
         Inconclusive: platform row unsupported: x86_64-nitro-ebs"
    );
    assert!(told.ended.proof());
    told.uncredited(0);
}

/// The lane leaves an entry with its exit event `end` and no `summary` for a case whose
/// transcript it could not read. The receipt here holds such an entry with an exit of 101, as a
/// failed test leaves it, and the lane's sentence on the transcript. The verdict is INCONCLUSIVE
/// and the reason says that the test's result was not read: a controller that takes the absent
/// `summary` as one with no failed line says that the test passed.
#[test]
fn a_case_whose_transcript_the_lane_did_not_read_is_inconclusive_and_not_called_passing() {
    let close = |closing: &mut Closing| {
        closing.credited = "false";
        closing.first_failure =
            r#""case has a transcript at '/run/case.stderr' that cannot be read""#;
        closing.cases = Some(r#"[{"id": "case", "exit": 101, "end": {"kind": "exit"}}]"#);
        closing.exit = 1;
    };
    let lane = LanePlan::default();
    let plan = Plan::default();
    let told = told("end-unread", LATENCY, &[], plan, lane, close, vec![]);
    assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
    assert_eq!(
        told.ended.failure(),
        "the case's lane receipt is uncredited and its test's result was not read: \
         case has a transcript at '/run/case.stderr' that cannot be read"
    );
    assert!(told.ended.proof());
    told.uncredited(0);
}

/// The lane records a case's exit ahead of its exit event and reads the transcripts behind that
/// event. Where the event's append fails, the lane ends the case there: the entry holds its start
/// event and an exit of 101, neither `end` nor `summary`, and the receipt holds the lane's
/// sentence on the append, under a supervisor that exited 2. No transcript was read, the verdict
/// is INCONCLUSIVE, and the reason says that the test's result was not read: a controller that
/// takes a result for unread only beside the exit event says that the test passed. So does the
/// reason of every other receipt that holds an entry with no summary line, or no entry: an entry
/// with no exit and no summary, of a case that did not start or whose supervision failed behind
/// its start; an exit of 101 or of 0 beside a summary of no line; an entry with a passing line
/// beside one with none; and no case at all. A controller that calls a receipt passing
/// wherever it finds no failed line, no death and no exit without a summary gives each of
/// those the words of a passing test. The entry of an exit of 0 beside a passing line keeps
/// those words.
#[test]
fn a_case_whose_exit_event_the_lane_could_not_append_is_not_called_passing() {
    let unstarted = "the case's lane receipt is uncredited and its test's result was not read: \
                     case lacks inputs ['KESTRIKE_MAPPINGS']";
    let lacks = r#""case lacks inputs ['KESTRIKE_MAPPINGS']""#;
    let rows = [
        (
            r#"[{"id": "case", "start": {"kind": "start"}, "exit": 101}]"#,
            r#""the observer's log cannot be appended: no room""#,
            2,
            "the case's lane receipt is uncredited and its test's result was not read: the \
             observer's log cannot be appended: no room",
        ),
        (r#"[{"id": "case"}]"#, lacks, 1, unstarted),
        (
            r#"[{"id": "case", "start": {"kind": "start"}, "ready": null, "seconds": 0.5}]"#,
            lacks,
            2,
            unstarted,
        ),
        (
            r#"[{"id": "case", "exit": 101, "summary": []}]"#,
            lacks,
            1,
            unstarted,
        ),
        (
            r#"[{"id": "case", "exit": 0, "summary": []}]"#,
            lacks,
            1,
            unstarted,
        ),
        (
            r#"[{"id": "case", "exit": 0, "summary": ["test result: ok. 1 passed; 0 failed"]},
            {"id": "next", "exit": 0, "summary": []}]"#,
            lacks,
            1,
            unstarted,
        ),
        ("[]", lacks, 1, unstarted),
        (
            r#"[{"id": "case", "exit": 0, "summary": ["test result: ok. 1 passed; 0 failed"]}]"#,
            lacks,
            1,
            "the case's lane receipt is uncredited with its test passing: case lacks inputs \
             ['KESTRIKE_MAPPINGS']",
        ),
    ];
    for (cases, first, code, reason) in rows {
        let close = |closing: &mut Closing| {
            closing.credited = "false";
            closing.first_failure = first;
            closing.cases = Some(cases);
            closing.exit = code;
        };
        let lane = LanePlan::default();
        let plan = Plan::default();
        let told = told("end-unappended", LATENCY, &[], plan, lane, close, vec![]);
        assert_eq!(told.ended.verdict(), "INCONCLUSIVE", "{cases}");
        assert_eq!(told.ended.failure(), reason, "{cases}");
    }
}

/// A death by a signal stands ahead of an unread result, and an exit of -9 beside a kill the
/// lane stored for the case disproves nothing. Each receipt holds an entry with its exit event
/// `end` and no `summary`, as the
/// lane leaves a case whose transcript it could not read, under a supervisor that exited 1. An
/// exit of -6 is DISPROVEN by signal 6, with the lane's `killed` event beside it as well: a
/// controller that reads the unread mark ahead of the exit calls it INCONCLUSIVE. An exit of -9
/// beside the lane's `killed` event of the case is INCONCLUSIVE. Its reason opens with the
/// words of a death by signal 9, says behind them that the lane stored a kill of that case at
/// its declared point, and then that the result was not read: the receipt shows the death and
/// the lane's kill and not whose signal ended the case, and a controller that reads every
/// negative exit as a disproof calls the kill that the role asks for DISPROVEN. So is that exit
/// beside the member
/// the lane writes for a kill it sent and could not record, with the exit event and without
/// it, and beside a null `killed`, which a lane with no observer log stores behind its send: a
/// controller that takes the `killed` event alone for the lane's kill calls each DISPROVEN by
/// signal 9. The same exit with no `killed`
/// member and with a `killed`
/// event of another case is DISPROVEN by signal 9, and so is a `killed` event of the case
/// under another episode, profile or role than the receipt's, each event otherwise with the
/// receipt's whole route: a controller that holds the event to its case alone calls those
/// three INCONCLUSIVE. So is the lane's `killed` event that
/// holds `ended`, the status of a leader that had ended ahead of the lane's send: that leader
/// died by a signal of its own, and a controller that takes every `killed` event of the case
/// calls it INCONCLUSIVE. So is the object that holds `ended` alone, which a lane with no
/// observer log stores of such a kill in the null's place, and the object of a kill the lane
/// could not record that holds `ended`: a controller that reads the first as that null, or
/// the second by its `unrecorded` alone, calls it INCONCLUSIVE. An exit of -6 beside a kill
/// the lane
/// could not record is DISPROVEN by signal 6. A death by signal 6 in an entry behind the
/// stored kill is still found, and a failed summary line in one entry stands ahead of an
/// unread second entry. The stored kill reads the same whether or not the lane read the case's
/// transcripts: with an empty `summary` in the entry, as a killed case that printed no result
/// line leaves it, and the lane's sentence on a witness the case lacks, the verdict is
/// INCONCLUSIVE in the words of the death and the stored kill, for the `killed` event, for a
/// kill the lane could not record and for a null `killed` alike, where a controller that takes
/// the kill for the lane's only beside an unread result calls it DISPROVEN by signal 9, and one
/// that says `the lane killed its case as declared` names a sender the receipt cannot show. No
/// row's verdict is a pass and none takes credit: the judge is not asked and the section holds
/// no digest of a credit, for each receipt with a stored kill as for the others.
#[test]
fn a_death_by_a_signal_goes_ahead_of_an_unread_result_and_the_lane_s_declared_kill_is_none() {
    let unread = "the case's lane receipt is uncredited and its case died by signal 9; the lane \
                  stored a kill of that case at its declared point and its test's result was \
                  not read: case has a transcript at '/run/case.stderr' that cannot be read";
    let died = |signal: u8| {
        format!("the case's lane receipt is uncredited and its case died by signal {signal}")
    };
    let failed = "the case's lane receipt is uncredited and its test failed";
    let rows: [(&str, &'static str, &str, String); 17] = [
        (
            "a death by signal 6",
            r#"[{"id": "case", "exit": -6, "end": {"kind": "exit", "status": -6}}]"#,
            "DISPROVEN",
            died(6),
        ),
        (
            "the declared kill",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "INCONCLUSIVE",
            unread.to_owned(),
        ),
        (
            "no killed event",
            r#"[{"id": "case", "exit": -9, "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a kill the lane could not record",
            r#"[{"id": "case", "exit": -9, "killed": {"unrecorded": "no room"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "INCONCLUSIVE",
            unread.to_owned(),
        ),
        (
            "a kill and an exit event the lane could not record",
            r#"[{"id": "case", "exit": -9, "killed": {"unrecorded": "no room"}}]"#,
            "INCONCLUSIVE",
            unread.to_owned(),
        ),
        (
            "a kill with no observer log",
            r#"[{"id": "case", "exit": -9, "killed": null, "end": null}]"#,
            "INCONCLUSIVE",
            unread.to_owned(),
        ),
        (
            "a kill with no observer log behind a leader that had ended by a signal of its own",
            r#"[{"id": "case", "exit": -9, "killed": {"ended": -9}, "end": null}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "another signal beside a kill the lane could not record",
            r#"[{"id": "case", "exit": -6, "killed": {"unrecorded": "no room"},
            "end": {"kind": "exit", "status": -6}}]"#,
            "DISPROVEN",
            died(6),
        ),
        (
            "a kill the lane could not record behind a leader that had ended by a signal of its own",
            r#"[{"id": "case", "exit": -9, "killed": {"unrecorded": "no room", "ended": -9},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a killed event of another case",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "other",
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a killed event of the case under another episode",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e2", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a killed event of the case under another profile",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-write", "role": "owner"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a killed event of the case under another role",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-read", "role": "owner-b"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "a kill behind a leader that had ended by a signal of its own",
            r#"[{"id": "case", "exit": -9,
            "killed": {"kind": "killed", "case": "case", "ended": -9,
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}}]"#,
            "DISPROVEN",
            died(9),
        ),
        (
            "another signal beside the killed event",
            r#"[{"id": "case", "exit": -6, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -6}}]"#,
            "DISPROVEN",
            died(6),
        ),
        (
            "a death behind the declared kill",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}},
            {"id": "next", "exit": -6, "end": {"kind": "exit", "status": -6}}]"#,
            "DISPROVEN",
            died(6),
        ),
        (
            "a failed line ahead of an unread entry",
            r#"[{"id": "first", "exit": 101, "summary": ["test result: FAILED. 0 passed"]},
            {"id": "case", "exit": 101, "end": {"kind": "exit", "status": 101}}]"#,
            "DISPROVEN",
            failed.to_owned(),
        ),
    ];
    let judged = |cases: &'static str, first: &'static str| {
        let close = |closing: &mut Closing| {
            closing.credited = "false";
            closing.first_failure = first;
            closing.cases = Some(cases);
            closing.exit = 1;
        };
        let lane = LanePlan::default();
        let plan = Plan::default();
        let told = told("end-killed", LATENCY, &[], plan, lane, close, vec![]);
        told.uncredited(0);
        (told.ended.verdict(), told.ended.failure())
    };
    let unreadable = r#""case has a transcript at '/run/case.stderr' that cannot be read""#;
    for (what, cases, verdict, reason) in rows {
        let told = judged(cases, unreadable);
        assert_eq!(told, (verdict.to_owned(), reason), "{what}");
    }
    let lacking = r#""case lacks witnesses ['restored']""#;
    let declared = "the case's lane receipt is uncredited and its case died by signal 9; the \
                    lane stored a kill of that case at its declared point: case lacks witnesses \
                    ['restored']";
    let read = [
        (
            "the declared kill of a case whose summary the lane read",
            r#"[{"id": "case", "exit": -9, "killed": {"kind": "killed", "case": "case",
            "episode": "e1", "profile": "fis-read", "role": "owner"},
            "end": {"kind": "exit", "status": -9}, "summary": []}]"#,
        ),
        (
            "a kill the lane could not record, of such a case",
            r#"[{"id": "case", "exit": -9, "killed": {"unrecorded": "no room"},
            "end": {"kind": "exit", "status": -9}, "summary": []}]"#,
        ),
        (
            "a kill with no observer log, of such a case",
            r#"[{"id": "case", "exit": -9, "killed": null, "end": null, "summary": []}]"#,
        ),
    ];
    for (what, cases) in read {
        let told = judged(cases, lacking);
        assert_eq!(
            told,
            ("INCONCLUSIVE".to_owned(), declared.to_owned()),
            "{what}"
        );
    }
}

/// A failed summary line that the lane read of one transcript disproves, whatever it could not
/// read of the other. Each receipt is uncredited by the lane's sentence on the unread
/// transcript, and its entry holds no `summary` and, under `transcripts`, what the lane read of
/// each stream, a null for the unread one. With a failed line under either stream the verdict
/// is DISPROVEN by a failed test: a controller that reads `summary` alone calls both
/// INCONCLUSIVE, as a result that was not read. A passing line beside the unread stream, and two
/// unread streams, stay INCONCLUSIVE in the words of a result that was not read: the unread
/// stream can hold the failed line, and a controller that takes the read stream's lines for the
/// case's summary says that the test passed. The failed line of a receipt that names another
/// episode than the launch's disproves nothing. A `transcripts` that the lane does not write
/// makes the receipt unreadable: one that is no object, a member under another name than a
/// stream's, lines that are a text, and a line that is no text. So does the member in a
/// receipt that claims credit, beside a passing summary, under a supervisor that exited 0 and a
/// judge that would credit: the lane stores the member only in the entry of a role it fails,
/// and the verdict is INCONCLUSIVE with no call of the judge and no digest of a credit. A
/// controller that passes the member of a credited receipt by gives that one HELD.
#[test]
fn a_failed_line_read_beside_an_unread_transcript_disproves() {
    let failed = "the case's lane receipt is uncredited and its test failed";
    let unread = "the case's lane receipt is uncredited and its test's result was not read: case \
                  has a transcript at '/run/case.stderr' that cannot be read";
    let unreadable = "the case wrote no readable lane receipt";
    // The entry of a case that exited 101 and holds `$transcripts` as what the lane read.
    macro_rules! entry {
        ($transcripts:literal) => {
            concat!(
                r#"[{"id": "case", "exit": 101, "end": {"kind": "exit", "status": 101}, "#,
                r#""transcripts": "#,
                $transcripts,
                "}]"
            )
        };
    }
    let rows = [
        (
            "a failed line on standard output",
            entry!(r#"{"stdout": ["test result: FAILED. 0 passed; 1 failed"], "stderr": null}"#),
            "DISPROVEN",
            failed,
        ),
        (
            "a failed line on standard error",
            entry!(r#"{"stdout": null, "stderr": ["test result: FAILED. 0 passed; 1 failed"]}"#),
            "DISPROVEN",
            failed,
        ),
        (
            "a passing line beside the unread stream",
            entry!(r#"{"stdout": ["test result: ok. 1 passed; 0 failed"], "stderr": null}"#),
            "INCONCLUSIVE",
            unread,
        ),
        (
            "two unread streams",
            entry!(r#"{"stdout": null, "stderr": null}"#),
            "INCONCLUSIVE",
            unread,
        ),
        (
            "an array in the object's place",
            entry!(r#"["test result: FAILED. 0 passed; 1 failed"]"#),
            "INCONCLUSIVE",
            unreadable,
        ),
        (
            "a member that names no stream",
            entry!(r#"{"stdout": null, "other": ["test result: FAILED. 0 passed; 1 failed"]}"#),
            "INCONCLUSIVE",
            unreadable,
        ),
        (
            "lines that are a text",
            entry!(r#"{"stdout": "test result: FAILED. 0 passed; 1 failed", "stderr": null}"#),
            "INCONCLUSIVE",
            unreadable,
        ),
        (
            "a line that is no text",
            entry!(r#"{"stdout": [7, "test result: FAILED. 0 passed; 1 failed"], "stderr": null}"#),
            "INCONCLUSIVE",
            unreadable,
        ),
    ];
    let judged = |cases: &'static str, episode: Option<&'static str>| {
        let close = |closing: &mut Closing| {
            closing.credited = "false";
            closing.first_failure =
                r#""case has a transcript at '/run/case.stderr' that cannot be read""#;
            closing.cases = Some(cases);
            closing.exit = 1;
            if let Some(episode) = episode {
                closing.episode = episode;
            }
        };
        let lane = LanePlan::default();
        let plan = Plan::default();
        let told = told("end-half-read", LATENCY, &[], plan, lane, close, vec![]);
        (told.ended.verdict(), told.ended.failure())
    };
    let wrong: Vec<_> = rows
        .into_iter()
        .filter_map(|(what, cases, verdict, reason)| {
            let told = judged(cases, None);
            (told != (verdict.to_owned(), reason.to_owned())).then_some((what, told))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let (verdict, reason) = judged(rows[0].1, Some("e9"));
    assert_eq!(verdict, "INCONCLUSIVE", "{reason}");
    assert!(
        reason.starts_with("the case's lane receipt names episode 'e9', not the launched "),
        "{reason}"
    );
    let credited = r#"[{"id": "case", "exit": 0, "end": {"kind": "exit", "status": 0},
        "summary": ["test result: ok. 1 passed; 0 failed"],
        "transcripts": {"stdout": ["test result: ok. 1 passed; 0 failed"], "stderr": null}}]"#;
    let close = |closing: &mut Closing| closing.cases = Some(credited);
    let lane = LanePlan::default();
    let plan = Plan::default();
    let told = told(
        "end-half-read-credited",
        LATENCY,
        &[],
        plan,
        lane,
        close,
        credit(),
    );
    let found = (told.ended.verdict(), told.ended.failure());
    assert_eq!(found, ("INCONCLUSIVE".to_owned(), unreadable.to_owned()));
    told.uncredited(0);
}

/// A receipt whose `cases` hold an entry the lane does not write is unreadable, and the verdict
/// is INCONCLUSIVE: an entry that is no object and a summary line that is no text, and then the
/// entries whose fields say other than the lane writes them. An exit of -6 beside an exit event
/// of status 101, an object as the summary whose one key is a failed summary line, and an exit
/// that is the negative of no signal each stand in an entry with no other fault, and the exit
/// of -6 beside the status 101 stands once more behind an entry with a failed summary line. So
/// do the other shapes the lane does not write: a summary that is a text, which holds a failed
/// line, ahead of an entry with a failed line and behind one; an exit above 255; and an exit
/// event with no exit. A
/// controller that scans for a failed line or a negative exit ahead of these reads calls each
/// of the first four and the text summaries DISPROVEN, and one that passes the other two
/// shapes gives another reason; the control, an exit of -6 beside an exit event of the same
/// status, is DISPROVEN by signal 6 in the case of the declared kill. A receipt that claims
/// credit is held to the same reads ahead of the judge: with an exit event of status 101
/// beside an exit of 0, or an exit of 256, in an entry that is a passing case otherwise, under
/// a supervisor that exited 0 and a judge that would credit, the verdict is INCONCLUSIVE with
/// no call of the judge and no digest of a credit. A controller that holds only an uncredited
/// receipt to these reads gives both HELD.
#[test]
fn a_lane_receipt_with_malformed_cases_is_inconclusive_and_still_written() {
    for cases in [
        "[null]",
        r#"[{"id": "case", "summary": [7]}]"#,
        r#"[{"id": "case", "exit": -6, "end": {"kind": "exit", "status": 101}}]"#,
        r#"[{"id": "case", "exit": 101, "summary": {"test result: FAILED. 0 passed": 1}}]"#,
        r#"[{"id": "case", "exit": -99999999999999999999999}]"#,
        r#"[{"id": "first", "exit": 101, "summary": ["test result: FAILED. 0 passed"]},
        {"id": "case", "exit": -6, "end": {"kind": "exit", "status": 101}}]"#,
        r#"[{"id": "case", "exit": 101, "summary": "test result: FAILED. 0 passed"},
        {"id": "last", "exit": 101, "summary": ["test result: FAILED. 0 passed"]}]"#,
        r#"[{"id": "first", "exit": 101, "summary": ["test result: FAILED. 0 passed"]},
        {"id": "case", "exit": 101, "summary": "test result: FAILED. 0 passed"}]"#,
        r#"[{"id": "case", "exit": 256, "summary": []}]"#,
        r#"[{"id": "case", "end": {"kind": "exit"}, "summary": []}]"#,
    ] {
        let close = |closing: &mut Closing| {
            closing.credited = "false";
            closing.cases = Some(cases);
            closing.exit = 1;
        };
        let lane = LanePlan::default();
        let told = told(
            "end-malformed",
            LATENCY,
            &[],
            Plan::default(),
            lane,
            close,
            vec![],
        );
        assert_eq!(told.ended.verdict(), "INCONCLUSIVE", "{cases}");
        assert_eq!(
            told.ended.failure(),
            "the case wrote no readable lane receipt"
        );
        told.receipt_recorded();
        told.uncredited(0);
    }
    for cases in [
        r#"[{"id": "case", "exit": 0, "end": {"kind": "exit", "status": 101},
        "summary": ["test result: ok. 1 passed; 0 failed"]}]"#,
        r#"[{"id": "case", "exit": 256, "summary": ["test result: ok. 1 passed; 0 failed"]}]"#,
    ] {
        let close = |closing: &mut Closing| closing.cases = Some(cases);
        let lane = LanePlan::default();
        let told = told(
            "end-malformed-credited",
            LATENCY,
            &[],
            Plan::default(),
            lane,
            close,
            credit(),
        );
        assert_eq!(told.ended.verdict(), "INCONCLUSIVE", "{cases}");
        assert_eq!(
            told.ended.failure(),
            "the case wrote no readable lane receipt"
        );
        assert_eq!(told.ended.exit(), Some(whole(0)), "{cases}");
        told.receipt_recorded();
        told.uncredited(0);
    }
}

#[test]
fn an_experiment_or_a_case_that_outlives_its_time_is_stopped_and_earns_no_credit() {
    let plan = Plan {
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let lane = LanePlan::default();
    let told1 = told("end-outlived", LATENCY, &[], plan, lane, |_| {}, vec![]);
    assert_eq!(told1.ended.text("status"), "HALTED");
    assert_eq!(told1.ended.text("abort"), "stopped");
    assert!(told1.ended.failure().contains("outlived its duration"));
    assert_eq!(told1.ended.exit(), Some(whole(1)));
    assert!(!told1.ended.proof());
    told1.uncredited(0);

    let sets = [("ready_seconds", "1"), ("case_seconds", "58")];
    for ignore in [false, true] {
        let lane = LanePlan {
            seconds: 40.0,
            ..LanePlan::default()
        };
        let mut scene = Scene::new("end-past-seconds", LATENCY);
        scene.aws_seconds = 1.0;
        for (key, new) in sets {
            scene.profile_set(key, new);
        }
        let closing = Closing {
            ignore_abandon: ignore,
            ..Closing::of(&lane)
        };
        let mut fis = scene.fis(Plan::default(), lane);
        let ended = scene.complete(&mut fis, closing);
        assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
        let deadline = ended.deadline.expect("the run holds its deadline");
        assert!(ended.at as f64 / 1e9 > deadline + 40.0, "{deadline}");
        let told = Told { ended, scene, fis };
        assert_ne!(told.ended.verdict(), "HELD");
        assert!(
            told.ended.took >= Duration::from_secs(58),
            "{:?}",
            told.ended.took
        );
        if ignore {
            assert_eq!(told.ended.exit(), Some(whole(4)));
            assert_eq!(told.ended.failure(), "the case left custody held");
            assert_eq!(told.ended.signals, ["SIGTERM"]);
            assert!(
                told.ended.took >= Duration::from_secs(60),
                "{:?}",
                told.ended.took
            );
            assert!(
                told.ended.took < Duration::from_secs(63),
                "{:?}",
                told.ended.took
            );
        } else {
            assert_eq!(told.ended.exit(), Some(whole(1)));
            assert!(told.ended.signals.is_empty());
            assert!(told.ended.receipt.exists(), "the case settled");
            assert!(
                told.ended
                    .failure()
                    .contains("uncredited with its test passing")
            );
        }
        told.uncredited(0);
    }
}

#[test]
fn lost_telemetry_failed_restoration_partial_injection_and_failed_start_earn_no_credit() {
    let close = |closing: &mut Closing| closing.credited = "false";
    let lane = LanePlan::default();
    let told1 = told(
        "end-uncredited",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        close,
        vec![],
    );
    assert_eq!(told1.outcome(), ("INCONCLUSIVE".into(), "COMPLETED".into()));
    assert!(told1.ended.failure().contains("uncredited"));
    assert_eq!(told1.ended.exit(), Some(whole(0)));
    told1.uncredited(0);

    for (exit, held) in [(4, true), (0, false)] {
        let close = |closing: &mut Closing| closing.exit = exit;
        let lane = LanePlan::default();
        let answers = if held { vec![] } else { credit() };
        let told = told(
            "end-custody",
            LATENCY,
            &[],
            Plan::default(),
            lane,
            close,
            answers,
        );
        assert_eq!(told.ended.text("status"), "COMPLETED");
        assert_eq!(told.ended.exit(), Some(whole(exit.into())));
        if held {
            assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
            assert_eq!(told.ended.failure(), "the case left custody held");
            told.uncredited(0);
        } else {
            assert_eq!(told.ended.verdict(), "HELD");
            told.credited();
        }
    }
}

fn lost_acknowledgement(label: &str, plan: Plan) {
    let sets = [("duration_seconds", "10")];
    let told = told(label, STOPPING, &sets, plan, stopping(), |_| {}, credit());
    assert_eq!(told.outcome(), ("HELD".into(), "HALTED".into()));
    assert_eq!(told.ended.text("abort"), "stopped");
    assert!(told.ended.get("stop_under_fault").is_some());
    assert!(told.ended.proof());
    told.credited();
}

#[test]
fn a_proven_stop_whose_acknowledgement_was_lost_keeps_its_credit_without_stop_alarms() {
    let plan = Plan {
        stop_lost: true,
        ..Plan::default()
    };
    lost_acknowledgement("end-stop-lost", plan);
}

#[test]
fn a_proven_stop_whose_acknowledgement_was_lost_is_credited_when_the_watch_sees_the_end() {
    let plan = Plan {
        stop_lost: true,
        stopping_seconds: 2.5,
        ..Plan::default()
    };
    lost_acknowledgement("end-stop-late", plan);
}

#[test]
fn a_stop_whose_terminal_state_the_stop_observed_needs_no_second_look() {
    let plan = Plan {
        lost: Some(Lost::AfterStop),
        ..Plan::default()
    };
    let sets = [("duration_seconds", "10")];
    let told = told(
        "end-stop-seen",
        STOPPING,
        &sets,
        plan,
        stopping(),
        |_| {},
        credit(),
    );
    assert_eq!(told.outcome(), ("HELD".into(), "HALTED".into()));
    assert_eq!(told.ended.text("abort"), "stopped");
    assert!(told.ended.proof());
    told.credited();
}

#[test]
fn an_over_nested_lane_receipt_is_unreadable_and_cleanup_deletes_the_template() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let text = deep.clone();
    let close = move |closing: &mut Closing| closing.receipt_text = Some(text);
    let lane = LanePlan::default();
    let told = told(
        "end-nested",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        close,
        vec![],
    );
    assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
    assert_eq!(
        told.ended.failure(),
        "the case wrote no readable lane receipt"
    );
    assert_eq!(
        fs::read(&told.ended.receipt).expect("it reads"),
        deep.as_bytes()
    );
    told.receipt_recorded();
    told.uncredited(0);

    let mut scene = Scene::new("end-nested-cleanup", "fis-read-latency-multi-attach");
    let second = multi_attach(&[(
        "Attachments",
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    )]);
    let ok = || describes(&multi_attach(&[]));
    scene.ready_at(T0 + 0.02, 1);
    scene.replies(vec![
        ok(),
        describe(Some(described(&[multi_attach(&[])])), 0.05),
        ok(),
        create(Some(CREATED), 0.0),
        describes(&second),
    ]);
    let closing = Closing {
        receipt_text: Some(deep),
        ..Closing::of(&LanePlan::default())
    };
    let ended = scene.left(closing);
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.verdict(), "INVALID");
    assert!(
        ended.failure().contains("2 attachments"),
        "{}",
        ended.failure()
    );
    assert_eq!(ended.exit(), Some(whole(1)));
    let path = ended.receipt.display().to_string();
    assert_eq!(ended.get("lane_receipt"), Some(&string(&path)));
    assert!(ended.judged.is_empty() && ended.digests().is_empty());
}

const KILLED: &str = "the lane was killed; its case may still hold the devices";

const KILLED_BY_SIGNAL: &str =
    "the lane's supervisor died by signal 9; its case group may still hold the devices";

fn close_seconds(scene: &Scene) -> f64 {
    let name = scene.name.to_str().expect("UTF-8");
    let profile = member(&scene.profiles, &["profiles", name]);
    kestrike_tools::fis_controller::close_seconds(profile, &hardware_manifest())
        .expect("the lane's close seconds read")
}

fn quick(label: &str) -> (Scene, Fis) {
    let mut scene = Scene::new(label, LATENCY);
    scene.profile_set("case_seconds", "3");
    scene.contract = crate::fis_support::operator("1");
    let fis = scene.fis(Plan::default(), LanePlan::default());
    (scene, fis)
}

#[test]
fn a_case_that_outlives_its_seconds_gets_the_lane_s_close_allowance_and_is_then_killed() {
    let (mut scene, mut fis) = quick("end-killed");
    let close = close_seconds(&scene);
    let started = scene.mark("started");
    let how = How::Finish { abandon: false };
    let ended = scene.end(&mut fis, None, how, None, || {
        fs::write(&started, "1").expect("the start mark is written");
    });
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.took, Duration::from_secs_f64(3.0 + 1.0 + close));
    assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
    assert_eq!(ended.get("custody_unknown"), Some(&string(KILLED)));
    assert_eq!(ended.exit(), Some(whole(-9)));
    assert!(
        ended.abandoned_mark,
        "the mark stays for a group that may still run"
    );
    assert!(!ended.started_mark);
    assert_eq!(ended.failure(), "the case left custody held");
    assert!(ended.judged.is_empty() && ended.digests().is_empty());

    let (mut scene, mut fis) = quick("end-supervisor-died");
    let handle = scene.case();
    let clock = scene.plane.clock.clone();
    let how = How::Finish { abandon: true };
    let ended = scene.end(&mut fis, None, how, None, || {
        handle.end_at(clock.now() as f64 / 1e9 + 0.3, -9);
    });
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.took, Duration::from_millis(300));
    assert!(ended.signals.is_empty());
    assert_eq!(
        ended.get("custody_unknown"),
        Some(&string(
            "the lane's supervisor died by signal 9; its case group may still hold the devices"
        ))
    );
    assert_eq!(ended.exit(), Some(whole(-9)));
    assert!(
        ended.abandoned_mark,
        "the mark stays for the dead supervisor's group"
    );
    assert_eq!(ended.failure(), "the case left custody held");
}

#[test]
fn a_readiness_event_left_by_an_earlier_run_of_the_same_episode_is_ignored() {
    let lane = LanePlan::default();
    let first = told(
        "end-first-run",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        |_| {},
        credit(),
    );
    assert_eq!(first.ended.verdict(), "HELD");
    let earlier = fs::read(first.scene.log()).expect("the first run's log reads");

    let mut scene = unready("end-second-run", LATENCY);
    fs::create_dir(scene.path("observer")).expect("the observer directory is made");
    fs::write(scene.log(), &earlier).expect("the earlier run's log is kept");
    let ended = scene.left(Closing::of(&LanePlan::default()));
    assert_eq!(ended.verdict(), "INCONCLUSIVE");
    assert!(ended.failure().contains("before its readiness"));
    assert!(!scene.calls().contains(&"fis start-experiment".to_owned()));

    let mut scene = Scene::new("end-third-run", LATENCY);
    fs::create_dir(scene.path("observer")).expect("the observer directory is made");
    fs::write(scene.log(), &earlier).expect("the earlier run's log is kept");
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.reasons(&[]);
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()));
    let third = Told { ended, scene, fis };
    assert_eq!(third.outcome(), ("HELD".into(), "COMPLETED".into()));
    assert!(third.ended.proof());
    third.credited();
    assert_eq!(
        third
            .fis
            .sent("start-experiment", "--experiment-template-id")
            .len(),
        1
    );
}

#[test]
fn no_digest_stands_without_the_judge_s_empty_list_and_a_rejected_receipt_gets_no_proof() {
    let manifest = hardware_manifest().display().to_string();
    let unjudged = Judged::Unjudged(Text::from("the hardware judge exited 1: boom"));
    let reasons = Judged::Reasons(vec![Text::from("first reason"), Text::from("second")]);
    let rows = [
        (
            reasons,
            "the hardware judge rejects the case's lane receipt: first reason".to_owned(),
        ),
        (
            unjudged,
            format!(
                "the hardware judge rejects the case's lane receipt: the case's lane receipt \
                 cannot be judged against the hardware manifest {manifest}: the hardware judge \
                 exited 1: boom"
            ),
        ),
    ];
    for (answer, reason) in rows {
        let sets = [("duration_seconds", "10")];
        let stopped = told(
            "end-rejected-stop",
            STOPPING,
            &sets,
            Plan::default(),
            stopping(),
            |_| {},
            vec![answer.clone()],
        );
        assert!(stopped.ended.get("stop_under_fault").is_some());
        assert!(
            stopped
                .ended
                .get("first_timeout")
                .is_some_and(|first| *first != Value::Null)
        );
        assert!(
            !stopped.ended.proof(),
            "a rejected receipt records no release proof"
        );
        assert_eq!(stopped.ended.failure(), reason);
        stopped.uncredited(1);
        let lane = LanePlan::default();
        let told = told(
            "end-rejected",
            LATENCY,
            &[],
            Plan::default(),
            lane,
            |_| {},
            vec![answer],
        );
        assert_eq!(told.outcome(), ("INCONCLUSIVE".into(), "COMPLETED".into()));
        assert_eq!(told.ended.failure(), reason);
        assert!(
            !told.ended.proof(),
            "a rejected receipt records no release proof"
        );
        assert_eq!(told.ended.exit(), Some(whole(0)));
        told.receipt_recorded();
        told.uncredited(1);
    }
    let lane = LanePlan::default();
    let held = told(
        "end-accepted",
        LATENCY,
        &[],
        Plan::default(),
        lane,
        |_| {},
        credit(),
    );
    assert_eq!(held.outcome(), ("HELD".into(), "COMPLETED".into()));
    assert!(held.ended.proof());
    held.credited();
}

#[test]
fn a_run_that_names_no_profiles_digest_records_null() {
    let mut scene = Scene::new("end-no-profiles-digest", LATENCY);
    scene.profiles_sha256 = None;
    let lane = LanePlan::default();
    let ended = told_on(scene, Plan::default(), lane, |_| {}, credit()).ended;
    assert_eq!(ended.verdict(), "HELD");
    assert_eq!(ended.get("fis_profiles_sha256"), Some(&Value::Null));
    assert_eq!(ended.digests(), DIGESTS);
}

type Change = fn(&mut Closing);

fn uncredited_ends() -> [(&'static str, Change, &'static str, &'static str); 5] {
    [
        (
            "custody",
            |closing| closing.exit = 4,
            "INCONCLUSIVE",
            "custody held",
        ),
        (
            "unread",
            |closing| closing.no_receipt = true,
            "INCONCLUSIVE",
            "no readable",
        ),
        ("failed", failed_case, "DISPROVEN", "its test failed"),
        (
            "died",
            |closing| {
                closing.credited = "false";
                closing.aborted = true;
            },
            "DISPROVEN",
            "died by signal 6",
        ),
        (
            "passing",
            |closing| closing.credited = "false",
            "INCONCLUSIVE",
            "its test passing",
        ),
    ]
}

#[test]
fn each_uncredited_end_records_the_proof_where_a_restored_event_stands() {
    for (name, change, verdict, reason) in uncredited_ends() {
        for restored in [true, false] {
            let lane = if restored {
                LanePlan::default()
            } else {
                observing(&["timeout"])
            };
            let label = format!("end-proof-{name}");
            let told = told(&label, LATENCY, &[], Plan::default(), lane, change, vec![]);
            assert_eq!(told.ended.verdict(), verdict, "{name}");
            assert!(
                told.ended.failure().contains(reason),
                "{name}: {}",
                told.ended.failure()
            );
            assert_eq!(told.ended.proof(), restored, "{name}");
            told.uncredited(0);
        }
    }
}

#[test]
fn a_proven_stop_that_is_never_seen_through_still_gets_the_release_proof() {
    let plan = Plan {
        stop_refused: true,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let sets = [("duration_seconds", "10")];
    let told = told(
        "end-unseen-stop",
        STOPPING,
        &sets,
        plan,
        stopping(),
        |_| {},
        credit(),
    );
    assert_eq!(told.outcome(), ("INCONCLUSIVE".into(), "HALTED".into()));
    assert!(told.ended.failure().contains("outlived its duration"));
    assert!(told.ended.get("stop_under_fault").is_some());
    assert_eq!(told.ended.text("abort"), "refused");
    assert!(told.ended.proof());
    told.credited();
}

#[test]
fn a_signal_during_the_judgment_ends_the_case_s_end_with_no_digest_and_no_proof() {
    for (signalled, reads) in [(true, true), (true, false), (false, false)] {
        let mut scene = Scene::new("end-judge-signal", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing::of(&lane);
        let mut fis = scene.fis(Plan::default(), lane);
        let store = delivered();
        if signalled {
            scene.plane.judges.signalled(store, reads);
        } else {
            scene.plane.judges.reasons(&[]);
        }
        let ended = scene.end(&mut fis, Some(closing), How::Complete, Some(store), || {});
        assert_eq!(ended.exit(), Some(whole(0)));
        assert_eq!(ended.judged.len(), 1);
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert!(ended.digests().is_empty(), "{:?}", ended.section);
            assert!(!ended.proof());
            assert_eq!(
                ended.verdict(),
                "HELD",
                "the interruption is the caller's to record"
            );
        } else {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.digests(), DIGESTS);
            assert!(ended.proof());
        }
    }
}

#[test]
fn a_case_is_ended_once() {
    let mut scene = Scene::new("end-once", LATENCY);
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.reasons(&[]);
    let ended = scene.end(&mut fis, Some(closing), How::Again, None, || {});
    let refused = Text::from("the episode's case has already been ended");
    assert_eq!(ended.result, Err(Failure::Refused(refused)));
    assert_eq!(ended.judged.len(), 1);
    assert_eq!(ended.verdict(), "HELD");
    assert!(ended.signals.is_empty() && !ended.abandoned_mark);
}

#[test]
fn complete_ends_no_case_without_an_acknowledged_experiment_or_behind_a_watch_s_error() {
    let mut scene = unready("end-no-case", LATENCY);
    let caseless = scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        let finished = episode.finish(plane, &kestrike_tools::host_stop::Disk, record, true);
        (finished, episode.section().get("case_exit").cloned())
    });
    assert_eq!(caseless, (Ok(()), None), "an episode that started no case");

    let mut scene = unready("end-unacknowledged", LATENCY);
    let handle = scene.case();
    let (exit, completed) = scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        assert_eq!(
            episode.run(plane, &kestrike_tools::host_stop::Disk, record),
            Ok(())
        );
        assert!(episode.case().is_some() && episode.experiment_id().is_none());
        let completed = episode.complete(plane, &kestrike_tools::host_stop::Disk, record);
        (episode.section().get("case_exit").cloned(), completed)
    });
    assert_eq!((exit, completed), (None, Ok(())));
    assert!(handle.signals().is_empty() && !scene.mark("abandoned").exists());

    let mut scene = unready("end-unacknowledged-ended", LATENCY);
    let handle = scene.case();
    let (exit, completed) = scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        assert_eq!(
            episode.run(plane, &kestrike_tools::host_stop::Disk, record),
            Ok(())
        );
        assert!(episode.case().is_some() && episode.experiment_id().is_none());
        handle.end(0);
        let finished = episode.finish(plane, &kestrike_tools::host_stop::Disk, record, true);
        assert_eq!(finished, Ok(()), "{:?}", episode.section());
        let completed = episode.complete(plane, &kestrike_tools::host_stop::Disk, record);
        (episode.section().get("case_exit").cloned(), completed)
    });
    let refused = Text::from("the episode's case has already been ended");
    assert_eq!(
        (exit, completed),
        (Some(whole(0)), Err(Failure::Refused(refused))),
        "an ended case with no acknowledged experiment"
    );

    for signalled in [true, false] {
        let mut scene = Scene::new("end-watch-error", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing::of(&lane);
        let mut fis = scene.fis(Plan::default(), lane);
        let store = delivered();
        if signalled {
            fis.signal = Some(("get-experiment", 1, store));
        }
        scene.plane.judges.reasons(&[]);
        let ended = scene.end(&mut fis, Some(closing), How::Complete, Some(store), || {});
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert_eq!(ended.exit(), None, "the watch's error ends no case");
            assert!(ended.get("lane_receipt").is_none() && ended.judged.is_empty());
        } else {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.exit(), Some(whole(0)));
        }
    }
}

#[test]
fn an_abandoned_case_that_has_ended_gets_no_wait_and_one_that_runs_gets_each_wait_in_turn() {
    let (mut scene, mut fis) = quick("end-abandoned-ended");
    let handle = scene.case();
    let how = How::Finish { abandon: true };
    let ended = scene.end(&mut fis, None, how, None, || handle.end(7));
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.took, Duration::ZERO);
    assert_eq!(ended.exit(), Some(whole(7)));
    assert!(ended.signals.is_empty() && !ended.abandoned_mark);
    assert!(ended.get("custody_unknown").is_none());

    let (mut scene, mut fis) = quick("end-abandoned-running");
    let close = close_seconds(&scene);
    let ended = scene.end(&mut fis, None, how, None, || {});
    assert_eq!(ended.took, Duration::from_secs_f64(1.0 + close));
    assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
    assert_eq!(ended.get("custody_unknown"), Some(&string(KILLED)));
    assert!(ended.abandoned_mark);

    let (mut scene, mut fis) = quick("end-abandoned-closing");
    let handle = scene.case();
    handle.close_on_sigterm(0.25, 4);
    let ended = scene.end(&mut fis, None, how, None, || {});
    assert_eq!(ended.took, Duration::from_secs_f64(1.25));
    assert_eq!(ended.signals, ["SIGTERM"]);
    assert_eq!(ended.exit(), Some(whole(4)));
    assert!(ended.get("custody_unknown").is_none());
    assert!(
        !ended.abandoned_mark,
        "a case whose custody is known loses its abandon mark"
    );
    assert_eq!(ended.failure(), "the case left custody held");
}

#[test]
fn a_mark_that_cannot_be_removed_fails_the_case_s_end() {
    let rows = [
        ("started", None, 0),
        ("abandoned", None, 0),
        ("abandoned", Some(KILLED_BY_SIGNAL), -9),
    ];
    for (mark, custody, code) in rows {
        for planted in [true, false] {
            let (mut scene, mut fis) = quick("end-mark-stays");
            let handle = scene.case();
            let path = scene.mark(mark);
            let how = How::Finish { abandon: false };
            let ended = scene.end(&mut fis, None, how, None, || {
                handle.end(code);
                if planted {
                    fs::create_dir(&path).expect("a directory stands at the mark's name");
                }
            });
            let row = format!("{mark} {code} {planted}");
            assert_eq!(ended.exit(), Some(whole(code.into())), "{row}");
            assert_eq!(
                ended.get("custody_unknown"),
                custody.map(string).as_ref(),
                "{row}"
            );
            if planted && custody.is_none() {
                let Err(Failure::System(error)) = &ended.result else {
                    panic!("the removal fails: {row}: {:?}", ended.result);
                };
                assert_eq!(error.errno(), Some(libc::EISDIR), "{row}");
                assert!(ended.get("lane_receipt").is_none(), "{row}");
            } else {
                assert_eq!(ended.result, Ok(()), "{row}");
                assert_eq!(ended.get("lane_receipt"), Some(&Value::Null), "{row}");
                assert_eq!(path.is_dir(), planted, "{row}");
            }
        }
    }
}

#[test]
fn the_digest_is_of_the_bytes_the_judge_read_and_not_of_a_later_read() {
    let mut scene = Scene::new("end-one-read", LATENCY);
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    let later = br#"{"hardware": {"credited": true, "manifest_sha256": "later"}}"#.to_vec();
    scene.plane.judges.rewriting(scene.receipt(), later.clone());
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()));
    assert_eq!(fs::read(&ended.receipt).expect("it reads"), later);
    let judged = &ended.judged[0].receipt;
    assert_ne!(judged, &later);
    assert_eq!(ended.text("lane_receipt_sha256"), hexdigest(judged));
    let Some(Value::Object(named)) = ended.get("hardware_manifest") else {
        panic!(
            "the credited section names its manifest: {:?}",
            ended.section
        );
    };
    assert_ne!(named.get("sha256"), Some(&string("later")));
}

#[test]
fn a_credited_receipt_without_its_manifest_digest_records_no_digest_and_no_proof() {
    for whole in [false, true] {
        let text = if whole {
            r#"{"hardware": {"credited": true, "manifest_sha256": "ab"}}"#
        } else {
            r#"{"hardware": {"credited": true}}"#
        };
        let mut scene = Scene::new("end-no-manifest-digest", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing {
            receipt_text: Some(text.to_owned()),
            ..Closing::of(&lane)
        };
        let mut fis = scene.fis(Plan::default(), lane);
        scene.plane.judges.reasons(&[]);
        let ended = scene.complete(&mut fis, closing);
        assert_eq!(ended.judged.len(), 1);
        if whole {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.digests(), DIGESTS);
            let named = ended
                .get("hardware_manifest")
                .expect("the manifest is named");
            assert_eq!(
                member(named, &["sha256"]),
                &string("ab"),
                "the receipt's digest"
            );
            assert!(ended.proof());
        } else {
            let reason = Text::from("the credited lane receipt holds no manifest_sha256");
            assert_eq!(ended.result, Err(Failure::Unreadable(reason)));
            assert!(ended.digests().is_empty(), "{:?}", ended.section);
            assert!(!ended.proof());
        }
    }
}

#[test]
fn a_signal_in_the_wait_for_the_case_ends_the_end_and_a_later_end_takes_the_case_up() {
    for signalled in [true, false] {
        let (mut scene, mut fis) = quick("end-wait-signal");
        let handle = scene.case();
        let clock = scene.plane.clock.clone();
        let store = delivered();
        let how = How::Finish { abandon: false };
        let ended = scene.end(&mut fis, None, how, Some(store), || {
            if signalled {
                let at = clock.now() as f64 / 1e9 + 1.0;
                clock.signal_at(at, Signal::Terminate, store);
            }
        });
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert_eq!(ended.took, Duration::from_secs(1));
            assert_eq!(ended.exit(), None);
            assert!(ended.get("lane_receipt").is_none() && ended.get("custody_unknown").is_none());
            assert!(handle.signals().is_empty() && !ended.abandoned_mark);
        } else {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.exit(), Some(whole(-9)));
            assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
        }
    }

    let (mut scene, mut fis) = quick("end-wait-signal-again");
    let close = close_seconds(&scene);
    let clock = scene.plane.clock.clone();
    let store = delivered();
    let ended = scene.end(&mut fis, None, How::Twice, Some(store), || {
        let at = clock.now() as f64 / 1e9 + 1.0;
        clock.signal_at(at, Signal::Terminate, store);
    });
    let between = ended.between.as_ref().expect("the first end returned");
    assert!(!between.abandoned_mark && between.signals.is_empty());
    assert_eq!(between.took, Duration::from_secs(1));
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.took, Duration::from_secs_f64(1.0 + 1.0 + close));
    assert_eq!(ended.exit(), Some(whole(-9)));
    assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
}

#[test]
fn an_abandon_mark_that_cannot_be_written_ends_the_end_with_the_case_running() {
    for planted in [true, false] {
        let (mut scene, mut fis) = quick("end-mark-unwritten");
        let handle = scene.case();
        let abandoned = scene.mark("abandoned");
        let how = How::Finish { abandon: true };
        let ended = scene.end(&mut fis, None, how, None, || {
            if planted {
                fs::create_dir_all(abandoned.join("held")).expect("a directory holds the name");
            }
        });
        if planted {
            assert!(
                matches!(ended.result, Err(Failure::System(_))),
                "{:?}",
                ended.result
            );
            assert_eq!(ended.exit(), None);
            assert!(handle.signals().is_empty(), "the case runs on, unsignalled");
            assert_eq!(ended.took, Duration::ZERO);
        } else {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
        }
    }
}

#[test]
fn an_abandoned_case_dead_by_a_signal_before_the_end_gets_no_abandon_mark() {
    let (mut scene, mut fis) = quick("end-dead-before");
    let handle = scene.case();
    let how = How::Finish { abandon: true };
    let ended = scene.end(&mut fis, None, how, None, || handle.end(-9));
    assert_eq!(ended.result, Ok(()));
    assert!(ended.get("custody_unknown").is_some());
    assert!(
        !ended.abandoned_mark,
        "custody is unknown, so a written mark would stand"
    );
    assert_eq!(ended.took, Duration::ZERO);
}

#[test]
fn an_episode_with_no_first_timeout_gets_no_proof_and_no_failure_for_its_absence() {
    let (mut scene, mut fis) = quick("end-unwatched");
    let closing = Closing {
        observe: Vec::new(),
        ..Closing::of(&LanePlan::default())
    };
    scene.plane.judges.reasons(&[]);
    let started = scene.mark("started");
    let how = How::Finish { abandon: false };
    let ended = scene.end(&mut fis, Some(closing), how, None, || {
        fs::write(&started, "1").expect("the start mark is written");
    });
    assert_eq!(ended.result, Ok(()));
    assert_eq!(ended.verdict(), "HELD");
    assert_eq!(ended.digests(), DIGESTS);
    assert!(!ended.proof());
}

#[test]
fn a_restored_event_ahead_of_the_fault_end_mark_is_no_proof() {
    for ahead in [true, false] {
        let lane = if ahead {
            LanePlan {
                pre_observe: vec!["restored"],
                ..observing(&["timeout"])
            }
        } else {
            LanePlan::default()
        };
        let plan = Plan::default();
        let told = told(
            "end-restored-ahead",
            LATENCY,
            &[],
            plan,
            lane,
            |_| {},
            credit(),
        );
        assert_eq!(told.ended.proof(), !ahead);
        if ahead {
            assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
            assert!(told.ended.failure().contains("no restored bytes"));
        }
        told.credited();
    }
}

#[test]
fn a_case_whose_seconds_are_nan_or_null_is_waited_for_with_no_bound() {
    let rows = [
        ("NaN", Duration::MAX, vec![]),
        ("null", Duration::MAX, vec![]),
        ("3", Duration::from_secs(3), vec!["SIGTERM"]),
    ];
    for (seconds, bound, signals) in rows {
        let (mut scene, mut fis) = quick("end-nan-seconds");
        scene.profile_set("case_seconds", seconds);
        let handle = scene.case();
        let clock = scene.plane.clock.clone();
        let abandoned = scene.mark("abandoned");
        let marked = std::rc::Rc::new(std::cell::Cell::new(false));
        let saw = std::rc::Rc::clone(&marked);
        handle.beside(move |_, _| {
            saw.set(saw.get() || abandoned.exists());
            None
        });
        let how = How::Finish { abandon: false };
        let ended = scene.end(&mut fis, None, how, None, || {
            handle.end_at(clock.now() as f64 / 1e9 + 5.0, 0);
        });
        assert_eq!(ended.result, Ok(()), "{seconds}");
        assert_eq!(handle.waits()[0], Some(bound), "{seconds}");
        assert_eq!(ended.exit(), Some(whole(0)), "{seconds}");
        assert_eq!(ended.signals, signals, "{seconds}");
        assert!(ended.took >= Duration::from_secs(5), "{seconds}");
        assert_eq!(marked.get(), !signals.is_empty(), "{seconds}");
    }

    let (mut scene, mut fis) = quick("end-nan-seconds-signal");
    scene.profile_set("case_seconds", "NaN");
    let handle = scene.case();
    let clock = scene.plane.clock.clone();
    let store = delivered();
    let how = How::Finish { abandon: false };
    let ended = scene.end(&mut fis, None, how, Some(store), || {
        clock.signal_at(clock.now() as f64 / 1e9 + 7.0, Signal::Terminate, store);
    });
    let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
    assert_eq!(ended.result, Err(raised));
    assert_eq!(ended.took, Duration::from_secs(7));
    assert_eq!(handle.waits(), [Some(Duration::MAX)]);
    assert_eq!(ended.exit(), None);
    assert!(handle.signals().is_empty() && !ended.abandoned_mark);
}

#[test]
fn a_case_whose_seconds_are_no_number_or_pass_the_largest_float_is_refused_before_any_wait() {
    let unreadable = Failure::Unreadable(Text::from("the profile's case_seconds is no number"));
    let overflow = Failure::Overflow(Text::from("a wait's seconds pass the largest float"));
    let past = format!("1{}", "0".repeat(400));
    let rows = [
        ("a text", r#""3""#, Err(unreadable.clone())),
        ("a list", "[3]", Err(unreadable.clone())),
        ("an object", r#"{"seconds": 3}"#, Err(unreadable)),
        (
            "a whole number past the largest float",
            &past,
            Err(overflow),
        ),
        ("a finite number", "3", Ok(())),
    ];
    for (label, seconds, result) in rows {
        let (mut scene, mut fis) = quick("end-seconds-refused");
        scene.profile_set("case_seconds", seconds);
        let handle = scene.case();
        let clock = scene.plane.clock.clone();
        let how = How::Finish { abandon: false };
        let ended = scene.end(&mut fis, None, how, None, || {
            handle.end_at(clock.now() as f64 / 1e9 + 1.0, 0);
        });
        let (waits, exit) = match result {
            Ok(()) => (vec![Some(Duration::from_secs(3))], Some(whole(0))),
            Err(_) => (vec![], None),
        };
        assert_eq!(ended.result, result, "{label}");
        assert_eq!(handle.waits(), waits, "{label}");
        assert_eq!(ended.exit(), exit, "{label}");
        assert!(ended.signals.is_empty(), "{label}");
        assert!(!ended.abandoned_mark, "{label}");
    }
}

fn nan_graces(scene: &mut Scene) {
    let text = fs::read_to_string(hardware_manifest()).expect("the hardware manifest reads");
    let mut made = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("\"grace\": ") {
        let (head, tail) = rest.split_at(at + "\"grace\": ".len());
        made.push_str(head);
        made.push_str("NaN");
        let number = tail
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(tail.len());
        assert!(number > 0, "a grace is a number");
        rest = &tail[number..];
    }
    made.push_str(rest);
    assert_ne!(made, text, "the manifest holds graces");
    let path = scene.path("manifest-nan-graces.json");
    fs::write(&path, made).expect("the manifest is written");
    scene.hardware = Some(path);
}

#[test]
fn a_lane_close_of_nan_seconds_waits_for_the_case_with_no_bound() {
    for abandon in [true, false] {
        let (mut scene, mut fis) = quick(&format!("end-nan-close-{abandon}"));
        nan_graces(&mut scene);
        let handle = scene.case();
        handle.close_on_sigterm(30.0, 5);
        let how = How::Finish { abandon };
        let ended = scene.end(&mut fis, None, how, None, || {});
        assert_eq!(ended.result, Ok(()), "{abandon}: {:?}", ended.section);
        assert_eq!(
            handle.waits().last(),
            Some(&Some(Duration::MAX)),
            "{abandon}"
        );
        assert_eq!(ended.signals, ["SIGTERM"], "{abandon}");
        assert_eq!(ended.exit(), Some(whole(5)), "{abandon}");
        assert_eq!(ended.get("custody_unknown"), None, "{abandon}");
        assert!(!ended.abandoned_mark, "{abandon}");
        let seconds = if abandon {
            1.0 + 30.0
        } else {
            3.0 + 1.0 + 30.0
        };
        assert_eq!(ended.took, Duration::from_secs_f64(seconds), "{abandon}");
    }
}

fn fault_starts(scene: &Scene) -> usize {
    let events = scene.events();
    let kinds = events.iter().filter(|event| {
        matches!(event, Value::Object(fields)
            if fields.get("kind") == Some(&string("fault-start")))
    });
    kinds.count()
}

#[test]
fn a_case_already_ended_is_refused_by_complete_before_any_call() {
    let mut scene = Scene::new("end-late-complete", LATENCY);
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let handle = scene.case();
    let started = scene.mark("started");
    let ended = scene.end(&mut fis, None, How::Late, None, || handle.end(0));
    let between = ended.between.as_ref().expect("the finish returned");
    assert_eq!(
        ended.result,
        Err(Failure::Refused(Text::from(
            "the episode's case has already been ended"
        )))
    );
    let deadline = ended.deadline.expect("the run holds its deadline");
    assert!(
        (ended.at as f64 / 1e9) < deadline,
        "complete returned {} s past the run's deadline",
        ended.at as f64 / 1e9 - deadline
    );
    assert_eq!(fis.log.len(), between.calls, "complete makes no call");
    assert_eq!(ended.section, between.section, "complete changes no member");
    assert!(!started.exists(), "complete writes no start mark");
    assert_eq!(
        fault_starts(&scene),
        0,
        "complete appends no fault-start event"
    );

    let mut scene = Scene::new("end-timely-complete", LATENCY);
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let handle = scene.case();
    let ended = scene.end(&mut fis, None, How::Complete, None, || handle.end(0));
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    assert!(
        fis.calls().iter().any(|call| call == "fis get-experiment"),
        "{:?}",
        fis.calls()
    );
    assert_eq!(fault_starts(&scene), 1);
}

#[test]
fn a_case_the_kernel_reaped_ends_the_end_with_echild_and_no_exit() {
    type Row = (
        &'static str,
        bool,
        Option<f64>,
        bool,
        &'static [&'static str],
    );
    let rows: [Row; 5] = [
        ("before-look", true, Some(0.0), false, &[]),
        ("case-wait", false, Some(1.0), false, &[]),
        ("effect-wait", false, Some(3.5), true, &[]),
        ("close-wait", false, Some(4.5), true, &["SIGTERM"]),
        ("kept", false, None, true, &["SIGTERM", "SIGKILL"]),
    ];
    for (name, abandon, lost, marked, signals) in rows {
        let (mut scene, mut fis) = quick(&format!("end-lost-{name}"));
        let handle = scene.case();
        let clock = scene.plane.clock.clone();
        let started = scene.mark("started");
        let how = How::Finish { abandon };
        let ended = scene.end(&mut fis, None, how, None, || {
            fs::write(&started, "1").expect("the start mark is written");
            if let Some(after) = lost {
                handle.lose_at(clock.now() as f64 / 1e9 + after);
            }
        });
        assert_eq!(ended.abandoned_mark, marked, "{name}");
        assert_eq!(ended.signals, signals, "{name}");
        if lost.is_none() {
            assert_eq!(ended.result, Ok(()), "{name}");
            assert_eq!(ended.exit(), Some(whole(-9)), "{name}");
            continue;
        }
        let Err(Failure::System(error)) = &ended.result else {
            panic!("{name}: the lost case's look fails: {:?}", ended.result);
        };
        assert_eq!(error.errno(), Some(libc::ECHILD), "{name}");
        assert_eq!(ended.exit(), None, "{name}");
        assert!(ended.get("custody_unknown").is_none(), "{name}");
        assert!(ended.get("lane_receipt").is_none(), "{name}");
        assert!(
            ended.judged.is_empty() && ended.digests().is_empty(),
            "{name}"
        );
        assert!(ended.started_mark, "{name}: the start mark stays");
    }

    let (mut scene, mut fis) = quick("end-lost-kill-wait");
    let close = close_seconds(&scene);
    let handle = scene.case();
    let clock = scene.plane.clock.clone();
    let how = How::Finish { abandon: false };
    let ended = scene.end(&mut fis, None, how, None, || {
        handle.die_after_sigkill(3.0);
        handle.lose_at(clock.now() as f64 / 1e9 + 4.0 + close + 1.0);
    });
    let Err(Failure::System(error)) = &ended.result else {
        panic!("the kill's wait fails at the loss: {:?}", ended.result);
    };
    assert_eq!(error.errno(), Some(libc::ECHILD));
    assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
    assert_eq!(ended.took, Duration::from_secs_f64(4.0 + close + 1.0));
    assert_eq!(ended.exit(), None, "the exit due later is never read");
    assert!(ended.get("custody_unknown").is_none());
    assert!(ended.get("lane_receipt").is_none() && ended.judged.is_empty());
    assert!(ended.abandoned_mark, "the abandon mark stays");
}

#[test]
fn a_signal_stored_beside_a_malformed_log_goes_ahead_of_the_restored_event_s_failed_read() {
    for signalled in [true, false] {
        let mut scene = Scene::new("end-witness-malformed", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing::of(&lane);
        let mut fis = scene.fis(Plan::default(), lane);
        let store = delivered();
        let clock = scene.plane.clock.clone();
        let spoiled = signalled.then_some(store);
        scene.plane.judges.spoiling(clock, scene.log(), spoiled);
        let ended = scene.end(&mut fis, Some(closing), How::Complete, Some(store), || {});
        assert!(
            ended
                .get("first_timeout")
                .is_some_and(|first| *first != Value::Null)
        );
        assert!(ended.get("stop_under_fault").is_none());
        let log = fs::read(scene.log()).expect("the observer log reads");
        assert!(
            log.ends_with(b"{no json\n"),
            "{signalled}: the log is spoiled"
        );
        assert_eq!(ended.digests(), DIGESTS, "{signalled}");
        assert!(!ended.proof(), "{signalled}");
        assert_eq!(
            ended.get("first_failure"),
            Some(&Value::Null),
            "{signalled}"
        );
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert_eq!(store.stored(), None, "the signal is raised once");
        } else {
            assert!(
                matches!(ended.result, Err(Failure::Unreadable(_))),
                "{:?}",
                ended.result
            );
        }
    }
}

#[test]
fn a_signal_at_the_restored_event_s_read_ends_the_end_with_the_digests_and_no_proof() {
    for signalled in [true, false] {
        let mut scene = Scene::new("end-witness-signal", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing::of(&lane);
        let mut fis = scene.fis(Plan::default(), lane);
        let store = delivered();
        if signalled {
            scene.plane.judges.later(scene.plane.clock.clone(), store);
        } else {
            scene.plane.judges.reasons(&[]);
        }
        let ended = scene.end(&mut fis, Some(closing), How::Complete, Some(store), || {});
        assert!(
            ended
                .get("first_timeout")
                .is_some_and(|first| *first != Value::Null)
        );
        assert!(ended.get("stop_under_fault").is_none());
        assert_eq!(ended.digests(), DIGESTS, "{signalled}");
        assert_eq!(
            ended.get("first_failure"),
            Some(&Value::Null),
            "{signalled}"
        );
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert!(!ended.proof());
        } else {
            assert_eq!(ended.result, Ok(()));
            assert!(ended.proof());
        }
    }
}

#[test]
fn a_case_that_ends_past_the_run_s_deadline_within_its_seconds_is_judged_with_the_whole_limit() {
    let mut scene = Scene::new("end-past-run-deadline", LATENCY);
    scene.aws_seconds = 1.0;
    scene.profile_set("ready_seconds", "1");
    scene.profile_set("case_seconds", "58");
    let lane = LanePlan::default();
    let close = |closing: &mut Closing| closing.seconds = 15.0;
    let Told { ended, scene, fis } = told_on(scene, Plan::default(), lane, close, credit());
    let deadline = ended.deadline.expect("the run holds its deadline");
    assert!(
        ended.at as f64 / 1e9 > deadline + 5.0,
        "the case ended {} s past the run's deadline",
        ended.at as f64 / 1e9 - deadline
    );
    assert!(ended.took < Duration::from_secs(58), "{:?}", ended.took);
    let told = Told { ended, scene, fis };
    assert_eq!(told.outcome(), ("HELD".into(), "COMPLETED".into()));
    assert!(told.ended.proof());
    told.credited();
}

#[test]
fn a_restored_event_between_the_first_timeout_and_the_fault_end_mark_is_no_proof() {
    for under_fault in [true, false] {
        let lane = LanePlan {
            restored_under_fault: under_fault,
            ..LanePlan::default()
        };
        let plan = Plan::default();
        let told = told(
            "end-restored-under-fault",
            LATENCY,
            &[],
            plan,
            lane,
            |_| {},
            credit(),
        );
        let ordinal = |event: &Value| match event {
            Value::Object(event) => match event.get("ordinal").or(event.get("end_ordinal")) {
                Some(Value::Integer(ordinal)) => ordinal.to_string().parse::<u64>().expect("u64"),
                other => panic!("an ordinal, not {other:?}"),
            },
            other => panic!("an object, not {other:?}"),
        };
        let named = |name: &str| -> Vec<u64> {
            let events = told.scene.events();
            let owned = events.iter().filter(|event| {
                matches!(event, Value::Object(event)
                    if event.get("role") == Some(&string("owner"))
                        && event.get("name") == Some(&string(name)))
            });
            owned.map(ordinal).collect()
        };
        let Some(Value::Object(window)) = told.ended.get("effect_window") else {
            panic!("the fault ran: {:?}", told.ended.section);
        };
        let end = ordinal(&Value::Object(window.clone()));
        let (timeouts, restored) = (named("timeout"), named("restored"));
        assert_eq!((timeouts.len(), restored.len()), (1, 1));
        assert!(timeouts[0] < restored[0]);
        assert_eq!(restored[0] < end, under_fault, "{restored:?} against {end}");
        assert_eq!(told.ended.proof(), !under_fault);
        if under_fault {
            assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
            assert!(told.ended.failure().contains("no restored bytes"));
        } else {
            assert_eq!(told.ended.verdict(), "HELD");
        }
        told.credited();
    }
}

#[test]
fn the_case_s_waits_run_whole_across_the_run_s_deadline() {
    let mut scene = Scene::new("end-waits-past-deadline", LATENCY);
    scene.aws_seconds = 1.0;
    scene.profile_set("ready_seconds", "1");
    scene.profile_set("case_seconds", "58");
    scene.contract = crate::fis_support::operator("1");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let close = close_seconds(&scene);
    let how = How::Finish { abandon: false };
    let ended = scene.end(&mut fis, None, how, None, || {});
    assert_eq!(ended.result, Ok(()));
    let deadline = ended.deadline.expect("the run holds its deadline");
    assert!(ended.at as f64 / 1e9 - ended.took.as_secs_f64() + 58.0 > deadline);
    assert_eq!(ended.took, Duration::from_secs_f64(58.0 + 1.0 + close));
    assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
}

#[test]
fn the_judge_is_asked_with_the_launch_s_identity_whatever_episode_the_receipt_names() {
    let named = "the receipt names episode 'e9', not the launched episode";
    for (episode, answer) in [
        ("e9", Judged::Reasons(vec![Text::from(named)])),
        (
            crate::fis_support::episode::EPISODE,
            Judged::Reasons(Vec::new()),
        ),
    ] {
        let rejected = episode == "e9";
        let close = |closing: &mut Closing| closing.episode = episode;
        let lane = LanePlan::default();
        let plan = Plan::default();
        let told = told(
            "end-other-episode",
            LATENCY,
            &[],
            plan,
            lane,
            close,
            vec![answer],
        );
        let asked = &told.ended.judged[0];
        let launched = string(crate::fis_support::episode::EPISODE);
        assert_eq!(member(&asked.identity, &["episode"]), &launched);
        assert_eq!(
            asked.receipt,
            fs::read(&told.ended.receipt).expect("it reads")
        );
        let names = format!(r#""episode": "{episode}""#);
        assert!(String::from_utf8_lossy(&asked.receipt).contains(&names));
        assert_eq!(told.ended.proof(), !rejected);
        if rejected {
            assert_eq!(told.ended.verdict(), "INCONCLUSIVE");
            assert!(told.ended.failure().ends_with(named));
            told.uncredited(1);
        } else {
            assert_eq!(told.ended.verdict(), "HELD");
            told.credited();
        }
    }
}

#[test]
fn custody_comes_before_a_failed_test_and_a_death_by_a_signal_moves_an_earlier_failure() {
    let close = |closing: &mut Closing| {
        failed_case(closing);
        closing.exit = 4;
    };
    let lane = observing(&["timeout"]);
    let plan = Plan::default();
    let told1 = told(
        "end-custody-failed",
        LATENCY,
        &[],
        plan,
        lane,
        close,
        vec![],
    );
    assert_eq!(told1.ended.verdict(), "INCONCLUSIVE");
    assert_eq!(told1.ended.failure(), "the case left custody held");
    told1.uncredited(0);

    let plan = Plan {
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let close = |closing: &mut Closing| {
        closing.credited = "false";
        closing.aborted = true;
        closing.exit = 1;
    };
    let lane = observing(&[]);
    let told2 = told("end-died-early", LATENCY, &[], plan, lane, close, vec![]);
    assert!(told2.ended.get("effect_window").is_some());
    assert_eq!(told2.ended.verdict(), "DISPROVEN");
    assert_eq!(
        told2.ended.failure(),
        "the case's lane receipt is uncredited and its case died by signal 6"
    );
    let diagnostic = told2.ended.text("diagnostic");
    assert!(
        diagnostic.contains("before the case observed a timeout")
            || diagnostic.contains("without an observed timeout"),
        "{diagnostic}"
    );
    told2.uncredited(0);
}

#[test]
fn a_signal_stored_as_the_case_exits_ends_each_uncredited_end_with_no_verdict() {
    for (name, change, _, reason) in uncredited_ends() {
        for signalled in [true, false] {
            let mut scene = Scene::new(&format!("end-signal-{name}"), LATENCY);
            let lane = LanePlan::default();
            let mut closing = Closing::of(&lane);
            change(&mut closing);
            let exit = closing.exit;
            let store = delivered();
            closing.signal = signalled.then_some(store);
            let mut fis = scene.fis(Plan::default(), lane);
            let ended = scene.end(&mut fis, Some(closing), How::Complete, Some(store), || {});
            assert_eq!(ended.exit(), Some(whole(exit.into())), "{name}");
            assert!(ended.get("lane_receipt").is_some(), "{name}");
            assert!(ended.judged.is_empty() && ended.digests().is_empty());
            if signalled {
                let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
                assert_eq!(ended.result, Err(raised), "{name}");
                assert_eq!(ended.failure(), "", "{name}");
                assert!(!ended.proof(), "{name}");
            } else {
                assert_eq!(ended.result, Ok(()), "{name}");
                assert!(ended.failure().contains(reason), "{name}");
                assert!(ended.proof(), "{name}");
            }
        }
    }
}

#[test]
fn a_signal_stored_before_the_abandon_writes_no_mark_and_sends_no_signal() {
    for signalled in [true, false] {
        let (mut scene, mut fis) = quick("end-abandon-signal");
        let store = delivered();
        let how = How::Finish { abandon: true };
        let ended = scene.end(&mut fis, None, how, Some(store), || {
            if signalled {
                store.deliver(Signal::Terminate);
            }
        });
        if signalled {
            let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
            assert_eq!(ended.result, Err(raised));
            assert!(!ended.abandoned_mark && ended.signals.is_empty());
            assert_eq!(ended.exit(), None);
            assert_eq!(ended.took, Duration::ZERO);
        } else {
            assert_eq!(ended.result, Ok(()));
            assert!(ended.abandoned_mark);
            assert_eq!(ended.signals, ["SIGTERM", "SIGKILL"]);
        }
    }
}

#[test]
fn a_signal_in_the_abandon_s_wait_the_close_or_the_kill_s_wait_leaves_the_case_to_a_later_end() {
    let close = close_seconds(&quick("end-wait-close").0);
    assert!(
        close > 1.0,
        "the rows place a signal inside the close: {close}"
    );
    type Signals = &'static [&'static str];
    let rows: [(&str, f64, f64, Signals, Signals, f64); 3] = [
        (
            "effect",
            3.5,
            0.0,
            &[],
            &["SIGTERM", "SIGKILL"],
            3.5 + 1.0 + close,
        ),
        (
            "close",
            4.5,
            0.0,
            &["SIGTERM"],
            &["SIGTERM", "SIGTERM", "SIGKILL"],
            4.5 + 1.0 + close,
        ),
        (
            "kill",
            4.0 + close + 1.0,
            2.5,
            &["SIGTERM", "SIGKILL"],
            &["SIGTERM", "SIGKILL", "SIGTERM"],
            4.0 + close + 2.5,
        ),
    ];
    for (name, at, dies, first, signals, took) in rows {
        let (mut scene, mut fis) = quick(&format!("end-signal-in-{name}"));
        let handle = scene.case();
        handle.die_after_sigkill(dies);
        let clock = scene.plane.clock.clone();
        let store = delivered();
        let ended = scene.end(&mut fis, None, How::Twice, Some(store), || {
            clock.signal_at(clock.now() as f64 / 1e9 + at, Signal::Terminate, store);
        });
        let between = ended.between.as_ref().expect("the first end returned");
        assert!(between.abandoned_mark, "{name}");
        assert_eq!(between.signals, first, "{name}");
        assert_eq!(between.took, Duration::from_secs_f64(at), "{name}");
        assert_eq!(ended.result, Ok(()), "{name}");
        assert_eq!(ended.signals, signals, "{name}");
        assert_eq!(ended.took, Duration::from_secs_f64(took), "{name}");
        assert_eq!(ended.exit(), Some(whole(-9)), "{name}");
        let custody = if name == "kill" {
            "the lane's supervisor died by signal 9; its case group may still hold the devices"
        } else {
            KILLED
        };
        assert_eq!(
            ended.get("custody_unknown"),
            Some(&string(custody)),
            "{name}"
        );
        assert!(ended.abandoned_mark, "{name}");
    }
}

/// The finish resolves the manifest's path once, ahead of the judgment: the judge is asked under
/// the resolved path, and a credited section names that path. A judgment that gives no verdict
/// is recorded with the path as the invocation gave it.
#[test]
fn the_judge_is_asked_under_the_manifest_s_resolved_path_and_the_section_names_it() {
    let mut scene = Scene::new("end-manifest-link", LATENCY);
    let link = scene.path("manifest-link.json");
    std::os::unix::fs::symlink(hardware_manifest(), &link).expect("the link is made");
    scene.hardware = Some(link.clone());
    let lane = LanePlan::default();
    let ended = told_on(scene, Plan::default(), lane, |_| {}, credit()).ended;
    let resolved = hardware_manifest().canonicalize().expect("it resolves");
    assert_ne!(resolved, link);
    assert_eq!(ended.judged[0].hardware_manifest, resolved);
    let Some(named) = ended.get("hardware_manifest") else {
        panic!(
            "the credited section names its manifest: {:?}",
            ended.section
        );
    };
    let path = resolved.display().to_string();
    assert_eq!(member(named, &["path"]), &string(&path));

    let mut scene = Scene::new("end-manifest-link-unjudged", LATENCY);
    let link = scene.path("manifest-link.json");
    std::os::unix::fs::symlink(hardware_manifest(), &link).expect("the link is made");
    scene.hardware = Some(link.clone());
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene
        .plane
        .judges
        .answer(Judged::Unjudged(Text::from("boom")));
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    assert_eq!(ended.judged[0].hardware_manifest, resolved);
    let reason = format!(
        "the hardware judge rejects the case's lane receipt: the case's lane receipt cannot be \
         judged against the hardware manifest {}: boom",
        link.display()
    );
    assert_eq!(ended.failure(), reason);
    assert!(ended.digests().is_empty() && !ended.proof());
}

/// The section's manifest path and digest are of one file. The scene holds a manifest of its
/// own, a copy of the checked-in one, whose digest the lane receipt holds, so a judgment under
/// the checkout's default path is one under another name. The link at the manifest's path names
/// the scene's file until the stand-in judgment, which credits the receipt, makes the link anew
/// to name another file while it judges. The section names the scene's file, under whose
/// resolved path the judge was asked, beside that file's digest. A close-out that resolves the
/// path again behind the judgment names the second file beside the first one's digest.
#[test]
fn a_manifest_link_moved_during_the_judgment_leaves_the_judged_file_s_path_beside_its_digest() {
    let mut scene = Scene::new("end-manifest-link-moved", LATENCY);
    let first = scene.path("own-manifest.json");
    fs::copy(hardware_manifest(), &first).expect("the scene's manifest is written");
    let first = first.canonicalize().expect("it resolves");
    assert_ne!(
        first,
        hardware_manifest().canonicalize().expect("it resolves"),
        "the scene's manifest stands apart from the checkout's"
    );
    let second = scene.path("other-manifest.json");
    fs::write(&second, b"{}\n").expect("the second file is written");
    let link = scene.path("manifest-link.json");
    std::os::unix::fs::symlink(&first, &link).expect("the link is made");
    scene.hardware = Some(link.clone());
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.relinking(link.clone(), second.clone());
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    assert_eq!(
        fs::read_link(&link).expect("the link reads"),
        second,
        "the judgment moved the link"
    );
    let bytes = fs::read(&first).expect("the first file reads");
    let mut named = json::Object::new();
    named.insert("path", Value::String(Text::from_os(first.as_os_str())));
    named.insert("sha256", string(&hexdigest(&bytes)));
    assert_eq!(
        ended.get("hardware_manifest"),
        Some(&Value::Object(named)),
        "the first file's path beside its digest, and no member more"
    );
    assert_eq!(
        ended.judged[0].hardware_manifest, first,
        "the judge was asked under the path the section names"
    );
}

/// How the directory on the manifest's path stands at the finish.
#[derive(Clone, Copy, PartialEq)]
enum Staging {
    Stands,
    Gone,
    Unsearched,
}

/// An episode's end under a manifest the invocation names through a directory and back,
/// `<d>/staging/../hw.json`, where `<d>/hw.json` is a copy of the checked-in manifest. The
/// episode is built and run to its start with `staging` standing, and `staging` takes its state
/// of `at` ahead of the finish: it stands, it is removed, or its mode becomes 0600, which lets
/// the user search it no more. Returns the end, the path as given and the resolved path of the
/// copy.
fn through(label: &str, at: Staging) -> (Ended, PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let mut scene = Scene::new(label, LATENCY);
    let staging = scene.path("staging");
    fs::create_dir(&staging).expect("the directory is made");
    let own = scene.path("hw.json");
    fs::copy(hardware_manifest(), &own).expect("the scene's manifest is written");
    let own = own.canonicalize().expect("it resolves");
    let given = staging.join("../hw.json");
    scene.hardware = Some(given.clone());
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.answer(Judged::Reasons(Vec::new()));
    let mode = |mode: u32| {
        fs::set_permissions(&staging, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    let ended = scene.end(&mut fis, Some(closing), How::Complete, None, || match at {
        Staging::Stands => {}
        Staging::Gone => fs::remove_dir(&staging).expect("the directory goes"),
        Staging::Unsearched => mode(0o600),
    });
    if at == Staging::Unsearched {
        mode(0o700);
    }
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    (ended, given, own)
}

/// The section of an end that gave no credit for a manifest path that does not resolve: the
/// judge was not asked, none of the four digests and no release proof stand, and the failure is
/// the sentence of a receipt that cannot be judged, with the path as given and `error`, the
/// lookup's.
fn unresolved(ended: &Ended, given: &Path, error: &str) {
    assert!(
        ended.judged.is_empty(),
        "the judge is not asked: {:?}",
        ended.judged
    );
    assert!(
        ended.digests().is_empty() && !ended.proof(),
        "{:?}",
        ended.section
    );
    assert_eq!(
        ended.failure(),
        format!(
            "the hardware judge rejects the case's lane receipt: the case's lane receipt \
             cannot be judged against the hardware manifest {}: {error}",
            given.display()
        )
    );
    assert_eq!(ended.verdict(), "INCONCLUSIVE");
}

/// The finish resolves the manifest's path strictly: the kernel looks every name of the path
/// up. With `staging` gone at the finish the system cannot traverse `<d>/staging/../hw.json`,
/// though a resolution that drops `staging/..` unlooked names the file that stands, and the
/// receipt gets no credit.
#[test]
fn a_manifest_path_through_a_directory_that_is_gone_at_the_finish_gives_no_credit() {
    let (ended, given, _) = through("end-manifest-through-gone", Staging::Gone);
    unresolved(&ended, &given, "No such file or directory (os error 2)");
}

/// The control of the strict resolution: while `staging` stands, `<d>/staging/../hw.json`
/// resolves to `<d>/hw.json`, the judge is asked under that path and the section credits the
/// receipt and names that path.
#[test]
fn a_manifest_path_through_a_standing_directory_is_credited_under_its_resolved_path() {
    let (ended, _, own) = through("end-manifest-through-standing", Staging::Stands);
    assert_eq!(ended.judged.len(), 1);
    assert_eq!(ended.judged[0].hardware_manifest, own);
    assert_eq!(ended.digests(), DIGESTS, "{:?}", ended.section);
    let named = ended
        .get("hardware_manifest")
        .expect("the section names it");
    assert_eq!(
        member(named, &["path"]),
        &Value::String(Text::from_os(own.as_os_str()))
    );
    assert!(ended.proof(), "{:?}", ended.section);
}

/// A directory the user cannot search stands on the manifest's path at the finish. The kernel
/// refuses the lookup of `<d>/staging/../hw.json` there, though `staging` and `<d>/hw.json` both
/// stand, and a resolution that backs over `..` with no search of `staging`, as the C library's
/// can, names the file: the receipt gets no credit. A process that searches a mode 0600
/// directory, as root does, skips the case with a line.
#[test]
fn a_manifest_path_through_a_directory_the_user_cannot_search_gives_no_credit() {
    use std::os::unix::fs::PermissionsExt;
    let probe = crate::fis_support::Folder::new("end-manifest-through-probe");
    let closed = probe.path().join("closed");
    fs::create_dir(&closed).expect("the directory is made");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    let searched = fs::metadata(closed.join(".")).is_ok();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    if searched {
        eprintln!(
            "a_manifest_path_through_a_directory_the_user_cannot_search_gives_no_credit: this \
             process searches a mode 0600 directory, as root does, so the mode binds nothing \
             and the case is skipped"
        );
        return;
    }
    let (ended, given, _) = through("end-manifest-through-unsearched", Staging::Unsearched);
    unresolved(&ended, &given, "Permission denied (os error 13)");
}

/// The finish holds the entry at the resolved path to the entry its lookup of the given path
/// found. The invocation names the scene's own manifest, which stands, and the seam's one
/// resolution gives the path of another file of the same bytes. The judge is not asked, the
/// section holds no digest and no release proof, and its failure names the resolved path as
/// another file than the path as given. A finish that takes the resolved name unheld asks the
/// judge under the other file and credits the receipt.
#[test]
fn a_resolved_path_that_names_another_file_than_the_lookup_found_gives_no_credit() {
    let mut scene = Scene::new("end-manifest-resolved-apart", LATENCY);
    let (own, other) = (scene.path("hw.json"), scene.path("other.json"));
    for copy in [&own, &other] {
        fs::copy(hardware_manifest(), copy).expect("the scene's manifest is written");
    }
    let own = own.canonicalize().expect("it resolves");
    let other = other.canonicalize().expect("it resolves");
    scene.hardware = Some(own.clone());
    let lane = LanePlan::default();
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.answer(Judged::Reasons(Vec::new()));
    scene.plane.resolutions.push_back(Ok(other.clone()));
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.result, Ok(()), "{:?}", ended.section);
    assert_eq!(
        scene.plane.resolved,
        std::slice::from_ref(&own),
        "the seam resolves the path as given, once"
    );
    let apart = format!(
        "the resolved path {} names another file than the path as given",
        other.display()
    );
    unresolved(&ended, &own, &apart);
}

/// The cleanup behind an interrupted episode whose case saves a creditable receipt. The
/// manifest's path is a link to the checked-in manifest, and `script` prepares the scene ahead
/// of the run. A signal interrupts the watch of the episode, whose template is known, ahead of
/// the case's end, and `spoil` then takes the link's path. The case takes no notice of the
/// abandon mark and waits for no fault-end mark, so it ends within the cleanup's wait with
/// exit 0 and a receipt that claims credit, which the cleanup's finish goes on to judge.
/// Returns what the cleanup left, the scene and the link's path.
fn interrupted(
    label: &str,
    script: impl FnOnce(&mut Scene),
    spoil: impl FnOnce(&Path),
) -> (Cleaned, Scene, PathBuf) {
    let mut scene = Scene::new(label, LATENCY);
    let link = scene.path("manifest-link.json");
    std::os::unix::fs::symlink(hardware_manifest(), &link).expect("the link is made");
    scene.hardware = Some(link.clone());
    script(&mut scene);
    let lane = LanePlan::default();
    let closing = Closing {
        ignore_abandon: true,
        after_end: Vec::new(),
        ..Closing::of(&lane)
    };
    let cleaned = scene.cleaned_with(
        Run {
            lane,
            closing: Some(closing),
            signal: Some(("describe-volume-status", 1, delivered())),
            ..Run::default()
        },
        |_, _| spoil(&link),
    );
    assert!(
        matches!(cleaned.completed, Some(Err(Failure::Interrupted(_)))),
        "the signal interrupted the episode: {:?}",
        cleaned.completed
    );
    (cleaned, scene, link)
}

/// What a cleanup leaves whose finish met a manifest path, `given`, that does not resolve for
/// `why`: the cleanup returns no error and deletes the template, the case ended by itself with
/// a receipt that claims credit, the judge was not asked, the section holds no digest and no
/// release proof, its verdict and its failure are those of a receipt that cannot be judged,
/// and it holds no doubt of a template or of the fault's end.
fn withheld_and_deleted(cleaned: &Cleaned, scene: &Scene, given: &Path, why: &str) {
    assert_eq!(cleaned.cleaned, Ok(()), "{:?}", cleaned.section);
    assert_eq!(
        cleaned.deleted,
        ["EXT1"],
        "the cleanup deletes the template it knows: {:?}",
        cleaned.calls
    );
    assert_eq!(
        cleaned.get("case_exit"),
        Some(&whole(0)),
        "the case ended by itself within the cleanup's finish: {:?}",
        cleaned.section
    );
    let receipt = fs::read_to_string(scene.receipt()).expect("the lane receipt reads");
    assert!(
        receipt.contains(r#""credited": true"#),
        "the case's receipt claims credit: {receipt}"
    );
    assert!(
        scene.plane.judges.log.is_empty(),
        "the judge is not asked: {:?}",
        scene.plane.judges.log
    );
    for key in DIGESTS {
        assert!(cleaned.get(key).is_none(), "no credit: {key}");
    }
    assert_eq!(cleaned.get("release_proof"), Some(&Value::Bool(false)));
    assert_eq!(cleaned.text("verdict"), "INCONCLUSIVE");
    assert_eq!(
        cleaned.text("first_failure"),
        format!(
            "the hardware judge rejects the case's lane receipt: the case's lane receipt \
             cannot be judged against the hardware manifest {}: {why}",
            given.display()
        )
    );
    for key in [
        "template_unconfirmed",
        "template_retained",
        "fault_end_unconfirmed",
        "cleanup_failure",
    ] {
        assert!(
            cleaned.get(key).is_none(),
            "no doubt behind the confirmed deletion: {key}: {:?}",
            cleaned.section
        );
    }
}

/// A manifest path that does not resolve raises no error of the finish, so the cleanup behind
/// an interrupted episode goes on to its deletion. Behind the interruption the link at the
/// manifest's path is made to name itself, and the cleanup's finish meets the lookup's error.
#[test]
fn a_manifest_link_that_loops_at_the_finish_of_an_interrupted_episode_leaves_the_cleanup_its_deletion()
 {
    let (cleaned, scene, link) = interrupted(
        "end-manifest-loop-interrupted",
        |_| {},
        |link| {
            fs::remove_file(link).expect("the link is taken away");
            std::os::unix::fs::symlink(link, link).expect("the link names itself");
        },
    );
    assert_eq!(
        fs::read_link(&link).expect("the link reads"),
        link,
        "the link names itself at the cleanup"
    );
    assert!(
        scene.plane.resolved.is_empty(),
        "the lookup fails ahead of the resolution: {:?}",
        scene.plane.resolved
    );
    let looped = "Too many levels of symbolic links (os error 40)";
    withheld_and_deleted(&cleaned, &scene, &link, looped);
}

/// A resolution that fails behind a lookup that found the manifest raises no error of the
/// finish either. The link stands as it was made, the kernel's lookup of it finds the
/// checked-in manifest, and the seam's one resolution fails. The cleanup's finish gives no
/// credit and the cleanup goes on to its deletion.
#[test]
fn a_resolution_that_fails_behind_a_lookup_that_found_the_manifest_leaves_the_cleanup_its_deletion()
{
    let failed = || Err(std::io::Error::from_raw_os_error(libc::EIO));
    let (cleaned, scene, link) = interrupted(
        "end-manifest-resolution-fails",
        |scene| scene.plane.resolutions.push_back(failed()),
        |_| {},
    );
    assert_eq!(
        scene.plane.resolved,
        std::slice::from_ref(&link),
        "the seam resolves the path as given, once, behind the lookup"
    );
    withheld_and_deleted(&cleaned, &scene, &link, "Input/output error (os error 5)");
}

#[test]
fn a_receipt_announced_with_a_trailing_slash_is_read_judged_and_recorded_as_announced() {
    let close = |closing: &mut Closing| closing.line_suffix = "/";
    let lane = LanePlan::default();
    let plan = Plan::default();
    let told = told("end-slash", LATENCY, &[], plan, lane, close, credit());
    assert_eq!(told.outcome(), ("HELD".into(), "COMPLETED".into()));
    let announced = format!("{}/", told.ended.receipt.display());
    assert_eq!(told.ended.get("lane_receipt"), Some(&string(&announced)));
    told.credited();
}

#[test]
fn a_reason_that_is_a_list_is_written_with_an_unassigned_code_point_as_it_stands() {
    let close = |closing: &mut Closing| {
        closing.credited = "false";
        closing.first_failure = "[\"a\u{378}\", 1.5, null]";
        closing.exit = 1;
    };
    let lane = LanePlan::default();
    let plan = Plan::default();
    let told = told("end-list-reason", LATENCY, &[], plan, lane, close, vec![]);
    assert_eq!(
        told.ended.failure(),
        "the case's lane receipt is uncredited with its test passing: ['a\u{378}', 1.5, None]"
    );
}

#[test]
fn the_closing_case_s_state_is_freed_with_its_owners() {
    for run in [true, false] {
        let mut scene = Scene::new("end-freed", LATENCY);
        let lane = LanePlan::default();
        let closing = Closing::of(&lane);
        let handle = if run {
            let handle = scene.case();
            let mut fis = scene.fis(Plan::default(), lane);
            scene.plane.judges.reasons(&[]);
            let ended = scene.complete(&mut fis, closing);
            assert_eq!(ended.result, Ok(()));
            handle
        } else {
            scene.close(closing)
        };
        assert!(handle.owners() > 1, "the scene holds the case");
        drop(scene);
        assert_eq!(handle.owners(), 1, "run to its end: {run}");
    }
}

#[test]
fn the_fake_case_runs_its_hook_only_while_it_runs_and_once_more_at_a_wait_s_bound() {
    use kestrike_tools::fis_controller::Case as _;
    use kestrike_tools::host_stop::Record;

    use crate::fis_support::case::Case;
    use crate::fis_support::clock::{Clock, nanoseconds};

    let mut record = Record::new(delivered());
    let counted = |handle: &crate::fis_support::case::Handle| {
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = std::rc::Rc::clone(&calls);
        handle.beside(move |case, _| {
            count.set(count.get() + 1);
            case.end(0);
            None
        });
        calls
    };
    for dead in [true, false] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        let calls = counted(&handle);
        if dead {
            handle.end(-9);
        }
        let code = if dead { -9 } else { 0 };
        assert_eq!(case.ended().expect("the look"), Some(code));
        assert_eq!(
            case.wait(&mut record, Duration::from_secs(1)),
            Ok(Some(code))
        );
        assert_eq!(calls.get(), if dead { 0 } else { 1 }, "dead: {dead}");
        assert_eq!(clock.now(), nanoseconds(100.0));
    }

    let clock = Clock::at(100.0);
    let (mut case, handle) = Case::new(clock.clone());
    handle.die_after_sigkill(2.0);
    let calls = counted(&handle);
    assert_eq!(case.kill(&mut record), Ok(-9));
    assert_eq!(calls.get(), 0, "a case SIGKILL reached does nothing more");
    assert_eq!(clock.now(), nanoseconds(102.0));

    for (due, code, took) in [
        (100.9, Some(7), 0.9),
        (101.0, Some(7), 1.0),
        (101.1, None, 1.0),
    ] {
        let clock = Clock::at(100.0);
        let (mut case, handle) = Case::new(clock.clone());
        let reads = clock.clone();
        handle.beside(move |case, _| {
            if reads.now() < nanoseconds(due) {
                return Some(nanoseconds(due));
            }
            case.end(7);
            None
        });
        assert_eq!(
            case.wait(&mut record, Duration::from_secs(1)),
            Ok(code),
            "{due}"
        );
        assert_eq!(clock.now(), nanoseconds(100.0 + took), "{due}");
    }
}
