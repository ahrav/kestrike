//! The record of a cleared checkpoint: the refusal and the cause of a warm load whose checkpoint the cold
//! fallback clears, and the tenure `(g, owner, E)` that clears it, under the name [`DROP_RECORD_NAME`] of an
//! owner's state directory. [`OwnerLock::keep_drop`] writes no file and answers `Ok`, and
//! [`OwnerLock::kept_status`] reads none and returns the status of no attempt.

use std::io;

use super::lock::OwnerLock;
use crate::failover::report::{FellBack, RecoveryStatus};
use crate::failover::retire::Target;

/// The record's name in the state directory.
pub const DROP_RECORD_NAME: &str = "checkpoint-drop";

/// One record of a cleared checkpoint: the refusal and the cause of the warm load, and the tenure
/// `(g, owner, E)` whose fallback clears the checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropRecord {
    pub fell_back: FellBack,
    pub tenure: Target,
}

impl OwnerLock {
    /// Answers `Ok` and writes nothing of `record`.
    ///
    /// # Errors
    ///
    /// None.
    pub fn keep_drop(&self, record: &DropRecord) -> io::Result<()> {
        let _ = record;
        Ok(())
    }

    /// The status of no attempt, and no line.
    pub fn kept_status(&self) -> (RecoveryStatus, Option<String>) {
        (RecoveryStatus::NO_ATTEMPT, None)
    }
}
