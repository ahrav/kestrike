//! The link between an owner process and its host's agent: a fixed-layout, versioned codec for the four messages
//! they exchange, the [`StatusCell`] the owner thread fills, and the [`Inbox`] it drains. An owner publishes a
//! [`Status`]; the agent sends it a [`Nominate`](Inbound::Nominate), a [`Peer`](Inbound::Peer) or a
//! [`Request`](Inbound::Request).
//!
//! Layout, big-endian at fixed offsets: the link [`VERSION`] `u16` at 0 and the kind `u8` at 2 (1 status,
//! 2 nominate, 3 peer, 4 request), then the kind's body.
//!
//! - Status, [`STATUS_LEN`] bytes: the phase label at 3, a presence byte at 4 (bit 0 tenure, bit 1 target, bit 2
//!   Report age, bit 3 read age, bit 4 entry, bit 5 `sampled_us`), the exit label at 5 (0 none), the shard `u32`
//!   at 6, the pid `u32` at 10, the [`Incarnation`] `u64` at 14, the volume field at 22, the tenure's `g` `u64`
//!   and `a` `u32`, the target's `g` `u64`, owner `u64` and `E` `u32`, the Report age, the read age, `io`,
//!   `completions`, `pending` and `sampled_us`, `u64` each, the report entry in [`VolumeEntry::encode`]'s form
//!   and `other_version_frames`, a `u64`.
//! - Nominate, [`NOMINATE_LEN`] bytes: the shard `u32` at 3, the target's `g` `u64`, owner `u64` and `E` `u32`, and
//!   `until_us` `u64`.
//! - Peer, [`PEER_LEN`] bytes: a presence byte at 3 and `read_at` `u64` at 4.
//! - Request: the byte count `u16` at 3, from 1 to [`REQUEST_MAX`], and that many opaque bytes at 5.
//!
//! The phase and exit labels use the host report's tables: code 0 names no exit, and code `i + 1` the `i`-th label
//! of [`Phase`] or [`Ended`] in declaration order.
//!
//! Invariants:
//!
//! - ONE-ENCODING: an absent field has a clear presence bit and zero-filled bytes. A
//!   short, long or wrong-version encoding, an unknown kind or label byte and a field outside its type each return
//!   a typed [`LinkError`].
//! - BOUNDED: every message has a fixed length or a length bounded by [`REQUEST_MAX`]. The inbox holds at most
//!   [`INBOX`] messages in storage reserved at construction.
//! - TRY-LOCK-ONLY: the owner thread and the link side both take each slot of the cell and the inbox with
//!   `try_lock`, so each call returns at once. The cell's two slots have a lock each, so a call on one slot is not
//!   refused because the other side holds the other. A contended publication returns `false` and keeps what its
//!   slot holds, a take leaves what waits in a slot whose lock it does not get, and a contended drain keeps the
//!   messages queued.
//! - OCCUPANCY-FLAG: each slot of the cell and the inbox keep an atomic flag that only the side holding its lock
//!   writes: set before the lock is released over a status or a message, cleared by the take or the publication
//!   that empties the slot and by the drain that passed its last message. The flag is true whenever a status or a
//!   message waits. After a drain whose callback unwinds on the last message it stays true over an empty queue
//!   until the next drain, and the second slot's stays true over a superseded final status until a take drops it.
//!   [`StatusCell::take`] and [`Inbox::drain`] load a flag ahead of its lock and try no lock whose flag reads
//!   false, so the owner's turn with nothing delivered costs one load and a take of an empty cell costs two. The
//!   lock orders every read and write of its status or of the queue, so a load that only skips its own lock may be
//!   relaxed: where it reads false too long it is a missed poll, as a contended `try_lock` is, and a later call
//!   takes what waits.
//!   [`StatusCell::waiting`] is a poll as well: it loads the second slot's flag only where the first slot's reads
//!   false, and gives no picture of both at one time. The one publisher of a cell that reads it `false` behind its
//!   own accepted publication learns that a take has followed that publication.
//! - CROSS-SLOT-LOADS: two loads of a flag decide what a call does with the other slot. Both rest on the order of a
//!   cell's publications, which stand one behind another by one thread, a join or a spawn. A take that holds the
//!   second slot gives the final status where the first slot's flag reads false and that status is not below the
//!   superseded incarnation. Its hold orders the load of the flag behind the first-slot publications ahead of the
//!   final status it found. Where the load reads the clear of another call's take, the incarnation that the taken
//!   status superseded has to be read as well, so a take clears that flag with `Release` and loads it with
//!   `Acquire`. A publication into the first slot supersedes a final status only where the second slot's flag reads
//!   true: it reads the last final status's store, or a later one made under the second lock.
//! - LINK-CARRIES-VALUES: a nomination starts the takeover sequence, and that sequence's step 1 and its
//!   compare-and-swap determine whether the takeover commits. A peer read time is an availability input. A status
//!   and a request carry observations and bytes. The owner's records and its device change only through the
//!   sequences and the serving table.
//! - ROAD-SAID: the inbox keeps, beside the one nomination it queues, the [`Road`] that nomination came by, and
//!   [`Inbox::nomination`] leaves the nomination it gives with that road for [`Inbox::arrived`], which the
//!   incarnation's driver takes and says. [`Road::SupervisorPipe`] is marked by one door, `Inbox::piped`, which
//!   this crate alone can call and which the reader of the supervisor's pipe calls (`bind::supervise::frames`);
//!   [`Inbox::deliver`], the door of every other road, marks [`Road::Other`]. The road is a word of a line: no
//!   check of the wait or of a takeover reads it.

