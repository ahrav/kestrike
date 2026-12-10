//! The tests compare escrow cases with the rows recorded from the script. The document holds the blob
//! of `quint/escrow_check.py`, `eeff5a6eef8d4d02218e66cb03224d4695a1bbff`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("escrow_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 43);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}

#[test]
fn the_constants_stand_in_order_and_a_volume_setting_replaces_its_default_in_place() {
    let ordinary = forms::safety(FAMILY_NAME).unwrap();
    let volume = cases(None).unwrap()[2].clone();
    assert_eq!(volume.fields().name, "escrow-safety-volume-315");
    for (case, wanted) in [(ordinary, "316"), (volume, "315")] {
        assert_eq!(
            super::super::DISPATCH.constants(&case).unwrap().entries(),
            [
                ("BOUND".to_string(), "12".to_string()),
                ("VOLUME".into(), wanted.into())
            ]
        );
    }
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
