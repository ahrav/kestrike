use std::fs;

use kestrike_tools::fis_controller::{Failure, Stopped};
use kestrike_tools::host_stop::Signal;
use kestrike_tools::json::Value;

use crate::fis_support::close_out::{Act, Closed, Served, Tap, When, Writes};
use crate::fis_support::delivered as store;
use crate::fis_support::ending::Closing;
use crate::fis_support::episode::{Scene, volume};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::service::{Aws, Page, Run};
use crate::fis_support::{VOLUME, value};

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
    for call in [
        "fis create-experiment-template",
        "fis start-experiment",
        "fis list-experiments",
    ] {
        assert!(closed.count(call) > 0, "{call}: {:?}", closed.calls);
    }
    assert!(closed.marker.is_none(), "a confirmed end lifted the marker");
    assert!(closed.get("quarantine").is_none(), "{closed:?}");

    let mut scene = Scene::new("close-unknown", LATENCY);
    let aws = unstarted();
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert_eq!(closed.code(), 1, "{closed:?}");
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
        crate::fis_support::absent(&closed.marker_path),
        "the planted link is gone"
    );
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept");
}

#[test]
fn a_marker_that_cannot_be_lifted_keeps_the_host_quarantined_and_exits_held() {
    // The scratch directory's name holds a single quote, so each error's quoted path stands
    // between double quotes.
    let mut scene = Scene::new("close-stay's", LATENCY);
    fs::create_dir_all(scene.marker()).expect("a directory stands at the marker's name");
    let closed = scene.closed(Run {
        aws: refused_target(),
        ..Run::default()
    });
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert_eq!(closed.text("verdict"), "INVALID");
    assert_eq!(
        closed.text("quarantine"),
        scene.scratch.filled(
            "<d>/custody/fis-e1.json stays: [Errno 21] Is a directory: '<d>/custody/fis-e1.json'"
        ),
        "{closed:?}"
    );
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
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller failed: panic: a planted panic at get-experiment 1",
        "the watch's panic is the run's failure"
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
    assert_eq!(
        (
            closed.written_text("verdict"),
            closed.written_text("first_failure"),
            closed.written_text("status")
        ),
        (
            "INVALID".to_owned(),
            "vol-0123456789abcdef0 is not tagged disposable".to_owned(),
            "CONTROLLER_LOST".to_owned()
        ),
        "the escaped arm sets the status over the earlier refusal, which stays first"
    );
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
    assert_eq!(closed.code(), 1, "{closed:?}");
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
    assert_eq!(closed.code(), 2, "{closed:?}");
    assert_eq!(closed.deleted, ["EXT1"], "the deletion was confirmed");
    assert!(
        closed.text("cleanup_failure").starts_with("panic: "),
        "{closed:?}"
    );
    assert!(
        closed.flag("fault_end_unconfirmed"),
        "a caught panic of cleanup leaves the end unconfirmed behind a confirmed deletion too"
    );
    assert!(
        closed.marker_text().contains("after the episode"),
        "the final marker holds the host"
    );
    assert_eq!(
        closed.text("quarantine"),
        closed.marker_path.display().to_string()
    );

    let mut scene = Scene::new("close-partway-gone-error", LATENCY);
    let aws = Aws {
        volumes_later: Some((3, untagged())),
        clock_fails_behind: Some("delete-experiment-template"),
        ..Aws::default()
    };
    let closed = scene.closed(Run {
        aws,
        ..Run::default()
    });
    assert_eq!(closed.code(), 2, "{:?}", closed.result);
    assert_eq!(closed.deleted, ["EXT1"], "the deletion was confirmed");
    assert!(
        closed.text("cleanup_failure").starts_with("OSError: "),
        "{:?}",
        closed.result
    );
    assert!(
        closed.get("fault_end_unconfirmed").is_none(),
        "the template was confirmed gone before the error"
    );
    assert!(closed.marker.is_none(), "the armed marker is lifted");
}

fn written_twice(label: &str, signals: Vec<(usize, Signal)>) -> (Closed, usize) {
    let mut scene = Scene::new(label, LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = signals;
    scene.signals = Some(delivered);
    let closed = scene.closed_over(Run::default(), Vec::new(), &writes);
    let count = writes.receipt_writes();
    assert_eq!(
        delivered.stored(),
        None,
        "{label}: each signal within a write short of the third is taken out of the record"
    );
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
    let closed = scene.unwritten_over(Run::default(), Vec::new(), &writes);
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (1, "INCONCLUSIVE".to_owned()),
        "{closed:?}"
    );
    let path = scene.receipt_path();
    let path = path.display();
    let error = "[Errno 5] Input/output error";
    let reason = format!("the receipt {path} could not be written: {error}");
    assert_eq!(first_failure(&closed), reason);
    assert!(
        closed.receipt.is_none(),
        "the receipt whose durability failed is removed"
    );
    assert_eq!(writes.syncs_behind("refused"), 1, "the removal is synced");
    assert_eq!(
        closed.err,
        format!("receipt unwritten: {path}: {error}\n"),
        "the one line of the failed write, with no line of a receipt that stands"
    );
    assert_eq!(
        closed.out,
        format!("fis-read-latency: INCONCLUSIVE: {reason}\n")
    );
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
    let closed = scene.unwritten_over(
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
    assert_eq!(
        closed.err,
        format!(
            "receipt unwritten: {}: [Errno 28] No space left on device\n",
            scene.receipt_path().display()
        )
    );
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
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller failed: panic: a planted panic at get-experiment 1",
        "the watch's panic is the run's failure"
    );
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

const SIGNALLED: &str = "the controller was interrupted by signal 15";

fn signalled(label: &str, aws: Aws, taps: Vec<Tap>) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    scene.closed_with(
        Run {
            aws,
            ..Run::default()
        },
        taps,
    )
}

fn interrupted(closed: &Closed, point: &str, during: bool) {
    let expected = if during {
        format!("{SIGNALLED} during cleanup")
    } else {
        SIGNALLED.to_owned()
    };
    assert_eq!(closed.code(), 5, "{point}: {closed:?}");
    assert_eq!(closed.written_text("first_failure"), expected, "{point}");
    assert_eq!(closed.written_text("status"), "CONTROLLER_LOST", "{point}");
    assert!(
        closed.marker.is_none(),
        "{point}: the confirmed end lifts the marker"
    );
    assert!(closed.get("quarantine").is_none(), "{point}");
    assert_eq!(
        closed.err,
        format!("receipt: {}\n", closed.receipt_path.display()),
        "{point}"
    );
}

#[test]
fn a_signal_at_each_point_of_the_run_ends_in_cleanup_the_marker_and_a_receipt_that_carries_it() {
    let closed = signalled(
        "close-at-check",
        Aws::default(),
        vec![Tap::signal(DESCRIBE, 1, When::Before)],
    );
    interrupted(&closed, "the first target check", false);
    assert_eq!(closed.count("fis create-experiment-template"), 0);

    let closed = signalled(
        "close-at-ready",
        Aws::default(),
        vec![Tap::signal(DESCRIBE, 2, When::After)],
    );
    interrupted(&closed, "behind the second target check", false);
    assert!(
        closed.get("case_exit").is_some(),
        "cleanup ended the case: {closed:?}"
    );

    let closed = signalled(
        "close-at-create",
        Aws::default(),
        vec![Tap::signal(CREATE, 1, When::Before)],
    );
    interrupted(&closed, "the creation", false);
    assert!(
        closed.get("template_id").is_some(),
        "cleanup found the template by its tag: {closed:?}"
    );
    assert_eq!(
        closed.count("fis delete-experiment-template"),
        1,
        "{:?}",
        closed.calls
    );

    let closed = signalled(
        "close-at-start",
        Aws::default(),
        vec![Tap::signal(START, 1, When::Before)],
    );
    interrupted(&closed, "the start", false);
    assert!(
        closed.count("fis list-experiments") > 0,
        "cleanup discovered the start: {:?}",
        closed.calls
    );
    assert!(
        !closed.stopped.is_empty(),
        "cleanup stopped the start: {:?}",
        closed.calls
    );

    let closed = signalled(
        "close-at-watch",
        Aws::default(),
        vec![Tap::signal("get-experiment", 1, When::Before)],
    );
    interrupted(&closed, "the watch", false);
    assert_eq!(
        closed.stopped,
        ["EXP1"],
        "cleanup stopped the live experiment"
    );
    assert_eq!(closed.deleted, ["EXT1"]);
}

#[test]
fn a_signal_in_cleanup_is_taken_by_the_late_rule_and_cleanup_runs_on() {
    let closed = signalled(
        "close-at-delete",
        Aws::default(),
        vec![Tap::signal("delete-experiment-template", 1, When::Before)],
    );
    interrupted(&closed, "the template's deletion", true);
    assert_eq!(closed.deleted, ["EXT1"]);
    assert!(closed.marker.is_none(), "{closed:?}");

    let aws = Aws {
        start_lost: 1000,
        ..Aws::default()
    };
    let closed = signalled(
        "close-at-discovery",
        aws,
        vec![Tap::signal("list-experiments", 1, When::Before)],
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the experiment did not start"
    );
    assert_eq!(closed.written_text("status"), "CONTROLLER_LOST");
    assert_eq!(
        closed.stopped,
        ["EXP1"],
        "the discovery stopped the start: {:?}",
        closed.calls
    );
}

fn died(label: &str, aws: Aws, writes: impl FnOnce(&Scene) -> Writes) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    let writes = writes(&scene);
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ignore_abandon: true,
        stays: true,
        ..Closing::of(&lane)
    };
    scene.closed_over(
        Run {
            aws,
            closing: Some(closing),
            lane,
            ..Run::default()
        },
        Vec::new(),
        &writes,
    )
}

fn later_refused() -> Aws {
    Aws {
        volumes_later: Some((2, untagged())),
        ..Aws::default()
    }
}

