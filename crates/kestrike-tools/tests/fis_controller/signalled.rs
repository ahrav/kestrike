use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike_tools::json::{self, Value};

use crate::fis_support::process::{Fixture, LIMIT, Ran, Run};
use crate::fis_support::role_aws::{get, object, string};

use super::case_support::{
    held, observe, observe_with, plan_on_the_volume, read_json, text, verdict,
};

const WAIT: Duration = Duration::from_secs(20);

const INTERRUPTED: &str = "the controller was interrupted by signal 15";

fn hang(verb: &str, seconds: f64) -> (&'static str, Value) {
    ("hang", object(vec![(verb, Value::Float(seconds))]))
}

fn episode(name: &str) -> Run<'static> {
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
fn signalled(
    fixture: &mut Fixture,
    run: &Run<'_>,
    seconds: u64,
    what: &str,
    mut seen: impl FnMut(&Fixture) -> bool,
) -> (Ran, SystemTime) {
    for name in ["calls.log", "requests.log", "stopped", "gets", "observer"] {
        assert!(
            !fixture.at(name).exists(),
            "a fresh fixture holds no {name}"
        );
    }
    assert!(
        run.manifest.is_none(),
        "the duration's manifest is the one written here"
    );
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(seconds.into()))]);
    fixture.write_operator();
    let argv = fixture.argv(run, &manifest);
    let environ = fixture.environ(&run.environ);
    let running = fixture.start(&argv, &environ);
    let pid = libc::pid_t::try_from(running.pid()).expect("a process id fits");
    let watched = catch_unwind(AssertUnwindSafe(|| {
        let begun = Instant::now();
        while !seen(fixture) {
            if ended(running.pid())? {
                return Err(format!("the controller ended before {what}"));
            }
            if begun.elapsed() > WAIT {
                return Err(format!("{what} was not seen within {WAIT:?}"));
            }
            thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: `running` holds the controller unreaped, so `pid` names that child alone.
        let sent = unsafe { libc::kill(pid, libc::SIGTERM) };
        let failed = (sent != 0).then(std::io::Error::last_os_error);
        Ok((failed, SystemTime::now()))
    }));
    if let Ok(Ok((None, sent))) = watched {
        return (fixture.finish(running.wait(LIMIT)), sent);
    }
    if let Ok(Ok((Some(failed), _))) = &watched
        && failed.raw_os_error() == Some(libc::ESRCH)
    {
        panic!("the signal's kill found no controller: {failed}");
    }
    // SAFETY: `running` holds the group's leader unreaped, so its group id `pid` names that
    // group alone.
    let killed = unsafe { libc::kill(-pid, libc::SIGKILL) };
    let (status, out, err) = running.wait(LIMIT);
    match watched {
        Err(payload) => resume_unwind(payload),
        Ok(Err(reason)) => panic!("{reason}; kill {killed}, {status:?}: {out}{err}"),
        Ok(Ok((failed, _))) => panic!("the signal's kill gave {failed:?}; {status:?}: {out}{err}"),
    }
}

fn ended(pid: u32) -> Result<bool, String> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child runs, and `WNOWAIT` leaves
    // the child waitable for `Child::wait`.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(
            libc::P_PID,
            pid,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        );
        if found != 0 {
            return Err(format!("waitid: {}", std::io::Error::last_os_error()));
        }
        Ok(info.si_pid() != 0)
    }
}

fn requested(fixture: &Fixture, call: &str) -> usize {
    let log = match fs::read_to_string(fixture.at("requests.log")) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("requests.log: {error}"),
    };
    log.lines()
        .filter(|line| *line == call || line.starts_with(&format!("{call} ")))
        .count()
}

fn called_times(call: &'static str, times: usize) -> impl FnMut(&Fixture) -> bool {
    move |fixture| fixture.count(call) >= times && requested(fixture, call) >= times
}

fn called(call: &'static str) -> impl FnMut(&Fixture) -> bool {
    called_times(call, 1)
}

fn read_count(fixture: &Fixture, name: &str) -> Option<u64> {
    fs::read_to_string(fixture.at(name))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn polled_after_the_stop() -> impl FnMut(&Fixture) -> bool {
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
    let log = match fs::read_to_string(fixture.at("observer/c1-fis-read-latency.jsonl")) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return false,
        Err(error) => panic!("the observer log: {error}"),
    };
    log.lines()
        .filter_map(|line| json::parse(line).ok())
        .any(|event| {
            get(&event, "kind") == Some(&string("fault-start"))
                && get(&event, "episode") == Some(&string("c1-fis-read-latency"))
                && get(&event, "role") == Some(&string("fis"))
        })
}

fn armed(fixture: &Fixture) -> Vec<String> {
    let custody = fixture.at("custody");
    fs::read_dir(&custody)
        .unwrap_or_else(|error| panic!("{}: {error}", custody.display()))
        .map(|entry| entry.expect("the entry reads").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with("fis-") && name.ends_with(".json"))
        .collect()
}

