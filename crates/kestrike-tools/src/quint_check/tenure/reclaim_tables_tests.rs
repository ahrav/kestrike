//! `reclaim_tables_recorded.json` supplies the expected rows of both reclaim tables, in order.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::*;
use crate::quint_check::case_tests::{array, pairs, text, texts};
use crate::quint_check::recorded_tests;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("reclaim_tables_recorded.json");

static SCRIPT_BLOB: LazyLock<String> =
    LazyLock::new(|| blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py")));

type Row = (String, String, Vec<String>, Vec<(String, String)>);

fn recorded(member: &str, recipe_first: bool) -> Vec<Row> {
    recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, member)
        .unwrap()
        .iter()
        .map(|row| {
            let [name, parts] = array(row) else {
                panic!("a {member} row is its name and its parts: {row:?}")
            };
            let [first, second, mutations] = array(parts) else {
                panic!("a {member} row holds three parts: {parts:?}")
            };
            let (recipe, other) = if recipe_first {
                (first, second)
            } else {
                (second, first)
            };
            let (recipe, other) = (texts(recipe), text(other).to_owned());
            let (name, mutations) = (text(name).to_owned(), pairs(mutations));
            assert!(!recipe.is_empty() && !other.is_empty(), "{member} {name}");
            assert!(member == "runs" || !mutations.is_empty(), "{member} {name}");
            (name, other, recipe, mutations)
        })
        .collect()
}

static RUNS_RECORDED: LazyLock<Vec<Row>> = LazyLock::new(|| recorded("runs", true));
static MUTANTS_RECORDED: LazyLock<Vec<Row>> = LazyLock::new(|| recorded("mutants", false));

fn runs() -> Vec<Row> {
    RECLAIM_RUNS
        .iter()
        .map(|(name, recipe, end, mutations)| {
            let (name, end) = (name.to_string(), end.to_string());
            (name, end, recipe.clone(), mutations.clone())
        })
        .collect()
}

fn mutants() -> Vec<Row> {
    RECLAIM_MUTANTS
        .iter()
        .map(|(name, invariant, recipe, mutations)| {
            let (name, invariant) = (name.to_string(), invariant.to_string());
            (name, invariant, recipe.clone(), mutations.clone())
        })
        .collect()
}

fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.0.as_str()).collect()
}

fn compare(table: &str, ours: &[Row], recorded: &[Row], other: &str) {
    assert_eq!(names(ours), names(recorded), "{table}: names in order");
    for (ours, recorded) in ours.iter().zip(recorded) {
        let name = &ours.0;
        assert_eq!(ours.1, recorded.1, "{table} {name}: {other}");
        assert_eq!(ours.2, recorded.2, "{table} {name}: recipe");
        assert_eq!(ours.3, recorded.3, "{table} {name}: mutations");
    }
}

#[test]
fn both_tables_build_without_a_stop_and_the_recording_holds_54_runs_and_65_mutants() {
    assert_eq!((RECLAIM_RUNS.len(), RECLAIM_MUTANTS.len()), (54, 65));
    assert_eq!((RUNS_RECORDED.len(), MUTANTS_RECORDED.len()), (54, 65));
}

#[test]
fn the_54_runs_are_the_recorded_rows_in_order_part_by_part() {
    compare("RECLAIM_RUNS", &runs(), &RUNS_RECORDED, "end");
}

#[test]
fn the_65_mutants_are_the_recorded_rows_in_order_part_by_part() {
    compare(
        "RECLAIM_MUTANTS",
        &mutants(),
        &MUTANTS_RECORDED,
        "invariant",
    );
}