#[test]
fn each_state_of_the_marker_at_the_close_out_leaves_it_standing_or_gone() {
    let mut scene = Scene::new("close-marker-none", LATENCY);
    let closed = scene.closed(Run {
        aws: refused_target(),
        ..Run::default()
    });
    assert_eq!(closed.code(), 2, "{closed:?}");
    assert!(
        closed.marker.is_none(),
        "no marker stood and nothing is in doubt"
    );
    assert!(closed.get("quarantine").is_none());

    let closed = died("close-marker-unarmed", later_refused(), |scene| {
        scene.writes(None)
    });
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert!(
        closed.get("template_token").is_none(),
        "the run ended before the arming"
    );
    assert!(
        closed.marker_text().contains("after the episode"),
        "{closed:?}"
    );
    assert_eq!(
        closed.text("quarantine"),
        closed.marker_path.display().to_string()
    );

    let closed = died("close-marker-unwritten", later_refused(), |scene| Writes {
        marker_refused: true,
        ..scene.writes(None)
    });
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert!(
        closed
            .text("quarantine")
            .starts_with("unwritten: [Errno 28] No space left on device"),
        "{closed:?}"
    );
    assert!(closed.marker.is_none());
    assert_eq!(closed.written_text("quarantine"), closed.text("quarantine"));

    let mut scene = Scene::new("close-marker-unchecked", LATENCY);
    let writes = Writes {
        unlstat: Some(scene.marker()),
        ..scene.writes(None)
    };
    let closed = scene.closed_over(
        Run {
            aws: refused_target(),
            ..Run::default()
        },
        Vec::new(),
        &writes,
    );
    assert!(
        matches!(&closed.result, Err(Stopped::Failed(Failure::System(error))) if error.errno() == Some(libc::EACCES)),
        "a failed check of the marker's name passes out: {closed:?}"
    );
    assert!(closed.receipt.is_none(), "{closed:?}");
    assert!(closed.out.is_empty(), "{:?}", closed.out);
}

fn ended(label: &str, run: Run) -> Closed {
    Scene::new(label, LATENCY).closed(run)
}

#[test]
fn each_exit_code_follows_the_section_and_the_marker() {
    let closed = ended("close-code-held", Run::default());
    assert_eq!(
        (closed.code(), closed.out.as_str()),
        (0, "fis-read-latency: HELD\n")
    );
    assert_eq!(
        closed.err,
        format!("receipt: {}\n", closed.receipt_path.display())
    );

    let lane = LanePlan {
        observe: vec!["timeout"],
        ..LanePlan::default()
    };
    let closing = Closing {
        credited: "false",
        failed: true,
        exit: 1,
        ..Closing::of(&lane)
    };
    let closed = ended(
        "close-code-disproven",
        Run {
            lane,
            closing: Some(closing),
            ..Run::default()
        },
    );
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (1, "DISPROVEN".to_owned()),
        "{closed:?}"
    );
    assert_eq!(
        closed.out,
        format!("fis-read-latency: DISPROVEN: {}\n", first_failure(&closed))
    );

    let aws = unstarted();
    let closed = ended(
        "close-code-inconclusive",
        Run {
            aws,
            ..Run::default()
        },
    );
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (1, "INCONCLUSIVE".to_owned())
    );

    let closed = ended(
        "close-code-invalid",
        Run {
            aws: refused_target(),
            ..Run::default()
        },
    );
    assert_eq!(
        (closed.code(), closed.text("verdict")),
        (2, "INVALID".to_owned())
    );

    let lane = LanePlan::default();
    let closing = Closing {
        exit: 4,
        ..Closing::of(&lane)
    };
    let closed = ended(
        "close-code-case-held",
        Run {
            lane,
            closing: Some(closing),
            ..Run::default()
        },
    );
    assert_eq!(
        closed.get("case_exit"),
        Some(&crate::fis_support::value("4"))
    );
    assert_eq!(closed.code(), 4, "{closed:?}");

    let closed = died("close-code-custody", Aws::default(), |scene| {
        scene.writes(None)
    });
    assert_eq!(closed.code(), 4, "custody unknown: {closed:?}");

    let mut scene = Scene::new("close-code-interrupted-held", LATENCY);
    let delivered = store();
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ..Closing::of(&lane)
    };
    scene.signals = Some(delivered);
    let closed = scene.closed_with(
        Run {
            lane,
            closing: Some(closing),
            ..Run::default()
        },
        vec![Tap::signal("delete-experiment-template", 1, When::Before)],
    );
    assert_eq!(
        closed.code(),
        4,
        "custody unknown comes ahead of the interruption: {closed:?}"
    );
    assert!(closed.get("custody_unknown").is_some(), "{closed:?}");
    assert_eq!(
        closed.written_text("status"),
        "CONTROLLER_LOST",
        "the late rule recorded the signal: {closed:?}"
    );
}

