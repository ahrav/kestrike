//! A guest binder run's console: [`console_entries`] finds each line's report and its [`Kind`],
//! [`ordered`] checks the order of the binder's witnesses, and [`namespace_gaps`] identifies missing
//! namespace witnesses, whose ids [`namespace_ids`] reads from the inventory's parsed `qemu` entry.
//!
//! Each function computes its value from its arguments alone. Character counts are counts of code
//! points, and words split where [`crate::text::words`] splits them.

mod console;
mod inventory;
mod witnesses;

#[cfg(test)]
mod console_tests;
#[cfg(test)]
mod recorded_tests;

pub use console::{
    CONSOLE_BYTES, EXIT_CODE, Kind, LINE_CHARS, PASSING, PREFIX, REPORT_BOUND, console_entries,
    console_exit, console_lines, console_ready, console_reports, console_summary, exit_code, kind,
    overflowed, passing_summary, summary_line,
};
pub use inventory::{Fault, namespace_ids};
pub use witnesses::{REPORTS, namespace_gaps, ordered};
