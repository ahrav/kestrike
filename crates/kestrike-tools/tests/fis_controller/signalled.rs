use std::fs;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike_tools::json::{self, Value};

use crate::fis_support::process::{Fixture, LIMIT, Ran, Run, volume};
use crate::fis_support::role_aws::{get, object, string};
use crate::fis_support::value;

pub(crate) const WAIT: Duration = Duration::from_secs(20);

pub(crate) fn observe(names: &[&str]) -> Value {
    let names = names.iter().map(|name| string(name)).collect();
    object(vec![("observe", Value::Array(names))])
}

pub(crate) fn plan(fixture: &Fixture, aws: Vec<(&str, Value)>, lane: Value) {
    let mut members = vec![("volumes", Value::Array(vec![volume(&[])]))];
    members.extend(aws);
    fixture.plan(Some(object(members)), Some(lane));
}

pub(crate) fn hang(verb: &str, seconds: f64) -> (&'static str, Value) {
    ("hang", object(vec![(verb, Value::Float(seconds))]))
}

pub(crate) fn episode(name: &str) -> Run<'static> {
    Run {
        episode: Some(name.to_owned()),
        aws_seconds: Some("10"),
        ..Run::default()
    }
}

/// `signalled` sends SIGTERM to the controller it starts on `run` once `seen` holds over the
/// stand-ins' state, and returns the run with the wall-clock time of the send.
///
/// # Panics
///
/// If `seen` returns false after [`WAIT`], `signalled` sends SIGKILL to the controller's process
/// group, waits for the controller, and panics.
pub(crate) fn signalled(
    fixture: &mut Fixture,
    run: &Run<'_>,
    seconds: u64,
    what: &str,
    mut seen: impl FnMut(&Fixture) -> bool,
) -> (Ran, SystemTime) {
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(seconds.into()))]);
    fixture.write_operator();
    let argv = fixture.argv(run, &manifest);
    let environ = fixture.environ(&run.environ);
    let running = fixture.start(&argv, &environ);
    let pid = libc::pid_t::try_from(running.pid()).expect("a process id fits");
    let begun = Instant::now();
    while !seen(fixture) {
        if begun.elapsed() > WAIT {
            // SAFETY: `running` holds the group's leader unreaped, so its group id `pid` names that
            // group alone.
            let killed = unsafe { libc::kill(-pid, libc::SIGKILL) };
            let (status, out, err) = running.wait(LIMIT);
            panic!("{what} was not seen within {WAIT:?}; kill {killed}, {status:?}: {out}{err}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: `running` holds the controller unreaped, so `pid` names that child alone.
    assert_eq!(
        unsafe { libc::kill(pid, libc::SIGTERM) },
        0,
        "the signal is sent"
    );
    let sent = SystemTime::now();
    (fixture.finish(running.wait(LIMIT)), sent)
}

pub(crate) fn called(call: &'static str) -> impl FnMut(&Fixture) -> bool {
    move |fixture| fixture.count(call) >= 1
}

fn read_count(fixture: &Fixture, name: &str) -> Option<u64> {
    fs::read_to_string(fixture.at(name))
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub(crate) fn polled_after_the_stop() -> impl FnMut(&Fixture) -> bool {
    let mut base = None;
    move |fixture| {
        if !fixture.at("stopped").exists() {
            return false;
        }
        match (base, read_count(fixture, "gets")) {
            (_, None) => false,
            (None, Some(gets)) => {
                base = Some(gets);
                false
            }
            (Some(at), Some(gets)) => gets > at,
        }
    }
}

fn fault_started(fixture: &Fixture) -> bool {
    let Ok(entries) = fs::read_dir(fixture.at("observer")) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        fs::read_to_string(entry.path())
            .unwrap_or_default()
            .lines()
            .filter_map(|line| json::parse(line).ok())
            .any(|event| get(&event, "kind") == Some(&string("fault-start")))
    })
}

fn marker(fixture: &Fixture, name: &str) -> Value {
    let path = fixture.at(&format!("custody/{name}"));
    value(&fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

fn custody(record: &Value) -> String {
    match get(record, "custody") {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a marker names its custody, not {other:?}"),
    }
}

fn armed(fixture: &Fixture) -> Vec<String> {
    let custody = fixture.at("custody");
    let Ok(entries) = fs::read_dir(&custody) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.expect("the entry reads").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with("fis-") && name.ends_with(".json"))
        .collect()
}

fn exited_5(ran: &Ran) {
    assert_eq!(ran.code, Some(5), "{}", ran.out());
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_a_lost_start_s_retries_keeps_the_controller_s_loss_in_the_receipt() {
    let mut fixture = Fixture::new("signal-start");
    let lost = ("start_lost", Value::Integer(1000u64.into()));
    plan(&fixture, vec![lost], observe(&["timeout", "restored"]));
    let (ran, _) = signalled(
        &mut fixture,
        &episode("s6"),
        1,
        "a resent start",
        |fixture| fixture.count("fis start-experiment") >= 2,
    );
    exited_5(&ran);
    assert_eq!(
        (ran.text("status"), ran.text("experiment_id")),
        ("CONTROLLER_LOST".to_owned(), "EXP1".to_owned()),
        "{}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_the_template_s_creation_keeps_the_host_quarantined_under_the_tag() {
    let mut fixture = Fixture::new("signal-creation-held");
    let held = hang("create-experiment-template", 5.0);
    plan(&fixture, vec![held], observe(&["timeout", "restored"]));
    let creation = called("fis create-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s5"), 1, "the creation", creation);
    exited_5(&ran);
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    let token = ran.text("template_unconfirmed");
    assert_eq!(token, ran.text("template_token"), "{}", ran.out());
    assert!(
        fixture.at("custody/fis-s5.json").exists(),
        "the marker armed before the creation stays"
    );
    let record = marker(&fixture, "fis-s5.json");
    let named = format!("template tagged request={token} may remain");
    assert!(custody(&record).contains(&named), "{record:?}");
    assert!(
        get(&record, "durable").is_some_and(kestrike_tools::python::truthy),
        "{record:?}"
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_cleanup_is_the_episode_s_failure_and_run_status() {
    let unsignalled = |fixture: &Fixture| {
        let held = hang("delete-experiment-template", 3.0);
        plan(fixture, vec![held], observe(&["timeout", "restored"]));
    };
    let mut fixture = Fixture::new("signal-cleanup");
    unsignalled(&fixture);
    let deletion = called("fis delete-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s1"), 1, "the deletion", deletion);
    exited_5(&ran);
    assert_eq!(
        (ran.text("verdict"), ran.text("status")),
        ("INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned()),
        "{}",
        ran.out()
    );
    let retained = "the experiment template EXT1 was not deleted";
    assert_eq!(ran.text("first_failure"), retained, "{}", ran.out());
    assert_eq!(
        fixture.count("fis delete-experiment-template"),
        1,
        "cleanup finished its deletion"
    );
    let mut control = Fixture::new("signal-cleanup-control");
    unsignalled(&control);
    let ran = control.run_episode(episode("s1"));
    assert_eq!(
        (ran.code, ran.text("status"), ran.text("first_failure")),
        (Some(1), "COMPLETED".to_owned(), retained.to_owned()),
        "{}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_the_template_s_creation_leaves_its_tag_discovered_or_recorded() {
    let mut fixture = Fixture::new("signal-creation-tag");
    let held = hang("create-experiment-template", 5.0);
    plan(&fixture, vec![held], observe(&["timeout", "restored"]));
    let creation = called("fis create-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s2"), 1, "the creation", creation);
    exited_5(&ran);
    assert!(
        fixture.count("fis list-experiment-templates") >= 1,
        "cleanup looked for the request's tag: {:?}",
        fixture.calls()
    );
    let deleted = fixture.logged("deleted-ids.log");
    let unconfirmed = match ran.get("template_unconfirmed") {
        Some(Value::String(token)) => token.to_string(),
        _ => String::new(),
    };
    assert!(
        deleted == ["EXT1"] || unconfirmed == ran.text("template_token"),
        "{deleted:?}: {}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_the_restoration_poll_leaves_the_fault_end_unconfirmed_and_quarantined() {
    let mut fixture = Fixture::new("signal-restoration");
    let aws = vec![
        ("volume_status", string("impaired")),
        hang("describe-volume-status", 1.5),
    ];
    plan(&fixture, aws, observe(&["timeout", "restored"]));
    let poll = called("ec2 describe-volume-status");
    let (ran, _) = signalled(
        &mut fixture,
        &episode("s3"),
        1,
        "the restoration poll",
        poll,
    );
    exited_5(&ran);
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    assert!(
        std::path::Path::new(&ran.text("quarantine")).exists(),
        "{}",
        ran.out()
    );
    assert!(
        fixture.count("ec2 describe-volume-status") > 1,
        "the poll ran again in cleanup"
    );
}

fn stop_s_wait(stopping: f64) -> Vec<(&'static str, Value)> {
    vec![
        ("run_seconds", Value::Integer(100u64.into())),
        ("stopping_seconds", Value::Float(stopping)),
    ]
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_the_stop_s_wait_for_the_end_leaves_the_fault_end_unconfirmed_and_quarantined() {
    let mut fixture = Fixture::new("signal-stop-unconfirmed");
    plan(&fixture, stop_s_wait(30.0), observe(&["restored"]));
    let wait = polled_after_the_stop();
    let (ran, _) = signalled(&mut fixture, &episode("s4"), 1, "a poll of the stop", wait);
    exited_5(&ran);
    assert_eq!(ran.text("abort"), "issued", "{}", ran.out());
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    assert!(
        std::path::Path::new(&ran.text("quarantine")).exists(),
        "{}",
        ran.out()
    );
    assert_eq!(armed(&fixture).len(), 1, "the quarantine stands");
}

fn epoch(fixture: &Fixture, name: &str) -> Duration {
    let text = fs::read_to_string(fixture.at(name)).expect("the stand-in wrote its time");
    Duration::from_secs_f64(text.trim().parse().expect("a time in seconds"))
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_during_the_stop_s_wait_lets_cleanup_see_the_end_and_lift_the_quarantine() {
    let mut fixture = Fixture::new("signal-stop-lifted");
    let stopping = 1.0;
    plan(&fixture, stop_s_wait(stopping), observe(&["restored"]));
    let wait = polled_after_the_stop();
    let (ran, sent) = signalled(&mut fixture, &episode("s5"), 1, "a poll of the stop", wait);
    let after = sent.duration_since(UNIX_EPOCH).expect("past the epoch");
    let into = after.saturating_sub(epoch(&fixture, "stopped"));
    assert!(
        into < Duration::from_secs_f64(stopping),
        "the signal fell {into:?} into the stop's {stopping} s"
    );
    exited_5(&ran);
    assert_eq!(ran.text("abort"), "stopped", "{}", ran.out());
    assert_eq!(ran.get("fault_end_unconfirmed"), None, "{}", ran.out());
    assert_eq!(
        fixture.count("fis stop-experiment"),
        1,
        "no second stop request"
    );
    assert_eq!(
        armed(&fixture),
        Vec::<String>::new(),
        "the quarantine was lifted"
    );
}

#[ignore = "a process case of the FIS controller; run it with --ignored"]
#[test]
fn a_signal_stops_the_live_fault_keeps_the_receipt_and_starts_no_later_profile() {
    let mut fixture = Fixture::new("signal-campaign");
    let mut lane = observe(&["timeout"]);
    if let Value::Object(members) = &mut lane {
        members.insert("seconds", Value::Integer(30u64.into()));
    }
    fixture.plan(None, Some(lane));
    let run = Run {
        profile: Some("fis-read-latency fis-pause"),
        campaign: true,
        episode: Some("c1".to_owned()),
        ..Run::default()
    };
    let (ran, _) = signalled(&mut fixture, &run, 60, "the fault's start", fault_started);
    exited_5(&ran);
    assert_eq!(
        (ran.text("status"), ran.text("abort")),
        ("CONTROLLER_LOST".to_owned(), "stopped".to_owned()),
        "{}",
        ran.out()
    );
    assert!(
        ran.text("first_failure").contains("interrupted by signal"),
        "{}",
        ran.out()
    );
    assert_eq!(
        fixture.count("fis start-experiment"),
        1,
        "no later profile was injected"
    );
    assert!(
        ran.out()
            .contains("- fis-pause: unrun; the campaign was interrupted"),
        "{}",
        ran.out()
    );
}
