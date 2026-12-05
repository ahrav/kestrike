//! The cases replay the `kill` and `verdicts` rows of `close_recorded.json`, hold the self-test's case
//! of a kill whose group had ended, and end a case at its kill point through [`Lane::finish`]. Each
//! case's child is the test executable under the role of `close_tests.rs`.

use std::fs;

use super::kill_verdict;
use crate::hardware_host::System;
use crate::hardware_run::close::tests::{
    Fast, Gated, Inputs, Kept, OUTSIDE, record, replay, rows, started, supervised,
};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::tests::{Place, case, entry, role};
use crate::hardware_run::{Closing, Ended, Lane};
use crate::json::{self, Object, Value};
use crate::process::Interrupt;
use crate::text::Text;

fn closing(grace: &str) -> Closing {
    let declared = format!(
        r#"{{"id": "the::case", "grace": {grace}, "closes_on_sigterm": false, "restoration": null}}"#
    );
    let Value::Object(declared) = json::parse(&declared).expect("JSON") else {
        panic!("an object");
    };
    Closing::new(&declared, None).expect("the close is admitted")
}

fn live<'a>(place: &Place, interrupt: &'a Interrupt, declaration: &str) -> Lane<'a, System> {
    let host = place.host(place.observer.as_os_str());
    Lane::new(&host, role("owner", declaration), interrupt, System).expect("the lane is made")
}

fn status(status: Option<i32>) -> Value {
    status.map_or(Value::Null, |status| {
        json::parse(&status.to_string()).expect("a status")
    })
}

#[test]
fn every_recorded_kill_sets_the_script_s_members_and_sentences() {
    for row in rows("kill") {
        replay(&row, Gated::new, |lane, inputs: Inputs<'_>| {
            let child = inputs.child.expect("a case's child");
            let killed = lane.kill(
                inputs.case,
                inputs.closing,
                child,
                inputs.relayed,
                inputs.entry,
            );
            match killed {
                Ok(killed) => status(killed),
                Err(error) => panic!("the kill ends: {error}"),
            }
        });
    }
}

#[test]
fn a_kill_of_a_group_that_already_ended_sends_nothing_and_marks_nothing() {
    let kill = |mode: &str| {
        let place = Place::new("kill-ended");
        let interrupt = Interrupt::new();
        let mut lane = live(&place, &interrupt, "{}");
        let kept: Kept = started(&place, mode);
        let mut entry = entry();
        let status = lane
            .kill(
                &case("30"),
                &closing("1"),
                &kept.child,
                &mut Vec::new(),
                &mut entry,
            )
            .expect("the kill ends");
        let state = held(kept.child.id()).expect("the leader's state");
        (status, entry, place.markers(), state)
    };
    let (status, entry, markers, state) = kill("exit-0");
    assert_eq!(status, Some(0));
    assert_eq!(entry.get("killed"), None);
    assert_eq!(
        markers,
        Vec::<String>::new(),
        "no marker for a kill that was never sent"
    );
    assert_eq!(state, Held::Ended(0), "the kill reaps nothing");
    let (status, entry, markers, state) = kill("wait");
    assert_eq!(status, Some(-libc::SIGKILL));
    let killed = entry.get("killed");
    assert!(matches!(killed, Some(Value::Object(event)) if event.get("kind").is_some()));
    assert_eq!(markers, ["killed-e1.json"]);
    assert_eq!(state, Held::Ended(-libc::SIGKILL));
}

#[test]
fn every_recorded_verdict_of_a_kill_gives_the_script_s_first_failure() {
    for row in rows("verdicts") {
        let Some(Value::Object(entry)) = row.get("entry") else {
            panic!("a row holds its entry");
        };
        let Some(Value::Array(missing)) = entry.get("missing_witnesses") else {
            panic!("a row holds its missing witnesses");
        };
        let missing: Vec<Text> = missing
            .iter()
            .map(|witness| match witness {
                Value::String(witness) => witness.clone(),
                other => panic!("a witness is text, not {other:?}"),
            })
            .collect();
        let status = match row.get("status") {
            Some(Value::Integer(status)) => Some(status.to_string().parse().expect("a status")),
            _ => None,
        };
        let verdict = kill_verdict(&case("30"), entry, status, &missing);
        let expected = row.get("first_failure").cloned().unwrap_or(Value::Null);
        assert_eq!(
            verdict.map_or(Value::Null, Value::String),
            expected,
            "{row:?}"
        );
    }
}

