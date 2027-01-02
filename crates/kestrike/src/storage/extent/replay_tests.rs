//! Replays committed traces of the extent-allocator model `quint/extent.qnt` against [`ExtentAllocator`] over tables of eight units and an index of two entries, on one thread.
//!
//! Each model step executes a production reservation or return. Replay checks the outcome and allocated start against the recorded event, reservation length against requested units, and maximal free runs, indexed runs, and drop count against model state. The allocator's `check` runs after every step.
//! A reservation's outcome is `Indexed` when a run the index held before the call holds the reservation and `Fallback` otherwise, and a return's is `Joined` when a free unit bordered the extent before the call and `Alone` otherwise; both read the allocator's tables before the call.
//!
//! `replay` tracks each placed `(start, length)` in `reserved`. For each return with a recorded outcome other than `NotHeld`, `replay` removes the matching pair or fails at the return's state. The model maintains `held` and `misplaced`; `safety` checks `misplaced` during trace generation.
//! Visits, budgets, the ledger's terms and the placeable count are outside the model; the replay funds each reservation with the allocator's own bound, leaves visits to the allocator's debug bounds and the ledger and placeable count to `check`.
//!
//! `bash scripts/tool.sh extent_fixtures --quint QUINT --output DIR` writes the traces with `quint run --mbt`: four directed recipes and six traces of twenty-four steps of the model's own `step` under pinned seeds. Each trace names the model's sha256, and a trace of another model text fails before any state replays.
//! An empty recipe identifies a `step` trace; a nonempty recipe identifies a recipe trace. For `reserve` and `release`, `mbt::actionTaken` names the wrapper (`someReserve` or `someRelease`) in a `step` trace and the action itself in a recipe trace. Replay rejects the other trace type's label and, in a `step` trace, values outside the wrapper's draw.
//! In a recipe trace, the recipe holds one entry for each step, and each entry matches its state's event: `reserve(len)` uses the recorded length, and `release(start, len)` uses the recorded start and length. `replay` rejects a recipe with another count of entries as `fixture recipe length`, and an entry that differs at its state.
//! The replay is evidence for exactly the schedules these traces record.
//!
//! `plain` takes each number of a trace as a `u64`, from a single-member `#bigint` object whose text parses as a `u64` or from a JSON integer a `u64` represents; every other number makes `replay` fail as `fixture number` before any state replays.
//! If `serde_json::from_str` rejects a number token, `replay` returns the parser's error before checking the model digest or calling `plain`.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::budget::WorkBudget;
use super::allocator::ExtentStateError;
use super::index::index_nodes;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRefusal, ExtentRoot, HeldPhase, LOCATOR_LEN_LIMIT,
    LOCATOR_START_LIMIT, LocatorError, RunNode, space_words,
};
use crate::replay_trace::{self, Trace, fixtures, n, step_line};

const MODEL: &[u8] = include_bytes!("../../../../../quint/extent.qnt");
/// The model's `step`, whose two choices the replay drives.
const STEP: &str = "  action step = any {someReserve, someRelease}";
/// The lines under each wrapper that `step` names, behind the wrapper's name: the draws of its
/// arguments and its call.
const WRAPPED: [(&str, &str); 2] = [
    (
        "someReserve",
        "    nondet n = Set(1, 2, 3).oneOf()\n    reserve(n)",
    ),
    (
        "someRelease",
        "    nondet start = 0.to(N).oneOf()\n    nondet len = Set(1, 2, 3).oneOf()\n    release(start, len)",
    ),
];
const STATE: &str = "extentCase::extent::st";
/// The model's volume, in units.
const UNITS: u64 = 8;
/// The model's index capacity.
const CAPACITY: usize = 2;
const METADATA_UNITS: u64 = 3;
/// The full-extent charge, which only the placeable count reads.
const CHARGE: u64 = 1;

const FIXTURES: [(&str, &str); 10] = fixtures!["replay_fixtures";
    "bestFit",
    "fullIndexDrop",
    "fallback",
    "notHeld",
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
    /// Every model action runs its production call.
    Faithful,
    /// A return the model accepts runs nothing.
    ReturnDropped,
    /// A reservation asks for one unit more than the model's.
    ReservationGrown,
    /// A reservation's locator reads one unit shorter than the allocator returned.
    LengthShortened,
}

