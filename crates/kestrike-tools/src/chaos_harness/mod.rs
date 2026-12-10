//! The chaos harness drives `campaign` through one run of a scenario and probes the credential fences
//! of the chaos contract.
//!
//! [`reach`] is the fence probe. A run reads its ledger rows and settings through [`settings`]. It
//! accounts for processes under its delegated cgroup root through [`cgroup`] and reads the worker's
//! listing through [`listing`]. [`stopper`] stops a campaign command at the run's deadline or at a
//! stop signal, and [`sweep`] runs the campaign commands of one run in order and writes their
//! evidence copies. [`judging`] starts each row's judge on the run's evidence and keeps the receipts
//! it accepts, and [`run`] is one run's entry and its run record.

pub mod cgroup;
pub mod files;
pub mod judging;
pub mod listing;
pub mod reach;
pub mod run;
pub mod settings;
pub mod stopper;
pub mod sweep;

pub use cgroup::{LOCK_HELD, RESERVED_GROUPS, Root, on_cgroup2};
pub use files::{
    RunError, TAIL_BYTES, closed_at_start, create_new, open_at, open_regular, read_bounded,
    read_json, replace_file, sha256, text_of, write_new,
};
pub use judging::{
    JUDGE_WAIT, Judges, Note, Places, RECEIPT_BYTES, evidence_digests, receipt_accepted, result,
};
pub use listing::{Line, parse_listing, swept};
pub use run::{ENVIRONMENT, Start, run_scenario};
pub use settings::{Judge, Judged, Settings};
pub use stopper::{POLL, STOP_WAIT, Stopper};
pub use sweep::{
    CHECKPOINT_BYTES, Fault, LINE_BYTES, OUTPUT_BYTES, Plan, Sweep, Swept, copy_line,
    copy_suspects, stage,
};

#[cfg(test)]
#[path = "support_tests.rs"]
pub(crate) mod tests;
