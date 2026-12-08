//! `reclaim_tables_recorded.json` supplies the expected rows of both reclaim tables, in the script's order.

use std::sync::LazyLock;

use super::*;
use crate::quint_check::case_tests::{array, pairs, text, texts};
use crate::quint_check::recorded_tests;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("reclaim_tables_recorded.json");

static SCRIPT_BLOB: LazyLock<String> =
    LazyLock::new(|| blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py")));

type Row = (String, String, Vec<String>, Vec<(String, String)>);

fn recorded(member: &str, recipe_at: usize) -> Vec<Row> {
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
            let (recipe, other) = if recipe_at == 0 {
                (first, second)
            } else {
                (second, first)
            };
            let (recipe, other) = (texts(recipe), text(other).to_owned());
            (text(name).to_owned(), other, recipe, pairs(mutations))
        })
        .collect()
}

static RUNS_RECORDED: LazyLock<Vec<Row>> = LazyLock::new(|| recorded("runs", 0));
static MUTANTS_RECORDED: LazyLock<Vec<Row>> = LazyLock::new(|| recorded("mutants", 1));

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
    assert_eq!(ours, recorded, "{table}");
}

#[test]
fn both_tables_build_without_a_stop_and_hold_54_runs_and_65_mutants() {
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
fn no_name_stands_twice_in_one_table_or_in_both() {
    let mut all = names(&RUNS_RECORDED);
    all.extend(names(&MUTANTS_RECORDED));
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), count);
    assert_eq!(count, 54 + 65);
}

#[test]
fn the_tables_hold_each_form_of_row_the_script_writes() {
    let constant = |edit: &(String, String)| edit.0.starts_with("pure val ");
    let runs = runs();
    let bare = runs.iter().filter(|row| row.3.is_empty()).count();
    assert_eq!(bare, 33);
    assert!(runs.iter().all(|row| row.3.iter().all(constant)));
    let widest = runs.iter().map(|row| row.3.len()).max();
    assert_eq!(widest, Some(4));
    let mutants = mutants();
    let sizes = [1, 2, 3, 4].map(|n| mutants.iter().filter(|row| row.3.len() == n).count());
    assert_eq!(sizes, [41, 17, 5, 2]);
    let mixed = mutants
        .iter()
        .filter(|row| row.3.iter().any(constant) && !row.3.iter().all(constant))
        .count();
    assert_eq!(mixed, 22);
}

#[test]
fn each_cut_row_ends_its_recipe_at_the_first_position_of_its_action() {
    let recipe = |name: &str| {
        let row = RECLAIM_MUTANTS.iter().find(|row| row.0 == name).unwrap();
        row.2.clone()
    };
    let reused = recipe("reclaim-key-reused-across-attaches");
    let before = REATTACHED.iter().position(|a| a == "takeoverPreempt(4)");
    assert_eq!(reused[..reused.len() - 1], REATTACHED[..before.unwrap()]);
    let own = recipe("reclaim-restart-reads-ended-own-attach");
    let through = STALE_CAS.iter().position(|a| a == "endWrite(2)").unwrap();
    assert_eq!(own[..=through], STALE_CAS[..=through]);
    let epoch = recipe("reclaim-reattach-resumes-epoch");
    let reply = REATTACHED.iter().position(|a| a == "reply(4)").unwrap();
    assert_eq!(epoch, REATTACHED[..=reply]);
    assert_eq!(epoch.last().map(String::as_str), Some("reply(4)"));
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
    assert_eq!(handoff.map(|row| row.1), Some("RecordsBeforeDevice"));
}
