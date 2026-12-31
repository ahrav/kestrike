//! Replays traces of the grace model `quint/grace.qnt`, the committed ones and those of [`traces_of_other_seeds`], against the `grace` module's `pin`, `unpin`, `bump`, [`PassCursor`] and `releasable` at the production strength [`Sequential`], over `std` atomics on one thread.
//!
//! Each model step that names a call of the module runs that call. The replay then requires the call's return, and the outcome the replay derives from it, to equal the step's recorded event, and the era word, both pin words, the certified word and the pass cursor to equal the model's state.
//! The model's observation, removal and reuse are acts of the module's callers; the replay checks that the words stay unchanged across them. The model's `copies`, `visible`, `stamp`, `anchored`, `released` and `reused` stay inside the model. `safety`, which `quint run --invariant safety` checks as each trace is generated, reads `copies`, `released` and `reused`. Of the six, the replay reads only the stamp, which it passes to `releasable`.
//!
//! Model era `e` is production era `BASE + e`, with zero kept as zero, so the model's terminal era 3 is the production [`ERA_TERMINAL`] and `Sequential` runs with its own band. The model's absent pin, `NOPIN`, is the cursor's `u64::MAX`.
//!
//! `bash scripts/tool.sh grace_fixtures --quint QUINT --output DIR` writes the traces with `quint run --mbt`: seven directed recipes and six traces of sixteen steps of the model's own `step` under pinned seeds. With `--seeds=LIST` it writes one trace of sixteen steps of `step` for each seed of the list in their place. Each trace names the model's sha256, and a trace of another model text fails before any state replays.
//! So does a trace whose state count is not its recorded steps plus one. A trace whose first state is another action than `init` fails at that state, a state whose pin rows name other readers than 0 and then 1, or whose pass records a negative smallest pin, fails at its index, and so does a release whose state records a negative stamp.
//! The replay is evidence for exactly the schedules of the traces it replays: [`committed_grace_traces_replay_against_the_grace_words`] replays the committed ones, and the simulation worker's case under the job `long-run` replays one for each of [`other_seeds`] and none of the committed ones.

use std::collections::BTreeSet;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::grace::{
    ERA_TERMINAL, INACTIVE, PassCursor, PinRefused, Sequential, bump, pin, releasable, unpin,
};
use crate::bind::fixture::ReplayScratch;