use std::collections::VecDeque;
use std::num::NonZeroU64;
#[cfg(not(all(test, loom)))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, TryLockError};
#[cfg(not(all(test, loom)))]
use std::sync::{Mutex, MutexGuard};

#[cfg(all(test, loom))]
use link_model::Flag as AtomicBool;
#[cfg(all(test, loom))]
use loom::sync::{Mutex, MutexGuard};

use super::agent::Agent;
use super::exit::{Exit, Rerun};
use super::gone::Gone;
use crate::failover::detect::host::Revalidated;
use crate::failover::records::{Execution, Host, VOLUME, VolumeId};
use crate::failover::report::{
    ENTRY_9, ENTRY_10, ENTRY_11, ENTRY_12, ENTRY_13, ENTRY_15, ENTRY_16, ENTRY_LEN, Ended, Phase,
    ReportError, Tables, VolumeEntry, tables,
};
use crate::failover::retire::Target;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

pub const VERSION: u16 = 17;
const _: () = assert!(crate::failover::report::SCHEMA == 16 && ENTRY_LEN == 725 && VERSION == 17);
pub const REQUEST_MAX: usize = 128;
pub const UNSTARTED: u32 = 3;
pub const INBOX: usize = 8;

const HEADER: usize = 3;
const TENURE: u8 = 1;
const TARGET: u8 = 1 << 1;
const REPORT_AGE: u8 = 1 << 2;
const READ_AGE: u8 = 1 << 3;
const ENTRY: u8 = 1 << 4;
const SAMPLED: u8 = 1 << 5;
const PRESENT: u8 = TENURE | TARGET | REPORT_AGE | READ_AGE | ENTRY | SAMPLED;

const TARGET_LEN: usize = 8 + 8 + 4;
pub const STATUS_LEN: usize = status_len(VERSION);
pub const READS: (u16, u16) = (10, 17);
pub const STATUS_MOST: usize = status_len(READS.1);

/// Reads a status's entry under the label tables of the report schema that the status's version carries.
type EntryDecoder =
    fn(&mut In<'_>, bool, &'static Tables) -> Result<Option<VolumeEntry>, LinkError>;

const fn status_form(version: u16) -> Option<(usize, u16, EntryDecoder, bool)> {
    match version {
        10 => Some((ENTRY_9, 9, entry::<ENTRY_9>, false)),
        11 => Some((ENTRY_10, 10, entry::<ENTRY_10>, false)),
        12 => Some((ENTRY_11, 11, entry::<ENTRY_11>, true)),
        13 => Some((ENTRY_12, 12, entry::<ENTRY_12>, true)),
        14 => Some((ENTRY_13, 13, entry::<ENTRY_13>, true)),
        15 => Some((ENTRY_13, 14, entry::<ENTRY_13>, true)),
        16 => Some((ENTRY_15, 15, entry::<ENTRY_15>, true)),
        17 => Some((ENTRY_16, 16, entry::<ENTRY_16>, true)),
        _ => None,
    }
}

const fn status_len(version: u16) -> usize {
    let Some((entry, _, _, counts_frames)) = status_form(version) else {
        panic!("a version the link reads");
    };
    let frames = if counts_frames { 8 } else { 0 };
    HEADER + 3 + 4 + 4 + 8 + VOLUME + 12 + TARGET_LEN + 6 * 8 + entry + frames
}

const _: () = {
    let mut version = READS.0;
    while version <= READS.1 {
        assert!(status_form(version).is_some());
        version += 1;
    }
    assert!(status_form(READS.0 - 1).is_none() && status_form(READS.1 + 1).is_none());
};

pub const NOMINATE_LEN: usize = HEADER + 4 + TARGET_LEN + 8;
pub const PEER_LEN: usize = HEADER + 1 + 8;

const _: () = assert!(HEADER + 2 + REQUEST_MAX < STATUS_LEN);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    Status = 1,
    Nominate = 2,
    Peer = 3,
    Request = 4,
}

pub(super) const PHASES: [Phase; 8] = [
    Phase::Starting,
    Phase::Recovering,
    Phase::Held,
    Phase::Standby,
    Phase::Serving,
    Phase::Withdrawn,
    Phase::Closing,
    Phase::Parked,
];

pub(super) const ENDINGS: [Ended; 10] = [
    Ended::Stopped,
    Ended::Rerun,
    Ended::Held,
    Ended::Deposed,
    Ended::Retire,
    Ended::Refused,
    Ended::Retired,
    Ended::Fault,
    Ended::RoleChanged,
    Ended::Takeover,
];

const fn phase_code(phase: Phase) -> u8 {
    match phase {
        Phase::Starting => 1,
        Phase::Recovering => 2,
        Phase::Held => 3,
        Phase::Standby => 4,
        Phase::Serving => 5,
        Phase::Withdrawn => 6,
        Phase::Closing => 7,
        Phase::Parked => 8,
    }
}

const fn ended_code(ended: Option<Ended>) -> u8 {
    match ended {
        None => 0,
        Some(Ended::Stopped) => 1,
        Some(Ended::Rerun) => 2,
        Some(Ended::Held) => 3,
        Some(Ended::Deposed) => 4,
        Some(Ended::Retire) => 5,
        Some(Ended::Refused) => 6,
        Some(Ended::Retired) => 7,
        Some(Ended::Fault) => 8,
        Some(Ended::RoleChanged) => 9,
        Some(Ended::Takeover) => 10,
    }
}

