use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::time::Duration;

use kestrike_tools::fis_controller::{
    Failure, Marks, Opening, Section, SystemError, observer, seconds, write_file,
};
use kestrike_tools::host_stop::{Interrupted, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};

use crate::fis_support::clock::Clock;
use crate::fis_support::ending::Closing;
use crate::fis_support::episode::{Scene, multi_attach, volume};
use crate::fis_support::fis::{LanePlan, Lost, Plan};
use crate::fis_support::service::{Aws, Cleaned, Page, Phase, Run};
use crate::fis_support::steps::Steps;
use crate::fis_support::{Scratch, VOLUME, delivered, operator, value};

const LIST: &str = "fis list-experiments";
const STOP: &str = "fis stop-experiment";
const GET: &str = "fis get-experiment";
const DELETE: &str = "fis delete-experiment-template";
const TEMPLATES: &str = "fis list-experiment-templates";
const MULTI: &str = "fis-read-latency-multi-attach";
const LATENCY: &str = "fis-read-latency";
const OTHER: &str = "arn:aws:ec2:us-east-1:111122223333:volume/vol-0other";

fn observing(observe: &[&'static str]) -> LanePlan {
    LanePlan {
        observe: observe.to_vec(),
        ..LanePlan::default()
    }
}

fn run_deadline(clock: &Clock, deadline: Option<f64>) -> f64 {
    let deadline = deadline.expect("the run's deadline stands");
    assert!(
        seconds(clock.now()) < deadline,
        "the run ended ahead of its deadline"
    );
    deadline
}

fn past_deadline(episode_deadline: Option<f64>, clock: &Clock) {
    let deadline = run_deadline(clock, episode_deadline);
    let left = deadline - seconds(clock.now());
    clock.advance(Duration::from_secs_f64(left + 1.0));
}

fn experiment_calls(calls: &[String]) -> Vec<String> {
    calls
        .iter()
        .filter(|call| *call == STOP || *call == GET)
        .cloned()
        .collect()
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

fn settled(cleaned: &Cleaned) {
    assert_eq!(cleaned.cleaned, Ok(()), "{:?}", cleaned.section);
    assert_eq!(
        cleaned.run_deadline, None,
        "cleanup clears the run's deadline"
    );
    cleaned.stops_named_listed_or_acknowledged();
}

#[test]
fn a_run_its_deadline_cut_gets_one_stop_request_in_cleanup_and_leaves_the_fault_end_unconfirmed() {
    for interrupted in [false, true] {
        let mut scene = Scene::new("clean-cut", LATENCY);
        let delivered = delivered();
        let cleaned = scene.cleaned_with(
            Run {
                phase: if interrupted {
                    Phase::Complete
                } else {
                    Phase::Neither
                },
                plan: Plan {
                    stop_refused: true,
                    ..running(1e6)
                },
                signal: interrupted.then_some(("get-experiment", 1, delivered)),
                ..Run::default()
            },
            |episode, clock| past_deadline(episode.deadlines().run(), clock),
        );
        settled(&cleaned);
        let mut made = experiment_calls(cleaned.during());
        made.dedup();
        let expected = if interrupted {
            vec![STOP, GET]
        } else {
            vec![STOP]
        };
        assert_eq!(
            made,
            expected,
            "interrupted {interrupted}: {:?}",
            cleaned.during()
        );
        assert_eq!(cleaned.count(STOP), 1, "one stop request");
        assert_eq!(
            cleaned.abort().as_deref(),
            Some("refused"),
            "no acceptance was seen"
        );
        assert!(
            cleaned.unconfirmed(),
            "interrupted {interrupted}: {:?}",
            cleaned.section
        );
    }
}

#[test]
fn a_run_deadline_that_passes_during_the_abandon_wait_still_cuts_cleanup_to_one_stop_request() {
    let mut scene = Scene::new("clean-abandon-cut", LATENCY);
    let lane = observing(&["restored"]);
    let closing = Closing {
        stays: true,
        ignore_abandon: true,
        ..Closing::of(&lane)
    };
    let mut crossed = (0.0, 0.0);
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Abandoned,
            lane,
            closing: Some(closing),
            ..accepted_unseen()
        },
        |episode, clock| {
            let deadline = run_deadline(clock, episode.deadlines().run());
            let left = deadline - seconds(clock.now()) - 0.5;
            clock.advance(Duration::from_secs_f64(left));
            crossed = (seconds(clock.now()), deadline);
        },
    );
    settled(&cleaned);
    let (abandoned, deadline) = crossed;
    assert!(
        abandoned < deadline,
        "the abandon wait starts ahead of the deadline"
    );
    let first = cleaned.times(DELETE)[0];
    assert!(
        first > deadline,
        "cleanup begins past the deadline the abandon wait crossed"
    );
    assert_eq!(cleaned.completed, Some(Ok(())));
    assert!(
        cleaned.get("case_exit").is_some(),
        "finish abandoned and ended the case"
    );
    assert_eq!(
        cleaned.abort().as_deref(),
        Some("issued"),
        "the accepted stop is not asked for again"
    );
    assert_eq!(
        experiment_calls(cleaned.during()),
        Vec::<String>::new(),
        "no wait once the deadline passed"
    );
    assert!(cleaned.unconfirmed());
}

#[test]
fn a_case_that_outlives_its_seconds_under_a_live_experiment_is_abandoned_and_cleanup_stops_the_fault()
 {
    let mut scene = Scene::new("clean-outlived", LATENCY);
    scene.profile_set("case_seconds", "1");
    let lane = LanePlan::default();
    let closing = Closing {
        stays: true,
        ignore_abandon: true,
        ..Closing::of(&lane)
    };
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Finish,
            plan: running(1e6),
            lane,
            closing: Some(closing),
            ..Run::default()
        },
        |episode, clock| past_deadline(episode.deadlines().run(), clock),
    );
    settled(&cleaned);
    assert_eq!(cleaned.completed, Some(Ok(())));
    assert_eq!(
        cleaned.behind_run(),
        &[] as &[String],
        "finish sent no call; the live experiment is cleanup's"
    );
    let fis: Vec<&String> = cleaned
        .during()
        .iter()
        .filter(|call| call.starts_with("fis "))
        .collect();
    assert_eq!(fis, [STOP, DELETE, LIST], "{:?}", cleaned.during());
    assert!(cleaned.unconfirmed());
}

#[test]
fn a_lost_start_s_discovery_in_cleanup_ends_with_the_run_deadline() {
    let mut scene = Scene::new("clean-discovery-deadline", LATENCY);
    scene.contract = operator("3");
    scene.aws_seconds = 0.5;
    let mut at = (0.0, 0.0);
    let cleaned = scene.cleaned_with(
        Run {
            aws: Aws {
                list_failures: usize::MAX,
                ..lost_start()
            },
            ..Run::default()
        },
        |episode, clock| {
            let deadline = run_deadline(clock, episode.deadlines().run());
            let left = deadline - seconds(clock.now()) - 1.0;
            clock.advance(Duration::from_secs_f64(left));
            at = (seconds(clock.now()), deadline);
        },
    );
    settled(&cleaned);
    let (begun, deadline) = at;
    assert_eq!(cleaned.text("start_unconfirmed"), "no listing answered");
    let deleted = cleaned.times(DELETE);
    assert!(
        deleted[0] - begun < 2.0,
        "the discovery ended with the run deadline: {deleted:?}"
    );
    assert!(
        deleted[0] > deadline,
        "the deletion runs past the run's deadline"
    );
    assert!(
        cleaned.limits(DELETE)[0] > Duration::ZERO,
        "the cleared deadline cuts no call"
    );
    assert_eq!(cleaned.deleted, ["EXT1"]);
}