/// The model's runs under `key` as `(start, len)` in address order.
fn modeled(model: &Value, key: &str) -> Result<Vec<(u64, u64)>, String> {
    let mut runs: Vec<(u64, u64)> = model[key]["#set"]
        .as_array()
        .ok_or("model runs")?
        .iter()
        .map(|run| (n::<u64>(run, "start"), n::<u64>(run, "len")))
        .collect();
    runs.sort_unstable();
    Ok(runs)
}

/// The maximal runs of the model's free units as `(start, len)` in address order.
fn free_runs(model: &Value) -> Result<Vec<(u64, u64)>, String> {
    let mut free: Vec<u64> = model["free"]["#set"]
        .as_array()
        .ok_or("model free units")?
        .iter()
        .map(|unit| unit.as_u64().unwrap())
        .collect();
    free.sort_unstable();
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for unit in free {
        match runs.last_mut() {
            Some((start, len)) if start.checked_add(*len) == Some(unit) => *len += 1,
            _ => runs.push((unit, 1)),
        }
        let (start, len) = runs[runs.len() - 1];
        if start.checked_add(len).is_none() {
            return Err("model free units overflow".into());
        }
    }
    Ok(runs)
}

fn entry(act: &str, start: u64, len: u64) -> String {
    match act {
        "reserve" => format!("reserve({len})"),
        "release" => format!("release({start}, {len})"),
        _ => act.to_owned(),
    }
}