// The decoder uses one-based wire codes to index `held.phases` and `held.endings`, so `PHASES` and `ENDINGS` must
// match their respective report tables in wire-code order.
const _: () = {
    let Some((_, schema, ..)) = status_form(VERSION) else {
        panic!("the version the link writes has a form");
    };
    let held = tables(schema);
    assert!(held.phases.len() == PHASES.len() && held.endings.len() == ENDINGS.len());
    let mut i = 0;
    while i < PHASES.len() {
        assert!(phase_code(PHASES[i]) as usize == i + 1);
        assert!(phase_code(held.phases[i]) as usize == i + 1);
        i += 1;
    }
    let mut i = 0;
    while i < ENDINGS.len() {
        assert!(ended_code(Some(ENDINGS[i])) as usize == i + 1);
        assert!(ended_code(Some(held.endings[i])) as usize == i + 1);
        i += 1;
    }
};

impl From<&Exit> for Ended {
    fn from(exit: &Exit) -> Self {
        match exit {
            Exit::Stopped => Self::Stopped,
            Exit::Rerun(Rerun::RoleChanged) => Self::RoleChanged,
            Exit::Rerun(Rerun::Takeover) => Self::Takeover,
            Exit::Rerun(_) => Self::Rerun,
            Exit::Held { .. } => Self::Held,
            Exit::Deposed => Self::Deposed,
            Exit::Retire(_) => Self::Retire,
            Exit::Refused(_) => Self::Refused,
            Exit::Retired => Self::Retired,
            Exit::Fault(_) => Self::Fault,
        }
    }
}

/// The ordered identity of one run of a volume's owner process. The starter of owner processes assigns each run of
/// a volume an incarnation greater than every earlier one of that volume in the host's boot ([`Incarnation::next`]),
/// and every status the run publishes carries it, so the host agent orders a volume's statuses by incarnation
/// whatever their process ids and their arrival order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Incarnation(NonZeroU64);

impl Incarnation {
    /// The incarnation `value`, and `None` for zero, which names none.
    pub const fn new(value: u64) -> Option<Self> {
        match NonZeroU64::new(value) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }

    pub const fn execution(self) -> Execution {
        Execution::new(self.0.get().to_be_bytes())
    }

    /// The incarnation the starter assigns to the next run of a volume whose last run it assigned `last`, at `now`
    /// microseconds of the host's `CLOCK_BOOTTIME`: `now`, or `last + 1` when that is greater, and `None` when
    /// neither is a valid incarnation (`now` zero with no `last`, or `last` at `u64::MAX`). The value exceeds `last`
    /// and every incarnation assigned at an earlier clock reading in the boot that did not exceed its own reading, so
    /// a starter that restarts with no `last` still orders its runs after its predecessor's, since one volume's
    /// starts lie more than a microsecond apart; the link admits statuses of the current boot alone.
    pub fn next(last: Option<Self>, now: u64) -> Option<Self> {
        let after = match last {
            Some(last) => last.get().checked_add(1)?,
            None => 0,
        };
        Self::new(now.max(after))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub shard: Shard,
    pub volume: VolumeId,
    /// `pid` is the process id of the run, for an operator to act on.
    pub pid: u32,
    /// `incarnation` orders this status's run among the volume's runs.
    pub incarnation: Incarnation,
    pub phase: Phase,
    pub tenure: Option<(ShardGeneration, ActivatedEpoch)>,
    /// `target` is the `(g, owner, E)` of the last shard record the process read.
    pub target: Option<Target>,
    pub report_age_us: Option<u64>,
    /// `read_age_us` is the tenure's freshness-clock age, which a heartbeat entry carries as its read age.
    pub read_age_us: Option<u64>,
    /// `io` counts the payload and metadata commands that the volume's report counts as ended in the tenure's
    /// attach, done or failed: its reads and writes and its metadata commands. No reservation command (the serving
    /// machine's Report, the reclaim's preempt, the gate's Register and Acquire) moves it, at its end or at any
    /// other time: a tenure on a volume with reservation support submits a Report each period whatever it serves,
    /// so a Report counted at its end would read as progress for an owner that serves nothing.
    pub io: u64,
    /// `completions` counts the requests the owner answered in the tenure, each once at its answer, which a
    /// heartbeat header carries as its completions.
    pub completions: u64,
    /// `pending` counts the payload and metadata commands the owner's command table holds pending or abandoned and
    /// the owner's live GETs and PUTs, which a heartbeat header carries as its pending count. A reservation
    /// command counts in it in one state alone: a Report that the serving machine timed out at its deadline and
    /// that the table still holds, from the deadline pass that timed it out until its late terminal or until the
    /// stopped drain delivers it. So an owner with no payload or metadata command, no live request and no such
    /// Report reads `pending` at 0 under its attached Report, and an idle owner whose device answers no Report
    /// carries work pending beside counts that stand still.
    pub pending: u64,
    /// `other_version_frames` counts frames the owner dropped because their version field names another wire
    /// version. A frame that a supervised process's relay writes states the count with the frames of the
    /// process's inbox pipe that the relay refused added to it (REFUSALS-COUNTED of
    /// `bind::supervise::frames`).
    pub other_version_frames: u64,
    pub entry: Option<VolumeEntry>,
    pub sampled_us: Option<u64>,
    /// `ended` labels the exit that ended the process's last incarnation.
    pub ended: Option<Ended>,
}

/// A run's process id and incarnation, as its starter gives them.
pub type Run = (u32, Incarnation);

impl Status {
    pub fn run(&self) -> Run {
        (self.pid, self.incarnation)
    }

