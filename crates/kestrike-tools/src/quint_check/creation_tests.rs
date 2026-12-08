//! The tests compare creation cases with the rows of `creation_recorded.json`.

use super::super::DISPATCH;
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("creation_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 39);
}

#[test]
fn the_replay_gets_its_argv_and_the_dispatch_refuses_its_inputs() {
    let generated = cases(None).unwrap();
    let replay = generated
        .iter()
        .find(|c| c.fields().command == Command::Replay)
        .unwrap();
    assert_eq!(replay.fields().name, "creation-replay");
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    assert_eq!(
        DISPATCH.inputs(replay, &source).unwrap_err().to_string(),
        "creation-replay: the creation replay requires committed traces"
    );
    let argv = (FAMILY.argv)(replay, "quint".as_ref(), &source, None, None).unwrap();
    let wanted = [
        "cargo",
        "test",
        "-p",
        "kestrike",
        "--lib",
        "--",
        "--ignored",
        "--exact",
        "failover::reconcile_tests::creation_replay::generated_creation_traces_replay",
        "--nocapture",
    ];
    assert_eq!(argv, wanted);
}

#[test]
fn a_row_the_tables_lack_refuses() {
    assert_eq!(
        row(&witnesses(), "Absent").unwrap_err().to_string(),
        "creation: no row is named Absent"
    );
}
