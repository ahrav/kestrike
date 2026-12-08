//! These tests check the handoff values and builders against recorded rows, all four tables in order, and all 72
//! cases field by field.

use std::sync::LazyLock;

use super::*;
use crate::json::{Integer, Value};
use crate::quint_check::case_tests::{array, fields, object, text};
use crate::quint_check::recorded_tests;
use crate::quint_check::{Case, Refusal};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("handoff_recorded.json");

static SCRIPT_BLOB: LazyLock<String> =
    LazyLock::new(|| blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py")));

fn member(name: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, &SCRIPT_BLOB, name).unwrap()
}

fn word(text: &str) -> Value {
    Value::String(text.into())
}

fn list(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| word(item)).collect())
}

fn edits(pairs: &[(String, String)]) -> Value {
    let pair = |(old, new): &(String, String)| Value::Array(vec![word(old), word(new)]);
    Value::Array(pairs.iter().map(pair).collect())
}

fn replacement((old, new): Replacement) -> Value {
    Value::Array(vec![word(old), word(new)])
}

fn number(n: usize) -> Value {
    Value::Integer(Integer::from(n))
}

fn named(name: &str, value: Value) -> Value {
    Value::Array(vec![word(name), value])
}

fn compare(ours: &[Value], recorded: &[Value]) {
    let name = |row: &Value| crate::python::repr(&array(row)[0]);
    let names = |rows: &[Value]| rows.iter().map(name).collect::<Vec<_>>();
    assert_eq!(names(ours), names(recorded), "names in order");
    for (ours, recorded) in ours.iter().zip(recorded) {
        assert_eq!(ours, recorded, "{}", name(ours));
    }
}

#[test]
fn the_handoff_values_and_builders_equal_their_rows() {
    let recipe = |name: &str, recipe: &[String]| named(name, list(recipe));
    let ours = [
        named("HANDOFF_INIT", word(HANDOFF_INIT)),
        recipe("ISSUED", &ISSUED),
        recipe("TRANSFERRED", &TRANSFERRED),
        recipe("HANDOFF_FB", &HANDOFF_FB),
        recipe("UNKNOWN_UNCOMMITTED", &UNKNOWN_UNCOMMITTED),
        recipe("REFUSED", &REFUSED),
        recipe("RACE", &RACE),
        recipe("STALE_TAKEOVER", &STALE_TAKEOVER),
        recipe("LAST_ATTEMPT", &LAST_ATTEMPT),
        named("TAKEOVER_BUMPS", replacement(TAKEOVER_BUMPS)),
        recipe("PENDING_REQUEST", &PENDING_REQUEST),
        recipe("TARGET_ENDED", &TARGET_ENDED),
        named("ON_READ", replacement(ON_READ)),
        recipe("TARGET_ON_READ", &TARGET_ON_READ),
        named("TRANSFER_APPLIED", word(TRANSFER_APPLIED)),
    ];
    compare(&ours, &member("values"));
    assert_eq!(HANDOFF_INIT, RECLAIM_INIT);

    let rows = member("builders");
    assert_eq!(rows.len(), 4);
    for row in &rows {
        let [name, argument, value] = array(row) else {
            panic!("a builder row is its name, its argument and its value: {row:?}")
        };
        let p: u64 = crate::python::repr(argument).parse().unwrap();
        let built = match text(name) {
            "target" => target(p),
            "own_restart" => own_restart(p),
            other => panic!("no builder {other}"),
        };
        assert_eq!(list(&built), *value, "{row:?}");
    }
}

#[test]
fn the_four_handoff_tables_equal_their_rows_in_order_part_by_part() {
    let runs: Vec<Value> = HANDOFF_RUNS
        .iter()
        .map(|(name, recipe, end, mutations)| {
            named(
                name,
                Value::Array(vec![list(recipe), word(end), edits(mutations)]),
            )
        })
        .collect();
    compare(&runs, &member("runs"));
    let mutants: Vec<Value> = HANDOFF_MUTANTS
        .iter()
        .map(|(name, invariant, recipe, mutations)| {
            named(
                name,
                Value::Array(vec![word(invariant), list(recipe), edits(mutations)]),
            )
        })
        .collect();
    compare(&mutants, &member("mutants"));
    let roots: Vec<Value> = HANDOFF_ROOTS
        .iter()
        .map(|(name, prefix, turns, mutations)| {
            named(
                name,
                Value::Array(vec![list(prefix), number(*turns), edits(mutations)]),
            )
        })
        .collect();
    compare(&roots, &member("roots"));
    let reaches: Vec<Value> = HANDOFF_REACHES
        .iter()
        .map(|&(root, witness)| named(root, word(witness)))
        .collect();
    assert_eq!(reaches, member("reaches"));
    let quiet = HANDOFF_RUNS.iter().filter(|run| run.3.is_empty()).count();
    assert_eq!(
        (HANDOFF_RUNS.len(), quiet, HANDOFF_MUTANTS.len()),
        (19, 13, 19)
    );
    assert_eq!((HANDOFF_ROOTS.len(), HANDOFF_REACHES.len()), (5, 8));
}