    /// Returns true when the status has the phase `Serving` and names a tenure.
    pub const fn served(&self) -> bool {
        match self.phase {
            Phase::Serving => self.tenure.is_some(),
            Phase::Starting
            | Phase::Recovering
            | Phase::Held
            | Phase::Standby
            | Phase::Withdrawn
            | Phase::Closing
            | Phase::Parked => false,
        }
    }

    pub fn idle(shard: Shard, volume: VolumeId, (pid, incarnation): Run, phase: Phase) -> Self {
        Self {
            shard,
            volume,
            pid,
            incarnation,
            phase,
            tenure: None,
            target: None,
            report_age_us: None,
            read_age_us: None,
            io: 0,
            completions: 0,
            pending: 0,
            other_version_frames: 0,
            entry: None,
            sampled_us: None,
            ended: None,
        }
    }

    /// `parked` preserves `entry` (including its flip flag) and `target`, and sets `ended` to `exit`'s label.
    pub fn parked(&self, exit: &Exit) -> Self {
        Self {
            target: self.target,
            entry: self.entry,
            ended: Some(Ended::from(exit)),
            ..Self::idle(self.shard, self.volume, self.run(), Phase::Parked)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    len: u8,
    bytes: [u8; REQUEST_MAX],
}

impl Request {
    pub fn new(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > REQUEST_MAX {
            return None;
        }
        let mut out = [0; REQUEST_MAX];
        out[..bytes.len()].copy_from_slice(bytes);
        Some(Self {
            len: bytes.len() as u8,
            bytes: out,
        })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inbound {
    Nominate(Revalidated),
    Peer { read_at: Option<u64> },
    Request(Request),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Status(Box<Status>),
    Inbound(Inbound),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The length differs from the kind's layout, or the destination is shorter than the encoding.
    Length,
    Version,
    Kind,
    /// A label, presence or field byte lies outside its encoding.
    Field,
    /// The status entry failed its codec.
    Entry(ReportError),
}

struct Out<'a> {
    bytes: &'a mut [u8],
    at: usize,
}

impl Out<'_> {
    fn put(&mut self, bytes: &[u8]) {
        self.bytes[self.at..self.at + bytes.len()].copy_from_slice(bytes);
        self.at += bytes.len();
    }

    fn target(&mut self, target: Option<Target>) {
        let (g, owner, e) = target.map_or((0, 0, 0), |t| {
            (t.generation.get(), t.owner.get(), t.attempts)
        });
        self.put(&g.to_be_bytes());
        self.put(&owner.to_be_bytes());
        self.put(&e.to_be_bytes());
    }
}

struct In<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl In<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut field = [0; N];
        field.copy_from_slice(&self.bytes[self.at..self.at + N]);
        self.at += N;
        field
    }

    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }

    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take())
    }

    fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.take())
    }

    fn target(&mut self, present: bool) -> Result<Option<Target>, LinkError> {
        let (g, owner, attempts) = (self.u64(), self.u64(), self.u32());
        if !present {
            return (g == 0 && owner == 0 && attempts == 0)
                .then_some(None)
                .ok_or(LinkError::Field);
        }
        let generation = ShardGeneration::new(g).ok_or(LinkError::Field)?;
        let owner = Host::new(owner).ok_or(LinkError::Field)?;
        Ok(Some(Target {
            generation,
            owner,
            attempts,
        }))
    }

    fn optional(&mut self, present: bool) -> Result<Option<u64>, LinkError> {
        let value = self.u64();
        match present {
            true => Ok(Some(value)),
            false if value == 0 => Ok(None),
            false => Err(LinkError::Field),
        }
    }
}

fn header(out: &mut [u8], len: usize, kind: Kind, version: u16) -> Result<Out<'_>, LinkError> {
    let bytes = out.get_mut(..len).ok_or(LinkError::Length)?;
    let mut out = Out { bytes, at: 0 };
    out.put(&version.to_be_bytes());
    out.put(&[kind as u8]);
    Ok(out)
}

/// Writes `status` to the front of `out` and returns its length, [`STATUS_LEN`].
///
/// # Errors
///
/// `Length` when `out` is shorter than [`STATUS_LEN`], and `Entry` for an entry its codec refuses.
pub fn encode_status(status: &Status, out: &mut [u8]) -> Result<usize, LinkError> {
    if out.len() < STATUS_LEN {
        return Err(LinkError::Length);
    }
    let entry = (status.entry.as_ref())
        .map(VolumeEntry::encode)
        .transpose()
        .map_err(LinkError::Entry)?;
    if status.entry.is_some_and(|entry| entry.ended_exit.is_some()) {
        return Err(LinkError::Field);
    }
    let mut out = header(out, STATUS_LEN, Kind::Status, VERSION)?;
    let present = [
        (status.tenure.is_some(), TENURE),
        (status.target.is_some(), TARGET),
        (status.report_age_us.is_some(), REPORT_AGE),
        (status.read_age_us.is_some(), READ_AGE),
        (entry.is_some(), ENTRY),
        (status.sampled_us.is_some(), SAMPLED),
    ];
    let presence = (present.iter()).fold(0, |bits, &(set, bit)| bits | if set { bit } else { 0 });
    out.put(&[phase_code(status.phase), presence, ended_code(status.ended)]);
    out.put(&status.shard.get().to_be_bytes());
    out.put(&status.pid.to_be_bytes());
    out.put(&status.incarnation.get().to_be_bytes());
    out.put(&status.volume.field());
    let (g, a) = status.tenure.map_or((0, 0), |(g, a)| (g.get(), a.get()));
    out.put(&g.to_be_bytes());
    out.put(&a.to_be_bytes());
    out.target(status.target);
    for value in [
        status.report_age_us.unwrap_or(0),
        status.read_age_us.unwrap_or(0),
        status.io,
        status.completions,
        status.pending,
        status.sampled_us.unwrap_or(0),
    ] {
        out.put(&value.to_be_bytes());
    }
    out.put(&entry.unwrap_or([0; ENTRY_LEN]));
    out.put(&status.other_version_frames.to_be_bytes());
    Ok(STATUS_LEN)
}

