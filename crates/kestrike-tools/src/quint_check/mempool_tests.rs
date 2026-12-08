//! Mempool cases against the rows recorded from the script.

use super::super::forms_tests::probe_unbound_family;
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("mempool_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 26);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_family(FAMILY_NAME, DOCUMENT);
}
