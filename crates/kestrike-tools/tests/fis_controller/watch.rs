//! The cases of one episode's watch, from its start's acknowledgement to the experiment's end, over
//! the stage of [`crate::fis_support::fis`]: the plane answers the run's calls, and a fake FIS, EC2
//! and lane answer the watch's. Each case asserts what the watch recorded in the section, the
//! episode's state it hands on and the call log; what the case's end, its judgment and cleanup record
//! is theirs to assert.

use kestrike_tools::fis_controller::Failure;
use kestrike_tools::host_stop::{Disk, Interrupted, Record, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::episode::{STARTED, Scene, request};
use crate::fis_support::fis::{LanePlan, Lost, Plan, Stage, Watched};
use crate::fis_support::{delivered, value};

const GET: &str = "fis get-experiment";
const STOP: &str = "fis stop-experiment";
const STATUS: &str = "ec2 describe-volume-status";

fn shown(word: &std::ffi::OsString) -> String {
    word.to_string_lossy().into_owned()
}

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
    assert!(watched.terminal && watched.binding_checked);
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
/// mark, so the window passes without an observed timeout and records no first timeout. The control
/// arm starts the experiment running at once, and the same timeout follows the mark.
#[test]
fn a_timeout_the_case_observes_while_the_experiment_initiates_earns_no_credit() {
    for initiating in [1.0, 0.0] {
        let mut scene = Scene::new("watch-initiating", "fis-read-latency");
        let plan = Plan {
            initiating_seconds: initiating,
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let lane = LanePlan {
            observe_on_started: true,
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        let events = scene.events();
        let before = position(&events, "timeout") < position(&events, "fault-start");
        if initiating > 0.0 {
            let (verdict, _, reason) = watched.outcome();
            assert_eq!(verdict, "INCONCLUSIVE");
            assert!(reason.contains("without an observed timeout"), "{reason}");
            assert!(watched.get("first_timeout").is_none());
            assert!(before, "the timeout came while the experiment initiated");
        } else {
            assert!(
                !before,
                "the control's timeout follows the fault-start mark"
            );
            assert!(
                watched.get("first_timeout").is_some(),
                "the control's timeout is the first"
            );
        }
    }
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
    for alarms in [true, false] {
        let mut scene = Scene::new("watch-alarm-lifted", "fis-family-stop");
        scene.profile_set("duration_seconds", "10");
        if alarms {
            scene.contract = alarmed(scene.contract.clone());
        }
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
        assert!(fis.calls().contains(&STOP.to_owned()), "{alarms}");
        assert!(
            watched.get("fault_end_unconfirmed").is_none(),
            "{alarms}: the terminal state was observed"
        );
        if !alarms {
            let stop = scene
                .events()
                .into_iter()
                .find(|event| {
                    matches!(event, Value::Object(fields)
                    if fields.get("name") == Some(&string("stop")))
                })
                .expect("the case's stop stands in the log");
            let Value::Object(stop) = stop else {
                unreachable!("an event is an object");
            };
            assert_eq!(
                watched.text("abort"),
                "stopped",
                "the refused stop takes the alarm's end as its own"
            );
            assert_eq!(
                watched.get("stop_under_fault"),
                stop.get("ordinal"),
                "the credit stays at the stop event's ordinal"
            );
            continue;
        }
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
        assert!(watched.get("stop_under_fault").is_none());
        assert_eq!(watched.get("release_proof"), Some(&Value::Bool(false)));
    }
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
            "the experiment's telemetry was lost",
            "CONTROLLER_LOST",
        ),
        (
            "final state lost",
            Plan {
                lost: Some(Lost::After(0.5)),
                ..Plan::default()
            },
            "the experiment's final state was lost",
            "CONTROLLER_LOST",
        ),
        (
            "no volume status",
            Plan {
                status_raw: Some(Some(value(r#"{"VolumeStatuses": []}"#))),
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
        let expected = if name == "partial" {
            "INVALID"
        } else {
            "INCONCLUSIVE"
        };
        assert_eq!(verdict, expected, "{name}");
        if matches!(name, "controller lost" | "final state lost") {
            assert_eq!(got_reason, reason, "{name}");
        }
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
        }
        if name == "partial" {
            assert_eq!(
                watched.text("abort"),
                "stopped",
                "{name}: the running partial fault is stopped"
            );
        }
        let stops = fis.sent("stop-experiment", "--id");
        let stopped = matches!(name, "controller lost" | "final state lost" | "partial");
        assert_eq!(
            stops,
            if stopped {
                vec!["EXP1".to_owned()]
            } else {
                Vec::new()
            },
            "{name}"
        );
        assert!(watched.ended.is_none(), "{name}: no fault-end mark");
    }
}

/// Another lane role shares the episode's observer log and appends a timeout; this case's own role
/// observed none, so the watch records no timeout and the window passes without one. The control arm
/// appends the same timeout under the case's own role, which the watch takes as the first timeout.
#[test]
fn an_event_another_role_appended_to_the_episode_log_is_no_witness_for_this_case() {
    for role in ["other", "owner"] {
        let mut scene = Scene::new("watch-foreign", "fis-read-latency");
        let plan = Plan {
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let lane = LanePlan {
            observe: Vec::new(),
            foreign_observe: vec!["timeout"],
            foreign_role: role,
            linger_seconds: 5.0,
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        let logged = scene.events().into_iter().any(|event| {
            matches!(&event, Value::Object(fields)
                if fields.get("name") == Some(&string("timeout")) && fields.get("role") == Some(&string(role)))
        });
        assert!(logged, "{role}: the event is in the log");
        if role == "other" {
            let (verdict, _, reason) = watched.outcome();
            assert_eq!(verdict, "INCONCLUSIVE");
            assert!(reason.contains("without an observed timeout"), "{reason}");
            assert!(watched.get("first_timeout").is_none());
        } else {
            assert!(
                watched.get("first_timeout").is_some(),
                "the case's own role witnesses it"
            );
        }
    }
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
/// window's halt, and on a stop the case proves under the fault. The stop goes under the call's own
/// 60 s limit, and every reading and listing under what its window leaves.
#[test]
fn a_stop_goes_only_to_the_experiment_the_start_acknowledged() {
    let halted = (
        "fis-read-latency",
        Plan {
            run_seconds: Some(100.0),
            unended_behind_stop: 1,
            impaired_samples: 1,
            ..Plan::default()
        },
        LanePlan {
            observe: vec!["restored"],
            ..LanePlan::default()
        },
    );
    let proven = (
        "fis-family-stop",
        Plan {
            unended_behind_stop: 1,
            impaired_samples: 1,
            ..Plan::default()
        },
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
        let allowance = std::time::Duration::from_secs(60);
        assert_eq!(
            fis.limits(STOP),
            [allowance],
            "{profile}: the call's own limit"
        );
        let window = std::time::Duration::from_secs(if proof { 12 } else { 2 });
        for verb in [GET, STATUS] {
            let limits = fis.limits(verb);
            assert!(
                limits.iter().all(|limit| *limit <= window),
                "{profile} {verb}: {limits:?}"
            );
        }
        let stop_at = fis.log_times(STOP)[0];
        let ends = |verb: &str, behind: bool| -> Vec<u64> {
            fis.log_times(verb)
                .into_iter()
                .zip(fis.limits(verb))
                .filter(|(at, _)| (*at > stop_at) == behind)
                .map(|(at, limit)| at + limit.as_nanos() as u64)
                .collect()
        };
        let one_end = |ends: &[u64], what: &str| {
            assert!(
                ends.len() >= 2,
                "{profile}: {what} are two or more: {ends:?}"
            );
            let spread = ends.iter().max().zip(ends.iter().min());
            assert!(
                spread.is_some_and(|(last, first)| last - first < 10_000_000),
                "{profile}: {what} share one end: {ends:?}"
            );
        };
        if !proof {
            one_end(&ends(GET, false), "the first window's readings");
        }
        one_end(&ends(GET, true), "the stop's wait");
        one_end(&ends(STATUS, true), "the restoration's listings");
        for (words, verb) in fis
            .log
            .iter()
            .filter_map(|words| Some((words, shown(words.get(1)?))))
            .filter(|(_, verb)| verb == "stop-experiment" || verb == "get-experiment")
        {
            let words: Vec<String> = words.iter().map(shown).collect();
            let expected = [
                "fis",
                &verb,
                "--id",
                "EXP7",
                "--region",
                "us-east-1",
                "--output",
                "json",
            ];
            assert_eq!(words, expected, "{profile}: each word stands apart");
        }
        assert_eq!(
            scene.sent("stop-experiment", "--id"),
            ["EXP7"],
            "{profile}: the plane's log holds the stage's calls"
        );
    }
}

/// A signal stored during the last call of the reading that returns no experiment raises behind that
/// reading, in the reading's last wait: the watch returns the interruption with no failure of lost
/// telemetry and no stop, and a second watch of that episode, with the record armed again, refuses
/// before any call and records nothing. The control arm, the same lost readings with no signal,
/// records the loss and stops.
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
        let (watched, again) = scene.staged(&mut fis, STARTED, |episode, stage, _| {
            let mut record = Record::new(store);
            record.arm();
            let watched = episode.watch(stage, &Disk, &mut record);
            let watched = Watched::of(marks.clone(), episode, watched);
            let (calls, section) = (stage.fis.log.len(), episode.section().clone());
            let mut record = Record::new(store);
            record.arm();
            let again = signalled.then(|| episode.watch(stage, &Disk, &mut record));
            let unchanged = stage.fis.log.len() == calls && *episode.section() == section;
            (watched, again.map(|again| (again, unchanged)))
        });
        if let Some((again, unchanged)) = again {
            assert!(matches!(again, Err(Failure::Refused(_))), "{again:?}");
            assert!(
                unchanged,
                "the refused watch makes no call and records nothing"
            );
        }
        if signalled {
            let interrupted = Err(Failure::Interrupted(Interrupted(Signal::Terminate)));
            assert_eq!(watched.watched, interrupted);
            assert_eq!(watched.get("first_failure"), Some(&Value::Null));
            assert_eq!(watched.get("abort"), Some(&Value::Null));
            assert_eq!(fis.calls().iter().filter(|call| *call == GET).count(), 3);
            assert!(!fis.calls().contains(&STOP.to_owned()));
        } else {
            assert_eq!(watched.watched, Ok(()));
            assert_eq!(watched.outcome().2, "the experiment's telemetry was lost");
            assert_eq!(watched.text("abort"), "issued");
        }
    }
}

/// A stop the case proves under the fault whose stop the watch never sees through keeps its
/// `stop_under_fault`: the experiment then outlives the terminal window, is `HALTED` and asked to
/// stop again, and the credit stands beside that failure.
#[test]
fn a_proven_stop_that_is_never_seen_through_keeps_its_credit() {
    let accepted = || Some(value(STARTED));
    let arms = [
        ("both refused", vec![], "refused"),
        ("accepted, then lost", vec![accepted(), None], "refused"),
        ("accepted twice", vec![accepted(), accepted()], "issued"),
    ];
    for (name, stop_replies, last) in arms {
        let mut scene = Scene::new("watch-unseen-stop", "fis-family-stop");
        scene.profile_set("duration_seconds", "10");
        let plan = Plan {
            stop_refused: true,
            stop_replies,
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
            ("INCONCLUSIVE", "HALTED"),
            "{name}"
        );
        assert_eq!(reason, "the experiment outlived its duration", "{name}");
        assert!(
            watched.get("stop_under_fault").is_some(),
            "{name}: the credit stands"
        );
        assert_eq!(
            fis.sent("stop-experiment", "--id"),
            ["EXP1", "EXP1"],
            "{name}"
        );
        assert_eq!(watched.text("abort"), last, "{name}: the second reply");
        assert!(!watched.terminal && watched.unconfirmed(), "{name}");
        let stops = fis.log_times(STOP);
        let between = fis.log_times(GET);
        let between = between
            .iter()
            .filter(|at| stops[0] < **at && **at < stops[1]);
        assert!(
            between.count() >= 2,
            "{name}: the wait behind the first stop read the experiment unended"
        );
    }
}

/// The start request's reading the run takes on the scene's clock, which the cases below put a
/// stop event's reading against.
const REQUESTED: u64 = 1_000_061_000_000;

/// The run's deadline of a `fis-read-latency` scene, in seconds on the clock.
const RUN_DEADLINE: f64 = 1491.0;

/// A stop the case proves counts under the fault only where its reading stands below the start
/// request's reading plus the ten-second duration and a fresh reading shows the fault action
/// running: a reading one nanosecond under that bound is credited and stops the experiment, a reading
/// at it or past it is not, and a fresh reading whose action has completed while the experiment
/// still runs is not, beside the same arrangement with the action still running, which is. Each arm
/// runs under a whole duration and under the same duration written as a float.
#[test]
fn a_stop_counts_as_proven_under_the_fault_only_below_the_lift_and_with_the_action_running() {
    let arms: [(&str, Option<i64>, f64, bool); 5] = [
        ("under the bound", Some(-1), 0.0, true),
        ("at the bound", Some(0), 0.0, false),
        ("past the bound", Some(1), 0.0, false),
        ("the action completed", None, 0.0, false),
        ("the action running", None, 2.0, true),
    ];
    let durations = |offset: Option<i64>| {
        let mut durations = vec![("10", 10_000_000_000_u64), ("10.0", 10_000_000_000)];
        if offset.is_some() {
            durations.push(("10.25", 10_250_000_000));
        }
        durations
    };
    for ((name, offset, action_lag, credited), (duration, nanos)) in
        arms.into_iter().flat_map(|arm| {
            durations(arm.1)
                .into_iter()
                .map(move |duration| (arm, duration))
        })
    {
        let reading = offset.map(|offset| {
            (REQUESTED + nanos)
                .checked_add_signed(offset)
                .expect("a reading near the lift")
        });
        let name = format!("{name} under {duration}");
        let mut scene = Scene::new("watch-proven", "fis-family-stop");
        scene.profile_set("duration_seconds", duration);
        let plan = match reading {
            Some(_) => Plan::default(),
            None => Plan {
                run_seconds: Some(1.0),
                terminal_lag_seconds: 2.0,
                action_lag_seconds: action_lag,
                ..Plan::default()
            },
        };
        let lane = LanePlan {
            observe: vec!["timeout", "stop"],
            after_started_seconds: vec![("stop", 1.5)],
            readings: reading.map(|at| vec![("stop", at)]).unwrap_or_default(),
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let marks = (scene.mark("started"), scene.mark("ended"));
        let watched = scene.staged(&mut fis, STARTED, |episode, stage, record| {
            assert_eq!(episode.requested_ns(), Some(REQUESTED), "the run's reading");
            let watched = episode.watch(stage, &Disk, record);
            Watched::of(marks, episode, watched)
        });
        assert_eq!(watched.watched, Ok(()), "{name}");
        assert!(
            scene
                .events()
                .iter()
                .any(|event| matches!(event, Value::Object(fields)
                if fields.get("name") == Some(&string("stop")))),
            "{name}: the case's stop stands in the log"
        );
        let stops = fis.sent("stop-experiment", "--id");
        if credited {
            assert!(watched.get("stop_under_fault").is_some(), "{name}");
            assert_eq!(stops, ["EXP1"], "{name}");
            assert_eq!(watched.text("abort"), "stopped", "{name}");
        } else {
            assert!(watched.get("stop_under_fault").is_none(), "{name}");
            assert!(stops.is_empty(), "{name}: {stops:?}");
            assert_eq!(watched.get("abort"), Some(&Value::Null), "{name}");
            assert_eq!(watched.outcome().1, "COMPLETED", "{name}");
        }
    }
}

#[test]
fn a_stop_event_whose_monotonic_ns_is_no_number_ends_the_watch() {
    let below = Value::Integer((REQUESTED + 10_000_000_000 - 1).into());
    for raw in [Value::Null, string("1000061000000"), below] {
        let credited = matches!(raw, Value::Integer(_));
        let mut scene = Scene::new("watch-stop-reading", "fis-family-stop");
        scene.profile_set("duration_seconds", "10");
        let lane = LanePlan {
            observe: vec!["timeout", "stop"],
            after_started_seconds: vec![("stop", 1.5)],
            raw_readings: vec![("stop", raw.clone())],
            ..LanePlan::default()
        };
        let mut fis = scene.fis(Plan::default(), lane);
        let watched = scene.watch(&mut fis);
        let stops = fis.sent("stop-experiment", "--id");
        if credited {
            assert_eq!(watched.watched, Ok(()), "{raw:?}");
            assert!(watched.get("stop_under_fault").is_some(), "{raw:?}");
            assert_eq!(stops, ["EXP1"], "{raw:?}");
        } else {
            let unreadable =
                Failure::Unreadable("the case's stop event holds no number monotonic_ns".into());
            assert_eq!(watched.watched, Err(unreadable), "{raw:?}");
            assert!(watched.get("stop_under_fault").is_none(), "{raw:?}");
            assert!(stops.is_empty(), "{raw:?}: {stops:?}");
        }
    }
}

/// A case that ends inside the first-timeout window, with no timeout observed, halts the watch and
/// stops the experiment at the next turn, well before the window's end; the control arm keeps the
/// case running and the stop waits for the window's end.
#[test]
fn a_case_that_ends_before_its_timeout_halts_the_watch() {
    for ends in [true, false] {
        let mut scene = Scene::new("watch-case-ends", "fis-read-latency");
        let handle = scene.case();
        if ends {
            handle.end_at(crate::fis_support::episode::T0 + 0.5, 1);
        }
        let plan = Plan {
            run_seconds: Some(100.0),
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
            ("INCONCLUSIVE", "HALTED"),
            "{ends}"
        );
        assert!(
            reason.contains("without an observed timeout"),
            "{ends}: {reason}"
        );
        let first = fis.log_times(GET)[0];
        let stop = fis.log_times(STOP)[0];
        let after = (stop - first) as f64 / 1e9;
        if ends {
            assert!(after < 1.0, "the stop followed the case's end: {after} s");
        } else {
            assert!(
                after >= 1.9,
                "the stop waited for the window's end: {after} s"
            );
        }
    }
}

#[test]
fn a_failed_look_at_the_case_ends_the_watch_with_its_error_and_no_stop() {
    for lost in [true, false] {
        let mut scene = Scene::new("watch-case-lost", "fis-read-latency");
        let handle = scene.case();
        let at = crate::fis_support::episode::T0 + 0.5;
        if lost {
            handle.lose_at(at);
        } else {
            handle.end_at(at, 1);
        }
        let plan = Plan {
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let lane = LanePlan {
            observe: vec!["restored"],
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        let (_, status, reason) = watched.outcome();
        let looks = handle.failed_looks();
        if lost {
            let Err(Failure::System(error)) = &watched.watched else {
                panic!("the look's error ends the watch: {:?}", watched.watched);
            };
            assert_eq!(error.errno(), Some(libc::ECHILD));
            let [look] = looks.as_slice() else {
                panic!("one failed look ends the watch: {looks:?}");
            };
            let gets = fis.log_times(GET);
            assert!(
                !gets.is_empty() && gets.iter().all(|at| at <= look),
                "no reading follows the failed look at {look}: {gets:?}"
            );
            assert!(fis.log_times(STATUS).is_empty(), "{:?}", fis.calls());
            assert!(fis.log_times(STOP).is_empty(), "{:?}", fis.calls());
            assert_ne!(status, "HALTED", "{:?}", watched.section);
            assert_eq!(reason, "", "no failure is recorded");
            assert!(
                watched.get("abort") == Some(&Value::Null),
                "{:?}",
                watched.section
            );
        } else {
            assert!(watched.watched.is_ok(), "{:?}", watched.watched);
            assert!(looks.is_empty(), "the control's looks succeed: {looks:?}");
            assert_eq!(fis.log_times(STOP).len(), 1, "{:?}", fis.calls());
            assert_eq!(status, "HALTED");
            assert!(reason.contains("without an observed timeout"), "{reason}");
        }
    }
}

/// The terminal window ends with the run: the clock stands 2.5 s before the run's deadline as the
/// watch begins, so the terminal window of 3 s opens cut at the run's deadline, every reading comes
/// at or before it, and the experiment outlives the window, where an uncut window would lose its
/// readings past the run's deadline as the controller's loss.
#[test]
fn the_terminal_window_ends_with_the_run_deadline() {
    let mut scene = Scene::new("watch-terminal-run", "fis-read-latency");
    let plan = Plan {
        run_seconds: Some(10_000.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let marks = (scene.mark("started"), scene.mark("ended"));
    let watched = scene.staged(&mut fis, STARTED, |episode, stage, record| {
        assert_eq!(episode.deadlines().run(), Some(RUN_DEADLINE));
        let target = crate::fis_support::clock::nanoseconds(RUN_DEADLINE - 2.5);
        let quiet = kestrike_tools::host_stop::Delivered::new();
        let left = std::time::Duration::from_nanos(target - stage.plane.clock.now());
        stage
            .plane
            .clock
            .pass(&mut Record::new(&quiet), left)
            .expect("an unarmed pass raises nothing");
        let watched = episode.watch(stage, &Disk, record);
        Watched::of(marks, episode, watched)
    });
    assert!(
        watched.get("first_timeout").is_some(),
        "{:?}",
        watched.section
    );
    let (_, status, reason) = watched.outcome();
    assert_eq!(status, "HALTED");
    assert_eq!(reason, "the experiment outlived its duration");
    let deadline = crate::fis_support::clock::nanoseconds(RUN_DEADLINE);
    let gets = fis.log_times(GET);
    assert!(
        gets.len() > 3,
        "the terminal window read the experiment: {gets:?}"
    );
    assert!(gets.iter().all(|at| *at <= deadline), "{gets:?}");
    assert!(
        fis.log_times(STOP).is_empty(),
        "the run's deadline leaves the stop no time"
    );
    assert_eq!(watched.text("abort"), "refused");
    assert!(watched.unconfirmed(), "the end stays unconfirmed");
    assert!(!watched.terminal, "the experiment was not seen ended");
}

/// A reading lost as the terminal window ends closes the window: the experiment outlived its duration
/// (`HALTED`) and is stopped. The control arm loses the readings well inside the window, which is the
/// controller's loss of the final state (`CONTROLLER_LOST`).
#[test]
fn a_reading_lost_at_the_terminal_window_s_end_is_the_window_s_end() {
    let arms = [
        (true, "HALTED", "the experiment outlived its duration"),
        (
            false,
            "CONTROLLER_LOST",
            "the experiment's final state was lost",
        ),
    ];
    for (duration, (late, status, reason)) in ["1", "1.0"]
        .into_iter()
        .flat_map(|duration| arms.map(|arm| (duration, arm)))
    {
        let mut scene = Scene::new("watch-lost-end", "fis-read-latency");
        scene.profile_set("duration_seconds", duration);
        let plan = Plan {
            run_seconds: Some(100.0),
            lost: Some(Lost::BehindTimeout { late }),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let watched = scene.watch(&mut fis);
        let (_, got_status, got_reason) = watched.outcome();
        let arm = format!("{duration} {late}");
        assert!(
            watched.get("first_timeout").is_some(),
            "{arm}: the terminal window opened: {:?}",
            watched.section
        );
        let calls = fis.calls();
        let stop = calls.iter().position(|call| call == STOP);
        assert!(
            fis.first_lost
                .zip(stop)
                .is_some_and(|(lost, stop)| lost < stop),
            "{arm}: a reading of the terminal window was lost before the stop: {calls:?}"
        );
        assert_eq!(got_status, status, "{arm}: {:?}", watched.section);
        assert_eq!(got_reason, reason, "{arm}");
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{arm}");
    }
}

/// An episode is watched once: a second watch of an episode the first watch ended refuses before
/// any call and changes nothing.
#[test]
fn a_second_watch_of_one_episode_is_refused() {
    let mut scene = Scene::new("watch-twice", "fis-read-latency");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let (first, second, before, after, calls) =
        scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let first = episode.watch(stage, &Disk, record);
            let before = episode.section().clone();
            let calls = stage.fis.log.len();
            let second = episode.watch(stage, &Disk, record);
            let calls = (calls, stage.fis.log.len());
            (first, second, before, episode.section().clone(), calls)
        });
    assert_eq!(first, Ok(()));
    assert!(matches!(second, Err(Failure::Refused(_))), "{second:?}");
    assert_eq!(before, after, "the refused watch records nothing");
    assert_eq!(calls.0, calls.1, "the refused watch makes no call");
}

#[test]
fn a_watch_behind_a_stop_or_an_observed_end_is_refused() {
    let refused = Plan {
        stop_refused: true,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let ended = Plan {
        gets: vec![("completed", "completed")],
        ..Plan::default()
    };
    let arms = [
        ("nothing before", Plan::default(), None),
        ("an interrupted stop", Plan::default(), Some("stop")),
        ("a refused stop", refused, Some("stop")),
        ("an observed end", ended, Some("await")),
    ];
    for (name, plan, before) in arms {
        let mut scene = Scene::new("watch-behind-stop", "fis-read-latency");
        let mut fis = scene.fis(plan, LanePlan::default());
        let store = delivered();
        if name == "an interrupted stop" {
            fis.signal = Some(("stop-experiment", 1, store));
        }
        let (first, watched, unchanged, late) =
            scene.staged(&mut fis, STARTED, |episode, stage, record| {
                let mut armed = Record::new(store);
                armed.arm();
                let first = match before {
                    Some("stop") => Some(episode.stop(stage, &mut armed).map(|end| end.is_some())),
                    Some(_) => Some(
                        episode
                            .await_end(stage, &mut armed)
                            .map(|end| end.is_some()),
                    ),
                    None => None,
                };
                let section = episode.section().clone();
                let calls = stage.fis.log.len();
                let watched = episode.watch(stage, &Disk, record);
                let unchanged = *episode.section() == section && stage.fis.log.len() == calls;
                let restored = episode.restored(stage, record);
                let unconfirmed = episode.section().get("fault_end_unconfirmed").cloned();
                (
                    first,
                    watched,
                    unchanged,
                    (restored, unconfirmed, stage.fis.log.len() == calls),
                )
            });
        match name {
            "nothing before" => {
                assert_eq!(watched, Ok(()), "{name}");
                assert!(!unchanged, "{name}: the watch reads and records");
                continue;
            }
            "an interrupted stop" => assert_eq!(
                first,
                Some(Err(Failure::Interrupted(Interrupted(Signal::Terminate)))),
                "{name}"
            ),
            "a refused stop" => {
                assert_eq!(first, Some(Ok(false)), "{name}");
                let (restored, unconfirmed, quiet) = &late;
                assert!(matches!(restored, Err(Failure::Refused(_))), "{restored:?}");
                assert_eq!(
                    *unconfirmed,
                    Some(Value::Bool(true)),
                    "the end stays unconfirmed"
                );
                assert!(*quiet, "the refused restoration makes no call");
            }
            _ => assert_eq!(first, Some(Ok(true)), "{name}"),
        }
        assert!(
            matches!(watched, Err(Failure::Refused(_))),
            "{name}: {watched:?}"
        );
        assert!(
            unchanged,
            "{name}: the refused watch makes no call and no edit"
        );
    }
}

/// A signal stored during a reading or a call that answered raises at the phase's read of the
/// record behind it, before anything is recorded from the answer: the binding's `unbound_targets`
/// from a mutated first reading, the `abort` from a stop, the `volume_status` from an impaired listing, and
/// the end's status and window from a terminal reading. Each control arm stores no signal and records
/// that member.
#[test]
fn a_signal_stored_during_an_answered_call_records_nothing_from_its_answer() {
    let other = || value(r#"["arn:aws:ec2:us-east-1:111122223333:volume/vol-0other"]"#);
    let run = ("running", "running");
    let arms: [(&str, Plan, LanePlan, (&str, usize)); 4] = [
        (
            "the binding",
            Plan {
                mutated: vec![("resourceArns", other())],
                run_seconds: Some(100.0),
                ..Plan::default()
            },
            LanePlan::default(),
            ("get-experiment", 1),
        ),
        (
            "the stop",
            Plan {
                run_seconds: Some(100.0),
                ..Plan::default()
            },
            LanePlan {
                observe: vec!["restored"],
                ..LanePlan::default()
            },
            ("stop-experiment", 1),
        ),
        (
            "the listing",
            Plan {
                volume_status: "impaired",
                ..Plan::default()
            },
            LanePlan::default(),
            ("describe-volume-status", 1),
        ),
        (
            "the end",
            Plan {
                gets: vec![run, run, ("completed", "completed")],
                ..Plan::default()
            },
            LanePlan::default(),
            ("get-experiment", 3),
        ),
    ];
    for (name, plan, lane, (verb, count)) in arms {
        for signalled in [true, false] {
            let mut scene = Scene::new("watch-signal-answered", "fis-read-latency");
            let mut fis = scene.fis(plan.clone(), lane.clone());
            let store = delivered();
            if signalled {
                fis.signal = Some((verb, count, store));
            }
            let marks = (scene.mark("started"), scene.mark("ended"));
            let watched = scene.staged(&mut fis, STARTED, |episode, stage, _| {
                let mut record = Record::new(store);
                record.arm();
                let watched = episode.watch(stage, &Disk, &mut record);
                Watched::of(marks, episode, watched)
            });
            let interrupted = Err(Failure::Interrupted(Interrupted(Signal::Terminate)));
            assert_eq!(
                watched.watched == interrupted,
                signalled,
                "{name} {signalled}"
            );
            let window = watched.get("effect_window").cloned();
            let recorded = match name {
                "the binding" => watched.get("unbound_targets").is_some(),
                "the stop" => watched.get("abort") != Some(&Value::Null),
                "the listing" => watched.get("volume_status").is_some(),
                _ => {
                    watched.get("status") == Some(&string("COMPLETED"))
                        || matches!(window, Some(Value::Object(fields)) if fields.get("start_time").is_some())
                }
            };
            assert_eq!(
                recorded, !signalled,
                "{name} {signalled}: {:?}",
                watched.section
            );
        }
    }
}

/// A stop reads its reply by its truth: under a contract that names a stop alarm, an empty object
/// answered by an accepted stop records `refused`, which the experiment's `stopped` end leaves as it
/// is, where the control arm's reply naming the experiment records `issued`, made `stopped` at that
/// end. A second stop of the episode that observed that end refuses before any call and changes
/// nothing.
#[test]
fn a_falsy_stop_reply_is_refused_and_a_stop_behind_the_end_is_refused() {
    let replies = [
        ("{}", "refused"),
        ("false", "refused"),
        ("[]", "refused"),
        ("true", "stopped"),
        (STARTED, "stopped"),
        (r#"{"experiment": {"id": "EXP9"}}"#, "stopped"),
        (r#"{"accepted": true}"#, "stopped"),
    ];
    for (reply, abort) in replies {
        let mut scene = Scene::new("stop-reply", "fis-read-latency");
        scene.contract = alarmed(scene.contract.clone());
        let plan = Plan {
            stop_raw: Some(value(reply)),
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let (ended, again, terminal, restoration, unchanged) =
            scene.staged(&mut fis, STARTED, |episode, stage, record| {
                let ended = episode.stop(stage, record);
                let (calls, section) = (stage.fis.log.len(), episode.section().clone());
                let again = episode.stop(stage, record);
                let unchanged = stage.fis.log.len() == calls && *episode.section() == section;
                let abort = episode.section().get("abort").cloned();
                (
                    ended.map(|ended| (ended.is_some(), abort)),
                    again,
                    episode.terminal(),
                    episode.restoration(),
                    unchanged,
                )
            });
        assert_eq!(ended, Ok((true, Some(string(abort)))), "{reply}");
        assert!(terminal, "{reply}");
        assert_eq!(restoration, Some(true), "{reply}");
        assert!(matches!(again, Err(Failure::Refused(_))), "{again:?}");
        assert!(unchanged, "{reply}: the refused stop makes no call");
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{reply}");
    }
}

/// Whether the case's lane logged an observation `name`.
fn observed(events: &[Value], name: &str) -> bool {
    events.iter().any(
        |event| matches!(event, Value::Object(fields) if fields.get("name") == Some(&string(name))),
    )
}

/// A timeout the case appends behind the fault-start mark in the same turn as the experiment's end
/// is the first timeout: the reading that first finds it in the log is terminal, so the terminal
/// branch records it, ends the window behind its ordinal and writes both marks with no stop, while a
/// timeout from before the mark counts for nothing. The control arm appends no timeout behind the
/// mark: the experiment ended before the case observed one.
#[test]
fn a_timeout_found_at_the_terminal_reading_is_the_first_timeout() {
    for behind in [true, false] {
        let mut scene = Scene::new("watch-timeout-at-end", "fis-read-latency");
        let plan = Plan {
            gets: vec![("running", "running"), ("completed", "completed")],
            ..Plan::default()
        };
        let lane = LanePlan {
            pre_observe: vec!["timeout"],
            observe: if behind {
                vec!["timeout", "restored"]
            } else {
                vec!["restored"]
            },
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        assert_eq!(watched.watched, Ok(()), "{behind}");
        assert!(!fis.calls().contains(&STOP.to_owned()), "{behind}: no stop");
        let (verdict, status, reason) = watched.outcome();
        if behind {
            assert_eq!((verdict.as_str(), status.as_str()), ("HELD", "COMPLETED"));
            let timeout = watched.get("first_timeout").expect("the first timeout");
            let ordinal = crate::fis_support::member(timeout, &["ordinal"]).clone();
            let window = watched.get("effect_window").expect("the window");
            let start = crate::fis_support::member(window, &["start_ordinal"]).clone();
            assert!(
                matches!((&ordinal, &start), (Value::Integer(at), Value::Integer(mark)) if at > mark)
            );
            assert_eq!(
                crate::fis_support::member(window, &["end_after_ordinal"]),
                &ordinal
            );
            let logged = scene.events().into_iter().find(|event| {
                let field = |key: &str| match event {
                    Value::Object(fields) => fields.get(key).cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                field("name") == string("timeout")
                    && field("role") == string("owner")
                    && matches!((field("ordinal"), &start), (Value::Integer(at), Value::Integer(mark)) if at > *mark)
            });
            assert_eq!(
                Some(timeout),
                logged.as_ref(),
                "the lane's own timeout behind the mark"
            );
            assert!(watched.started.is_some() && watched.ended.is_some());
        } else {
            assert_eq!(
                (verdict.as_str(), status.as_str(), reason.as_str()),
                (
                    "INCONCLUSIVE",
                    "COMPLETED",
                    "the experiment ended completed before the case observed a timeout"
                )
            );
            assert!(watched.get("first_timeout").is_none());
            assert!(watched.ended.is_none(), "no fault-end mark");
        }
    }
}

/// A running experiment whose fault action is still pending writes no fault-start mark and takes no
/// timeout, although the case logged one in the window: the window passes and the experiment is
/// stopped. The control arm's action runs, so the mark is written and the timeout behind it is the
/// first timeout.
#[test]
fn a_pending_fault_action_gets_no_fault_start_mark() {
    for action in ["pending", "running"] {
        let mut scene = Scene::new("watch-pending", "fis-read-latency");
        let plan = Plan {
            gets: vec![("running", action)],
            ..Plan::default()
        };
        let lane = LanePlan {
            observe: vec!["timeout"],
            observe_on_started: true,
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        assert!(
            observed(&scene.events(), "timeout"),
            "{action}: the case logged a timeout"
        );
        if action == "pending" {
            assert!(watched.started.is_none(), "no fault-start mark");
            assert!(watched.get("effect_window").is_none());
            assert!(watched.get("first_timeout").is_none());
            let (_, status, reason) = watched.outcome();
            assert_eq!(
                (status.as_str(), reason.as_str()),
                ("HALTED", "the experiment ran without an observed timeout")
            );
            assert!(fis.calls().contains(&STOP.to_owned()));
        } else {
            assert!(watched.started.is_some(), "the fault-start mark");
            assert!(
                watched.get("first_timeout").is_some(),
                "{:?}",
                watched.section
            );
        }
    }
}

/// A case's `stop` at or before its first timeout earns no credit, whether it stands in the log
/// before the run or between the fault-start mark and the timeout: the terminal window searches past
/// the first timeout alone, so the watch records the timeout, sends no stop and records no
/// `stop_under_fault`, and the experiment completes.
#[test]
fn a_stop_at_or_before_the_first_timeout_earns_no_credit() {
    let arms = [
        ("before the run", vec!["stop"], vec!["timeout"]),
        ("before the timeout", Vec::new(), vec!["stop", "timeout"]),
    ];
    for (name, pre_observe, observe) in arms {
        let mut scene = Scene::new("watch-early-stop", "fis-family-stop");
        scene.profile_set("duration_seconds", "10");
        let lane = LanePlan {
            pre_observe,
            observe,
            seconds: 1.0,
            ..LanePlan::default()
        };
        let mut fis = scene.fis(Plan::default(), lane);
        let watched = scene.watch(&mut fis);
        assert_eq!(watched.watched, Ok(()), "{name}");
        assert!(observed(&scene.events(), "stop"), "{name}");
        assert!(watched.get("first_timeout").is_some(), "{name}");
        assert!(watched.get("stop_under_fault").is_none(), "{name}");
        assert!(!fis.calls().contains(&STOP.to_owned()), "{name}: no stop");
        assert_eq!(watched.outcome().1, "COMPLETED", "{name}");
    }
}

/// An episode whose run acknowledged no experiment refuses a watch, a stop and a wait for the end,
/// each before any call.
#[test]
fn an_episode_with_no_acknowledged_start_refuses_each_phase() {
    let mut scene = Scene::new("watch-unstarted", "fis-read-latency");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let (watched, stopped, awaited) = scene.with_episode(|episode, plane, record| {
        let episode = episode.expect("the episode is built");
        let mut stage = Stage {
            plane,
            fis: &mut fis,
        };
        (
            episode.watch(&mut stage, &Disk, record),
            episode.stop(&mut stage, record),
            episode.await_end(&mut stage, record),
        )
    });
    assert!(matches!(watched, Err(Failure::Refused(_))), "{watched:?}");
    assert!(matches!(stopped, Err(Failure::Refused(_))), "{stopped:?}");
    assert!(matches!(awaited, Err(Failure::Refused(_))), "{awaited:?}");
    assert!(fis.log.is_empty(), "no call: {:?}", fis.calls());
}

/// The fresh reading alone decides the last condition of a proven stop: the ordinary reading of the
/// terminal window shows the action running with the case's stop below the lift, and only the fresh
/// reading behind it differs. Where its action has completed, no credit and no stop follow, and the
/// experiment completes; the control arm's fresh reading shows the action running, so the stop is
/// credited and sent behind that reading.
#[test]
fn a_proven_stop_takes_its_action_from_the_fresh_reading() {
    let run = ("running", "running");
    for fresh in ["completed", "running"] {
        let mut scene = Scene::new("watch-fresh", "fis-family-stop");
        scene.profile_set("duration_seconds", "10");
        let plan = Plan {
            gets: vec![
                run,
                run,
                run,
                ("running", fresh),
                ("completed", "completed"),
            ],
            ..Plan::default()
        };
        let lane = LanePlan {
            observe: vec!["timeout", "stop"],
            seconds: 0.0,
            ..LanePlan::default()
        };
        let mut fis = scene.fis(plan, lane);
        let watched = scene.watch(&mut fis);
        assert_eq!(watched.watched, Ok(()), "{fresh}");
        let calls = fis.calls();
        let gets: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| *call == GET)
            .map(|(at, _)| at)
            .collect();
        assert!(
            gets.len() >= 4,
            "{fresh}: the fresh reading was taken: {calls:?}"
        );
        let stops = fis.sent("stop-experiment", "--id");
        if fresh == "completed" {
            assert!(stops.is_empty(), "{fresh}: {stops:?}");
            assert!(watched.get("stop_under_fault").is_none());
            assert_eq!(watched.outcome().1, "COMPLETED");
        } else {
            assert_eq!(stops, ["EXP1"]);
            assert!(
                last(&calls, STOP) > gets[3],
                "the stop follows the fresh reading"
            );
            let events = scene.events();
            let stop = &events[position(&events, "stop")];
            assert_eq!(
                watched.get("stop_under_fault"),
                Some(crate::fis_support::member(stop, &["ordinal"]))
            );
        }
    }
}

/// Under a contract that names no stop alarm, a refused stop is recorded `stopped` once the
/// experiment ends `stopped`, whatever ended it: here FIS refuses the controller's stop and another
/// party's stop ends the experiment a second later, and the episode still records the controller's
/// own stop. The control arm's contract names a stop alarm, so the refused stop stays `refused`.
#[test]
fn a_refused_stop_takes_an_outside_stop_as_its_own_without_stop_alarms() {
    for (alarms, abort) in [(false, "stopped"), (true, "refused")] {
        let mut scene = Scene::new("stop-outside", "fis-read-latency");
        if alarms {
            scene.contract = alarmed(scene.contract.clone());
        }
        let plan = Plan {
            stop_refused: true,
            alarm_at_seconds: Some(1.0),
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let (ended, section) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let ended = episode.stop(stage, record).map(|ended| ended.is_some());
            (ended, episode.section().clone())
        });
        assert_eq!(ended, Ok(true), "{alarms}: the wait saw the end");
        assert_eq!(section.get("abort"), Some(&string(abort)), "{alarms}");
    }
}

#[test]
fn a_refused_stop_whose_experiment_completes_stays_refused() {
    for (end, abort) in [("completed", "refused"), ("stopped", "stopped")] {
        let mut scene = Scene::new("stop-refused-completes", "fis-read-latency");
        let plan = Plan {
            stop_refused: true,
            gets: vec![(end, "completed")],
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let (ended, section) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let ended = episode.stop(stage, record).map(|ended| ended.is_some());
            (ended, episode.section().clone())
        });
        assert_eq!(ended, Ok(true), "{end}: the wait saw the end");
        assert_eq!(section.get("abort"), Some(&string(abort)), "{end}");
    }
}

#[test]
fn a_stop_of_an_id_no_argument_can_carry_makes_no_call_and_records_refused() {
    for (acknowledged, carried) in [
        (r#"{"experiment": {"id": "EXP\ud800"}}"#, false),
        (STARTED, true),
    ] {
        let mut scene = Scene::new("stop-uncarried", "fis-read-latency");
        let plan = Plan {
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let (ended, section, calls) =
            scene.staged(&mut fis, acknowledged, |episode, stage, record| {
                let calls = stage.fis.log.len();
                let ended = episode.stop(stage, record).map(|ended| ended.is_some());
                (
                    ended,
                    episode.section().clone(),
                    stage.fis.log.len() - calls,
                )
            });
        if carried {
            assert_eq!(ended, Ok(true), "the control's wait sees the stop's end");
            assert!(calls > 0, "the control's stop reaches the seam");
            assert_eq!(section.get("abort"), Some(&string("stopped")));
        } else {
            assert_eq!(ended, Ok(false), "the wait reads nothing");
            assert_eq!(calls, 0, "no stop and no reading reach the seam");
            assert_eq!(section.get("abort"), Some(&string("refused")));
            assert_eq!(
                section.get("fault_end_unconfirmed"),
                Some(&Value::Bool(true))
            );
        }
    }
}

#[test]
fn a_second_stop_whose_reply_is_lost_overwrites_an_issued_abort() {
    for (second, abort) in [(None, "refused"), (Some(value(STARTED)), "issued")] {
        let mut scene = Scene::new("stop-twice", "fis-read-latency");
        let plan = Plan {
            run_seconds: Some(100.0),
            stop_replies: vec![Some(value(STARTED)), second],
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let (first, again, aborts) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let first = episode.stop(stage, record).map(|ended| ended.is_some());
            let issued = episode.section().get("abort").cloned();
            let (calls, section) = (stage.fis.log.len(), episode.section().clone());
            assert!(
                !episode.terminal(),
                "{abort}: the issued stop observed no end"
            );
            let restored = episode.restored(stage, record);
            assert!(matches!(restored, Err(Failure::Refused(_))), "{restored:?}");
            assert_eq!(
                stage.fis.log.len(),
                calls,
                "{abort}: the refusal makes no call"
            );
            assert_eq!(episode.restoration(), None, "{abort}: no result is kept");
            assert_eq!(*episode.section(), section, "{abort}: the section stands");
            let again = episode.stop(stage, record).map(|ended| ended.is_some());
            let after = episode.section().get("abort").cloned();
            (first, again, (issued, after))
        });
        assert_eq!(first, Ok(false), "the first stop's wait sees no end");
        assert_eq!(again, Ok(false), "the second stop's wait sees no end");
        assert_eq!(aborts.0, Some(string("issued")));
        assert_eq!(aborts.1, Some(string(abort)), "{abort}");
        let stop = request(&["fis", "stop-experiment", "--id", "EXP1"]);
        let stops: Vec<&Vec<std::ffi::OsString>> = fis
            .log
            .iter()
            .filter(|words| words[1] == "stop-experiment")
            .collect();
        assert_eq!(stops, [&stop, &stop], "{abort}: each stop's whole words");
        let calls = fis.calls();
        let behind = calls.iter().rev().take_while(|call| *call != STOP);
        let readings = behind.filter(|call| *call == GET).count();
        assert!(
            readings > 1,
            "{abort}: the second stop's wait reads the experiment through its window: {calls:?}"
        );
        assert!(
            last(&calls, GET) > last(&calls, STOP),
            "{abort}: a reading of the experiment follows the second stop: {calls:?}"
        );
    }
}

#[test]
fn a_watch_behind_a_late_start_s_stop_is_refused() {
    for late_first in [true, false] {
        let mut scene = Scene::new("watch-late-start", "fis-read-latency");
        let mut fis = scene.fis(Plan::default(), LanePlan::default());
        let mark = scene.mark("started");
        let (bound, watched, calls, window) =
            scene.staged(&mut fis, STARTED, |episode, stage, record| {
                let Some(Value::String(token)) = episode.section().get("start_token").cloned()
                else {
                    panic!("the section holds the start's token: {:?}", episode.section());
                };
                let token = token.to_str().expect("UTF-8");
                let listing = [value(&format!(
                    r#"{{"id": "EXP1", "state": {{"status": "running"}}, "tags": {{"request": "{token}"}}}}"#
                ))];
                let bind = |episode: &mut kestrike_tools::fis_controller::Episode<'_, _>,
                                stage: &mut Stage<'_>,
                                record: &mut Record<'_>| {
                    episode.late_start(stage, record, &listing)
                };
                let early = late_first.then(|| bind(episode, stage, record));
                let before = stage.fis.log.len();
                let watched = episode.watch(stage, &Disk, record);
                let calls = stage.fis.log.len() - before;
                let window = episode.section().get("effect_window").cloned();
                let bound = early.unwrap_or_else(|| bind(episode, stage, record));
                (bound, watched, calls, window)
            });
        assert_eq!(bound, Ok(Some("EXP1".into())), "{late_first}");
        assert_eq!(
            fis.sent("stop-experiment", "--id"),
            ["EXP1"],
            "{late_first}"
        );
        if late_first {
            let guard = "the episode's experiment has already been watched";
            assert_eq!(watched, Err(Failure::Refused(guard.into())));
            assert_eq!(calls, 0, "no call follows the stop: {:?}", fis.calls());
            assert_eq!(fis.calls().last().map(String::as_str), Some(STOP));
            assert!(!mark.exists(), "no fault-start mark is written");
            assert_eq!(window, None, "no effect window is recorded");
        } else {
            assert_eq!(watched, Ok(()));
            assert!(calls > 0, "the control's watch reads the experiment");
            assert!(mark.exists(), "the control's watch writes the mark");
            assert!(window.is_some(), "the control's watch records the window");
        }
    }
}