fn observed(entry: &Object) -> Vec<String> {
    match entry.get("observed") {
        Some(Value::Array(events)) => events
            .iter()
            .map(|event| match event {
                Value::Object(event) => match event.get("name") {
                    Some(Value::String(name)) => name.to_string(),
                    other => panic!("an event's name is text, not {other:?}"),
                },
                other => panic!("an event is an object, not {other:?}"),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The supervision relays the role's observation before its kill point, and the kill's one relay
/// starts from the offsets the supervision reached, so the observation stands once. The control arm
/// relays again from offset 0 and records the same observation a second time.
#[test]
fn the_kill_relays_past_the_supervision_s_offsets_and_the_ending_step_reaps_the_group() {
    let place = Place::new("kill-finish");
    let interrupt = Interrupt::new();
    let mut lane = live(&place, &interrupt, r#"{"ready": "READY", "kill": 0}"#);
    let mut entry = entry();
    let case = case("60");
    let mut guarded = supervised(&mut lane, &place, "observe-ready", "60", &mut entry);
    let supervised = &mut guarded.0;
    let pid = supervised.pid();
    let ended = supervised.ended().ok().cloned();
    let status = lane.finish(&case, &closing("5"), supervised, &mut entry);
    assert_eq!(ended, Some(Ended::Kill));
    assert_eq!(status.expect("the case ends"), Some(-libc::SIGKILL));
    assert_eq!(
        held(pid).ok(),
        Some(Held::Gone),
        "the ending step reaped the leader"
    );
    assert!(lane.held().is_empty());
    assert_eq!(observed(&entry), ["a"]);
    let killed = entry.get("killed").expect("the kill is recorded");
    assert!(matches!(killed, Value::Object(event) if event.get("kind").is_some()));
    assert_eq!(kill_verdict(&case, &entry, Some(-libc::SIGKILL), &[]), None);
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    assert_eq!(log.matches("\"kind\": \"observed\"").count(), 1, "{log}");
    assert!(place.markers().contains(&"killed-e1.json".to_owned()));
    let mut control = entry.clone();
    let mut from_zero: Vec<_> = supervised
        .relayed
        .iter()
        .map(|(stream, _)| (stream.clone(), 0))
        .collect();
    lane.relay(&case, &mut control, &mut from_zero)
        .expect("the control relays");
    assert_eq!(
        observed(&control).len(),
        2,
        "a relay from 0 records the line again"
    );
    let again = lane.finish(&case, &closing("5"), supervised, &mut entry);
    let refused = format!("process group {pid} names no open case of this lane");
    assert!(
        matches!(&again, Err(crate::hardware_run::Error::Refused { reason, .. })
            if reason.to_string() == refused),
        "{again:?}"
    );
}

#[test]
fn a_killed_event_that_a_malformed_log_refuses_is_an_error_behind_the_marker_and_the_signal() {
    let place = Place::new("kill-malformed");
    let interrupt = Interrupt::new();
    let mut lane = live(&place, &interrupt, r#"{"ready": "READY", "kill": 0}"#);
    let mut entry = entry();
    let case = case("60");
    let mut guarded = supervised(&mut lane, &place, "observe-ready", "60", &mut entry);
    assert_eq!(guarded.0.ended().ok(), Some(&Ended::Kill));
    let pid = guarded.0.pid();
    let log = place.observer.join("e1.jsonl");
    let mut lines = fs::read_to_string(&log).expect("the log reads");
    lines.push_str("no event\n");
    fs::write(&log, lines).expect("the log is written");
    let failed = lane.finish(&case, &closing("5"), &mut guarded.0, &mut entry);
    assert!(
        matches!(&failed, Err(crate::hardware_run::Error::Observer(error))
            if !crate::hardware_run::lane::failure(error)),
        "{failed:?}"
    );
    assert_eq!(entry.get("killed"), None);
    assert!(place.markers().contains(&"killed-e1.json".to_owned()));
    crate::hardware_run::close::tests::until("the SIGKILL ended the leader", || {
        matches!(held(pid), Ok(Held::Gone | Held::Ended(-9)))
    });
    assert_eq!(lane.running, None, "the ending step ran");
}

#[test]
fn a_relay_that_fails_behind_a_recorded_kill_is_the_kill_s_error() {
    let place = Place::new("kill-relay-fails");
    let interrupt = Interrupt::new();
    let mut lane = live(&place, &interrupt, r#"{"ready": "READY", "kill": 0}"#);
    let mut entry = entry();
    let case = case("60");
    let mut guarded = supervised(&mut lane, &place, "observe-ready", "60", &mut entry);
    assert_eq!(guarded.0.ended().ok(), Some(&Ended::Kill));
    let pid = guarded.0.pid();
    let mut stdout = fs::read_to_string(place.stdout()).expect("the stream reads");
    stdout.push_str("observe: b 2\n");
    fs::write(place.stdout(), stdout).expect("the stream is written");
    entry.insert("observed", Value::Null);
    let failed = lane.finish(&case, &closing("5"), &mut guarded.0, &mut entry);
    assert!(
        matches!(&failed, Err(crate::hardware_run::Error::Entry)),
        "{failed:?}"
    );
    assert!(matches!(entry.get("killed"), Some(Value::Object(_))));
    assert!(place.markers().contains(&"killed-e1.json".to_owned()));
    crate::hardware_run::close::tests::until("the SIGKILL ended the leader", || {
        matches!(held(pid), Ok(Held::Gone | Held::Ended(-9)))
    });
    assert_eq!(lane.running, None, "the ending step ran");
}

#[test]
fn the_kill_s_wait_runs_to_its_grace_on_the_lane_s_clock() {
    for grace in [3_u32, 5] {
        let place = Place::new("kill-grace");
        let kept = started(&place, "wait");
        let pid = kept.child.id();
        record(&place.proc, pid, "T", pid);
        record(&place.proc, OUTSIDE, "T", pid);
        let interrupt = Interrupt::new();
        let host = place.host(std::ffi::OsStr::new(""));
        let role = role("owner", r#"{"ready": "READY", "kill": 0}"#);
        let mut lane =
            Lane::new_over(&host, &place.proc, role, &interrupt, Fast::default()).expect("a lane");
        let mut entry = entry();
        let mut relayed = Vec::new();
        let closing = closing(&grace.to_string());
        let killed = lane.kill(&case("60"), &closing, &kept.child, &mut relayed, &mut entry);
        killed.expect("the kill ends");
        assert_eq!(lane.clocks.slept, grace - 1, "grace {grace}");
        assert!(lane.held().iter().any(|(group, _)| *group == pid));
    }
}
