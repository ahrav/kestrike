use crate::fis_support::VOLUME;
use crate::fis_support::close_out::Closed;
use crate::fis_support::ending::Closing;
use crate::fis_support::episode::{Scene, multi_attach, volume};
use crate::fis_support::fis::{LanePlan, Lost, Plan};
use crate::fis_support::service::{Aws, Page, Run};
use crate::fis_support::value;

const MULTI: &str = "fis-read-latency-multi-attach";
const LATENCY: &str = "fis-read-latency";
const OTHER: &str = "arn:aws:ec2:us-east-1:111122223333:volume/vol-0other";

fn observing(observe: &[&'static str]) -> LanePlan {
    LanePlan {
        observe: observe.to_vec(),
        ..LanePlan::default()
    }
}

fn lost_start() -> Aws {
    Aws {
        start_lost: 1000,
        ..Aws::default()
    }
}

fn refused_retry(aws: Aws) -> Aws {
    let second = multi_attach(&[(
        "Attachments",
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    )]);
    Aws {
        volumes: vec![multi_attach(&[])],
        volumes_started: Some(vec![second]),
        start_lost: 1,
        ..aws
    }
}

fn running(seconds: f64) -> Plan {
    Plan {
        run_seconds: Some(seconds),
        ..Plan::default()
    }
}

fn page(token: &'static str, experiments: &[&'static str]) -> Page {
    Page {
        token,
        experiments: experiments.to_vec(),
        own_status: "running",
        ..Page::default()
    }
}

fn close_out(label: &str, profile: &str, run: Run) -> Closed {
    let mut scene = Scene::new(label, profile);
    scene.closed(run)
}

fn coded(closed: &Closed, code: u8, label: &str) {
    assert_eq!(
        closed.code(),
        code,
        "{label}: {:?} {}",
        closed.result,
        closed.err
    );
}

fn kept(closed: &Closed, label: &str) {
    assert!(
        closed.marker.is_some(),
        "{label}: the custody marker stays: {:?}",
        closed.result
    );
}

fn refused(label: &str, aws: Aws, plan: Plan) -> Closed {
    let closed = close_out(
        label,
        MULTI,
        Run {
            plan,
            aws: refused_retry(aws),
            lane: observing(&["timeout", "restored"]),
            ..Run::default()
        },
    );
    coded(&closed, 2, label);
    assert_eq!(closed.text("verdict"), "INVALID", "{label}");
    closed
}

fn listed_twin(status: &'static str) -> Aws {
    Aws {
        listed_twin_after_deletion: Some(status),
        ..Aws::default()
    }
}

fn failing_case(lane: LanePlan) -> (LanePlan, Option<Closing>) {
    let closing = Closing {
        credited: "false",
        failed: true,
        exit: 1,
        ..Closing::of(&lane)
    };
    (lane, Some(closing))
}

#[test]
fn an_unknown_start_is_discovered_with_retries_and_an_unconfirmed_fault_end_stops_the_campaign() {
    let closed = close_out(
        "close-unknown",
        LATENCY,
        Run {
            plan: Plan {
                lost: Some(Lost::Watch),
                ..Plan::default()
            },
            aws: Aws {
                list_failures: 2,
                ..lost_start()
            },
            ..Run::default()
        },
    );
    coded(&closed, 1, "discovered");
    assert_eq!(
        (closed.text("status"), closed.text("experiment_id")),
        ("HALTED".to_owned(), "EXP1".to_owned())
    );
}

#[test]
fn a_stop_refused_once_is_asked_for_again_in_cleanup() {
    let closed = close_out(
        "close-refused-once",
        LATENCY,
        Run {
            plan: Plan {
                stop_replies: vec![None],
                ..running(100.0)
            },
            lane: observing(&["restored"]),
            ..Run::default()
        },
    );
    coded(&closed, 1, "refused once");
    assert_eq!(closed.text("abort"), "stopped");
}

#[test]
fn an_unknown_start_that_lists_two_experiments_stays_unconfirmed_while_either_is() {
    let closed = close_out(
        "close-two-listed",
        LATENCY,
        Run {
            aws: Aws {
                start_lost: 1,
                volumes_later: Some((4, vec![volume(&[("Tags", "[]")])])),
                listed_status: "completed",
                listed_twins: true,
                ..Aws::default()
            },
            ..Run::default()
        },
    );
    let custody = closed.marker_text();
    assert!(custody.contains("experiment EXP0,"), "{custody}");
    assert!(!custody.contains("EXP1"), "{custody}");
}

