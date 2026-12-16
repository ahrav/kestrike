//! The tool `judge-row` judges one row of a verification statement ledger, which its command
//! line names by the ledger's path in the tree, on a scratch copy of the committed tree.
//!
//! ```sh
//! bash scripts/tool.sh judge-row ROW --ledger PATH --lane workspace [--target TARGET] \
//!     --test ID [--test ID]... --receipt FILE [--mutant]
//! ```
//!
//! A run reads the row from the named ledger of `HEAD` and copies that commit as a detached
//! worktree into a new directory outside the tree. It goes on only where the tree holds the files
//! the launcher builds the judge from as the copy holds them. It takes the digests of its inputs
//! in the copy, applies the row's mutant there under `--mutant`, refuses a Cargo configuration
//! outside the copy, probes the toolchain, runs the row's tests in the copy with a build
//! directory beside it, decides from the selected tests' result lines, removes the copy and
//! writes one receipt. It exits 0 for a credited run, 1 for a mismatch, 2 for a tool failure or a
//! drifted toolchain and 3 for a run that stopped ahead of a verdict. A refusal ahead of the
//! decision is one line on standard error and exit 2, and leaves no receipt. The copy and the run
//! need Linux.
//!
//! Invariants: the tool writes inside its scratch directory and at the receipt's path alone, and
//! that path names no tracked file, so a run leaves the tree, its index and its worktree list as
//! it found them; a credit rests on the `ok` line of every selected test under one summary of the
//! selected target with status 0; and a receipt's `key` holds no absolute path and no text the
//! tracker-reference rule fails.

pub const NAME: &str = "judge-row";

mod command;
#[cfg(target_os = "linux")]
mod copy;
mod decide;
#[cfg(target_os = "linux")]
mod lane;
mod ledger;
mod receipt;
#[cfg(target_os = "linux")]
mod steps;
#[cfg(test)]
mod tests;

pub use command::{Request, Selection, TARGETS, caught, ending, request, run};
pub use decide::{Capture, Ended, LIMIT, Outcome, Verdict, decide, pinned};
pub use ledger::{Mutant, Row, row};
pub use receipt::{Key, Run, detail, rendered};
