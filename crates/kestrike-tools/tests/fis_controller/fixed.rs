//! The watch's record for fixed readings beside the script's: for each scenario of
//! `fixed.jsonl`, the receipt as the controller dumps it where the watch returns, the two marks'
//! text, the controller's events of the observer log and the words of each call the watch made,
//! each byte for byte. The fixture's lines
//! come from `scripts/fis-controller.py` run over the same readings: its episode built from the
//! same inputs, with the calls, the case, the experiment's ID, the start's reading, the run's
//! deadline and the module's clock set by the harness, and the host's name written as `host`.

use kestrike_tools::host_stop::Disk;
use kestrike_tools::json::{self, Object, Value};

use crate::fis_support::episode::{STARTED, Scene};
use crate::fis_support::fis::{LanePlan, Plan};
use crate::fis_support::value;

/// One scenario: its name, profile, duration, experiment states, volume status, the case's
/// observations, the reading of its `stop` where the scenario sets one, and the experiment's
/// mutated fields.
struct Scenario {
    name: &'static str,
    profile: &'static str,
    duration: &'static str,
    gets: Vec<(&'static str, &'static str)>,
    status: &'static str,
    observe: Vec<&'static str>,
    stop_reading: Option<u64>,
    mutated: Vec<(&'static str, Value)>,
}

/// The start request's reading the run takes on the scene's clock.
const REQUESTED: u64 = 1_000_051_000_000;

fn scenarios() -> Vec<Scenario> {
    let running = ("running", "running");
    let completed = ("completed", "completed");
    let scenario = |name, gets: Vec<(&'static str, &'static str)>, observe| Scenario {
        name,
        profile: "fis-read-latency",
        duration: "1",
        gets,
        status: "ok",
        observe,
        stop_reading: None,
        mutated: Vec::new(),
    };
    let timed = || vec!["timeout", "restored"];
    vec![
        scenario("held", vec![running, running, completed], timed()),
        Scenario {
            profile: "fis-family-stop",
            duration: "10",
            ..scenario(
                "proven-stop",
                vec![running, running, running, running, ("stopped", "completed")],
                vec!["timeout", "stop"],
            )
        },
        Scenario {
            status: "impaired",
            ..scenario("impaired", vec![running, running, completed], timed())
        },
        scenario("halted", vec![running], Vec::new()),
        scenario("partial-running", vec![("running", "failed")], timed()),
        Scenario {
            mutated: vec![(
                "resourceArns",
                value(r#"["arn:aws:ec2:us-east-1:111122223333:volume/vol-0other"]"#),
            )],
            ..scenario("unbound", vec![running], timed())
        },
        scenario(
            "stop-condition",
            vec![running, running, ("stopped", "completed")],
            timed(),
        ),
        Scenario {
            profile: "fis-family-stop",
            duration: "10",
            stop_reading: Some(REQUESTED + 10_000_000_000),
            ..scenario(
                "stop-past-the-lift",
                vec![running, running, running, running, completed],
                vec!["timeout", "stop"],
            )
        },
    ]
}

/// `event` with its `host` written as `host`.
fn hosted(event: &mut Object) {
    if event.get("host").is_some() {
        event.insert("host", Value::String("host".into()));
    }
}

/// The poll of every scenario, shorter than the observer log's lock retry, so a sleep of that retry's
/// length shows that the run met the lock held.
const POLL: f64 = 0.04;

/// What the watch of `scenario` leaves, as one fixture line, beside the readings the run left; none
/// where a lock wait of the observer log slept, which moves the clock off the fixed readings. Another
/// case's child holds a copy of the log's locked descriptor between its fork and its exec.
fn watched(scenario: &Scenario) -> Option<(Value, (u64, u64, f64))> {
    let mut scene = Scene::new("fixed", scenario.profile);
    scene.poll = POLL;
    scene.profile_set("duration_seconds", scenario.duration);
    let plan = Plan {
        gets: scenario.gets.clone(),
        volume_status: scenario.status,
        mutated: scenario.mutated.clone(),
        ..Plan::default()
    };
    let lane = LanePlan {
        observe: scenario.observe.clone(),
        seconds: 0.001,
        readings: scenario
            .stop_reading
            .map(|at| vec![("stop", at)])
            .unwrap_or_default(),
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
    let begun = fis
        .log
        .iter()
        .rposition(|words| words[1] == "start-experiment")
        .expect("the run started the experiment");
    let calls = fis.log[begun + 1..]
        .iter()
        .map(|words| {
            let shown: Vec<String> = words
                .iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect();
            Value::String(shown.join(" ").into())
        })
        .collect();
    if scene
        .plane
        .clock
        .sleeps()
        .contains(&kestrike_tools::hardware_host::POLL)
    {
        return None;
    }
    let mut line = Object::new();
    line.insert("scenario", Value::String(scenario.name.into()));
    line.insert("calls", Value::Array(calls));
    line.insert("receipt", Value::String(dumped.into()));
    line.insert("started", mark("started"));
    line.insert("ended", mark("ended"));
    line.insert("events", Value::Array(events));
    Some((Value::Object(line), readings))
}

fn unheld<T>(mut attempt: impl FnMut() -> Option<T>) -> Option<T> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(got) = attempt() {
            return Some(got);
        }
        if std::time::Instant::now() >= end {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// For each scenario, the run leaves the readings the fixture's harness set, and the watch leaves the
/// script's receipt, marks, events and calls, byte for byte. A scenario whose run met the observer
/// log's lock held is run again.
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
        let (got, (entry, requested, run)) = unheld(|| watched(scenario))
            .expect("one run within a minute meets no held lock");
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