#[test]
fn a_discovery_that_lists_only_another_experiment_keeps_the_controller_s_start_unconfirmed() {
    let arrangements = [
        (
            "foreign only",
            Aws {
                listed_foreign_only: true,
                ..lost_start()
            },
            vec!["EXP0", "the unlisted start tagged"],
        ),
        (
            "foreign only, template retained",
            Aws {
                listed_foreign_only: true,
                delete_failures: usize::MAX,
                ..lost_start()
            },
            vec![
                "template EXT1 may remain and admits starts",
                "the unlisted start tagged",
            ],
        ),
        (
            "foreign twins",
            Aws {
                listed_twins: true,
                listed_without_own: true,
                ..lost_start()
            },
            vec!["EXP0", "the unlisted start tagged"],
        ),
    ];
    for (label, aws, named) in arrangements {
        let closed = close_out(
            "close-foreign",
            LATENCY,
            Run {
                aws,
                ..Run::default()
            },
        );
        let custody = closed.marker_text();
        for part in named {
            assert!(custody.contains(part), "{label}: {part}: {custody}");
        }
    }
}

#[test]
fn a_discovered_experiment_that_already_ended_is_recorded_from_its_listed_state() {
    let closed = close_out(
        "close-listed-ended",
        LATENCY,
        Run {
            aws: Aws {
                start_lost: 1,
                volumes_later: Some((4, vec![volume(&[("Tags", "[]")])])),
                listed_status: "completed",
                ..Aws::default()
            },
            ..Run::default()
        },
    );
    coded(&closed, 2, "listed ended");
    assert_eq!(closed.text("verdict"), "INVALID");
}

fn twin(label: &str, run: Run) -> Closed {
    let mut scene = Scene::new(label, LATENCY);
    if run.aws.list_failures == usize::MAX {
        scene.aws_seconds = 2.0;
    }
    let closed = scene.closed(run);
    coded(&closed, 1, label);
    assert_eq!(closed.text("verdict"), "INCONCLUSIVE", "{label}");
    closed
}

#[test]
fn a_live_experiment_another_principal_started_from_the_template_keeps_the_quarantine() {
    let closed = twin(
        "close-twin",
        Run {
            aws: listed_twin("running"),
            ..Run::default()
        },
    );
    kept(&closed, "twin");

    let plans: [(&str, Aws); 6] = [
        (
            "unanswered",
            Aws {
                list_failures: usize::MAX,
                ..Aws::default()
            },
        ),
        (
            "without own",
            Aws {
                listed_without_own: true,
                ..Aws::default()
            },
        ),
        (
            "retained",
            Aws {
                delete_failures: usize::MAX,
                ..Aws::default()
            },
        ),
        (
            "malformed",
            Aws {
                listed_malformed: true,
                ..Aws::default()
            },
        ),
        ("ended twin", listed_twin("completed")),
        (
            "discovered own",
            Aws {
                start_lost: 1000,
                ..listed_twin("completed")
            },
        ),
    ];
    for (name, aws) in plans {
        let closed = twin(
            name,
            Run {
                aws,
                ..Run::default()
            },
        );
        kept(&closed, name);
    }

    let (lane, closing) = failing_case(LanePlan::default());
    twin(
        "close-contaminated",
        Run {
            aws: listed_twin("completed"),
            lane,
            closing,
            ..Run::default()
        },
    );

    let (lane, closing) = failing_case(observing(&[]));
    let closed = twin(
        "close-contaminated-twice",
        Run {
            plan: running(100.0),
            aws: listed_twin("completed"),
            lane,
            closing,
            ..Run::default()
        },
    );
    kept(&closed, "contaminated twice");

    let closed = twin(
        "close-unrestored-twin",
        Run {
            plan: Plan {
                volume_status: "impaired",
                ..Plan::default()
            },
            aws: listed_twin("running"),
            ..Run::default()
        },
    );
    let custody = closed.marker_text();
    assert!(custody.contains("EXP0"), "{custody}");

    let (lane, closing) = failing_case(LanePlan::default());
    let closed = twin(
        "close-unlisted-after-disproof",
        Run {
            aws: Aws {
                list_failures: usize::MAX,
                ..Aws::default()
            },
            lane,
            closing,
            ..Run::default()
        },
    );
    let custody = closed.marker_text();
    assert!(custody.contains("EXT1"), "{custody}");
    assert!(custody.contains("experiments"), "{custody}");
    assert!(!custody.contains("experiment EXP1"), "{custody}");

    let closed = close_out(
        "close-own-unended-twin",
        LATENCY,
        Run {
            plan: Plan {
                stop_refused: true,
                ..running(100.0)
            },
            aws: listed_twin("running"),
            lane: observing(&["restored"]),
            ..Run::default()
        },
    );
    coded(&closed, 1, "own unended twin");
    let custody = closed.marker_text();
    assert!(custody.contains("EXP1"), "{custody}");
    assert!(custody.contains("EXP0"), "{custody}");

    let closed = close_out(
        "close-own-unended-discovered",
        LATENCY,
        Run {
            plan: Plan {
                stop_refused: true,
                ..running(100.0)
            },
            aws: Aws {
                listed_twins: true,
                ..lost_start()
            },
            ..Run::default()
        },
    );
    coded(&closed, 1, "own unended discovered");
    let custody = closed.marker_text();
    assert!(custody.contains("EXP1"), "{custody}");
}

