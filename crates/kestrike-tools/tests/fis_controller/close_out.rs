use std::fs;

use kestrike_tools::host_stop::Signal;
use kestrike_tools::json::Value;

use crate::fis_support::VOLUME;
use crate::fis_support::close_out::{Act, Closed, Tap, When, Writes, store};
use crate::fis_support::ending::Closing;
use crate::fis_support::episode::{Scene, volume};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::service::{Aws, Run};

const LATENCY: &str = "fis-read-latency";
const DESCRIBE: &str = "describe-volumes";
const CREATE: &str = "create-experiment-template";
const START: &str = "start-experiment";

fn refused_target() -> Aws {
    Aws {
        volumes: vec![volume(&[("Tags", "[]")])],
        ..Aws::default()
    }
}

fn first_failure(closed: &Closed) -> String {
    closed.text("first_failure")
}

#[test]
fn the_quarantine_marker_is_armed_before_the_start_and_lifted_by_a_confirmed_end() {
    let mut scene = Scene::new("close-armed", LATENCY);
    let marker = scene.marker();
    let taps = vec![
        Tap::on(CREATE, 1, When::Before, Act::Look(marker.clone())),
        Tap::on(START, 1, When::Before, Act::Look(marker.clone())),
    ];
    let closed = scene.closed_with(Run::default(), taps);
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (0, "HELD".to_owned()),
        "{closed:?}"
    );
    let token = closed.text("template_token");
    let [at_create, at_start] = closed.looked.as_slice() else {
        panic!("two looks at the marker: {:?}", closed.looked);
    };
    let at_create = at_create
        .as_deref()
        .expect("the marker stood at the creation");
    assert!(at_start.is_some(), "the marker stood at the start");
    assert!(
        at_create.contains(&format!("template tagged request={token}")),
        "{at_create}"
    );
    assert!(closed.marker.is_none(), "a confirmed end lifted the marker");
    assert!(closed.get("quarantine").is_none(), "{closed:?}");

    let mut scene = Scene::new("close-unknown", LATENCY);
    let aws = Aws {
        start: false,
        ..Aws::default()
    };
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert!(
        closed.marker_text().contains("after the episode"),
        "{closed:?}"
    );
}

#[test]
fn an_arming_that_fails_sends_no_start_and_discovers_none() {
    let mut scene = Scene::new("close-arming", LATENCY);
    let elsewhere = scene.path("elsewhere-marker");
    fs::write(&elsewhere, "kept").expect("the link's target is written");
    let plant = Act::Plant(scene.marker(), elsewhere.clone());
    let closed = scene.closed_with(
        Run::default(),
        vec![Tap::on(DESCRIBE, 2, When::Before, plant)],
    );
    assert_eq!(
        (closed.code(), closed.text("status")),
        (1, "CONTROLLER_LOST".to_owned()),
        "{closed:?}"
    );
    assert!(
        first_failure(&closed).contains("Too many levels of symbolic links"),
        "{closed:?}"
    );
    for call in [
        "fis create-experiment-template",
        "fis start-experiment",
        "fis list-experiments",
    ] {
        assert_eq!(closed.count(call), 0, "{call}: {:?}", closed.calls);
    }
    assert!(closed.get("start_unconfirmed").is_none());
    assert!(closed.get("quarantine").is_none(), "{closed:?}");
    assert!(
        fs::symlink_metadata(&closed.marker_path).is_err(),
        "the planted link is gone"
    );
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept");
}

#[test]
fn a_marker_that_cannot_be_lifted_keeps_the_host_quarantined_and_exits_held() {
    let mut scene = Scene::new("close-stays", LATENCY);
    fs::create_dir_all(scene.marker()).expect("a directory stands at the marker's name");
    let closed = scene.closed(Run {
        aws: refused_target(),
        ..Run::default()
    });
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert_eq!(closed.text("verdict"), "INVALID");
    assert!(closed.text("quarantine").contains(" stays: "), "{closed:?}");
    assert!(closed.marker_path.is_dir());
}

const ABANDON_REFUSED: &str = "No space left on device";

fn untagged() -> Vec<Value> {
    vec![volume(&[("Tags", "[]")])]
}

fn impaired() -> Plan {
    Plan {
        volume_status: "impaired",
        ..Plan::default()
    }
}

