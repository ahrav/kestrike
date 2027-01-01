//! Replays committed traces of the rearmable-watchdog model
//! `quint/watchdog.qnt` against the production [`Rearmable`] and its worker
//! thread over the scripted timer.
//!
//! One model tick is one second on the scripted clock and the deadline is
//! the model's two ticks, so no step waits on real time. Each model step
//! runs its owner call or advances the clock by the step's recorded `dt`,
//! with or without a wake. After a step that wakes the worker the replay
//! waits until the worker entered its next wait or its containment, and then
//! requires the step's outcome, the clock, the expiry flag, the containment
//! count, the count of waits the worker entered and the timeout of its last
//! wait to equal the model's state.
//!
//! The replay compares the production stamp with the model's `armed` after
//! every step. A single containment entry marks worker termination. On a
//! later `wake`, the replay checks that the wait count still matches the
//! model's.

use std::collections::BTreeSet;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{BOUND, Observer, Script};
use crate::native::watchdog::{self, Rearmable};
use crate::replay_trace::{self, Trace};

const MODEL: &[u8] = include_bytes!("../../../../../quint/watchdog.qnt");
/// The model's `step`, whose four choices the replay drives, with the draw of the elapsed time.
const STEP: &str = "  action step = {
    nondet dt = Set(0, 1, 2, 3).oneOf()
    any {rearm, disarm, pass(dt), wake(dt)}
  }";
const STATE: &str = "watchdogCase::watchdog::st";
/// One model tick on the scripted clock.
const TICK: Duration = Duration::from_secs(1);
/// The model's deadline in ticks.
const MODEL_DEADLINE: u32 = 2;
const FIXTURES: [(&str, &str); 11] = [
    (
        "idle_then_full_deadline",
        include_str!("replay_fixtures/idle_then_full_deadline.itf.json"),
    ),
    (
        "disarm_then_rearm",
        include_str!("replay_fixtures/disarm_then_rearm.itf.json"),
    ),
    (
        "partial_then_expiry",
        include_str!("replay_fixtures/partial_then_expiry.itf.json"),
    ),
    (
        "three_episodes",
        include_str!("replay_fixtures/three_episodes.itf.json"),
    ),
    ("step_a", include_str!("replay_fixtures/step_a.itf.json")),
    ("step_b", include_str!("replay_fixtures/step_b.itf.json")),
    ("step_c", include_str!("replay_fixtures/step_c.itf.json")),
    ("step_d", include_str!("replay_fixtures/step_d.itf.json")),
    ("step_e", include_str!("replay_fixtures/step_e.itf.json")),
    ("step_f", include_str!("replay_fixtures/step_f.itf.json")),
    (
        "disarm_at_deadline",
        include_str!("replay_fixtures/disarm_at_deadline.itf.json"),
    ),
];

/// How the replay maps a model step to production calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    /// Every model action runs its production call.
    Faithful,
    /// `DueFirst` calls `Rearmable::due` before each disarm.
    DueFirst,
    /// The model's disarm runs nothing, so the deadline keeps running.
    DisarmDropped,
    /// The model's silent advance leaves the clock where it was, so the next
    /// arm stamps a reading older than its own.
    PassDropped,
}

fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap()
}

/// What a woken worker did next.
#[derive(Debug, PartialEq, Eq)]
enum Reaction {
    /// It entered a wait with this timeout.
    Waited(Duration),
    /// It asked the supervisor to contain.
    Contained,
}

/// Waits, bounded, until the worker entered a wait past the first `waits`
/// or a containment past the first `entries`.
fn settled(script: &Script, observer: &Observer, waits: usize, entries: usize) -> Option<Reaction> {
    let start = Instant::now();
    let mut seen = script.hold.waits.lock().unwrap();
    loop {
        if observer.entries() > entries {
            return Some(Reaction::Contained);
        }
        if seen.len() > waits {
            return Some(Reaction::Waited(seen[waits]));
        }
        if start.elapsed() >= BOUND {
            return None;
        }
        seen = script
            .hold
            .waited
            .wait_timeout(seen, Duration::from_millis(2))
            .unwrap()
            .0;
    }
}

/// The timeout the model's `wait` field names: unbounded below zero, else
/// that many ticks.
fn timeout(wait: i64) -> Duration {
    u32::try_from(wait).map_or(Duration::MAX, |ticks| TICK * ticks)
}

/// Returns the text the replay compares with a recipe entry.
fn recorded_action(act: &str, ev: &Value) -> String {
    match act {
        "pass" | "wake" => format!("{act}({})", ev["dt"]),
        act => act.into(),
    }
}