#[test]
fn cleanup_cuts_every_call_at_the_window_s_deadline() {
    let mut scene = Scene::new("clean-window-cut", LATENCY);
    scene.aws_seconds = 1.5;
    let mut standing = None;
    let cleaned = scene.cleaned_with(
        Run {
            aws: Aws {
                create_lost: 1000,
                list_templates_lost: 1,
                hang: vec![
                    ("list-experiment-templates", 1.2),
                    ("delete-experiment-template", 1.4),
                ],
                ..Aws::default()
            },
            ..Run::default()
        },
        |episode, clock| standing = Some(run_deadline(clock, episode.deadlines().run())),
    );
    assert!(
        standing.is_some(),
        "cleanup began with the run's deadline standing"
    );
    settled(&cleaned);
    assert_eq!(
        cleaned.text("template_unconfirmed"),
        cleaned.text("template_token")
    );
    assert!(cleaned.unconfirmed());
}

#[test]
fn an_unknown_start_is_discovered_with_retries_and_an_unconfirmed_fault_end_stops_the_campaign() {
    let mut scene = Scene::new("clean-unknown", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            lost: Some(Lost::Watch),
            ..Plan::default()
        },
        aws: Aws {
            list_failures: 2,
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(
        (cleaned.text("status"), cleaned.text("experiment_id")),
        ("HALTED".to_owned(), "EXP1".to_owned())
    );
    assert_eq!(cleaned.count(LIST), 4, "{:?}", cleaned.calls);
    assert!(cleaned.count(STOP) > 0);
    assert_eq!(cleaned.abort().as_deref(), Some("issued"));
    assert!(cleaned.unconfirmed(), "{:?}", cleaned.section);

    let mut scene = Scene::new("clean-unstarted", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            start: false,
            ..Aws::default()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(
        cleaned.ran.is_none(),
        "the run records its failure and returns"
    );
    assert_eq!(cleaned.text("status"), "FAILED_TO_INJECT");
    let listings = cleaned.count(LIST);
    assert!(
        (1..=42).contains(&listings),
        "{listings}: one discovery window"
    );
    assert_eq!(
        cleaned.get("abort"),
        Some(&Value::Null),
        "an empty listing stops nothing"
    );
    assert_eq!(cleaned.count(STOP), 0, "the listing names nothing to stop");
    assert!(cleaned.unconfirmed());
    assert_eq!(cleaned.text("start_unconfirmed"), "no experiment listed");
}

#[test]
fn a_stop_refused_once_is_asked_for_again_in_cleanup() {
    let mut scene = Scene::new("clean-refused-once", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            stop_replies: vec![None],
            ..running(100.0)
        },
        lane: observing(&["restored"]),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.abort().as_deref(), Some("stopped"));
    assert_eq!(
        cleaned.count(STOP),
        2,
        "the refused stop was asked for again"
    );
    assert_eq!(experiment_calls(cleaned.during())[0], STOP);
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );
}

