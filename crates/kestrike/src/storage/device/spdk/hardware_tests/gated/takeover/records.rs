//! The records of the recording disk: a command's ask, and the disk's answer to each. Every record is one line of
//! JSON that states the format, run, cycle and start it belongs to.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::tools::sha256_of;
use super::super::instants::line;
use super::block::{Block, Differs, Ranges, Tag, start_of};
use super::form::{EXTENTS, Form, UNIT};
use super::store::{Listing, given, stated};
use super::stream::LedgerRead;
use crate::failover::evidence::RESERVATION_CONFLICT;
use crate::storage::{Classification, DeviceStatus};

/// The kind of the ask's name: `cell-takeover-ask.<ordinal>`.
pub(super) const ASK: &str = "takeover-ask";

/// What a command asks of the disk. The ask names it in its member `act`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "lowercase")]
pub(super) enum Act {
    /// Keep one `pending` write submitted for each named extent.
    Pending,
    /// State the reservation commands and the Reports so far.
    Fence,
    /// End the stream, write a `verified` block over each named extent and read it back.
    Overwrite,
    /// Read each named extent again. The ask states the wait in microseconds that the command `readback` was given, and
    /// the record repeats it. It names the overwrite that the command waited on, by the number of that one's ask, and the
    /// disk reads for no other. No other ask states either.
    Readback {
        asked_wait_us: u64,
        overwrite_ask: u64,
    },
}