/// Replays one trace and returns the `(action, outcome)` of every state,
/// `init` first.
///
/// # Errors
///
/// A trace that does not parse, whose model digest or length is wrong, or that
/// holds a number the replay cannot take as an `i64`; a trace whose first
/// state is another than `init`; otherwise the first step,
/// with its index, whose production outcome, clock, expiry flag, containment
/// count, wait count or last wait timeout differs from the model's state,
/// whose woken worker neither waited nor contained within the bound, or
/// whose event is malformed.
///
/// A nonempty recipe must contain one entry for each state after `init`;
/// the replay reports a length mismatch as `fixture recipe length` and an
/// entry that differs from the state's recorded action as
/// `action {i}: recipe`.
///
/// # Panics
///
/// If a number of a state that the replay reads is missing or is no number.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let Trace { states, meta } = replay_trace::opened::<i64>(json, MODEL, "watchdog")?;
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    if !recipe.is_empty() && recipe.len() + 1 != states.len() {
        return Err("fixture recipe length".into());
    }
    let script = Arc::new(Script::default());
    let observer = Observer::new(None);
    let mut watchdog =
        Rearmable::idle_with(TICK * MODEL_DEADLINE, observer.clone(), script.clone())
            .map_err(|e| e.to_string())?;
    observer.watched.set(watchdog.shared());
    let mut clock = 0;
    let mut reached = Vec::new();
    for (i, state) in states.iter().enumerate() {
        let model = &state[STATE];
        let ev = &model["ev"];
        let (act, res) = (
            ev["act"].as_str().ok_or("event action")?,
            ev["res"].as_str().ok_or("event outcome")?,
        );
        if i == 0 && act != "init" {
            return Err(format!("action 0: the trace starts at {act}, not at init"));
        }
        if state["mbt::actionTaken"] != act {
            return Err(format!("action {i}: the event names another action"));
        }
        if i > 0 && !recipe.is_empty() && recipe[i - 1] != recorded_action(act, ev).as_str() {
            return Err(format!("action {i}: recipe"));
        }
        if matches!(act, "pass" | "wake") {
            clock += n(ev, "dt");
        }
        let now = TICK * u32::try_from(clock).map_err(|_| format!("clock at {i}: {clock}"))?;
        let (waits, entries) = (script.hold.waits.lock().unwrap().len(), observer.entries());
        let react = || {
            settled(&script, &observer, waits, entries).ok_or(format!(
                "{act} at {i}: the worker neither waited nor contained"
            ))
        };
        let outcome = match act {
            "init" if i == 0 => {
                settled(&script, &observer, 0, 0).ok_or("init: the worker did not wait")?;
                ""
            }
            "rearm" => {
                script.release_at_reading(script.hold.held());
                let armed = watchdog.rearm();
                script.release_at_reading(false);
                if armed {
                    react()?;
                    "Armed"
                } else {
                    "Refused"
                }
            }
            "disarm" if driver == Driver::DisarmDropped => res,
            "disarm" => {
                if driver == Driver::DueFirst {
                    let stamp = watchdog::armed(&watchdog.shared());
                    let due = watchdog.due();
                    if watchdog::armed(&watchdog.shared()) != stamp {
                        return Err(format!("disarm at {i}: due changed the stamp {stamp:?}"));
                    }
                    if due != (res == "Expired") {
                        return Err(format!("disarm at {i}: due answered {due}, recorded {res}"));
                    }
                    if watchdog.expired() != due {
                        return Err(format!(
                            "disarm at {i}: due answered {due} and left the expiry flag {}",
                            !due
                        ));
                    }
                    if due && entries == 0 {
                        react()?;
                    }
                }
                let (done, returned) = mpsc::channel();
                thread::spawn(move || {
                    let expired = watchdog.disarm();
                    let _ = done.send((watchdog, expired));
                });
                let (owner, expired) = returned
                    .recv_timeout(BOUND)
                    .map_err(|_| format!("disarm at {i}: no return within the bound"))?;
                watchdog = owner;
                if expired { "Expired" } else { "Running" }
            }
            "pass" => {
                if driver != Driver::PassDropped {
                    if entries == 0 {
                        script.cross(&watchdog.shared(), now);
                    } else {
                        script.advance(now);
                    }
                }
                "Passed"
            }
            "wake" => {
                script.advance_and_wake(&watchdog.shared(), now);
                if entries > 0 {
                    "Ended"
                } else {
                    match react()? {
                        Reaction::Contained => "Contained",
                        Reaction::Waited(Duration::MAX) => "Idle",
                        Reaction::Waited(_) => "Waiting",
                    }
                }
            }
            action => return Err(format!("action {i}: unknown action {action}")),
        };
        if outcome != res {
            return Err(format!("{act} at {i}: {outcome}, recorded {res}"));
        }
        if clock != n(model, "now") {
            return Err(format!("clock at {i}: {clock}"));
        }
        let reading = *script.now.lock().unwrap();
        if reading != now {
            return Err(format!("timer at {i}: {reading:?}"));
        }
        let stamp = watchdog::armed(&watchdog.shared());
        if stamp != u32::try_from(n(model, "armed")).ok().map(|at| TICK * at) {
            return Err(format!("stamp at {i}: {stamp:?}"));
        }
        if watchdog.expired() != model["expired"].as_bool().ok_or("expiry flag")? {
            return Err(format!("expired at {i}: {}", watchdog.expired()));
        }
        if observer.entries() as i64 != n(model, "contained") {
            return Err(format!("contained at {i}: {}", observer.entries()));
        }
        let seen = script.hold.waits.lock().unwrap().clone();
        if seen.len() as i64 != n(model, "waits") {
            return Err(format!("waits at {i}: {}", seen.len()));
        }
        let last = *seen.last().ok_or("the worker never waited")?;
        if last != timeout(n(model, "wait")) {
            return Err(format!("wait at {i}: {last:?}"));
        }
        reached.push((act.to_owned(), res.to_owned()));
    }
    Ok(reached)
}

