//! The records of the recording disk: a command's ask, and the disk's answer to each. Every record is one line of
//! JSON that states the format, run, cycle and start it belongs to.

use serde::{Deserialize, Serialize};

use super::form::Differs;
use crate::failover::evidence::Pair;
use crate::storage::DeviceStatus;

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

/// The fence as the driver carried it: the reservation commands ahead of the tenure's gate pass, in the order
/// they were submitted, the count of the Reports read behind it, and the first of those that did not show the own
/// pair holding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Fence {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) commands: Vec<Command>,
    pub(super) serving: u64,
    pub(super) lost: Option<Lost>,
}

/// One reservation command. `current` and `next` are the two keys of its payload, CRKEY and the key it registers
/// or preempts, null where the command takes none. `status` is null until its terminal, and `report` holds what a
/// Report that succeeded listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Command {
    pub(super) kind: Kind,
    pub(super) issuer: Issuer,
    pub(super) current: Option<u64>,
    pub(super) next: Option<u64>,
    pub(super) status: Option<Raw>,
    pub(super) report: Option<Report>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Kind {
    Report,
    Register,
    Acquire,
    PreemptAndAbort,
    PreemptEnded,
}

/// A reservation pair as a record states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Issuer {
    pub(super) host_id: String,
    pub(super) key: u64,
}

impl From<Pair> for Issuer {
    fn from(pair: Pair) -> Self {
        Self {
            host_id: super::super::super::cell::tools::hex(&pair.exhid.bytes()),
            key: pair.key.encode(),
        }
    }
}

/// What one Report listed: the reservation's type and each registrant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Report {
    #[serde(rename = "type")]
    pub(super) reservation: u8,
    pub(super) rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Row {
    pub(super) cntlid: u16,
    pub(super) holder: bool,
    pub(super) host_id: String,
    pub(super) key: u64,
}

impl Report {
    pub(super) fn of(bytes: &[u8]) -> Option<Self> {
        let rows = super::super::successor::rows(bytes)?;
        let rows = rows.into_iter().map(serde_json::from_value);
        Some(Self {
            reservation: *bytes.get(4)?,
            rows: rows.collect::<Result<_, _>>().ok()?,
        })
    }

    pub(super) fn held_by(&self, issuer: &Issuer) -> bool {
        let own = |row: &Row| row.holder && row.key == issuer.key && row.host_id == issuer.host_id;
        self.rows.iter().any(own)
    }
}

/// The serving Report that ended the own pair's hold, with the clock's reading at that Report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Lost {
    pub(super) at_us: Option<u64>,
    pub(super) report: Report,
}

/// The verified blocks and what each read back as. `at_us` is `CLOCK_MONOTONIC` behind the last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Overwrite {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) at_us: u64,
    pub(super) extents: Vec<Written>,
}

/// One verified block, by its sequence number and its digest. `read` is null where its write failed, and `equal`
/// is true only where the write and the read succeeded and every byte is the block's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Written {
    pub(super) range: [u64; 2],
    pub(super) sequence: u64,
    pub(super) sha256: String,
    pub(super) write: Option<Raw>,
    pub(super) read: Option<Raw>,
    pub(super) equal: bool,
    pub(super) differs: Option<Differs>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Reread {
    pub(super) range: [u64; 2],
    pub(super) read: Option<Raw>,
    pub(super) equal: bool,
    pub(super) differs: Option<Differs>,
}