/// Replays one trace and returns the `(action, outcome)` of every state, `init` first.
///
/// # Errors
///
/// A trace that fails to parse or whose model digest or length is wrong; otherwise the first step whose action name, outcome, placed start, returned length, free runs, indexed runs or drop count differ from the model's state, named with its index.
///
/// A trace number that `plain` cannot take as a `u64` fails the trace as `fixture number` before any state replays.
/// If `serde_json::from_str` rejects a number token, `replay` returns the parser's error before checking the model digest or calling `plain`.
///
/// `replay` requires state 0 to record `init`, each recorded length to fit a `u32`, and each return's start and length to sum within `u64` and to pass `ExtentLocator::new`; on failure the error names the state.
///
/// `replay` requires `#meta.extent.recipe` to be an array.
/// An empty `#meta.extent.recipe` array identifies a `step` trace; a nonempty array identifies a recipe trace.
/// `replay` returns `fixture recipe length` if a nonempty recipe's entry count differs from the trace's step count. At each step, `replay` rejects a recipe entry that differs from the string [`entry`] produces for the state's event.
/// For `reserve` and `release`, `replay` requires `someReserve` and `someRelease`, respectively, in a `step` trace and the event's action name in a recipe trace.
///
/// `someReserve` and `someRelease` draw lengths from `1..=3`, and `someRelease` draws starts from `0..=8`; for a step of the model's own `step` with a value outside its draw, `replay` reports the state index and the value.
///
/// For a return with a recorded outcome other than `NotHeld`, `replay` fails at the return's state when `reserved` lacks the recorded `(start, length)`.
///
/// A state whose free units hold `u64::MAX` fails as `model free units overflow`, the error of `free_runs`.
///
/// # Panics
///
/// `replay` panics if a field read by `n` is missing or has a non-integer value, if `as_u64` returns `None` for a model free unit, or if the allocator's `check` finds one of its module's invariants broken.
///
/// `replay` propagates allocator panics, including assertion failures in `indexed_runs` and debug assertion failures on visit bounds in `reserve` and `release`. `replay` calls `indexed_runs` before each reservation and after each step.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let Trace { states, meta } = replay_trace::opened::<u64>(json, MODEL, "extent")?;
    // An empty recipe marks a trace of the model's own `step`.
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    let seeded = recipe.is_empty();
    if !seeded && recipe.len() + 1 != states.len() {
        return Err("fixture recipe length".into());
    }
    let mut root = ExtentRoot::default();
    let mut space = vec![u64::MAX; space_words(UNITS)];
    let mut nodes = vec![RunNode::default(); index_nodes(CAPACITY)];
    let mut allocator = ExtentAllocator::init(
        UNITS,
        METADATA_UNITS,
        CAPACITY,
        CHARGE,
        &mut root,
        &mut space,
        &mut nodes,
    )
    .map_err(|error| format!("{error:?}"))?;
    let mut reached = Vec::new();
    // `reserved` stores the `(start, length)` of each extent the replay still holds.
    let mut reserved: BTreeSet<(u64, u32)> = BTreeSet::new();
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
        // For `reserve` and `release`, `mbt::actionTaken` names the wrapper in a trace of the model's `step` and the action itself in a recipe's trace.
        let wrapper = match act {
            "reserve" => "someReserve",
            "release" => "someRelease",
            other => other,
        };
        let taken = state["mbt::actionTaken"].as_str().ok_or("action taken")?;
        let (run, label) = if seeded {
            ("the model's step", wrapper)
        } else {
            ("a recipe", act)
        };
        if taken != label {
            return Err(format!(
                "action {i}: a trace of {run} labels this action {label}, not {taken}"
            ));
        }
        let (start, len) = (n::<u64>(ev, "start"), n::<u64>(ev, "len"));
        let recorded = entry(act, start, len);
        if !seeded && i > 0 && recipe[i - 1] != recorded.as_str() {
            return Err(format!(
                "action {i}: the recipe names {}, not {recorded}",
                recipe[i - 1]
            ));
        }
        let length = u32::try_from(len)
            .map_err(|_| format!("{act} at {i}: length {len} does not fit a locator"))?;
        if seeded {
            if matches!(act, "reserve" | "release") && !(1..=3).contains(&len) {
                return Err(format!(
                    "{act} at {i}: the model's step draws no length {len}"
                ));
            }
            if act == "release" && !(0..=UNITS).contains(&start) {
                return Err(format!(
                    "release at {i}: the model's step draws no start {start}"
                ));
            }
        }
        let outcome: String = match act {
            "init" if i == 0 => String::new(),
            "reserve" => {
                let units = length.saturating_add(u32::from(driver == Driver::ReservationGrown));
                let indexed = allocator
                    .indexed_runs()
                    .iter()
                    .any(|run| run.1 >= u64::from(units));
                let limit = allocator.bound_for(u64::from(units));
                let mut budget = WorkBudget::new(limit);
                let short = u32::from(driver == Driver::LengthShortened);
                match allocator
                    .reserve(units, 0, limit, &mut budget)
                    .map(|locator| (locator.start_unit(), locator.len_units() - short))
                {
                    Ok((placed, _)) if placed != start => {
                        return Err(format!("reserve at {i}: start {placed}"));
                    }
                    Ok((_, held)) if held != units => {
                        return Err(format!("reserve at {i}: len {held}"));
                    }
                    Ok(extent) => {
                        reserved.insert(extent);
                        if indexed { "Indexed" } else { "Fallback" }.into()
                    }
                    Err(ExtentRefusal::NoFit { .. }) => "NoFit".into(),
                    Err(error) => return Err(format!("reserve at {i}: {error:?}")),
                }
            }
            "release" => {
                let end = start.checked_add(len).ok_or_else(|| {
                    format!("release at {i}: start {start} plus length {len} overflows")
                })?;
                let locator = ExtentLocator::new(start, length)
                    .map_err(|error| format!("release at {i}: {error:?}"))?;
                let accepted = res != "NotHeld";
                if accepted && !reserved.remove(&(start, length)) {
                    return Err(format!(
                        "release at {i}: the replay reserved no extent at {start} of length {len}"
                    ));
                }
                if driver == Driver::ReturnDropped && accepted {
                    res.into()
                } else {
                    let free = allocator.free_set();
                    let bordered = free
                        .iter()
                        .any(|run| run.0 + run.1 == start || run.0 == end);
                    match allocator.release(locator, HeldPhase::Reserved, 0) {
                        Ok(()) if bordered => "Joined".into(),
                        Ok(()) => "Alone".into(),
                        Err(ExtentStateError::NotHeld) => "NotHeld".into(),
                        Err(error) => return Err(format!("release at {i}: {error:?}")),
                    }
                }
            }
            action => return Err(format!("action {i}: unknown action {action}")),
        };
        if outcome != res {
            return Err(format!("{act} at {i}: {outcome}, recorded {res}"));
        }
        let free = allocator.free_set();
        if free != free_runs(model)? {
            return Err(format!("free runs at {i}: {free:?}"));
        }
        let indexed = allocator.indexed_runs();
        if indexed != modeled(model, "index")? {
            return Err(format!("indexed runs at {i}: {indexed:?}"));
        }
        if allocator.drops() != n::<u64>(model, "drops") {
            return Err(format!("drops at {i}: {}", allocator.drops()));
        }
        allocator.check(METADATA_UNITS);
        reached.push((act.to_owned(), res.to_owned()));
    }
    Ok(reached)
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

