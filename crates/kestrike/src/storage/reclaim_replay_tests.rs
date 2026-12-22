//! Replays committed traces of the reclaim model `quint/reclaim.qnt` against a live [`Storage`] on the heap-backed platform: one slot, two registered readers, and the retirement, certification, service and reuse of the slot's object.
//!
//! Each model step runs the storage code for one model action: a reader's `enter` or the exit of its guard, a lease's test-only `duplicate` or its drop, the resident's test-only `retire` over the production retirement, one `Storage::certify` funded for one record, one `Storage::service`, or the next object's publication through [`handoff`], which reserves, completes and hands off. The replay then requires the call's return, and the outcome the replay derives from it, to equal the step's recorded event, and the era report, both registration records' pins, the slot's state, incarnation, count and stamp, the pass cursor and `Storage::outstanding` to equal the model's state.
//! The model's `watch`, `returns` and `published` are history its invariants read; they stay inside the model, where `quint run --invariant safety` checks them as each trace is generated.
//!
//! Each reader runs on its own thread, which owns the reader's [`Registration`] and holds its guard between an entry and the exit, since a guard borrows its registration and stays on the thread that pinned. The replay sends one command at a time and waits for its reply, so one call runs at a time in the model's order.
//!
//! `bash scripts/tool.sh reclaim_fixtures --quint QUINT --output DIR` writes the traces with `quint run --mbt`: five directed recipes and six traces of eighteen steps of the model's own `step` under pinned seeds. Each trace names the model's sha256, and a trace of another model text fails before any state replays.
//! So does a trace whose state count is not its recorded steps plus one. A trace whose first state is another action than `init` fails at that state, and a state whose pin rows name other readers than 0 and then 1, whose incarnation lies outside `u32`, or whose pass records a negative smallest pin, fails at its index.
//! The replay is evidence for exactly the schedules these traces record.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::budget::WorkBudget;
use super::grace_tests::{handoff, refs, retire_era, unclaimed_storage};
use super::owner::Storage;
use super::register::{PinError, Registration};
use super::release::{Outstanding, certify_minimum};
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::{ExtentLease, RegistrationIndex, Resident, RetireOutcome, SlotIndex};

const MODEL: &[u8] = include_bytes!("../../../../quint/reclaim.qnt");
const STATE: &str = "reclaimCase::reclaim::st";
/// The model's value for a pass that has seen no pin.
const NOPIN: i64 = 1000;
/// The model's readers, one registration record each.
const READERS: usize = 2;
/// Steps that fund any one service call on the one-slot storage.
const SERVICE: usize = 400;

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("reclaim_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

const FIXTURES: [(&str, &str); 11] = fixtures![
    "anchorLast",
    "rightLast",
    "pinnedReaderHolds",
    "reuse",
    "leases",
    "step_a",
    "step_b",
    "step_c",
    "step_d",
    "step_e",
    "step_f",
];

/// How the replay maps a model step to production calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    /// Every model action runs its storage code.
    Faithful,
    /// The model's exit leaves the guard in place.
    ExitDropped,
    /// The model's dropped lease stays held.
    UnleaseDropped,
    /// The model's certification call that completes a pass runs nothing.
    CompletionSkipped,
}

/// What the replay asks of a reader's thread.
enum Command {
    Enter,
    Exit,
}

/// The replay's end of one reader's thread: where it sends commands and where each reply arrives.
type Link = (Sender<Command>, Receiver<Result<(), PinError>>);

/// One reader: its registration lives on the thread, and a guard lives there from an `Enter` to the next `Exit`. The thread ends when its command channel closes, dropping the guard, if any, and then the registration.
fn reader(
    mut registration: Registration<'static, TestPlatform>,
    commands: Receiver<Command>,
    replies: Sender<Result<(), PinError>>,
) {
    while let Ok(Command::Enter) = commands.recv() {
        match registration.enter() {
            Ok(guard) => {
                replies.send(Ok(())).unwrap();
                let Ok(Command::Exit) = commands.recv() else {
                    return;
                };
                guard.exit();
                replies.send(Ok(())).unwrap();
            }
            Err(refused) => replies.send(Err(refused)).unwrap(),
        }
    }
}

