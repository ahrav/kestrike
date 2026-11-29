//! The watch's record for fixed readings beside the script's: for each scenario of
//! `fixed.jsonl`, the receipt as the controller dumps it where the watch returns, the two marks'
//! text and the controller's events of the observer log, each byte for byte. The fixture's lines
//! come from `scripts/fis-controller.py` run over the same readings: its episode built from the
//! same inputs, with the calls, the case, the experiment's ID, the start's reading, the run's
//! deadline and the module's clock set by the harness, and the host's name written as `host`.

use kestrike_tools::host_stop::Disk;
use kestrike_tools::json::{self, Object, Value};

use crate::fis_support::episode::{STARTED, Scene};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::value;

/// One scenario: its name, profile, duration, experiment states and volume status.
struct Scenario {
    name: &'static str,
    profile: &'static str,
    duration: &'static str,
    gets: Vec<(&'static str, &'static str)>,
    status: &'static str,
    observe: Vec<&'static str>,
}

fn scenarios() -> Vec<Scenario> {
    let running = ("running", "running");
    vec![
        Scenario {
            name: "held",
            profile: "fis-read-latency",
            duration: "1",
            gets: vec![running, running, ("completed", "completed")],
            status: "ok",
            observe: vec!["timeout", "restored"],
        },
        Scenario {
            name: "proven-stop",
            profile: "fis-family-stop",
            duration: "10",
            gets: vec![running, running, running, running, ("stopped", "completed")],
            status: "ok",
            observe: vec!["timeout", "stop"],
        },
        Scenario {
            name: "impaired",
            profile: "fis-read-latency",
            duration: "1",
            gets: vec![running, running, ("completed", "completed")],
            status: "impaired",
            observe: vec!["timeout", "restored"],
        },
    ]
}

/// `event` with its `host` written as `host`.
fn hosted(event: &mut Object) {
    if event.get("host").is_some() {
        event.insert("host", Value::String("host".into()));
    }
}

/// What the watch of `scenario` leaves, as one fixture line, beside the readings the run left.
fn watched(scenario: &Scenario) -> (Value, (u64, u64, f64)) {
    let mut scene = Scene::new("fixed", scenario.profile);
    scene.profile_set("duration_seconds", scenario.duration);
    let plan = Plan {
        gets: scenario.gets.clone(),
        volume_status: scenario.status,
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: scenario.observe.clone(),
        seconds: 0.0,
        ..LanePlan::default()
    };
    let mut fis = scene.fis(plan, lane);
    let (receipt, readings) = scene.staged(&mut fis, STARTED, |episode, stage, record| {
        let entry = stage.plane.clock.now();
        let requested = episode
            .requested_ns()
            .expect("the run took the start's reading");
        let run = episode.deadlines().run().expect("the run set its deadline");
        episode
            .watch(stage, &Disk, record)
            .expect("the watch returns");
        (episode.section().receipt(), (entry, requested, run))
    });
    let Value::Object(mut receipt) = receipt else {
        unreachable!("a receipt is an object");
    };
    let Some(Value::Object(section)) = receipt.get_mut("fis") else {
        unreachable!("a receipt holds its section");
    };
    for key in ["start_token", "template_token", "template_id", "quarantine"] {
        section.remove(key);
    }
    if let Some(Value::Object(timeouts)) = section.get_mut("timeouts") {
        timeouts.insert("kernel_nvme_io_timeout", Value::Null);
    }
    if let Some(Value::Object(timeout)) = section.get_mut("first_timeout") {
        hosted(timeout);
    }
    let dumped = json::indented(&Value::Object(receipt)).expect("the receipt dumps") + "\n";
    let mark = |suffix: &str| {
        std::fs::read_to_string(scene.mark(suffix))
            .map_or(Value::Null, |text| Value::String(text.into()))
    };
    let events: Vec<Value> = std::fs::read_to_string(scene.log())
        .expect("the log reads")
        .lines()
        .filter_map(|line| {
            let Value::Object(mut event) = value(line) else {
                panic!("an event is an object");
            };
            let ours = event.get("role") == Some(&Value::String("fis".into()));
            hosted(&mut event);
            ours.then(|| Value::String(json::line_sorted(&Value::Object(event)).into()))
        })
        .collect();
    let mut line = Object::new();
    line.insert("scenario", Value::String(scenario.name.into()));
    line.insert("receipt", Value::String(dumped.into()));
    line.insert("started", mark("started"));
    line.insert("ended", mark("ended"));
    line.insert("events", Value::Array(events));
    (Value::Object(line), readings)
}

/// For each scenario, the run leaves the readings the fixture's harness set, and the watch leaves the
/// script's receipt, marks and events, byte for byte.
#[test]
fn the_watch_records_the_script_s_marks_and_section_for_fixed_readings() {
    let fixture = include_str!("fixed.jsonl");
    let lines: Vec<&str> = fixture.lines().collect();
    let scenarios = scenarios();
    assert_eq!(lines.len(), scenarios.len(), "one line a scenario");
    for (scenario, line) in scenarios.iter().zip(lines) {
        let expected = value(line);
        let Value::Object(mut expected) = expected else {
            panic!("a fixture line is an object");
        };
        let readings = expected
            .remove("readings")
            .expect("the line holds the harness's readings");
        let (got, (entry, requested, run)) = watched(scenario);
        let harness = value(&format!(
            r#"{{"monotonic_ns": {entry}, "requested_ns": {requested}, "run_deadline": {}}}"#,
            kestrike_tools::python::repr_float(run)
        ));
        assert_eq!(
            readings, harness,
            "{}: the run left the harness's readings",
            scenario.name
        );
        let got = json::line_sorted(&got);
        let expected = json::line_sorted(&Value::Object(expected));
        assert_eq!(got, expected, "{}", scenario.name);
    }
}