#[test]
fn committed_extent_traces_replay_and_reach_every_step_choice() {
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        reached.extend(
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}")),
        );
    }
    // `init` and both choices of the model's `step`, each a wrapper that draws its action's arguments.
    let model = std::str::from_utf8(MODEL).unwrap();
    assert_eq!(step_line(model, STEP), Ok(()));
    for wrapped in WRAPPED {
        assert_eq!(
            replay_trace::wrapped_choice(model, wrapped),
            Ok(()),
            "{wrapped:?}"
        );
    }
    assert_eq!(
        reached,
        BTreeSet::from(
            [
                ("init", ""),
                ("release", "Alone"),
                ("release", "Joined"),
                ("release", "NotHeld"),
                ("reserve", "Fallback"),
                ("reserve", "Indexed"),
                ("reserve", "NoFit"),
            ]
            .map(|(act, res)| (act.to_owned(), res.to_owned()))
        )
    );
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed
/// declaration in a comment.
#[test]
fn negative_control_an_extent_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// A text of the model that keeps the lines under a wrapper of `step` in a comment or in another
/// action alone, holds them twice in that wrapper, or draws a wrapper's argument from another
/// set, is refused.
#[test]
fn negative_control_an_extent_model_whose_wrapper_holds_other_lines_is_refused() {
    replay_trace::refuses_a_changed_wrapper(MODEL, &WRAPPED);
}

#[test]
fn negative_control_a_wrong_extent_driver_fails_at_the_step_it_changes() {
    // bestFit: reserve(3), reserve(2), reserve(1), release(0, 3) at 4, which the model frees.
    assert_eq!(
        replay(fixture("bestFit"), Driver::ReturnDropped).unwrap_err(),
        "free runs at 4: [(6, 2)]"
    );
    // notHeld: reserve(2) at 1 takes units 0 and 1; one unit more also takes unit 2.
    assert_eq!(
        replay(fixture("notHeld"), Driver::ReservationGrown).unwrap_err(),
        "free runs at 1: [(3, 5)]"
    );
    assert_eq!(
        replay(fixture("notHeld"), Driver::LengthShortened).unwrap_err(),
        "reserve at 1: len 1"
    );
}

