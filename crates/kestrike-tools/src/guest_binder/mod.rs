//! A guest binder run's console: [`console_entries`] finds each line's report and its [`Kind`],
//! [`ordered`] checks the order of the binder's witnesses, and [`namespace_gaps`] checks the namespace
//! witnesses against the ids [`namespace_ids`] reads from the inventory's parsed `qemu` entry and
//! against their place behind `released`. [`check`](fn@check) validates [`Args`] and starts `<qemu> --version`,
//! and a [`Run`] hashes the inputs, makes its directory and its backing and writes `guest.json`.
//!
//! The finished-console readers compute from their arguments, count Unicode scalar values and
//! split words with [`crate::text::words`]. [`decode_console`] counts normalized code points across reads. [`log_console`] delivers the
//! text within the character budget after each part's flush.
//! [`Supervision`] owns QEMU's session and judges the flushed console within the run's deadlines.

mod check;
mod command;
mod console;
mod decoding;
mod inputs;
mod inventory;
mod log;
mod outcome;
mod record;
mod run;
mod supervise;
mod witnesses;

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod console_tests;
#[cfg(test)]
mod decoding_tests;
#[cfg(test)]
mod record_recorded_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod supervise_tests;

pub use check::{Checked, VERSION_LIMIT, check, sha256};
pub use command::{INTERRUPT, entry};
pub use console::{
    CONSOLE_BYTES, CONSOLE_LINES, EXIT_CODE, Kind, LINE_CHARS, PASSING, PREFIX, REPORT_BOUND,
    console_entries, console_exit, console_lines, console_ready, console_reports, console_summary,
    exit_code, exit_value, kind, line_report, over_lines, overflowed, passing_summary, ready_facts,
    summary_line,
};
pub use decoding::decode_console;
pub use inputs::{Accel, Args, BOUNDS, INSTANCE, MODEL, PCI, TEST, VOLUME, guest_argv};
pub use inventory::{Fault, namespace_ids};
pub use log::log_console;
pub use outcome::{Ended, OUTCOMES, Outcome, RunFault, Stop};
pub use record::{Input, Record};
pub use run::{Environment, Finished, Run, remove_tree, wall_seconds};
pub use supervise::Supervision;
pub use witnesses::{REPORTS, namespace_gaps, ordered};
