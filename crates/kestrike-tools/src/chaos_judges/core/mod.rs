//! The verdict forms, the row forms and the value readers build on every target. The bounded file
//! read, the evidence directory and the run record's readers open through `openat` and build on Linux.
//! The verdict rules read through an `Evidence`, and a judge's whole run with its optional receipt
//! opens the ledger and the receipt directory, so they build on Linux too.

#[cfg(target_os = "linux")]
pub mod evidence;
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod evidence_support;
pub mod forms;
#[cfg(target_os = "linux")]
pub mod judge;
#[cfg(target_os = "linux")]
pub mod listing;
#[cfg(target_os = "linux")]
pub mod read;
#[cfg(target_os = "linux")]
pub mod receipt;
#[cfg(target_os = "linux")]
pub mod record;
#[cfg(target_os = "linux")]
pub mod recorded;
pub mod rows;
pub mod values;
#[cfg(target_os = "linux")]
pub mod verdicts;

#[cfg(target_os = "linux")]
pub use evidence::Evidence;
pub use forms::{
    BROKEN, Code, EVIDENCE_BYTES, HELD, INCOMPLETE, INVALID, LEDGER_BYTES, NESTING, OUTCOMES,
    ParseError, SOURCE_BYTES, Verdict, WALL_CLOCK_KEYS, finite, identity, nesting, parse,
    row_digest, rule_digest, same, stamp, warn, without_wall_clock,
};
#[cfg(target_os = "linux")]
pub use judge::{Family, Section, judge, rows_of};
#[cfg(target_os = "linux")]
pub use listing::{Declared, Kinds, declaration, kinds};
#[cfg(target_os = "linux")]
pub use read::{ReadError, read_regular};
#[cfg(target_os = "linux")]
pub use receipt::{Judged, Refused, Start, receipt_directory, receipt_for};
#[cfg(target_os = "linux")]
pub use record::recorded_exit;
#[cfg(target_os = "linux")]
pub use recorded::recorded;
pub use rows::{distinct, minimum, scenario_counts, scenario_profiles};
pub use values::{count, counted};
#[cfg(target_os = "linux")]
pub use verdicts::{SWEEP_FLAGS, held_run, reached, trusted, validity, witnessed};