/// A trace altered in one state's recorded field fails at that state, through the comparison that reads the field; a stale model digest or a missing state fails the trace before any state replays.
#[test]
fn negative_control_an_altered_extent_trace_fails_at_the_altered_state() {
    // fullIndexDrop: six reservations of one unit, then release(0, 1) at 7, release(1, 1) at 8, release(3, 1) at 9, which the full index drops, and release(4, 1) at 10.
    let json = fixture("fullIndexDrop");
    let altered = |at: usize, edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(json).unwrap();
        edit(&mut trace["states"][at]);
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
    assert_eq!(
        altered(8, &|state| state[STATE]["ev"]["res"] = "Alone".into()),
        "release at 8: Joined, recorded Alone"
    );
    assert_eq!(
        altered(2, &|state| state[STATE]["ev"]["start"] = number(5)),
        "reserve at 2: start 1"
    );
    // The model drops the one-unit run at 3 and keeps both two-unit runs; a trace that indexes the dropped run names a run the allocator left out.
    assert_eq!(
        altered(9, &|state| {
            state[STATE]["index"]["#set"][0] =
                serde_json::json!({"len": number(1), "start": number(3)});
        }),
        "indexed runs at 9: [(0, 2), (6, 2)]"
    );
    assert_eq!(
        altered(9, &|state| state[STATE]["drops"] = number(0)),
        "drops at 9: 1"
    );
    assert_eq!(
        altered(7, &|state| state[STATE]["free"]["#set"] =
            serde_json::json!([number(6), number(7)])),
        "free runs at 7: [(0, 1), (6, 2)]"
    );
    assert_eq!(
        altered(3, &|state| state["mbt::actionTaken"] = "release".into()),
        "action 3: a trace of a recipe labels this action reserve, not release"
    );
    let stale = json.replacen(r#""model_sha256":""#, r#""model_sha256":"0"#, 1);
    assert_eq!(
        replay(&stale, Driver::Faithful).unwrap_err(),
        "fixture model digest"
    );
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["states"].as_array_mut().unwrap().pop();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "fixture length"
    );
    // Both edited lengths truncate to 1 in 32 bits.
    // Each state's recipe entry must match the edited length so replay can test the length.
    let lengthened = |at: usize, entry: &str| {
        edited("fullIndexDrop", Driver::Faithful, |trace| {
            trace["states"][at][STATE]["ev"]["len"] = number((1 << 32) + 1);
            trace["#meta"]["extent"]["recipe"][at - 1] = entry.into();
        })
    };
    assert_eq!(
        lengthened(2, "reserve(4294967297)"),
        Err("reserve at 2: length 4294967297 does not fit a locator".into())
    );
    assert_eq!(
        lengthened(8, "release(1, 4294967297)"),
        Err("release at 8: length 4294967297 does not fit a locator".into())
    );
    for steps in [Some(u64::MAX.into()), Some(Value::Null), None] {
        let mut trace: Value = serde_json::from_str(json).unwrap();
        trace["states"] = serde_json::json!([]);
        let meta = trace["#meta"]["extent"].as_object_mut().unwrap();
        match steps.clone() {
            Some(steps) => meta.insert("steps".into(), steps),
            None => meta.remove("steps"),
        };
        assert_eq!(
            replay(&trace.to_string(), Driver::Faithful),
            Err("fixture length".into()),
            "{steps:?}"
        );
    }
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["#meta"]["extent"]["steps"] = serde_json::json!({ "#bigint": "-5" });
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("fixture number".into())
    );
}

fn edited(
    name: &str,
    driver: Driver,
    edit: impl FnOnce(&mut Value),
) -> Result<Vec<(String, String)>, String> {
    replay(&replay_trace::edited(fixture(name), edit), driver)
}

/// With the index empty, a reservation of one unit takes the first fit at unit 0 and indexes the remainder at unit 1; the return of unit 0 joins the two units into one indexed run.
/// `fullIndexDrop` ends with two-unit free runs at 0, 3 and 6, and its index holds the runs at 3 and 6.
#[test]
fn a_first_fit_reservation_that_leaves_a_remainder_replays_with_its_return() {
    /// An appended state's recipe entry, action, outcome, start and length, its free units, and its indexed runs as `(start, length)`.
    type Appended = (
        &'static str,
        &'static str,
        &'static str,
        u64,
        u64,
        &'static [u64],
        &'static [(u64, u64)],
    );
    let rows: [Appended; 4] = [
        (
            "reserve(2)",
            "reserve",
            "Indexed",
            3,
            2,
            &[0, 1, 6, 7],
            &[(6, 2)],
        ),
        ("reserve(2)", "reserve", "Indexed", 6, 2, &[0, 1], &[]),
        ("reserve(1)", "reserve", "Fallback", 0, 1, &[1], &[(1, 1)]),
        (
            "release(0, 1)",
            "release",
            "Joined",
            0,
            1,
            &[0, 1],
            &[(0, 2)],
        ),
    ];
    let extended = edited("fullIndexDrop", Driver::Faithful, |trace| {
        let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
        let last = trace["states"][10].clone();
        assert_eq!(last[STATE]["drops"], number(2));
        let recipe = trace["#meta"]["extent"]["recipe"].as_array_mut().unwrap();
        recipe.extend(rows.map(|row| Value::from(row.0)));
        let states = trace["states"].as_array_mut().unwrap();
        for (_, act, res, start, len, free, index) in rows {
            let mut state = last.clone();
            state["mbt::actionTaken"] = act.into();
            let model = &mut state[STATE];
            model["ev"] = serde_json::json!({ "act": act, "res": res, "start": number(start), "len": number(len) });
            model["free"]["#set"] = free.iter().copied().map(number).collect();
            model["index"]["#set"] = index
                .iter()
                .map(|&(start, len)| serde_json::json!({ "len": number(len), "start": number(start) }))
                .collect();
            states.push(state);
        }
        trace["#meta"]["extent"]["steps"] = 14.into();
    });
    let reached = extended.unwrap();
    let appended: Vec<(&str, &str)> = reached[11..]
        .iter()
        .map(|(act, res)| (act.as_str(), res.as_str()))
        .collect();
    assert_eq!(appended, rows.map(|(_, act, res, ..)| (act, res)));
}

