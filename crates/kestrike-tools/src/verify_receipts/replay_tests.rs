//! Each `<command>_replay_recorded.json` holds the exit status, both streams and the written files
//! of the frozen `scripts/verify-receipts.py` on the rows of one command, and for a row with a
//! `stated` difference the tool's result beside the script's. Each case replays the rows of a
//! command whose judgment stays in the verifier's own process, `gate`, `receipt` and `aggregate`
//! over a run with no artifact, through [`serve`], the call of the tool's command line, and each
//! command has a negative control on one refusing row. `admit` and `credit` start the census
//! from the tool's own image, so their rows replay through the built binary in the tools test
//! executable, beside the runner both replays share.
//!
//! The rows hold the script's rules as they stood when it was frozen. A change that departs from
//! one of those rules by intent removes the rows that rule decides in the same change and names
//! them with its reason.

use std::any::Any;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::serve;
use crate::paths::tests::Scratch;
use crate::{git, json, python};

#[path = "../../tests/verify_receipts_replay/runner.rs"]
mod runner;
use runner::{
    Seam, control, document, escaping, manifesting, planting, refusing, replayed, scanning,
};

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

const RECEIPT: &str = include_str!("receipt_replay_recorded.json");

#[test]
fn receipt_replays_its_recorded_rows() {
    assert_eq!(replayed(&Library, "receipt", &document(RECEIPT)), Ok(18));
}

#[test]
fn an_altered_receipt_verdict_fails_the_replay() {
    control(&Library, "receipt", RECEIPT, "receipt-report-list");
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

#[test]
fn the_runner_plants_no_member_through_a_symbolic_link() {
    planting(&Library, "gate", GATE);
}

#[test]
fn the_runner_writes_no_manifest_through_a_symbolic_link() {
    manifesting(&Library);
}

#[test]
fn the_runner_fails_where_it_cannot_list_the_crates_and_passes_a_checkout_without_them() {
    scanning(&Library);
}

#[test]
fn the_rows_replay_in_a_directory_whose_name_a_report_escapes() {
    escaping(&Library, "gate", GATE, 133);
    escaping(&Library, "receipt", RECEIPT, 18);
    escaping(&Library, "aggregate", AGGREGATE, 16);
}