fn handoff() -> Result<Vec<Case>, Refusal> {
    handoff_cases(
        &*HANDOFF_ROOTS,
        &HANDOFF_REACHES,
        &*HANDOFF_RUNS,
        &*HANDOFF_MUTANTS,
        &*RECLAIM_MUTANTS,
        &MUTANTS,
    )
}

fn names(cases: &[Case]) -> Vec<&str> {
    cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect()
}

#[test]
fn the_72_handoff_cases_equal_their_rows_with_every_field() {
    let recorded: Vec<Case> = member("cases")
        .iter()
        .map(|row| {
            assert_eq!(object(row).len(), 16, "{row:?}");
            Case::try_from(fields(row)).unwrap()
        })
        .collect();
    let cases = handoff().unwrap();
    assert_eq!(names(&cases), names(&recorded), "names in order");
    for (ours, recorded) in cases.iter().zip(&recorded) {
        assert_eq!(ours.fields(), recorded.fields(), "{}", ours.fields().name);
    }
    let roots = HANDOFF_ROOTS
        .iter()
        .map(|root| format!("tenure-handoff-{}", root.0));
    let reaches = HANDOFF_REACHES
        .iter()
        .map(|(_, witness)| format!("tenure-handoff-reach-{witness}"));
    let runs = HANDOFF_RUNS
        .iter()
        .flat_map(|run| ["", "-reached"].map(|end| format!("tenure-run-{}{end}", run.0)));
    let control = ["tenure-run-handoffTargetAttachEndsBeforeCommit-skips-own-attach".to_owned()];
    let mutants = HANDOFF_MUTANTS
        .iter()
        .map(|mutant| format!("tenure-mutant-{}", mutant.0));
    let last = ["tenure-mutant-handoff-target-serves-on-read".to_owned()];
    let groups: [Vec<String>; 6] = [
        roots.collect(),
        reaches.collect(),
        runs.collect(),
        control.into(),
        mutants.collect(),
        last.into(),
    ];
    assert_eq!(groups.each_ref().map(Vec::len), [5, 8, 38, 1, 19, 1]);
    assert_eq!(names(&cases), groups.concat());
    assert!(
        cases
            .iter()
            .all(|case| case.fields().extra.starts_with(HANDOFF_INIT))
    );
}

#[test]
fn a_missing_named_row_or_an_overflowing_bound_is_refused_with_no_case() {
    let refusal = |roots: &[HandoffRoot],
                   reaches: &[(&str, &str)],
                   runs: &[HandoffRun],
                   reclaim: &[ReclaimMutant],
                   model: &[ModelMutant]| {
        handoff_cases(roots, reaches, runs, &*HANDOFF_MUTANTS, reclaim, model)
            .unwrap_err()
            .to_string()
    };
    let (roots, runs) = (&*HANDOFF_ROOTS, &*HANDOFF_RUNS);
    let (reclaim, model) = (&*RECLAIM_MUTANTS, &MUTANTS[..]);
    let reach = [
        ("issued", "witnessHandoffFb"),
        ("absent", "witnessTargetCommands"),
    ];
    assert_eq!(
        refusal(roots, &reach, runs, reclaim, model),
        "tenure-handoff-reach-witnessTargetCommands: the handoff roots hold no row absent"
    );
    let ended = "handoffTargetAttachEndsBeforeCommit";
    let without: Vec<HandoffRun> = runs.iter().filter(|run| run.0 != ended).cloned().collect();
    let control = "tenure-run-handoffTargetAttachEndsBeforeCommit-skips-own-attach";
    assert_eq!(
        refusal(roots, &HANDOFF_REACHES, &without, reclaim, model),
        format!("{control}: the handoff runs hold no row {ended}")
    );
    let reads = "reclaim-restart-reads-ended-own-attach";
    let reclaim_without: Vec<ReclaimMutant> = reclaim
        .iter()
        .filter(|mutant| mutant.0 != reads)
        .cloned()
        .collect();
    assert_eq!(
        refusal(roots, &HANDOFF_REACHES, runs, &reclaim_without, model),
        format!("{control}: the reclaim mutants hold no row {reads}")
    );
    let on_read = "target-activates-on-read";
    let model_without: Vec<ModelMutant> = model
        .iter()
        .filter(|mutant| mutant.name() != on_read)
        .copied()
        .collect();
    assert_eq!(
        refusal(roots, &HANDOFF_REACHES, runs, reclaim, &model_without),
        format!(
            "tenure-mutant-handoff-target-serves-on-read: the model mutants hold no row {on_read}"
        )
    );
    let mut wide = roots.to_vec();
    wide[0].2 = usize::MAX;
    assert_eq!(
        refusal(&wide, &HANDOFF_REACHES, runs, reclaim, model),
        "tenure-handoff-serving: its bound overflows"
    );
    let all = handoff_cases(
        roots,
        &HANDOFF_REACHES,
        runs,
        &*HANDOFF_MUTANTS,
        reclaim,
        model,
    );
    assert_eq!(all.unwrap().len(), 72);
}
