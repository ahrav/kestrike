//! The checks of a plant run, before any worktree: the command line, the Git environment, the checkout,
//! the plant store under `verification/plants/`, the score's directory `target/plants/`, the checkout's
//! `Cargo.lock`, the `campaign` binary and the work directory.
//!
//! [`prepare`] takes the arguments, the environment and the invoking directory as values, reads this
//! process's SIGCHLD disposition before its first Git call, and returns the
//! checked inputs, the help, the argument reader's refusal, the first refusal of the run's input in a
//! fixed order, or a failure outside a plant: the checks are judged in turn and the first that fails is
//! returned. It makes the work directory last,
//! and with `--work` its missing ancestors just before it; a refusal of the work directory itself can
//! leave those ancestors, and every earlier refusal leaves no path.
//!
//! A plant is a patch, `plant.patch`, and its record, `plant.json`. The record holds the `row` (a
//! fixed defect's row in the table of fixed defects, or the next free row), the `fix` (`pull_request`
//! and `commit`: the fix that removed the defect, or the pull request that added the plant and the
//! commit its branch was cut from), the `files` the patch changes, a sentence of what the patch
//! `restores` (the fixed defect, or the condition of the head that the patch removes or narrows),
//! the `proof` (a test that passes at the head and fails on the plant), the `expected` profiles a
//! run sweeps for the plant, and the `miss_cause` (null, or the cause of a miss with its evidence).
//! A plant is named by its store directory, equal to its record's `id`, and is the bytes the head
//! commit holds at its two paths as regular files of mode 100644. [`git`] is the Git call of every
//! check of the checkout and the store.
//!
//! From what a run's children print and write, the module also gives each plant's result with its reason
//! and the score: [`judge_rerun`] judges a proof rerun, [`archive_pins`] reads an archive's pins,
//! [`first_object`] and [`last_object`] read a command's JSON line, [`judge`] judges a plant after its
//! sweeps with what `campaign confirm` and each seed check printed, and [`score`] composes the score, its
//! bytes, its lines and the exit code. These functions read the three files a judgment reads
//! (`suspects.jsonl`, `confirm.err` and a profile's manifest) and take every other input as a value;
//! each child a judgment needs, it asks of its caller.
//!
//! [`Run`] runs the checked plants: the run's worktrees, the proof reruns in the proof's worktree with
//! the head's staged helper as their judge, the planted commits, the archives, the sweeps and the
//! children a judgment asks for. [`publish`] makes the score's directory where it is absent and writes
//! the score's bytes through a staging file, [`publish_with`] writes another tool's file through a
//! staging file in an existing directory, [`publish_staged`] a file with the staging name's suffix, its
//! mode, its time and a
//! gate for its rename, and [`conclude`] writes the score and prints its lines.
//!
//! [`judge_lane`] is the lane's judgment of a finished run: it holds the score against the checkout,
//! the store and the record each proof rerun's helper wrote, which the score names in `proof_logs`.
//!
//! [`target_roots`] prints the in-tree root paths Cargo reports for one crate's test targets. The
//! lane's selection rule walks a plant's proof from the root of the target its record names.

mod campaign;
mod child;
mod ending;
mod entry;
pub(crate) mod files;
pub mod git;
mod judge;
mod judgment;
mod lock;
mod options;
mod output;
mod prepare;
mod proof;
mod proof_log;
mod publish;
mod record;
mod removal;
mod rerun;
mod roots;
mod run;
pub mod score;
mod seed;
mod status;
mod stop;
mod store;
mod suspects;
mod sweeps;
pub(crate) mod values;
mod verdict;
mod work;

pub use child::{Logged, logged};
pub use ending::{Halt, Stopped};
pub use entry::{Entry, Finished};
pub use judge::judge_lane;
pub use judgment::{Ask, Sweep, judge};
pub use options::{FLOOR, Options};
pub use output::{Pins, archive_pins, first_object, last_object};
pub use prepare::{Inputs, Outcome, prepare};
pub(crate) use publish::UNANNOUNCED;
pub use publish::{
    Creation, Gate, PublishError, Staging, THREAD_STATUS, conclude, publish, publish_staged,
    publish_with, umask,
};
pub use record::{FIELDS, Plant, RECORD_BOUND};
pub(crate) use removal::remove;
pub use rerun::{HelperVerdict, Rerun, judge_rerun};
pub use roots::target_roots;
pub(crate) use run::progress;
pub(crate) use run::said;
pub(crate) use run::stands;
pub use run::{Progress, Remained, Run};
pub use seed::Manifest;
pub use status::{Runs, profile_runs};
pub use store::STORE;
pub use suspects::Suspect;
pub use verdict::{Kind, NoVerdict, Verdict};

#[cfg(test)]
#[path = "../plants_tests.rs"]
mod tests;