#[test]
fn an_unknown_start_that_lists_two_experiments_stays_unconfirmed_while_either_is() {
    let mut scene = Scene::new("clean-two-listed", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            start_lost: 1,
            volumes_later: Some((4, vec![volume(&[("Tags", "[]")])])),
            listed_status: "completed",
            listed_twins: true,
            ..Aws::default()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(cleaned.unconfirmed(), "{:?}", cleaned.section);
    assert_eq!(cleaned.strings("experiment_ids"), ["EXP0", "EXP1"]);
    assert_eq!(
        cleaned.text("experiment_id"),
        "EXP1",
        "the receipt's experiment is the controller's own start"
    );
    assert_eq!(
        cleaned.text("status"),
        "COMPLETED",
        "the run status follows the controller's own start"
    );
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(
        cleaned.stopped.len() > 1,
        "the stop stayed refused and was asked again"
    );
    assert!(
        cleaned.stopped.iter().all(|id| id == "EXP0"),
        "the live experiment alone: {:?}",
        cleaned.stopped
    );
}

#[test]
fn a_discovery_that_lists_only_another_experiment_keeps_the_controller_s_start_unconfirmed() {
    let mut scene = Scene::new("clean-foreign-only", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            listed_foreign_only: true,
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(cleaned.unconfirmed(), "{:?}", cleaned.section);
    assert_eq!(
        cleaned.text("start_unconfirmed"),
        "the controller's own start was never listed"
    );
    assert_eq!(cleaned.strings("experiment_ids"), ["EXP0"]);
    assert!(
        cleaned.get("experiment_id").is_none(),
        "the receipt names no experiment the controller never saw"
    );
    assert_eq!(cleaned.text("status"), "FAILED_TO_INJECT");
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);

    let mut scene = Scene::new("clean-foreign-twins", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            listed_twins: true,
            listed_without_own: true,
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(
        !cleaned.stopped.is_empty(),
        "the live listed EXP0 is asked to stop"
    );
    assert!(cleaned.stopped.iter().all(|id| id == "EXP0"));
    assert_eq!(cleaned.abort().as_deref(), Some("refused"));
    assert_eq!(
        cleaned.text("start_unconfirmed"),
        "the controller's own start was never listed"
    );
}

#[test]
fn a_discovered_experiment_that_already_ended_is_recorded_from_its_listed_state() {
    let mut scene = Scene::new("clean-listed-ended", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            start_lost: 1,
            volumes_later: Some((4, vec![volume(&[("Tags", "[]")])])),
            listed_status: "completed",
            ..Aws::default()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.text("verdict"), "INVALID");
    assert_eq!(
        (cleaned.text("experiment_id"), cleaned.text("status")),
        ("EXP1".to_owned(), "COMPLETED".to_owned())
    );
    assert_eq!(cleaned.count(STOP), 0);
    assert_eq!(cleaned.get("abort"), Some(&Value::Null));
}

fn refused(label: &str, aws: Aws, plan: Plan) -> Cleaned {
    let mut scene = Scene::new(label, MULTI);
    let cleaned = scene.cleaned(Run {
        plan,
        aws: refused_retry(aws),
        lane: observing(&["timeout", "restored"]),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.text("verdict"), "INVALID", "{:?}", cleaned.section);
    assert!(
        cleaned
            .text("first_failure")
            .contains("2 attachments under a Multi-Attach profile"),
        "{:?}",
        cleaned.section
    );
    cleaned
}

fn outcome(cleaned: &Cleaned) -> (String, String, Option<String>) {
    (
        cleaned.text("experiment_id"),
        cleaned.text("status"),
        cleaned.abort(),
    )
}

#[test]
fn a_lost_start_s_discovery_polls_until_a_listing_names_it() {
    let aws = Aws {
        list_empty_first: 2,
        ..Aws::default()
    };
    let cleaned = refused("clean-lagging-listing", aws, running(60.0));
    assert_eq!(
        cleaned.before(LIST, STOP),
        3,
        "two empty listings preceded the one that named the start"
    );
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(
        outcome(&cleaned),
        ("EXP1".into(), "HALTED".into(), Some("stopped".into()))
    );
    assert!(
        cleaned.get("start_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );
}

#[test]
fn a_discovered_start_is_asked_to_stop_in_any_live_state_and_named_in_any_state() {
    for state in ["pending", "initiating", "stopping"] {
        let aws = Aws {
            listed_status: state,
            ..Aws::default()
        };
        let cleaned = refused("clean-live-state", aws, running(60.0));
        assert_eq!(cleaned.stopped, ["EXP1"], "{state}");
        assert_eq!(
            outcome(&cleaned),
            ("EXP1".into(), "HALTED".into(), Some("stopped".into()))
        );
        assert!(
            cleaned.get("fault_end_unconfirmed").is_none(),
            "{state}: {:?}",
            cleaned.section
        );
    }
    for (state, status) in [
        ("completed", "COMPLETED"),
        ("failed", "FAILED_TO_INJECT"),
        ("stopped", "HALTED"),
        ("cancelled", "HALTED"),
    ] {
        let aws = Aws {
            listed_status: state,
            ..Aws::default()
        };
        let cleaned = refused("clean-ended-state", aws, running(60.0));
        assert_eq!(cleaned.stopped, Vec::<String>::new(), "{state}");
        assert_eq!(
            outcome(&cleaned),
            ("EXP1".into(), status.into(), None),
            "{state}"
        );
        assert_eq!(
            cleaned.strings("volume_status"),
            ["ok"],
            "the volume's status confirmed the end"
        );
        assert!(
            cleaned.get("fault_end_unconfirmed").is_none(),
            "{state}: {:?}",
            cleaned.section
        );
    }
}

#[test]
fn a_discovered_start_is_stopped_first_and_its_end_needs_the_volume_s_status() {
    let aws = Aws {
        listed_twins: true,
        ..Aws::default()
    };
    let cleaned = refused("clean-own-first", aws, running(60.0));
    assert_eq!(
        cleaned.strings("experiment_ids"),
        ["EXP0", "EXP1"],
        "the other experiment is listed first"
    );
    assert_eq!(
        cleaned.stopped[0], "EXP1",
        "the controller's own start is asked to stop first"
    );
    assert!(cleaned.stopped.iter().any(|id| id == "EXP0"));
    assert_eq!(cleaned.text("experiment_id"), "EXP1");
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.unconfirmed());

    let plan = Plan {
        volume_status: "impaired",
        ..running(60.0)
    };
    let cleaned = refused("clean-impaired", Aws::default(), plan);
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(cleaned.abort().as_deref(), Some("stopped"));
    assert_eq!(cleaned.strings("volume_status"), ["impaired"]);
    assert!(cleaned.unconfirmed());
}

#[test]
fn two_late_listed_experiments_under_the_start_s_token_bind_none() {
    let aws = Aws {
        discovery_pages: Some(vec![page("", &[])]),
        experiment_pages: Some(vec![page("", &["own", "twin"])]),
        ..Aws::default()
    };
    let cleaned = refused("clean-late-twins", aws, running(60.0));
    assert!(
        cleaned.get("experiment_id").is_none(),
        "{:?}",
        cleaned.section
    );
    assert_eq!(cleaned.stopped, Vec::<String>::new());
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP1", "EXP2"]);
    assert_eq!(cleaned.text("start_unconfirmed"), "no experiment listed");
    assert!(cleaned.unconfirmed());
}

#[test]
fn a_refused_retry_whose_start_no_listing_confirms_reads_failed_to_inject() {
    let listings = [
        (
            "the controller's own start was never listed",
            Aws {
                listed_foreign_only: true,
                ..Aws::default()
            },
        ),
        (
            "no experiment listed",
            Aws {
                discovery_pages: Some(vec![page("", &[])]),
                experiment_pages: Some(vec![page("", &[])]),
                ..Aws::default()
            },
        ),
        (
            "no listing answered",
            Aws {
                list_failures: usize::MAX,
                ..Aws::default()
            },
        ),
    ];
    for (unconfirmed, aws) in listings {
        let mut scene = Scene::new("clean-refused-retry", MULTI);
        scene.aws_seconds = 2.0;
        let cleaned = scene.cleaned(Run {
            aws: refused_retry(aws),
            lane: observing(&["timeout", "restored"]),
            ..Run::default()
        });
        settled(&cleaned);
        assert_eq!(cleaned.text("verdict"), "INVALID", "{unconfirmed}");
        assert_eq!(cleaned.seen.starts, 1, "no start after the refusal");
        assert_eq!(cleaned.text("status"), "FAILED_TO_INJECT", "{unconfirmed}");
        assert_eq!(cleaned.text("start_unconfirmed"), unconfirmed);
        assert!(cleaned.get("experiment_id").is_none(), "{unconfirmed}");
        assert!(cleaned.unconfirmed(), "{unconfirmed}");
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
    let cleaned = refused("clean-later-page", aws, running(60.0));
    assert!(
        cleaned.seen.page_tokens.iter().any(|token| token == "p2"),
        "the second page was read"
    );
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(
        (cleaned.text("experiment_id"), cleaned.abort()),
        ("EXP1".into(), Some("stopped".into()))
    );
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );

    let aws = Aws {
        discovery_pages: Some(vec![page("", &[])]),
        experiment_pages: Some(vec![page("", &["own"])]),
        ..Aws::default()
    };
    let cleaned = refused("clean-after-deletion", aws, running(60.0));
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(
        (cleaned.text("experiment_id"), cleaned.text("status")),
        ("EXP1".into(), "HALTED".into())
    );
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP1"]);
    assert!(cleaned.unconfirmed());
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
    let cleaned = refused("clean-every-page", aws, running(60.0));
    assert_eq!(
        cleaned.before(LIST, STOP),
        2,
        "both pages were read before the first stop"
    );
    assert_eq!(cleaned.seen.page_tokens[..2], ["-", "p2"]);
    assert_eq!(
        cleaned.stopped[0], "EXP1",
        "the controller's own start is asked to stop first"
    );
    assert!(
        cleaned.stopped.iter().any(|id| id == "EXP0"),
        "the later page's experiment is asked to stop"
    );
    assert_eq!(cleaned.text("experiment_id"), "EXP1");
    assert_eq!(cleaned.strings("experiment_ids"), ["EXP1", "EXP0"]);
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.unconfirmed());

    let aws = Aws {
        discovery_pages: Some(vec![first(), page("p2", &["foreign"])]),
        experiment_pages: Some(vec![Page {
            own_status: "stopped",
            ..page("", &["own"])
        }]),
        ..Aws::default()
    };
    let cleaned = refused("clean-every-page-unlisted", aws, running(60.0));
    assert!(cleaned.stopped.iter().any(|id| id == "EXP0"));
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.unconfirmed());

    let failing = Page {
        fail: true,
        ..page("p2", &[])
    };
    let aws = Aws {
        discovery_pages: Some(vec![first(), failing]),
        ..Aws::default()
    };
    let cleaned = refused("clean-failed-page", aws, running(60.0));
    assert!(
        cleaned.seen.page_tokens.iter().any(|token| token == "p2"),
        "the second page was asked for"
    );
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(
        (cleaned.text("experiment_id"), cleaned.abort()),
        ("EXP1".into(), Some("stopped".into()))
    );
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );

    let malformed = Page {
        malformed: true,
        ..page("p2", &[])
    };
    let aws = Aws {
        discovery_pages: Some(vec![first(), malformed]),
        ..Aws::default()
    };
    let cleaned = refused("clean-malformed-page", aws, running(60.0));
    assert_eq!(
        cleaned.before(LIST, STOP),
        2,
        "the listing that named the start ended at its unreadable page"
    );
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert_eq!(
        (cleaned.text("experiment_id"), cleaned.abort()),
        ("EXP1".into(), Some("stopped".into()))
    );
}

#[test]
fn a_refused_stop_of_a_discovered_start_is_asked_for_again() {
    let plan = Plan {
        stop_replies: vec![None],
        ..running(60.0)
    };
    let cleaned = refused("clean-stop-again", Aws::default(), plan);
    assert_eq!(cleaned.stopped, ["EXP1", "EXP1"]);
    assert_eq!(cleaned.abort().as_deref(), Some("stopped"));
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );

    let plan = Plan {
        stop_refused: true,
        ..running(60.0)
    };
    let cleaned = refused("clean-stop-refused", Aws::default(), plan);
    assert!(cleaned.stopped.len() > 1);
    assert!(cleaned.stopped.iter().all(|id| id == "EXP1"));
    assert_eq!(
        outcome(&cleaned),
        ("EXP1".into(), "HALTED".into(), Some("refused".into()))
    );
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP1"]);
    assert!(cleaned.unconfirmed());
}

