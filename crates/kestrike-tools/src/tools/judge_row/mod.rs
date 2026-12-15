//! The tool `judge-row` judges one row of `verification/ledger.json`.
//!
//! ```sh
//! bash scripts/tool.sh judge-row ROW --lane workspace [--target TARGET] --test ID [--test ID]... \
//!     --receipt FILE [--mutant]
//! ```
//!
//! The modules hold the words of a command line, the reading of a row, the decision over what a
//! run of the row's tests captured, and the receipt. The decision gives exit 0 for a credited
//! run, 1 for a mismatch, 2 for a tool failure or a drifted toolchain and 3 for a run that
//! stopped ahead of a verdict. The tool starts no lane: [`run`] reads the words and the row and
//! refuses every lane word, `workspace` among them, with one line on standard error and exit 2,
//! and writes no receipt.
//!
//! Invariants: exit 0 rests on the `ok` line of every selected test under one summary of the
//! selected target with status 0, and a receipt's `key` holds no absolute path and no text the
//! tracker-reference rule fails.

pub const NAME: &str = "judge-row";

mod command;
mod decide;
mod ledger;
mod receipt;
#[cfg(test)]
mod tests;

pub use command::{Request, Selection, TARGETS, ending, judged, request, run};
pub use decide::{
    CREDITED, Capture, FAILURE, INCOMPLETE, LIMIT, MISMATCH, Verdict, decide, outcome, pinned,
};
pub use ledger::{Mutant, Row, row};
pub use receipt::{Key, Run, detail, rendered};
