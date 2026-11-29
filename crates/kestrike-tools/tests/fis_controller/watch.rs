//! The cases of one episode's watch, from its start's acknowledgement to the experiment's end, over
//! the stage of [`crate::fis_support::fis`]: the plane answers the run's calls, and a fake FIS, EC2
//! and lane answer the watch's. Each case asserts what the watch recorded in the section, the
//! episode's state it hands on and the call log; what the case's end, its judgment and cleanup record
//! is theirs to assert.

use kestrike_tools::fis_controller::Failure;
use kestrike_tools::host_stop::{Disk, Interrupted, Record, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::delivered;
use crate::fis_support::episode::Scene;
use crate::fis_support::fis::{LanePlan, Lost, Plan, Watched};

const GET: &str = "fis get-experiment";
const STOP: &str = "fis stop-experiment";
const STATUS: &str = "ec2 describe-volume-status";

fn string(text: &str) -> Value {
    Value::String(text.into())
}

/// The index of the first event of the log whose `name` or `kind` is `name`.
fn position(events: &[Value], name: &str) -> usize {
    events
        .iter()
        .position(|event| {
            matches!(event, Value::Object(fields)
                if fields.get("name") == Some(&string(name)) || fields.get("kind") == Some(&string(name)))
        })
        .unwrap_or_else(|| panic!("{name} stands in the log: {events:?}"))
}

/// The index of the last call of `verb` in `calls`.
fn last(calls: &[String], verb: &str) -> usize {
    calls
        .iter()
        .rposition(|call| call == verb)
        .expect("the call was made")
}

/// An experiment that ends with the timeout behind the fault-start mark, the volume restored, holds:
/// both marks are written, the first timeout is the case's, and the fault's end is confirmed.
#[test]
fn an_episode_with_its_timeout_and_restoration_reaches_the_fault_end_mark() {
    let mut scene = Scene::new("watch-held", "fis-read-latency");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.watched, Ok(()));
    assert_eq!(
        watched.outcome(),
        ("HELD".into(), "COMPLETED".into(), String::new()),
        "{:?}",
        watched.section
    );
    assert!(watched.terminal && watched.bound);
    assert_eq!(watched.restoration, Some(true));
    assert!(!watched.unconfirmed());
    assert!(watched.started.is_some() && watched.ended.is_some());
    assert_eq!(watched.get("abort"), Some(&Value::Null));
    assert_eq!(
        watched.get("volume_status"),
        Some(&Value::Array(vec![string("ok")]))
    );
    assert!(!fis.calls().contains(&STOP.to_owned()));
}