#[test]
fn negative_control_a_release_no_locator_can_hold_fails_at_its_state() {
    // State 8 of fullIndexDrop records release(1, 1).
    let release = |start: u64, len: u64| {
        edited("fullIndexDrop", Driver::Faithful, |trace| {
            let ev = &mut trace["states"][8][STATE]["ev"];
            ev["start"] = serde_json::json!({ "#bigint": start.to_string() });
            ev["len"] = serde_json::json!({ "#bigint": len.to_string() });
            trace["#meta"]["extent"]["recipe"][7] = format!("release({start}, {len})").into();
        })
    };
    let start = LocatorError::Start {
        start_unit: LOCATOR_START_LIMIT,
    };
    assert_eq!(
        release(LOCATOR_START_LIMIT, 1),
        Err(format!("release at 8: {start:?}"))
    );
    let len = LocatorError::Len {
        len_units: LOCATOR_LEN_LIMIT,
    };
    assert_eq!(
        release(1, u64::from(LOCATOR_LEN_LIMIT)),
        Err(format!("release at 8: {len:?}"))
    );
    assert_eq!(
        release(u64::MAX, 1),
        Err("release at 8: start 18446744073709551615 plus length 1 overflows".into())
    );
}

#[test]
fn negative_control_a_trace_that_starts_past_init_fails_at_its_first_state() {
    let cut = edited("fullIndexDrop", Driver::Faithful, |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        let steps = states.len() - 1;
        let meta = &mut trace["#meta"]["extent"];
        meta["steps"] = steps.into();
        meta["recipe"].as_array_mut().unwrap().remove(0);
    });
    assert_eq!(
        cut,
        Err("action 0: the trace starts at reserve, not at init".into())
    );
}

#[test]
fn negative_control_a_number_in_another_form_than_the_models_fails_the_trace() {
    // State 2 of fullIndexDrop records reserve(1) placed at unit 1.
    for start in [
        serde_json::json!({ "#bigint": "1", "extra": "1" }),
        serde_json::json!({ "#bigint": "18446744073709551616" }),
        serde_json::json!(-1),
        serde_json::json!(1.5),
    ] {
        let replayed = edited("fullIndexDrop", Driver::Faithful, |trace| {
            trace["states"][2][STATE]["ev"]["start"] = start.clone();
        });
        assert_eq!(replayed, Err("fixture number".into()), "{start}");
    }
}

#[test]
fn negative_control_a_grown_reservation_of_the_longest_length_fails_at_the_allocators_refusal() {
    let grown = edited("fullIndexDrop", Driver::ReservationGrown, |trace| {
        trace["states"][1][STATE]["ev"]["len"] =
            serde_json::json!({ "#bigint": u32::MAX.to_string() });
        trace["#meta"]["extent"]["recipe"][0] = format!("reserve({})", u32::MAX).into();
    });
    let refusal = ExtentRefusal::Length {
        units: u32::MAX,
        payload: 0,
    };
    assert_eq!(grown, Err(format!("reserve at 1: {refusal:?}")));
}

#[test]
fn negative_control_a_free_unit_that_repeats_the_last_address_fails_the_trace() {
    let repeated = edited("fullIndexDrop", Driver::Faithful, |trace| {
        let last = serde_json::json!({ "#bigint": u64::MAX.to_string() });
        trace["states"][7][STATE]["free"]["#set"] = serde_json::json!([last.clone(), last]);
    });
    assert_eq!(repeated, Err("model free units overflow".into()));
}

#[test]
fn negative_control_the_last_address_as_a_free_unit_fails_the_trace() {
    let last = edited("fullIndexDrop", Driver::Faithful, |trace| {
        let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
        trace["states"][7][STATE]["free"]["#set"] =
            serde_json::json!([number(0), number(6), number(7), number(u64::MAX)]);
    });
    assert_eq!(last, Err("model free units overflow".into()));
}