/// Writes an inbound message to the front of `out` and returns its length.
///
/// # Errors
///
/// `Length` when `out` is shorter than the message's layout.
pub fn encode(message: &Inbound, version: u16, out: &mut [u8]) -> Result<usize, LinkError> {
    if status_form(version).is_none() {
        return Err(LinkError::Version);
    }
    match message {
        Inbound::Nominate(witness) => {
            let mut out = header(out, NOMINATE_LEN, Kind::Nominate, version)?;
            out.put(&witness.shard.get().to_be_bytes());
            out.target(Some(witness.target));
            out.put(&witness.until_us.to_be_bytes());
            Ok(NOMINATE_LEN)
        }
        Inbound::Peer { read_at } => {
            let mut out = header(out, PEER_LEN, Kind::Peer, version)?;
            out.put(&[u8::from(read_at.is_some())]);
            out.put(&read_at.unwrap_or(0).to_be_bytes());
            Ok(PEER_LEN)
        }
        Inbound::Request(request) => {
            let bytes = request.as_bytes();
            let len = HEADER + 2 + bytes.len();
            let mut out = header(out, len, Kind::Request, version)?;
            out.put(&(bytes.len() as u16).to_be_bytes());
            out.put(bytes);
            Ok(len)
        }
    }
}

pub fn version_of(bytes: &[u8]) -> Result<u16, LinkError> {
    let head = bytes.first_chunk::<2>().ok_or(LinkError::Length)?;
    let version = u16::from_be_bytes(*head);
    match status_form(version) {
        Some(_) => Ok(version),
        None => Err(LinkError::Version),
    }
}

fn expected(bytes: &[u8]) -> Result<(Kind, u16, usize), LinkError> {
    if bytes.len() < HEADER {
        return Err(LinkError::Length);
    }
    let version = version_of(bytes)?;
    let kind = match bytes[2] {
        1 => Kind::Status,
        2 => Kind::Nominate,
        3 => Kind::Peer,
        4 => Kind::Request,
        _ => return Err(LinkError::Kind),
    };
    let len = match kind {
        Kind::Status => status_len(version),
        Kind::Nominate => NOMINATE_LEN,
        Kind::Peer => PEER_LEN,
        Kind::Request => {
            let count = bytes.get(HEADER..HEADER + 2).ok_or(LinkError::Length)?;
            let count = usize::from(u16::from_be_bytes([count[0], count[1]]));
            if count == 0 || count > REQUEST_MAX {
                return Err(LinkError::Field);
            }
            HEADER + 2 + count
        }
    };
    Ok((kind, version, len))
}

/// Decodes one link message. The codec checks the layout only: the caller admits link messages from its paired
/// local agent or owner process in the current host boot, and `until_us` and `read_at` are that host's
/// `CLOCK_BOOTTIME` microseconds.
///
/// # Errors
///
/// `Length` for a length outside the kind's layout, `Version`, `Kind`, `Field` for a byte outside its encoding,
/// and `Entry` for a status entry its codec refuses.
pub fn decode(bytes: &[u8]) -> Result<Message, LinkError> {
    let (kind, version, len) = expected(bytes)?;
    #[cfg(test)]
    let bytes = match tests::trailing() {
        true => bytes.get(..len).ok_or(LinkError::Length)?,
        false => bytes,
    };
    if bytes.len() != len {
        return Err(LinkError::Length);
    }
    let mut body = In { bytes, at: HEADER };
    match kind {
        Kind::Status => status(&mut body, version).map(|status| Message::Status(Box::new(status))),
        Kind::Nominate => {
            let shard = Shard::new(body.u32()).ok_or(LinkError::Field)?;
            let target = body.target(true)?.ok_or(LinkError::Field)?;
            Ok(Message::Inbound(Inbound::Nominate(Revalidated {
                shard,
                target,
                until_us: body.u64(),
            })))
        }
        Kind::Peer => {
            let present = match body.u8() {
                0 => false,
                1 => true,
                _ => return Err(LinkError::Field),
            };
            let read_at = body.optional(present)?;
            Ok(Message::Inbound(Inbound::Peer { read_at }))
        }
        Kind::Request => Request::new(&bytes[HEADER + 2..])
            .map(|request| Message::Inbound(Inbound::Request(request)))
            .ok_or(LinkError::Field),
    }
}

