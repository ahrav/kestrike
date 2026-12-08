use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("escrow_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 43);
}

#[test]
fn the_checked_runs_are_the_first_four_rows_of_the_recipes_each_at_its_volume() {
    let generated = cases(None).unwrap();
    let runs: Vec<_> = generated
        .iter()
        .map(Case::fields)
        .filter(|f| f.name.starts_with("escrow-run-") && !f.name.ends_with("-reached"))
        .map(|f| {
            let volume = f.settings.entries()[1].clone();
            (f.name.clone(), f.recipe.clone(), volume)
        })
        .collect();
    let rows: Vec<_> = RECIPES[..4]
        .iter()
        .map(|&(name, recipe, volume)| {
            (
                format!("escrow-run-{}", name.replace('_', "-")),
                recipe.iter().map(|&a| a.to_string()).collect::<Vec<_>>(),
                ("VOLUME".to_string(), volume.to_string()),
            )
        })
        .collect();
    assert_eq!(runs, rows);
    assert_eq!(RESERVE_MUTANT.0, ["claim", "claim", "promise(1, 3)"]);
}
