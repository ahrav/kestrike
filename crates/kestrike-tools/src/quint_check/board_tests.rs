//! Board cases against the rows recorded from the script. The document
//! holds the blob of `quint/board_check.py`, `ccff54aecb396e423ba15cb54db620395ae6a9ad`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{control, retired};
use super::*;

const DOCUMENT: &str = include_str!("board_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 20);
}

#[test]
fn the_recording_holds_in_a_tree_without_the_family_module_and_refuses_another_module_blob() {
    retired(DOCUMENT, FAMILY_NAME, 20);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}
