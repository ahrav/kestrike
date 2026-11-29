//! The cases of the volumes' restoration behind an experiment's end, over the stage of
//! [`crate::fis_support::fis`]: the poll's window and its one result an episode, the row it needs for
//! each target, the status it records, and the fault-end mark it writes behind a confirmed
//! restoration alone.

use std::time::Duration;

use kestrike_tools::fis_controller::{Deadlines, Failure, now};
use kestrike_tools::host_stop::{Delivered, Disk, Interrupted, Record, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::delivered;
use crate::fis_support::episode::{STARTED, Scene};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::value;

const STATUS: &str = "ec2 describe-volume-status";

fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn impaired() -> Value {
    Value::Array(vec![string("impaired")])
}

/// A plan whose first reading of the experiment reports it `completed`, so a wait sees its end.
fn ended() -> Plan {
    Plan {
        gets: vec![("completed", "completed")],
        ..Plan::default()
    }
}

/// The case reads at normal latency once the fault-end mark appears, so the mark follows the volume's
/// restoration: every status sample comes before the mark, the mark follows the fourth sample that
/// reads `ok`, and a volume that stays impaired gets no mark.
#[test]
fn a_volume_status_that_lags_the_experiment_is_polled_to_ok_before_the_fault_end_mark() {
    let mut scene = Scene::new("restore-lags", "fis-read-latency");
    let mut fis = scene.fis(
        Plan {
            impaired_samples: 3,
            ..Plan::default()
        },
        LanePlan::default(),
    );
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.outcome().0, "HELD", "{:?}", watched.section);
    assert_eq!(
        fis.ended_at_samples, [false; 4],
        "every sample came before the mark"
    );
    let window = watched.get("effect_window").expect("the window stands");
    assert!(crate::fis_support::member(window, &["end_ordinal"]) != &Value::Null);
    assert!(
        watched.ended.is_some(),
        "the fault-end mark followed the fourth sample"
    );
    assert_eq!(
        watched.get("volume_status"),
        Some(&Value::Array(vec![string("ok")])),
        "the last answered listing is recorded"
    );
    let mut scene = Scene::new("restore-impaired", "fis-read-latency");
    let mut fis = scene.fis(
        Plan {
            volume_status: "impaired",
            ..Plan::default()
        },
        LanePlan::default(),
    );
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.outcome().0, "INCONCLUSIVE");
    let Some(Value::Object(window)) = watched.get("effect_window") else {
        panic!("the window stands: {:?}", watched.section);
    };
    assert!(
        window.get("end_ordinal").is_none(),
        "an impaired volume gets no fault-end mark"
    );
    assert!(watched.ended.is_none());
    assert!(watched.unconfirmed());
    assert_eq!(watched.get("volume_status"), Some(&impaired()));
}

/// A proven stop confirms the restoration once the experiment ended, and the restoration of the
/// same terminal experiment takes that result in place of a second window: every status sample of
/// the episode falls inside one effect window, a later call makes none, and an impaired volume stays
/// unconfirmed.
#[test]
fn a_proven_stop_polls_the_restoration_once() {
    let mut scene = Scene::new("restore-once", "fis-family-stop");
    scene.profile_set("duration_seconds", "10");
    let plan = Plan {
        volume_status: "impaired",
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: vec!["timeout", "stop"],
        seconds: 1.0,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let marks = (scene.mark("started"), scene.mark("ended"));
    let (watched, again, samples) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
        let watched = episode.watch(stage, &Disk, record);
        let samples: Vec<u64> = stage.fis.log_times(STATUS);
        let again = episode.restored(stage, record);
        (
            crate::fis_support::fis::Watched::of(marks, episode, watched),
            again,
            samples,
        )
    });
    assert_eq!(watched.text("abort"), "stopped", "{:?}", watched.section);
    assert!(
        watched.get("stop_under_fault").is_some(),
        "the stop was proven under the fault"
    );
    assert!(watched.unconfirmed());
    assert_eq!(
        again,
        Ok(false),
        "the later caller takes the recorded result"
    );
    assert_eq!(
        fis.log_times(STATUS),
        samples,
        "the later call makes no call"
    );
    let (first, last) = (samples[0], samples[samples.len() - 1]);
    assert!(
        samples.len() > 1 && last - first <= 2_000_000_000,
        "one window: {samples:?}"
    );
}