#[test]
fn committed_watchdog_traces_replay_and_reach_every_step_choice() {
    let model = std::str::from_utf8(MODEL).unwrap();
    assert!(
        model.contains(&format!("  pure val DEADLINE = {MODEL_DEADLINE}\n")),
        "the model's deadline is another than the replay's"
    );
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps =
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        replay(json, Driver::DueFirst).unwrap_or_else(|error| panic!("{name}: {error}"));
        reached.extend(steps);
    }
    // `init` and every choice of the model's `step`.
    assert_eq!(replay_trace::step_line(model, STEP), Ok(()));
    let actions: BTreeSet<&str> = reached.iter().map(|(act, _)| act.as_str()).collect();
    assert_eq!(
        actions,
        BTreeSet::from(["disarm", "init", "pass", "rearm", "wake"])
    );
    let outcomes: BTreeSet<&str> = reached.iter().map(|(_, res)| res.as_str()).collect();
    assert_eq!(
        outcomes,
        BTreeSet::from([
            "",
            "Armed",
            "Contained",
            "Ended",
            "Expired",
            "Idle",
            "Passed",
            "Refused",
            "Running",
            "Waiting",
        ])
    );
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

/// The trace's first disarm finds the clock at the deadline with the arm unexpired: the model records
/// `Expired` and sets `latched`. The model's second disarm records `Expired` and clears `latched`;
/// `contained` stays at 1.
#[test]
fn the_trace_of_a_disarm_at_the_deadline_expires_by_the_disarm_s_own_reading() {
    let json = fixture("disarm_at_deadline");
    let mut trace: Value = serde_json::from_str(json).unwrap();
    replay_trace::plain::<i64>(&mut trace).unwrap();
    let states = trace["states"].as_array().unwrap();
    let state = |at: usize| &states[at][STATE];
    let outcome = |at: usize| {
        let ev = &state(at)["ev"];
        (ev["act"].as_str().unwrap(), ev["res"].as_str().unwrap())
    };
    assert_eq!(states.len(), 5);
    let (before, latching, second) = (state(2), state(3), state(4));
    assert_eq!(
        n(before, "now") - n(before, "armed"),
        i64::from(MODEL_DEADLINE),
        "the clock stands at the deadline"
    );
    assert_eq!(before["expired"], false, "the arm is unexpired");
    assert_eq!(outcome(3), ("disarm", "Expired"));
    assert_eq!(
        (&latching["latched"], n(latching, "contained")),
        (&true.into(), 1)
    );
    assert_eq!(outcome(4), ("disarm", "Expired"));
    assert_eq!(
        (&second["latched"], n(second, "contained")),
        (&false.into(), 1)
    );
    for driver in [Driver::Faithful, Driver::DueFirst] {
        replay(json, driver).unwrap();
    }
    let mut running: Value = serde_json::from_str(json).unwrap();
    running["states"][3][STATE]["ev"]["res"] = "Running".into();
    let running = running.to_string();
    assert_eq!(
        replay(&running, Driver::Faithful).unwrap_err(),
        "disarm at 3: Expired, recorded Running"
    );
    assert_eq!(
        replay(&running, Driver::DueFirst).unwrap_err(),
        "disarm at 3: due answered true, recorded Running"
    );
}