fn status(body: &mut In<'_>, version: u16) -> Result<Status, LinkError> {
    let (_, schema, entry, counts_frames) = status_form(version).ok_or(LinkError::Version)?;
    let held = tables(schema);
    let phase = usize::from(body.u8())
        .checked_sub(1)
        .and_then(|i| held.phases.get(i))
        .copied()
        .ok_or(LinkError::Field)?;
    let presence = body.u8();
    if presence & !PRESENT != 0 {
        return Err(LinkError::Field);
    }
    let ended = match usize::from(body.u8()) {
        0 => None,
        code => Some(*held.endings.get(code - 1).ok_or(LinkError::Field)?),
    };
    let shard = Shard::new(body.u32()).ok_or(LinkError::Field)?;
    let pid = body.u32();
    let incarnation = Incarnation::new(body.u64()).ok_or(LinkError::Field)?;
    let volume = VolumeId::from_field(&body.take()).ok_or(LinkError::Field)?;
    let (g, a) = (body.u64(), body.u32());
    let tenure = match presence & TENURE != 0 {
        true => Some((
            ShardGeneration::new(g).ok_or(LinkError::Field)?,
            ActivatedEpoch::new(a).ok_or(LinkError::Field)?,
        )),
        false if g == 0 && a == 0 => None,
        false => return Err(LinkError::Field),
    };
    let target = body.target(presence & TARGET != 0)?;
    let report_age_us = body.optional(presence & REPORT_AGE != 0)?;
    let read_age_us = body.optional(presence & READ_AGE != 0)?;
    let (io, completions, pending) = (body.u64(), body.u64(), body.u64());
    let sampled_us = body.optional(presence & SAMPLED != 0)?;
    let entry = entry(body, presence & ENTRY != 0, held)?;
    let other_version_frames = match counts_frames {
        true => body.u64(),
        false => 0,
    };
    Ok(Status {
        shard,
        volume,
        pid,
        incarnation,
        phase,
        tenure,
        target,
        report_age_us,
        read_age_us,
        io,
        completions,
        pending,
        other_version_frames,
        entry,
        sampled_us,
        ended,
    })
}

fn entry<const N: usize>(
    body: &mut In<'_>,
    present: bool,
    held: &'static Tables,
) -> Result<Option<VolumeEntry>, LinkError> {
    let bytes: [u8; N] = body.take();
    match present {
        true => {
            let entry = VolumeEntry::decode_in(&bytes, held).map_err(LinkError::Entry)?;
            match entry.ended_exit {
                None => Ok(Some(entry)),
                Some(_) => Err(LinkError::Field),
            }
        }
        false if bytes == [0; N] => Ok(None),
        false => Err(LinkError::Field),
    }
}

/// The word of [`Slots::superseded`]. Under Loom it is Loom's atomic, so the model's schedules hold its stale loads.
#[cfg(not(all(test, loom)))]
type Word = AtomicU64;
#[cfg(all(test, loom))]
type Word = loom::sync::atomic::AtomicU64;

/// `mutex`'s guard when no other thread holds it, after a panic of its last holder included.
fn try_hold<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The owner's untaken statuses: the owner thread writes them and the link side takes them. The cell holds two
/// slots, each under a lock of its own. A final status that follows its incarnation's statuses
/// ([`Agent::follows`]) waits in the second: that of a restart refused at a named check or in its lineage arm, and
/// that of a bring-up held on a warm load that ended `collided` or `metadata-failed`. Publishing to the second slot
/// preserves any untaken status in the first slot. Every other status waits in the first slot, where a publication
/// replaces an untaken one.
///
/// Two rules read both slots. A take gives the first slot's status ahead of the second's, so two takes give a status
/// of an incarnation and then its final status; [`StatusCell::take`] says when both come in one turn. A status
/// published to the first slot supersedes an earlier incarnation's pending final status, because the agent drops
/// that final status if it arrives after the later status (INCARNATION-ORDER in [`agent`](super::agent)): no take
/// that follows the publication gives it. A final status published behind a later incarnation's status is not
/// superseded: it waits for its take, and the agent drops it where it has received a status of a later incarnation
/// of the volume.
///
/// A take follows a publication only where something orders the two. Where nothing does, a take beside a publication
/// can give what it would have given ahead of it.
#[derive(Debug, Default, Clone)]
pub struct StatusCell(Arc<Slots>);

#[derive(Debug, Default)]
struct Slots {
    /// True while `first` holds an untaken status. Each side writes it while it holds `first`.
    full: AtomicBool,
    first: Mutex<Option<Status>>,
    /// True while `second` holds a final status. Each side writes it while it holds `second`.
    second_full: AtomicBool,
    second: Mutex<Option<Status>>,
    /// The incarnation below which the final status in `second` is superseded, 0 for none. A publication into the
    /// first slot that reads `second_full` true raises it while it holds `first`, whether or not it then gets
    /// `second`; one that reads it false has no final status to supersede. A publication of a final status clears it
    /// while it holds `second`. A call that looks at a held `second` drops a status below it there.
    ///
    /// The loads and stores are relaxed. The lock of `first`, or the clear of `full` that a take reads in its place
    /// (CROSS-SLOT-LOADS), orders a raise ahead of a take's load. A take that reads a value from before a raise
    /// without either is one that nothing orders behind the raising publication. It gives the final status where the
    /// first slot gave it none, as a take ahead of that publication does.
    superseded: Word,
    other_version: AtomicU64,
    gone: Mutex<Option<Gone>>,
    unsent: AtomicU32,
}

impl Slots {
    /// Drops the final status in the held `second` where a publication into the first slot superseded it.
    fn drop_superseded(&self, second: &mut Option<Status>) {
        let by = self.superseded.load(Ordering::Relaxed);
        second.take_if(|last| last.incarnation.get() < by);
        self.second_full.store(second.is_some(), Ordering::Relaxed);
    }
}

impl StatusCell {
    /// `publish` returns `false` while the other side holds the slot of `status`. Otherwise it stores `status`,
    /// replacing any untaken status of that slot, and returns `true`. The slot is chosen ahead of its lock. A
    /// publication into the first slot supersedes an earlier incarnation's final status in the second, and is
    /// accepted also where a take holds the second.
    pub fn publish(&self, status: Status) -> bool {
        let slots = &*self.0;
        if Agent::follows(&status) {
            let Some(mut second) = try_hold(&slots.second) else {
                return false;
            };
            *second = Some(status);
            slots.superseded.store(0, Ordering::Relaxed);
            slots.second_full.store(true, Ordering::Relaxed);
            return true;
        }
        let Some(mut first) = try_hold(&slots.first) else {
            return false;
        };
        *first = Some(status);
        slots.full.store(true, Ordering::Relaxed);
        #[cfg(test)]
        tests::between(tests::Between::FirstStored);
        if slots.second_full.load(Ordering::Relaxed) {
            let by = status.incarnation.get();
            slots.superseded.fetch_max(by, Ordering::Relaxed);
            #[cfg(test)]
            tests::between(tests::Between::Raised);
            if let Some(mut second) = try_hold(&slots.second) {
                slots.drop_superseded(&mut second);
            }
        }
        true
    }