const MODEL: &[u8] = include_bytes!("../../../../quint/grace.qnt");
const STATE: &str = "graceCase::grace::st";
/// The model's terminal era.
const TERMINAL: u64 = 3;
/// The production era of model era zero.
const BASE: u64 = ERA_TERMINAL - TERMINAL;
/// The model's value for a pass that has seen no pin.
const NOPIN: i64 = 1000;
/// The model's registration records.
const RECORDS: usize = 2;

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("grace_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

const FIXTURES: [(&str, &str); 13] = fixtures![
    "readerBeforePass",
    "passBeforeReader",
    "releaseAfterUnpin",
    "terminalRefusesPins",
    "refusals",
    "keptCertificate",
    "closingRetirement",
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
    /// Every model action that names a call runs it.
    Faithful,
    /// The model's release asks whether the stamp is at or below the certified era.
    ReleaseAtEqual,
    /// The model's visit of the second record runs nothing.
    SecondVisitDropped,
    /// The model's unpin runs nothing.
    UnpinDropped,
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

/// The production era of a model era; zero, the inactive record and the unset certificate, stays zero.
fn era(model: i64) -> u64 {
    if model == 0 { 0 } else { BASE + model as u64 }
}

/// The words the module runs over and the pass in progress.
struct Words {
    era: AtomicU64,
    certified: AtomicU64,
    pins: [AtomicU64; RECORDS],
    pass: Option<PassCursor>,
}

/// What the words hold, in the order the model's state is read: the era, the certified era, both pins, and the pass as its start era, smallest pin and next record, or `None` between passes.
type Held = (u64, u64, [u64; RECORDS], Option<(u64, u64, usize)>);

impl Words {
    fn held(&self) -> Held {
        (
            self.era.load(Ordering::SeqCst),
            self.certified.load(Ordering::SeqCst),
            [
                self.pins[0].load(Ordering::SeqCst),
                self.pins[1].load(Ordering::SeqCst),
            ],
            self.pass
                .map(|cursor| (cursor.start_era, cursor.min_pin(), cursor.next)),
        )
    }
}

/// What the model's state `i` holds, as [`Words::held`] reads the words.
///
/// # Errors
///
/// A state whose pin rows name other readers than 0 and then 1 or whose pass records a negative smallest pin; a state with no array of pin rows, a pin row whose era is no integer, or a pass with no flag.
///
/// # Panics
///
/// If the state's era, certified era or smallest pin, or in a pass its start or next record, is missing or is not an integer; or, under overflow checks, if the production era of a recorded era passes `u64::MAX`.
fn modelled(model: &Value, i: usize) -> Result<Held, String> {
    let rows = model["pins"]["#map"].as_array().ok_or("model pins")?;
    let readers: Vec<Option<u64>> = rows.iter().map(|row| row[0].as_u64()).collect();
    if readers != [Some(0), Some(1)] {
        return Err(format!("pins at {i}: the model names {readers:?}"));
    }
    let mut pins = [0; RECORDS];
    for (at, row) in rows.iter().enumerate() {
        pins[at] = era(row[1].as_i64().ok_or("pin era")?);
    }
    let pass = &model["pass"];
    let low = n(pass, "low");
    let smallest = if low == NOPIN {
        u64::MAX
    } else if u64::try_from(low).is_ok() {
        era(low)
    } else {
        return Err(format!(
            "pass at {i}: smallest pin {low} does not fit a u64"
        ));
    };
    Ok((
        era(n(model, "era")),
        era(n(model, "certified")),
        pins,
        pass["on"]
            .as_bool()
            .ok_or("pass flag")?
            .then(|| (era(n(pass, "start")), smallest, n(pass, "next") as usize)),
    ))
}

/// Replays one trace and returns the `(action, outcome)` of every state, `init` first; a bump's outcome names its closing flag and a visit's whether it read a pin.
///
/// # Errors
///
/// A trace that fails to parse or whose model digest or length is wrong, its length being one state for `init` and one for each recorded step; a trace whose first state is another action than `init`; a state whose pin rows name other readers than 0 and then 1 or whose pass records a negative smallest pin; a state with no array of pin rows, a pin row whose era is no integer, or a pass with no flag; a release whose state records a negative stamp; a step whose event's action or outcome, or whose `mbt::actionTaken`, is missing or is not text, whose closing flag is missing or is not a boolean, that names an unknown action, or that visits or completes outside a pass; otherwise the first step whose action name, production return or words differ from the model's event and state, or whose caller's act changed the words, named with its index. The numbers the replay reads through [`n`] return no error: a missing one, or one that is not an integer, panics, and the next paragraph lists them.
///
/// # Panics
///
/// If a `#bigint` of the trace holds no text of an `i64`; if a number the replay reads is missing or is not an integer: at every step the event's reader and value and the state's era, certified era and smallest pin, in a pass its start and next record, and at a release the stamp; if a pin or an unpin names a reader outside `0..=1`, or a pass visits a third record; under debug assertions, if a pass completes before it visited both records; or, under overflow checks, if the production era of a recorded era passes `u64::MAX`.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"]["grace"]["model_sha256"] != digest {
        return Err("fixture model digest".into());
    }
    plain(&mut trace);
    let states = trace["states"].as_array().ok_or("fixture states")?;
    let steps = states.len().checked_sub(1).map(|steps| steps as u64);
    if steps.is_none() || steps != trace["#meta"]["grace"]["steps"].as_u64() {
        return Err("fixture length".into());
    }
    let mut words = Words {
        era: AtomicU64::new(era(1)),
        certified: AtomicU64::new(0),
        pins: [AtomicU64::new(INACTIVE), AtomicU64::new(INACTIVE)],
        pass: None,
    };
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
        // A trace of the model's `step` names the action or the wrapper that draws its reader.
        let wrapper = match act {
            "pin" => "somePin",
            "observe" => "someObserve",
            "unpin" => "someUnpin",
            other => other,
        };
        let taken = state["mbt::actionTaken"].as_str().ok_or("action taken")?;
        if taken != act && taken != wrapper {
            return Err(format!("action {i}: the event names another action"));
        }
        let reader = n(ev, "reader") as usize;
        let value = n(ev, "value");
        let closes = ev["closes"].as_bool().ok_or("closing flag")?;
        let before = words.held();
        // The call's return as the model records it: the outcome, the value and the closing flag.
        let (outcome, returned, closing): (&str, u64, bool) = match act {
            "init" if i == 0 => ("", 0, false),
            "pin" => match pin::<_, Sequential>(&words.era, &words.pins[reader]) {
                Ok(pinned) => ("Ok", pinned, false),
                Err(PinRefused::Terminal) => ("Terminal", 0, false),
                Err(PinRefused::Active) => ("Active", 0, false),
            },
            "unpin" if driver == Driver::UnpinDropped => ("Ok", 0, false),
            "unpin" => {
                unpin(&words.pins[reader]);
                ("Ok", 0, false)
            }
            "retire" | "elsewhere" => {
                let bumped = bump::<_, Sequential>(&words.era);
                ("Ok", bumped.retire_era, bumped.closes_admission)
            }
            "begin" => {
                let cursor = PassCursor::begin::<_, Sequential>(&words.era);
                words.pass = Some(cursor);
                ("Ok", cursor.start_era, false)
            }
            "visit" => {
                let cursor = words.pass.as_mut().ok_or("visit outside a pass")?;
                if driver == Driver::SecondVisitDropped && cursor.next == 1 {
                    ("Ok", era(value), false)
                } else {
                    let record = &words.pins[cursor.next];
                    ("Ok", cursor.visit::<_, Sequential>(record), false)
                }
            }
            "complete" => {
                let cursor = words.pass.take().ok_or("complete outside a pass")?;
                let (start, low) = (cursor.start_era, cursor.min_pin());
                let certified = cursor.complete::<_, Sequential>(RECORDS, &words.certified);
                let outcome = if certified == before.1 {
                    "Kept"
                } else if low < start {
                    "Pin"
                } else {
                    "Start"
                };
                (outcome, certified, false)
            }
            "release" => {
                let stamp = n(model, "stamp");
                if u64::try_from(stamp).is_err() {
                    return Err(format!("release at {i}: stamp {stamp} does not fit a u64"));
                }
                let (stamp, certified) = (era(stamp), before.1);
                let released = if driver == Driver::ReleaseAtEqual {
                    stamp <= certified
                } else {
                    releasable(stamp, certified)
                };
                (if released { "Released" } else { "Held" }, 0, false)
            }
            "observe" | "remove" | "reuse" => (res, era(value), closes),
            action => return Err(format!("action {i}: unknown action {action}")),
        };
        if (outcome, returned, closing) != (res, era(value), closes) {
            return Err(format!(
                "{act} at {i}: {outcome} {returned} {closing}, recorded {res} {value} {closes}"
            ));
        }
        let held = words.held();
        if held != modelled(model, i)? {
            return Err(format!("words at {i}: {held:?}"));
        }
        if matches!(act, "observe" | "remove" | "reuse" | "release") && held != before {
            return Err(format!("{act} at {i}: the words changed"));
        }
        let detail = match act {
            "retire" | "elsewhere" if closes => "closes",
            "retire" | "elsewhere" => "open",
            "visit" if value != 0 => "pin",
            "visit" => "inactive",
            _ => res,
        };
        reached.push((act.to_owned(), detail.to_owned()));
    }
    Ok(reached)
}