#[test]
fn a_cleanup_that_fails_partway_still_leaves_the_quarantine_marker_and_the_receipt() {
    let mut scene = Scene::new("close-partway", LATENCY);
    let mut writes = scene.writes(None);
    writes.refused_paths = vec![scene.mark("abandoned")];
    let closed = scene.closed_over(
        Run {
            plan: impaired(),
            ..Run::default()
        },
        vec![Tap::panic("get-experiment", 1)],
        &writes,
    );
    assert_eq!(
        closed.code(),
        4,
        "a live case after a failed cleanup: {closed:?}"
    );
    assert!(
        closed
            .text("custody_unknown")
            .contains("may still hold the devices")
    );
    assert_eq!(closed.text("status"), "CONTROLLER_LOST");
    assert!(
        closed.text("cleanup_failure").contains(ABANDON_REFUSED),
        "{closed:?}"
    );
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert!(closed.marker.is_some(), "the marker holds the host");
    assert_eq!(
        closed.written_text("cleanup_failure"),
        closed.text("cleanup_failure")
    );

    let mut scene = Scene::new("close-partway-case", LATENCY);
    let mut writes = scene.writes(None);
    writes.refused_paths = vec![scene.mark("abandoned")];
    let aws = Aws {
        volumes_later: Some((2, untagged())),
        ..Aws::default()
    };
    let closed = scene.closed_over(
        Run {
            aws,
            ..Run::default()
        },
        Vec::new(),
        &writes,
    );
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert!(closed.get("fault_end_unconfirmed").is_none(), "{closed:?}");
    let record = closed.marker_record();
    let custody = closed.marker_text();
    assert!(custody.contains("may still hold the devices"), "{custody}");
    assert!(!custody.contains("fault's end is unconfirmed"), "{custody}");
    let Value::Object(fields) = &record else {
        panic!("the marker is an object: {record:?}");
    };
    assert!(
        fields.get("durable").is_none(),
        "a case in doubt alone: {record:?}"
    );
    assert_eq!(crate::fis_support::member(&record, &["pgid"]), &Value::Null);

    let mut scene = Scene::new("close-partway-template", LATENCY);
    let aws = Aws {
        create_lost: 1000,
        ..Aws::default()
    };
    let closed = scene.closed_with(
        Run {
            aws,
            ..Run::default()
        },
        vec![Tap::panic("list-experiment-templates", 1)],
    );
    assert_ne!(closed.code(), 0, "{closed:?}");
    assert!(
        closed.flag("fault_end_unconfirmed"),
        "the template may remain: {closed:?}"
    );
    let tag = closed.text("template_token");
    assert_eq!(closed.text("template_unconfirmed"), tag);
    let custody = closed.marker_text();
    assert!(
        custody.contains(&format!("template tagged request={tag} may remain")),
        "{custody}"
    );
    assert_eq!(
        crate::fis_support::member(&closed.marker_record(), &["durable"]),
        &Value::Bool(true)
    );

    let mut scene = Scene::new("close-partway-gone", LATENCY);
    let aws = Aws {
        volumes_later: Some((3, untagged())),
        ..Aws::default()
    };
    let closed = scene.closed_with(
        Run {
            aws,
            ..Run::default()
        },
        vec![Tap::panic("list-experiments", 1)],
    );
    assert_ne!(closed.code(), 0, "{closed:?}");
    assert!(
        closed.text("cleanup_failure").starts_with("panic: "),
        "{closed:?}"
    );
    assert!(
        closed.get("fault_end_unconfirmed").is_none(),
        "the template was confirmed gone before the failure: {closed:?}"
    );
    assert!(closed.get("quarantine").is_none(), "{closed:?}");
    assert!(closed.marker.is_none(), "{closed:?}");
}

fn written_twice(label: &str, signals: Vec<(usize, Signal)>) -> (Closed, usize) {
    let mut scene = Scene::new(label, LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = signals;
    let closed = scene.closed_over(
        Run {
            signal: Some(("none", 0, delivered)),
            ..Run::default()
        },
        Vec::new(),
        &writes,
    );
    let count = writes.receipt_writes();
    (closed, count)
}

#[test]
fn a_signal_during_the_receipt_s_write_is_recorded_in_the_receipt() {
    let (closed, writes) = written_twice("close-receipt-signal", vec![(1, Signal::Terminate)]);
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(closed.written_text("verdict"), "INCONCLUSIVE");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller was interrupted by signal 15 during cleanup"
    );
    assert_eq!(writes, 2, "the receipt was written again after the signal");

    let (closed, writes) = written_twice("close-receipt-quiet", Vec::new());
    assert_eq!((closed.code(), writes), (0, 1), "{closed:?}");
    assert_eq!(closed.written_text("verdict"), "HELD");

    let (closed, writes) = written_twice(
        "close-receipt-two",
        vec![(1, Signal::Terminate), (2, Signal::Interrupt)],
    );
    assert_eq!((closed.code(), writes), (5, 3), "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller was interrupted by signal 15 during cleanup"
    );

    let (closed, writes) = written_twice(
        "close-receipt-same",
        vec![(1, Signal::Terminate), (2, Signal::Terminate)],
    );
    assert_eq!(
        (closed.code(), writes),
        (5, 2),
        "a signal of a number taken before ends the writes: {closed:?}"
    );
}

