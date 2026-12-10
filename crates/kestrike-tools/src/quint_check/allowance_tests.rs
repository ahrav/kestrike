//! Allowance cases against the rows recorded from the script. The document
//! holds the blob of `quint/allowance_check.py`, `dd9a3540d0bef8e49551de2fcd8eaf997df8cbd0`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{checkout_quint, probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{control, retired};
use super::*;

const DOCUMENT: &str = include_str!("allowance_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 22);
}

#[test]
fn the_recording_holds_in_a_tree_without_the_family_module_and_refuses_another_module_blob() {
    retired(DOCUMENT, FAMILY_NAME, 22);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}

#[test]
fn a_setting_of_t_reaches_the_import_at_t_s_place_through_the_dispatch() {
    let mut f = forms::safety(FAMILY_NAME).unwrap().fields().clone();
    f.settings.insert("T".into(), "5".into());
    let texts = super::super::DISPATCH
        .inputs(&Case::try_from(f).unwrap(), &checkout_quint())
        .unwrap();
    assert_eq!(texts[1].0, "case.qnt");
    assert_eq!(
        texts[1].1.lines().nth(1),
        Some("  import allowance(BOUND = 8, T = 5).* from \"./allowance\"")
    );
}