/// Replaces every ITF big integer with a JSON number.
fn plain(v: &mut Value) {
    match v {
        Value::Object(map) if map.contains_key("#bigint") => {
            *v = map["#bigint"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .unwrap()
                .into();
        }
        Value::Object(map) => map.values_mut().for_each(plain),
        Value::Array(list) => list.iter_mut().for_each(plain),
        _ => {}
    }
}

fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap()
}

/// What the storage holds, in the order the model's state is read: the era, the certified era, both pins with zero for an inactive record, the slot's state, incarnation and count, its stamp while retired, the pass as its start era, smallest pin and next record, and what is outstanding.
type Held = (
    u64,
    u64,
    [u64; READERS],
    (SlotState, u32),
    usize,
    Option<u64>,
    Option<(u64, u64, usize)>,
    Outstanding,
);

fn held(storage: &Storage<TestPlatform>, slot: usize) -> Held {
    let eras = storage.era_report().unwrap();
    let pin = |record| {
        storage
            .registration_report(RegistrationIndex(record))
            .unwrap()
            .pinned_era
            .unwrap_or(0)
    };
    let state = storage.slot_state(SlotIndex(slot)).unwrap();
    let cursor = storage.grace_cursor().load();
    (
        eras.era,
        eras.certified,
        [pin(0), pin(1)],
        state,
        refs(storage, slot),
        (state.0 == SlotState::Retired).then(|| retire_era(storage, slot)),
        cursor
            .in_progress()
            .then(|| (cursor.start_era, cursor.min_pin(), cursor.next)),
        storage.outstanding(),
    )
}

/// What the model's state `i` holds, as [`held`] reads the storage.
///
/// # Errors
///
/// A state whose pin rows name other readers than 0 and then 1, whose incarnation lies outside `u32` or whose pass records a negative smallest pin; a state with no array of pin rows, a pin row whose era is no unsigned integer, a phase the model does not name, or a missing anchor or pass flag.
///
/// # Panics
///
/// If the state's incarnation, rights, era, certified era or smallest pin, a retired slot's stamp, or in a pass its start or next record, is missing or is not an integer; or, under overflow checks, if the state records -1 rights beside an anchor.
fn modelled(model: &Value, i: usize) -> Result<Held, String> {
    let rows = model["pins"]["#map"].as_array().ok_or("model pins")?;
    let readers: Vec<Option<u64>> = rows.iter().map(|row| row[0].as_u64()).collect();
    if readers != [Some(0), Some(1)] {
        return Err(format!("pins at {i}: the model names {readers:?}"));
    }
    let mut pins = [0; READERS];
    for (at, row) in rows.iter().enumerate() {
        pins[at] = row[1].as_u64().ok_or("pin era")?;
    }
    let inc = n(model, "inc");
    let incarnation = u32::try_from(inc)
        .map_err(|_| format!("slot at {i}: incarnation {inc} does not fit a u32"))?;
    let state = match model["phase"].as_str().ok_or("phase")? {
        "Resident" => SlotState::Resident,
        "Retired" => SlotState::Retired,
        "Free" => SlotState::Free,
        other => return Err(format!("phase {other}")),
    };
    let rights = n(model, "rights") as usize;
    let count = rights + usize::from(model["anchored"].as_bool().ok_or("anchor flag")?);
    let pass = &model["pass"];
    let low = n(pass, "low");
    let smallest = if low == NOPIN {
        u64::MAX
    } else {
        u64::try_from(low)
            .map_err(|_| format!("pass at {i}: smallest pin {low} does not fit a u64"))?
    };
    Ok((
        n(model, "era") as u64,
        n(model, "certified") as u64,
        pins,
        (state, incarnation),
        count,
        (state == SlotState::Retired).then(|| n(model, "stamp") as u64),
        pass["on"]
            .as_bool()
            .ok_or("pass flag")?
            .then(|| (n(pass, "start") as u64, smallest, n(pass, "next") as usize)),
        Outstanding {
            live: usize::from(state == SlotState::Resident),
            pending: usize::from(state == SlotState::Retired),
            leases: rights,
            anchored: usize::from(count > 0),
            unverifiable: false,
            registrations: READERS,
        },
    ))
}