#[test]
fn negative_control_a_seeded_reservation_under_another_spelling_of_its_label_fails_at_its_state() {
    // Labels compare case-sensitively: the model's wrapper of `reserve` is `someReserve`.
    let relabelled = edited("step_a", Driver::Faithful, |trace| {
        trace["states"][6]["mbt::actionTaken"] = "someRESERVE".into();
    });
    assert_eq!(
        relabelled,
        Err(
            "action 6: a trace of the model's step labels this action someReserve, not someRESERVE"
                .into()
        )
    );
}

#[test]
fn negative_control_a_seeded_return_under_the_bare_label_fails_at_its_state() {
    let relabelled = edited("step_a", Driver::Faithful, |trace| {
        let state = &mut trace["states"][1];
        assert_eq!(state["mbt::actionTaken"], "someRelease");
        state["mbt::actionTaken"] = "release".into();
        state[STATE]["ev"]["start"] = serde_json::json!({ "#bigint": "9" });
    });
    assert_eq!(
        relabelled,
        Err(
            "action 1: a trace of the model's step labels this action someRelease, not release"
                .into()
        )
    );
}

#[test]
fn negative_control_a_seeded_reservation_under_the_bare_label_fails_at_its_state() {
    let relabelled = edited("step_a", Driver::Faithful, |trace| {
        let state = &mut trace["states"][6];
        assert_eq!(state["mbt::actionTaken"], "someReserve");
        state["mbt::actionTaken"] = "reserve".into();
        state[STATE]["ev"]["len"] = serde_json::json!({ "#bigint": "4" });
    });
    assert_eq!(
        relabelled,
        Err(
            "action 6: a trace of the model's step labels this action someReserve, not reserve"
                .into()
        )
    );
}

#[test]
fn negative_control_a_recipe_state_under_a_wrapper_label_fails_at_its_state() {
    let rows = [
        (
            3,
            "reserve(1)",
            "someReserve",
            "action 3: a trace of a recipe labels this action reserve, not someReserve",
        ),
        (
            8,
            "release(1, 1)",
            "someRelease",
            "action 8: a trace of a recipe labels this action release, not someRelease",
        ),
    ];
    let relabelled = rows.map(|(at, entry, label, _)| {
        edited("fullIndexDrop", Driver::Faithful, |trace| {
            assert_eq!(trace["#meta"]["extent"]["recipe"][at - 1], entry);
            trace["states"][at]["mbt::actionTaken"] = label.into();
        })
    });
    assert_eq!(relabelled, rows.map(|row| Err(row.3.to_owned())));
}

#[test]
fn negative_control_a_trace_under_the_other_runs_recipe_fails_at_its_first_step() {
    let emptied = edited("fullIndexDrop", Driver::Faithful, |trace| {
        trace["#meta"]["extent"]["recipe"] = serde_json::json!([]);
    });
    assert_eq!(
        emptied,
        Err(
            "action 1: a trace of the model's step labels this action someReserve, not reserve"
                .into()
        )
    );
    let named = edited("step_a", Driver::Faithful, |trace| {
        trace["states"].as_array_mut().unwrap().truncate(2);
        let meta = &mut trace["#meta"]["extent"];
        meta["steps"] = 1.into();
        meta["recipe"] = serde_json::json!(["release(1, 2)"]);
    });
    assert_eq!(
        named,
        Err("action 1: a trace of a recipe labels this action release, not someRelease".into())
    );
}

#[test]
fn negative_control_a_trace_whose_recipe_is_another_value_than_an_array_fails_the_trace() {
    let replayed = [None, Some(Value::Null), Some("reserve(1)".into())].map(|recipe| {
        edited("step_a", Driver::Faithful, |trace| {
            let meta = trace["#meta"]["extent"].as_object_mut().unwrap();
            match recipe {
                Some(recipe) => meta.insert("recipe".into(), recipe),
                None => meta.remove("recipe"),
            };
        })
    });
    assert_eq!(replayed, [(); 3].map(|()| Err("fixture recipe".to_owned())));
}

