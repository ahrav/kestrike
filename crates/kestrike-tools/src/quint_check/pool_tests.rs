//! `pool_recorded.json` records the expected cases, texts, commands and refusals from the pool family's
//! Python module, and the reach case names of three sample models.

use super::super::extent::tests::{cases_follow, refusals_follow, witnesses_follow};

const DOCUMENT: &str = include_str!("pool_recorded.json");

#[test]
fn the_pool_cases_texts_and_commands_follow_the_recorded_rows() {
    cases_follow("pool", DOCUMENT, 42, "11");
}

#[test]
fn the_pool_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("pool", DOCUMENT);
}

#[test]
fn the_pool_witnesses_of_made_models_are_the_recorded_names() {
    witnesses_follow("pool", DOCUMENT);
}