/// Replays one trace and returns the `(action, outcome)` of every state, `init` first; a service's outcome also names an anchor it released.
///
/// # Errors
///
/// A trace that fails to parse or whose model digest or length is wrong, its length being one state for `init` and one for each recorded step; a trace whose first state is another action than `init`; a state whose pin rows name other readers than 0 and then 1, whose incarnation lies outside `u32` or whose pass records a negative smallest pin; a state with no array of pin rows, a pin row whose era is no unsigned integer, a phase the model does not name, or a missing anchor or pass flag; a step whose event's action or outcome, or whose `mbt::actionTaken`, is missing or is not text, whose released or returned flag is missing or is not a boolean, or that names an unknown action; otherwise the first step whose action name, production return or storage state differ from the model's event and state, named with its index. The numbers the replay reads through [`n`] return no error: a missing one, or one that is not an integer, panics, and the next paragraph lists them.
///
/// # Panics
///
/// If a `#bigint` of the trace holds no text of an `i64`; if a number the replay reads is missing or is not an integer: at every step the event's reader and value and the state's incarnation, rights, era, certified era and smallest pin, for a retired slot its stamp, and in a pass its start and next record; if an enter or an exit names a reader outside `0..=1`; under overflow checks, if a state records -1 rights beside an anchor; or if a step asks for a call the storage's own handles rule out: a lease or an unlease with none held, a lease with one held whose duplicate the storage refuses, as it does at the object's limit of rights, a retirement with no resident, a republish while the one slot is taken.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"]["reclaim"]["model_sha256"] != digest {
        return Err("fixture model digest".into());
    }
    plain(&mut trace);
    let states = trace["states"].as_array().ok_or("fixture states")?;
    let steps = states.len().checked_sub(1).map(|steps| steps as u64);
    if steps.is_none() || steps != trace["#meta"]["reclaim"]["steps"].as_u64() {
        return Err("fixture length".into());
    }
    // The readers' threads borrow the storage for as long as they run, so each replay leaks its one-slot storage.
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(unclaimed_storage(1, READERS)));
    let mut readers: Vec<Link> = Vec::new();
    let mut threads: Vec<JoinHandle<()>> = Vec::new();
    for record in 0..READERS {
        let registration = storage.register().map_err(|e| format!("{e:?}"))?;
        if registration.index() != RegistrationIndex(record) {
            return Err(format!("reader {record} took another record"));
        }
        let (commands, inbox) = channel();
        let (outbox, replies) = channel();
        threads.push(std::thread::spawn(move || {
            reader(registration, inbox, outbox)
        }));
        readers.push((commands, replies));
    }
    let body = [7; 20];
    let (first, lease) = handoff(storage, &body);
    let slot = first.id().slot_index();
    let mut resident: Option<Resident<'static, TestPlatform>> = Some(first);
    let mut leases: Vec<ExtentLease<'static, TestPlatform>> = vec![lease];
    let mut reached = Vec::new();
    let mut step = |i: usize, state: &Value| -> Result<(String, String), String> {
        let model = &state[STATE];
        let ev = &model["ev"];
        let (act, res) = (
            ev["act"].as_str().ok_or("event action")?,
            ev["res"].as_str().ok_or("event outcome")?,
        );
        if i == 0 && act != "init" {
            return Err(format!("action 0: the trace starts at {act}, not at init"));
        }
        // A trace of the model's `step` names the action or the wrapper that draws its reader.
        let wrapper = match act {
            "enter" => "someEnter",
            "exit" => "someExit",
            other => other,
        };
        let taken = state["mbt::actionTaken"].as_str().ok_or("action taken")?;
        if taken != act && taken != wrapper {
            return Err(format!("action {i}: the event names another action"));
        }
        let at = n(ev, "reader") as usize;
        let ask = |command| -> Result<(), String> {
            readers[at].0.send(command).map_err(|e| e.to_string())?;
            readers[at]
                .1
                .recv()
                .map_err(|e| e.to_string())?
                .map_err(|refused| format!("{act} at {i}: {refused:?}"))
        };
        // The call's return as the model records it: the outcome, the value, and whether service released the anchor and returned the slot.
        let (outcome, value, released, returned): (&str, u64, bool, bool) = match act {
            "init" if i == 0 => ("", 0, false, false),
            "enter" => {
                ask(Command::Enter)?;
                ("Ok", held(storage, slot).2[at], false, false)
            }
            "exit" if driver == Driver::ExitDropped => ("Ok", 0, false, false),
            "exit" => {
                ask(Command::Exit)?;
                ("Ok", 0, false, false)
            }
            "lease" => {
                let right = leases.last().expect("a held lease").duplicate();
                leases.push(right);
                ("Ok", leases.len() as u64, false, false)
            }
            "unlease" if driver == Driver::UnleaseDropped => {
                ("Ok", leases.len() as u64 - 1, false, false)
            }
            "unlease" => {
                drop(leases.pop().expect("a held lease"));
                ("Ok", leases.len() as u64, false, false)
            }
            "retire" => {
                let stamp = held(storage, slot).0;
                match resident.take().expect("a resident object").retire() {
                    RetireOutcome::Recorded => ("Ok", stamp, false, false),
                    RetireOutcome::Parked => ("Parked", stamp, false, false),
                }
            }
            "certify" if driver == Driver::CompletionSkipped && res == "Certified" => {
                (res, n(ev, "value") as u64, false, false)
            }
            "certify" => {
                let report = storage
                    .certify(&mut WorkBudget::new(certify_minimum(READERS)))
                    .map_err(|error| format!("certify at {i}: {error:?}"))?;
                match (report.visited, report.certified, report.budget_exhausted) {
                    (0, Some(certified), false) => ("Idle", certified, false, false),
                    (1, None, true) => ("Advanced", 0, false, false),
                    (1, Some(certified), false) => ("Certified", certified, false, false),
                    _ => return Err(format!("certify at {i}: {report:?}")),
                }
            }
            "service" => {
                let report = storage
                    .service(&mut WorkBudget::new(SERVICE))
                    .map_err(|error| format!("service at {i}: {error:?}"))?;
                match (
                    report.visited,
                    report.held,
                    report.released,
                    report.serviced,
                    report.partial,
                ) {
                    (0, 0, 0, 0, 0) => ("Nothing", 0, false, false),
                    (1, 1, released, 0, 0) if released <= 1 => ("Held", 0, released == 1, false),
                    (1, 0, released, 1, 0) if released <= 1 => ("Returned", 0, released == 1, true),
                    _ => return Err(format!("service at {i}: {report:?}")),
                }
            }
            "republish" => {
                let (next, lease) = handoff(storage, &body);
                if next.id().slot_index() != slot {
                    return Err(format!("republish at {i}: slot {}", next.id().slot_index()));
                }
                let incarnation = u64::from(next.id().incarnation());
                resident = Some(next);
                leases.push(lease);
                ("Ok", incarnation, false, false)
            }
            action => return Err(format!("action {i}: unknown action {action}")),
        };
        let recorded = (
            res,
            n(ev, "value") as u64,
            ev["released"].as_bool().ok_or("released flag")?,
            ev["returned"].as_bool().ok_or("returned flag")?,
        );
        if (outcome, value, released, returned) != recorded {
            return Err(format!(
                "{act} at {i}: {outcome} {value} {released} {returned}, recorded {recorded:?}"
            ));
        }
        let now = held(storage, slot);
        if now != modelled(model, i)? {
            return Err(format!("state at {i}: {now:?}"));
        }
        let detail = match (act, released) {
            ("service", true) => format!("{res} released"),
            _ => res.to_owned(),
        };
        Ok((act.to_owned(), detail))
    };
    let mut failed = None;
    for (i, state) in states.iter().enumerate() {
        match step(i, state) {
            Ok(pair) => reached.push(pair),
            Err(error) => {
                failed = Some(error);
                break;
            }
        }
    }
    // Closing the command channels ends each reader, whose guard and registration drop on its own thread.
    drop(readers);
    for thread in threads {
        thread.join().map_err(|_| "a reader panicked")?;
    }
    failed.map_or(Ok(reached), Err)
}

