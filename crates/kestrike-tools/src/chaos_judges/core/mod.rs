//! The judges' shared core: the verdict forms, available on every target, and the bounded file read,
//! which opens through `openat` and builds on Linux.

pub mod forms;
#[cfg(target_os = "linux")]
pub mod read;

pub use forms::{
    BROKEN, Code, EVIDENCE_BYTES, HELD, INCOMPLETE, INVALID, LEDGER_BYTES, NESTING, OUTCOMES,
    ParseError, SOURCE_BYTES, Verdict, WALL_CLOCK_KEYS, finite, identity, nesting, parse,
    row_digest, rule_digest, same, stamp, warn, without_wall_clock,
};
#[cfg(target_os = "linux")]
pub use read::{ReadError, read_regular};
