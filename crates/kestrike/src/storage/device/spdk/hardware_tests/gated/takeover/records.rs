//! The records of the recording disk: a command's ask, and the disk's answer to each. Every record is one line of
//! JSON that states the format, run, cycle and start it belongs to.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::block::{Differs, Ranges};
use super::form::{EXTENTS, UNIT};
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
    /// Whether a reservation command succeeded with this status. Only an NVMe driver takes one, so a kernel's result is
    /// no answer to one: it counts bytes, and the command moves its keys or its Report.
    pub(super) fn granted(self) -> bool {
        let succeeded = |raw| DeviceStatus::Nvme(raw).classify(0) == Classification::Success;
        matches!(self, Self::Nvme(raw) if succeeded(raw))
    }

    /// Whether a transfer of one whole unit succeeded with this status.
    fn whole(self) -> bool {
        let status = match self {
            Self::Nvme(raw) => DeviceStatus::Nvme(raw),
            Self::Kernel(result) => DeviceStatus::Kernel(result),
        };
        status.classify(UNIT as u32) == Classification::Success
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

/// The verified blocks and what each read back as. `at_us` is `CLOCK_MONOTONIC` behind the last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Overwrite {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) at_us: u64,
    pub(super) extents: [Written; EXTENTS],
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
    pub(super) extents: [Reread; EXTENTS],
}

/// One read of a named extent, null where the overwrite's write ahead of it failed and where the owner was deposed or
/// the driver lost ahead of it. `equal` is true only where that read succeeded and every byte is the verified block's,
/// so a failed command leaves an extent unequal with no `differs`. A readback's `equal` states its own read alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Reread {
    pub(super) range: [u64; 2],
    pub(super) read: Option<Raw>,
    pub(super) equal: bool,
    pub(super) differs: Option<Differs>,
}

impl Reread {
    /// Whether the row is of the extent `range`, and reads equal only behind a whole read that found no other byte.
    fn states(&self, range: [u64; 2]) -> bool {
        let read = self.read.is_some_and(Raw::whole) && self.differs.is_none();
        self.range == range && (read || !self.equal)
    }
}

/// A record that answers an ask, under the act it answers and the word that opens the command's line.
pub(super) trait Answer: Serialize + DeserializeOwned {
    const ACT: Act;
    const TAG: &'static str;

    fn of(&self) -> &Of;

    /// Whether the record answers the ask it names: the stream's does so only while its stream runs.
    fn answers(&self) -> bool {
        true
    }

    /// Whether the record states each of the named extents `ranges` in its order and no row contradicts itself; the
    /// stream's states the number of its first block too, which is never 0. One that does not is no evidence of an extent,
    /// equal or not.
    fn states(&self, _ranges: &Ranges) -> bool {
        true
    }

    /// The reads of the named extents that the record states.
    fn reads(&self) -> impl Iterator<Item = &Reread> {
        std::iter::empty()
    }

    /// Whether each of those reads is equal to its extent's verified block.
    fn exact(&self) -> bool {
        self.reads().all(|read| read.equal)
    }
}

impl Answer for Pending {
    const ACT: Act = Act::Pending;
    const TAG: &'static str = "PENDING";

    fn of(&self) -> &Of {
        &self.of
    }

    fn answers(&self) -> bool {
        self.ended.is_none()
    }

    fn states(&self, ranges: &Ranges) -> bool {
        self.first > 0 && self.extents == ranges
    }
}

impl Answer for Overwrite {
    const ACT: Act = Act::Overwrite;
    const TAG: &'static str = "OVERWRITE";

    fn of(&self) -> &Of {
        &self.of
    }

    fn states(&self, ranges: &Ranges) -> bool {
        let stated = |(row, range): (&Written, &[u64; 2])| {
            let written = row.write.is_some_and(Raw::whole);
            row.read.states(*range) && (written || !row.read.equal)
        };
        self.extents.iter().zip(ranges).all(stated)
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter().map(|extent| &extent.read)
    }
}

impl Answer for Readback {
    const ACT: Act = Act::Readback;
    const TAG: &'static str = "READBACK";

    fn of(&self) -> &Of {
        &self.of
    }

    fn states(&self, ranges: &Ranges) -> bool {
        let mut rows = self.extents.iter().zip(ranges);
        rows.all(|(row, range)| row.states(*range))
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter()
    }
}
