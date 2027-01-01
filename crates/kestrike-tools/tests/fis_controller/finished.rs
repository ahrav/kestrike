use std::path::Path;

use kestrike_tools::fis_controller::Judged;
use kestrike_tools::json::{self, Object, Text, Value};

use crate::fis_support::ending::{Closing, Ended, How};
use crate::fis_support::episode::Scene;
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::{tree, value};

const POLL: f64 = 0.04;

struct Watch {
    profile: &'static str,
    duration: &'static str,
    gets: Vec<(&'static str, &'static str)>,
    status: &'static str,
    observe: Vec<&'static str>,
}

fn watch(name: &str) -> Watch {
    let running = ("running", "running");
    let held = |status| Watch {
        profile: "fis-read-latency",
        duration: "1",
        gets: vec![running, running, ("completed", "completed")],
        status,
        observe: vec!["timeout"],
    };
    match name {
        "stop-credited" => Watch {
            profile: "fis-family-stop",
            duration: "10",
            gets: vec![running, running, running, running, ("stopped", "completed")],
            status: "ok",
            observe: vec!["timeout", "stop"],
        },
        "impaired-settled" => held("impaired"),
        "halted-settled" => Watch {
            gets: vec![running],
            observe: Vec::new(),
            ..held("ok")
        },
        _ => held("ok"),
    }
}

fn text(row: &Object, key: &str) -> Option<String> {
    match row.get(key) {
        Some(Value::String(text)) => Some(text.to_str().expect("UTF-8").to_owned()),
        Some(Value::Null) => None,
        other => panic!("{key} is a string or null, not {other:?}"),
    }
}

fn ended(name: &str, row: &Object) -> Option<(Ended, Scene, u64)> {
    let watch = watch(name);
    // The scene's directory holds both quotes and a backslash, which a JSON string escapes, so the
    // receipt's path differs from the path's plain text.
    let mut scene = Scene::new("finished '\"\\", watch.profile);
    scene.poll = POLL;
    scene.profile_set("duration_seconds", watch.duration);
    let plan = Plan {
        gets: watch.gets,
        volume_status: watch.status,
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: watch.observe,
        seconds: 0.001,
        ..LanePlan::default()
    };
    let mut closing = Closing::of(&lane);
    if row.get("restored") == Some(&Value::Bool(true)) {
        closing.observe.push("restored");
    }
    closing.receipt_text = text(row, "lane_receipt");
    closing.launched = true;
    closing.no_receipt = closing.receipt_text.is_none();
    match row.get("ends") {
        Some(Value::Integer(code)) => {
            closing.exit = code.to_string().parse().expect("an exit code");
        }
        Some(Value::String(how)) if *how == "settle" => {
            closing.stays = true;
        }
        Some(Value::String(how)) if *how == "never" => {
            closing.stays = true;
            closing.ignore_abandon = true;
        }
        other => panic!("{name} ends {other:?}"),
    }
    match row.get("answer") {
        Some(Value::Array(reasons)) => {
            let reasons = reasons.iter().map(|reason| match reason {
                Value::String(reason) => reason.clone(),
                other => panic!("a reason is a string, not {other:?}"),
            });
            scene
                .plane
                .judges
                .answer(Judged::Reasons(reasons.collect()));
        }
        Some(Value::Null) => {}
        other => panic!("{name} answers {other:?}"),
    }
    let mut fis = scene.fis(plan, lane);
    let clock = scene.plane.clock.clone();
    let mut readings = None;
    let ended = scene.end(&mut fis, Some(closing), How::Complete, None, || {
        readings = Some(clock.now());
    });
    let met_lock = clock
        .sleeps()
        .contains(&kestrike_tools::hardware_host::POLL);
    let entry = readings.expect("the run reached the start");
    (!met_lock).then_some((ended, scene, entry))
}

fn hosted(event: &mut Object) {
    if event.get("host").is_some() {
        event.insert("host", Value::String("host".into()));
    }
}

/// The receipt of `ended` as indented JSON under the envelope of version 1. The section stands
/// without `start_token`, `template_token`, `template_id` and `quarantine`, which differ from run to
/// run, with `timeouts.kernel_nvme_io_timeout` set to null and, where `first_timeout` records a
/// host, that host set to `host`; the comparison says nothing of the values these replace.
fn dumped(ended: &Ended) -> String {
    let mut section = ended.section.clone();
    for key in ["start_token", "template_token", "template_id", "quarantine"] {
        section.remove(key);
    }
    if let Some(Value::Object(timeouts)) = section.get_mut("timeouts") {
        timeouts.insert("kernel_nvme_io_timeout", Value::Null);
    }
    if let Some(Value::Object(timeout)) = section.get_mut("first_timeout") {
        hosted(timeout);
    }
    let mut envelope = Object::new();
    envelope.insert("version", value("1"));
    envelope.insert("section", Value::String("fis".into()));
    let mut receipt = Object::new();
    receipt.insert("envelope", Value::Object(envelope));
    receipt.insert("fis", Value::Object(section));
    json::indented(&Value::Object(receipt)).expect("the receipt dumps") + "\n"
}

/// The recorded receipt `text` with each `<d>` filled with the scratch directory's path and each
/// `<top>` with the checkout's top, both as a JSON string writes a path. One pass fills both, so a
/// placeholder inside a filled path stays as it is.
fn placed(text: &str, scene: &Scene) -> String {
    let body = |path: &Path| {
        let written = json::line(&Value::String(Text::from_os(path.as_os_str())));
        written
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("a JSON string stands between two quotes")
            .to_owned()
    };
    let (directory, top) = (body(scene.scratch.path()), body(&tree()));
    regex::Regex::new("<d>|<top>")
        .expect("the pattern compiles")
        .replace_all(text, |found: &regex::Captures<'_>| {
            if &found[0] == "<d>" {
                directory.clone()
            } else {
                top.clone()
            }
        })
        .into_owned()
}

#[test]
fn the_case_s_end_records_the_script_s_section_and_digests_for_fixed_readings() {
    let fixture = include_str!("finished.jsonl");
    let mut rows = 0;
    for line in fixture.lines() {
        let Value::Object(row) = value(line) else {
            panic!("a fixture line is an object");
        };
        let name = text(&row, "scenario").expect("a line names its scenario");
        let (ended, scene, entry) = (0..20)
            .find_map(|_| ended(&name, &row))
            .expect("one of twenty runs meets no held lock");
        let Some(Value::Object(readings)) = row.get("readings") else {
            panic!("{name} holds the harness's readings");
        };
        assert_eq!(
            readings.get("monotonic_ns"),
            Some(&value(&entry.to_string())),
            "{name}: the run left the harness's reading"
        );
        assert_eq!(ended.result, Ok(()), "{name}");
        let recorded = text(&row, "receipt").expect("a line holds its receipt");
        assert_eq!(dumped(&ended), placed(&recorded, &scene), "{name}");
        let signals: Vec<Value> = ended
            .signals
            .iter()
            .map(|signal| Value::String(Text::from(*signal)))
            .collect();
        assert_eq!(row.get("signals"), Some(&Value::Array(signals)), "{name}");
        assert_eq!(
            row.get("judged"),
            Some(&value(&ended.judged.len().to_string())),
            "{name}"
        );
        assert_eq!(
            row.get("started"),
            Some(&Value::Bool(ended.started_mark)),
            "{name}"
        );
        assert_eq!(
            row.get("abandoned"),
            Some(&Value::Bool(ended.abandoned_mark)),
            "{name}"
        );
        rows += 1;
    }
    assert_eq!(rows, 18);
}
