use std::io::Write;

use kestrike_tools::json::Value;

use crate::fis_support::close_out::Campaigned;
use crate::fis_support::episode::Scene;
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::service::{Aws, Run};
use crate::fis_support::{member, value};

const LATENCY: &str = "fis-read-latency";

const BOTH: [&str; 3] = ["campaign", "--profiles", "fis-read-latency fis-pause"];

const UNCONFIRMED: &str = "- fis-pause: unrun; the previous fault's end is unconfirmed\n";

fn campaign(label: &str, run: Run, aws_seconds: Option<f64>) -> (Campaigned, String) {
    let mut scene = Scene::new(label, LATENCY);
    if let Some(seconds) = aws_seconds {
        scene.aws_seconds = seconds;
    }
    let mut out: Vec<u8> = Vec::new();
    let ran = scene.campaigned(
        run,
        Vec::new(),
        "e1-fis-read-latency",
        &BOTH,
        &mut out as &mut dyn Write,
    );
    (ran, String::from_utf8(out).expect("the lines are UTF-8"))
}

fn count(ran: &Campaigned, call: &str) -> usize {
    ran.calls.iter().filter(|made| *made == call).count()
}

fn halted(ran: &Campaigned, out: &str, label: &str) {
    assert_eq!(ran.code, 1, "{label}: {out}{}", ran.err);
    assert!(out.contains(UNCONFIRMED), "{label}: {out}");
    assert!(
        out.ends_with("- the matrix credits only with every profile HELD; 6 unrun\n"),
        "{label}: {out}"
    );
}

#[test]
fn an_unknown_start_is_discovered_with_retries_and_an_unconfirmed_fault_end_stops_the_campaign_under_the_campaign()
 {
    let refused = Run {
        aws: Aws {
            start: false,
            ..Aws::default()
        },
        ..Run::default()
    };
    let (ran, out) = campaign("campaign-refused", refused, None);
    halted(&ran, &out, "a start that is refused");
    let lost = Run {
        aws: Aws {
            start_lost: 1000,
            list_failures: 1000,
            ..Aws::default()
        },
        ..Run::default()
    };
    let (ran, out) = campaign("campaign-lost", lost, None);
    halted(&ran, &out, "a start whose every response was lost");
    assert_eq!(
        count(&ran, "fis create-experiment-template"),
        1,
        "no later profile was injected"
    );
}

#[test]
fn a_creation_whose_every_response_was_lost_leaves_the_fault_end_unconfirmed_and_halts_the_campaign_under_the_campaign()
 {
    let run = Run {
        aws: Aws {
            create_lost: 1000,
            list_templates_lost: 1000,
            ..Aws::default()
        },
        ..Run::default()
    };
    let (ran, out) = campaign("campaign-creation", run, Some(60.0));
    halted(&ran, &out, "a creation whose every response was lost");
    let marker = ran
        .marker
        .as_ref()
        .expect("the marker stands under the campaign's episode");
    let record = value(std::str::from_utf8(marker).expect("the marker is UTF-8"));
    let Value::String(custody) = member(&record, &["custody"]) else {
        panic!("the marker names its custody");
    };
    assert!(
        custody
            .to_string()
            .contains("template tagged request=template-"),
        "{custody}"
    );
    assert!(custody.to_string().contains("may remain"), "{custody}");
    assert_eq!(
        count(&ran, "fis start-experiment"),
        0,
        "nothing was started"
    );
}

#[test]
fn a_stop_confirms_the_fault_s_end_only_once_the_volume_is_restored_under_the_campaign() {
    let run = Run {
        plan: Plan {
            run_seconds: Some(100.0),
            volume_status: "impaired",
            ..Plan::default()
        },
        lane: LanePlan {
            observe: vec!["restored"],
            ..LanePlan::default()
        },
        ..Run::default()
    };
    let (ran, out) = campaign("campaign-stop", run, None);
    halted(&ran, &out, "a stop behind an impaired volume");
    assert_eq!(
        count(&ran, "fis start-experiment"),
        1,
        "the second profile injected nothing"
    );
}

#[test]
fn a_failed_or_partial_fault_still_confirms_the_volume_s_restoration_under_the_campaign() {
    let restored_only = || LanePlan {
        observe: vec!["restored"],
        ..LanePlan::default()
    };
    let paths = [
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
    ];
    for (name, plan, lane) in paths {
        let run = Run {
            plan: Plan {
                volume_status: "impaired",
                ..plan
            },
            lane,
            ..Run::default()
        };
        let (ran, out) = campaign("campaign-partial", run, None);
        assert_ne!(ran.code, 0, "{name}: {out}");
        assert!(out.contains(UNCONFIRMED), "{name}: {out}");
        assert_eq!(
            count(&ran, "fis start-experiment"),
            1,
            "{name}: the second profile injected nothing"
        );
    }
}