#[test]
fn a_phase_s_interruption_is_the_first_failure_and_a_failure_recorded_before_it_stays_first() {
    let closed = signalled(
        "close-phase-empty",
        Aws::default(),
        vec![Tap::signal("get-experiment", 1, When::Before)],
    );
    interrupted(&closed, "a watch with no failure standing", false);

    let mut scene = Scene::new("close-phase-standing", LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let closed = scene.closed_with(
        Run {
            plan: Plan {
                run_seconds: Some(100.0),
                ..Plan::default()
            },
            ..Run::default()
        },
        vec![Tap::signal("stop-experiment", 1, When::Before)],
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert!(
        closed
            .written_text("first_failure")
            .contains("outlived its duration"),
        "{closed:?}"
    );
    assert_eq!(closed.written_text("status"), "CONTROLLER_LOST");
}

#[test]
fn a_signal_stored_behind_a_return_of_the_run_is_recorded_ahead_of_its_error() {
    let mut scene = Scene::new("close-lost-look", LATENCY);
    let delivered = store();
    let handle = scene.case();
    let at = crate::fis_support::episode::T0 + 0.002;
    handle.lose_at(at);
    scene
        .plane
        .clock
        .signal_at(at, Signal::Terminate, delivered);
    scene.signals = Some(delivered);
    let closed = scene.closed(Run::default());
    let looks = handle.failed_looks();
    let first = looks.first().copied().expect("a look at the case failed");
    assert_eq!(
        first,
        crate::fis_support::clock::nanoseconds(at),
        "the run's own look failed at the reading that stored the signal"
    );
    assert_eq!(
        closed.written_text("first_failure"),
        SIGNALLED,
        "{closed:?}"
    );
    assert_eq!(
        closed.code(),
        4,
        "the lost case's custody is unknown: {closed:?}"
    );

    let closed = signalled(
        "close-decoded-start",
        Aws::default(),
        vec![Tap::signal(START, 1, When::After)],
    );
    interrupted(&closed, "the start's decoding", false);
    assert!(closed.count("fis get-experiment") > 0);
    assert_eq!(
        closed.stopped,
        ["EXP1"],
        "cleanup stops the acknowledged start"
    );
}

fn late_listed() -> Aws {
    let page = |experiments: &[&'static str]| Page {
        token: "",
        experiments: experiments.to_vec(),
        own_status: "running",
        ..Page::default()
    };
    Aws {
        discovery_pages: Some(vec![page(&[])]),
        experiment_pages: Some(vec![page(&["own"])]),
        start_lost: 1000,
        ..Aws::default()
    }
}

#[test]
fn a_late_start_whose_stop_returns_an_error_leaves_the_fault_end_unconfirmed() {
    let mut scene = Scene::new("close-late-stop", LATENCY);
    let closed = scene.closed_with(
        Run {
            aws: late_listed(),
            ..Run::default()
        },
        vec![Tap::panic("stop-experiment", 1)],
    );
    assert_eq!(
        closed.text("experiment_id"),
        "EXP1",
        "the late start bound EXP1"
    );
    assert!(
        closed.text("cleanup_failure").starts_with("panic: "),
        "{closed:?}"
    );
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert!(closed.written().get("fault_end_unconfirmed") == Some(&Value::Bool(true)));
    assert!(closed.marker.is_some(), "{closed:?}");

    for panics in [true, false] {
        let mut scene = Scene::new("close-arm-sets", LATENCY);
        let delivered = store();
        let mut taps = vec![Tap::signal("get-experiment", 1, When::Before)];
        if panics {
            taps.push(Tap::panic("stop-experiment", 1));
        }
        scene.signals = Some(delivered);
        let closed = scene.closed_with(Run::default(), taps);
        assert_eq!(
            closed.flag("fault_end_unconfirmed"),
            panics,
            "the arm for a failure that escapes cleanup sets the flag: {closed:?}"
        );
        assert_eq!(closed.get("cleanup_failure").is_some(), panics);
        assert_eq!(closed.marker.is_some(), panics);
        assert_eq!(
            closed.get("custody_unknown").is_some(),
            panics,
            "the case still runs behind the escaped failure"
        );
        assert_eq!(closed.code(), if panics { 4 } else { 5 }, "{closed:?}");
    }
}

#[test]
fn a_signal_behind_the_marker_s_end_is_taken_before_the_receipt_s_one_write() {
    for (label, aws, code, stands) in [
        ("close-marker-signal-kept", unstarted(), 5, true),
        ("close-marker-signal-quiet", Aws::default(), 0, false),
    ] {
        let mut scene = Scene::new(label, LATENCY);
        let delivered = store();
        let mut writes = scene.writes(Some(delivered));
        if stands {
            writes.marker_signal = Some((2, Signal::Terminate));
        }
        scene.signals = Some(delivered);
        let closed = scene.closed_over(
            Run {
                aws,
                ..Run::default()
            },
            Vec::new(),
            &writes,
        );
        assert_eq!(closed.code(), code, "{label}: {closed:?}");
        assert_eq!(closed.marker.is_some(), stands, "{label}");
        assert_eq!(
            writes.receipt_writes(),
            1,
            "{label}: one write holds the signal"
        );
        if stands {
            assert_eq!(
                first_failure(&closed),
                "the experiment did not start",
                "{label}: the run's failure stands first"
            );
        }
        assert_eq!(
            closed.written_text("status") == "CONTROLLER_LOST",
            stands,
            "{label}: {closed:?}"
        );
    }
}

#[test]
fn a_second_write_that_fails_behind_a_signal_leaves_no_receipt_and_the_interrupted_exit() {
    let mut scene = Scene::new("close-second-refused", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![(1, Signal::Terminate)];
    writes.refused = vec![2];
    scene.signals = Some(delivered);
    let closed = scene.unwritten_over(Run::default(), Vec::new(), &writes);
    assert_eq!(writes.receipt_writes(), 2);
    assert!(
        closed.receipt.is_none(),
        "the first write's receipt is removed"
    );
    assert_eq!(writes.syncs_behind("receipt 2"), 1, "the removal is synced");
    assert_eq!(
        closed.err,
        format!(
            "receipt unwritten: {}: [Errno 28] No space left on device\n",
            scene.receipt_path().display()
        )
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        first_failure(&closed),
        "the controller was interrupted by signal 15 during cleanup"
    );

    let mut scene = Scene::new("close-second-unsynced", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![(1, Signal::Terminate)];
    writes.refused = vec![2];
    writes.unsynced = vec![2];
    scene.signals = Some(delivered);
    let closed = scene.unwritten_over(Run::default(), Vec::new(), &writes);
    assert!(
        closed.receipt.is_none(),
        "the removal stands though its sync failed"
    );
    let log = writes.log.borrow();
    let from = log
        .iter()
        .position(|logged| logged == "receipt 2")
        .expect("the second write");
    assert_eq!(
        log[from + 1..]
            .iter()
            .filter(|logged| *logged == "refused")
            .count(),
        1,
        "the removal's sync is refused once and passed over: {log:?}"
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        first_failure(&closed),
        "the controller was interrupted by signal 15 during cleanup"
    );
}

#[test]
fn a_signal_in_cleanup_stands_ahead_of_a_failure_that_escapes_cleanup() {
    let mut scene = Scene::new("close-signal-escape", LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let closed = scene.closed_with(
        Run::default(),
        vec![
            Tap::signal("delete-experiment-template", 1, When::Before),
            Tap::panic("list-experiments", 1),
        ],
    );
    assert_eq!(
        first_failure(&closed),
        "the controller was interrupted by signal 15 during cleanup"
    );
    assert_eq!(
        closed.text("cleanup_failure"),
        "panic: a planted panic at list-experiments 1"
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(closed.deleted, ["EXT1"], "the deletion was confirmed");
    assert_eq!(
        closed.written().get("fault_end_unconfirmed").cloned(),
        Some(Value::Bool(true)),
        "a restored experiment behind a confirmed deletion: the panic leaves the end unconfirmed"
    );
    assert!(closed.marker_text().contains("after the episode"));
    assert_eq!(
        closed.text("quarantine"),
        closed.marker_path.display().to_string()
    );
}

#[test]
fn a_signal_within_a_cleanup_step_that_records_its_own_failure_leaves_that_failure_first() {
    let aws = Aws {
        delete_failures: usize::MAX,
        ..Aws::default()
    };
    let closed = signalled(
        "close-step-failure",
        aws,
        vec![Tap::signal("delete-experiment-template", 1, When::Before)],
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(closed.written_text("status"), "CONTROLLER_LOST");
    assert!(
        !closed.written_text("first_failure").contains("interrupted"),
        "the deletion's own failure stands first: {closed:?}"
    );
    assert_eq!(
        closed.written_text("first_failure"),
        "the experiment template EXT1 was not deleted"
    );
}

#[test]
fn a_signal_behind_the_last_write_or_within_a_failed_write_leaves_the_exit_and_the_record() {
    let mut scene = Scene::new("close-behind-third", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![
        (1, Signal::Terminate),
        (2, Signal::Interrupt),
        (3, Signal::Terminate),
    ];
    scene.signals = Some(delivered);
    let closed = scene.closed_over(Run::default(), Vec::new(), &writes);
    assert_eq!(
        (closed.code(), writes.receipt_writes()),
        (5, 3),
        "{closed:?}"
    );
    assert_eq!(
        delivered.stored(),
        Some(Signal::Terminate),
        "the third write's signal stays"
    );

    let mut scene = Scene::new("close-within-failed", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![(1, Signal::Terminate)];
    writes.refused = vec![1];
    scene.signals = Some(delivered);
    let closed = scene.unwritten_over(Run::default(), Vec::new(), &writes);
    assert_eq!(closed.code(), 1, "the section's code: {closed:?}");
    let receipt = scene.receipt_path();
    let sentence = format!(
        "the receipt {} could not be written: [Errno 28] No space left on device",
        receipt.display()
    );
    assert_eq!(first_failure(&closed), sentence);
    assert_eq!(
        closed.err,
        format!(
            "receipt unwritten: {}: [Errno 28] No space left on device\n",
            receipt.display()
        )
    );
    assert_eq!(
        closed.out,
        format!("fis-read-latency: INCONCLUSIVE: {sentence}\n")
    );
    assert_eq!(delivered.stored(), Some(Signal::Terminate));
}

#[test]
fn a_section_that_holds_a_float_with_no_json_form_is_a_receipt_that_cannot_be_written() {
    let mut scene = Scene::new("close-nan", LATENCY);
    let closed = scene.unwritten_over(
        Run {
            plan: Plan {
                mutated: vec![("startTime", crate::fis_support::value("NaN"))],
                ..Plan::default()
            },
            ..Run::default()
        },
        Vec::new(),
        &kestrike_tools::host_stop::Disk,
    );
    assert!(closed.receipt.is_none(), "{closed:?}");
    let path = scene.receipt_path();
    let path = path.display();
    let error = "the float nan has no JSON form";
    assert_eq!(closed.err, format!("receipt unwritten: {path}: {error}\n"));
    assert_eq!(closed.code(), 1, "{closed:?}");
    assert_eq!(closed.text("verdict"), "INCONCLUSIVE");
    assert_eq!(
        first_failure(&closed),
        format!("the receipt {path} could not be written: {error}")
    );
}

#[test]
fn a_panic_in_the_run_or_in_cleanup_is_held_as_a_step_s_failure_and_the_close_out_follows() {
    let mut scene = Scene::new("close-panic-run", LATENCY);
    let closed = scene.closed_with(Run::default(), vec![Tap::panic(CREATE, 1)]);
    assert_eq!(
        first_failure(&closed),
        "the controller failed: panic: a planted panic at create-experiment-template 1"
    );
    assert_eq!(
        (closed.code(), closed.text("status")),
        (1, "CONTROLLER_LOST".to_owned())
    );
    assert!(closed.get("cleanup_failure").is_none(), "{closed:?}");
    assert!(closed.get("case_exit").is_some(), "cleanup ended the case");
    assert!(
        closed.count("fis list-experiment-templates") > 0,
        "cleanup looked for the template by its tag: {:?}",
        closed.calls
    );
    assert!(closed.receipt.is_some());

    let mut scene = Scene::new("close-panic-cleanup", LATENCY);
    let closed = scene.closed_with(
        Run::default(),
        vec![Tap::panic("delete-experiment-template", 1)],
    );
    assert_eq!(
        first_failure(&closed),
        "cleanup failed: panic: a planted panic at delete-experiment-template 1"
    );
    assert_eq!(
        (
            closed.code(),
            closed.written_text("verdict"),
            closed.written_text("status")
        ),
        (1, "INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned()),
        "the run held, so the verdict and the status are the escaped failure's: {closed:?}"
    );
    assert_eq!(
        closed.text("cleanup_failure"),
        "panic: a planted panic at delete-experiment-template 1"
    );
    assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
    assert_eq!(
        closed.text("template_unconfirmed"),
        closed.text("template_token")
    );
    assert!(closed.marker.is_some());
    assert_eq!(
        closed.written_text("cleanup_failure"),
        closed.text("cleanup_failure")
    );
}

#[test]
fn two_finite_profile_seconds_whose_sum_is_infinite_pass_out_behind_cleanup_with_no_receipt() {
    for (seconds, infinite) in [("1e308", true), ("-1e308", true), ("1.0", false)] {
        let mut scene = Scene::new("close-infinite-bound", LATENCY);
        scene.profile_set("ready_seconds", seconds);
        scene.profile_set("duration_seconds", seconds);
        let files = &kestrike_tools::host_stop::Disk;
        let closed = scene.closed_unheld(Run::default(), Vec::new(), files);
        let starts = scene.plane.starts.log.len();
        if infinite {
            assert_eq!(
                closed.result.as_ref().err(),
                Some(&Stopped::Bound(
                    kestrike_tools::fis_controller::Error::Overflow
                )),
                "{seconds}"
            );
            assert!(
                closed.receipt.is_none() && closed.marker.is_none(),
                "{seconds}"
            );
            assert!(closed.out.is_empty() && closed.err.is_empty(), "{seconds}");
            assert_eq!(starts, 0, "{seconds}: no case starts");
            assert_eq!(
                scene.plane.clock.readings(),
                1,
                "{seconds}: cleanup's template step read the clock once"
            );
        } else {
            assert!(closed.result.is_ok(), "{closed:?}");
            assert!(
                closed.receipt.is_some(),
                "the finite bound writes a receipt"
            );
            assert_eq!(starts, 1, "the finite bound reaches the case's start");
        }
    }
}

#[test]
fn a_phase_bound_that_is_no_number_is_a_step_s_failure_with_a_receipt() {
    let mut scene = Scene::new("close-nan-bound", LATENCY);
    scene.profile_set("ready_seconds", "NaN");
    let files = &kestrike_tools::host_stop::Disk;
    let closed = scene.closed_unheld(Run::default(), Vec::new(), files);
    assert_eq!(closed.code(), 1, "{closed:?}");
    assert_eq!(
        first_failure(&closed),
        "the controller failed: ValueError: cannot convert float NaN to integer"
    );
    assert_eq!(scene.plane.starts.log.len(), 0, "no case starts");
    assert_eq!(
        closed.written_text("first_failure"),
        first_failure(&closed),
        "the receipt holds the bound's failure"
    );
}

#[test]
fn a_bound_past_the_largest_float_passes_out_behind_cleanup_with_no_receipt() {
    let mut scene = Scene::new("close-bound", LATENCY);
    scene.profile_set("duration_seconds", &format!("1{}", "0".repeat(400)));
    let closed = scene.closed_unheld(Run::default(), Vec::new(), &kestrike_tools::host_stop::Disk);
    assert!(
        matches!(closed.result, Err(Stopped::Bound(_))),
        "{closed:?}"
    );
    assert!(closed.receipt.is_none());
    assert!(closed.marker.is_none());
    assert!(closed.out.is_empty() && closed.err.is_empty());
    assert_eq!(
        scene.plane.clock.readings(),
        1,
        "cleanup's template step read the clock once"
    );

    let mut scene = Scene::new("close-bound-late", LATENCY);
    scene.profile_set("duration_seconds", &format!("1{}", "0".repeat(400)));
    let delivered = store();
    let clock = &scene.plane.clock;
    clock.step(std::time::Duration::from_secs(1));
    let now = clock.now() as f64 / 1e9;
    clock.signal_at(now + 0.5, Signal::Terminate, delivered);
    scene.signals = Some(delivered);
    let closed = scene.closed_unheld(Run::default(), Vec::new(), &kestrike_tools::host_stop::Disk);
    assert!(
        matches!(closed.result, Err(Stopped::Bound(_))),
        "a signal the late rule takes in cleanup leaves the bound's error: {closed:?}"
    );
    assert!(closed.receipt.is_none() && closed.marker.is_none());
    assert_eq!(
        scene.plane.clock.readings(),
        1,
        "the signal was delivered at cleanup's one reading"
    );
    assert_eq!(
        delivered.stored(),
        None,
        "the late rule took the signal out of the record"
    );
}

#[test]
fn an_abandon_mark_refused_in_the_run_and_again_in_cleanup_ends_held_with_the_final_marker() {
    for refused in [true, false] {
        let mut scene = Scene::new("close-abandon-twice", LATENCY);
        let mut writes = scene.writes(None);
        if refused {
            writes.refused_paths = vec![scene.mark("abandoned")];
        }
        let closed = scene.closed_over(
            Run {
                plan: impaired(),
                ..Run::default()
            },
            Vec::new(),
            &writes,
        );
        if !refused {
            assert_eq!(closed.code(), 1, "{closed:?}");
            assert!(closed.get("cleanup_failure").is_none(), "{closed:?}");
            assert!(closed.get("custody_unknown").is_none(), "{closed:?}");
            assert!(closed.get("template_unconfirmed").is_none(), "{closed:?}");
            assert_eq!(first_failure(&closed), "the volume's I/O was not restored");
            continue;
        }
        assert_eq!(first_failure(&closed), "the volume's I/O was not restored");
        assert_eq!(
            closed.text("cleanup_failure"),
            "OSError: [Errno 28] No space left on device"
        );
        assert_eq!(
            closed.text("template_unconfirmed"),
            closed.text("template_token")
        );
        assert_eq!(
            closed.text("custody_unknown"),
            "cleanup failed before the case ended; it may still hold the devices"
        );
        assert_eq!(
            closed.text("quarantine"),
            closed.marker_path.display().to_string()
        );
        assert!(closed.marker_text().contains("after the episode"));
        assert_eq!(closed.code(), 4, "{closed:?}");
    }
}

#[test]
fn a_signal_stored_beside_a_bound_s_error_ends_in_the_marker_and_the_receipt() {
    let mut scene = Scene::new("close-bound-signal", LATENCY);
    scene.profile_set("duration_seconds", &format!("1{}", "0".repeat(400)));
    let marker = scene.marker();
    fs::create_dir_all(marker.parent().expect("the marker has a directory"))
        .expect("the custody directory is made");
    fs::write(&marker, "{}").expect("a marker stands before the episode");
    let delivered = store();
    scene.signals = Some(delivered);
    let closed = scene.closed_unheld(
        Run::default(),
        vec![Tap::signal(DESCRIBE, 1, When::After)],
        &kestrike_tools::host_stop::Disk,
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        (
            closed.written_text("verdict"),
            closed.written_text("first_failure"),
            closed.written_text("status")
        ),
        (
            "INCONCLUSIVE".to_owned(),
            SIGNALLED.to_owned(),
            "CONTROLLER_LOST".to_owned()
        ),
        "{closed:?}"
    );
    assert!(
        crate::fis_support::absent(&marker),
        "the marker's step ran and lifted the marker that stood"
    );
}

#[test]
fn a_rejection_of_the_run_is_invalid_with_its_sentence_and_one_of_the_state_passes_out() {
    let mut scene = Scene::new("close-rejected-run", LATENCY);
    let elsewhere = scene.path("elsewhere-mark");
    fs::write(&elsewhere, "kept").expect("the link's target is written");
    let plant = Act::Plant(scene.mark("started"), elsewhere.clone());
    let closed = scene.closed_unheld(
        Run::default(),
        vec![Tap::on(DESCRIBE, 1, When::Before, plant)],
        &kestrike_tools::host_stop::Disk,
    );
    assert_eq!(closed.code(), 2, "{closed:?}");
    assert_eq!(
        (
            closed.written_text("verdict"),
            closed.written_text("status")
        ),
        ("INVALID".to_owned(), "NOT_STARTED".to_owned()),
        "{closed:?}"
    );
    let sentence = closed.written_text("first_failure");
    assert_eq!(
        sentence,
        format!("the mark {} is a symlink", scene.mark("started").display()),
        "the rejection names the mark"
    );
    assert_eq!(
        closed.out,
        format!("fis-read-latency: INVALID: {sentence}\n")
    );
    assert_eq!(closed.count("fis create-experiment-template"), 0);
    assert!(closed.marker.is_none(), "{closed:?}");
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept");

    let mut scene = Scene::new("close-rejected-state", LATENCY);
    let elsewhere = scene.path("elsewhere-receipt");
    fs::write(&elsewhere, "kept").expect("the link's target is written");
    let receipt = scene.receipt_path();
    fs::create_dir_all(receipt.parent().expect("the receipt has a directory"))
        .expect("the artifacts directory is made");
    std::os::unix::fs::symlink(&elsewhere, &receipt).expect("the link is planted");
    let closed = scene.closed_unheld(Run::default(), Vec::new(), &kestrike_tools::host_stop::Disk);
    assert!(
        matches!(closed.result, Err(Stopped::Rejected(_))),
        "{closed:?}"
    );
    assert!(closed.calls.is_empty(), "{:?}", closed.calls);
    assert!(closed.out.is_empty() && closed.err.is_empty());
    assert!(closed.marker.is_none());
    assert!(
        fs::symlink_metadata(&receipt)
            .expect("the link stands")
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept");
}

#[test]
fn two_signals_within_one_write_record_the_first_delivered_and_one_more_write() {
    let (closed, writes) = written_twice(
        "close-receipt-both",
        vec![(1, Signal::Terminate), (1, Signal::Interrupt)],
    );
    assert_eq!((closed.code(), writes), (5, 2), "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller was interrupted by signal 15 during cleanup"
    );
}

#[test]
fn a_third_write_that_fails_leaves_no_receipt_and_the_interrupted_exit() {
    let mut scene = Scene::new("close-third-unsynced", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![(1, Signal::Terminate), (2, Signal::Interrupt)];
    writes.unsynced = vec![3];
    scene.signals = Some(delivered);
    let closed = scene.unwritten_over(Run::default(), Vec::new(), &writes);
    assert_eq!(writes.receipt_writes(), 3);
    assert_eq!(writes.syncs_behind("refused"), 1, "the removal is synced");
    let path = scene.receipt_path();
    let path = path.display();
    assert_eq!(
        closed.err,
        format!("receipt unwritten: {path}: [Errno 5] Input/output error\n")
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        first_failure(&closed),
        "the controller was interrupted by signal 15 during cleanup"
    );
}

fn unstarted() -> Aws {
    Aws {
        start: false,
        ..Aws::default()
    }
}

#[test]
fn a_final_marker_that_cannot_be_written_makes_the_exit_held_with_no_other_cause() {
    for refused in [true, false] {
        let mut scene = Scene::new("close-final-refused", LATENCY);
        let mut writes = scene.writes(None);
        if refused {
            writes.marker_refused_at = Some(2);
        }
        let closed = scene.closed_over(
            Run {
                aws: unstarted(),
                ..Run::default()
            },
            Vec::new(),
            &writes,
        );
        assert!(closed.flag("fault_end_unconfirmed"), "{closed:?}");
        assert!(closed.get("custody_unknown").is_none(), "{closed:?}");
        assert_eq!(
            closed.get("case_exit"),
            Some(&crate::fis_support::value("1")),
            "the case's exit is none that holds the host"
        );
        assert_eq!(*writes.marker_writes.borrow(), 2, "the arming and the end");
        if refused {
            assert_eq!(closed.code(), 4, "{closed:?}");
            assert_eq!(
                closed.written_text("quarantine"),
                "unwritten: [Errno 28] No space left on device"
            );
            assert!(
                closed
                    .marker_text()
                    .contains("armed before the template's creation"),
                "the armed marker stands: {}",
                closed.marker_text()
            );
            assert_eq!(
                crate::fis_support::member(&closed.marker_record(), &["durable"]),
                &Value::Bool(true)
            );
        } else {
            assert_eq!(closed.code(), 1, "{closed:?}");
            assert_eq!(
                closed.written_text("quarantine"),
                closed.marker_path.display().to_string()
            );
            assert!(
                closed.marker_text().contains("after the episode"),
                "{}",
                closed.marker_text()
            );
        }
    }
}

#[test]
fn each_held_cause_alone_comes_ahead_of_a_recorded_interruption() {
    let late = || vec![Tap::signal("delete-experiment-template", 1, When::Before)];
    let recorded = |closed: &Closed, cause: &str| {
        assert_eq!(closed.code(), 4, "{cause}: {closed:?}");
        assert_eq!(
            closed.written_text("status"),
            "CONTROLLER_LOST",
            "{cause}: the interruption is recorded"
        );
        assert!(
            closed.get("custody_unknown").is_none(),
            "{cause}: {closed:?}"
        );
    };

    let mut scene = Scene::new("close-held-case", LATENCY);
    let lane = LanePlan::default();
    let closing = Closing {
        exit: 4,
        ..Closing::of(&lane)
    };
    scene.signals = Some(store());
    let closed = scene.closed_with(
        Run {
            lane,
            closing: Some(closing),
            ..Run::default()
        },
        late(),
    );
    recorded(&closed, "a case that exited 4");
    assert!(closed.get("quarantine").is_none(), "{closed:?}");

    let mut scene = Scene::new("close-held-unwritten", LATENCY);
    let mut writes = scene.writes(None);
    writes.marker_refused_at = Some(2);
    scene.signals = Some(store());
    let closed = scene.closed_over(
        Run {
            aws: unstarted(),
            ..Run::default()
        },
        late(),
        &writes,
    );
    recorded(&closed, "a final marker unwritten");
    assert!(
        closed
            .marker_text()
            .contains("armed before the template's creation"),
        "the armed marker stands: {}",
        closed.marker_text()
    );
    assert_ne!(
        closed.get("case_exit"),
        Some(&crate::fis_support::value("4"))
    );

    let mut scene = Scene::new("close-held-stays", LATENCY);
    fs::create_dir_all(scene.marker()).expect("a directory stands at the marker's name");
    scene.signals = Some(store());
    let closed = scene.closed_with(
        Run {
            aws: refused_target(),
            ..Run::default()
        },
        vec![Tap::signal(DESCRIBE, 1, When::After)],
    );
    recorded(&closed, "a marker that stays");
    assert_eq!(
        closed.text("quarantine"),
        scene.scratch.filled(
            "<d>/custody/fis-e1.json stays: [Errno 21] Is a directory: '<d>/custody/fis-e1.json'"
        ),
        "{closed:?}"
    );
}

fn piped(closed: &Closed) {
    assert!(
        matches!(&closed.result, Err(Stopped::Failed(Failure::System(error))) if error.errno() == Some(libc::EPIPE)),
        "the writer's error passes out: {closed:?}"
    );
}

#[test]
fn a_line_that_cannot_be_written_passes_out_behind_the_marker_s_end_and_the_receipt() {
    let mut scene = Scene::new("close-out-broken", LATENCY);
    let served = Served {
        out_broken: true,
        ..Served::default()
    };
    let closed = scene.served_over(
        Run::default(),
        Vec::new(),
        &kestrike_tools::host_stop::Disk,
        served,
    );
    piped(&closed);
    assert_eq!(closed.written_text("verdict"), "HELD", "{closed:?}");
    assert!(
        closed.count("fis start-experiment") > 0 && closed.marker.is_none(),
        "the armed marker was lifted before the line: {closed:?}"
    );
    assert!(closed.err.is_empty(), "{:?}", closed.err);

    let mut scene = Scene::new("close-err-broken", LATENCY);
    let served = Served {
        err_broken: true,
        ..Served::default()
    };
    let closed = scene.served_over(
        Run::default(),
        Vec::new(),
        &kestrike_tools::host_stop::Disk,
        served,
    );
    piped(&closed);
    assert_eq!(closed.out, "fis-read-latency: HELD\n");
    assert_eq!(closed.written_text("verdict"), "HELD", "{closed:?}");
    assert!(closed.marker.is_none(), "{closed:?}");

    let mut scene = Scene::new("close-unwritten-broken", LATENCY);
    let mut writes = scene.writes(None);
    writes.unsynced = vec![1];
    let served = Served {
        err_broken: true,
        ..Served::default()
    };
    let closed = scene.served_over(Run::default(), Vec::new(), &writes, served);
    piped(&closed);
    assert!(
        closed.receipt.is_none(),
        "the receipt whose write failed is removed ahead of its line"
    );
    assert_eq!(writes.syncs_behind("refused"), 1, "the removal is synced");
    assert!(closed.out.is_empty(), "{:?}", closed.out);
}

#[test]
fn a_run_ended_by_a_signal_past_its_deadline_is_cleaned_up_as_interrupted_and_one_cut_is_not() {
    let lasting = || Plan {
        run_seconds: Some(1e9),
        ..Plan::default()
    };
    for signalled in [true, false] {
        let mut scene = Scene::new("close-cut", LATENCY);
        let mut taps = vec![Tap::on(
            "get-experiment",
            1,
            When::Before,
            Act::Advance(1e6),
        )];
        if signalled {
            taps.push(Tap::signal("get-experiment", 1, When::Before));
        }
        scene.signals = Some(store());
        let closed = scene.closed_with(
            Run {
                plan: lasting(),
                ..Run::default()
            },
            taps,
        );
        let stop = closed
            .calls
            .iter()
            .position(|call| call == "fis stop-experiment")
            .expect("cleanup asks for the stop");
        let waited = closed.calls[stop..]
            .iter()
            .any(|call| call == "fis get-experiment");
        assert_eq!(
            waited, signalled,
            "an interrupted run's cleanup waits for the experiment's end: {:?}",
            closed.calls
        );
        assert_eq!(closed.stopped, ["EXP1"], "signalled {signalled}");
        assert_eq!(
            closed.flag("fault_end_unconfirmed"),
            !signalled,
            "signalled {signalled}: {:?}",
            closed.result
        );
        assert_eq!(closed.marker.is_some(), !signalled, "signalled {signalled}");
        if signalled {
            assert_eq!(closed.code(), 5, "{:?}", closed.result);
            assert_eq!(closed.written_text("first_failure"), SIGNALLED);
        }
    }
}

#[test]
fn a_case_whose_look_panics_in_cleanup_and_behind_it_leaves_custody_unknown_and_the_marker() {
    let mut scene = Scene::new("close-look-panics", LATENCY);
    let handle = scene.close(Closing::of(&LanePlan::default()));
    let abandoned = scene.mark("abandoned");
    let mut looks = 0;
    handle.beside(move |_, _| {
        if abandoned.exists() {
            looks += 1;
            panic!("a planted panic at look {looks}");
        }
        None
    });
    let closed = scene.closed_unheld(
        Run {
            aws: later_refused(),
            ..Run::default()
        },
        Vec::new(),
        &kestrike_tools::host_stop::Disk,
    );
    assert_eq!(
        closed.code(),
        4,
        "{:?}",
        closed.result.as_ref().map(|(code, _)| code)
    );
    assert_eq!(
        closed.written_text("cleanup_failure"),
        "panic: a planted panic at look 1",
        "the first panic stays the cleanup's failure"
    );
    assert_eq!(
        closed.written_text("custody_unknown"),
        "cleanup failed before the case ended; it may still hold the devices"
    );
    assert!(closed.marker_text().contains("after the episode"));
    assert!(
        closed
            .written()
            .get("fault_end_unconfirmed")
            .cloned()
            .is_none(),
        "no creation was requested, so the panic leaves no fault in doubt"
    );
    let record = closed.marker_record();
    let Value::Object(fields) = &record else {
        panic!("the marker is an object: {record:?}");
    };
    assert!(
        fields.get("durable").is_none(),
        "a case in doubt alone: {record:?}"
    );
    assert!(
        !closed.marker_text().contains("fault's end is unconfirmed"),
        "{}",
        closed.marker_text()
    );
}

#[test]
fn a_panic_between_the_case_s_start_and_its_handle_leaves_custody_unknown_and_the_marker() {
    let mut scene = Scene::new("close-start-panics", LATENCY);
    let closed = scene.closed_with(
        Run::default(),
        vec![Tap::on("lane-start", 1, When::After, Act::Panic)],
    );
    assert_eq!(closed.code(), 4, "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller failed: panic: a planted panic at lane-start 1"
    );
    assert_eq!(
        closed.written_text("custody_unknown"),
        "the case's start panicked; it may still hold the devices"
    );
    assert!(closed.marker_text().contains("after the episode"));
    assert!(closed.get("case_exit").is_none(), "{closed:?}");

    let mut scene = Scene::new("close-start-held", LATENCY);
    let closed = scene.closed_with(Run::default(), vec![Tap::panic("get-experiment", 1)]);
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller failed: panic: a planted panic at get-experiment 1"
    );
    assert!(
        closed.get("custody_unknown").is_none(),
        "a panic behind the stored handle: cleanup ends the case: {closed:?}"
    );
    assert!(closed.get("case_exit").is_some(), "cleanup ended the case");
    assert_eq!(closed.code(), 1, "{closed:?}");
}

#[test]
fn the_receipt_of_a_refused_target_is_its_known_bytes() {
    let mut scene = Scene::new("close-known-bytes", LATENCY);
    let closed = scene.closed(Run {
        aws: refused_target(),
        ..Run::default()
    });
    let kernel = match crate::fis_support::member(
        &Value::Object(closed.section().clone()),
        &["timeouts", "kernel_nvme_io_timeout"],
    ) {
        Value::String(timeout) => format!("\"{}\"", timeout.to_str().expect("UTF-8")),
        Value::Null => "null".to_owned(),
        other => panic!("the kernel's timeout is a string or null, not {other:?}"),
    };
    let expected = format!(
        r#"{{
  "envelope": {{
    "section": "fis",
    "version": 1
  }},
  "fis": {{
    "abort": null,
    "action": "aws:ebs:volume-io-latency",
    "attachment": "single",
    "episode": "e1",
    "first_failure": "vol-0123456789abcdef0 is not tagged disposable",
    "profile": "fis-read-latency",
    "release_proof": false,
    "status": "NOT_STARTED",
    "targets": [
      "vol-0123456789abcdef0"
    ],
    "timeouts": {{
      "kernel_nvme_io_timeout": {kernel},
      "production_timeout_io_us": 30000000,
      "test_timeout_io_us": 1000000
    }},
    "verdict": "INVALID"
  }}
}}
"#
    );
    let written = closed.receipt.as_ref().expect("the receipt stands");
    assert_eq!(String::from_utf8_lossy(written), expected);
    assert_eq!(
        closed.out,
        "fis-read-latency: INVALID: vol-0123456789abcdef0 is not tagged disposable\n"
    );
    assert_eq!(
        closed.err,
        format!("receipt: {}\n", scene.receipt_path().display())
    );
}

#[test]
fn a_receipt_whose_removal_fails_behind_a_failed_write_stays_with_the_earlier_verdict() {
    let mut scene = Scene::new("close-unremoved", LATENCY);
    let delivered = store();
    let mut writes = scene.writes(Some(delivered));
    writes.signals = vec![(1, Signal::Terminate)];
    writes.refused = vec![2];
    writes.unremovable_at = Some(2);
    let served = Served {
        stale: true,
        ..Served::default()
    };
    scene.signals = Some(delivered);
    let closed = scene.served_over(Run::default(), Vec::new(), &writes, served);
    writes.unbar();
    assert_eq!(writes.receipt_writes(), 2);
    assert_eq!(closed.code(), 5, "{:?}", closed.result);
    assert_eq!(closed.text("verdict"), "INCONCLUSIVE");
    assert_eq!(
        closed.err,
        format!(
            "receipt unwritten: {}: [Errno 28] No space left on device\n",
            scene.receipt_path().display()
        )
    );
    if !writes.barred.get() {
        assert!(
            closed.receipt.is_none(),
            "a user the directory's mode does not bar removes the receipt"
        );
        return;
    }
    assert_eq!(
        closed.written_text("verdict"),
        "HELD",
        "the first write's receipt stays"
    );
    assert_eq!(
        writes.syncs_behind("receipt 2"),
        0,
        "a removal that failed is not synced"
    );
}

#[test]
fn an_interrupt_alone_is_named_by_its_own_number() {
    let mut scene = Scene::new("close-interrupt-run", LATENCY);
    let delivered = store();
    scene.signals = Some(delivered);
    let closed = scene.closed_with(
        Run::default(),
        vec![Tap::on(
            CREATE,
            1,
            When::Before,
            Act::Deliver(Signal::Interrupt),
        )],
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller was interrupted by signal 2"
    );

    let (closed, writes) = written_twice("close-interrupt-receipt", vec![(1, Signal::Interrupt)]);
    assert_eq!((closed.code(), writes), (5, 2), "{closed:?}");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller was interrupted by signal 2 during cleanup"
    );
}

const KILLED: &str = "the case's custody is unknown (after the episode): the lane was killed; its case may still hold the devices";

/// An episode whose first readiness sleep passes the clock's range: the case has started and the
/// arming is still ahead. With `stays`, the case ignores the abandon mark and is killed in cleanup, so
/// custody is unknown; else it ends at the mark and nothing is in doubt.
fn overflowed(label: &str, stays: bool, writes: impl FnOnce(&Scene) -> Writes) -> Closed {
    overflowed_under(label, stays, writes, Served::default())
}

fn overflowed_under(
    label: &str,
    stays: bool,
    writes: impl FnOnce(&Scene) -> Writes,
    served: Served,
) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    scene.poll = 1e300;
    scene.profile_set("ready_seconds", "10000000000");
    scene.profile_set("case_seconds", "1000000000000");
    let writes = writes(&scene);
    let lane = LanePlan::default();
    let closing = Closing {
        exit: if stays { -9 } else { 0 },
        ignore_abandon: stays,
        stays,
        ..Closing::of(&lane)
    };
    let run = Run {
        closing: Some(closing),
        lane,
        ..Run::default()
    };
    scene.served_over(run, Vec::new(), &writes, served)
}

fn sleep_overflow(closed: &Closed) {
    sleep_overflow_behind(closed);
    assert_eq!(closed.count("fis create-experiment-template"), 0);
}

fn sleep_overflow_behind(closed: &Closed) {
    let Err(Stopped::Failed(Failure::Overflow(sentence))) = &closed.result else {
        panic!("the sleep's overflow leaves the episode: {closed:?}");
    };
    assert!(
        sentence
            .to_string()
            .ends_with(" s passes the range of the clock's sleep"),
        "{sentence}"
    );
    assert!(closed.receipt.is_none(), "no receipt: {closed:?}");
    assert!(closed.out.is_empty(), "no verdict line: {:?}", closed.out);
}

#[test]
fn an_overflow_that_leaves_the_episode_writes_the_final_marker_where_custody_is_unknown() {
    let closed = overflowed("close-overflow-custody", true, |scene| scene.writes(None));
    sleep_overflow(&closed);
    assert_eq!(closed.marker_text(), KILLED);
    let Value::Object(record) = closed.marker_record() else {
        panic!("the marker is an object");
    };
    assert!(
        record.get("durable").is_none(),
        "a case in doubt alone: {record:?}"
    );
    assert!(closed.err.is_empty(), "{:?}", closed.err);

    let control = overflowed("close-overflow-custody-known", false, |scene| {
        scene.writes(None)
    });
    sleep_overflow(&control);
    assert!(
        control.marker.is_none(),
        "with nothing in doubt no marker is written: {control:?}"
    );
    assert!(control.err.is_empty(), "{:?}", control.err);
}

#[test]
fn an_overflow_with_nothing_in_doubt_leaves_a_marker_that_stands_as_it_was() {
    let standing = |scene: &Scene| {
        let marker = scene.marker();
        fs::create_dir_all(marker.parent().expect("the marker has a directory"))
            .expect("the custody directory is made");
        fs::write(&marker, "{}").expect("a marker stands before the episode");
        scene.writes(None)
    };
    let closed = overflowed("close-overflow-standing", false, standing);
    sleep_overflow(&closed);
    assert_eq!(
        closed.marker.as_deref(),
        Some(&b"{}"[..]),
        "the marker that stood is neither lifted nor written again"
    );
}

#[test]
fn an_overflow_ahead_of_the_arming_writes_its_final_marker_only_where_no_entry_stands() {
    let absent = overflowed("close-guard-absent", true, |scene| scene.writes(None));
    sleep_overflow(&absent);
    assert_eq!(absent.marker_text(), KILLED);
    assert!(absent.err.is_empty(), "{:?}", absent.err);

    let present = overflowed("close-guard-present", true, |scene| {
        let marker = scene.marker();
        fs::create_dir_all(marker.parent().expect("the marker has a directory"))
            .expect("the custody directory is made");
        fs::write(&marker, "{}").expect("an entry stands before the episode");
        scene.writes(None)
    });
    sleep_overflow(&present);
    assert_eq!(
        present.marker.as_deref(),
        Some(&b"{}"[..]),
        "the entry that stood keeps its bytes"
    );
    let shown = kestrike_tools::json::Text::from_os(present.marker_path.as_os_str());
    assert_eq!(
        present.err,
        format!("quarantine marker unwritten: {shown}: an entry stands at the marker's name\n")
    );

    let unread = overflowed("close-guard-unread", true, |scene| Writes {
        unlstat_at: Some(1),
        ..scene.writes(None)
    });
    sleep_overflow(&unread);
    assert!(
        unread.marker.is_none(),
        "behind a look that failed no marker is written: {unread:?}"
    );
    let shown = kestrike_tools::json::Text::from_os(unread.marker_path.as_os_str());
    let refused = std::io::Error::from_raw_os_error(libc::EACCES);
    let error = kestrike_tools::fis_controller::SystemError::of(&refused, &[&unread.marker_path]);
    assert_eq!(
        unread.err,
        format!("quarantine marker unwritten: {shown}: {error}\n")
    );
}

#[test]
fn a_final_marker_that_cannot_be_written_behind_an_overflow_is_named_on_standard_error() {
    let closed = overflowed("close-overflow-unwritten", true, |scene| Writes {
        marker_refused: true,
        ..scene.writes(None)
    });
    sleep_overflow(&closed);
    assert!(closed.marker.is_none(), "{closed:?}");
    assert_eq!(
        closed.err,
        format!(
            "quarantine marker unwritten: {}: [Errno 28] No space left on device\n",
            closed.marker_path.display()
        )
    );

    let control = overflowed("close-overflow-written", true, |scene| scene.writes(None));
    assert!(control.marker.is_some() && control.err.is_empty());

    let refusing = Served {
        err_broken: true,
        ..Served::default()
    };
    let unnamed = overflowed_under(
        "close-overflow-unwritten-unnamed",
        true,
        |scene| Writes {
            marker_refused: true,
            ..scene.writes(None)
        },
        refusing,
    );
    sleep_overflow(&unnamed);
    assert!(
        unnamed.marker.is_none() && unnamed.err.is_empty(),
        "a standard error that refuses the marker's line leaves the overflow as the episode's end: {unnamed:?}"
    );
}

/// A call limit of 3,000,000 s passes the range of a call's timeout at the first describe, whose
/// child the fake seam reports as started.
fn call_overflowed(
    label: &str,
    taps: Vec<Tap>,
) -> (Closed, &'static kestrike_tools::host_stop::Delivered) {
    let mut scene = Scene::new(label, LATENCY);
    scene.aws_seconds = 3_000_000.0;
    let marker = scene.marker();
    fs::create_dir_all(marker.parent().expect("the marker has a directory"))
        .expect("the custody directory is made");
    fs::write(&marker, "{}").expect("a marker stands before the episode");
    let delivered = store();
    scene.signals = Some(delivered);
    let closed = scene.closed_unheld(Run::default(), taps, &kestrike_tools::host_stop::Disk);
    (closed, delivered)
}

#[test]
fn a_signal_stored_beside_an_overflow_ends_in_the_marker_and_the_receipt_and_one_without_passes_out()
 {
    let (early, taken) = call_overflowed(
        "close-overflow-signal-early",
        vec![Tap::signal("call-start", 1, When::Before)],
    );
    assert_eq!(early.code(), 5, "{early:?}");
    assert_eq!(
        early.written_text("first_failure"),
        SIGNALLED,
        "a signal stored ahead of the start's read interrupts the start"
    );
    assert_eq!(taken.stored(), None, "the start's read took the signal");

    let (closed, delivered) = call_overflowed(
        "close-overflow-signal",
        vec![Tap::signal("call-start", 1, When::After)],
    );
    assert_eq!(closed.code(), 5, "{closed:?}");
    assert_eq!(
        (
            closed.written_text("verdict"),
            closed.written_text("first_failure"),
            closed.written_text("status")
        ),
        (
            "INCONCLUSIVE".to_owned(),
            SIGNALLED.to_owned(),
            "CONTROLLER_LOST".to_owned()
        ),
        "{closed:?}"
    );
    assert!(
        closed.marker.is_none(),
        "the marker's step ran and lifted the marker that stood"
    );
    assert_eq!(delivered.stored(), None, "the episode took its signal");
    assert_eq!(
        closed.count("ec2 describe-volumes"),
        0,
        "{:?}",
        closed.calls
    );

    let (quiet, delivered) = call_overflowed("close-overflow-quiet", Vec::new());
    let Err(Stopped::Failed(Failure::Overflow(sentence))) = &quiet.result else {
        panic!("the call's overflow leaves the episode: {quiet:?}");
    };
    assert_eq!(
        sentence.to_string(),
        "a call of 3000000 s passes the range of the call's timeout"
    );
    assert!(quiet.receipt.is_none() && quiet.out.is_empty() && quiet.err.is_empty());
    assert_eq!(quiet.marker.as_deref(), Some(&b"{}"[..]));
    assert_eq!(delivered.stored(), None);
    assert_eq!(quiet.count("ec2 describe-volumes"), 0, "{:?}", quiet.calls);
}

/// A run that the third describe ends behind the template's creation, so the arming marker stands
/// and the template with it. The case ignores the abandon mark and is killed in cleanup. With poll
/// and effect timeout past the clock's range, the sleep behind the first deletion call or the first
/// listing call that gets no reply leaves cleanup.
fn cleaned_behind_the_arming(label: &str, delete_failures: usize, list_failures: usize) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    scene.poll = 1e300;
    scene.contract = crate::fis_support::operator("10000000000");
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ignore_abandon: true,
        stays: true,
        ..Closing::of(&lane)
    };
    let run = Run {
        aws: Aws {
            volumes_later: Some((3, untagged())),
            delete_failures,
            list_failures,
            ..Aws::default()
        },
        closing: Some(closing),
        lane,
        ..Run::default()
    };
    scene.closed_over(run, Vec::new(), &kestrike_tools::host_stop::Disk)
}

fn durable(closed: &Closed) -> bool {
    let Value::Object(record) = closed.marker_record() else {
        panic!("the marker is an object");
    };
    record.get("durable") == Some(&Value::Bool(true))
}

/// An overflow that leaves cleanup behind the arming leaves a final marker as strong as the arming
/// marker: durable, and naming the template while its deletion is unconfirmed. With the deletion
/// confirmed and the listing behind it cut short, the marker stays durable and names the fault's
/// end. Control arm: a cleanup whose deletion and listing completed names the case's custody alone.
#[test]
fn an_overflow_that_leaves_cleanup_behind_the_arming_leaves_a_durable_final_marker() {
    let closed = cleaned_behind_the_arming("close-overflow-deletion", 1, 0);
    sleep_overflow_behind(&closed);
    assert_eq!(closed.count("fis delete-experiment-template"), 1);
    assert_eq!(closed.count("fis list-experiments"), 0);
    assert!(durable(&closed), "{:?}", closed.marker_record());
    let custody = closed.marker_text();
    assert!(
        custody.starts_with(
            "the FIS template EXT1 may remain and admits starts (after the episode); delete it or confirm the tag request=template-"
        ),
        "{custody}"
    );
    assert!(custody.ends_with(KILLED), "{custody}");
    assert!(closed.err.is_empty(), "{:?}", closed.err);

    let unlisted = cleaned_behind_the_arming("close-overflow-listing", 0, 1);
    sleep_overflow_behind(&unlisted);
    assert_eq!(unlisted.count("fis delete-experiment-template"), 1);
    assert_eq!(unlisted.count("fis list-experiments"), 1);
    assert!(durable(&unlisted), "{:?}", unlisted.marker_record());
    let custody = unlisted.marker_text();
    assert!(
        custody.starts_with("the FIS fault's end is unconfirmed (after the episode): experiment "),
        "{custody}"
    );
    assert!(!custody.contains("may remain"), "{custody}");
    assert!(custody.ends_with(KILLED), "{custody}");

    let deleted = cleaned_behind_the_arming("close-overflow-deletion-control", 0, 0);
    assert_eq!(deleted.code(), 4, "{deleted:?}");
    assert_eq!(deleted.count("fis list-experiments"), 1);
    assert_eq!(deleted.marker_text(), KILLED);
    assert!(!durable(&deleted), "{:?}", deleted.marker_record());
}

#[test]
fn a_case_whose_log_failed_to_close_is_ended_by_cleanup_and_one_in_doubt_holds_the_host() {
    let rows = [
        (libc::EBADF, false, false, true),
        (libc::EBADF, true, false, true),
        (libc::EBADF, true, true, true),
        (libc::EBADF, true, true, false),
        (libc::EIO, false, false, true),
    ];
    for (errno, ignores, stays, seeded) in rows {
        let row = format!("errno {errno}, ignores {ignores}, stays {stays}, seeded {seeded}");
        let failed = match errno {
            libc::EBADF => "the controller failed: OSError: [Errno 9] Bad file descriptor",
            _ => "the controller failed: OSError: [Errno 5] Input/output error",
        };
        let mut scene = Scene::new("close-shut-log", LATENCY);
        scene.plane.starts.close_fails = Some(errno);
        if seeded {
            let marker = scene.marker();
            fs::create_dir_all(marker.parent().expect("the marker has a directory"))
                .expect("the custody directory is made");
            fs::write(&marker, "{}").expect("a marker stands before the episode");
        }
        let lane = LanePlan::default();
        let closing = Closing {
            ignore_abandon: ignores,
            stays,
            ..Closing::of(&lane)
        };
        let closed = scene.closed(Run {
            lane,
            closing: Some(closing),
            ..Run::default()
        });
        let handle = scene.handle.clone().expect("the scene held the case");
        assert_eq!(
            scene.plane.starts.closed, 1,
            "{row}: the run closes the case's log once through the plane"
        );
        assert_eq!(closed.written_text("first_failure"), failed, "{row}");
        assert_eq!(closed.written_text("verdict"), "INCONCLUSIVE", "{row}");
        assert_eq!(closed.written_text("status"), "CONTROLLER_LOST", "{row}");
        assert_eq!(
            closed.out,
            format!("fis-read-latency: INCONCLUSIVE: {failed}\n"),
            "{row}"
        );
        assert_eq!(closed.calls, ["ec2 describe-volumes"], "{row}");
        assert_eq!(
            handle.output(b"").map_err(|error| error.raw_os_error()),
            Err(Some(libc::EBADF)),
            "{row}: the case has ended"
        );
        let written = closed.written();
        let exit = written.get("case_exit");
        if stays {
            assert_eq!(handle.signals(), ["SIGTERM", "SIGKILL"], "{row}");
            assert_eq!(exit, Some(&value("-9")), "{row}");
            assert_eq!(
                closed.written_text("custody_unknown"),
                "the lane was killed; its case may still hold the devices",
                "{row}"
            );
            assert_eq!(closed.marker_text(), KILLED, "{row}");
            let Value::Object(record) = closed.marker_record() else {
                panic!("{row}: the marker is an object");
            };
            assert!(
                record.get("durable").is_none(),
                "{row}: a case in doubt alone: {record:?}"
            );
            assert_eq!(
                closed.written_text("quarantine"),
                closed.marker_path.display().to_string(),
                "{row}"
            );
            assert_eq!(closed.code(), 4, "{row}");
            continue;
        }
        assert!(written.get("custody_unknown").is_none(), "{row}");
        assert!(
            closed.marker.is_none(),
            "{row}: the marker that stood is lifted"
        );
        assert!(written.get("quarantine").is_none(), "{row}");
        if ignores {
            assert_eq!(handle.signals(), ["SIGTERM"], "{row}");
            assert_eq!(exit, Some(&value("4")), "{row}");
            assert_eq!(closed.code(), 4, "{row}");
        } else {
            assert!(handle.signals().is_empty(), "{row}");
            assert_eq!(exit, Some(&value("1")), "{row}");
            assert_eq!(closed.code(), 1, "{row}");
        }
    }
}

#[test]
fn a_panic_in_the_close_of_the_case_s_log_behind_its_start_leaves_the_case_to_cleanup() {
    let mut scene = Scene::new("close-log-panics", LATENCY);
    let closed = scene.closed_with(Run::default(), vec![Tap::panic("lane-close", 1)]);
    let handle = scene.handle.clone().expect("the scene held the case");
    assert_eq!(
        closed.written_text("first_failure"),
        "the controller failed: panic: a planted panic at lane-close 1"
    );
    assert_eq!(
        closed.written_text("status"),
        "CONTROLLER_LOST",
        "{closed:?}"
    );
    assert_eq!(
        scene.plane.starts.log.len(),
        1,
        "the start returned its case"
    );
    assert_eq!(
        scene.plane.starts.closed, 0,
        "the panic came ahead of the close"
    );
    assert_eq!(
        closed.written().get("case_exit"),
        Some(&value("1")),
        "cleanup ended the case: {closed:?}"
    );
    assert!(handle.signals().is_empty(), "{:?}", handle.signals());
    assert!(
        closed.written().get("custody_unknown").is_none(),
        "{closed:?}"
    );
    assert!(closed.marker.is_none(), "the marker is lifted: {closed:?}");
    assert_eq!(closed.code(), 1, "{closed:?}");
}

#[test]
fn a_case_that_died_by_a_signal_or_left_custody_held_behind_a_failed_cleanup_holds_the_host() {
    use std::rc::Rc;

    let rows = [
        (
            -9,
            Some(
                "cleanup failed and the lane's supervisor died by signal 9; its case group may still hold the devices",
            ),
        ),
        (4, Some("cleanup failed and the case left custody held")),
        (1, None),
    ];
    for (code, reason) in rows {
        let mut scene = Scene::new("close-ended-unrecorded", LATENCY);
        let marker = scene.marker();
        fs::create_dir_all(marker.parent().expect("the marker has a directory"))
            .expect("the custody directory is made");
        fs::write(&marker, "{}").expect("a marker stands before the episode");
        let handle = scene.close(Closing::of(&LanePlan::default()));
        let writes = Writes {
            refused_paths: vec![scene.mark("abandoned")],
            ..scene.writes(None)
        };
        let refusals = Rc::clone(&writes.refusals);
        handle.beside(move |case, _| {
            if refusals.get() > 0 {
                case.end(code);
            }
            None
        });
        let closed = scene.closed_unheld(
            Run {
                aws: later_refused(),
                ..Run::default()
            },
            Vec::new(),
            &writes,
        );
        assert_eq!(
            writes.refusals.get(),
            1,
            "{code}: one abandon mark is refused"
        );
        assert_eq!(
            closed.written_text("cleanup_failure"),
            "OSError: [Errno 28] No space left on device",
            "{code}"
        );
        assert_eq!(
            handle.waits(),
            [],
            "{code}: cleanup failed ahead of every wait"
        );
        assert!(handle.signals().is_empty(), "{code}");
        let written = closed.written();
        assert!(written.get("case_exit").is_none(), "{code}: {written:?}");
        let Some(reason) = reason else {
            assert!(written.get("custody_unknown").is_none(), "{code}");
            assert!(closed.marker.is_none(), "{code}: the marker is lifted");
            assert!(written.get("quarantine").is_none(), "{code}");
            assert_eq!(closed.code(), 2, "{code}: {closed:?}");
            continue;
        };
        assert_eq!(closed.written_text("custody_unknown"), reason, "{code}");
        assert_eq!(
            closed.marker_text(),
            format!("the case's custody is unknown (after the episode): {reason}"),
            "{code}"
        );
        assert_eq!(
            closed.written_text("quarantine"),
            closed.marker_path.display().to_string(),
            "{code}"
        );
        assert_eq!(closed.code(), 4, "{code}: {closed:?}");
    }
}

fn waited(label: &str, case_seconds: &str, stays: bool) -> (Closed, Scene) {
    let mut scene = Scene::new(label, LATENCY);
    scene.profile_set("case_seconds", case_seconds);
    let lane = LanePlan::default();
    let closing = Closing {
        stays,
        ..Closing::of(&lane)
    };
    let run = Run {
        closing: Some(closing),
        lane,
        ..Run::default()
    };
    let closed = scene.closed(run);
    (closed, scene)
}

#[test]
fn a_case_wait_past_the_largest_float_leaves_the_episode_behind_cleanup_with_no_receipt() {
    let (closed, scene) = waited(
        "close-wait-overflow",
        &format!("1{}", "0".repeat(309)),
        true,
    );
    assert_eq!(
        closed.result,
        Err(Stopped::Failed(Failure::Overflow(
            kestrike_tools::json::Text::from("a wait's seconds pass the largest float")
        ))),
        "{closed:?}"
    );
    assert!(closed.receipt.is_none(), "no receipt: {closed:?}");
    assert!(closed.out.is_empty() && closed.err.is_empty(), "{closed:?}");
    let handle = scene.handle.as_ref().expect("the scene holds its case");
    assert_eq!(
        handle.waits(),
        [
            Some(std::time::Duration::from_secs(2)),
            Some(std::time::Duration::from_secs(100))
        ],
        "cleanup waits one effect timeout behind the abandon mark, then the lane's close"
    );
    assert_eq!(
        handle.signals(),
        Vec::<&str>::new(),
        "the case, which ends at the abandon mark alone, ended without a signal"
    );
    assert_eq!(
        crate::fis_support::listing(&scene.path("artifacts")),
        ["fis-e1.case.log", "fis-e1.ended"],
        "the case ended: its started and abandon marks are gone, and no receipt stands"
    );
    assert_eq!(closed.deleted, ["EXT1"], "{:?}", closed.calls);
    let behind: Vec<&str> = closed
        .calls
        .iter()
        .skip_while(|call| *call != "fis delete-experiment-template")
        .map(String::as_str)
        .collect();
    assert_eq!(
        behind,
        ["fis delete-experiment-template", "fis list-experiments"],
        "the template's deletion and the listing behind it"
    );
    let armed = closed.marker_text();
    assert!(
        armed.starts_with(
            "the FIS fault's end is unconfirmed (armed before the template's creation): "
        ),
        "the arming marker stands as it was: {armed}"
    );

    let (control, scene) = waited(
        "close-wait-largest",
        &format!("1{}", "0".repeat(308)),
        false,
    );
    assert_eq!(
        (control.code(), control.text("verdict")),
        (0, "HELD".to_owned()),
        "{control:?}"
    );
    let handle = scene.handle.as_ref().expect("the scene holds its case");
    assert_eq!(handle.waits(), [Some(std::time::Duration::MAX)]);
    assert!(control.receipt.is_some() && control.marker.is_none());
}

#[test]
fn a_case_wait_overflow_behind_a_killed_lane_keeps_the_durable_arming_marker() {
    let mut scene = Scene::new("close-wait-overflow-killed", LATENCY);
    scene.profile_set("case_seconds", &format!("1{}", "0".repeat(309)));
    let marker = scene.marker();
    let taps = vec![
        Tap::on(START, 1, When::Before, Act::Look(marker.clone())),
        Tap::on(
            "delete-experiment-template",
            1,
            When::Before,
            Act::Look(marker),
        ),
    ];
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ignore_abandon: true,
        stays: true,
        ..Closing::of(&lane)
    };
    let run = Run {
        closing: Some(closing),
        lane,
        ..Run::default()
    };
    let closed = scene.closed_with(run, taps);
    assert_eq!(
        closed.result,
        Err(Stopped::Failed(Failure::Overflow(
            kestrike_tools::json::Text::from("a wait's seconds pass the largest float")
        ))),
        "{closed:?}"
    );
    assert!(closed.receipt.is_none(), "no receipt: {closed:?}");
    let handle = scene.handle.as_ref().expect("the scene holds its case");
    assert_eq!(
        handle.signals(),
        ["SIGTERM", "SIGKILL"],
        "cleanup killed the lane, so the case's custody is the one doubt"
    );
    let [at_start, at_deletion] = closed.looked.as_slice() else {
        panic!("two looks at the marker: {:?}", closed.looked);
    };
    let armed = at_start
        .as_deref()
        .expect("the arming marker stood at the start");
    assert_eq!(
        at_deletion.as_deref(),
        Some(armed),
        "the run left the arming marker"
    );
    assert_eq!(
        closed.marker.as_deref(),
        Some(armed.as_bytes()),
        "the close-out leaves the arming marker byte for byte"
    );
    assert!(durable(&closed), "{:?}", closed.marker_record());
    assert!(closed.err.is_empty(), "{:?}", closed.err);
}

fn killed_behind_the_arming(label: &str, removed: bool, unlstat_at: Option<usize>) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    let mut taps = Vec::new();
    if removed {
        let remove = Act::Remove(scene.marker());
        taps.push(Tap::on(
            "delete-experiment-template",
            1,
            When::Before,
            remove,
        ));
    }
    scene.profile_set("case_seconds", &format!("1{}", "0".repeat(309)));
    let lane = LanePlan::default();
    let closing = Closing {
        exit: -9,
        ignore_abandon: true,
        stays: true,
        ..Closing::of(&lane)
    };
    let run = Run {
        closing: Some(closing),
        lane,
        ..Run::default()
    };
    let writes = Writes {
        unlstat_at,
        ..scene.writes(None)
    };
    let closed = scene.closed_over(run, taps, &writes);
    assert_eq!(
        closed.result,
        Err(Stopped::Failed(Failure::Overflow(
            kestrike_tools::json::Text::from("a wait's seconds pass the largest float")
        ))),
        "{closed:?}"
    );
    assert!(closed.receipt.is_none(), "no receipt: {closed:?}");
    closed
}

#[test]
fn an_arming_marker_that_vanished_behind_a_killed_lane_is_written_again_as_the_final_marker() {
    let vanished = killed_behind_the_arming("close-armed-vanished", true, None);
    assert_eq!(vanished.marker_text(), KILLED);
    assert!(!durable(&vanished), "{:?}", vanished.marker_record());
    assert!(vanished.err.is_empty(), "{:?}", vanished.err);

    let standing = killed_behind_the_arming("close-armed-standing", false, None);
    assert!(
        standing
            .marker_text()
            .contains("armed before the template's creation"),
        "the arming marker stands: {}",
        standing.marker_text()
    );
    assert!(durable(&standing), "{:?}", standing.marker_record());
    assert!(standing.err.is_empty(), "{:?}", standing.err);

    let unread = killed_behind_the_arming("close-armed-unread", true, Some(2));
    assert!(
        unread.marker.is_none(),
        "behind a look that failed no marker is written: {unread:?}"
    );
    let shown = kestrike_tools::json::Text::from_os(unread.marker_path.as_os_str());
    let refused = std::io::Error::from_raw_os_error(libc::EACCES);
    let error = kestrike_tools::fis_controller::SystemError::of(&refused, &[&unread.marker_path]);
    assert_eq!(
        unread.err,
        format!("quarantine marker unwritten: {shown}: {error}\n")
    );
}