/// The line of the model's `step`: the eight choices that `committed_reclaim_traces_replay_against_a_live_storage` lists with their outcomes. The line names the actions and no outcome.
const STEP: &str = "  action step = any {someEnter, someExit, lease, unlease, retire, certify, service, republish}";

#[unit_fixture]
/// Requires the model's `step` line to match the choices the replay drives.
///
/// The `actionstep` count ignores whitespace and includes comments, so a copy of [`STEP`] in a block comment counts as a second match beside a live `action step` declaration. The count reads no comment as one: a live declaration whose two words a comment parts is not counted, so a text that holds such a declaration beside a copy of [`STEP`] on a comment's line of its own passes.
///
/// # Errors
///
/// Returns `Err` unless a line equals [`STEP`] exactly and the model contains exactly one `actionstep` after whitespace removal. Comments count toward both checks.
fn step_line(model: &str) -> Result<(), &'static str> {
    let dense: String = model.split_whitespace().collect();
    if model.lines().any(|line| line == STEP) && dense.matches("actionstep").count() == 1 {
        Ok(())
    } else {
        Err("the model's step chooses among other actions than the replay drives")
    }
}

/// Every committed trace replays, and together the traces reach `init` and every choice of the model's `step` with each of its outcomes; the model's text holds the `step` line the list is written for.
#[test]
fn committed_reclaim_traces_replay_against_a_live_storage() {
    assert_eq!(step_line(std::str::from_utf8(MODEL).unwrap()), Ok(()));
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps =
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        reached.extend(steps);
    }
    let expected: BTreeSet<(String, String)> = [
        ("init", ""),
        ("enter", "Ok"),
        ("exit", "Ok"),
        ("lease", "Ok"),
        ("unlease", "Ok"),
        ("retire", "Ok"),
        ("certify", "Idle"),
        ("certify", "Advanced"),
        ("certify", "Certified"),
        ("service", "Nothing"),
        ("service", "Held"),
        ("service", "Held released"),
        ("service", "Returned"),
        ("service", "Returned released"),
        ("republish", "Ok"),
    ]
    .into_iter()
    .map(|(act, outcome)| (act.to_owned(), outcome.to_owned()))
    .collect();
    assert_eq!(reached, expected);
}

