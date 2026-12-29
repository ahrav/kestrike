//! The tenure tests use `runs_recorded.json` as the reference for named values and runs.

use std::sync::LazyLock;

use super::*;
use crate::json::{Integer, Value};
use crate::quint_check::case_tests::{array, object, pairs, text, texts};
use crate::quint_check::recorded_tests;

const DOCUMENT: &str = include_str!("runs_recorded.json");

static VALUES: LazyLock<Vec<(String, Value)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, "values")
        .unwrap()
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 2, "{row:?}");
            let name = text(row.get("name").unwrap()).to_owned();
            (name, row.get("value").unwrap().clone())
        })
        .fold(Vec::new(), |mut values, (name, value)| {
            assert!(
                values.iter().all(|(seen, _)| seen != &name),
                "{name} is recorded twice"
            );
            values.push((name, value));
            values
        })
});

static RECORDED_RUNS: LazyLock<Vec<(String, Vec<String>, String)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, "runs")
        .unwrap()
        .iter()
        .map(|row| {
            let [name, run] = array(row) else {
                panic!("a run row is its name and its run: {row:?}")
            };
            let [recipe, end] = array(run) else {
                panic!("a run is its recipe and its end: {run:?}")
            };
            (text(name).to_owned(), texts(recipe), text(end).to_owned())
        })
        .collect()
});

fn value(name: &str) -> &'static Value {
    VALUES
        .iter()
        .find(|(recorded, _)| recorded == name)
        .map(|(_, value)| value)
        .unwrap_or_else(|| panic!("no recorded value {name}"))
}

fn pair(v: &Value) -> (String, String) {
    let [a, b] = array(v) else {
        panic!("expected pair: {v:?}")
    };
    (text(a).into(), text(b).into())
}

fn owned(replacement: Replacement) -> (String, String) {
    (replacement.0.to_owned(), replacement.1.to_owned())
}

fn count(n: usize) -> Value {
    Value::Integer(Integer::from(n))
}

fn recipes() -> [(&'static str, &'static [String]); 18] {
    [
        ("DEVICE_FAIL_RERUN", &DEVICE_FAIL_RERUN),
        ("FRESH_H1", &FRESH_H1),
        ("CHAIN", &CHAIN),
        ("INTERRUPTED", &INTERRUPTED),
        ("INTERRUPTED_ALONE", &INTERRUPTED_ALONE),
        ("THREE_HOP", &THREE_HOP),
        ("PAUSED_SUCCESSOR", &PAUSED_SUCCESSOR),
        ("REUSED_KEY", &REUSED_KEY),
        ("UNKNOWN_RESTART", &UNKNOWN_RESTART),
        ("UNKNOWN_RESTART_ALONE", &UNKNOWN_RESTART_ALONE),
        ("CRASHED_RESTART", &CRASHED_RESTART),
        ("REGISTERED_CRASH_RESTART", &REGISTERED_CRASH_RESTART),
        ("ARM_BUMP_UNKNOWN_RERUN", &ARM_BUMP_UNKNOWN_RERUN),
        ("ARM_MOVED", &ARM_MOVED),
        ("ARM_PAUSED", &ARM_PAUSED),
        ("UNRECORDED_ARM", &UNRECORDED_ARM),
        ("ARM_ROOT", ARM_ROOT),
        ("PAUSED_ACROSS_TAKEOVER", &PAUSED_ACROSS_TAKEOVER),
    ]
}

const TEXTS: [(&str, &str); 5] = [
    ("RESTART_FB", RESTART_FB),
    ("RETIRED_V2", RETIRED_V2),
    ("REGISTER_ISSUES", REGISTER_ISSUES),
    ("RESTART_WON", RESTART_WON),
    ("RACE_LOST", RACE_LOST),
];

