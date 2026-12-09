//! The tests compare mempool cases with the rows recorded from the script. The document holds the blob
//! of `quint/mempool_check.py`, `5c7f565e0171bf4ac13dc55a23e33980c2b523dd`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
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
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}
