use std::fs;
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
        assert_eq!(asked.limit, Duration::from_secs_f64(self.scene.aws_seconds));
        let path = self.scene.environ.iter().find(|(name, _)| name == "PATH");
        let path = path.map(|(_, value)| value.to_string_lossy().into_owned());
        assert!(path.is_some());
        assert_eq!(asked.path, path);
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

#[test]
fn a_lane_receipt_with_malformed_cases_is_inconclusive_and_still_written() {
    for cases in ["[null]", r#"[{"id": "case", "summary": [7]}]"#] {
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
        let close = |closing: &mut Closing| closing.ignore_abandon = ignore;
        let told = told(
            "end-past-seconds",
            LATENCY,
            &sets,
            Plan::default(),
            lane,
            close,
            vec![],
        );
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
    let closing = Closing::of(&lane);
    let mut fis = scene.fis(Plan::default(), lane);
    scene.plane.judges.reasons(&[]);
    let ended = scene.complete(&mut fis, closing);
    assert_eq!(ended.verdict(), "HELD");
    assert_eq!(ended.get("fis_profiles_sha256"), Some(&Value::Null));
    assert_eq!(ended.digests(), DIGESTS);
}

#[test]
fn each_uncredited_end_records_the_proof_where_a_restored_event_stands() {
    type Change = fn(&mut Closing);
    let ends: [(&str, Change, &str, &str); 5] = [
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
    ];
    for (name, change, verdict, reason) in ends {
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
    for planted in [true, false] {
        let (mut scene, mut fis) = quick("end-mark-stays");
        let handle = scene.case();
        let started = scene.mark("started");
        let how = How::Finish { abandon: false };
        let ended = scene.end(&mut fis, None, how, None, || {
            handle.end(0);
            if planted {
                fs::create_dir(&started).expect("a directory stands at the mark's name");
            }
        });
        assert_eq!(ended.exit(), Some(whole(0)));
        if planted {
            let Err(Failure::System(error)) = &ended.result else {
                panic!("the removal fails: {:?}", ended.result);
            };
            assert_eq!(error.errno(), Some(libc::EISDIR));
            assert!(ended.get("lane_receipt").is_none());
        } else {
            assert_eq!(ended.result, Ok(()));
            assert_eq!(ended.get("lane_receipt"), Some(&Value::Null));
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