    /// Whether a slot holds a status, as a poll. Read by the sole publisher of the cell after its own accepted
    /// publication, `false` shows that a take has followed that publication. Where the agent's caller took it, the
    /// agent receives it at the start of that turn, before the turn seals a report; a relay can take it and lose its
    /// frame. `true` can stand over a superseded final status, for which the next take gives nothing.
    pub fn waiting(&self) -> bool {
        self.0.full.load(Ordering::Relaxed) || self.0.second_full.load(Ordering::Relaxed)
    }

    /// Each call records one other-version status frame in the cell's count, which saturates at `u64::MAX`.
    pub fn count_other_version(&self) {
        let add = |count: u64| Some(count.saturating_add(1));
        let _ = (self.0.other_version).try_update(Ordering::Relaxed, Ordering::Relaxed, add);
    }

    /// Each take returns the other-version frame count accumulated since the previous take.
    pub fn take_other_version(&self) -> u64 {
        self.0.other_version.swap(0, Ordering::Relaxed)
    }

    pub fn leave(&self, gone: Option<Gone>) {
        *self.0.gone.lock().unwrap_or_else(PoisonError::into_inner) = gone;
    }

    pub fn gone(&self) -> Option<Gone> {
        *self.0.gone.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start_sent(&self) {
        self.0.unsent.store(0, Ordering::Relaxed);
    }

    pub fn start_ended_unsent(&self) {
        let add = |count: u32| Some(count.saturating_add(1));
        let _ = (self.0.unsent).try_update(Ordering::Relaxed, Ordering::Relaxed, add);
    }

    pub fn starts_rest(&self) {
        self.0.unsent.store(UNSTARTED, Ordering::Relaxed);
    }

    /// `unstarted` returns true after [`UNSTARTED`] consecutive starts end without sending a status. `starts_rest` sets
    /// the count directly to that threshold.
    pub fn unstarted(&self) -> bool {
        self.0.unsent.load(Ordering::Relaxed) >= UNSTARTED
    }

    /// `take` returns one status written since the last take that left the cell empty, the first slot's ahead of
    /// the second's. It returns `None` when the cell is empty or holds a superseded final status alone, when another
    /// call holds the slot that the status waits in, and when another call holds the first slot while a final status
    /// waits in the second. A call that loads two false flags returns without a lock, and a slot's flag clears on
    /// the take that empties the slot.
    ///
    /// The agent's caller takes twice in a turn and stops at the first `None`. Where both slots wait at the first
    /// take, the final status reaches the agent in that turn, behind the first slot's status, if it is still pending
    /// at the second take, no publication into the first slot came between the two, and neither take is refused a
    /// slot or misses a flag. Otherwise it may wait for a later take, as it may for a caller that takes once, unless
    /// another call takes it, a later final status replaces it or a successor's publication supersedes it first.
    ///
    /// The take tries the second slot where its flag reads true, and holds it to the end, ahead of its look at the
    /// first. A take that looked at the first slot ahead of that hold could find it empty, and then give the final
    /// status of an incarnation whose earlier status entered the first slot in between. A publication can hold the
    /// second slot against the take, and so can a take on the publisher's own thread, by which a park retracts its
    /// parked status: the take then gives the first slot's status, or nothing.
    ///
    /// A take that reads the first slot's flag false holds no lock of that slot, so a `Starting` publication beside
    /// it is accepted. One that read the flag true can find the slot emptied by a take on the publisher's thread. It
    /// refuses a publication for the length of its look, as every take of the first slot does.
    pub fn take(&self) -> Option<Status> {
        let slots = &*self.0;
        let waits = slots.second_full.load(Ordering::Relaxed);
        let mut second = waits.then(|| try_hold(&slots.second)).flatten();
        #[cfg(test)]
        tests::between(tests::Between::SecondTried);
        let full = slots.full.load(Ordering::Acquire);
        #[cfg(test)]
        tests::between(tests::Between::FullRead);
        let mut taken = None;
        if full {
            let mut first = try_hold(&slots.first)?;
            taken = first.take();
            // A take that reads this clear in place of the lock also reads the raises of `superseded` ahead of it.
            slots.full.store(false, Ordering::Release);
        }
        #[cfg(test)]
        tests::between(tests::Between::FirstLeft);
        let Some(second) = &mut second else {
            return taken;
        };
        slots.drop_superseded(second);
        if taken.is_none() {
            taken = second.take();
            slots.second_full.store(false, Ordering::Relaxed);
        }
        taken
    }

    /// Holds both slots as the other side would and shows the first slot's status, or where it has none the second's,
    /// a superseded one included; a test places a status through `publish`.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl std::ops::Deref<Target = Option<Status>> + '_ {
        struct Held<'a>([MutexGuard<'a, Option<Status>>; 2]);
        impl std::ops::Deref for Held<'_> {
            type Target = Option<Status>;
            fn deref(&self) -> &Option<Status> {
                &self.0[usize::from(self.0[0].is_none())]
            }
        }
        Held([&self.0.first, &self.0.second].map(|slot| slot.lock().unwrap()))
    }
}