fn twin(label: &str, run: Run) -> Cleaned {
    let mut scene = Scene::new(label, LATENCY);
    if run.aws.list_failures == usize::MAX {
        scene.aws_seconds = 2.0;
    }
    let cleaned = scene.cleaned(run);
    settled(&cleaned);
    assert_eq!(
        cleaned.text("verdict"),
        "INCONCLUSIVE",
        "{label}: {:?}",
        cleaned.section
    );
    assert!(cleaned.unconfirmed(), "{label}: {:?}", cleaned.section);
    cleaned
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
fn a_live_experiment_another_principal_started_from_the_template_keeps_the_quarantine() {
    let cleaned = twin(
        "clean-twin",
        Run {
            aws: listed_twin("running"),
            ..Run::default()
        },
    );
    assert!(cleaned.text("first_failure").contains("EXP0"));
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert_eq!(
        cleaned.text("experiment_id"),
        "EXP1",
        "the controller's own start stands in the receipt"
    );
    assert_eq!(
        cleaned.strings("volume_status"),
        ["ok"],
        "the contract's volumes read ok"
    );
    assert_eq!(cleaned.restoration, Some(true));
    let last_listing = cleaned
        .calls
        .iter()
        .rposition(|call| call == LIST)
        .expect("a listing");
    let deletion = cleaned
        .calls
        .iter()
        .position(|call| call == DELETE)
        .expect("a deletion");
    assert!(deletion < last_listing, "the listing follows the deletion");
    let polls = cleaned
        .during()
        .iter()
        .filter(|call| *call == "ec2 describe-volume-status");
    assert_eq!(
        polls.count(),
        0,
        "no restoration poll runs behind the deletion"
    );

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
        twin(
            name,
            Run {
                aws,
                ..Run::default()
            },
        );
    }

    let (lane, closing) = failing_case(LanePlan::default());
    let cleaned = twin(
        "clean-contaminated",
        Run {
            aws: listed_twin("completed"),
            lane,
            closing,
            ..Run::default()
        },
    );
    assert!(cleaned.text("first_failure").contains("EXP0"));
    assert!(
        cleaned.text("diagnostic").contains("uncredited"),
        "the case's failure is the diagnostic"
    );

    let (lane, closing) = failing_case(observing(&[]));
    let cleaned = twin(
        "clean-contaminated-twice",
        Run {
            plan: running(100.0),
            aws: listed_twin("completed"),
            lane,
            closing,
            ..Run::default()
        },
    );
    let first = cleaned.text("first_failure");
    assert!(
        first.contains("before the case observed a timeout")
            || first.contains("without an observed timeout"),
        "{first}"
    );
    assert!(cleaned.text("diagnostic").contains("uncredited"));
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.get("first_timeout").is_none());
    match cleaned.get("effect_window") {
        Some(Value::Object(window)) => assert!(window.get("start_ordinal").is_some()),
        other => panic!("an effect window, not {other:?}"),
    }

    let cleaned = twin(
        "clean-unrestored-twin",
        Run {
            plan: Plan {
                volume_status: "impaired",
                ..Plan::default()
            },
            aws: listed_twin("running"),
            ..Run::default()
        },
    );
    assert!(cleaned.text("first_failure").contains("not restored"));
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);

    let (lane, closing) = failing_case(LanePlan::default());
    let cleaned = twin(
        "clean-unlisted-after-disproof",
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
    assert!(cleaned.text("first_failure").contains("not listed"));
    assert!(cleaned.text("diagnostic").contains("uncredited"));
    assert!(
        cleaned
            .text("template_experiments_unconfirmed")
            .contains("not listed")
    );

    let mut scene = Scene::new("clean-own-unended-twin", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            stop_refused: true,
            ..running(100.0)
        },
        aws: listed_twin("running"),
        lane: observing(&["restored"]),
        ..Run::default()
    });
    settled(&cleaned);
    assert!(
        !cleaned.terminal,
        "the controller's own experiment was never seen to end"
    );
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-own-unended-discovered", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            stop_refused: true,
            ..running(100.0)
        },
        aws: Aws {
            listed_twins: true,
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    let mut unconfirmed = cleaned.strings("unconfirmed_experiments");
    unconfirmed.sort();
    assert_eq!(unconfirmed, ["EXP0", "EXP1"]);
}