/// A text of the model whose `step` holds one more choice is refused, also
/// beside the committed declaration in a comment.
#[test]
fn negative_control_a_watchdog_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// Each wrong driver drops one production call a model step stands for. A
/// dropped disarm leaves the stamp that the model's disarm clears. A dropped
/// silent advance leaves the scripted timer behind the model's clock at that
/// step.
#[test]
fn negative_control_a_driver_that_drops_a_call_fails_the_replay() {
    // `Driver::DisarmDropped` leaves the 0ns rearm stamp in place when disarm should clear it at step 2.
    assert_eq!(
        replay(fixture("disarm_then_rearm"), Driver::DisarmDropped).unwrap_err(),
        "stamp at 2: Some(0ns)"
    );
    // three_episodes: rearm, wake(1), disarm, pass(3), ...
    assert_eq!(
        replay(fixture("three_episodes"), Driver::PassDropped).unwrap_err(),
        "timer at 4: 1s"
    );
}

/// A trace that starts past `init` is refused at state 0, and one of another
/// length than its steps ahead of any state.
#[test]
fn negative_control_a_watchdog_trace_that_is_not_whole_is_refused() {
    replay_trace::refuses_a_partial_trace(fixture("step_a"), ("watchdog", STATE), |json| {
        replay(json, Driver::Faithful)
    });
}

/// A trace that records another outcome or another wait than the model's
/// fails the faithful replay at the perturbed state, and a trace of another
/// model text is refused before any step.
#[test]
fn negative_control_a_perturbed_trace_fails_the_replay_at_the_perturbed_state() {
    // idle_then_full_deadline: wake(3), rearm, wake(1), wake(1), disarm, rearm.
    let json = fixture("idle_then_full_deadline");
    let (refused, armed) = (r#""res":"Refused""#, r#""res":"Armed""#);
    assert_eq!(json.matches(refused).count(), 1);
    assert_eq!(
        replay(&json.replace(refused, armed), Driver::Faithful).unwrap_err(),
        "rearm at 6: Refused, recorded Armed"
    );
    let (one, two) = (r##""wait":{"#bigint":"1"}"##, r##""wait":{"#bigint":"2"}"##);
    // The first state that records a one-tick wait is the first `wake(1)`.
    assert!(json.contains(one));
    assert_eq!(
        replay(&json.replacen(one, two, 1), Driver::Faithful).unwrap_err(),
        "wait at 3: 1s"
    );
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["states"][4][STATE]["ev"]["dt"] = serde_json::json!({"#bigint": "0"});
    trace["#meta"]["watchdog"]["recipe"][3] = "wake(0)".into();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "wake at 4: Waiting, recorded Contained"
    );
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["states"][1][STATE]["now"] = serde_json::json!({"#bigint": "2"});
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "clock at 1: 3"
    );
    let digest = r#""model_sha256":""#;
    assert_eq!(json.matches(digest).count(), 1);
    assert_eq!(
        replay(
            &json.replace(digest, r#""model_sha256":"0"#),
            Driver::Faithful
        )
        .unwrap_err(),
        "fixture model digest"
    );
}

/// A directed trace whose state records another action or elapsed time than
/// its recipe entry fails at that state, and a recipe of another length fails
/// the trace before any state replays.
#[test]
fn a_trace_off_its_declared_recipe_fails_at_that_action() {
    // partial_then_expiry: rearm, wake(0), wake(1), pass(1), wake(0), wake(2),
    // disarm, rearm, disarm.
    let off = |edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(fixture("partial_then_expiry")).unwrap();
        edit(&mut trace);
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    for (index, entry, error) in [
        (1, "wake(1)", "action 2: recipe"),
        (3, "pass(2)", "action 4: recipe"),
        (6, "rearm", "action 7: recipe"),
    ] {
        assert_eq!(
            off(&|trace| trace["#meta"]["watchdog"]["recipe"][index] = entry.into()),
            error
        );
    }
    assert_eq!(
        off(&|trace| {
            trace["#meta"]["watchdog"]["recipe"]
                .as_array_mut()
                .unwrap()
                .pop();
        }),
        "fixture recipe length"
    );
}