/// The line of the model's `step`: the eleven choices that `committed_grace_traces_replay_against_the_grace_words` lists with their outcomes. The line names the actions and no outcome.
const STEP: &str = "  action step = any {somePin, someObserve, someUnpin, remove, retire, elsewhere, begin, visit, complete, release, reuse}";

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
fn committed_grace_traces_replay_against_the_grace_words() {
    assert_eq!(step_line(std::str::from_utf8(MODEL).unwrap()), Ok(()));
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps =
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        reached.extend(steps);
    }
    let expected: BTreeSet<(String, String)> = [
        ("init", ""),
        ("pin", "Ok"),
        ("pin", "Active"),
        ("pin", "Terminal"),
        ("observe", "Visible"),
        ("observe", "Gone"),
        ("unpin", "Ok"),
        ("remove", "Ok"),
        ("retire", "open"),
        ("retire", "closes"),
        ("elsewhere", "open"),
        ("elsewhere", "closes"),
        ("begin", "Ok"),
        ("visit", "pin"),
        ("visit", "inactive"),
        ("complete", "Start"),
        ("complete", "Pin"),
        ("complete", "Kept"),
        ("release", "Released"),
        ("release", "Held"),
        ("reuse", "Ok"),
    ]
    .into_iter()
    .map(|(act, outcome)| (act.to_owned(), outcome.to_owned()))
    .collect();
    assert_eq!(reached, expected);
}