/// A driver that keeps a guard past its exit, one that keeps a dropped lease and one that skips the certification call that completes a pass each fail the replay at the step they change, through the replay's own comparison.
#[test]
fn negative_control_a_wrong_reclaim_driver_fails_the_replay_at_its_step() {
    let trace = FIXTURES
        .iter()
        .find(|(name, _)| *name == "pinnedReaderHolds")
        .unwrap()
        .1;
    for (driver, at) in [
        (Driver::UnleaseDropped, "state at 2: "),
        (Driver::CompletionSkipped, "state at 5: "),
        (Driver::ExitDropped, "state at 7: "),
    ] {
        let error = replay(trace, driver).unwrap_err();
        assert!(error.starts_with(at), "{error}");
    }
}

/// A trace whose recorded certified era is raised by one fails the replay at that state.
#[test]
fn a_perturbed_reclaim_trace_fails_the_replay_at_the_changed_state() {
    let mut trace: Value = serde_json::from_str(FIXTURES[2].1).unwrap();
    let certified = &mut trace["states"][6][STATE]["certified"]["#bigint"];
    assert_eq!(certified.as_str(), Some("1"));
    *certified = "2".into();
    let error = replay(&trace.to_string(), Driver::Faithful).unwrap_err();
    assert!(error.starts_with("state at 6: "), "{error}");
}

/// A trace altered in one member of one step's recorded event fails the replay at that step, through the comparison of the call's return with the event: the outcome and the value of a certification, and the released and the returned flag of a service. No member of an event enters the comparison of the storage with the model's state, so each of these traces replays where the return is not compared with the event.
#[test]
fn negative_control_a_trace_altered_in_a_recorded_event_fails_at_its_step() {
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    // In pinnedReaderHolds the certification at state 5 completes a pass at era 1, and the service at state 10 releases the anchor and returns the slot.
    for (at, member, committed, altered, refused) in [
        (
            5,
            "res",
            Value::from("Certified"),
            Value::from("Advanced"),
            r#"certify at 5: Certified 1 false false, recorded ("Advanced", 1, false, false)"#,
        ),
        (
            5,
            "value",
            number(1),
            number(2),
            r#"certify at 5: Certified 1 false false, recorded ("Certified", 2, false, false)"#,
        ),
        (
            10,
            "released",
            Value::from(true),
            Value::from(false),
            r#"service at 10: Returned 0 true true, recorded ("Returned", 0, false, true)"#,
        ),
        (
            10,
            "returned",
            Value::from(true),
            Value::from(false),
            r#"service at 10: Returned 0 true true, recorded ("Returned", 0, true, false)"#,
        ),
    ] {
        let replayed = edited("pinnedReaderHolds", |trace| {
            let recorded = &mut trace["states"][at][STATE]["ev"][member];
            assert_eq!(*recorded, committed, "premise: state {at}'s {member}");
            *recorded = altered;
        });
        assert_eq!(replayed, Err(refused.into()), "state {at}'s {member}");
    }
}

