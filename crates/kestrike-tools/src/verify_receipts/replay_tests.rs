//! Each `<command>_replay_recorded.json` holds the exit status, both streams and the written files
//! of the frozen `scripts/verify-receipts.py` on the rows of one command, and for a row with a
//! `stated` difference the tool's result beside the script's. Each case replays one command's
//! rows through [`serve`], the call of the tool's command line, and each command has a negative
//! control on one refusing row.
//!
//! The rows hold the script's rules as they stood when it was frozen. A change that departs from
//! one of those rules by intent removes the rows that rule decides in the same change and names
//! them with its reason.

use std::any::Any;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::serve;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

#[path = "../../tests/verify_receipts_replay/runner.rs"]
mod runner;
use runner::{Seam, control, document, refusing, replayed};

/// The library's seam: [`serve`] in this process, on a scratch directory of the temporary
/// directory.
struct Library;

impl Seam for Library {
    fn scratch(&self) -> (PathBuf, Box<dyn Any>) {
        let scratch = Scratch::new("replay");
        (scratch.0.clone(), Box::new(scratch))
    }

    fn run(
        &self,
        top: &Path,
        args: &[OsString],
        environ: &[(OsString, OsString)],
    ) -> (u8, Vec<u8>, Vec<u8>) {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let code = serve(top, args, &environ.to_vec(), &mut stdout, &mut stderr);
        (code, stdout, stderr)
    }
}

const GATE: &str = include_str!("gate_replay_recorded.json");

#[test]
fn gate_replays_its_recorded_rows() {
    assert_eq!(replayed(&Library, "gate", &document(GATE)), Ok(133));
}

#[test]
fn an_altered_gate_verdict_fails_the_replay() {
    control(&Library, "gate", GATE, "empty-event");
}

/// `selected` is the document of the two lane commands with the rows of `word` alone: the rows
/// the header lists under `word`, and each row whose first argument is `word`.
fn selected(recorded: &str, word: &str) -> Value {
    let Value::Object(mut document) = document(recorded) else {
        panic!("a recorded file holds an object");
    };
    let Some(Value::Array(rows)) = document.remove("rows") else {
        panic!("a recorded file holds its rows");
    };
    let first = Value::String(word.into());
    let rows = rows
        .into_iter()
        .filter(|row| matches!(row, Value::Object(row) if matches!(row.get("args"), Some(Value::Array(args)) if args.first() == Some(&first))))
        .collect();
    document.insert("rows", Value::Array(rows));
    let Some(Value::Object(header)) = document.get_mut("recorded") else {
        panic!("a recorded file holds its header");
    };
    let listed = match header.remove("rows") {
        Some(Value::Object(mut listed)) => listed.remove(word),
        _ => None,
    };
    header.insert("rows", listed.unwrap_or(Value::Null));
    Value::Object(document)
}

const LANES: &str = include_str!("lanes_replay_recorded.json");

#[test]
fn receipt_replays_its_recorded_rows() {
    assert_eq!(
        replayed(&Library, "lanes", &selected(LANES, "receipt")),
        Ok(18)
    );
}

#[test]
fn an_altered_receipt_verdict_fails_the_replay() {
    let receipts = json::line(&selected(LANES, "receipt"));
    control(&Library, "lanes", &receipts, "receipt-report-list");
}

#[test]
fn credit_replays_its_recorded_rows() {
    assert_eq!(
        replayed(&Library, "lanes", &selected(LANES, "credit")),
        Ok(62)
    );
}

#[test]
fn an_altered_credit_verdict_fails_the_replay() {
    let credits = json::line(&selected(LANES, "credit"));
    control(&Library, "lanes", &credits, "import-stale-digest");
}

const ADMIT: &str = include_str!("admit_replay_recorded.json");

#[test]
fn admit_replays_its_recorded_rows() {
    assert_eq!(replayed(&Library, "admit", &document(ADMIT)), Ok(50));
}

#[test]
fn an_altered_admit_verdict_fails_the_replay() {
    control(&Library, "admit", ADMIT, "base-changed-unnamed");
}

const AGGREGATE: &str = include_str!("aggregate_replay_recorded.json");

#[test]
fn aggregate_replays_its_recorded_rows() {
    assert_eq!(
        replayed(&Library, "aggregate", &document(AGGREGATE)),
        Ok(16)
    );
}

#[test]
fn an_altered_aggregate_verdict_fails_the_replay() {
    control(&Library, "aggregate", AGGREGATE, "empty-pull_request");
}

#[test]
fn the_runner_refuses_a_document_it_cannot_vouch_for_before_it_runs_a_row() {
    refusing(&Library, "gate", GATE);
}
