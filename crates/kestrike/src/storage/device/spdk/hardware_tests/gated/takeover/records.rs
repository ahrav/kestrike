//! The records of the recording disk: a command's ask, and the disk's answer to each. Every record is one line of
//! JSON that states the format, run, cycle and start it belongs to.

use serde::{Deserialize, Serialize};

use super::block::Differs;
use crate::storage::{Classification, DeviceStatus};

/// The kind of the ask's name: `cell-takeover-ask.<ordinal>`.
pub(super) const ASK: &str = "takeover-ask";

/// What a command asks of the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Act {
    /// Keep one `pending` write submitted for each named extent.
    Pending,
    /// State the reservation commands and the Reports so far.
    Fence,
    /// End the stream, write a `verified` block over each named extent and read it back.
    Overwrite,
    /// Read each named extent again.
    Readback,
}

impl Act {
    /// The kind of the record that answers the act: `cell-<kind>.<ordinal>`.
    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Fence => "fence",
            Self::Overwrite => "overwrite",
            Self::Readback => "readback",
        }
    }
}

/// Whose record a line is: the start and its tenure's session, and the number of the ask. An answer repeats the
/// ask's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Of {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) ordinal: u64,
    pub(super) session: u64,
    pub(super) ask: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ask {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) act: Act,
}

/// A device status as the driver gave it, raw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Raw {
    Nvme(u16),
    Kernel(i32),
}

impl From<DeviceStatus> for Raw {
    fn from(status: DeviceStatus) -> Self {
        match status {
            DeviceStatus::Nvme(raw) => Self::Nvme(raw),
            DeviceStatus::Kernel(result) => Self::Kernel(result),
        }
    }
}

impl Raw {
    /// Whether a command that moves no byte succeeded with this status. Only an NVMe driver takes a reservation
    /// command, and its status is the same for each length.
    pub(super) fn granted(self) -> bool {
        let status = match self {
            Self::Nvme(raw) => DeviceStatus::Nvme(raw),
            Self::Kernel(result) => DeviceStatus::Kernel(result),
        };
        status.classify(0) == Classification::Success
    }
}

/// How many of the stream's writes ended with one status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Terminals {
    pub(super) status: Raw,
    pub(super) count: u64,
}

/// The stream of the former's writes: the extents as `[start, end)` in bytes of the device, and the first
/// sequence number. `ended` is null while the stream may still submit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Pending {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) extents: Vec<[u64; 2]>,
    pub(super) first: u64,
    pub(super) ended: Option<Ended>,
}

/// What the stream left: `outstanding` counts the writes whose terminal the disk did not take. The driver's stop
/// ended them, and each may have landed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ended {
    pub(super) submitted: u64,
    pub(super) terminals: Vec<Terminals>,
    pub(super) outstanding: u64,
}

/// The verified blocks and what each read back as. `at_us` is `CLOCK_MONOTONIC` behind the last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Overwrite {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) at_us: u64,
    pub(super) extents: Vec<Written>,
}

/// One verified block, by its sequence number and its digest, with the status of its write and its read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Written {
    pub(super) sequence: u64,
    pub(super) sha256: String,
    pub(super) write: Option<Raw>,
    #[serde(flatten)]
    pub(super) read: Reread,
}

/// The later read of each named extent against the block the overwrite left there. `waited_us` is the time from the
/// overwrite's `at_us` to the first of these reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Readback {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) waited_us: u64,
    pub(super) extents: Vec<Reread>,
}

/// One read of a named extent. `read` is null where the write ahead of it failed. `equal` is true only where every
/// command on the extent succeeded and every byte is the verified block's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Reread {
    pub(super) range: [u64; 2],
    pub(super) read: Option<Raw>,
    pub(super) equal: bool,
    pub(super) differs: Option<Differs>,
}