/// The messages delivered to one owner process that its next drain takes.
#[derive(Debug)]
pub struct Inbox {
    /// True while `queue` holds a message. Each side writes it while it holds `queue`.
    waiting: AtomicBool,
    queue: Mutex<VecDeque<Inbound>>,
    /// Whether the nomination `queue` holds came by the supervisor's pipe (ROAD-SAID). Each side writes and
    /// reads it while it holds `queue`, so the relaxed orderings carry no order of their own.
    piped: std::sync::atomic::AtomicBool,
    /// The nomination the last [`Inbox::nomination`] gave, with its road, until [`Inbox::arrived`] takes it.
    /// The owner's thread alone holds it.
    taken: Mutex<Option<Arrival>>,
}

/// The road a nomination took into an inbox (ROAD-SAID).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Road {
    /// The pipe from the supervisor of the owner's process, whose agent gave the nomination back.
    SupervisorPipe,
    /// Every other road.
    Other,
}

impl std::fmt::Display for Road {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SupervisorPipe => "supervisor-pipe",
            Self::Other => "other",
        })
    }
}

/// A nomination that a wait took from its inbox, with the road it came by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    pub witness: Revalidated,
    pub road: Road,
}

impl Default for Inbox {
    fn default() -> Self {
        Self {
            waiting: AtomicBool::new(false),
            queue: Mutex::new(VecDeque::with_capacity(INBOX)),
            piped: std::sync::atomic::AtomicBool::new(false),
            taken: Mutex::new(None),
        }
    }
}

impl Inbox {
    /// `deliver` queues `message` and returns `true`, or returns `false` when [`INBOX`] messages wait or the owner
    /// thread holds the inbox. A nomination replaces a queued one that expires no later, and returns `true` without
    /// queueing when the queued one expires later, so the inbox holds the witness with the latest expiry. A
    /// nomination it queues is marked [`Road::Other`] (ROAD-SAID).
    pub fn deliver(&self, message: Inbound) -> bool {
        self.queued(message, Road::Other)
    }

    /// [`Inbox::deliver`] for the reader of the supervisor's pipe: a nomination it queues is marked
    /// [`Road::SupervisorPipe`] (ROAD-SAID).
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "the reader of the supervisor's pipe alone calls it"
        )
    )]
    pub(crate) fn piped(&self, message: Inbound) -> bool {
        self.queued(message, Road::SupervisorPipe)
    }

    fn queued(&self, message: Inbound, road: Road) -> bool {
        let Some(mut queue) = try_hold(&self.queue) else {
            return false;
        };
        let nominates = matches!(message, Inbound::Nominate(_));
        if let Inbound::Nominate(witness) = message {
            let later = |queued: &Inbound| matches!(queued, Inbound::Nominate(kept) if kept.until_us > witness.until_us);
            if queue.iter().any(later) {
                return true;
            }
            queue.retain(|queued| !matches!(queued, Inbound::Nominate(_)));
        }
        if queue.len() == INBOX {
            return false;
        }
        queue.push_back(message);
        if nominates {
            let piped = road == Road::SupervisorPipe;
            self.piped.store(piped, Ordering::Relaxed);
        }
        self.waiting.store(true, Ordering::Relaxed);
        true
    }

    /// `drain` passes every queued message to `each` in delivery order, and passes none while the link side holds
    /// the inbox. A call that loads a false flag returns without the lock. The flag clears after the last message,
    /// so a drain that `each` unwinds leaves the rest for the next drain.
    pub fn drain(&self, mut each: impl FnMut(Inbound)) {
        if !self.waiting.load(Ordering::Relaxed) {
            return;
        }
        let Some(mut queue) = try_hold(&self.queue) else {
            return;
        };
        while let Some(message) = queue.pop_front() {
            each(message);
        }
        self.waiting.store(false, Ordering::Relaxed);
    }

    /// Holds the inbox as the other side would.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl std::ops::Deref<Target = VecDeque<Inbound>> + '_ {
        self.queue.lock().unwrap()
    }

    /// `nomination` returns the latest queued nomination and discards the other queued messages; a waiting standby
    /// takes its nominations through it and has no use for a `Peer` or a `Request`. The nomination it returns
    /// stands with its road for [`Inbox::arrived`] (ROAD-SAID), in the place of one no call took.
    pub fn nomination(&self) -> Option<Revalidated> {
        let mut latest = None;
        self.drain(|message| {
            if let Inbound::Nominate(witness) = message {
                // The drain holds the queue here, so the road read is the one this nomination was queued by.
                let road = match self.piped.load(Ordering::Relaxed) {
                    true => Road::SupervisorPipe,
                    false => Road::Other,
                };
                latest = Some(Arrival { witness, road });
            }
        });
        let arrival = latest?;
        if let Some(mut taken) = try_hold(&self.taken) {
            *taken = Some(arrival);
        }
        Some(arrival.witness)
    }

    /// Takes the nomination the last [`Inbox::nomination`] gave, with the road it came by, once (ROAD-SAID).
    /// The owner's thread calls both, so neither call finds the other inside.
    pub fn arrived(&self) -> Option<Arrival> {
        try_hold(&self.taken)?.take()
    }
}

#[derive(Debug, Default)]
pub struct Link {
    pub status: StatusCell,
    pub inbox: Inbox,
}

#[cfg(all(test, loom))]
#[path = "link_model.rs"]
mod link_model;
#[cfg(test)]
#[path = "link_tests.rs"]
pub(crate) mod tests;