/// Whose record a line is: the start, by its ordinal and by `started`, the SHA-256 of its own record, as the record of
/// its form holds it; its tenure's session; and the number of the ask. An answer repeats the ask's own. A launch that
/// draws an earlier one's ordinal and session behind a partial wipe has another start record, so no ask or answer of the
/// one is the other's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Of {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) ordinal: u64,
    pub(super) started: String,
    pub(super) session: u64,
    pub(super) ask: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ask {
    #[serde(flatten)]
    pub(super) of: Of,
    #[serde(flatten)]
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

impl From<Raw> for DeviceStatus {
    fn from(raw: Raw) -> Self {
        match raw {
            Raw::Nvme(raw) => Self::Nvme(raw),
            Raw::Kernel(result) => Self::Kernel(result),
            Raw::Unsent => Self::Unsent,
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
        DeviceStatus::from(self).classify(UNIT as u32) == Classification::Success
    }

    /// Whether the device took a transfer of one unit with this status, whole or in part.
    pub(super) fn accepted(self) -> bool {
        match DeviceStatus::from(self).classify(UNIT as u32) {
            Classification::Success => true,
            Classification::Short { transferred } => transferred > 0,
            Classification::Failed => false,
        }
    }

    /// Whether this status says that a reservation refused the command: the device's Reservation Conflict, or the error
    /// that the kernel gives for one. Another error does not say that the holder kept the command off.
    pub(super) fn denied(self) -> bool {
        match self {
            Self::Nvme(_) => DeviceStatus::from(self).generic_code() == Some(RESERVATION_CONFLICT),
            Self::Kernel(result) => result == -libc::EBADE,
            Self::Unsent => false,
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
/// sequence number. `together` is whether a pick found the driver with an accepted write of each extent at once
/// (LIVE-ANSWER of `disk.rs`), and says nothing of a write that is still out. `ended` is null while the stream may still
/// submit. `store_files` stands in a start on a made mark alone: the listing of this state directory's store that the
/// disk's worker took directly ahead of the record, or, in a later record of the stream's end, ahead of the first one.
/// `ledger` stands there alone too: the one reading of the ledger that the stream's answers share, or null for a stream
/// that had none and for one whose answers found two (ONE-LEDGER of `worker.rs`). `launch` stands there alone as well: the
/// launch of the owner whose disk wrote the record, as that owner's open record states it. The record holds the digest of
/// its start's record beside it, so it is the one record that binds a start to a launch. A record of an earlier build, and
/// of an owner of no launch, states none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Pending {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) extents: Vec<[u64; 2]>,
    pub(super) first: u64,
    pub(super) together: bool,
    pub(super) ended: Option<Ended>,
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) store_files: Option<Listing>,
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) ledger: Option<Option<LedgerRead>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) launch: Option<String>,
}

impl Pending {
    /// `listed` passes a record that states its store and its ledger as a start of the form `form` does: each whole on a
    /// made mark, the store inside the bounds of the disk's worker ([`given`]), and not at all elsewhere.
    ///
    /// # Errors
    ///
    /// The record's name with what it states.
    pub(super) fn listed(&self, form: Form) -> Result<(), String> {
        let read = self.ledger.as_ref().map(|_| self.reading().is_some());
        let what = match (&self.store_files, read, form.made()) {
            (Some(Some(files)), Some(true), true) if given(files) => return Ok(()),
            (None, None, false) => return Ok(()),
            (Some(Some(files)), Some(false), true) if given(files) => {
                "no one reading of the ledger"
            }
            (Some(_), _, true) if read.is_some() => "no whole listing of the store",
            (_, _, true) => "no store_files or no ledger beside a word that takes a made mark",
            (_, _, false) => "store_files or ledger beside a word that takes no made mark",
        };
        let name = record_name(Self::KIND, self.of.ordinal);
        Err(format!("{name} states {what}"))
    }
}

impl Pending {
    /// Whether the record shows a write of the stream on its way at the stream's end. One that states no end counts as
    /// such: the stream could still submit where the disk last stated it. One that states an end does only where that
    /// end found a write with no terminal, or where a write ended with a status that deposes the owner
    /// ([`DeviceStatus::deposes`]), as a successor's preempt ends one. A stream whose every write landed, or failed
    /// with another status, had none on its way.
    ///
    /// Limit: it shows no write that was out at a preempt of another host. A write that the owner submitted behind such
    /// a preempt ends with a reservation conflict as well, so in the forms of a made mark a stream of conflicts alone
    /// leaves that open.
    pub(super) fn in_flight(&self) -> bool {
        let open = |ended: &Ended| ended.outstanding > 0 || self.deposed();
        self.ended.as_ref().is_none_or(open)
    }

    /// Whether a write of the stream ended with a status that deposes the owner.
    pub(super) fn deposed(&self) -> bool {
        let deposed = |terminal: &Terminals| DeviceStatus::from(terminal.status).deposes();
        (self.ended.as_ref()).is_some_and(|ended| ended.terminals.iter().any(deposed))
    }

    /// The digest of the record in its own rendering.
    pub(super) fn digest(&self) -> String {
        sha256_of(line(self).as_bytes())
    }

    /// Whether the record does not contradict itself: the number of its first block is not 0, and an end that it states adds
    /// up. Each status there has a write, and the writes with a terminal and those with none are together as many as were
    /// submitted. A stream that had four writes out together submitted no fewer. The stream submits nothing behind the first
    /// status that deposes the owner, so the writes that ended with such a status and those with no terminal were all out at
    /// that one: they are no more than the extents.
    pub(super) fn sound(&self) -> bool {
        let deposing = |terminal: &&Terminals| DeviceStatus::from(terminal.status).deposes();
        let adds = |ended: &Ended| {
            let landed = ended.terminals.iter().try_fold(0_u64, |sum, terminal| {
                sum.checked_add(terminal.count)
                    .filter(|_| terminal.count > 0)
            });
            let all = landed.and_then(|landed| landed.checked_add(ended.outstanding));
            let four = !self.together || ended.submitted >= EXTENTS as u64;
            let met = ended.terminals.iter().filter(deposing);
            let met = met.fold(ended.outstanding, |met, terminal| {
                met.saturating_add(terminal.count)
            });
            four && met <= EXTENTS as u64 && all == Some(ended.submitted)
        };
        self.first > 0 && self.ended.as_ref().is_none_or(adds)
    }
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

/// The later read of each named extent against the block the overwrite left there. `asked_wait_us` is the wait that the
/// ask stated, as it stood there, and `waited_us` the time from the overwrite's `at_us` to the first of these reads.
/// `overwrite_ask` names that overwrite by the number of its ask: the number that the disk held beside the blocks when
/// it began these reads, and no copy of the ask's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Readback {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) asked_wait_us: u64,
    pub(super) waited_us: u64,
    pub(super) extents: [Reread; EXTENTS],
    pub(super) overwrite_ask: u64,
}

impl Readback {
    /// The refusal of a readback that began ahead of its asked wait: its equal extents show nothing of the time that it
    /// was asked to let pass.
    pub(super) fn early(&self) -> Option<String> {
        let (ordinal, waited, asked) = (self.of.ordinal, self.waited_us, self.asked_wait_us);
        (waited < asked)
            .then(|| format!("the readback of start {ordinal} waited {waited} us of {asked}"))
    }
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
    /// Whether the row is of the extent `range` and does not contradict itself: it reads equal only behind a whole read that
    /// found no other byte, and states another byte only behind a whole read and inside the extent.
    fn states(&self, range: [u64; 2]) -> bool {
        let whole = self.read.is_some_and(Raw::whole);
        let found = |differs: Differs| whole && !self.equal && differs.offset < UNIT as u64;
        self.range == range && self.differs.is_none_or(found) && (whole || !self.equal)
    }

    /// Whether the read ended without success or found another byte. A row that is unequal with neither, as a read whose
    /// bytes were not compared leaves it, failed nothing.
    fn failed(&self) -> bool {
        self.read.is_some_and(|read| !read.whole()) || self.differs.is_some()
    }
}

/// A record that answers an ask, under its kind and the word that opens the command's line.
pub(super) trait Answer: Serialize + DeserializeOwned {
    /// The kind of the record's name: `cell-<kind>.<ordinal>`.
    const KIND: &'static str;
    const TAG: &'static str;

    fn of(&self) -> &Of;

    /// Whether the record answers the ask it names, which was for `act`: the stream's does so only while its stream runs
    /// and once four of its writes were out together, and a readback's only where it repeats the wait of that ask and names
    /// the overwrite that the ask names.
    fn answers(&self, _act: Act) -> bool {
        true
    }

    /// Whether the record states each of the named extents `ranges` in its order and no row contradicts itself; the
    /// stream's is [`Pending::sound`] too. One that does not is no evidence of an extent, equal or not.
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

    /// Whether an extent failed: a command on it ended without success, or its read found another byte. One with a command
    /// that was never tried, as behind a deposed owner or a lost driver, or with a read that was not compared is not exact
    /// and failed nothing.
    fn failed(&self) -> bool {
        self.reads().any(Reread::failed)
    }

    /// `untried` is why a record that is not exact shows no failure either: a command of an extent was never tried, or its
    /// read was not compared.
    fn untried(&self) -> Option<String> {
        let name = record_name(Self::KIND, self.of().ordinal);
        let left = match self.reads().any(|read| read.read.is_none()) {
            true => "a command that was never tried and none that failed",
            false => "a read that states no other byte and is not equal",
        };
        (!self.exact() && !self.failed())
            .then(|| format!("{name} states an extent with {left}: no result"))
    }
}

impl Answer for Pending {
    const KIND: &'static str = "pending";
    const TAG: &'static str = "PENDING";

    fn of(&self) -> &Of {
        &self.of
    }

    fn answers(&self, _act: Act) -> bool {
        self.ended.is_none() && self.together
    }

    fn states(&self, ranges: &Ranges) -> bool {
        self.extents == ranges && self.sound()
    }
}

impl Answer for Overwrite {
    const KIND: &'static str = "overwrite";
    const TAG: &'static str = "OVERWRITE";

    fn of(&self) -> &Of {
        &self.of
    }

    /// A row's digest is the one of the verified block that its session, its start, its extent and its sequence number
    /// give. One overwrite numbers its blocks one behind the other in the order of the extents.
    fn states(&self, ranges: &Ranges) -> bool {
        let first = self.extents[0].sequence;
        let stated = |(extent, (row, range)): (u64, (&Written, &[u64; 2]))| {
            let block = Block {
                tag: Tag::Verified,
                session: self.of.session,
                extent,
                sequence: row.sequence,
                start: start_of(&self.of.started),
            };
            let numbered = first > 0 && first.checked_add(extent) == Some(row.sequence);
            let named = numbered && row.sha256 == sha256_of(&block.bytes());
            let written = row.write.is_some_and(Raw::whole);
            named && row.read.states(*range) && (written || !row.read.equal)
        };
        (0..).zip(self.extents.iter().zip(ranges)).all(stated)
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter().map(|extent| &extent.read)
    }

    fn failed(&self) -> bool {
        let failed = |status: Raw| !status.whole();
        let unread = |row: &Written| row.write.is_some_and(failed);
        self.extents
            .iter()
            .any(|row| unread(row) || row.read.failed())
    }
}

impl Answer for Readback {
    const KIND: &'static str = "readback";
    const TAG: &'static str = "READBACK";

    fn of(&self) -> &Of {
        &self.of
    }

    fn answers(&self, act: Act) -> bool {
        act == Act::Readback {
            asked_wait_us: self.asked_wait_us,
            overwrite_ask: self.overwrite_ask,
        }
    }

    fn states(&self, ranges: &Ranges) -> bool {
        let mut rows = self.extents.iter().zip(ranges);
        rows.all(|(row, range)| row.states(*range))
    }

    fn reads(&self) -> impl Iterator<Item = &Reread> {
        self.extents.iter()
    }
}
