//! The judges' verdict and row forms build on every target. The bounded file read and the evidence
//! directory open files relative to a held directory through `openat`. The run record's readers, the
//! listing's kinds and the agreement of a run's records use `Evidence`. The `read`, `evidence`,
//! `record`, `listing` and `recorded` modules build on Linux.

#[cfg(target_os = "linux")]
pub mod evidence;
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod evidence_support;
pub mod forms;
#[cfg(target_os = "linux")]
pub mod listing;
#[cfg(target_os = "linux")]
pub mod read;
#[cfg(target_os = "linux")]
pub mod record;
#[cfg(target_os = "linux")]
pub mod recorded;
pub mod rows;
pub mod values;

#[cfg(target_os = "linux")]
pub use evidence::Evidence;
pub use forms::{
    BROKEN, Code, EVIDENCE_BYTES, HELD, INCOMPLETE, INVALID, LEDGER_BYTES, NESTING, OUTCOMES,
    ParseError, SOURCE_BYTES, Verdict, WALL_CLOCK_KEYS, finite, identity, nesting, parse,
    row_digest, rule_digest, same, stamp, warn, without_wall_clock,
};
#[cfg(target_os = "linux")]
pub use listing::{Declared, Kinds, declaration, kinds};
#[cfg(target_os = "linux")]
pub use read::{ReadError, read_regular};
#[cfg(target_os = "linux")]
pub use record::recorded_exit;
#[cfg(target_os = "linux")]
pub use recorded::recorded;
pub use rows::{distinct, minimum, scenario_counts, scenario_profiles};
pub use values::{count, counted};