fn replacements() -> [(&'static str, Replacement); 9] {
    [
        ("EMAX_FOUR", EMAX_FOUR),
        ("REGISTERS_ALWAYS", REGISTERS_ALWAYS),
        ("REGISTER_INVERTED", REGISTER_INVERTED),
        ("REGISTER_READS_TABLE", REGISTER_READS_TABLE),
        ("LISTED_REGISTER_FAILS", LISTED_REGISTER_FAILS),
        ("SKIPS_REREAD", SKIPS_REREAD),
        ("ARM_REPORT2_SKIPS_TENURE", *ARM_REPORT2_SKIPS_TENURE),
        ("REPORT2_SKIPS_HOLDER", REPORT2_SKIPS_HOLDER),
        ("REPORT2_UNRECORDED", REPORT2_UNRECORDED),
    ]
}

#[test]
fn the_recording_holds_the_38_names_in_order_and_the_counts_of_its_tables() {
    let names: Vec<&str> = VALUES.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "RESTART_FB",
            "DEVICE_FAIL_RERUN",
            "RETIRED_V2",
            "FRESH_H1",
            "CHAIN",
            "INTERRUPTED",
            "INTERRUPTED_ALONE",
            "THREE_HOP",
            "PAUSED_SUCCESSOR",
            "REUSED_KEY",
            "EMAX_FOUR",
            "RUN_MUTATIONS",
            "REUSED_KEY_CONTROLS",
            "UNKNOWN_RESTART",
            "UNKNOWN_RESTART_ALONE",
            "CRASHED_RESTART",
            "REGISTERED_CRASH_RESTART",
            "REGISTER_ISSUES",
            "REGISTERS_ALWAYS",
            "REGISTER_INVERTED",
            "REGISTER_READS_TABLE",
            "LISTED_REGISTER_FAILS",
            "ARM_BUMP_UNKNOWN_RERUN",
            "ARM_MOVED",
            "ARM_PAUSED",
            "UNRECORDED_ARM",
            "ARM_ROOT",
            "ARM_TURNS",
            "ARM_CONSTANTS",
            "ARM_WITNESSES",
            "SKIPS_REREAD",
            "ARM_REPORT2_SKIPS_TENURE",
            "REPORT2_SKIPS_HOLDER",
            "REPORT2_UNRECORDED",
            "PAUSED_ACROSS_TAKEOVER",
            "ARM_ROOT_MUTANTS",
            "RESTART_WON",
            "RACE_LOST",
        ]
    );
    let small = [
        "RUN_MUTATIONS",
        "REUSED_KEY_CONTROLS",
        "ARM_TURNS",
        "ARM_CONSTANTS",
        "ARM_WITNESSES",
        "ARM_ROOT_MUTANTS",
    ];
    let mut compared: Vec<&str> = recipes().iter().map(|(name, _)| *name).collect();
    compared.extend(TEXTS.iter().map(|(name, _)| *name));
    compared.extend(replacements().iter().map(|(name, _)| *name));
    compared.extend(small);
    compared.sort_unstable();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(compared, sorted);
    let counts = [
        RECORDED_RUNS.len(),
        array(value("RUN_MUTATIONS")).len(),
        array(value("REUSED_KEY_CONTROLS")).len(),
        array(value("ARM_WITNESSES")).len(),
        array(value("ARM_ROOT_MUTANTS")).len(),
    ];
    assert_eq!(counts, [38, 12, 2, 4, 2]);
}

#[test]
fn the_18_named_recipes_are_the_recorded_lists() {
    for (name, ours) in recipes() {
        assert_eq!(ours, texts(value(name)), "{name}");
    }
    assert!(std::ptr::eq(
        ARM_ROOT.as_slice(),
        UNKNOWN_RESTART_ALONE.as_slice()
    ));
}

#[test]
fn the_five_ends_and_model_texts_are_the_recorded_texts() {
    for (name, ours) in TEXTS {
        assert_eq!(ours, text(value(name)), "{name}");
    }
}

#[test]
fn the_nine_replacements_are_the_recorded_pairs() {
    for (name, ours) in replacements() {
        assert_eq!(owned(ours), pair(value(name)), "{name}");
    }
    assert_eq!(ARM_REPORT2_SKIPS_TENURE.0, CONFIRMED);
}

#[test]
fn the_run_mutations_are_the_recorded_rows() {
    let recorded: Vec<(String, Vec<(String, String)>)> = array(value("RUN_MUTATIONS"))
        .iter()
        .map(|row| {
            let [name, replacements] = array(row) else {
                panic!("a mutation row is a run and its replacements: {row:?}")
            };
            (text(name).to_owned(), pairs(replacements))
        })
        .collect();
    let ours: Vec<_> = RUN_MUTATIONS
        .iter()
        .map(|(name, replacements)| {
            let replacements = replacements.iter().copied().map(owned).collect();
            (name.to_string(), replacements)
        })
        .collect();
    assert_eq!(ours, recorded);
}