#[test]
fn a_lost_start_s_discovery_polls_until_a_listing_names_it() {
    let aws = Aws {
        list_empty_first: 2,
        ..Aws::default()
    };
    refused("close-lagging-listing", aws, running(60.0));
}

#[test]
fn a_discovered_start_is_asked_to_stop_in_any_live_state_and_named_in_any_state() {
    for state in [
        "pending",
        "initiating",
        "stopping",
        "completed",
        "failed",
        "stopped",
        "cancelled",
    ] {
        let aws = Aws {
            listed_status: state,
            ..Aws::default()
        };
        refused("close-listed-state", aws, running(60.0));
    }
}

#[test]
fn a_discovered_start_is_stopped_first_and_its_end_needs_the_volume_s_status() {
    let aws = Aws {
        listed_twins: true,
        ..Aws::default()
    };
    refused("close-own-first", aws, running(60.0));

    let plan = Plan {
        volume_status: "impaired",
        ..running(60.0)
    };
    let closed = refused("close-impaired", Aws::default(), plan);
    kept(&closed, "impaired");
}

#[test]
fn two_late_listed_experiments_under_the_start_s_token_bind_none() {
    let aws = Aws {
        discovery_pages: Some(vec![page("", &[])]),
        experiment_pages: Some(vec![page("", &["own", "twin"])]),
        ..Aws::default()
    };
    let closed = refused("close-late-twins", aws, running(60.0));
    kept(&closed, "late twins");
}

#[test]
fn a_refused_retry_whose_start_no_listing_confirms_reads_failed_to_inject() {
    let listings = [
        Aws {
            listed_foreign_only: true,
            ..Aws::default()
        },
        Aws {
            discovery_pages: Some(vec![page("", &[])]),
            experiment_pages: Some(vec![page("", &[])]),
            ..Aws::default()
        },
        Aws {
            list_failures: usize::MAX,
            ..Aws::default()
        },
    ];
    for aws in listings {
        let mut scene = Scene::new("close-refused-retry", MULTI);
        scene.aws_seconds = 2.0;
        let closed = scene.closed(Run {
            aws: refused_retry(aws),
            lane: observing(&["timeout", "restored"]),
            ..Run::default()
        });
        let unconfirmed = closed.text("start_unconfirmed");
        coded(&closed, 2, &unconfirmed);
        let tagged = format!("the unlisted start tagged {}", closed.text("start_token"));
        let custody = closed.marker_text();
        assert!(custody.contains(&tagged), "{unconfirmed}: {custody}");
    }
}

#[test]
fn a_lost_start_is_found_on_a_later_page_or_after_the_deletion_and_stopped() {
    let aws = Aws {
        discovery_pages: Some(vec![
            Page {
                next: Some("p2"),
                ..page("", &[])
            },
            page("p2", &["own"]),
        ]),
        ..Aws::default()
    };
    refused("close-later-page", aws, running(60.0));

    let aws = Aws {
        discovery_pages: Some(vec![page("", &[])]),
        experiment_pages: Some(vec![page("", &["own"])]),
        ..Aws::default()
    };
    let closed = refused("close-after-deletion", aws, running(60.0));
    kept(&closed, "after deletion");
}

