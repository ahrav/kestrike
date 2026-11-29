//! The cases of the binding of a watched experiment to the template the controller created, over
//! the stage of [`crate::fis_support::fis`]: the first full observation binds it, whichever read takes
//! it, and an experiment that differs is stopped, qualifies nothing and keeps the fault's end
//! unconfirmed.

use kestrike_tools::fis_controller::Failure;
use kestrike_tools::host_stop::{Disk, Interrupted, Record, Signal};
use kestrike_tools::json::Value;

use crate::fis_support::delivered;
use crate::fis_support::episode::{STARTED, Scene};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::value;

const OTHER: &str = "arn:aws:ec2:us-east-1:111122223333:volume/vol-0other";

/// The `Volumes` target group of the base contract's template, as JSON text with `extra` members.
fn own(extra: &str) -> String {
    format!(
        r#"{{"resourceType": "aws:ec2:ebs-volume", "resourceArns": ["arn:aws:ec2:us-east-1:111122223333:volume/vol-0123456789abcdef0"], "selectionMode": "ALL"{extra}}}"#
    )
}

/// Another principal updated the template between its creation and the start, so the experiment FIS
/// runs is not the one the controller created: the first observation binds it, and one with another
/// action, other or extra parameters, other targets, another selection mode, a target filter, an
/// extra target group, another role or other stop conditions is `INVALID` and stopped, with no
/// fault-start mark and its end unconfirmed. Its targets are recorded, an empty list where it names
/// none. An experiment whose first observations are lost is bound by the stop's first full reading,
/// and the controller's own template binds.
#[test]
fn an_experiment_that_differs_from_the_controller_s_template_is_invalid_and_stopped() {
    let instances = r#"{"resourceType": "aws:ec2:instance", "resourceArns": ["arn:aws:ec2:us-east-1:111122223333:instance/i-1"], "selectionMode": "ALL"}"#;
    let mutations: Vec<(&str, Vec<(&'static str, Value)>)> = vec![
        (
            "action",
            vec![("actionId", value(r#""aws:ebs:pause-volume-io""#))],
        ),
        (
            "parameters",
            vec![("parameters", value(r#"{"duration": "PT600S"}"#))],
        ),
        (
            "extra parameter",
            vec![(
                "parameters",
                value(r#"{"availabilityZoneIdentifier": "use1-az1"}"#),
            )],
        ),
        (
            "targets",
            vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
        ),
        (
            "selection mode",
            vec![(
                "targets",
                value(&format!(
                    r#"{{"Volumes": {}}}"#,
                    own("").replace("ALL", "PERCENT(5)")
                )),
            )],
        ),
        (
            "target filter",
            vec![(
                "targets",
                value(&format!(
                    r#"{{"Volumes": {}}}"#,
                    own(r#", "filters": [{"path": "State", "values": ["in-use"]}]"#)
                )),
            )],
        ),
        (
            "extra target group",
            vec![(
                "targets",
                value(&format!(
                    r#"{{"Volumes": {}, "Instances": {instances}}}"#,
                    own("")
                )),
            )],
        ),
        (
            "role",
            vec![("roleArn", value(r#""arn:aws:iam::1:role/other""#))],
        ),
        (
            "stop conditions",
            vec![(
                "stopConditions",
                value(r#"[{"source": "aws:cloudwatch:alarm", "value": "x"}]"#),
            )],
        ),
        ("unlisted targets", vec![("resourceArns", value("[]"))]),
    ];
    for (name, mutated) in mutations {
        let mut scene = Scene::new("binding-mutated", "fis-read-latency");
        let plan = Plan {
            mutated,
            run_seconds: Some(100.0),
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let watched = scene.watch(&mut fis);
        let (verdict, status, reason) = watched.outcome();
        assert_eq!(
            (verdict.as_str(), status.as_str()),
            ("INVALID", "HALTED"),
            "{name}"
        );
        assert!(
            reason.contains("differs from the template"),
            "{name}: {reason}"
        );
        assert_eq!(watched.text("abort"), "stopped", "{name}");
        assert!(
            watched.get("effect_window").is_none(),
            "{name}: no fault start for a foreign experiment"
        );
        assert!(watched.started.is_none(), "{name}");
        assert!(
            watched.unconfirmed(),
            "{name}: its targets may be other volumes"
        );
        assert!(scene.marker().exists(), "{name}: the custody marker stays");
        assert!(watched.binding_checked, "{name}");
        let targets = watched
            .get("unbound_targets")
            .expect("the targets are recorded");
        match name {
            "targets" => assert_eq!(targets, &value(&format!(r#"["{OTHER}"]"#)), "{name}"),
            "unlisted targets" => assert_eq!(targets, &Value::Array(Vec::new()), "{name}"),
            _ => {}
        }
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{name}");
    }

    let mut scene = Scene::new("binding-lost-first", "fis-read-latency");
    let plan = Plan {
        lost_first_gets: 3,
        run_seconds: Some(100.0),
        mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let watched = scene.watch(&mut fis);
    let (verdict, _, reason) = watched.outcome();
    assert_eq!(verdict, "INCONCLUSIVE");
    assert!(reason.contains("telemetry was lost"), "{reason}");
    assert_eq!(
        watched.get("unbound_targets"),
        Some(&value(&format!(r#"["{OTHER}"]"#)))
    );
    assert!(
        watched.unconfirmed(),
        "the stop's reading found the experiment unbound"
    );
    assert!(watched.binding_checked);

    let mut scene = Scene::new("binding-own", "fis-read-latency");
    let mut fis = scene.fis(Plan::default(), LanePlan::default());
    let watched = scene.watch(&mut fis);
    assert_eq!(
        watched.outcome().0,
        "HELD",
        "the controller's own template binds"
    );
    assert!(watched.get("unbound_targets").is_none());
}

/// A first observation whose fields the binding cannot read counts as a mismatch: the experiment is
/// `INVALID` and stopped, and its end stays unconfirmed with the marker kept although later readings
/// read well.
#[test]
fn an_unreadable_first_observation_leaves_the_experiment_unbound() {
    let malformed = value(
        r#"{"experiment": {"id": "EXP1", "state": {"status": "running"},
            "actions": {"fault": {"state": {"status": "running"}}}, "stopConditions": 5}}"#,
    );
    let mut scene = Scene::new("binding-unreadable", "fis-read-latency");
    let plan = Plan {
        raw_first_gets: 1,
        get_raw: malformed,
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let watched = scene.watch(&mut fis);
    let (verdict, _, reason) = watched.outcome();
    assert_eq!(verdict, "INVALID");
    assert!(reason.contains("differs from the template"), "{reason}");
    assert!(watched.get("unbound_targets").is_some());
    assert!(watched.unconfirmed());
    assert!(scene.marker().exists(), "the custody marker stays");
}

/// An unbound experiment's end stays unconfirmed past its watch: a later restoration call takes the
/// kept result with no call and leaves `fault_end_unconfirmed` and `unbound_targets` standing,
/// although the contract's volume read `ok`.
#[test]
fn a_restoration_call_behind_an_unbound_watch_keeps_the_end_unconfirmed() {
    let mut scene = Scene::new("binding-again", "fis-read-latency");
    let plan = Plan {
        mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let (watched, again, calls, section) =
        scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let watched = episode.watch(stage, &Disk, record);
            let calls = stage.fis.log.len();
            let again = episode.restored(stage, record);
            let calls = stage.fis.log.len() - calls;
            (watched, again, calls, episode.section().clone())
        });
    assert_eq!(watched, Ok(()));
    assert_eq!(again, Ok(true), "the contract's volume read ok");
    assert_eq!(calls, 0, "the kept result makes no call");
    assert_eq!(
        section.get("fault_end_unconfirmed"),
        Some(&Value::Bool(true))
    );
    assert!(section.get("unbound_targets").is_some());
}

#[test]
fn a_restoration_polled_again_behind_an_interrupted_unbound_watch_clears_the_unconfirmed_end() {
    let mut scene = Scene::new("binding-retry", "fis-read-latency");
    let plan = Plan {
        mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
        run_seconds: Some(100.0),
        ..Plan::default()
    };
    let mut fis = scene.fis(plan, LanePlan::default());
    let store = delivered();
    fis.signal = Some(("describe-volume-status", 1, store));
    let (watched, held, again, calls, section) =
        scene.staged(&mut fis, STARTED, |episode, stage, record| {
            let mut armed = Record::new(store);
            armed.arm();
            let watched = episode.watch(stage, &Disk, &mut armed);
            let held = (
                episode.terminal(),
                episode.restoration(),
                episode.section().get("fault_end_unconfirmed").cloned(),
            );
            let calls = stage.fis.log.len();
            let again = episode.restored(stage, record);
            let calls = stage.fis.log.len() - calls;
            (watched, held, again, calls, episode.section().clone())
        });
    assert_eq!(
        watched,
        Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert_eq!(held, (true, None, Some(Value::Bool(true))));
    assert_eq!(again, Ok(true), "the contract's volume read ok");
    assert!(calls > 0, "the restoration polls again");
    assert_eq!(
        section.get("fault_end_unconfirmed"),
        None,
        "the second poll clears the unbound experiment's unconfirmed end"
    );
    assert!(section.get("unbound_targets").is_some());
}

/// The binding comes before every state's branch: an experiment whose first reading already ended,
/// `completed` or `failed`, and that names other targets is `INVALID` and stopped, its targets
/// recorded and its end unconfirmed, although the contract's volume reads `ok`.
#[test]
fn an_unbound_experiment_seen_first_ended_is_stopped_and_unconfirmed() {
    for state in ["completed", "failed"] {
        let mut scene = Scene::new("binding-ended", "fis-read-latency");
        let plan = Plan {
            gets: vec![(state, "completed")],
            mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
            ..Plan::default()
        };
        let mut fis = scene.fis(plan, LanePlan::default());
        let watched = scene.watch(&mut fis);
        let (verdict, status, reason) = watched.outcome();
        assert_eq!(
            (verdict.as_str(), status.as_str(), reason.as_str()),
            (
                "INVALID",
                "HALTED",
                "the experiment differs from the template the controller created"
            ),
            "{state}"
        );
        assert_eq!(
            watched.get("unbound_targets"),
            Some(&value(&format!(r#"["{OTHER}"]"#))),
            "{state}"
        );
        assert_eq!(fis.sent("stop-experiment", "--id"), ["EXP1"], "{state}");
        assert!(watched.unconfirmed(), "{state}");
    }
}