#[test]
fn a_listing_of_another_shape_in_cleanup_counts_as_unanswered() {
    let mut scene = Scene::new("clean-shape-start", LATENCY);
    scene.contract = operator("1");
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            listed_raw: Some(value(
                r#"{"experiments": [{"id": "EXP1", "tags": null, "state": "running"}]}"#,
            )),
            templates_raw: Some(value(r#"{"experimentTemplates": []}"#)),
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.text("start_unconfirmed"), "no listing answered");
    assert_eq!(
        cleaned.text("status"),
        "FAILED_TO_INJECT",
        "a sent, unconfirmed start"
    );
    assert!(
        cleaned.during().iter().any(|call| call == DELETE),
        "cleanup went on to the deletion"
    );
    assert!(cleaned.unconfirmed());
    assert!(
        cleaned.before(LIST, DELETE) > 1,
        "the unreadable listing was retried"
    );

    let mut scene = Scene::new("clean-shape-creation", LATENCY);
    scene.contract = operator("1");
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            create_lost: 1000,
            listed_raw: Some(value(r#"{"experiments": []}"#)),
            templates_raw: Some(value(
                r#"{"experimentTemplates": [{"tags": null}, {"id": 1}]}"#,
            )),
            ..Aws::default()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(
        cleaned.during().first().map(String::as_str),
        Some(TEMPLATES),
        "cleanup's reconciliation makes no call"
    );
    assert_eq!(
        cleaned.text("template_unconfirmed"),
        cleaned.text("template_token")
    );
    assert!(cleaned.unconfirmed());
    assert!(
        cleaned.count(TEMPLATES) > 1,
        "the unreadable listing was retried"
    );
    assert!(
        cleaned.get("case_exit").is_some(),
        "the case was still abandoned"
    );
}

fn unhashable() -> Option<Option<Value>> {
    let rows = format!(
        r#"{{"VolumeStatuses": [{{"VolumeId": ["{VOLUME}"], "VolumeStatus": {{"Status": "ok"}}}}]}}"#
    );
    Some(Some(value(&rows)))
}

const UNHASHABLE: &str =
    "Unreadable: the volume status row's VolumeId ['vol-0123456789abcdef0'] is unhashable";

#[test]
fn an_experiment_that_differs_from_the_controller_s_template_is_invalid_and_stopped() {
    let mutated = || vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))];
    let mut scene = Scene::new("clean-discovered-unbound", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            mutated: mutated(),
            ..running(100.0)
        },
        aws: lost_start(),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(
        cleaned.text("verdict"),
        "INCONCLUSIVE",
        "{:?}",
        cleaned.section
    );
    assert_eq!(cleaned.strings("unbound_targets"), [OTHER]);
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-m-unread", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            lost_first_gets: 1,
            ..running(100.0)
        },
        aws: lost_start(),
        ..Run::default()
    });
    settled(&cleaned);
    assert!(cleaned.text("binding_unconfirmed").contains("never read"));
    assert!(cleaned.unconfirmed());
    assert_eq!(
        cleaned.abort().as_deref(),
        Some("stopped"),
        "the stop went first and was seen through"
    );

    let mut scene = Scene::new("clean-m-slow-read", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: running(100.0),
        aws: Aws {
            hang: vec![("get-experiment", 3.0)],
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(
        cleaned.count(STOP) > 0,
        "the live discovered experiment was asked to stop"
    );
    assert_eq!(
        cleaned.before(GET, STOP),
        0,
        "the stop goes ahead of the slow read"
    );
    let abort = cleaned.abort();
    assert!(
        matches!(abort.as_deref(), Some("issued" | "stopped")),
        "{abort:?}"
    );
    let opened = cleaned.times(STOP)[0];
    for (at, limit) in cleaned.times(GET).iter().zip(cleaned.limits(GET)) {
        assert!(
            at + limit.as_secs_f64() <= opened + 2.01,
            "each read stands inside the one window: {at} + {limit:?} past {opened}"
        );
    }

    let mut scene = Scene::new("clean-shared-window", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: running(100.0),
        aws: Aws {
            listed_twins: true,
            experiment_pages: Some(vec![page("", &[])]),
            hang: vec![("stop-experiment", 1.8)],
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    let (times, limits) = (cleaned.times(STOP), cleaned.limits(STOP));
    assert!(times.len() > 1, "{:?}", cleaned.stopped);
    for (at, limit) in times.iter().zip(limits) {
        assert!(
            at + limit.as_secs_f64() <= times[0] + 2.01,
            "each stop stands inside the one window: {at} + {limit:?}"
        );
    }
}

#[test]
fn a_malformed_telemetry_sample_reads_as_unanswered_and_cleanup_still_settles() {
    let mut scene = Scene::new("clean-keyed-by-list", LATENCY);
    let cleaned = scene.cleaned(Run {
        plan: Plan {
            status_raw: unhashable(),
            ..Plan::default()
        },
        ..Run::default()
    });
    assert!(
        matches!(cleaned.completed, Some(Err(_))),
        "{:?}",
        cleaned.completed
    );
    settled(&cleaned);
    assert_eq!(
        (cleaned.text("verdict"), cleaned.text("status")),
        ("INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned())
    );
    assert_eq!(cleaned.text("cleanup_failure"), UNHASHABLE);
    assert!(cleaned.unconfirmed());
    assert_eq!(
        cleaned.get("case_exit"),
        Some(&value("1")),
        "the case was settled"
    );
    assert!(cleaned.get("custody_unknown").is_none());
    assert_eq!(
        cleaned.deleted,
        ["EXT1"],
        "the template is deleted by its ID"
    );
}

#[test]
fn the_episode_handlers_record_a_malformed_reply_s_error_and_write_the_receipt() {
    for (name, aws) in [
        ("the reconciliation", Aws::default()),
        (
            "the reconciliation of a start with no experiment named",
            Aws {
                listed_status: "completed",
                ..lost_start()
            },
        ),
    ] {
        let mut scene = Scene::new("clean-handlers", LATENCY);
        let cleaned = scene.cleaned(Run {
            plan: Plan {
                status_raw: unhashable(),
                ..Plan::default()
            },
            aws,
            ..Run::default()
        });
        settled(&cleaned);
        assert_eq!(cleaned.text("cleanup_failure"), UNHASHABLE, "{name}");
        assert_eq!(cleaned.text("status"), "CONTROLLER_LOST", "{name}");
        assert!(cleaned.unconfirmed(), "{name}: {:?}", cleaned.section);
        assert_eq!(
            cleaned.deleted,
            ["EXT1"],
            "{name}: the template's step still ran"
        );
        assert!(cleaned.get("case_exit").is_some(), "{name}: the case ended");
    }
}

#[test]
fn lost_telemetry_failed_restoration_partial_injection_and_failed_start_earn_no_credit() {
    let mut scene = Scene::new("clean-failed-to-inject", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            start: false,
            ..Aws::default()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(cleaned.count(LIST) > 0, "{:?}", cleaned.calls);
    assert_eq!(
        cleaned.get("abort"),
        Some(&Value::Null),
        "a listing that names no experiment stops nothing"
    );
    assert!(
        cleaned.unconfirmed(),
        "a start with no listed experiment is unproven"
    );
}

#[test]
fn an_over_nested_lane_receipt_is_unreadable_and_cleanup_deletes_the_template() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let second = multi_attach(&[(
        "Attachments",
        r#"[{"InstanceId": "i-1", "State": "attached"}, {"InstanceId": "i-2", "State": "attached"}]"#,
    )]);
    let lane = LanePlan::default();
    let closing = Closing {
        receipt_text: Some(deep),
        ..Closing::of(&lane)
    };
    let mut scene = Scene::new("clean-nested", MULTI);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            volumes: vec![multi_attach(&[])],
            volumes_later: Some((4, vec![second])),
            ..Aws::default()
        },
        lane,
        closing: Some(closing),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.text("verdict"), "INVALID", "{:?}", cleaned.section);
    assert_eq!(cleaned.deleted, ["EXT1"], "the template is deleted");
    assert!(cleaned.get("cleanup_failure").is_none());
    assert!(cleaned.get("template_retained").is_none());
}

fn accepted_unseen() -> Run {
    Run {
        plan: Plan {
            stopping_seconds: 100.0,
            ..running(1e6)
        },
        lane: observing(&["restored"]),
        ..Run::default()
    }
}

fn before_deadline(episode_deadline: Option<f64>, clock: &Clock) {
    let deadline = run_deadline(clock, episode_deadline);
    let left = deadline - seconds(clock.now()) - 0.0005;
    clock.advance(Duration::from_secs_f64(left));
}

#[test]
fn each_state_of_the_reconciliation_makes_its_call_and_none_fits_an_episode_that_ended() {
    let first = |cleaned: &Cleaned| cleaned.during().first().cloned().unwrap_or_default();

    let mut scene = Scene::new("clean-state-cut", LATENCY);
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Neither,
            plan: running(1e6),
            ..Run::default()
        },
        |episode, clock| past_deadline(episode.deadlines().run(), clock),
    );
    settled(&cleaned);
    assert_eq!(
        experiment_calls(cleaned.during()),
        [STOP],
        "state 1: one request"
    );
    assert_eq!(cleaned.abort().as_deref(), Some("issued"));
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-state-cut-refused", LATENCY);
    let cleaned = scene.cleaned_with(
        Run {
            plan: Plan {
                stop_refused: true,
                ..running(1e6)
            },
            ..Run::default()
        },
        |episode, clock| past_deadline(episode.deadlines().run(), clock),
    );
    settled(&cleaned);
    assert_eq!(
        experiment_calls(cleaned.during()),
        [STOP],
        "state 1 behind a refused stop: one request"
    );
    assert_eq!(cleaned.abort().as_deref(), Some("refused"));
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-state-stop", LATENCY);
    let cleaned = scene.cleaned(Run {
        phase: Phase::Neither,
        plan: running(1e6),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(first(&cleaned), STOP, "state 2: the stop");
    assert!(
        cleaned.during().iter().any(|call| call == GET),
        "state 2: its wait"
    );
    assert_eq!(cleaned.abort().as_deref(), Some("stopped"));
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );

    let mut scene = Scene::new("clean-state-wait", LATENCY);
    let cleaned = scene.cleaned(accepted_unseen());
    settled(&cleaned);
    assert_eq!(first(&cleaned), GET, "state 3: the wait again");
    assert!(
        !experiment_calls(cleaned.during())
            .iter()
            .any(|call| call == STOP)
    );
    assert_eq!(cleaned.abort().as_deref(), Some("issued"));
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-state-poll", LATENCY);
    let cleaned = scene.cleaned(Run {
        signal: Some(("describe-volume-status", 1, delivered())),
        ..Run::default()
    });
    settled(&cleaned);
    assert!(
        matches!(cleaned.completed, Some(Err(_))),
        "{:?}",
        cleaned.completed
    );
    assert_eq!(
        first(&cleaned),
        "ec2 describe-volume-status",
        "state 4: the poll again"
    );
    assert_eq!(cleaned.restoration, Some(true));
    assert!(
        cleaned.get("fault_end_unconfirmed").is_none(),
        "{:?}",
        cleaned.section
    );

    let mut scene = Scene::new("clean-state-discovery", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: lost_start(),
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(first(&cleaned), LIST, "state 5: the discovery");

    let mut scene = Scene::new("clean-state-none", LATENCY);
    let cleaned = scene.cleaned(Run::default());
    settled(&cleaned);
    assert_eq!(cleaned.completed, Some(Ok(())));
    assert_eq!(
        first(&cleaned),
        DELETE,
        "no state fits, so the template's end makes the first call"
    );
    assert_eq!(experiment_calls(cleaned.during()), Vec::<String>::new());
}

#[test]
fn a_stop_or_a_wait_behind_a_deadline_that_passes_inside_cleanup_makes_no_call() {
    let mut scene = Scene::new("clean-edge-stop", LATENCY);
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Neither,
            plan: running(1e6),
            ..Run::default()
        },
        |episode, clock| before_deadline(episode.deadlines().run(), clock),
    );
    settled(&cleaned);
    assert_eq!(
        experiment_calls(cleaned.during()),
        Vec::<String>::new(),
        "the stop starts no call"
    );
    assert_eq!(cleaned.abort().as_deref(), Some("refused"));
    assert!(cleaned.unconfirmed());

    let mut scene = Scene::new("clean-edge-wait", LATENCY);
    let cleaned = scene.cleaned_with(accepted_unseen(), |episode, clock| {
        before_deadline(episode.deadlines().run(), clock)
    });
    settled(&cleaned);
    assert_eq!(
        experiment_calls(cleaned.during()),
        Vec::<String>::new(),
        "the wait makes no call"
    );
    assert_eq!(cleaned.abort().as_deref(), Some("issued"));
    assert!(
        cleaned.unconfirmed(),
        "the flag the watch's stop set stands"
    );
}