/// With no timeout behind the fault-start mark, whether the case observed none or observed one before
/// the fault started, the experiment runs without an observed timeout: the watch stops it, polls it
/// after the stop and sees it ended, so `abort` reads `stopped` and no release is proven.
#[test]
fn an_injection_without_a_timeout_after_the_fault_started_is_incomplete_and_its_abort_proves_no_release()
 {
    for (name, lane) in [
        (
            "no timeout",
            LanePlan {
                observe: vec!["restored"],
                ..LanePlan::default()
            },
        ),
        (
            "timeout before the fault",
            LanePlan {
                pre_observe: vec!["timeout"],
                observe: vec!["restored"],
                ..LanePlan::default()
            },
        ),
    ] {
        let mut scene = Scene::new("watch-no-timeout", "fis-read-latency");
        let plan = Plan {
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        assert_eq!(watched.watched, Ok(()), "{name}");
        let (verdict, _, reason) = watched.outcome();
        assert_eq!(verdict, "INCONCLUSIVE", "{name}");
        assert!(
            reason.contains("without an observed timeout"),
            "{name}: {reason}"
        );
        assert_eq!(watched.text("abort"), "stopped", "{name}");
        assert_eq!(
            watched.get("release_proof"),
            Some(&Value::Bool(false)),
            "{name}"
        );
        let calls = fis.calls();
        let stop = calls
            .iter()
            .position(|call| call == STOP)
            .expect("a stop was sent");
        assert!(
            last(&calls, GET) > stop,
            "{name}: polled after the stop: {calls:?}"
        );
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{name}");
        assert!(watched.get("first_timeout").is_none(), "{name}");
    }
}

/// A timeout the case observes while the experiment still initiates lies before the fault-start
/// mark, so the window passes without an observed timeout and records no first timeout.
#[test]
fn a_timeout_the_case_observes_while_the_experiment_initiates_earns_no_credit() {
    let mut scene = Scene::new("watch-initiating", "fis-read-latency");
    let plan = Plan {
        initiating_seconds: 1.0,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let lane = LanePlan {
        observe_on_started: true,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    let (verdict, _, reason) = watched.outcome();
    assert_eq!(verdict, "INCONCLUSIVE");
    assert!(reason.contains("without an observed timeout"), "{reason}");
    assert!(watched.get("first_timeout").is_none());
    let events = scene.events();
    let at = |name: &str| position(&events, name);
    assert!(
        at("timeout") < at("fault-start"),
        "the timeout came while the experiment initiated"
    );
}

/// An experiment a stop condition ended, with no stop of the controller's, is `INCONCLUSIVE` and
/// `HALTED`: its fault window is unknown.
#[test]
fn an_experiment_a_stop_condition_ended_earns_no_credit() {
    let mut scene = Scene::new("watch-stop-condition", "fis-read-latency");
    let mut fis = scene.fis(
        Plan {
            final_status: "stopped",
            ..Plan::default()
        },
        LanePlan::default(),
    );
    let watched = scene.watch(&mut fis);
    let (verdict, status, reason) = watched.outcome();
    assert_eq!(
        (verdict.as_str(), status.as_str()),
        ("INCONCLUSIVE", "HALTED")
    );
    assert!(reason.contains("stop condition"), "{reason}");
    assert!(!fis.calls().contains(&STOP.to_owned()));
}

/// An alarm lifts the fault one second in, inside the ten-second duration, while FIS reports the
/// action running for two more seconds. The stop the case proves at 1.4 s passes the bound and the
/// fresh reading, so the watch records it and asks for a stop, which FIS refuses as the experiment
/// already ended; the `stopped` state then withdraws the credit and leaves the fault's end confirmed.
#[test]
fn a_stop_proven_after_an_alarm_lifted_the_fault_early_earns_no_credit() {
    let mut scene = Scene::new("watch-alarm-lifted", "fis-family-stop");
    scene.profile_set("duration_seconds", "10");
    scene.contract = alarmed(scene.contract.clone());
    let plan = Plan {
        alarm_at_seconds: Some(1.0),
        terminal_lag_seconds: 2.0,
        action_lag_seconds: 2.0,
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: vec!["timeout", "stop"],
        after_started_seconds: vec![("stop", 1.4)],
        seconds: 2.0,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    let (verdict, status, reason) = watched.outcome();
    assert_eq!(
        (verdict.as_str(), status.as_str()),
        ("INCONCLUSIVE", "HALTED"),
        "{:?}",
        watched.section
    );
    assert!(reason.contains("stop condition"), "{reason}");
    assert_eq!(
        watched.text("abort"),
        "refused",
        "the controller's own stop came after the alarm's"
    );
    assert!(fis.calls().contains(&STOP.to_owned()));
    assert!(watched.get("stop_under_fault").is_none());
    assert_eq!(watched.get("release_proof"), Some(&Value::Bool(false)));
    assert!(
        watched.get("fault_end_unconfirmed").is_none(),
        "the terminal state was observed"
    );
}

/// The base contract with one stop alarm.
fn alarmed(contract: Value) -> Value {
    let Value::Object(mut fields) = contract else {
        unreachable!("the contract is an object");
    };
    fields.insert(
        "stop_alarms",
        Value::Array(vec![string(
            "arn:aws:cloudwatch:us-east-1:111122223333:alarm:stalled",
        )]),
    );
    Value::Object(fields)
}

/// An alarm ends the experiment half a second in, before the case observes a timeout: the watch
/// records the terminal state it saw, sends no stop and leaves the fault's end confirmed.
#[test]
fn an_experiment_that_ends_before_any_timeout_is_recorded_from_that_terminal_state() {
    let mut scene = Scene::new("watch-ended-early", "fis-read-latency");
    let plan = Plan {
        alarm_at_seconds: Some(0.5),
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: vec!["restored"],
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    let (verdict, status, reason) = watched.outcome();
    assert_eq!(
        (verdict.as_str(), status.as_str()),
        ("INCONCLUSIVE", "HALTED")
    );
    assert!(reason.contains("ended stopped before"), "{reason}");
    assert!(
        !fis.calls().contains(&STOP.to_owned()),
        "no stop for an experiment seen ended"
    );
    assert!(watched.get("fault_end_unconfirmed").is_none());
    assert_eq!(watched.get("abort"), Some(&Value::Null));
    assert!(watched.terminal);
}

/// Lost telemetry, a lost final state, a failed restoration, a failed experiment and a partial
/// injection each end the watch with a failure: the rows of the self-test's case that end in the
/// watch, the stop or the restoration. A lost reading inside a window asks the experiment to stop,
/// and its end stays unconfirmed. The row "failed to inject" stands in the run's file under the
/// same name; the rows of an uncredited case and of held custody end in the case's end.
#[test]
fn lost_telemetry_failed_restoration_partial_injection_and_failed_start_earn_no_credit() {
    let rows: [(&str, Plan, &str, &str); 6] = [
        (
            "controller lost",
            Plan {
                lost: Some(Lost::Watch),
                ..Plan::default()
            },
            "telemetry was lost",
            "CONTROLLER_LOST",
        ),
        (
            "final state lost",
            Plan {
                lost: Some(Lost::Final),
                ..Plan::default()
            },
            "final state was lost",
            "CONTROLLER_LOST",
        ),
        (
            "no volume status",
            Plan {
                no_status: true,
                ..Plan::default()
            },
            "not restored",
            "COMPLETED",
        ),
        (
            "ended failed",
            Plan {
                final_status: "failed",
                ..Plan::default()
            },
            "ended failed",
            "FAILED_TO_INJECT",
        ),
        (
            "not restored",
            Plan {
                volume_status: "impaired",
                ..Plan::default()
            },
            "not restored",
            "COMPLETED",
        ),
        (
            "partial",
            Plan {
                partial: true,
                ..Plan::default()
            },
            "partially",
            "FAILED_TO_INJECT",
        ),
    ];
    for (name, plan, reason, status) in rows {
        let mut scene = Scene::new("watch-no-credit", "fis-read-latency");
        let mut fis = scene.fis(plan, LanePlan::default());
        let watched = scene.watch(&mut fis);
        assert_eq!(watched.watched, Ok(()), "{name}");
        let (verdict, got_status, got_reason) = watched.outcome();
        assert_ne!(verdict, "HELD", "{name}");
        assert!(got_reason.contains(reason), "{name}: {got_reason}");
        assert_eq!(got_status, status, "{name}");
        if matches!(name, "controller lost" | "final state lost") {
            assert_eq!(
                watched.text("abort"),
                "issued",
                "{name}: a lost fault is asked to stop"
            );
            assert!(watched.unconfirmed(), "{name}: its end stays unconfirmed");
            assert!(!watched.terminal, "{name}");
            assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{name}");
        }
        assert!(watched.ended.is_none(), "{name}: no fault-end mark");
    }
}

/// Another lane role shares the episode's observer log and appends a timeout; this case's own role
/// observed none, so the watch records no timeout and the window passes without one.
#[test]
fn an_event_another_role_appended_to_the_episode_log_is_no_witness_for_this_case() {
    let mut scene = Scene::new("watch-foreign", "fis-read-latency");
    let plan = Plan {
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: Vec::new(),
        foreign_observe: vec!["timeout"],
        linger_seconds: 5.0,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    let (verdict, _, reason) = watched.outcome();
    assert_eq!(verdict, "INCONCLUSIVE");
    assert!(reason.contains("without an observed timeout"), "{reason}");
    assert!(watched.get("first_timeout").is_none());
    let foreign = scene.events().into_iter().any(|event| {
        matches!(&event, Value::Object(fields)
            if fields.get("name") == Some(&string("timeout")) && fields.get("role") == Some(&string("other")))
    });
    assert!(foreign, "the foreign event is in the log");
}

/// FIS reports the experiment failed and its fault action failed in one reply: a partial injection,
/// `INVALID` with `FAILED_TO_INJECT`, and the volume's restoration is still polled.
#[test]
fn an_experiment_that_failed_with_a_failed_action_is_a_partial_injection() {
    let mut scene = Scene::new("watch-failed-partial", "fis-read-latency");
    let plan = Plan {
        final_status: "failed",
        partial: true,
        run_seconds: Some(0.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let watched = scene.watch(&mut fis);
    let (verdict, status, reason) = watched.outcome();
    assert_eq!(
        (verdict.as_str(), status.as_str()),
        ("INVALID", "FAILED_TO_INJECT")
    );
    assert!(reason.contains("partially"), "{reason}");
    assert!(
        fis.calls().contains(&STATUS.to_owned()),
        "the restoration was polled"
    );
    assert!(watched.terminal);
    assert!(
        watched.get("effect_window").is_none(),
        "no fault start was marked"
    );
}

/// Every reading and every stop names the experiment the start acknowledged, `EXP7` here: on the
/// window's halt, and on a stop the case proves under the fault.
#[test]
fn a_stop_goes_only_to_the_experiment_the_start_acknowledged() {
    let halted = (
        "fis-read-latency",
        Plan {
            run_seconds: Some(100.0),
            ..Plan::default()
        },
        LanePlan {
            observe: vec!["restored"],
            ..LanePlan::default()
        },
    );
    let proven = (
        "fis-family-stop",
        Plan::default(),
        LanePlan {
            observe: vec!["timeout", "stop"],
            seconds: 1.0,
            ..LanePlan::default()
        },
    );
    for (profile, plan, lane) in [halted, proven] {
        let mut scene = Scene::new("watch-acknowledged", profile);
        if profile == "fis-family-stop" {
            scene.profile_set("duration_seconds", "10");
        }
        let mut fis = scene.fis(plan, lane);
        let marks = (scene.mark("started"), scene.mark("ended"));
        let watched = scene.staged(
            &mut fis,
            r#"{"experiment": {"id": "EXP7"}}"#,
            |episode, stage, record| {
                let watched = episode.watch(stage, &Disk, record);
                Watched::of(marks, episode, watched)
            },
        );
        assert_eq!(watched.watched, Ok(()), "{profile}");
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP7"], "{profile}");
        let gets = fis.sent("get-experiment", "--id");
        assert!(
            !gets.is_empty() && gets.iter().all(|id| id == "EXP7"),
            "{profile}: {gets:?}"
        );
        assert_eq!(watched.text("abort"), "stopped", "{profile}");
        let proof = watched.get("stop_under_fault").is_some();
        assert_eq!(proof, profile == "fis-family-stop", "{profile}");
    }
}

/// A signal stored during the last call of the reading that returns no experiment raises in place of
/// that reading's record: the watch returns the interruption with no failure of lost telemetry and no
/// stop. The control arm, the same lost readings with no signal, records the loss and stops.
#[test]
fn a_signal_stored_during_a_lost_reading_records_no_failure_of_it() {
    for signalled in [true, false] {
        let mut scene = Scene::new("watch-signal", "fis-read-latency");
        let mut fis = scene.fis(
            Plan {
                lost: Some(Lost::Watch),
                ..Plan::default()
            },
            LanePlan::default(),
        );
        let store = delivered();
        if signalled {
            fis.signal = Some(("get-experiment", 3, store));
        }
        let marks = (scene.mark("started"), scene.mark("ended"));
        let watched = scene.staged(
            &mut fis,
            r#"{"experiment": {"id": "EXP1"}}"#,
            |episode, stage, _| {
                let mut record = Record::new(store);
                record.arm();
                let watched = episode.watch(stage, &Disk, &mut record);
                Watched::of(marks, episode, watched)
            },
        );
        if signalled {
            let interrupted = Err(Failure::Interrupted(Interrupted(Signal::Terminate)));
            assert_eq!(watched.watched, interrupted);
            assert_eq!(watched.get("first_failure"), Some(&Value::Null));
            assert_eq!(watched.get("abort"), Some(&Value::Null));
            assert_eq!(fis.calls().iter().filter(|call| *call == GET).count(), 3);
            assert!(!fis.calls().contains(&STOP.to_owned()));
        } else {
            assert_eq!(watched.watched, Ok(()));
            assert!(watched.outcome().2.contains("telemetry was lost"));
            assert_eq!(watched.text("abort"), "issued");
        }
    }
}

/// A stop the case proves under the fault whose stop the watch never sees through keeps its
/// `stop_under_fault`: the experiment then outlives the terminal window, is `HALTED` and asked to
/// stop again, and the credit stands beside that failure. This is a kept defect of the script, which
/// should drop the credit of a stop it never saw end the experiment.
#[test]
fn a_proven_stop_that_is_never_seen_through_keeps_its_credit() {
    let mut scene = Scene::new("watch-unseen-stop", "fis-family-stop");
    scene.profile_set("duration_seconds", "10");
    let plan = Plan {
        stop_refused: true,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: vec!["timeout", "stop"],
        seconds: 1.0,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    let (verdict, status, reason) = watched.outcome();
    assert_eq!(
        (verdict.as_str(), status.as_str()),
        ("INCONCLUSIVE", "HALTED")
    );
    assert!(reason.contains("outlived its duration"), "{reason}");
    assert!(
        watched.get("stop_under_fault").is_some(),
        "the credit stands"
    );
    assert_eq!(watched.text("abort"), "refused");
    assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1", "EXP1"]);
    assert!(!watched.terminal && watched.unconfirmed());
}