/// A state altered in one member the replay compares fails the replay at that state, through the comparison of the storage with the model's state. The rows alter the era, reader 0's pin, reader 1's pin, the slot's incarnation, its count, a retired slot's stamp, the pass's flag, an active pass's recorded start, smallest pin and next record, and the leases outstanding. Each row changes what one of these reads and no other: the anchor's flag cleared beside one right lowers the count and leaves it above zero, and one more right with the anchor's flag cleared keeps the count and raises the leases outstanding. No row alters the slot's phase or another member of what is outstanding, since no member of the model's state changes one of them alone.
#[test]
fn negative_control_a_state_altered_in_one_compared_member_fails_at_that_state() {
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    let (anchored, cleared) = (Value::from(true), Value::from(false));
    // State 2 of rightLast is the first certification of a pass over a retired slot: era 2, neither reader pinned, incarnation 1, one right beside the anchor, stamp 1, and a pass that started at era 2, has seen no pin and visits record 1 next.
    let rows = [
        ("the era", vec![("/era", number(2), number(3))]),
        (
            "reader 0's pin",
            vec![("/pins/#map/0/1", number(0), number(1))],
        ),
        (
            "reader 1's pin",
            vec![("/pins/#map/1/1", number(0), number(1))],
        ),
        ("the incarnation", vec![("/inc", number(1), number(2))]),
        (
            "the count",
            vec![("/anchored", anchored.clone(), cleared.clone())],
        ),
        ("the stamp", vec![("/stamp", number(1), number(2))]),
        (
            "the pass's flag",
            vec![("/pass/on", Value::from(true), Value::from(false))],
        ),
        (
            "the pass's start",
            vec![("/pass/start", number(2), number(1))],
        ),
        (
            "the pass's smallest pin",
            vec![("/pass/low", number(NOPIN), number(1))],
        ),
        (
            "the pass's next record",
            vec![("/pass/next", number(1), number(0))],
        ),
        (
            "the leases outstanding",
            vec![
                ("/rights", number(1), number(2)),
                ("/anchored", anchored, cleared),
            ],
        ),
    ];
    for (member, edits) in rows {
        let replayed = edited("rightLast", |trace| {
            let state = &mut trace["states"][2][STATE];
            for (at, committed, altered) in edits {
                let recorded = state.pointer_mut(at).unwrap();
                assert_eq!(*recorded, committed, "premise: state 2's {at}");
                *recorded = altered;
            }
        });
        let error = replayed.expect_err(member);
        assert!(error.starts_with("state at 2: "), "{member}: {error}");
    }
}

/// The reclaim replay requires `mbt::actionTaken` to match the model's action label exactly, including case and wrapper. A mismatch fails the replay at that state's index.
#[test]
fn negative_control_a_relabelled_reclaim_state_fails_the_replay_at_its_state() {
    let rows = [
        ("pinnedReaderHolds", 3, "retire", "RETIRE"),
        ("pinnedReaderHolds", 3, "retire", "someRetire"),
        ("step_a", 3, "someEnter", "someENTER"),
    ];
    let relabelled = rows.map(|(name, at, label, altered)| {
        let json = FIXTURES.iter().find(|(n, _)| *n == name).unwrap().1;
        let mut trace: Value = serde_json::from_str(json).unwrap();
        let taken = &mut trace["states"][at]["mbt::actionTaken"];
        assert_eq!(taken.as_str(), Some(label));
        *taken = altered.into();
        replay(&trace.to_string(), Driver::Faithful)
    });
    assert_eq!(
        relabelled,
        rows.map(|(_, at, ..)| Err(format!("action {at}: the event names another action")))
    );
}

/// A trace that names another model text is refused before any state replays.
#[test]
fn a_reclaim_trace_of_another_model_text_is_refused() {
    let mut trace: Value = serde_json::from_str(FIXTURES[0].1).unwrap();
    trace["#meta"]["reclaim"]["model_sha256"] = "0".repeat(64).into();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "fixture model digest"
    );
}