#[test]
fn no_name_stands_twice_in_one_table_or_in_both_and_no_case_name_repeats_a_checked_run_or_mutant() {
    let (runs, mutants) = (runs(), mutants());
    let mut seen = BTreeSet::new();
    for name in names(&runs).into_iter().chain(names(&mutants)) {
        assert!(seen.insert(name), "{name} stands twice");
    }
    let mut cases = BTreeSet::new();
    let checked = RUNS.iter().map(|run| format!("tenure-run-{}", run.0));
    let reclaim = runs.iter().flat_map(|row| {
        let case = format!("tenure-run-{}", row.0);
        [format!("{case}-reached"), case]
    });
    let model = MUTANTS
        .iter()
        .map(|m| format!("tenure-mutant-{}", m.name()));
    let reclaim_mutants = mutants.iter().map(|row| format!("tenure-mutant-{}", row.0));
    for case in checked.chain(reclaim).chain(model).chain(reclaim_mutants) {
        assert!(!cases.contains(&case), "{case} names two cases");
        cases.insert(case);
    }
    assert_eq!(cases.len(), RUNS.len() + 2 * 54 + MUTANTS.len() + 65);
}

#[test]
fn each_form_of_row_stands_in_the_tables() {
    let constant = |edit: &(String, String)| edit.0.starts_with("pure val ");
    let runs = runs();
    assert!(runs.iter().any(|row| row.3.is_empty()));
    assert!(
        runs.iter()
            .any(|row| row.3.len() > 1 && row.3.iter().all(constant))
    );
    let mutants = mutants();
    assert!(mutants.iter().all(|row| !row.3.is_empty()));
    assert!(mutants.iter().any(|row| row.3.len() == 1));
    let mixed = |row: &Row| row.3.iter().any(constant) && !row.3.iter().all(constant);
    assert!(mutants.iter().any(mixed));
}

#[test]
fn each_cut_row_ends_its_recipe_where_its_action_stands() {
    let recipe = |name: &str| {
        let row = RECLAIM_MUTANTS.iter().find(|row| row.0 == name).unwrap();
        row.2.clone()
    };
    let reused = recipe("reclaim-key-reused-across-attaches");
    let before = REATTACHED.iter().position(|a| a == "takeoverPreempt(4)");
    assert_eq!(reused[..reused.len() - 1], REATTACHED[..before.unwrap()]);
    let own = recipe("reclaim-restart-reads-ended-own-attach");
    let through = STALE_CAS.iter().position(|a| a == "endWrite(2)").unwrap();
    let tail = [
        "decideAny",
        "reply(2)",
        "takeoverCrash(2)",
        "restartRecords(\"h2\")",
        "restartReady(3)",
    ];
    assert_eq!(
        own,
        [&STALE_CAS[..=through], &tail.map(String::from)].concat()
    );
    let epoch = recipe("reclaim-reattach-resumes-epoch");
    let reply = REATTACHED.iter().position(|a| a == "reply(4)").unwrap();
    assert_eq!(epoch, REATTACHED[..=reply]);
}

#[test]
fn the_thirteen_runs_and_the_mutant_read_by_name_stand_in_the_tables() {
    let run = |name: &str| RECLAIM_RUNS.iter().any(|row| row.0 == name);
    for name in [
        "preemptAfterOwnKeyRemovedRefuses",
        "selfPreemptAfterOwnKeyRemovedRefuses",
        "nonHolderSelfPreemptEndsOwnRegistration",
        "unregisteringSelfPreemptAfterOwnKeyRemovedRefuses",
        "unregisteringSelfPreemptByNonHolderKeepsHolder",
        "drainingReportRecordsAbsence",
        "armPreemptAfterOwnKeyRemovedRefuses",
        "armOwnKeyRemovedAfterReport1Refuses",
        "pollSupersededAtLaterE",
        "designationRacesEndAfterCas",
        "endedPredecessorFreshHostRecovers",
        "takeoverChainDepthFive",
        "ownerLostTwiceThenStandbyLost",
    ] {
        assert!(run(name), "{name}");
    }
    let handoff = RECLAIM_MUTANTS
        .iter()
        .find(|row| row.0 == "reclaim-restart-reads-ended-own-attach");
    let edits = handoff.map(|row| row.3.clone()).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].0, "rec.e < EMAX, ownAttach, not(");
}