/// A driver that releases at a stamp equal to the certified era, one that skips the second visit and one that skips the unpin each fail the replay at the step they change, through the replay's own comparison.
#[test]
fn negative_control_a_wrong_grace_driver_fails_the_replay_at_its_step() {
    let trace = |name: &str| FIXTURES.iter().find(|(n, _)| *n == name).unwrap().1;
    assert_eq!(
        replay(trace("readerBeforePass"), Driver::ReleaseAtEqual).unwrap_err(),
        "release at 9: Released 0 false, recorded Held 0 false"
    );
    let dropped = replay(trace("readerBeforePass"), Driver::SecondVisitDropped).unwrap_err();
    assert!(dropped.starts_with("words at 7: "), "{dropped}");
    let kept = replay(trace("releaseAfterUnpin"), Driver::UnpinDropped).unwrap_err();
    assert!(kept.starts_with("words at 10: "), "{kept}");
}

/// A trace whose recorded certified era is raised by one fails the replay at that state.
#[test]
fn a_perturbed_grace_trace_fails_the_replay_at_the_changed_state() {
    let json = FIXTURES[0].1;
    let mut trace: Value = serde_json::from_str(json).unwrap();
    let certified = &mut trace["states"][8][STATE]["certified"]["#bigint"];
    assert_eq!(certified.as_str(), Some("1"));
    *certified = "2".into();
    let error = replay(&trace.to_string(), Driver::Faithful).unwrap_err();
    assert!(error.starts_with("words at 8: "), "{error}");
}

/// A trace altered in one member of one step's recorded event fails the replay at that step, through the comparison of the call's return with the event: the outcome of a pin, and the value and the closing flag of a retirement's bump. No member of an event enters the comparison of the words with the model's state, so each of these traces replays where the return is not compared with the event.
#[test]
fn negative_control_a_trace_altered_in_a_recorded_event_fails_at_its_step() {
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    let first = era(1);
    // In readerBeforePass the pin at state 1 returns era 1, and the retirement at state 4 is stamped era 1 and leaves admission open.
    for (at, member, committed, altered, refused) in [
        (
            1,
            "res",
            Value::from("Ok"),
            Value::from("Active"),
            format!("pin at 1: Ok {first} false, recorded Active 1 false"),
        ),
        (
            4,
            "value",
            number(1),
            number(2),
            format!("retire at 4: Ok {first} false, recorded Ok 2 false"),
        ),
        (
            4,
            "closes",
            Value::from(false),
            Value::from(true),
            format!("retire at 4: Ok {first} false, recorded Ok 1 true"),
        ),
    ] {
        let replayed = edited("readerBeforePass", |trace| {
            let recorded = &mut trace["states"][at][STATE]["ev"][member];
            assert_eq!(*recorded, committed, "premise: state {at}'s {member}");
            *recorded = altered;
        });
        assert_eq!(replayed, Err(refused), "state {at}'s {member}");
    }
}

/// A state altered in one of the members the replay compares fails the replay at that state, through the comparison of the words with the model's state: the era, a pin, the pass's flag and an active pass's recorded start, smallest pin and next record. Each row changes what one member of that comparison reads and no other, and the flag is cleared beside a start, a smallest pin and a next record left as recorded; `a_perturbed_grace_trace_fails_the_replay_at_the_changed_state` alters the certified era.
#[test]
fn negative_control_a_state_altered_in_one_compared_member_fails_at_that_state() {
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    // State 6 of readerBeforePass is a pass's visit of reader 0's record: era 2, reader 0 pinned at era 1 and reader 1 inactive, and a pass that started at era 2, has seen the pin at era 1 and visits record 1 next.
    for (member, at, committed, altered) in [
        ("the era", "/era", 2, 3),
        ("a pin", "/pins/#map/1/1", 0, 1),
        ("the pass's start", "/pass/start", 2, 1),
        ("the pass's smallest pin", "/pass/low", 1, 2),
        ("the pass's next record", "/pass/next", 1, 2),
    ] {
        let replayed = edited("readerBeforePass", |trace| {
            let recorded = trace["states"][6][STATE].pointer_mut(at).unwrap();
            assert_eq!(*recorded, number(committed), "premise: state 6's {at}");
            *recorded = number(altered);
        });
        let error = replayed.expect_err(member);
        assert!(error.starts_with("words at 6: "), "{member}: {error}");
    }
    let replayed = edited("readerBeforePass", |trace| {
        let on = &mut trace["states"][6][STATE]["pass"]["on"];
        assert_eq!(*on, Value::from(true), "premise: state 6's pass flag");
        *on = Value::from(false);
    });
    let error = replayed.expect_err("the pass's flag");
    assert!(
        error.starts_with("words at 6: "),
        "the pass's flag: {error}"
    );
}