/// A `get-experiment` or `describe-volume-status` reply of another shape reads as a sample that did
/// not answer: one malformed reading is retried within its window and the episode holds, and
/// readings that stay malformed lose the telemetry. A status reply of another shape is polled to the
/// window's end and records its empty statuses; a row keyed by a list fails the poll as a step's
/// failure, with the result unset and the fault's end unconfirmed. What cleanup records for that
/// failure is cleanup's to assert.
#[test]
fn a_malformed_telemetry_sample_reads_as_unanswered_and_cleanup_still_settles() {
    let mut scene = Scene::new("restore-malformed", "fis-read-latency");
    let plan = Plan {
        raw_first_gets: 1,
        get_raw: value("[1]"),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.outcome().0, "HELD", "{:?}", watched.section);

    let mut scene = Scene::new("restore-unhashable", "fis-read-latency");
    let unhashable = value(
        r#"{"VolumeStatuses": [{"VolumeId": ["vol-0123456789abcdef0"], "VolumeStatus": {"Status": "ok"}}]}"#,
    );
    let plan = Plan {
        status_raw: Some(Some(unhashable)),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let watched = scene.watch(&mut fis);
    assert!(
        matches!(&watched.watched, Err(Failure::Unreadable(reason)) if reason.to_string().contains("VolumeId")),
        "{:?}",
        watched.watched
    );
    assert_eq!(watched.restoration, None, "the poll's result stays unset");
    assert!(watched.unconfirmed());
    assert!(watched.get("volume_status").is_none());
    assert!(watched.ended.is_none());

    for (name, plan, reason, statuses) in [
        (
            "every experiment sample",
            Plan {
                raw_first_gets: 1000,
                get_raw: value("[1]"),
                ..Plan::default()
            },
            "telemetry was lost",
            None,
        ),
        (
            "the volume status",
            Plan {
                status_raw: Some(Some(value("[1]"))),
                ..Plan::default()
            },
            "not restored",
            Some(Value::Array(Vec::new())),
        ),
    ] {
        let mut scene = Scene::new("restore-malformed-row", "fis-read-latency");
        let mut fis = scene.fis(plan, LanePlan::default());
        let watched = scene.watch(&mut fis);
        let (verdict, _, got) = watched.outcome();
        assert_eq!(verdict, "INCONCLUSIVE", "{name}");
        assert!(got.contains(reason), "{name}: {got}");
        assert!(watched.unconfirmed(), "{name}");
        assert_eq!(watched.get("volume_status").cloned(), statuses, "{name}");
        if name == "every experiment sample" {
            assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{name}");
            assert_eq!(watched.text("abort"), "issued", "{name}");
        }
    }
}

/// The restoration poll confirms the fault's end on a status reply with one `ok` row named by each
/// target: a reply of any other content or shape, polled to the window's end, leaves the fault's end
/// unconfirmed and fails the episode.
#[test]
fn restoration_needs_one_ok_row_named_by_each_target() {
    let row = |name: &str, status: &str| {
        format!(r#"{{"VolumeId": "{name}", "VolumeStatus": {{"Status": "{status}"}}}}"#)
    };
    let target = "vol-0123456789abcdef0";
    let replies = [
        (
            "the target reads ok",
            Some(format!(r#"{{"VolumeStatuses": [{}]}}"#, row(target, "ok"))),
            true,
        ),
        (
            "the target reads impaired",
            Some(format!(
                r#"{{"VolumeStatuses": [{}]}}"#,
                row(target, "impaired")
            )),
            false,
        ),
        (
            "another volume reads ok",
            Some(format!(
                r#"{{"VolumeStatuses": [{}]}}"#,
                row("vol-other", "ok")
            )),
            false,
        ),
        (
            "no row",
            Some(r#"{"VolumeStatuses": []}"#.to_owned()),
            false,
        ),
        (
            "the target's row beside another volume's",
            Some(format!(
                r#"{{"VolumeStatuses": [{}, {}]}}"#,
                row(target, "ok"),
                row("vol-other", "ok")
            )),
            false,
        ),
        (
            "two rows for the target",
            Some(format!(
                r#"{{"VolumeStatuses": [{0}, {0}]}}"#,
                row(target, "ok")
            )),
            false,
        ),
        (
            "a row without its status",
            Some(format!(
                r#"{{"VolumeStatuses": [{{"VolumeId": "{target}"}}]}}"#
            )),
            false,
        ),
        (
            "a status in a string",
            Some(format!(
                r#"{{"VolumeStatuses": [{{"VolumeId": "{target}", "VolumeStatus": "ok"}}]}}"#
            )),
            false,
        ),
        (
            "a status in a list",
            Some(format!(
                r#"{{"VolumeStatuses": [{{"VolumeId": "{target}", "VolumeStatus": ["ok"]}}]}}"#
            )),
            false,
        ),
        (
            "a row that is no object",
            Some(r#"{"VolumeStatuses": ["ok"]}"#.to_owned()),
            false,
        ),
        (
            "rows in an object",
            Some(format!(r#"{{"VolumeStatuses": {{"{target}": "ok"}}}}"#)),
            false,
        ),
        (
            "a reply that is no object",
            Some(format!("[{}]", row(target, "ok"))),
            false,
        ),
        ("no reply", None, false),
    ];
    for (name, reply, restored) in replies {
        let statuses = poll_once(&[target], reply.as_deref(), restored, name);
        assert_eq!(statuses.is_some(), reply.is_some(), "{name}");
    }
    let a = target;
    let pair =
        |first: &str, second: &str| Some(format!(r#"{{"VolumeStatuses": [{first}, {second}]}}"#));
    let twice = [
        (
            "both rows read ok",
            pair(&row(a, "ok"), &row(a, "ok")),
            true,
        ),
        (
            "the last row reads impaired",
            pair(&row(a, "ok"), &row(a, "impaired")),
            false,
        ),
        (
            "one row for two entries",
            Some(format!(r#"{{"VolumeStatuses": [{}]}}"#, row(a, "ok"))),
            false,
        ),
        (
            "the target's row beside another volume's",
            pair(&row(a, "ok"), &row("vol-other", "ok")),
            false,
        ),
    ];
    for (name, reply, restored) in twice {
        poll_once(&[a, a], reply.as_deref(), restored, name);
    }
    let conflicting = pair(&row(a, "impaired"), &row(a, "ok"));
    let recorded = poll_once(
        &[a, a],
        conflicting.as_deref(),
        true,
        "a contract that names one target twice",
    );
    assert_eq!(recorded, Some(Value::Array(vec![string("ok")])));
    let keyed = |first: &str, second: &str| {
        format!(
            r#"{{"VolumeStatuses": [{{"VolumeId": {first}, "VolumeStatus": {{"Status": "ok"}}}}, {{"VolumeId": {second}, "VolumeStatus": {{"Status": "impaired"}}}}]}}"#
        )
    };
    let collapsed = [
        (
            "1 beside true",
            keyed("1", "true"),
            vec![string("impaired")],
        ),
        ("1 beside 1.0", keyed("1", "1.0"), vec![string("impaired")]),
        (
            "the target twice",
            keyed(&format!(r#""{target}""#), &format!(r#""{target}""#)),
            vec![string("impaired")],
        ),
        (
            "null twice",
            keyed("null", "null"),
            vec![string("impaired")],
        ),
        (
            "1 beside a string 1",
            keyed("1", r#""1""#),
            vec![string("ok"), string("impaired")],
        ),
    ];
    for (name, reply, statuses) in collapsed {
        let recorded = poll_once(&[target], Some(&reply), false, name);
        assert_eq!(recorded, Some(Value::Array(statuses)), "{name}");
    }
}

/// Polls the restoration once on an episode of `volumes` whose every status reply is `reply`, none
/// for a call that gives no reply, asserts its result and its record, and returns the recorded
/// `volume_status`.
fn poll_once(volumes: &[&str], reply: Option<&str>, restored: bool, name: &str) -> Option<Value> {
    let mut scene = Scene::new("restore-rows", "fis-read-latency");
    if let Value::Object(contract) = &mut scene.contract {
        let listed = volumes.iter().map(|volume| string(volume)).collect();
        contract.insert("volumes", Value::Array(listed));
    }
    let plan = Plan {
        status_raw: Some(reply.map(value)),
        ..ended()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let (got, kept, section) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
        let end = episode.await_end(stage, record);
        assert!(
            matches!(end, Ok(Some(_))),
            "{name}: the end is seen: {end:?}"
        );
        let got = episode.restored(stage, record);
        (got, episode.restoration(), episode.section().clone())
    });
    assert_eq!(got, Ok(restored), "{name}");
    assert_eq!(kept, Some(restored), "{name}");
    let unconfirmed = section.get("fault_end_unconfirmed").cloned();
    assert_eq!(
        unconfirmed,
        (!restored).then_some(Value::Bool(true)),
        "{name}"
    );
    let failure = section.get("first_failure").cloned();
    let expected = if restored {
        Value::Null
    } else {
        string("the volume's I/O was not restored")
    };
    assert_eq!(failure, Some(expected), "{name}");
    let mut request = vec!["ec2", "describe-volume-status", "--volume-ids"];
    request.extend(volumes);
    request.extend(["--region", "us-east-1", "--output", "json"]);
    let request: Vec<String> = request.into_iter().map(str::to_owned).collect();
    assert!(
        fis.log
            .iter()
            .any(|words| words[1] == "describe-volume-status"),
        "{name}: the poll made a call"
    );
    for words in fis
        .log
        .iter()
        .filter(|words| words[1] == "describe-volume-status")
    {
        let words: Vec<String> = words
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(words, request, "{name}");
    }
    section.get("volume_status").cloned()
}

/// An aborted experiment that FIS reports ended while the volume stays impaired leaves the fault's
/// end unconfirmed, so the campaign starts no later profile against the unrestored volume: the first
/// profile's episode of the self-test's campaign, watched alone.
#[test]
fn a_stop_confirms_the_fault_s_end_only_once_the_volume_is_restored() {
    let mut scene = Scene::new("restore-stop", "fis-read-latency");
    let plan = Plan {
        run_seconds: Some(100.0),
        volume_status: "impaired",
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: vec!["restored"],
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.text("abort"), "stopped", "{:?}", watched.section);
    assert!(watched.unconfirmed());
    assert_eq!(watched.get("volume_status"), Some(&impaired()));
}

/// An experiment that ends failed, or whose action failed, may still be lifting a partial fault: the
/// restoration is polled on each path through the watch and the restoration that ends an injected
/// experiment failed, an impaired volume leaves the fault's end unconfirmed, and a restored one
/// confirms it. Each path is the first profile's episode of the self-test's campaign.
#[test]
fn a_failed_or_partial_fault_still_confirms_the_volume_s_restoration() {
    let restored_only = || LanePlan {
        observe: vec!["restored"],
        ..LanePlan::default()
    };
    let paths: [(&str, Plan, LanePlan); 5] = [
        (
            "partial before the timeout",
            Plan {
                partial: true,
                ..Plan::default()
            },
            LanePlan::default(),
        ),
        (
            "failed before the timeout",
            Plan {
                final_status: "failed",
                ..Plan::default()
            },
            restored_only(),
        ),
        (
            "ended failed",
            Plan {
                final_status: "failed",
                ..Plan::default()
            },
            LanePlan::default(),
        ),
        (
            "partial after the timeout",
            Plan {
                partial_on_terminal: true,
                ..Plan::default()
            },
            LanePlan::default(),
        ),
        (
            "ended cancelled",
            Plan {
                final_status: "cancelled",
                ..Plan::default()
            },
            LanePlan::default(),
        ),
    ];
    let expected = [
        (
            "INVALID",
            "FAILED_TO_INJECT",
            "the fault injected partially",
        ),
        (
            "INCONCLUSIVE",
            "FAILED_TO_INJECT",
            "the experiment failed to inject",
        ),
        (
            "INCONCLUSIVE",
            "FAILED_TO_INJECT",
            "the experiment ended failed",
        ),
        (
            "INVALID",
            "FAILED_TO_INJECT",
            "the fault injected partially",
        ),
        ("INCONCLUSIVE", "HALTED", "the experiment ended cancelled"),
    ];
    for ((name, plan, lane), outcome) in paths.into_iter().zip(expected) {
        for status in ["impaired", "ok"] {
            let mut scene = Scene::new("restore-failed", "fis-read-latency");
            let plan = Plan {
                volume_status: status,
                ..plan.clone()
            };
            let mut fis = scene.fis(plan, lane.clone());
            let watched = scene.watch(&mut fis);
            assert_eq!(watched.watched, Ok(()), "{name} {status}");
            let (verdict, held, reason) = watched.outcome();
            assert_eq!(
                (verdict.as_str(), held.as_str(), reason.as_str()),
                outcome,
                "{name} {status}"
            );
            assert!(
                fis.calls().contains(&STATUS.to_owned()),
                "{name} {status}: polled"
            );
            let reported = Value::Array(vec![string(status)]);
            assert_eq!(
                watched.get("volume_status"),
                Some(&reported),
                "{name} {status}"
            );
            assert_eq!(
                watched.unconfirmed(),
                status == "impaired",
                "{name} {status}"
            );
            assert_eq!(watched.restoration, Some(status == "ok"), "{name} {status}");
            assert!(
                watched.ended.is_none(),
                "{name} {status}: no fault-end mark"
            );
            let marked = scene.events().iter().any(|event| {
                matches!(event, Value::Object(fields) if fields.get("kind") == Some(&string("fault-end")))
            });
            assert!(!marked, "{name} {status}: no fault-end event");
            if let Some(Value::Object(window)) = watched.get("effect_window") {
                assert!(window.get("end_ordinal").is_none(), "{name} {status}");
            }
        }
    }
}

/// A lost reading is retried and the episode holds; a refused stop is recorded with the experiment
/// polled behind it, since the stop may have been accepted, and the fault's end stays unconfirmed
/// with no terminal state seen; a stop FIS accepted whose reply was lost is seen through to the
/// stopped state and the restored volume, which the contract's lack of stop alarms makes the
/// controller's own stop.
#[test]
fn a_transient_telemetry_error_retries_and_a_refused_stop_is_recorded() {
    let mut scene = Scene::new("restore-flaky", "fis-read-latency");
    let mut fis = scene.fis(
        Plan {
            lost_first_gets: 1,
            ..Plan::default()
        },
        LanePlan::default(),
    );
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.outcome().0, "HELD", "{:?}", watched.section);

    let restored_only = || LanePlan {
        observe: vec!["restored"],
        ..LanePlan::default()
    };
    let mut scene = Scene::new("restore-refused", "fis-read-latency");
    let plan = Plan {
        stop_refused: true,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, restored_only());
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.text("abort"), "refused");
    assert!(
        watched.unconfirmed(),
        "a refused stop with no terminal state seen"
    );
    let calls = fis.calls();
    let stop = calls
        .iter()
        .position(|call| call == "fis stop-experiment")
        .expect("a stop");
    assert!(
        calls[stop..].contains(&"fis get-experiment".to_owned()),
        "polled behind the refusal"
    );

    let mut scene = Scene::new("restore-stop-lost", "fis-read-latency");
    let plan = Plan {
        stop_lost: true,
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, restored_only());
    let watched = scene.watch(&mut fis);
    assert_eq!(watched.text("abort"), "stopped");
    assert!(watched.get("fault_end_unconfirmed").is_none());
}

/// A phase's window is cut at the run's deadline: a restoration poll that starts with 0.3 s of the
/// run left ends with the run, inside its own 2 s window, with the fault's end unconfirmed; with no
/// run deadline a window is its own length.
#[test]
fn a_phase_window_ends_with_the_run_deadline() {
    let mut scene = Scene::new("restore-run-deadline", "fis-read-latency");
    let plan = Plan {
        status_raw: Some(None),
        ..ended()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let (got, begun, ended, deadline, unconfirmed) =
        scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let deadline = episode.deadlines().run().expect("the run set its deadline");
            let left = deadline - now(&stage.plane.clock).expect("the clock reads");
            let quiet = Delivered::new();
            let mut unarmed = Record::new(&quiet);
            let skip = Duration::from_secs_f64(left - 0.3);
            stage
                .plane
                .clock
                .pass(&mut unarmed, skip)
                .expect("the time passes");
            let begun = now(&stage.plane.clock).expect("the clock reads");
            let end = episode.await_end(stage, record);
            assert!(matches!(end, Ok(Some(_))), "the end is seen: {end:?}");
            let got = episode.restoration();
            let ended = now(&stage.plane.clock).expect("the clock reads");
            let unconfirmed = episode.section().get("fault_end_unconfirmed").cloned();
            (got, begun, ended, deadline, unconfirmed)
        });
    assert_eq!(got, Some(false));
    assert!(
        ended - begun < 1.0,
        "the poll ended with the run: {begun} to {ended}"
    );
    assert!(
        ended <= deadline + 0.01,
        "{ended} against the run's {deadline}"
    );
    assert_eq!(unconfirmed, Some(Value::Bool(true)));
    assert!(fis.calls().contains(&STATUS.to_owned()), "the poll ran");
    let clock = crate::fis_support::clock::Clock::at(10.0);
    clock.step(Duration::from_millis(1));
    let rules = Deadlines::new(0.05, 10.0).expect("the rules admit the seconds");
    let window = rules.window(&clock, 5.0).expect("the clock reads");
    assert!(window - now(&clock).expect("the clock reads") > 4.0);
}

/// A signal stored during the restoration poll's describe that returns no reply raises in place of
/// the poll's record: the poll returns the interruption, with no status and no failure of that place
/// recorded and its result unset. The control arm, the same poll with no signal, records the failure.
#[test]
fn a_signal_stored_during_the_restoration_s_describe_records_no_failure_of_it() {
    for signalled in [true, false] {
        let mut scene = Scene::new("restore-signal", "fis-read-latency");
        let plan = Plan {
            status_raw: Some(None),
            ..ended()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let store = delivered();
        if signalled {
            fis.signal = Some(("describe-volume-status", 1, store));
        }
        let (got, section, restoration) = scene.staged(&mut fis, STARTED, |episode, stage, _| {
            let mut record = Record::new(store);
            record.arm();
            let got = episode
                .await_end(stage, &mut record)
                .map(|end| end.is_some());
            (got, episode.section().clone(), episode.restoration())
        });
        if signalled {
            assert_eq!(
                got,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
            assert_eq!(section.get("first_failure"), Some(&Value::Null));
            assert_eq!(restoration, None);
            assert_eq!(
                fis.log_times(STATUS).len(),
                1,
                "the poll ended at its first call"
            );
        } else {
            assert_eq!(got, Ok(true));
            assert_eq!(restoration, Some(false));
            let failure = section.get("first_failure");
            assert_eq!(failure, Some(&string("the volume's I/O was not restored")));
        }
        assert!(section.get("volume_status").is_none());
        assert_eq!(
            section.get("fault_end_unconfirmed"),
            Some(&Value::Bool(true))
        );
    }
}

/// Before the episode observes the experiment's end, `restored` returns `Failure::Refused` and
/// preserves both the FIS call log and the episode's section; the watch's restoration behind the end
/// polls and writes the fault-end mark. The control arm calls behind the watch's end and gets the
/// kept result from the record.
#[test]
fn a_restoration_before_the_end_is_refused_and_kept_behind_it() {
    let mut scene = Scene::new("restore-early", "fis-read-latency");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let marks = (scene.mark("started"), scene.mark("ended"));
    let (early, unchanged, polled, watched, again, behind) =
        scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let section = episode.section().clone();
            let calls = stage.fis.log.len();
            let early = episode.restored(stage, record);
            let unchanged = *episode.section() == section && stage.fis.log.len() == calls;
            let before = stage.fis.log_times(STATUS).len();
            let watched = episode.watch(stage, &Disk, record);
            let polled = stage.fis.log_times(STATUS).len() - before;
            let watched = crate::fis_support::fis::Watched::of(marks, episode, watched);
            let before = stage.fis.log_times(STATUS).len();
            let again = episode.restored(stage, record);
            let behind = stage.fis.log_times(STATUS).len() - before;
            (early, unchanged, polled, watched, again, behind)
        });
    assert!(matches!(early, Err(Failure::Refused(_))), "{early:?}");
    assert!(unchanged, "the refusal makes no call and no edit");
    assert_eq!(watched.watched, Ok(()));
    assert!(polled > 0, "the restoration behind the end polled");
    assert!(watched.ended.is_some(), "{:?}", watched.section);
    assert_eq!(watched.restoration, Some(true));
    assert_eq!(again, Ok(true));
    assert_eq!(behind, 0, "the kept result makes no call");
}