fn exited_5(ran: &Ran) {
    assert_eq!(ran.code, Some(5), "{}", ran.out());
}

fn interrupted_in_the_run(ran: &Ran) {
    assert_eq!(ran.text("first_failure"), INTERRUPTED, "{}", ran.out());
}

fn quarantined_in_its_custody(fixture: &Fixture, ran: &Ran, episode: &str) {
    let marker = fixture.at(&format!("custody/fis-{episode}.json"));
    assert_eq!(
        Path::new(&ran.text("quarantine")),
        marker.as_path(),
        "{}",
        ran.out()
    );
    assert!(marker.exists(), "{}", marker.display());
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_a_lost_start_s_retries_keeps_the_controller_s_loss_in_the_receipt() {
    let mut fixture = Fixture::new("signal-start");
    let lost = ("start_lost", Value::Integer(1000u64.into()));
    plan_on_the_volume(&fixture, vec![lost], observe(&["timeout", "restored"]));
    let resent = called_times("fis start-experiment", 2);
    let (ran, _) = signalled(&mut fixture, &episode("s6"), 1, "a resent start", resent);
    exited_5(&ran);
    assert_eq!(
        (ran.text("status"), ran.text("experiment_id")),
        ("CONTROLLER_LOST".to_owned(), "EXP1".to_owned()),
        "{}",
        ran.out()
    );
    interrupted_in_the_run(&ran);
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_the_template_s_creation_keeps_the_host_quarantined_under_the_tag() {
    let mut fixture = Fixture::new("signal-creation-held");
    let held = hang("create-experiment-template", 5.0);
    plan_on_the_volume(&fixture, vec![held], observe(&["timeout", "restored"]));
    let creation = called("fis create-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s5"), 1, "the creation", creation);
    exited_5(&ran);
    interrupted_in_the_run(&ran);
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    let token = ran.text("template_unconfirmed");
    assert_eq!(token, ran.text("template_token"), "{}", ran.out());
    let armed_at = fixture.at("custody/fis-s5.json");
    assert!(
        armed_at.exists(),
        "the marker armed before the creation stays"
    );
    let record = read_json(&armed_at);
    let named = format!("template tagged request={token} may remain");
    assert!(text(&record, "custody").contains(&named), "{record:?}");
    assert!(
        get(&record, "durable").is_some_and(kestrike_tools::python::truthy),
        "{record:?}"
    );
}

fn deletion_held(fixture: &Fixture, seconds: f64) {
    let held = hang("delete-experiment-template", seconds);
    plan_on_the_volume(fixture, vec![held], observe(&["timeout", "restored"]));
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_cleanup_is_the_episode_s_failure_and_run_status() {
    let mut fixture = Fixture::new("signal-cleanup");
    deletion_held(&fixture, 3.0);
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
        "cleanup asked for the deletion once"
    );
    let mut control = Fixture::new("signal-cleanup-control");
    deletion_held(&control, 3.0);
    let ran = control.run_episode(episode("s1"));
    assert_eq!(
        (verdict(&ran), ran.text("status"), ran.text("first_failure")),
        (
            (Some(1), "INCONCLUSIVE".to_owned()),
            "COMPLETED".to_owned(),
            retained.to_owned()
        ),
        "{}",
        ran.out()
    );
    let mut fixture = Fixture::new("signal-cleanup-deleted");
    deletion_held(&fixture, 1.0);
    let deletion = called("fis delete-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s1"), 1, "the deletion", deletion);
    exited_5(&ran);
    assert_eq!(
        (ran.text("verdict"), ran.text("status")),
        ("INCONCLUSIVE".to_owned(), "CONTROLLER_LOST".to_owned()),
        "{}",
        ran.out()
    );
    assert!(
        ran.text("first_failure").contains("during cleanup"),
        "{}",
        ran.out()
    );
    assert_eq!(fixture.logged("deleted-ids.log"), ["EXT1"]);
    assert!(
        fixture.at("template-deleted").exists(),
        "the deletion finished"
    );
    let mut control = Fixture::new("signal-cleanup-deleted-control");
    deletion_held(&control, 1.0);
    let ran = control.run_episode(episode("s1"));
    assert_eq!(verdict(&ran), held(), "{}", ran.out());
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_the_template_s_creation_leaves_its_tag_discovered_or_recorded() {
    let mut fixture = Fixture::new("signal-creation-tag");
    let held = hang("create-experiment-template", 5.0);
    plan_on_the_volume(&fixture, vec![held], observe(&["timeout", "restored"]));
    let creation = called("fis create-experiment-template");
    let (ran, _) = signalled(&mut fixture, &episode("s2"), 1, "the creation", creation);
    exited_5(&ran);
    interrupted_in_the_run(&ran);
    let token = ran.text("template_token");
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
        deleted == ["EXT1"] || unconfirmed == token,
        "{deleted:?}: {}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_the_restoration_poll_leaves_the_fault_end_unconfirmed_and_quarantined() {
    let mut fixture = Fixture::new("signal-restoration");
    let aws = vec![
        ("volume_status", string("impaired")),
        hang("describe-volume-status", 1.5),
    ];
    plan_on_the_volume(&fixture, aws, observe(&["timeout", "restored"]));
    let poll = called("ec2 describe-volume-status");
    let (ran, _) = signalled(
        &mut fixture,
        &episode("s3"),
        1,
        "the restoration poll",
        poll,
    );
    exited_5(&ran);
    interrupted_in_the_run(&ran);
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    quarantined_in_its_custody(&fixture, &ran, "s3");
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

fn epoch(fixture: &Fixture, name: &str) -> Duration {
    let text = fs::read_to_string(fixture.at(name)).expect("the stand-in wrote its time");
    Duration::from_secs_f64(text.trim().parse().expect("a time in seconds"))
}

fn into_the_stop(fixture: &Fixture, sent: SystemTime) -> Duration {
    let after = sent.duration_since(UNIX_EPOCH).expect("past the epoch");
    let stopped = epoch(fixture, "stopped");
    after
        .checked_sub(stopped)
        .unwrap_or_else(|| panic!("the signal at {after:?} precedes the stop at {stopped:?}"))
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_the_stop_s_wait_for_the_end_leaves_the_fault_end_unconfirmed_and_quarantined() {
    let mut fixture = Fixture::new("signal-stop-unconfirmed");
    plan_on_the_volume(&fixture, stop_s_wait(30.0), observe(&["restored"]));
    let wait = polled_after_the_stop();
    let (ran, sent) = signalled(&mut fixture, &episode("s4"), 1, "a poll of the stop", wait);
    let into = into_the_stop(&fixture, sent);
    let window = Duration::from_secs(2);
    assert!(
        into < window,
        "the signal fell {into:?} into the stop's wait of {window:?}"
    );
    exited_5(&ran);
    assert_eq!(ran.text("abort"), "issued", "{}", ran.out());
    assert!(ran.flag("fault_end_unconfirmed"), "{}", ran.out());
    quarantined_in_its_custody(&fixture, &ran, "s4");
    assert_eq!(armed(&fixture).len(), 1, "the quarantine stands");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_during_the_stop_s_wait_lets_cleanup_see_the_end_and_lift_the_quarantine() {
    let mut fixture = Fixture::new("signal-stop-lifted");
    let stopping = 1.0;
    plan_on_the_volume(&fixture, stop_s_wait(stopping), observe(&["restored"]));
    let wait = polled_after_the_stop();
    let (ran, sent) = signalled(&mut fixture, &episode("s5"), 1, "a poll of the stop", wait);
    let into = into_the_stop(&fixture, sent);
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
    let mut control = Fixture::new("signal-stop-refused");
    let mut refused = stop_s_wait(stopping);
    refused.push(("stop_refusals", Value::Integer(1u64.into())));
    plan_on_the_volume(&control, refused, observe(&["restored"]));
    let ran = control.run_episode(episode("s5"));
    assert_eq!(
        control.count("fis stop-experiment"),
        2,
        "a refused stop is asked for again: {}",
        ran.out()
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_signal_stops_the_live_fault_keeps_the_receipt_and_starts_no_later_profile() {
    let mut fixture = Fixture::new("signal-campaign");
    let seconds = ("seconds", Value::Integer(30u64.into()));
    fixture.plan(None, Some(observe_with(&["timeout"], vec![seconds])));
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
        ran.stdout
            .contains("- fis-pause: unrun; the campaign was interrupted"),
        "{}",
        ran.out()
    );
    let mut control = Fixture::new("signal-campaign-control");
    let ran = control.run_episode(run);
    let tokens = control.logged("start-tokens.log");
    assert_eq!(
        tokens.len(),
        2,
        "the unsignalled campaign, under the fixture's plans and profiles of 1 s, starts its later \
         profile: {}",
        ran.out()
    );
    let receipts: Vec<&str> = ran
        .stderr
        .lines()
        .filter_map(|line| line.strip_prefix("receipt: "))
        .collect();
    assert_eq!(receipts.len(), 2, "{}", ran.out());
    for ((profile, token), receipt) in ["fis-read-latency", "fis-pause"]
        .iter()
        .zip(&tokens)
        .zip(receipts)
    {
        let receipt = read_json(Path::new(receipt));
        let section = get(&receipt, "fis");
        let named = section.and_then(|section| get(section, "profile"));
        let started = section.and_then(|section| get(section, "start_token"));
        assert_eq!(
            (named, started),
            (Some(&string(profile)), Some(&string(token))),
            "{receipt:?}"
        );
    }
}