#[test]
fn the_reused_key_controls_are_the_recorded_rows_with_lengths_of_the_recorded_recipe() {
    let recorded: Vec<(String, (String, String), Value)> = array(value("REUSED_KEY_CONTROLS"))
        .iter()
        .map(|row| {
            let [name, control] = array(row) else {
                panic!("a control row is a name and its control: {row:?}")
            };
            let [replacement, length] = array(control) else {
                panic!("a control is a replacement and a trace length: {control:?}")
            };
            (text(name).to_owned(), pair(replacement), length.clone())
        })
        .collect();
    let ours: Vec<_> = REUSED_KEY_CONTROLS
        .iter()
        .map(|&(name, replacement, length)| (name.to_owned(), owned(replacement), count(length)))
        .collect();
    assert_eq!(ours, recorded);
    let reused = texts(value("REUSED_KEY")).len();
    let lengths = REUSED_KEY_CONTROLS.map(|(_, _, length)| length);
    assert_eq!(lengths, [reused + 1, reused]);
}

#[test]
fn the_arm_root_tables_are_the_recorded_rows() {
    assert_eq!(value("ARM_TURNS"), &count(ARM_TURNS), "ARM_TURNS");
    let constants: Vec<_> = ARM_CONSTANTS.into_iter().map(owned).collect();
    assert_eq!(constants, pairs(value("ARM_CONSTANTS")), "ARM_CONSTANTS");
    assert_eq!(
        ARM_WITNESSES.as_slice(),
        texts(value("ARM_WITNESSES")),
        "ARM_WITNESSES"
    );

    let recorded: Vec<(String, String, (String, String))> = array(value("ARM_ROOT_MUTANTS"))
        .iter()
        .map(|row| {
            let [name, mutant] = array(row) else {
                panic!("a mutant row is a name and its mutant: {row:?}")
            };
            let [property, replacement] = array(mutant) else {
                panic!("a mutant is a property and a replacement: {mutant:?}")
            };
            let property = text(property).to_owned();
            (text(name).to_owned(), property, pair(replacement))
        })
        .collect();
    let ours: Vec<_> = ARM_ROOT_MUTANTS
        .iter()
        .map(|&(name, property, replacement)| {
            (name.to_owned(), property.to_owned(), owned(replacement))
        })
        .collect();
    assert_eq!(ours, recorded, "ARM_ROOT_MUTANTS");
}

#[test]
fn the_38_runs_are_the_recorded_rows_in_order() {
    let names: Vec<&str> = RUNS.iter().map(|(name, _, _)| *name).collect();
    let recorded: Vec<&str> = RECORDED_RUNS
        .iter()
        .map(|(name, _, _)| name.as_str())
        .collect();
    assert_eq!(names, recorded);
    for ((name, recipe, end), (_, recorded_recipe, recorded_end)) in
        RUNS.iter().zip(&*RECORDED_RUNS)
    {
        assert_eq!(recipe, recorded_recipe, "{name}");
        assert_eq!(end, recorded_end, "{name}");
    }

    let builders = [
        mid_tenure("reset", false),
        mid_tenure("abort", false),
        mid_tenure("queueDelete", false),
        mid_tenure("reset", true),
        fresh_foreign_attach(false),
        fresh_foreign_attach(true),
    ];
    let named: Vec<Vec<String>> = recipes()
        .iter()
        .map(|(name, _)| texts(value(name)))
        .collect();
    let recipe_of = |run: &str| {
        let (_, recipe, _) = RECORDED_RUNS
            .iter()
            .find(|(name, _, _)| name == run)
            .unwrap();
        recipe
    };
    assert!(builders.contains(recipe_of("midTenureReset")));
    let tail = recipe_of("interruptedTakeoverFreshHostRecovers");
    assert!(tail.starts_with(&texts(value("INTERRUPTED"))));
    assert!(tail.len() > texts(value("INTERRUPTED")).len());
    let written = recipe_of("SparePoll");
    assert!(!builders.contains(written));
    assert!(!named.iter().any(|n| written.starts_with(n)));

    let mutated: Vec<&str> = RUN_MUTATIONS.iter().map(|(name, _)| *name).collect();
    for name in &mutated {
        assert!(recorded.contains(name), "{name} names no run");
    }
    let unmutated = recorded
        .iter()
        .filter(|name| !mutated.contains(name))
        .count();
    assert_eq!(unmutated, 26);
}

#[test]
fn each_run_is_reclaim_rooted_exactly_where_its_first_action_needs_a_serving_owner() {
    let from_init = ["start(", "requestFlip", "foreignAttach("];
    let opens = |first: &str| from_init.iter().any(|action| first.starts_with(action));
    let rooted: Vec<&str> = RUNS
        .iter()
        .filter(|(_, recipe, _)| !opens(&recipe[0]))
        .map(|(name, _, _)| *name)
        .collect();
    assert_eq!(rooted, RECLAIM_ROOTED_RUNS);
}