#[test]
fn a_receipt_that_cannot_be_written_is_inconclusive() {
    let mut scene = Scene::new("close-unsynced", LATENCY);
    let mut writes = scene.writes(None);
    writes.unsynced = vec![1];
    let closed = scene.closed_over(Run::default(), Vec::new(), &writes);
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (1, "INCONCLUSIVE".to_owned()),
        "{closed:?}"
    );
    assert!(
        first_failure(&closed).contains("could not be written"),
        "{closed:?}"
    );
    assert!(
        closed.receipt.is_none(),
        "the receipt whose durability failed is removed"
    );
    assert_eq!(writes.syncs_behind("refused"), 1, "the removal is synced");
    assert!(
        closed.err.starts_with("receipt unwritten: "),
        "{:?}",
        closed.err
    );
    assert!(!closed.err.contains("\nreceipt: "), "{:?}", closed.err);
}

#[test]
fn a_receipt_that_cannot_be_written_still_yields_the_held_exit() {
    let mut scene = Scene::new("close-refused", LATENCY);
    let mut writes = scene.writes(None);
    writes.refused = vec![1, 2, 3];
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ..Closing::of(&lane)
    };
    let closed = scene.closed_over(
        Run {
            closing: Some(closing),
            lane,
            ..Run::default()
        },
        Vec::new(),
        &writes,
    );
    assert!(closed.get("custody_unknown").is_some(), "{closed:?}");
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert!(closed.receipt.is_none());
    assert_eq!(writes.receipt_writes(), 1);
    assert_eq!(
        writes.syncs_behind("receipt 1"),
        0,
        "with no receipt at the path the removal fails and nothing is synced"
    );
}

fn unhashable() -> Option<Option<Value>> {
    let rows = format!(
        r#"{{"VolumeStatuses": [{{"VolumeId": ["{VOLUME}"], "VolumeStatus": {{"Status": "ok"}}}}]}}"#
    );
    Some(Some(crate::fis_support::value(&rows)))
}

fn unsealed(scene: &Scene) -> Closing {
    let lane = scene.lane_profile();
    let text = format!(
        r#"{{"envelope": {{"version": 1, "section": "hardware"}}, "hardware": {{"profile": "{lane}", "role": "owner", "episode": "e1", "credited": true, "first_failure": null, "cases": [{{"id": "case", "exit": 0, "summary": []}}]}}}}"#
    );
    Closing {
        receipt_text: Some(text),
        ..Closing::of(&LanePlan::default())
    }
}

fn handled(closed: &Closed, name: &str, class: &str) {
    assert_eq!(
        (
            closed.code(),
            closed.written_text("verdict"),
            closed.written_text("status")
        ),
        (1, "INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned()),
        "{name}: {closed:?}"
    );
    let written = closed.written();
    let failure = match written.get("cleanup_failure") {
        Some(Value::String(failure)) => failure.to_str().expect("UTF-8").to_owned(),
        _ => closed.written_text("first_failure"),
    };
    assert!(failure.contains(class), "{name}: {failure}");
}

#[test]
fn the_episode_handlers_record_a_malformed_reply_s_error_and_write_the_receipt() {
    let mut scene = Scene::new("close-handlers-run", LATENCY);
    let mut writes = scene.writes(None);
    writes.marker_refused = true;
    let closed = scene.closed_over(Run::default(), Vec::new(), &writes);
    handled(
        &closed,
        "the run",
        "OSError: [Errno 28] No space left on device",
    );
    assert!(closed.get("cleanup_failure").is_none(), "{closed:?}");
    assert!(
        closed.get("case_exit").is_some(),
        "cleanup ran its case's end, the step ahead of the template's"
    );
    assert!(closed.marker.is_none(), "{closed:?}");

    let mut scene = Scene::new("close-handlers-cleanup", LATENCY);
    let closing = unsealed(&scene);
    let closed = scene.closed_with(
        Run {
            closing: Some(closing),
            plan: impaired(),
            ..Run::default()
        },
        vec![Tap::panic("get-experiment", 1)],
    );
    handled(&closed, "the cleanup", "Unreadable");
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert!(closed.marker.is_some(), "the marker holds the host");
    assert!(
        closed.deleted.is_empty(),
        "cleanup ended ahead of the template's step"
    );

    for (name, aws) in [
        ("the reconciliation", Aws::default()),
        (
            "the reconciliation of a start with no experiment named",
            Aws {
                start_lost: 1000,
                listed_status: "completed",
                ..Aws::default()
            },
        ),
    ] {
        let mut scene = Scene::new("close-handlers-reconcile", LATENCY);
        let closed = scene.closed(Run {
            plan: Plan {
                status_raw: unhashable(),
                ..Plan::default()
            },
            aws,
            ..Run::default()
        });
        handled(&closed, name, "Unreadable");
        assert!(closed.flag("fault_end_unconfirmed"), "{name}: {closed:?}");
        assert!(closed.marker.is_some(), "{name}: the marker holds the host");
        assert_eq!(
            closed.deleted,
            ["EXT1"],
            "{name}: the template's step still ran"
        );
    }
}