/// The grace replay requires `mbt::actionTaken` to match the model's action label exactly, including case and wrapper. A mismatch fails the replay at that state's index.
#[test]
fn negative_control_a_relabelled_grace_state_fails_the_replay_at_its_state() {
    let rows = [
        ("readerBeforePass", 4, "retire", "RETIRE"),
        ("readerBeforePass", 4, "retire", "someRetire"),
        ("step_a", 4, "somePin", "somePIN"),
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
fn a_grace_trace_of_another_model_text_is_refused() {
    let mut trace: Value = serde_json::from_str(FIXTURES[0].1).unwrap();
    trace["#meta"]["grace"]["model_sha256"] = "0".repeat(64).into();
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

/// A trace cut ahead of its first state, with its recorded steps lowered to match, is refused at state 0. Its first step, a pin from the words the replay starts with, would otherwise replay as the model records it.
#[test]
fn negative_control_a_trace_that_starts_past_init_fails_at_its_first_state() {
    let cut = edited("readerBeforePass", |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        let steps = states.len() - 1;
        trace["#meta"]["grace"]["steps"] = steps.into();
    });
    assert_eq!(
        cut,
        Err("action 0: the trace starts at pin, not at init".into())
    );
}

/// A trace whose state count is not its recorded steps plus one is refused before any state replays: one state short of its steps at its end, one short at its start, whose first state is then another action than `init` and is not what the refusal names, and steps of -1, of 0, of null and of no member, each with every state kept, with the `init` state alone and with none. Steps of 0 with no state is the one row of an empty trace whose count is a count, so the empty trace alone is what it refuses. The `init` state alone fits steps of 0 and replays; beside it, steps of -1, of null and of no member are refused for the count alone, which is no count.
#[test]
fn negative_control_a_trace_of_another_length_than_its_steps_fails_before_any_state() {
    let short = edited("readerBeforePass", |trace| {
        trace["states"].as_array_mut().unwrap().pop();
    });
    assert_eq!(short, Err("fixture length".into()));
    let headless = edited("readerBeforePass", |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        assert_eq!(
            states[0][STATE]["ev"]["act"], "pin",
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
            let replayed = edited("readerBeforePass", |trace| {
                if let Some(kept) = kept {
                    trace["states"].as_array_mut().unwrap().truncate(kept);
                }
                let meta = trace["#meta"]["grace"].as_object_mut().unwrap();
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

/// A state whose pin rows are not reader 0's and then reader 1's is refused at that state. The first three tables decode by reader to the words the module holds: a missing row is an inactive reader's, and of a doubled row the true era stands last. The fourth holds the committed pins by position and names the readers in the other order. The fifth holds the committed rows and a further row of reader 1 behind them, which decodes by reader to the same words and which a check of the first two rows passes. The sixth holds the committed pins by position and names reader 2 in reader 1's place, which a check of the rows' count and of their order passes.
#[test]
fn negative_control_a_pin_table_that_names_other_readers_than_0_then_1_fails_at_its_state() {
    let row = |reader: i64, era: i64| {
        let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
        serde_json::json!([number(reader), number(era)])
    };
    // State 1 of readerBeforePass is pin(0): reader 0 holds era 1 and reader 1 is inactive.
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
        let altered = edited("readerBeforePass", |trace| {
            let table = &mut trace["states"][1][STATE]["pins"]["#map"];
            assert_eq!(*table, committed, "premise: state 1's pin rows");
            *table = rows.into();
        });
        assert_eq!(altered, Err(format!("pins at 1: the model names {named}")));
    }
}

/// A pass's smallest pin recorded as `i64::MIN + 2` is refused at its state, outside a pass and inside one. Its production era is `BASE` plus the value as a `u64`, exactly `u64::MAX`, which the cursor reports while its pass has seen no pin and for which the model records `NOPIN`.
#[test]
fn negative_control_a_negative_smallest_pin_fails_at_its_state() {
    let low = i64::MIN + 2;
    assert_eq!(BASE + low as u64, u64::MAX, "premise: the alias");
    // State 4 of readerBeforePass is a retirement outside a pass; state 5 begins a pass, which has seen no pin.
    for (at, on) in [(4, false), (5, true)] {
        let negative = edited("readerBeforePass", |trace| {
            let pass = &mut trace["states"][at][STATE]["pass"];
            assert_eq!(pass["on"], on, "premise: state {at}'s pass");
            assert_eq!(pass["low"]["#bigint"], NOPIN.to_string());
            pass["low"]["#bigint"] = low.to_string().into();
        });
        assert_eq!(
            negative,
            Err(format!(
                "pass at {at}: smallest pin {low} does not fit a u64"
            ))
        );
    }
}

/// A release whose state records a negative stamp is refused at its step. The production era of `i64::MIN`, and of the two values above it, is `BASE` plus the value as a `u64` with no overflow, an era above every certified one, so the release answers the recorded `Held`. The model answers `Released` for a stamp below the certified era and records no such state.
#[test]
fn negative_control_a_negative_release_stamp_fails_at_its_step() {
    for stamp in [i64::MIN, i64::MIN + 2] {
        assert!(
            BASE.checked_add(stamp as u64).is_some(),
            "premise: the production era of {stamp} does not overflow"
        );
        // State 9 of readerBeforePass is a release at stamp 1, which the certified era 1 holds.
        let negative = edited("readerBeforePass", |trace| {
            let state = &mut trace["states"][9][STATE];
            assert_eq!(state["ev"]["act"], "release", "premise: state 9's action");
            assert_eq!(state["ev"]["res"], "Held", "premise: state 9's outcome");
            assert_eq!(state["stamp"]["#bigint"], "1", "premise: state 9's stamp");
            state["stamp"]["#bigint"] = stamp.to_string().into();
        });
        assert_eq!(
            negative,
            Err(format!("release at 9: stamp {stamp} does not fit a u64"))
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

/// The steps of a trace that `grace_fixtures` writes under a seed.
const SEEDED_STEPS: usize = 16;

/// The seed of [`other_seeds`] whose trace the wrong driver replays.
const CONTROL_SEED: u64 = 0x36a00;

/// Sixteen seeds, `0x16a00` to `0x106a00`. The pinned Quint counts its random draws up from the seed, so two runs whose seeds stand closer together than one run's draws share some of them; these stand `0x10000` apart.
fn other_seeds() -> Vec<u64> {
    (1..=16).map(|at| at * 0x10000 + 0x6a00).collect()
}

/// Makes one trace of the model's `step` under each of [`other_seeds`] and returns the lines of [`judged`] over them.
///
/// The traces are a function of the seeds, the model's text, the Quint release and the writer's arguments. The host gives the tools and the scratch place alone: `KESTRIKE_REPLAY_TOOLS`, which the lane clears, names another writer's binary than the checkout's, `PATH` finds `quint` and the launcher's programs, `HOME` holds the launcher's toolchain and `TMPDIR` the scratch directory.
///
/// # Errors
///
/// An error of [`judged`].
///
/// # Panics
///
/// Where the writer does not start or ends with another status than success, and where a file it wrote cannot be listed or read.
#[allow(
    dead_code,
    reason = "its one caller, the simulation worker's case `traces_of_sixteen_other_seeds_replay_against_the_grace_words`, builds in the `sim_worker` target alone"
)]
pub(crate) fn traces_of_other_seeds() -> Result<[String; 3], String> {
    let seeds = other_seeds();
    let list = format!("--seeds={}", listed(&seeds));
    let scratch = ReplayScratch::tool("grace-seeds", "grace_fixtures", &[&list]);
    let mut traces = Vec::new();
    for entry in fs::read_dir(scratch.path()).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        if let Some(name) = file.strip_suffix(".itf.json") {
            traces.push((name.to_owned(), scratch.trace(name)));
        }
    }
    judged(&seeds, &traces)
}

fn listed(seeds: &[u64]) -> String {
    let seeds: Vec<String> = seeds.iter().map(|seed| format!("{seed:#x}")).collect();
    seeds.join(",")
}

/// Replays `traces`, each a name and its text, as the traces that `seeds` asked for, and then the trace of [`CONTROL_SEED`] under [`Driver::UnpinDropped`]. The lines name the seeds with the traces and steps replayed, the pairs of action and outcome reached, and the control's refusal.
///
/// # Errors
///
/// A committed trace that records no seed `0xHEX`, or one of `seeds`; other traces than one `seed_<hex>` for each seed; a trace that records another seed than its name's, a recipe, or other than [`SEEDED_STEPS`] steps; a trace whose states are those of a committed one or of an earlier seed's; a trace that [`replay`] refuses under the faithful driver; and a control trace that unpins no pinned reader, or that the wrong driver fails with another refusal than [`dropped_unpin`]'s.
fn judged(seeds: &[u64], traces: &[(String, String)]) -> Result<[String; 3], String> {
    let parsed = |json: &str| -> Result<Value, String> {
        serde_json::from_str(json).map_err(|error| error.to_string())
    };
    let mut held = Vec::new();
    for (name, json) in FIXTURES {
        let mut trace = parsed(json)?;
        let found = &trace["#meta"]["grace"]["seed"];
        let seed = numbered(found)
            .ok_or_else(|| format!("the committed trace {name} records seed {found}"))?;
        if seeds.contains(&seed) {
            return Err(format!("the committed trace {name} records seed {seed:#x}"));
        }
        held.push((name.to_owned(), trace["states"].take()));
    }
    if traces.len() != seeds.len() {
        return Err(format!("{} traces for {} seeds", traces.len(), seeds.len()));
    }
    let text = |seed: u64| {
        let name = format!("seed_{seed:x}");
        let found = traces.iter().find(|(written, _)| *written == name);
        found.map_or(Err(format!("no trace {name}")), |(_, json)| Ok(json))
    };
    let (mut steps, mut reached) = (0, BTreeSet::new());
    for &seed in seeds {
        let json = text(seed)?;
        let mut trace = parsed(json)?;
        let record = &trace["#meta"]["grace"];
        if record["seed"] != format!("{seed:#x}") {
            let found = &record["seed"];
            return Err(format!("seed {seed:#x}: the trace records seed {found}"));
        }
        if record["recipe"] != Value::Array(Vec::new()) {
            return Err(format!("seed {seed:#x}: the trace records a recipe"));
        }
        if record["steps"] != SEEDED_STEPS {
            let found = &record["steps"];
            return Err(format!("seed {seed:#x}: the trace records {found} steps"));
        }
        let states = trace["states"].take();
        if let Some((other, _)) = held.iter().find(|(_, held)| *held == states) {
            return Err(format!(
                "seed {seed:#x}: the trace holds the states of {other}"
            ));
        }
        held.push((format!("seed_{seed:x}"), states));
        let pairs =
            replay(json, Driver::Faithful).map_err(|error| format!("seed {seed:#x}: {error}"))?;
        steps += pairs.len() - 1;
        reached.extend(pairs);
    }
    let control = text(CONTROL_SEED)?;
    let refused = dropped_unpin(control)?;
    let found = replay(control, Driver::UnpinDropped);
    if found.as_ref().err() != Some(&refused) {
        return Err(format!(
            "seed {CONTROL_SEED:#x}: UnpinDropped ends otherwise than with {refused}: {found:?}"
        ));
    }
    let pairs: Vec<String> = reached
        .iter()
        .map(|(act, outcome)| format!("{act} {outcome}").trim_end().to_owned())
        .collect();
    Ok([
        format!(
            "grace-seeds: {}: {} traces replayed, {steps} steps",
            listed(seeds),
            traces.len()
        ),
        format!(
            "grace-seeds: {} pairs of action and outcome reached: {}",
            pairs.len(),
            pairs.join(", ")
        ),
        format!("grace-seeds: control: seed {CONTROL_SEED:#x} under UnpinDropped: {refused}"),
    ])
}

/// The number of a seed recorded as `0xHEX`, or `None` for another form.
fn numbered(seed: &Value) -> Option<u64> {
    let digits = seed.as_str()?.strip_prefix("0x")?;
    // `from_str_radix` takes a sign, which no seed has.
    let hex = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    u64::from_str_radix(digits, 16).ok().filter(|_| hex)
}

/// The refusal that [`replay`] owes a driver whose unpin runs nothing: at the trace's first unpin of a reader whose pin the state ahead of it holds, the words are still those of that state.
fn dropped_unpin(json: &str) -> Result<String, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
    plain(&mut trace);
    let states = trace["states"].as_array().ok_or("fixture states")?;
    let unpins = |pair: &[Value]| {
        let ev = &pair[1][STATE]["ev"];
        let pins = &pair[0][STATE]["pins"]["#map"];
        ev["act"] == "unpin" && pins[n(ev, "reader") as usize][1] != 0
    };
    let ahead = states.windows(2).position(unpins);
    let ahead = ahead.ok_or("the control trace unpins no pinned reader")?;
    let left = modelled(&states[ahead][STATE], ahead)?;
    Ok(format!("words at {}: {left:?}", ahead + 1))
}

/// The judge of the traces of other seeds passes a sound trace of no committed schedule: `step_b` under a seed and a name of its own, its last refused pin asked for the other reader. It refuses a seed that a committed trace records, a recorded seed other than the one asked, a trace of a recipe, fewer traces than seeds, a committed trace's states, one trace's states under two seeds, and a second seed's trace whose last state alone is wrong. The committed seeds it reads are those of every file of the fixtures' directory.
#[test]
fn the_judge_of_other_seeds_refuses_a_committed_a_wrong_and_a_missing_seed() {
    let recorded = |name: &str, seed: &str| {
        let committed = FIXTURES.iter().find(|(n, _)| *n == name).unwrap().1;
        let mut trace: Value = serde_json::from_str(committed).unwrap();
        trace["#meta"]["grace"]["seed"] = seed.into();
        trace
    };
    let trace = |name: &str, seed: &str| recorded(name, seed).to_string();
    let renamed = |seed: &str| {
        let mut sound = recorded("step_b", seed);
        let last = &mut sound["states"][16][STATE]["ev"];
        assert_eq!(last["res"], "Terminal", "premise: the last pin is refused");
        last["reader"]["#bigint"] = "0".into();
        vec![("seed_36a00".to_owned(), sound.to_string())]
    };
    // State 6 of step_b unpins reader 1. State 5 holds era 2, no certified era and the pins 2 and 1, outside a pass, and era 2 is one below the production's terminal 1 << 63.
    let [seeds, pairs, control] = judged(&[0x36a00], &renamed("0x36a00")).unwrap();
    assert_eq!(seeds, "grace-seeds: 0x36a00: 1 traces replayed, 16 steps");
    assert_eq!(
        pairs,
        "grace-seeds: 10 pairs of action and outcome reached: begin Ok, elsewhere closes, elsewhere open, init, observe Gone, pin Ok, pin Terminal, remove Ok, retire closes, unpin Ok"
    );
    assert_eq!(
        control,
        "grace-seeds: control: seed 0x36a00 under UnpinDropped: words at 6: (9223372036854775807, 0, [9223372036854775807, 9223372036854775806], None)"
    );

    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/storage/grace_replay_fixtures"
    );
    let mut files: Vec<String> = fs::read_dir(fixtures)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort_unstable();
    let mut named = FIXTURES.map(|(name, _)| format!("{name}.itf.json"));
    named.sort_unstable();
    assert_eq!(files, named);
    for (seed, number) in [
        ("0x06A01", Some(0x6a01)),
        ("0x+6a01", None),
        ("0x", None),
        ("6a01", None),
    ] {
        assert_eq!(numbered(&seed.into()), number, "{seed}");
    }
    let committed = vec![("seed_6a01".to_owned(), trace("step_a", "0x6a01"))];
    assert_eq!(
        judged(&[0x6a01], &committed),
        Err("the committed trace step_a records seed 0x6a01".into())
    );
    assert_eq!(
        judged(&[0x36a00], &renamed("0x46a00")),
        Err("seed 0x36a00: the trace records seed \"0x46a00\"".into())
    );
    assert_eq!(
        judged(&[0x36a00, 0x46a00], &renamed("0x36a00")),
        Err("1 traces for 2 seeds".into())
    );
    let directed = trace("releaseAfterUnpin", "0x36a00");
    assert_eq!(
        judged(&[0x36a00], &[("seed_36a00".to_owned(), directed)]),
        Err("seed 0x36a00: the trace records a recipe".into())
    );
    let copied = vec![("seed_36a00".to_owned(), trace("step_b", "0x36a00"))];
    assert_eq!(
        judged(&[0x36a00], &copied),
        Err("seed 0x36a00: the trace holds the states of step_b".into())
    );
    let mut twice = renamed("0x36a00");
    twice.push(("seed_46a00".to_owned(), renamed("0x46a00").remove(0).1));
    assert_eq!(
        judged(&[0x36a00, 0x46a00], &twice),
        Err("seed 0x46a00: the trace holds the states of seed_36a00".into())
    );
    // The last state of step_a holds era 6 inside a pass that began at era 3 and has seen no pin.
    let mut second = recorded("step_a", "0x46a00");
    let last = &mut second["states"][16][STATE]["era"]["#bigint"];
    assert_eq!(*last, "6", "premise: the last state's era");
    *last = "7".into();
    let mut both = renamed("0x36a00");
    both.push(("seed_46a00".to_owned(), second.to_string()));
    assert_eq!(
        judged(&[0x36a00, 0x46a00], &both),
        Err("seed 0x46a00: words at 16: (9223372036854775811, 0, [0, 0], Some((9223372036854775808, 18446744073709551615, 0)))".into())
    );
}