#[test]
fn negative_control_a_recipe_that_departs_from_its_states_fails_the_trace_or_at_its_state() {
    let recipe = |edit: &dyn Fn(&mut Vec<Value>)| {
        edited("fullIndexDrop", Driver::Faithful, |trace| {
            edit(trace["#meta"]["extent"]["recipe"].as_array_mut().unwrap());
        })
    };
    assert_eq!(
        recipe(&|entries| entries.push("reserve(1)".into())),
        Err("fixture recipe length".into())
    );
    assert_eq!(
        recipe(&|entries| entries.truncate(9)),
        Err("fixture recipe length".into())
    );
    for (at, entry, recorded) in [
        (3, "reserve(2)", "reserve(1)"),
        (3, "release(2, 1)", "reserve(1)"),
        (8, "release(1, 2)", "release(1, 1)"),
        (8, "release(0, 1)", "release(1, 1)"),
        (8, "reserve(1)", "release(1, 1)"),
    ] {
        assert_eq!(
            recipe(&|entries| entries[at - 1] = entry.into()),
            Err(format!(
                "action {at}: the recipe names \"{entry}\", not {recorded}"
            ))
        );
    }
}

#[test]
fn negative_control_a_seeded_reservation_outside_the_models_draw_fails_at_its_state() {
    // State 6 of step_a records a reservation of three units that finds no fit.
    let longer = edited("step_a", Driver::Faithful, |trace| {
        trace["states"][6][STATE]["ev"]["len"] = serde_json::json!({ "#bigint": "4" });
    });
    assert_eq!(
        longer,
        Err("reserve at 6: the model's step draws no length 4".into())
    );
}

#[test]
fn negative_control_a_seeded_return_outside_the_models_draw_fails_at_its_state() {
    // State 1 of step_a records a `someRelease` of start 1 and length 2 with the outcome `NotHeld`.
    let release = |field: &str, value: u64| {
        edited("step_a", Driver::Faithful, |trace| {
            trace["states"][1][STATE]["ev"][field] =
                serde_json::json!({ "#bigint": value.to_string() });
        })
    };
    assert_eq!(
        release("len", 4),
        Err("release at 1: the model's step draws no length 4".into())
    );
    assert_eq!(
        release("len", 0),
        Err("release at 1: the model's step draws no length 0".into())
    );
    assert_eq!(
        release("start", 9),
        Err("release at 1: the model's step draws no start 9".into())
    );
}

#[test]
fn negative_control_a_return_of_an_extent_the_replay_never_reserved_fails_at_its_state() {
    // Before state 10 of fullIndexDrop, the replay holds units 4 and 5 as separate one-unit reservations. The edited return names start 4 and length 2, and the edited free set, index and drops reflect releasing both units, isolating the requirement that a release match a single reservation.
    let spanning = edited("fullIndexDrop", Driver::Faithful, |trace| {
        let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
        let run = |start: u64, len: u64| serde_json::json!({ "len": number(len), "start": number(start) });
        let state = &mut trace["states"][10][STATE];
        state["ev"]["len"] = number(2);
        state["free"]["#set"] = [0, 1, 3, 4, 5, 6, 7].map(number).into_iter().collect();
        state["index"]["#set"] = serde_json::json!([run(0, 2), run(3, 5)]);
        state["drops"] = number(1);
        trace["#meta"]["extent"]["recipe"][9] = "release(4, 2)".into();
    });
    assert_eq!(
        spanning,
        Err("release at 10: the replay reserved no extent at 4 of length 2".into())
    );
}

#[test]
fn negative_control_a_second_return_of_a_returned_extent_fails_at_its_state() {
    // Replay matches releases by (start, length). In step_d, state 22 releases (4, 2) and state 23 reserves (4, 3), so replay rejects the repeated release of (4, 2) at state 24.
    // If replay retains (4, 2) after state 22, the allocator's result matches the edited state 24 and replay accepts the entire trace.
    let stale = edited("step_d", Driver::Faithful, |trace| {
        let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
        let run = |start: u64, len: u64| serde_json::json!({ "len": number(len), "start": number(start) });
        let state = &mut trace["states"][24][STATE];
        state["ev"]["start"] = number(4);
        state["ev"]["len"] = number(2);
        state["ev"]["res"] = "Alone".into();
        state["free"]["#set"] = [4, 5].map(number).into_iter().collect();
        state["index"]["#set"] = serde_json::json!([run(4, 2)]);
    });
    assert_eq!(
        stale,
        Err("release at 24: the replay reserved no extent at 4 of length 2".into())
    );
}