/// Replays the committed trace `name` after `edit`, with the faithful driver.
fn edited(name: &str, edit: impl FnOnce(&mut Value)) -> Result<Vec<(String, String)>, String> {
    let json = FIXTURES.iter().find(|(n, _)| *n == name).unwrap().1;
    let mut trace: Value = serde_json::from_str(json).unwrap();
    edit(&mut trace);
    replay(&trace.to_string(), Driver::Faithful)
}

/// A trace cut ahead of its first state, with its recorded steps lowered to match, is refused at state 0. Its first step, an entry into the storage the replay starts with, would otherwise replay as the model records it.
#[test]
fn negative_control_a_trace_that_starts_past_init_fails_at_its_first_state() {
    let cut = edited("pinnedReaderHolds", |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        let steps = states.len() - 1;
        trace["#meta"]["reclaim"]["steps"] = steps.into();
    });
    assert_eq!(
        cut,
        Err("action 0: the trace starts at enter, not at init".into())
    );
}

/// A trace whose state count is not its recorded steps plus one is refused before any state replays: one state short of its steps at its end, one short at its start, whose first state is then another action than `init` and is not what the refusal names, and steps of -1, of 0, of null and of no member, each with every state kept, with the `init` state alone and with none. Steps of 0 with no state is the one row of an empty trace whose count is a count, so the empty trace alone is what it refuses. The `init` state alone fits steps of 0 and replays; beside it, steps of -1, of null and of no member are refused for the count alone, which is no count.
#[test]
fn negative_control_a_trace_of_another_length_than_its_steps_fails_before_any_state() {
    let short = edited("pinnedReaderHolds", |trace| {
        trace["states"].as_array_mut().unwrap().pop();
    });
    assert_eq!(short, Err("fixture length".into()));
    let headless = edited("pinnedReaderHolds", |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        assert_eq!(
            states[0][STATE]["ev"]["act"], "enter",
            "premise: the first state left is no `init`"
        );
    });
    assert_eq!(headless, Err("fixture length".into()));
    let zero = Value::from(0);
    for steps in [
        Some((-1).into()),
        Some(zero.clone()),
        Some(Value::Null),
        None,
    ] {
        for kept in [None, Some(1), Some(0)] {
            let replayed = edited("pinnedReaderHolds", |trace| {
                if let Some(kept) = kept {
                    trace["states"].as_array_mut().unwrap().truncate(kept);
                }
                let meta = trace["#meta"]["reclaim"].as_object_mut().unwrap();
                match steps.clone() {
                    Some(steps) => meta.insert("steps".into(), steps),
                    None => meta.remove("steps"),
                };
            });
            let expected = if steps.as_ref() == Some(&zero) && kept == Some(1) {
                Ok(vec![("init".to_owned(), String::new())])
            } else {
                Err("fixture length".into())
            };
            assert_eq!(replayed, expected, "{steps:?}, states kept: {kept:?}");
        }
    }
}

/// A state whose pin rows are not reader 0's and then reader 1's is refused at that state. The first three tables decode by reader to the pins the storage reports: a missing row is an inactive reader's, and of a doubled row the true era stands last. The fourth holds the committed pins by position and names the readers in the other order. The fifth holds the committed rows and a further row of reader 1 behind them, which decodes by reader to the same pins and which a check of the first two rows passes. The sixth holds the committed pins by position and names reader 2 in reader 1's place, which a check of the rows' count and of their order passes.
#[test]
fn negative_control_a_pin_table_that_names_other_readers_than_0_then_1_fails_at_its_state() {
    let row = |reader: i64, era: i64| {
        let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
        serde_json::json!([number(reader), number(era)])
    };
    // State 1 of pinnedReaderHolds is enter(0): reader 0 holds era 1 and reader 1 is inactive.
    let committed = serde_json::json!([row(0, 1), row(1, 0)]);
    for (rows, named) in [
        (vec![row(0, 1)], "[Some(0)]"),
        (
            vec![row(0, 2), row(0, 1), row(1, 0)],
            "[Some(0), Some(0), Some(1)]",
        ),
        (vec![row(0, 2), row(0, 1)], "[Some(0), Some(0)]"),
        (vec![row(1, 1), row(0, 0)], "[Some(1), Some(0)]"),
        (
            vec![row(0, 1), row(1, 0), row(1, 0)],
            "[Some(0), Some(1), Some(1)]",
        ),
        (vec![row(0, 1), row(2, 0)], "[Some(0), Some(2)]"),
    ] {
        let altered = edited("pinnedReaderHolds", |trace| {
            let table = &mut trace["states"][1][STATE]["pins"]["#map"];
            assert_eq!(*table, committed, "premise: state 1's pin rows");
            *table = rows.into();
        });
        assert_eq!(altered, Err(format!("pins at 1: the model names {named}")));
    }
}

