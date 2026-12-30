//! The records of the recording disk: a command's ask, and the disk's answer to each. Every record is one line of
//! JSON that states the format, run, cycle and start it belongs to.

use serde::{Deserialize, Serialize};

use crate::storage::DeviceStatus;

/// The kind of the ask's name: `cell-takeover-ask.<ordinal>`.
pub(super) const ASK: &str = "takeover-ask";

/// What a command asks of the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Act {
    /// Keep one `pending` write submitted for each named extent.
    Pending,
}

impl Act {
    /// The kind of the record that answers the act: `cell-<kind>.<ordinal>`.
    pub(super) fn kind(self) -> &'static str {
        match self {
            Self::Pending => "pending",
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
    Unsent,
}

impl From<DeviceStatus> for Raw {
    fn from(status: DeviceStatus) -> Self {
        match status {
            DeviceStatus::Nvme(raw) => Self::Nvme(raw),
            DeviceStatus::Kernel(result) => Self::Kernel(result),
            DeviceStatus::Unsent => Self::Unsent,
        }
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

/// What the stream left. `submitted` counts the writes that the driver took and those whose submit unwound.
/// `outstanding` counts the writes whose terminal the disk did not take: each may have landed, and may still land
/// until the driver's stop is proven.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ended {
    pub(super) submitted: u64,
    pub(super) terminals: Vec<Terminals>,
    pub(super) outstanding: u64,
}