#[test]
fn an_unbound_experiment_whose_restoration_poll_cleanup_runs_again_loses_its_unconfirmed_end() {
    for interrupted in [false, true] {
        let mut scene = Scene::new("clean-unbound-poll", LATENCY);
        let cleaned = scene.cleaned(Run {
            plan: Plan {
                mutated: vec![("resourceArns", value(&format!(r#"["{OTHER}"]"#)))],
                ..running(100.0)
            },
            signal: interrupted.then(|| ("describe-volume-status", 1, delivered())),
            ..Run::default()
        });
        settled(&cleaned);
        assert_eq!(cleaned.strings("unbound_targets"), [OTHER]);
        assert_eq!(cleaned.restoration, Some(true), "interrupted {interrupted}");
        assert_eq!(
            cleaned.unconfirmed(),
            !interrupted,
            "interrupted {interrupted}: {:?}",
            cleaned.section
        );
    }
}

#[test]
fn a_signal_stored_ahead_of_cleanup_reads_as_an_interruption_of_the_run() {
    for late in [None, Some(Signal::Terminate)] {
        let mut scene = Scene::new("clean-late-signal", LATENCY);
        let cleaned = scene.cleaned_with(
            Run {
                phase: Phase::Neither,
                plan: Plan {
                    stop_refused: true,
                    ..running(1e6)
                },
                late,
                ..Run::default()
            },
            |episode, clock| past_deadline(episode.deadlines().run(), clock),
        );
        settled(&cleaned);
        let mut made = experiment_calls(cleaned.during());
        made.dedup();
        let expected = if late.is_some() {
            vec![STOP, GET]
        } else {
            vec![STOP]
        };
        assert_eq!(made, expected, "late {late:?}: {:?}", cleaned.during());
        assert_eq!(cleaned.pending, late, "cleanup leaves the signal stored");
    }
}

#[test]
fn a_signal_read_inside_reconciliation_under_an_armed_record_ends_cleanup_ahead_of_the_case_s_end()
{
    for armed in [true, false] {
        let mut scene = Scene::new("clean-armed", LATENCY);
        let cleaned = scene.cleaned(Run {
            phase: Phase::Neither,
            plan: running(1e6),
            signal: Some(("stop-experiment", 1, delivered())),
            armed,
            ..Run::default()
        });
        assert!(
            cleaned.during().iter().any(|call| call == STOP),
            "armed {armed}: {:?}",
            cleaned.during()
        );
        let deleted = cleaned.during().iter().any(|call| call == DELETE);
        if armed {
            assert_eq!(
                cleaned.cleaned,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
            assert!(!deleted, "{:?}", cleaned.during());
            assert!(cleaned.get("case_exit").is_none(), "{:?}", cleaned.section);
        } else {
            settled(&cleaned);
            assert!(deleted, "{:?}", cleaned.during());
            assert!(cleaned.get("case_exit").is_some(), "{:?}", cleaned.section);
        }
    }
}

#[test]
fn a_second_cleanup_of_one_episode_is_refused_with_no_call_and_no_change() {
    let mut scene = Scene::new("clean-twice", LATENCY);
    let cleaned = scene.cleaned(Run {
        twice: true,
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.deleted, ["EXT1"]);
    let (again, unchanged) = cleaned.again.clone().expect("a second call");
    assert_eq!(
        again,
        Err(Failure::Refused(Text::from(
            "the episode has been cleaned up once"
        )))
    );
    assert!(
        unchanged,
        "the second call makes no call and changes nothing"
    );
}

#[test]
fn a_failure_of_the_case_s_end_or_of_the_first_reading_returns_from_cleanup_unrecorded() {
    let mut scene = Scene::new("clean-case-lost", LATENCY);
    let cleaned = scene.cleaned(Run {
        phase: Phase::Neither,
        lose: true,
        ..Run::default()
    });
    assert!(
        matches!(cleaned.cleaned, Err(Failure::System(_))),
        "{:?}",
        cleaned.cleaned
    );
    assert!(
        cleaned.during().iter().any(|call| call == STOP),
        "the reconciliation ran ahead of the case's end"
    );
    assert!(
        !cleaned
            .during()
            .iter()
            .any(|call| call == DELETE || call == TEMPLATES),
        "{:?}",
        cleaned.during()
    );
    assert!(cleaned.get("cleanup_failure").is_none());
    assert_eq!(cleaned.run_deadline, None);

    let mut scene = Scene::new("clean-clock-failed", LATENCY);
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Neither,
            ..Run::default()
        },
        |_, clock| clock.fail(),
    );
    assert!(
        matches!(&cleaned.cleaned, Err(Failure::System(error)) if error.errno() == Some(libc::EIO)),
        "{:?}",
        cleaned.cleaned
    );
    assert!(cleaned.run_deadline.is_some(), "the deadline stands");
    assert_eq!(cleaned.during(), &[] as &[String]);
}

#[test]
fn a_reading_equal_to_the_run_deadline_leaves_the_run_uncut_and_its_stop_makes_no_call() {
    let mut scene = Scene::new("clean-edge-equal", LATENCY);
    let mut equal = false;
    let cleaned = scene.cleaned_with(
        Run {
            phase: Phase::Neither,
            plan: running(1e6),
            ..Run::default()
        },
        |episode, clock| {
            let deadline = run_deadline(clock, episode.deadlines().run());
            let near = (deadline * 1e9).round() as u64;
            if let Some(at) = (near - 2..=near + 2).find(|at| seconds(*at) == deadline) {
                clock.advance(Duration::from_nanos(at - clock.now()));
                equal = true;
            }
        },
    );
    assert!(equal, "a reading equals the run's deadline");
    settled(&cleaned);
    assert_eq!(experiment_calls(cleaned.during()), Vec::<String>::new());
    assert_eq!(cleaned.abort().as_deref(), Some("refused"));
    assert!(cleaned.unconfirmed());
}

#[test]
fn a_cut_run_s_lost_start_is_discovered_and_stopped_ahead_of_the_deletion() {
    let mut scene = Scene::new("clean-cut-discovery", LATENCY);
    let cleaned = scene.cleaned_with(
        Run {
            aws: Aws {
                discovery_pages: Some(vec![page("", &["own"])]),
                experiment_pages: Some(vec![page("", &[])]),
                ..lost_start()
            },
            ..Run::default()
        },
        |episode, clock| past_deadline(episode.deadlines().run(), clock),
    );
    settled(&cleaned);
    assert_eq!(cleaned.during().first().map(String::as_str), Some(LIST));
    assert_eq!(cleaned.stopped, ["EXP1"]);
    assert!(cleaned.before(STOP, DELETE) > 0, "{:?}", cleaned.calls);
}

#[test]
fn two_discovered_entries_under_the_start_s_token_bind_the_first_and_are_both_asked_to_stop() {
    let mut scene = Scene::new("clean-token-twins", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            discovery_pages: Some(vec![page("", &["own", "twin"])]),
            experiment_pages: Some(vec![page("", &[])]),
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(cleaned.text("experiment_id"), "EXP1");
    assert_eq!(cleaned.stopped.first().map(String::as_str), Some("EXP1"));
    assert!(
        cleaned.stopped.iter().any(|id| id == "EXP2"),
        "{:?}",
        cleaned.stopped
    );
}

#[test]
fn a_failure_behind_the_first_listed_stop_leaves_the_live_ids_unnamed_and_the_end_unconfirmed() {
    let mut scene = Scene::new("clean-listed-fault", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            listed_twins: true,
            clock_fails_behind: Some("stop-experiment"),
            ..lost_start()
        },
        ..Run::default()
    });
    assert_eq!(cleaned.stopped, ["EXP1"], "the own start's stop went first");
    assert_eq!(cleaned.strings("experiment_ids"), ["EXP0", "EXP1"]);
    assert!(
        cleaned.text("cleanup_failure").contains("[Errno 5]"),
        "{:?}",
        cleaned.section
    );
    assert!(
        cleaned.get("unconfirmed_experiments").is_none(),
        "{:?}",
        cleaned.section
    );
    assert!(cleaned.unconfirmed());
}

#[test]
fn a_listing_that_names_the_start_s_id_again_under_another_tag_ends_the_discovery_unbound() {
    let mut scene = Scene::new("clean-retagged", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            discovery_pages: Some(vec![page("", &["own", "own retagged"])]),
            experiment_pages: Some(vec![page("", &[])]),
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert_eq!(
        cleaned.before(LIST, STOP),
        1,
        "one listing ended the discovery"
    );
    assert!(
        cleaned.get("experiment_id").is_none(),
        "{:?}",
        cleaned.section
    );
    assert!(cleaned.get("start_unconfirmed").is_none());
    assert_eq!(cleaned.stopped.first().map(String::as_str), Some("EXP1"));
}

#[test]
fn a_discovered_start_whose_window_the_run_deadline_ended_gets_no_stop() {
    for crossed in [true, false] {
        let mut scene = Scene::new("clean-discovery-crossed", LATENCY);
        let aws = Aws {
            discovery_pages: Some(vec![
                Page {
                    next: Some("p2"),
                    ..page("", &["own"])
                },
                Page {
                    fail: true,
                    ..page("p2", &[])
                },
            ]),
            experiment_pages: Some(vec![page("", &[])]),
            ..lost_start()
        };
        let cleaned = scene.cleaned_with(
            Run {
                aws,
                ..Run::default()
            },
            |episode, clock| {
                if crossed {
                    let deadline = run_deadline(clock, episode.deadlines().run());
                    let left = deadline - seconds(clock.now()) - 0.5;
                    clock.advance(Duration::from_secs_f64(left));
                }
            },
        );
        settled(&cleaned);
        if crossed {
            assert_eq!(cleaned.stopped, Vec::<String>::new());
            assert_eq!(cleaned.abort().as_deref(), Some("refused"));
            assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP1"]);
            assert!(cleaned.unconfirmed());
        } else {
            assert_eq!(cleaned.stopped, ["EXP1"]);
        }
    }
}

#[test]
fn an_experiment_only_an_earlier_listing_named_is_stopped_and_stays_unconfirmed() {
    let mut scene = Scene::new("clean-union", LATENCY);
    let cleaned = scene.cleaned(Run {
        aws: Aws {
            discovery_rounds: vec![vec![page("", &["foreign"])], vec![page("", &["own"])]],
            experiment_pages: Some(vec![Page {
                own_status: "stopped",
                ..page("", &["own"])
            }]),
            ..lost_start()
        },
        ..Run::default()
    });
    settled(&cleaned);
    assert!(cleaned.seen.rounds > 1, "the discovery listed twice");
    assert_eq!(cleaned.stopped.first().map(String::as_str), Some("EXP1"));
    assert!(
        cleaned.stopped.iter().any(|id| id == "EXP0"),
        "{:?}",
        cleaned.stopped
    );
    assert_eq!(cleaned.strings("unconfirmed_experiments"), ["EXP0"]);
    assert!(cleaned.unconfirmed());
}

#[test]
fn the_text_of_a_failure_carries_its_class_word_and_its_code_points() {
    let system = Failure::System(SystemError::worded(
        Some(libc::ENOENT),
        "No such file or directory",
        &[],
    ));
    assert_eq!(
        system.classed(),
        Text::from("FileNotFoundError: [Errno 2] No such file or directory")
    );
    let named = Failure::System(SystemError::worded(
        Some(libc::ENOENT),
        "No such file or directory",
        &[Path::new("/art/fis-e1.abandoned")],
    ));
    assert_eq!(
        named.classed(),
        Text::from(
            "FileNotFoundError: [Errno 2] No such file or directory: '/art/fis-e1.abandoned'"
        )
    );
    assert_eq!(
        Failure::Refused(Text::from("r")).classed(),
        Text::from("Stop: r")
    );
    assert_eq!(
        Failure::Interrupted(Interrupted(Signal::Terminate)).classed(),
        Text::from("KeyboardInterrupt: SIGTERM arrived")
    );
    let lone = Text::from_code_points([0x61, 0xDCFF]).expect("code points");
    let classed = Failure::Unreadable(lone).classed();
    let expected: Vec<u32> = "Unreadable: a"
        .chars()
        .map(u32::from)
        .chain([0xDCFF])
        .collect();
    assert_eq!(
        classed,
        Text::from_code_points(expected).expect("code points")
    );
    assert_ne!(classed, Text::from("Unreadable: a\\udcff"));
}

#[derive(Clone, Copy, Debug)]
enum Mark {
    Start,
    End,
    Whole,
}

fn published(mark: Mark, signalled: bool) -> (Result<(), Failure>, Vec<String>) {
    let scratch = Scratch::new("clean-published");
    if matches!(mark, Mark::Whole) {
        fs::create_dir(scratch.path().join("art")).expect("the directory is made");
        fs::write(scratch.path().join("art/f.json"), "old\n").expect("the old version");
    }
    let delivered = delivered();
    let files = Steps {
        signal_at_fsync: signalled.then_some(delivered),
        ..Steps::default()
    };
    let mut record = Record::new(delivered);
    record.arm();
    let observer = observer(
        scratch.path().join("obs").as_os_str(),
        OsStr::new("e1"),
        Text::from("p"),
    );
    let marks =
        Marks::new(&scratch.path().join("art"), OsStr::new("e1")).expect("the marks resolve");
    let mut section = Section::new(Opening {
        profile: Text::from("fis-read-latency"),
        episode: Text::from("e1"),
        action: Value::Null,
        attachment: Value::Null,
        targets: Value::Null,
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    });
    let mut window = Object::new();
    window.insert("start_ordinal", value("1"));
    section
        .insert("effect_window", Value::Object(window))
        .expect("the caller's key");
    let mut clock = Clock::at(100.0).patient();
    let experiment = Text::from("EXP1");
    let result = match mark {
        Mark::Start => marks
            .start(
                &files,
                &observer,
                &mut clock,
                &mut record,
                &mut section,
                &experiment,
            )
            .map(drop),
        Mark::End => marks
            .end(
                &files,
                &observer,
                &mut clock,
                &mut record,
                &mut section,
                &experiment,
            )
            .map(drop),
        Mark::Whole => write_file(
            &files,
            &mut record,
            &scratch.path().join("art/f.json"),
            "x\n",
        ),
    };
    let names = fs::read_dir(scratch.path().join("art"))
        .expect("the directory reads")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    if matches!(mark, Mark::Whole) {
        let held = fs::read_to_string(scratch.path().join("art/f.json")).expect("the file");
        assert_eq!(held, if signalled { "old\n" } else { "x\n" });
    }
    (result, names)
}

#[test]
fn a_signal_stored_during_the_sync_publishes_no_mark_and_leaves_no_partial_file() {
    for (mark, name) in [
        (Mark::Start, "fis-e1.started"),
        (Mark::End, "fis-e1.ended"),
        (Mark::Whole, "f.json"),
    ] {
        let (result, names) = published(mark, true);
        assert!(
            matches!(result, Err(Failure::Interrupted(_))),
            "{mark:?}: {result:?}"
        );
        let left: &[&str] = if matches!(mark, Mark::Whole) {
            &["f.json"]
        } else {
            &[]
        };
        assert_eq!(names, left, "{mark:?}: nothing published, no partial file");
        let (result, names) = published(mark, false);
        assert_eq!(result, Ok(()), "{mark:?}");
        assert_eq!(
            names,
            [name],
            "{mark:?}: the mark is published without a signal"
        );
    }
}

#[test]
fn a_template_with_no_start_request_gets_no_discovery_and_no_stop() {
    let foreign = value(
        r#"{"experiments": [{"id": "EXP0", "state": {"status": "running"}, "tags": {"request": "another"}}]}"#,
    );
    for refused in [true, false] {
        let mut scene = Scene::new("clean-no-start", LATENCY);
        let cleaned = scene.cleaned(Run {
            aws: Aws {
                volumes_later: refused.then(|| (3, vec![volume(&[("Tags", "[]")])])),
                listed_raw: Some(foreign.clone()),
                ..lost_start()
            },
            ..Run::default()
        });
        settled(&cleaned);
        if refused {
            assert_eq!(
                cleaned.count("fis start-experiment"),
                0,
                "no start was requested"
            );
            assert_eq!(
                cleaned.before(LIST, DELETE),
                0,
                "no discovery without a start request"
            );
            assert_eq!(cleaned.count(STOP), 0, "no start request, no stop");
            assert!(
                cleaned.get("start_unconfirmed").is_none(),
                "{:?}",
                cleaned.section
            );
        } else {
            assert!(cleaned.count("fis start-experiment") > 0);
            assert!(
                cleaned.before(LIST, DELETE) > 0,
                "the control arm discovers the start"
            );
            assert_eq!(cleaned.stopped.first().map(String::as_str), Some("EXP0"));
        }
    }
}

#[test]
fn a_hung_call_that_takes_exactly_its_limit_is_cut() {
    for (hang, cut) in [(0.5, true), (0.49, false)] {
        let mut scene = Scene::new("clean-hung-equal", LATENCY);
        scene.aws_seconds = 0.5;
        let cleaned = scene.cleaned(Run {
            aws: Aws {
                hang: vec![("delete-experiment-template", hang)],
                ..Aws::default()
            },
            ..Run::default()
        });
        settled(&cleaned);
        assert_eq!(cleaned.limits(DELETE)[0], Duration::from_millis(500));
        assert_eq!(
            cleaned.get("template_retained").is_some(),
            cut,
            "{hang} s: {:?}",
            cleaned.section
        );
    }
}