#[test]
fn a_lost_start_s_discovery_reads_every_page_before_it_stops_the_experiments_listed() {
    let first = || Page {
        next: Some("p2"),
        ..page("", &["own"])
    };
    let aws = Aws {
        discovery_pages: Some(vec![first(), page("p2", &["foreign"])]),
        experiment_pages: Some(vec![Page {
            own_status: "stopped",
            ..page("", &["own", "foreign"])
        }]),
        ..Aws::default()
    };
    let closed = refused("close-every-page", aws, running(60.0));
    kept(&closed, "every page");

    let failing = Page {
        fail: true,
        ..page("p2", &[])
    };
    let aws = Aws {
        discovery_pages: Some(vec![first(), failing]),
        ..Aws::default()
    };
    refused("close-failed-page", aws, running(60.0));

    let malformed = Page {
        malformed: true,
        ..page("p2", &[])
    };
    let aws = Aws {
        discovery_pages: Some(vec![first(), malformed]),
        ..Aws::default()
    };
    refused("close-malformed-page", aws, running(60.0));
}

#[test]
fn a_refused_stop_of_a_discovered_start_is_asked_for_again() {
    let plan = Plan {
        stop_replies: vec![None],
        ..running(60.0)
    };
    refused("close-stop-again", Aws::default(), plan);

    let plan = Plan {
        stop_refused: true,
        ..running(60.0)
    };
    let closed = refused("close-stop-refused", Aws::default(), plan);
    kept(&closed, "stop refused");
}

#[test]
fn an_experiment_that_differs_from_the_controller_s_template_is_invalid_and_stopped() {
    let unconfirmed = "the FIS fault's end is unconfirmed";
    let closed = close_out(
        "close-discovered-unbound",
        LATENCY,
        Run {
            plan: Plan {
                mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
                ..running(100.0)
            },
            aws: lost_start(),
            ..Run::default()
        },
    );
    coded(&closed, 1, "discovered start");
    assert_eq!(closed.text("verdict"), "INCONCLUSIVE");
    let custody = closed.marker_text();
    assert!(custody.contains(unconfirmed), "{custody}");

    let closed = close_out(
        "close-m-unread",
        LATENCY,
        Run {
            plan: Plan {
                lost_first_gets: 1,
                ..running(100.0)
            },
            aws: lost_start(),
            ..Run::default()
        },
    );
    coded(&closed, 1, "m-unread");
    let custody = closed.marker_text();
    assert!(custody.contains(unconfirmed), "{custody}");
}

#[test]
fn a_malformed_telemetry_sample_reads_as_unanswered_and_cleanup_still_settles() {
    let rows = format!(
        r#"{{"VolumeStatuses": [{{"VolumeId": ["{VOLUME}"], "VolumeStatus": {{"Status": "ok"}}}}]}}"#
    );
    let closed = close_out(
        "close-keyed-by-list",
        LATENCY,
        Run {
            plan: Plan {
                status_raw: Some(Some(value(&rows))),
                ..Plan::default()
            },
            ..Run::default()
        },
    );
    coded(&closed, 1, "keyed by a list");
    assert_eq!(
        (closed.text("verdict"), closed.text("status")),
        ("INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned())
    );
    kept(&closed, "keyed by a list");
}

#[test]
fn lost_telemetry_failed_restoration_partial_injection_and_failed_start_earn_no_credit() {
    let closed = close_out(
        "close-failed-to-inject",
        LATENCY,
        Run {
            aws: Aws {
                start: false,
                ..Aws::default()
            },
            ..Run::default()
        },
    );
    coded(&closed, 1, "failed to inject");
    assert_eq!(closed.text("status"), "FAILED_TO_INJECT");
}

#[test]
fn an_experiment_or_a_case_that_outlives_its_time_is_stopped_and_earns_no_credit() {
    let closed = close_out(
        "close-outlived",
        LATENCY,
        Run {
            plan: running(100.0),
            ..Run::default()
        },
    );
    coded(&closed, 1, "outlived");
    assert_eq!(
        (closed.text("status"), closed.text("abort")),
        ("HALTED".to_owned(), "stopped".to_owned())
    );

    let lane = LanePlan {
        seconds: 40.0,
        ..LanePlan::default()
    };
    let mut scene = Scene::new("close-past-seconds", LATENCY);
    scene.aws_seconds = 1.0;
    for (key, new) in [("ready_seconds", "1"), ("case_seconds", "58")] {
        scene.profile_set(key, new);
    }
    let closing = Closing {
        ignore_abandon: true,
        ..Closing::of(&lane)
    };
    let closed = scene.closed(Run {
        lane,
        closing: Some(closing),
        ..Run::default()
    });
    coded(&closed, 4, "past its seconds");
    assert_eq!(closed.get("case_exit"), Some(&value("4")));
}
