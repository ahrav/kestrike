//! What the former's pending record states for a takeover on a made mark beside its writes: one reading of the ledger, and
//! what the stream's end shows of a write that was on its way at the preempt.

use serde::{Deserialize, Serialize};

use super::super::super::cell::boundary::preempt::Reading;
use super::super::super::cell::units::digest_formed;
use super::form::EXTENTS;
use super::records::{Pending, Terminals};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::storage::DeviceStatus;

/// One reading of the former's ledger: the length of the file and the SHA-256 of its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LedgerRead {
    bytes: u64,
    sha256: String,
}

impl From<Reading> for LedgerRead {
    fn from((bytes, sha256): Reading) -> Self {
        Self { bytes, sha256 }
    }
}

/// What the end of the former's stream shows of a write that was submitted ahead of the preempt and had no terminal at
/// it. A check tells the word and judges by none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum AtPreempt {
    /// A write ended with the status that a Preempt-and-Abort gives a command that it ends.
    Aborted,
    /// Fewer than [`EXTENTS`] writes of the stream landed or failed with a status that deposes nobody. As many were out
    /// at the answer that `pending` printed, so one of those got a conflict or no terminal. The device gives the holder
    /// no conflict ahead of the preempt, so that one was out at it.
    Outstanding,
    /// Neither. The stream can have ended in conflicts of writes that the former submitted behind the preempt.
    NotShown,
}

impl Pending {
    /// The ledger's reading, where the record states a whole one.
    pub(super) fn reading(&self) -> Option<Reading> {
        let read = self.ledger.as_ref()?.as_ref()?;
        digest_formed(&read.sha256).then(|| (read.bytes, read.sha256.clone()))
    }

    /// `at_preempt` reads the record of an ended stream. The caller holds the preempt to a start behind `pending`'s line.
    ///
    /// The count behind [`AtPreempt::Outstanding`] is one of the terminals since that line. The line's own record states
    /// no count, so the two records give no difference, and the closing one counts the whole stream. That count is no
    /// lower, so the word holds wherever it stands. A stream that refilled an extent four times or more ahead of the
    /// preempt never gets it.
    pub(super) fn at_preempt(&self) -> AtPreempt {
        let Some(ended) = self.ended.as_ref().filter(|_| self.together) else {
            return AtPreempt::NotShown;
        };
        let status = |terminal: &Terminals| DeviceStatus::from(terminal.status);
        let aborted =
            |terminal: &Terminals| status(terminal).generic_code() == Some(PREEMPT_ABORTED);
        let settled = (ended.terminals.iter()).filter(|terminal| !status(terminal).deposes());
        let settled = settled.fold(0_u64, |all, terminal| all.saturating_add(terminal.count));
        match (ended.terminals.iter().any(aborted), settled) {
            (true, _) => AtPreempt::Aborted,
            (false, settled) if settled < EXTENTS as u64 => AtPreempt::Outstanding,
            (false, _) => AtPreempt::NotShown,
        }
    }
}