/// A recorded incarnation outside `u32` whose low 32 bits are the slot's incarnation 1, 2^32 + 1 or 1 - 2^32, is refused at its state.
#[test]
fn negative_control_an_incarnation_past_the_slots_width_fails_at_its_state() {
    for outside in ["4294967297", "-4294967295"] {
        let refused = edited("pinnedReaderHolds", |trace| {
            let inc = &mut trace["states"][3][STATE]["inc"]["#bigint"];
            assert_eq!(inc.as_str(), Some("1"), "premise: state 3's incarnation");
            *inc = outside.into();
        });
        assert_eq!(
            refused,
            Err(format!(
                "slot at 3: incarnation {outside} does not fit a u32"
            ))
        );
    }
}

/// A pass's smallest pin recorded as -1 is refused at its state, outside a pass and inside one. As a `u64` it is `u64::MAX`, which the cursor reports while its pass has seen no pin and for which the model records `NOPIN`.
#[test]
fn negative_control_a_negative_smallest_pin_fails_at_its_state() {
    // State 7 of pinnedReaderHolds is an exit outside a pass; state 8 is a certify that leaves a pass in progress with no pin seen.
    for (at, on) in [(7, false), (8, true)] {
        let negative = edited("pinnedReaderHolds", |trace| {
            let pass = &mut trace["states"][at][STATE]["pass"];
            assert_eq!(pass["on"], on, "premise: state {at}'s pass");
            assert_eq!(pass["low"]["#bigint"], NOPIN.to_string());
            pass["low"]["#bigint"] = "-1".into();
        });
        assert_eq!(
            negative,
            Err(format!("pass at {at}: smallest pin -1 does not fit a u64"))
        );
    }
}

/// A text of the model whose `step` holds one more choice, the model's own `init` ahead of its first or behind its last, is refused by the function that holds the committed text to its `step` line. So is a text that keeps the committed line, byte for byte, in a line comment or in a block comment above that grown `step`.
#[test]
fn negative_control_a_model_text_whose_step_holds_one_more_choice_is_refused() {
    let model = std::str::from_utf8(MODEL).unwrap();
    let refused = Err("the model's step chooses among other actions than the replay drives");
    assert!(
        model.contains("\n  action init = ") && !STEP.contains("init"),
        "premise: the model defines `init`, which its step does not choose"
    );
    for (at, grown) in [("any {", "any {init, "), ("}", ", init}")] {
        let grown = STEP.replacen(at, grown, 1);
        let text = model.replacen(STEP, &grown, 1);
        assert_ne!(text, model, "premise: the text holds the step line");
        assert_eq!(step_line(&text), refused);
        for kept in [
            format!("//{STEP}\n{grown}"),
            format!("/*\n{STEP}\n*/\n{grown}"),
        ] {
            let text = model.replacen(STEP, &kept, 1);
            assert!(text.contains(STEP), "premise: the committed line stays");
            assert_eq!(step_line(&text), refused, "{kept}");
        }
        let verdicts = ["  ", "\t", "\n  "].map(|between| {
            let parted = grown.replacen("action step", &format!("action{between}step"), 1);
            assert_ne!(parted, grown, "premise: the grown step names both words");
            let text = model.replacen(STEP, &format!("/*\n{STEP}\n*/\n{parted}"), 1);
            assert!(
                text.lines().any(|line| line == STEP),
                "premise: the committed line stays whole"
            );
            step_line(&text)
        });
        assert_eq!(
            verdicts, [refused; 3],
            "the grown step parted by two spaces, by a tab, by a line's end"
        );
    }
}
