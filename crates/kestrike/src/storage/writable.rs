//! The writable owner streams one attempt's records, one per extent, to the device through the volume, and publication requires every write of them to have succeeded.
//!
//! [`FillAttempt::reserve_storage`] consumes the attempt on every outcome.
//! It returns `Superseded` when the decision was made for other lengths or under a record format other than this storage's. An object of several extents is claimed through a builder: its whole charge is promised and every extent placed before the shard hold. [`FillAttempt::promise_storage`] starts that claim as a [`PlacingFill`], whose [`place`](PlacingFill::place) calls each place the extents one call's budget funds and whose [`reserve_storage`](PlacingFill::reserve_storage) runs the shard hold once every extent is placed, so a caller bounds each call's work and the placement spans calls; `FillAttempt::reserve_storage` drives the same owner to completion within its one budget.
//! Drained and geometry refusals precede the cutoff read, so `TornDown` and `Layout` are possible after close, as they are for the decision itself; the `MultipleExtents` refusal of a volume without a sequence arena follows it.
//! The extent claim follows [`Storage::reserve`], or for an object of several extents [`Storage::promise`] and its placements, outside the shard hold and shares the caller's budget.
//! Each placement of an object of several extents reads the volume's readiness word under the pool gate before it writes, as the claim and the promise do, so a placement after the volume's close or a withdrawal, which move that word, places nothing; a waiting placement's proven no-run `PayloadFull` precedes that read and claims nothing, so after either event the placement meets the word's refusal at its first retry that takes the gate: `Closed` while the readiness reads `Withheld` or `Closed`, and otherwise `Withdrawn` after a withdrawal of the serving authority.
//! The shard gate is then taken within the caller's tries; under it the cutoff is read once more, in the hold's one read of it, and the readiness word too for a placement completed in an earlier call, and the record is revalidated: it must still carry this attempt's serial, undeparted and unrevoked, and this attempt's key.
//! Before the shard gate the key's fingerprint is routed again; a route to a shard other than the record's returns `Superseded`.
//! An installation-state mismatch (`index.hasher.installed() != record.installed`) at that route returns `Superseded`.
//! After the record check, under the same hold, the `place_claim` module claims the key's index place, one pending pair and one additional key against `V + P_index <= N`, and two `Shared` lease credits, the publisher's and the terminal read right's, and the record's place word names the place; a refused claim takes none of them.
//! The same hold marks the record's row upload-granted with the allocation and both lengths, so a follower may join the fill from then on.
//! No gate is held while another is taken.
//! `Storage::close` stores the admission cutoff and leaves the readiness word, the one admission state a placement reads, so a placement after it can still take units, those of a slot that service returned under the close included. The placed object gets its writable owner only from the shard hold's revalidation: at the hold's cutoff read it refuses `Closed`, ahead of the place claim and of every device write, and a refusal of it ahead of that read (`Superseded`, `TornDown`, `BudgetExhausted` or `Contended`) leaves the fill with no writable owner and no device write as well.
//!
//! A refusal after the extent was claimed disposes of the extent first: the unwritten extent cancels, which returns it at once when the pool gate is free and otherwise records the abandonment for service, and only afterwards does the record depart, so a disposal panic there keeps the record occupied exactly as it does for an abort.
//! A newer attempt on the same key holds another record under another serial, so neither the disposal nor the departure can reach it.
//! A panic in the revalidation itself leaves the claimed extent charged and the record occupied, as a forgotten owner does, and finalization blocks on both.
//! A panic in the extent claim or the promise, under the pool gate, leaves the record occupied as well.
//!
//! [`WritableFill::receive`] takes the payload, metadata then body, as a stream, in pieces of any size.
//! An object of several extents streams each extent's record in order, each extent's locator read from its sequence's block under a quiet pool gate try, a later extent's once the previous extent's header segment was accepted; a busy gate refuses `TableFull`.
//! Each record is its header's bytes, then the extent's part of the payload, padded to the unit, cut into segments of `S` bytes, the length of the volume's write command, or the length its read commands meet (READ-EDGES in the volume's `read` module) where a record of one extent leaves as lists: segment `k` is record bytes `[k * S, (k + 1) * S)`, the last one ending at the extent's end.
//! The first segment's buffer holds the header's bytes and the extent's first payload bytes and stays staged until the extent's last payload byte arrives; each later segment's buffer submits once it is full or the record is complete, so the fill holds at most two buffers outside the table.
//! [`Owner::start`](crate::net::Owner::start) refuses a receive-write pool that the first segments of its fills can occupy whole, because a later segment takes its buffer from that pool.
//! Copying folds each chunk's crc32c, over its record-aligned window, with the volume's mechanism, and stores it in the first buffer's chunk table.
//! For an input of at least `DERIVE_MIN` bytes that [`WritableFill::receive_verified`] takes with its verified crc32c, the fill copies each run of the input within one chunk that is at least as long as the input after it and derives that run's register from the crc32c; the chunk checksums it stores are the ones the fold stores.
//! `receive_verified` folds the copied bytes when the fragment is shorter than `DERIVE_MIN` or arrives in several parts, and returns `Refuted` when they do not have the fragment's crc32c.
//! When an extent's last payload byte arrives the fill encodes its header, carrying the key, the allocation's slot and incarnation, the volume's session, the object's cache version, the extent's index and payload offset and the whole lengths, with its context and header crc32c, into the first buffer and submits that buffer last: its chunk table needs every checksum.
//! Each command carries only bytes from its record.
//! [`WritableFill::lend`] takes one device reference per payload chunk. For each lent chunk, the fill stores the caller's crc32c as the checksum. The command reads the segment-buffer prefix, the lent chunks in order, then the segment-buffer suffix.
//! A lent piece stays owed until [`WritableFill::verified`] counts it. On a volume that sends ahead ([`Volume::sends_ahead`]), the fill can submit an extent's header segment with pieces owed if it can retain the segment's chunk checksums for later verification. Other volumes stage the header segment until verification counts every lent piece.
//! `publish` requires every unit of every extent to reach a successful terminal state, [`WritableFill::verified`] to count every lent piece, and the fill to remain unrefuted.
//! Each segment submit first debits the caller's budget for one write command, one operation and the segment's aligned bytes; a short budget refuses `Budget` before the submit.
//! A refused submit leaves its buffer staged with the fill, copies nothing further, and leaves the set, the token map and the slot's count as they were; the next `receive`, with or without new bytes, retries it first.
//!
//! Revocation forbids publication and further receives: the revoking invalidation refunds the place, and a revoked owner keeps its extent, its record and its credits and disposes of them when it ends.
//! [`WritableFill::fail`] records a typed failure in the row before the owner's end, so its followers report that failure; an abort or a drop records none.
//! Close refuses new receives, reservations and publications. The owner keeps its extent and record, and abort and drop still dispose of them.
//!
//! [`WritableFill::abort`] consumes the owner; dropping it is the bounded fallback with no source, shard or grace waiting.
//! Both first dispose of the reservation through its own owner path, cancelling an extent no write was submitted for whose slot counts no right, or abandoning a written one or one whose slot counts a right, and only afterwards depart the record with the owner's final `Release` access; staged buffers return to their pool and both credits return at once, and the service pass that releases the departed record refunds its place.
//! A write still outstanding keeps its right in the slot's count, so service holds the abandoned extent until the write's terminal or, for a submit whose driver call unwound, the proven stop, and the volume frees the write set there.
//! A panic in the disposal leaves the record occupied and undeparted, so finalization blocks on it instead of a record freeing while its extent's fate is unknown.
//! An abandonment made while the pool gate is busy parks the slot, and a park that finds the slot word malformed or naming another incarnation leaves the slot to no one, so the record stays occupied and undeparted then too.
//!
//! The owner holds receive-write buffers, so it is neither `Send` nor `Sync`: it stays on the thread that reserved it.
//!
//! Compile-fail examples reject cloning, sharing, moving to another thread, reservation escape, owner reuse, and reusing a consumed attempt.
//!
//! ```compile_fail,E0599
//! # use kestrike::storage::*;
//! # fn f(fill: WritableFill<'_, '_, LinuxPlatform>) {
//! let _twin = fill.clone();
//! # }
//! ```
//!
//! ```compile_fail,E0277
//! # use kestrike::storage::*;
//! fn shared<T: Sync>(_: &T) {}
//! # fn f(fill: WritableFill<'_, '_, LinuxPlatform>) {
//! shared(&fill);
//! # }
//! ```
//!
//! ```compile_fail,E0277
//! # use kestrike::storage::*;
//! fn requires_send<T: Send>(_: T) {}
//! # fn f(fill: WritableFill<'_, '_, LinuxPlatform>) {
//! requires_send(fill);
//! # }
//! ```
//!
//! ```compile_fail,E0616
//! # use kestrike::storage::*;
//! # fn f(fill: WritableFill<'_, '_, LinuxPlatform>) {
//! let escaped = fill.reservation;
//! # }
//! ```
//!
//! ```compile_fail,E0382
//! # use kestrike::storage::*;
//! # fn f<'s, 'a, D: Disk>(mut fill: WritableFill<'s, 'a, LinuxPlatform>, volume: &mut Volume<'s, 'a, LinuxPlatform, D>, budget: &mut WorkBudget) {
//! fill.abort();
//! let _ = fill.receive(volume, &[1], budget);
//! # }
//! ```
//!
//! ```compile_fail,E0382
//! # use kestrike::storage::*;
//! # fn f(attempt: FillAttempt<'_, LinuxPlatform>, admitted: Admitted, budget: &mut WorkBudget) {
//! let _first = attempt.reserve_storage(admitted, Some(1), Some(1), 3, budget);
//! let _second = attempt.reserve_storage(admitted, Some(1), Some(1), 3, budget);
//! # }
//! ```
//!
//! Stable rustdoc does not check the error codes above; they record the intended causes for a reader, and `cargo +nightly test --doc` verifies them.

use std::mem::ManuallyDrop;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use super::admission::Admitted;
use super::allocation::{AllocationId, ExtentReservation};
use super::attempt::{AttemptRecord, CacheVersion, FillAttempt, FillHold, depart_word};
use super::budget::{BudgetExhausted, BudgetShort, WorkBudget, WorkKind};
use super::builder::{Builder, PromiseError};
use super::completed::{CompleteError, Completed};
use super::device::{Buffer, Disk, IO_UNIT, LIST_HOLDS, NicHold, RefusalReason, SubmitRefusal};
use super::extent::ExtentLocator;
use super::fill::{self, FillSerial, Record};
use super::kept::{KeptBytes, KeptTail};
use super::layout::{AllocationLayout, LayoutError, ObjectGeometry, object_geometry};
use super::os::Platform;
use super::owner::Storage;
use super::place_claim::{self, return_credits, return_fill_credits};
use super::portable::PortableExpiry;
use super::probe::{self, Primitive};
use super::publish::{Refusal, Tables, take_gate};
use super::record::{
    Crc32c, ExtentPosition, RecordIdentity, RecordLayout, RunningCrc, put_chunk_crc, seal_header,
    stored_chunk_crc,
};
use super::reserve::ReserveError;
use super::row::FillFailure;
use super::tables::Naming;
use super::tail_page::{ROW_BYTES, TailPromise};
use super::volume::{Volume, WriteProgress, WriteSet};
use crate::index::{Key, Prefetch, RouteError, ShardIndex};

/// Refusals of a FILL's reservation. Every variant that [`FillAttempt::reserve_storage`], [`FillAttempt::promise_storage`] or [`PlacingFill::reserve_storage`] returns consumes the attempt, and an extent claimed before the refusal was returned or parked for service before the record departed. The two history causes are the answers of [`Storage::admits_fill_record`], which a placement of several extents asks ahead of its shard hold, and `HistoryFull` is the answer of [`Storage::admits_prepare`] as well, which a PUT's first PREPARE asks ahead of its claim, alone: those calls hold no attempt and claim nothing, so their caller ends the attempt or the placement it holds, and no storage-level fill returns either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillReserveError {
    Withdrawn,
    /// The storage is drained.
    TornDown,
    /// The lengths cannot be laid out under the live root's caps, or name an
    /// object of several extents on a volume without a sequence arena
    /// (`MultipleExtents`).
    Layout(LayoutError),
    /// Admission is closed, or the attached volume's attempt is withheld or closed.
    Closed,
    /// The attached volume is bootstrapping (running its Register, Acquire and Report gate, reading root slots, writing RESET roots, or waiting for a format) or awaiting replay reaching `Live`.
    Bootstrapping,
    /// The budget could not pay for a gate try, the update, a slot take, the extent search, the place's hash pass, the record visit, the key comparison, the credit attempt or the chain walk.
    BudgetExhausted,
    /// The pool gate was busy or poisoned, every paid shard gate attempt found it busy or poisoned, the attempt allowance was zero, or the lease credit's bounded compare-exchange ran out of attempts.
    Contended,
    /// Every slot is filling, resident, retired or quarantined.
    ObjectSlotsFull,
    /// No free run of the volume holds the layout's units or an extent of
    /// the object's, or the sequence arena holds no block for its extents.
    PayloadFull,
    /// The layout's charged units plus the clean reserve `R` and the escrow
    /// `U` of units promised to builders exceed the volume's free units; the
    /// attempt claimed no slot or extent.
    CleanReserve,
    /// The retired charge reached the volume's allowance `T`; the attempt
    /// claimed no slot or extent, and an incumbent stays current.
    RetiredPressure,
    WritesFailed,
    /// The decision was made for other lengths or under another record format, the key's fingerprint routes to a shard other than the record's or to no enabled shard, or the record no longer carries this attempt's unrevoked serial and key.
    /// An installation-state mismatch (`index.hasher.installed() != record.installed`) supersedes the attempt.
    Superseded,
    /// The shard's fill table, chain, free stack or sequence is malformed; the gate is poisoned.
    Corrupt,
    /// The key's chain has no place for the object, `N` is reached or the shard is terminal; the attempt holds no place and no credit, and its extent was disposed of.
    IndexFull,
    /// Fewer than two lease credits are free, so the publisher's lease or the terminal read right has none; the attempt holds no place and no credit, and its extent was disposed of.
    LeaseLimit,
    /// At the shard hold of a placement of several extents alone: the tenure's suffix log is required and has not opened, or the widest record for the fill's count of extents, a REPLACE, would end at or past the log's reserved end or its certified end plus the uncertified allowance, where that end lies below the log's capacity. A PUT's first PREPARE reads each of these states as the journal's room and refuses nothing under this cause. The tenure's open, or the end of the capture pass that holds the log, clears the first; behind an open that stopped ahead of the log's opening, nothing clears it for the rest of the tenure. A store step that raises the end clears the others, and the duties submit a step only while the tenure's open reads opened: behind an open that stopped, both ends stand for the rest of the tenure.
    HistoryUnready,
    /// The widest record for the fill's count of extents, a REPLACE, would end at or past the bound of the tenure's suffix log, at a PUT's first PREPARE or at the shard hold of a placement of several extents, or, at such a shard hold alone, at or past the capacity the log holds, which a PREPARE reads as the journal's room. The bound is `J` blocks from the log's start for a log that does not turn, the capacity it had, where that lies higher, for one whose ring ended, and `LSN_LIMIT + 1` for a log that turns (`SuffixLog::exhausted`). A new tenure clears the bound of a log that does not turn or whose ring ended; nothing clears the bound of a log that turns. A store step clears the capacity once a settled checkpoint publication raised the floor, while the tenure's open reads opened: on a log that turns each such floor raises the capacity to the floor plus `J`, and on one that does not, only while the floor stood below the log's start.
    HistoryFull,
}

impl From<ReserveError> for FillReserveError {
    fn from(error: ReserveError) -> Self {
        match error {
            ReserveError::TornDown => Self::TornDown,
            ReserveError::Layout(error) => Self::Layout(error),
            ReserveError::Closed => Self::Closed,
            ReserveError::BudgetExhausted => Self::BudgetExhausted,
            ReserveError::Gate(_) => Self::Contended,
            ReserveError::ObjectSlotsFull => Self::ObjectSlotsFull,
            ReserveError::PayloadFull => Self::PayloadFull,
            ReserveError::CleanReserve => Self::CleanReserve,
            ReserveError::RetiredPressure => Self::RetiredPressure,
            ReserveError::WritesFailed => Self::WritesFailed,
            ReserveError::Bootstrapping => Self::Bootstrapping,
            ReserveError::Withdrawn => Self::Withdrawn,
        }
    }
}

impl From<BudgetExhausted> for FillReserveError {
    fn from(_: BudgetExhausted) -> Self {
        Self::BudgetExhausted
    }
}

impl From<Refusal> for FillReserveError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::BudgetExhausted => Self::BudgetExhausted,
            Refusal::Contended | Refusal::Poisoned => Self::Contended,
            Refusal::Corrupt => Self::Corrupt,
        }
    }
}

/// Refusals of [`WritableFill::receive`]; each copies no byte of the input, and a submit the refusal names leaves its buffer staged and the set, the token map and the slot's count as they were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveError {
    /// The input runs past the payload's remaining length.
    LengthExceeded,
    /// No receive-write buffer is free.
    PoolExhausted,
    /// The command table, its quarantine, the fills' write share or the
    /// device queue is full, or the pool gate an extent's locator is read
    /// under is busy.
    TableFull,
    /// Admission or the volume is closed; the owner keeps its extent and record for abort.
    /// A later receive returns `Closed` if publication returned the fill bound or an `Incomplete` refusal ended the fill.
    Closed,
    /// The volume has yet to open: its bootstrap has persisted neither both RESET roots nor a warm
    /// load's allocation-readiness commit.
    Bootstrapping,
    /// The volume is lost.
    Lost,
    /// The table or the device refused the command for good while the volume stays live; the segment stays staged.
    Refused(super::device::Refusal),
    /// An invalidation revoked the attempt, so the record can never publish.
    Revoked,
    /// The volume belongs to another storage, whose slot table and device the fill's extent does not name.
    ForeignVolume,
    /// The segment's write command exceeds the caller's budget.
    Budget(BudgetShort),
    /// [`WritableFill::refuted`] marked a CRC32C mismatch for a lent piece; the fill rejects further input.
    Refuted,
    /// While a lent piece awaits [`WritableFill::verified`], the fill accepts further payload only through [`WritableFill::lend`].
    Owed,
}

impl ReceiveError {
    /// Classifies a refused write submit: a busy table or device queue is `TableFull`, closed admission `Closed`, a refusal on a lost volume `Lost`, and any other `Refused`.
    fn of_submit(refusal: super::device::Refusal, lost: bool) -> Self {
        use super::device::Refusal as Submit;
        match refusal {
            Submit::TableFull { .. }
            | Submit::Device(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                ..
            }) => Self::TableFull,
            Submit::Closed => Self::Closed,
            _ if lost => Self::Lost,
            refusal => Self::Refused(refusal),
        }
    }
}

/// The exclusive owner of one attempt's object, one extent or a sequence, while its records are written.
#[must_use = "a dropped fill disposes of its extent and departs its record; call abort() to end it deliberately"]
pub struct WritableFill<'s, 'a, P: Platform> {
    storage: &'s Storage<P>,
    record: AttemptRecord<'s>,
    /// Disposed of in place before the record departs, so the departure never runs while the extent's fate is unknown.
    reservation: ManuallyDrop<ExtentReservation<'s, P>>,
    lineage: u32,
    /// Payload bytes received so far, metadata then body.
    received: u64,
    /// The whole object's lengths, units and extent count.
    object: Object,
    /// The extent the fill writes now.
    extent: Extent,
    /// The write set and its staged buffers, from the first `receive` on.
    staging: Option<Staging<'a>>,
    /// Whether the last `receive` returned `Ok` after a submit it made was refused, for the call's budget or by the volume.
    submit_refused: bool,
    /// Payload bytes [`lend`](Self::lend) took with a stated checksum.
    stated: u64,
    /// The bytes of `stated` that [`verified`](Self::verified) counted.
    checked: u64,
    /// The chunk of the oldest piece owed, while `stated` exceeds `checked`.
    check: u32,
    /// [`lend`](Self::lend) caches [`Volume::sends_ahead`] on the first call that passes the refutation and fragment-length checks.
    ahead: Option<bool>,
    /// Whether the admission that [`offered`](Self::offered) passed for an earlier piece of this call stands for the next piece. On a fill that sends ahead, a piece that ends a segment and a copied piece clear it.
    admitted: bool,
    refuted: bool,
    kept: KeptTail,
    promise: Option<TailPromise<'s>>,
    /// `bound` is zero while the reservation owns a filling slot. After a bind, the slot is resident and `bound` counts the credits the fill must return.
    pub(super) bound: u8,
    pub(super) busy: bool,
    /// Whether the extent, the record and the credits left this owner: to a publication in place, or by its disposal. Every later end does nothing.
    pub(super) spent: bool,
}

#[derive(Clone, Copy)]
enum Given {
    Verified(Part),
    Stated(u32),
}

/// `checksum` is the crc32c of a whole fragment. In that fragment, `taken` bytes precede the input and `behind` bytes follow it.
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub checksum: u32,
    pub taken: usize,
    pub behind: usize,
}

/// The second segment's run holds this many unsent pieces. If listing fails, the optional pair carries the rejected piece and its checksum.
type Unsent<'a> = (usize, Option<(NicHold<'a>, u32)>);

/// The object a fill writes: its whole `metadata_len` and `body_len` and
/// its geometry.
#[derive(Debug, Clone, Copy)]
struct Object {
    lengths: (u32, u32),
    geometry: ObjectGeometry,
    /// Units of every extent of the object.
    units: u32,
}

/// The extent a fill writes: its index, the payload offset of its first
/// byte, and its record's layout.
#[derive(Debug, Clone, Copy)]
struct Extent {
    index: u32,
    offset: u64,
    layout: RecordLayout,
}

impl Object {
    /// The object `layout`, a reservation's layout of its first extent,
    /// belongs to, under `record`.
    fn of(layout: &AllocationLayout, record: &super::record::ValidRecordConfig) -> Self {
        let lengths = (layout.record().metadata_len(), layout.record().body_len());
        let len = u64::from(lengths.0) + u64::from(lengths.1);
        let geometry = ObjectGeometry::new(len, record)
            .expect("a reservation's lengths lie within the object limit");
        let units = match geometry.extents() {
            1 => layout.record().record_units() as u32,
            _ => geometry.total_units() as u32,
        };
        debug_assert_eq!(u64::from(units), geometry.total_units());
        Self {
            lengths,
            geometry,
            units,
        }
    }

    fn payload_len(&self) -> u64 {
        u64::from(self.lengths.0) + u64::from(self.lengths.1)
    }

    fn units(&self) -> u32 {
        self.units
    }

    /// Extent `index`: the payload it covers and its record's layout.
    fn extent(&self, record: &super::record::ValidRecordConfig, index: u32) -> Extent {
        let coverage = self.geometry.coverage(index);
        Extent {
            index,
            offset: coverage.start,
            layout: record.extent_layout(
                self.lengths.0,
                self.lengths.1,
                coverage.end - coverage.start,
            ),
        }
    }
}

/// A fill's write set, the buffers it stages and the chunk checksum in progress.
struct Staging<'a> {
    set: WriteSet,
    /// The extent the staged segments belong to.
    locator: ExtentLocator,
    first: First<'a>,
    /// The later segment being filled, or full and waiting for its submit.
    current: Option<Buffer<'a>>,
    /// The segment holding the last payload byte received; 0 before the first.
    /// A staged `current` buffer is this segment's.
    index: u64,
    /// The chunk whose checksum `running` folds.
    chunk: u32,
    /// `rest` stores the register, folded from zero, that the current fragment's untaken bytes must have.
    rest: u32,
    /// The payload byte where `chunk` ends; unchanged once every chunk is folded.
    chunk_end: u64,
    running: RunningCrc,
    lent: [Run; 2],
    /// The chunk checksum words of a header segment that left with pieces owed.
    sums: [u32; SUMS],
    tail: Tail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    Within,
    Owed,
    Joined,
}

#[derive(Clone, Copy, Default)]
struct Run {
    at: u32,
    len: u32,
}

impl<'a> Staging<'a> {
    /// The staging of an extent whose record has `layout`, at `locator`,
    /// with `first` for its header segment, under the write set `set`.
    fn new(
        set: WriteSet,
        locator: ExtentLocator,
        first: Buffer<'a>,
        layout: &RecordLayout,
        crc: Crc32c,
    ) -> Self {
        Self {
            set,
            locator,
            first: First::Filling(first),
            current: None,
            index: 0,
            chunk: 0,
            rest: 0,
            chunk_end: layout.chunk(0).map_or(0, |range| range.end),
            running: crc.start(),
            lent: [Run::default(); 2],
            sums: [0; SUMS],
            tail: match u64::from(locator.len_units()) < layout.record_units() {
                true => Tail::Owed,
                false => Tail::Within,
            },
        }
    }

    /// Sealing the header segment preserves its CRC32C for `chunk` so the fill can verify an outstanding piece.
    fn sum(&self, layout: &RecordLayout, chunk: u32) -> u32 {
        match &self.first {
            First::Filling(first) => stored_chunk_crc(first.bytes(), layout, chunk),
            First::Sealed(_) | First::Submitted => self.sums[chunk as usize],
        }
    }
}

/// The chunk count of the longest one-extent record at the shortest chunk length.
const SUMS: usize = 62;

/// Segment 0's buffer, which holds the record's header.
enum First<'a> {
    /// The payload is still arriving.
    Filling(Buffer<'a>),
    /// The header is encoded and submission awaits acceptance; retries
    /// submit the buffer unchanged.
    Sealed(Buffer<'a>),
    Submitted,
}

impl<P: Platform> std::fmt::Debug for WritableFill<'_, '_, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WritableFill")
            .field("shard", &self.record.shard)
            .field("serial", &self.record.serial.get())
            .field("id", &self.reservation.id())
            .field("received", &self.received)
            .finish_non_exhaustive()
    }
}

impl<'s, P: Platform> FillAttempt<'s, P> {
    /// Reserves exclusive write access to every extent of an object of `metadata_len` followed by `body_len` bytes, subject to `admitted`, with at most `tries` shard-gate attempts.
    /// `budget` is charged one coordination attempt per gate try, the claim's update, slot takes and extent search, the hash pass of the key's route, and the record visit, key comparison, credit attempt and chain walk of the revalidation; the module documentation gives the order.
    /// An object of several extents claims through [`Storage::promise`] and [`Builder::place`](super::Builder::place) instead of the one-extent claim: the budget is charged the promise's try, update, slot take and block allocation, then one [`place_steps`](super::Builder::place_steps) per extent placed, all within this one call.
    ///
    /// # Errors
    ///
    /// [`FillReserveError`]; every variant consumes the attempt and departs its record, and an extent claimed before the refusal is returned or parked for service before the departure.
    // Forced inline, as `claim` and `revalidate` are: out of line, the allocation and then this owner return through memory, written as words and read back by wider moves that wait for the store buffer to drain; inlined, the owner stays in registers.
    #[inline(always)]
    pub fn reserve_storage<'a>(
        self,
        admitted: Admitted,
        metadata_len: Option<usize>,
        body_len: Option<usize>,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<WritableFill<'s, 'a, P>, FillReserveError> {
        // A kept attempt dropped here departs its record.
        self.reserve_or_keep(admitted, metadata_len, body_len, tries, budget)
            .map_err(|(error, _)| error)
    }

    /// An owner that waits for a free run uses `reserve_or_keep` to retain the attempt across retries.
    #[inline(always)]
    pub fn reserve_or_keep<'a>(
        self,
        admitted: Admitted,
        metadata_len: Option<usize>,
        body_len: Option<usize>,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<WritableFill<'s, 'a, P>, (FillReserveError, Option<Self>)> {
        if admitted.extents() > 1 {
            return self
                .reserve_sequence(admitted, metadata_len, body_len, tries, budget)
                .map_err(|error| (error, None));
        }
        let storage = self.storage();
        let fingerprint = self.fingerprint();
        // From here on the record is plain data with no destructor, so a claim that unwinds under the pool gate leaves it occupied, a refused claim departs it through the explicit step below, and a later refusal departs it only after the extent's disposal, whose panic leaves it occupied.
        let record = self.into_record();
        let claimed = claim(
            storage,
            admitted,
            fingerprint,
            metadata_len,
            body_len,
            budget,
        );
        // Held without a destructor, like the record, so no unwinding path drops it by address; a refusal disposes of it explicitly, and a panic in the revalidation leaves the extent charged and the record occupied.
        let (reservation, promise) = match claimed {
            Ok((reservation, promise)) => (ManuallyDrop::new(reservation), promise),
            Err(
                refusal @ (FillReserveError::PayloadFull
                | FillReserveError::CleanReserve
                | FillReserveError::RetiredPressure
                | FillReserveError::ObjectSlotsFull
                | FillReserveError::Contended),
            ) => {
                let kept = Self::from_record(storage, record);
                return Err((refusal, Some(kept)));
            }
            Err(error) => {
                record.depart();
                return Err((error, None));
            }
        };
        revalidated(
            storage,
            record,
            (reservation, promise),
            ReadinessRead::Skipped,
            tries,
            budget,
        )
        .map_err(|error| (error, None))
    }

    /// [`reserve_storage`](Self::reserve_storage) for an object of several
    /// extents: the whole placement within this one budget, then the shard
    /// hold. A budget that funds the promise and some placements but not
    /// the rest refuses `BudgetExhausted` with every placed extent returned;
    /// [`promise_storage`](Self::promise_storage) spreads the placement over
    /// calls instead.
    #[cold]
    #[inline(never)]
    fn reserve_sequence<'a>(
        self,
        admitted: Admitted,
        metadata_len: Option<usize>,
        body_len: Option<usize>,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<WritableFill<'s, 'a, P>, FillReserveError> {
        let mut placing = self.promise_storage(admitted, metadata_len, body_len, budget)?;
        loop {
            match placing.place(budget) {
                Ok(true) => return placing.reserve_storage(tries, budget),
                Ok(false) => {}
                Err(error) => {
                    placing.abort();
                    return Err(error);
                }
            }
        }
    }

    /// Promises the whole charge of an object of several extents, `metadata_len` followed by `body_len` bytes, subject to `admitted`, as a [`PlacingFill`] that places the extents over later calls.
    /// `budget` is charged the geometry and decision checks, then the promise's gate try, update, slot take and block allocation.
    ///
    /// # Errors
    ///
    /// [`FillReserveError`] in the order `claim`'s checks run: `TornDown`, `Layout`, `Superseded`, `Closed`, `Bootstrapping` while the attached volume's readiness is `Loading`, `Loaded` or `Replaying`, or `Detached` while its attach gate runs, `Closed` while it is `Withheld` or `Closed`, `Layout(MultipleExtents)` on a volume without a sequence arena, then the promise's refusals, `PayloadFull` for a sequence arena without a free block. Every variant consumes the attempt and departs its record.
    ///
    /// # Panics
    ///
    /// If `admitted` admits one extent, which [`reserve_storage`](Self::reserve_storage) claims.
    pub fn promise_storage(
        self,
        admitted: Admitted,
        metadata_len: Option<usize>,
        body_len: Option<usize>,
        budget: &mut WorkBudget,
    ) -> Result<PlacingFill<'s, P>, FillReserveError> {
        assert!(
            admitted.extents() > 1,
            "an object of one extent is reserved, not promised"
        );
        let storage = self.storage();
        let ((live, _), geometry, lengths) =
            admitted_geometry(storage, admitted, metadata_len, body_len)?;
        // A volume without a sequence arena holds objects of one extent.
        if !live.image.tables.has_arena() {
            return Err(FillReserveError::Layout(LayoutError::MultipleExtents {
                extents: geometry.extents(),
            }));
        }
        // Held without its destructor across the promise, so a promise that unwinds under the pool gate leaves the record occupied, as an unwound claim does; both outcomes take the attempt back.
        let attempt = ManuallyDrop::new(self);
        match storage.promise(Some(lengths.0), Some(lengths.1), budget) {
            Ok(builder) => Ok(PlacingFill {
                builder: ManuallyDrop::new(builder),
                attempt: Some(ManuallyDrop::into_inner(attempt)),
                lengths,
            }),
            Err(error) => {
                drop(ManuallyDrop::into_inner(attempt));
                Err(promise_refusal(error))
            }
        }
    }
}

/// A placement's attempt lent across a pool gate hold. [`PlacingFill::place`] and [`PlacingFill::retry`] forget the guard on return; an unwind drops it, which turns the attempt into its record, plain data with no destructor, so the record stays occupied and undeparted.
struct KeepOnUnwind<'r, 's, P: Platform>(&'r mut Option<FillAttempt<'s, P>>);

impl<P: Platform> Drop for KeepOnUnwind<'_, '_, P> {
    fn drop(&mut self) {
        if let Some(attempt) = self.0.take() {
            attempt.into_record();
        }
    }
}

/// Whether a revalidation under the shard gate reads the readiness word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadinessRead {
    /// The revalidation leaves the word unread: a one-extent claim read it under the pool gate in the same call, and a publication serves a fill granted its hold earlier.
    Skipped,
    /// The revalidation reads the word: the shard hold of a placement completed in an earlier call.
    Read,
}

/// Takes the shard hold for `record` and builds the owner of `reservation`, or disposes of the reservation and departs the record.
// Forced inline, as `reserve_storage` is, so the one-extent owner returns in registers.
#[inline(always)]
fn revalidated<'s, 'a, P: Platform>(
    storage: &'s Storage<P>,
    record: AttemptRecord<'s>,
    (reservation, promise): (
        ManuallyDrop<ExtentReservation<'s, P>>,
        Option<TailPromise<'s>>,
    ),
    readiness: ReadinessRead,
    tries: usize,
    budget: &mut WorkBudget,
) -> Result<WritableFill<'s, 'a, P>, FillReserveError> {
    #[cfg(test)]
    if let Ok(Some(interpose)) = INTERPOSE_BEFORE_REVALIDATION.try_with(|hook| hook.take()) {
        interpose(storage.closed());
    }
    let layout = reservation.layout();
    let lengths = (layout.record().metadata_len(), layout.record().body_len());
    match revalidate(
        storage,
        &record,
        reservation.id(),
        lengths,
        readiness,
        tries,
        budget,
    ) {
        // The owner is built once, in the caller's slot, only for a reservation that succeeds.
        Ok(()) => {
            let object = Object::of(&layout, &storage.record);
            // A reservation is laid out for its object's first extent.
            let extent = Extent {
                index: 0,
                offset: 0,
                layout: *layout.record(),
            };
            debug_assert!(
                layout.is_member() || extent.layout == object.extent(&storage.record, 0).layout
            );
            let kept = match object.geometry.extents() {
                1 => {
                    let most = match layout.is_member() {
                        true => ROW_BYTES,
                        false => storage.pool().kept().1,
                    };
                    KeptTail::of(extent.layout.record_len(), object.units(), most)
                }
                _ => KeptTail::of(0, 0, KeptBytes::NONE),
            };
            Ok(WritableFill {
                lineage: reservation.lineage,
                storage,
                record,
                reservation,
                received: 0,
                object,
                extent,
                staging: None,
                submit_refused: false,
                stated: 0,
                checked: 0,
                check: 0,
                ahead: None,
                admitted: false,
                refuted: false,
                kept,
                promise,
                bound: 0,
                busy: false,
                spent: false,
            })
        }
        Err(error) => {
            // Disposal precedes departure, as at the owner's end; a disposal whose park found the slot word malformed or naming another incarnation leaves the record occupied.
            if ManuallyDrop::into_inner(reservation).dispose() {
                record.depart();
            }
            Err(error)
        }
    }
}

/// An attempt whose object of several extents is promised and being placed: the escrow holds the unplaced charge and the sequence's block holds the placed extents between calls, until every extent is placed and [`reserve_storage`](Self::reserve_storage) takes the shard hold.
///
/// Dropping or aborting a placement refunds the unplaced charge, parks the slot for service, and departs the attempt's record; service returns the placed extents and the block. A placement that panics under the pool gate leaves the record occupied and undeparted, as a panicking disposal does, so finalization blocks on it. A park that finds the slot word malformed or naming another incarnation leaves the slot to no one, so the record stays occupied and finalization blocks on it too. For a placement with zero placed extents, [`end`](Self::end) returns the block and slot in one gate hold when the gate is free and parks the slot when the gate is busy.
#[must_use = "a dropped placement returns its extents and departs its record; call abort() or end() to end it deliberately"]
pub struct PlacingFill<'s, P: Platform> {
    // Taken once, by the drop or by a consuming method, so disposal precedes departure, as at the owner's end, and the departure runs only after a disposal that returned or parked the slot.
    builder: ManuallyDrop<Builder<'s, P>>,
    /// `None` once a placement unwound: the record then stays occupied and undeparted.
    attempt: Option<FillAttempt<'s, P>>,
    /// The object's metadata and body lengths, which lay out the first extent's record.
    lengths: (usize, usize),
}

impl<'s, P: Platform> PlacingFill<'s, P> {
    /// Whether every extent is placed.
    pub fn is_complete(&self) -> bool {
        self.builder.is_complete()
    }

    /// Extents placed so far, of [`extents`](Self::extents).
    pub fn placed(&self) -> u32 {
        self.builder.placed()
    }

    /// A true result means the placement is waiting for a free run.
    pub fn waiting(&self) -> bool {
        self.builder.waiting()
    }

    /// A waiting placement's [`retry`](Self::retry) passes this value to [`Storage::proves_no_run`].
    pub(crate) fn wait_units(&self) -> u64 {
        self.builder.wait_units()
    }

    /// Extents of the object.
    pub fn extents(&self) -> u32 {
        self.builder.extents()
    }

    /// Work steps that fund one extent of a [`place`](Self::place) call.
    pub fn place_steps(&self) -> usize {
        self.builder.place_steps()
    }

    /// Places the extents `budget` funds, one [`place_steps`](Self::place_steps) each, under one pool gate try, and returns whether every extent is placed; a complete placement returns `Ok(true)` without a gate try.
    ///
    /// # Errors
    ///
    /// [`Builder::place`]'s refusals as [`FillReserveError`]: `TornDown`, `BudgetExhausted` for a budget below `place_steps`, `Contended` for a busy gate, `Bootstrapping`, `Withdrawn` or `Closed` from the readiness word read under the gate, and `PayloadFull` when the first pass finds no free run. Every refusal leaves the placement as it was, apart from `PayloadFull`, which sets [`waiting`](Self::waiting), so the caller retries with another budget, once extents return, or aborts.
    pub fn place(&mut self, budget: &mut WorkBudget) -> Result<bool, FillReserveError> {
        if self.builder.is_complete() {
            return Ok(true);
        }
        let kept = KeepOnUnwind(&mut self.attempt);
        let placed = self.builder.place(budget).map_err(promise_refusal);
        std::mem::forget(kept);
        debug_assert!(
            !matches!(placed, Err(FillReserveError::PayloadFull)) || self.builder.waiting(),
            "a placement's no-run refusal waits"
        );
        placed
    }

    pub fn retry(&mut self, budget: &mut WorkBudget) -> Result<bool, FillReserveError> {
        if self.builder.is_complete() {
            return Ok(true);
        }
        let kept = KeepOnUnwind(&mut self.attempt);
        let placed = self.builder.retry(budget).map_err(promise_refusal);
        std::mem::forget(kept);
        debug_assert!(
            !matches!(placed, Err(FillReserveError::PayloadFull)) || self.builder.waiting(),
            "a placement's no-run refusal waits"
        );
        placed
    }

    /// Takes the shard hold for the complete placement and returns the fill of every placed extent, or disposes of the placement and departs the record. `budget` and `tries` fund the revalidation as in [`FillAttempt::reserve_storage`].
    ///
    /// # Errors
    ///
    /// The revalidation's refusals of [`FillReserveError`], with the readiness word's `Bootstrapping`, `Withdrawn` or `Closed` after the cutoff's `Closed`; every variant consumes the placement and the attempt.
    ///
    /// # Panics
    ///
    /// If an extent is unplaced.
    pub fn reserve_storage<'a>(
        self,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<WritableFill<'s, 'a, P>, FillReserveError> {
        assert!(
            self.is_complete(),
            "only a complete placement takes the shard hold"
        );
        let lengths = self.lengths;
        let (builder, attempt) = self.into_parts();
        // Only a caller that caught a placement's unwind holds a placement without its attempt; the panic poisoned the pool gate.
        let Some(attempt) = attempt else {
            return Err(FillReserveError::Contended);
        };
        let storage = attempt.storage();
        let first = storage.record.extent_layout(
            lengths.0 as u32,
            lengths.1 as u32,
            super::geometry::EXTENT_PAYLOAD,
        );
        let reservation =
            ManuallyDrop::new(builder.into_reservation(AllocationLayout::of_extent(first)));
        let record = attempt.into_record();
        revalidated(
            storage,
            record,
            (reservation, None),
            ReadinessRead::Read,
            tries,
            budget,
        )
    }

    /// Ends the placement: refunds the unplaced charge, parks the slot so service returns the placed extents and the block, and departs the attempt's record.
    pub fn abort(self) {
        drop(self);
    }

    /// Ends the placement and departs the attempt's record. With no extent placed, [`Builder::cancel`] returns the block and the slot in its one gate hold when the gate is free; with extents placed, the placement ends as [`abort`](Self::abort) does, and budgeted service returns them.
    /// The cancel precedes the departure, so a cancel that panics under the gate, which only corruption of a slot word produces, leaves the record occupied.
    pub fn end(self) {
        if self.builder.placed() > 0 {
            return self.abort();
        }
        let (builder, attempt) = self.into_parts();
        // The record is plain data with no destructor, so a panic in the cancel leaves it occupied, as a fill's panicking disposal does.
        let record = attempt.map(FillAttempt::into_record);
        // A placement that unwound holds no attempt, and its record stays occupied; so does one whose park found the slot word malformed or naming another incarnation.
        if builder.cancel()
            && let Some(record) = record
        {
            record.depart();
        }
    }

    /// The builder and the attempt, without running the placement's drop.
    fn into_parts(self) -> (Builder<'s, P>, Option<FillAttempt<'s, P>>) {
        let mut this = ManuallyDrop::new(self);
        let attempt = this.attempt.take();
        // SAFETY: `this` is never dropped, so the builder is taken exactly once, here.
        (unsafe { ManuallyDrop::take(&mut this.builder) }, attempt)
    }
}

impl<P: Platform> Drop for PlacingFill<'_, P> {
    /// Disposal precedes departure: the builder's end refunds the unplaced charge and parks the slot, and the record departs only when the park took the slot. A malformed slot word, or one naming another incarnation, refuses the park, so the record stays occupied; a panic in the end, or a placement that unwound and holds no attempt, leaves it occupied too.
    fn drop(&mut self) {
        // SAFETY: the builder is taken exactly once, here, and `self` is not used afterwards.
        let builder = unsafe { ManuallyDrop::take(&mut self.builder) };
        let record = self.attempt.take().map(FillAttempt::into_record);
        if builder.abandon()
            && let Some(record) = record
        {
            record.depart();
        }
    }
}

/// A promise's or placement's refusal as the fill reservation's.
fn promise_refusal(error: PromiseError) -> FillReserveError {
    match error {
        PromiseError::Reserve(error) => FillReserveError::from(error),
        PromiseError::Blocks => FillReserveError::PayloadFull,
        PromiseError::OneExtent => unreachable!("the geometry has several extents"),
    }
}

impl<'s, 'a, P: Platform> WritableFill<'s, 'a, P> {
    pub fn key(&self) -> &Key {
        &self.record.key
    }

    pub fn shard(&self) -> ShardIndex {
        self.record.shard
    }

    /// The cache version the fill writes, the version of its source read.
    pub fn version(&self) -> CacheVersion {
        self.record.version
    }

    /// The checked serial that identifies this attempt with its shard; never the record position.
    pub fn serial(&self) -> u64 {
        self.record.serial.get()
    }

    pub fn id(&self) -> AllocationId {
        self.reservation.id()
    }

    /// The checked layout the extent was claimed for: for an object of
    /// several extents, its first extent's record.
    pub fn layout(&self) -> AllocationLayout {
        self.reservation.layout()
    }

    /// Payload bytes received so far, metadata then body.
    pub fn received(&self) -> u64 {
        self.received
    }

    pub(crate) fn revoked(&self) -> bool {
        fill::revoked(self.record.state.load(Ordering::Relaxed))
    }

    /// Whether the volume serves this fill's lineage and its token admits fills at the owner's latest deadline sample: the precheck of a receive and of a publication, whose write submits and install are admitted again on their own readings.
    pub(super) fn authority_current<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        volume
            .serving_token()
            .is_some_and(|token| token.lineage == self.lineage)
            && volume
                .admit_authority_at_sample(
                    crate::failover::serving::Operation::Fill,
                    volume.serving_token(),
                )
                .is_ok()
    }

    /// [`is_ready`](Self::is_ready) for a fill of the serving lineage. Such a fill is also [`authority_current`](Self::authority_current): `is_ready` admits the write set's token for fills at the same deadline sample, and the machine admits its serving token alone.
    pub(super) fn ready_and_current<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        volume
            .serving_token()
            .is_some_and(|token| token.lineage == self.lineage)
            && self.is_ready(volume)
    }

    /// Progress on this volume's write set, or only the record's length before
    /// staging or on another volume. Authority refusal at the owner's latest deadline sample also sets `failed`.
    pub fn progress<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> WriteProgress {
        self.staging
            .as_ref()
            .filter(|_| volume.serves(self.storage))
            .and_then(|staging| volume.write_progress(staging.set))
            .unwrap_or(WriteProgress {
                len_units: self.object.units(),
                ..WriteProgress::default()
            })
    }

    pub(crate) fn holds_staged<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        (self.staging.as_ref())
            .filter(|_| volume.serves(self.storage))
            .and_then(|staging| volume.write_unsent(staging.set))
            .unwrap_or(self.object.units() > 0)
    }

    /// The cause a flush saved on this fill's write set when it ended a run of the set unwritten, classified as the receive path classifies a refused submit: `Closed` for closed admission, `Lost` on a lost volume, and otherwise `Refused`. `None` for a set that no flush refused, before staging or on another volume.
    pub fn flush_refusal<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> Option<ReceiveError> {
        let staging = (self.staging.as_ref()).filter(|_| volume.serves(self.storage))?;
        let refusal = volume.write_refusal(staging.set)?;
        Some(ReceiveError::of_submit(refusal, volume.is_lost()))
    }

    fn pair_due<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> Option<WriteSet> {
        let staging = (self.staging.as_ref()).filter(|_| volume.serves(self.storage))?;
        let progress = volume.write_progress(staging.set)?;
        let left = u64::from(progress.len_units - progress.submitted_units) * IO_UNIT as u64;
        let cut = Cut::of(volume, &self.extent.layout);
        let segment = cut.bound(0);
        let pair = volume.pairs_writes() && left > segment && left <= 2 * segment;
        pair.then_some(staging.set)
    }

    pub(crate) fn writes_a_pair<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        self.pair_due(volume).is_some()
    }

    pub(crate) fn holds_places<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        let staging = (self.staging.as_ref()).filter(|_| volume.serves(self.storage));
        staging.is_some_and(|staging| volume.holds_places(staging.set))
    }

    pub(crate) fn hold_places<D: Disk>(&self, volume: &mut Volume<'s, 'a, P, D>) {
        if let Some(set) = self.pair_due(volume) {
            volume.hold_places(set);
        }
    }

    pub(crate) fn tag_writes<D: Disk>(&self, volume: &mut Volume<'s, 'a, P, D>, tag: u32) -> bool {
        let staging = (self.staging.as_ref()).filter(|_| volume.serves(self.storage));
        let tagged = staging.zip(u16::try_from(tag).ok());
        tagged.is_some_and(|(staging, tag)| volume.tag_write(staging.set, tag))
    }

    /// Write commands of this fill awaiting their terminals on `volume`; zero
    /// before staging or on another volume.
    pub(crate) fn outstanding_commands<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> u32 {
        self.staging
            .as_ref()
            .filter(|_| volume.serves(self.storage))
            .and_then(|staging| volume.write_outstanding(staging.set))
            .unwrap_or(0)
    }

    /// The query returns `false` before staging or when `volume` serves different storage.
    pub(crate) fn terminal_failed<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        self.staging
            .as_ref()
            .filter(|_| volume.serves(self.storage))
            .and_then(|staging| volume.write_terminal_failed(staging.set))
            .unwrap_or(false)
    }

    /// Whether the last [`receive`](Self::receive) or [`receive_verified`](Self::receive_verified) returned `Ok` after a submit it made was refused, for its budget or by the volume, so a segment waits staged for the next call, which retries it with or without new bytes.
    pub fn submit_refused(&self) -> bool {
        self.submit_refused
    }

    /// [`publish`](Self::publish) requires every unit of the record to reach a successful terminal state on `volume`, every lent piece to be counted by [`verified`](Self::verified), and the fill to be unrefuted.
    /// A fill that took its whole payload stays unready while a refused segment is staged; `receive(volume, &[], budget)` submits it.
    ///
    /// Readiness is device acknowledgment: every write of the record completed under the [`Disk`] driver's contract, which [`SpdkDisk`](super::device::SpdkDisk) meets with direct NVMe writes at I/O flags zero.
    /// Submitting a staged segment issues its write; the recovery owner decides whether completion establishes persistence.
    /// [`completion_is_durable`](super::device::completion_is_durable) decides from Identify evidence only whether a device is eligible for a profile in which completion may stand for persistence.
    pub fn is_ready<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> bool {
        self.stated == self.checked
            && !self.refuted
            && (self.staging.as_ref())
                .filter(|_| volume.serves(self.storage))
                .is_some_and(|staging| volume.write_ready(staging.set))
    }

    /// Copies the next `input` bytes of the payload into staged buffers and submits every segment that became full, each extent's header segment last, once that extent's payload arrived; returns the bytes taken.
    ///
    /// A buffer the volume refused earlier is submitted first. Copying stops at a segment whose buffer cannot be acquired or whose submit is refused, at an extent boundary whose next locator waits for a busy pool gate, and ahead of each further segment once the volume reads its device's loss; a staged submit stays for the next call, so a call with an empty input retries it. Fewer bytes than `input` holds are taken only at such a stop.
    /// A call that takes the last payload byte returns `Ok` with every byte it took even when a submit it made was refused: once [`received`](Self::received) covers the payload, [`progress`](Self::progress) with `submitted_units` below `len_units` means a segment is still staged, and `receive(volume, &[], budget)` retries it, the header's segment last.
    ///
    /// # Errors
    ///
    /// In this order, with no byte copied: `ForeignVolume`, `Lost`, `Closed`, `Bootstrapping`, `Revoked`, `LengthExceeded` when `input` runs past the payload, `Closed` for a fill with no write set that its publication handed back bound or ended with an `Incomplete` refusal, `TableFull` while the first extent's locator waits for the pool gate, `PoolExhausted` for the first buffer or the first call's write set, any refusal of the staged submit this call retried first, `Budget` included, then, for a non-empty `input`, `Lost` for a loss the volume reads behind that retry, then `TableFull` or `PoolExhausted` for the next extent's locator or first buffer, or `PoolExhausted` for a later buffer, before any byte was taken.
    ///
    /// # Panics
    ///
    /// If a submit that installs the write set's right finds the slot's count nonzero or its word naming another incarnation, which only corruption of the word produces.
    pub fn receive<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        input: &[u8],
        budget: &mut WorkBudget,
    ) -> Result<usize, ReceiveError> {
        self.receive_piece(volume, input, None, budget)
    }

    /// [`receive`](Self::receive) for an `input` that is one part of a fragment with a verified crc32c. The caller passes a fragment's bytes in order, and `part.taken` counts the bytes that earlier calls took.
    ///
    /// The fill folds the copied bytes of a fragment that is shorter than `DERIVE_MIN` or arrives in several parts. The call that takes the fragment's last byte returns `Refuted` when those bytes do not have crc32c `part.checksum`.
    ///
    /// # Errors
    ///
    /// The call can return the errors from [`receive`](Self::receive). It also returns `Refuted` when it finishes folding a fragment and the crc32c differs from `part.checksum`.
    ///
    /// # Panics
    ///
    /// As [`receive`](Self::receive). In a build with debug assertions, also if the fill derives a run's register from a checksum that is not `input`'s crc32c.
    pub fn receive_verified<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        input: &[u8],
        part: Part,
        budget: &mut WorkBudget,
    ) -> Result<usize, ReceiveError> {
        self.receive_piece(volume, input, Some(Given::Verified(part)), budget)
    }

    /// Each lending fragment contains the payload bytes of one record chunk. `lends` returns the first fragment's length.
    /// It returns `None` for an empty payload, for an object of several extents, and on a volume whose write command is shorter than two chunks or ends inside a chunk. [`lend`](Self::lend) refuses each fragment of such a fill.
    pub fn lends<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> Option<usize> {
        let layout = &self.extent.layout;
        let (segment, chunk) = (
            Cut::of(volume, layout).segment,
            u64::from(layout.chunk_len()),
        );
        let lends = self.object.geometry.extents() == 1
            && segment >= 2 * chunk
            && segment.is_multiple_of(chunk)
            && volume.takes_pieces(self.object.units());
        let first = layout.chunk(0).filter(|_| lends)?;
        Some((first.end - first.start) as usize)
    }

    /// `piece` is a device reference to the payload's next lending fragment; `checksum` is the caller-supplied crc32c for that fragment.
    /// When `checksum` is the crc32c of the bytes, the record stores the checksums that [`receive`](Self::receive) stores for the same bytes.
    /// Each accepted piece stays owed until [`verified`](Self::verified) accepts its starting offset and checksum.
    /// On a fill that sends ahead, each call reads the volume's loss and close, the storage's cutoff, the serving authority and the record's revocation before its piece is lent or a command is submitted.
    ///
    /// # Errors
    ///
    /// `lend` returns `LengthExceeded` unless the fill qualifies under [`lends`](Self::lends), the next payload byte starts a chunk, and `piece` contains exactly that chunk's payload length. For a copied fragment shorter than `DERIVE_MIN` bytes, `lend` marks the fill as refuted and returns `Refuted` if the stored chunk CRC32C differs from `checksum`. Other errors follow [`receive`](Self::receive). On every error the caller retains `piece`.
    ///
    /// # Panics
    ///
    /// As [`receive`](Self::receive).
    pub fn lend<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        piece: NicHold<'a>,
        checksum: u32,
        budget: &mut WorkBudget,
    ) -> Result<(), (NicHold<'a>, ReceiveError)> {
        self.admitted = false;
        self.lend_piece(volume, piece, checksum, budget)
    }

    /// [`lend_offer`](Self::lend_offer) processes `pieces` in iterator order and returns the number taken on success.
    /// On a fill that sends ahead, `lend_offer` runs [`lend`](Self::lend)'s full admission checks before lending the first piece, any segment-ending piece, and any piece immediately following a segment-ending or copied piece. At a segment boundary, the checks precede submission. For other pieces, `lend_offer` rechecks only the storage's cutoff and the record's revocation.
    ///
    /// # Errors
    ///
    /// On refusal, `lend_offer` returns the number of pieces taken before the refused piece, the refused piece, and the refusal from [`lend`](Self::lend).
    ///
    /// # Panics
    ///
    /// As [`receive`](Self::receive).
    pub fn lend_offer<D: Disk, I: Iterator<Item = (NicHold<'a>, u32)>>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        pieces: &mut I,
        budget: &mut WorkBudget,
    ) -> Result<usize, (usize, NicHold<'a>, ReceiveError)> {
        self.admitted = false;
        let mut taken = 0;
        if let Some(counts) = self.later_first(volume)
            && (pieces.size_hint().1).is_none_or(|most| most >= counts.0 + counts.1)
        {
            taken = self.lend_rest(volume, pieces, counts, budget)?;
        }
        match self.lend_in_order(volume, pieces, budget) {
            Ok(more) => Ok(taken + more),
            Err((more, piece, refusal)) => Err((taken + more, piece, refusal)),
        }
    }

    fn lend_in_order<D: Disk, I: Iterator<Item = (NicHold<'a>, u32)>>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        pieces: &mut I,
        budget: &mut WorkBudget,
    ) -> Result<usize, (usize, NicHold<'a>, ReceiveError)> {
        let mut taken = 0;
        let mut next = pieces.next();
        while let Some((piece, checksum)) = next {
            if let Err((piece, refusal)) = self.lend_piece(volume, piece, checksum, budget) {
                return Err((taken, piece, refusal));
            }
            taken += 1;
            next = match pieces.next() {
                Some(piece) => self.lend_between(volume, piece, pieces, &mut taken),
                None => None,
            };
        }
        Ok(taken)
    }

    /// `later_first` returns the remaining piece counts for the first and second segments, respectively, when a two-segment fill qualifies for lending ahead.
    fn later_first<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> Option<(usize, usize)> {
        let ahead = self.ahead == Some(true) && !self.refuted;
        let staging = self.staging.as_ref().filter(|_| ahead)?;
        let layout = &self.extent.layout;
        let segment = Cut::of(volume, layout).bound(0);
        let received = self.received - self.extent.offset;
        let two = staging.tail == Tail::Within
            && layout.record_len() > segment
            && layout.record_len() <= 2 * segment;
        let starts = layout
            .chunk(staging.chunk)
            .is_some_and(|range| range.start == received);
        let first = matches!(staging.first, First::Filling(_))
            && staging.index == 0
            && staging.current.is_none()
            && staging.lent[1].len == 0
            && received > 0
            && layout.header_bytes() as u64 + received < segment;
        if !(two && starts && first && layout.chunk_count() as usize <= SUMS) {
            return None;
        }
        let later = (segment / u64::from(layout.chunk_len()) - layout.first_window()) as u32;
        let counts = (later - staging.chunk, layout.chunk_count() - later);
        let counts = (counts.0 as usize, counts.1 as usize);
        ((1..=LIST_HOLDS).contains(&counts.0) && counts.1 <= LIST_HOLDS).then_some(counts)
    }

    /// `lend_rest` parks the first segment's `prefix` pieces, lists the second segment's `later` pieces straight from `pieces` and submits that segment, then lends the parked pieces in order and flushes the header segment.
    /// If the offer ends before `prefix` pieces arrive or `send_later` returns `Err`, `lend_rest` lends the pulled pieces in arrival order.
    #[inline(never)]
    fn lend_rest<D: Disk, I: Iterator<Item = (NicHold<'a>, u32)>>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        pieces: &mut I,
        (prefix, later): (usize, usize),
        budget: &mut WorkBudget,
    ) -> Result<usize, (usize, NicHold<'a>, ReceiveError)> {
        let Some(first) = pieces.next() else {
            return Ok(0);
        };
        if let Err(refusal) = self.receive_piece(volume, &[], None, budget) {
            return Err((0, first.0, refusal));
        }
        self.admitted = true;
        let mut parked: [Option<(NicHold<'a>, u32)>; LIST_HOLDS] = [const { None }; LIST_HOLDS];
        parked[0] = Some(first);
        let mut pulled = 1;
        while pulled < prefix {
            let Some(piece) = pieces.next() else {
                break;
            };
            parked[pulled] = Some(piece);
            pulled += 1;
        }
        let parked = &mut parked[..pulled];
        let sent = match pulled == prefix {
            true => self.send_later(volume, pieces, later, budget),
            false => Err((0, None)),
        };
        if let Err(unsent) = sent {
            return self.lend_unsent(volume, parked, unsent, later, budget);
        }
        let mut rest = parked.iter_mut().filter_map(Option::take);
        let taken = self.lend_in_order(volume, &mut rest, budget)?;
        let extent = self.extent;
        let layout = &extent.layout;
        let Some(staging) = self.staging.as_mut() else {
            unreachable!("the first fragment staged the fill")
        };
        self.received = extent.offset + layout.payload_len();
        staging.index = 1;
        staging.chunk = layout.chunk_count();
        staging.chunk_end = layout.payload_len();
        self.admitted = false;
        let whole = (layout.payload_len(), true, true);
        let flushed = flush(
            (staging, &self.kept, &mut self.promise),
            &mut self.reservation,
            &self.record,
            volume,
            &extent,
            whole,
            budget,
        );
        self.submit_refused = flushed.is_err();
        Ok(taken + later)
    }

    /// `lend_unsent` restores arrival order by lending `parked` first, followed by pieces recovered from the second run and then any `unlisted` piece.
    #[cold]
    #[inline(never)]
    fn lend_unsent<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        parked: &mut [Option<(NicHold<'a>, u32)>],
        (listed, unlisted): Unsent<'a>,
        later: usize,
        budget: &mut WorkBudget,
    ) -> Result<usize, (usize, NicHold<'a>, ReceiveError)> {
        let mut back: [Option<(NicHold<'a>, u32)>; LIST_HOLDS] = [const { None }; LIST_HOLDS];
        let chunk = self.extent.layout.chunk_count() - later as u32;
        if listed > 0
            && let Some(staging) = self.staging.as_ref()
            && let First::Filling(first) = &staging.first
            && let Some(run) = volume.lent_run(staging.set, 1)
        {
            for (place, (n, hold)) in back.iter_mut().zip(run.drain().enumerate()) {
                let layout = &self.extent.layout;
                *place = Some((
                    hold,
                    stored_chunk_crc(first.bytes(), layout, chunk + n as u32),
                ));
            }
        }
        let mut rest = (parked.iter_mut().chain(&mut back))
            .filter_map(Option::take)
            .chain(unlisted);
        self.lend_in_order(volume, &mut rest, budget)
    }

    /// `send_later` lists the next `later` pieces from `pieces` in the second segment's run and attempts to submit that segment.
    fn send_later<D: Disk, I: Iterator<Item = (NicHold<'a>, u32)>>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        pieces: &mut I,
        later: usize,
        budget: &mut WorkBudget,
    ) -> Result<(), Unsent<'a>> {
        let unit = IO_UNIT as u32;
        let layout = self.extent.layout;
        let Some(staging) = self.staging.as_mut() else {
            return Err((0, None));
        };
        let First::Filling(first) = &mut staging.first else {
            return Err((0, None));
        };
        let chunk = layout.chunk_count() - later as u32;
        // `fronts` succeeds if `staging.set` has no pair, the first run's pending header length is zero, or its first reference accepts a header of that length.
        if !volume.fronts(staging.set) {
            return Err((0, None));
        }
        let Ok(buffer) = volume.acquire_write_buffer() else {
            return Err((0, None));
        };
        let Some(mut run) = volume.lent_run(staging.set, 1) else {
            return Err((0, None));
        };
        let (closed, state) = (self.storage.closed(), &self.record.state);
        let sums = first.bytes_mut();
        let (mut bytes, mut payload) = (0, 0);
        for n in 0..later {
            let Some((piece, checksum)) = pieces.next() else {
                return Err((n, None));
            };
            let span = piece.span().1;
            let stopped =
                closed.load(Ordering::Relaxed) || fill::revoked(state.load(Ordering::Relaxed));
            let range = layout.chunk(chunk + n as u32).filter(|_| !stopped);
            let plain = range.is_some_and(|range| range.end - range.start == u64::from(span));
            // The record's last piece may end inside a unit, where its hold pads it.
            let listed = match (plain, span.is_multiple_of(unit), n + 1 == later) {
                (false, _, _) | (true, false, false) => Err(piece),
                (true, true, _) => run.list(piece).map_err(|(piece, _)| piece),
                (true, false, true) => run.list_padded(piece).map_err(|(piece, _)| piece),
            };
            if let Err(piece) = listed {
                return Err((n, Some((piece, checksum))));
            }
            put_chunk_crc(sums, &layout, chunk + n as u32, checksum);
            (bytes, payload) = (bytes + span.next_multiple_of(unit), payload + span);
        }
        if self.stated == self.checked {
            self.check = staging.chunk;
        }
        self.stated += u64::from(payload);
        #[cfg(test)]
        LENT.set((LENT.get().0, LENT.get().1 + later));
        staging.lent[1] = Run { at: 0, len: bytes };
        let place = (staging.set, staging.locator);
        let segment = (buffer, &mut staging.lent[1], 1);
        let reservation = &mut self.reservation;
        volume.hold_places(staging.set);
        match submit_segment(place, reservation, volume, &layout, segment, (1, 2), budget) {
            Ok(()) => {
                let _ = volume.ring();
            }
            Err((buffer, _)) => staging.current = Some(buffer),
        }
        self.admitted = false;
        Ok(())
    }

    /// `lend_between` counts pieces lent within the segment in `taken` and returns the first unprocessed piece to [`lend_piece`](Self::lend_piece), or `None` at iterator exhaustion.
    /// The loop reuses the segment's lent run and checksum buffer across pieces. For admission, it rechecks only the storage cutoff and record revocation.
    #[inline(never)]
    fn lend_between<D: Disk, I: Iterator<Item = (NicHold<'a>, u32)>>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        mut pulled: (NicHold<'a>, u32),
        pieces: &mut I,
        taken: &mut usize,
    ) -> Option<(NicHold<'a>, u32)> {
        let layout = self.extent.layout;
        let cut = Cut::of(volume, &layout);
        let owed = self.admitted && self.stated != self.checked;
        let (closed, state) = (self.storage.closed(), &self.record.state);
        let Some(staging) = self.staging.as_mut().filter(|_| owed) else {
            return Some(pulled);
        };
        let start = self.received - self.extent.offset;
        let header = layout.header_bytes() as u64;
        let (index, end) = (staging.index, cut.end(&layout, staging.index));
        let kind = usize::from(index > 0);
        let run = staging.lent[kind];
        let at = header + start - cut.start(index);
        let reaches = run.len > 0 && u64::from(run.at + run.len) == at;
        let First::Filling(first) = &mut staging.first else {
            return Some(pulled);
        };
        let Some(mut lent) = volume.lent_run(staging.set, kind).filter(|_| reaches) else {
            return Some(pulled);
        };
        let sums = first.bytes_mut();
        let (full, payload) = (u64::from(layout.chunk_len()), layout.payload_len());
        let (mut received, mut chunk, mut chunk_end) = (start, staging.chunk, staging.chunk_end);
        let mut bytes = 0;
        // The loop relies on the last full admission check for volume loss, closure, and serving authority.
        let next = loop {
            let (piece, checksum) = pulled;
            let span = piece.span().1;
            let between = header + chunk_end < end
                && u64::from(span) == chunk_end - received
                && !closed.load(Ordering::Relaxed)
                && !fill::revoked(state.load(Ordering::Relaxed));
            if !between {
                break Some((piece, checksum));
            }
            if let Err((piece, _)) = lent.list(piece) {
                break Some((piece, checksum));
            }
            put_chunk_crc(sums, &layout, chunk, checksum);
            chunk += 1;
            (received, chunk_end) = (chunk_end, (chunk_end + full).min(payload));
            debug_assert_eq!(
                chunk_end,
                layout.chunk(chunk).map_or(received, |range| range.end)
            );
            bytes += span;
            let Some(behind) = pieces.next() else {
                break None;
            };
            pulled = behind;
        };
        let count = (chunk - staging.chunk) as usize;
        (staging.chunk, staging.chunk_end) = (chunk, chunk_end);
        staging.lent[kind].len += bytes;
        self.received += u64::from(bytes);
        self.stated += u64::from(bytes);
        *taken += count;
        #[cfg(test)]
        LENT.set((LENT.get().0, LENT.get().1 + count));
        next
    }

    fn lend_piece<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        piece: NicHold<'a>,
        checksum: u32,
        budget: &mut WorkBudget,
    ) -> Result<(), (NicHold<'a>, ReceiveError)> {
        let len = piece.bytes().len();
        if self.refuted {
            return Err((piece, ReceiveError::Refuted));
        }
        if self.next_fragment(volume) != Some(len) {
            return Err((piece, ReceiveError::LengthExceeded));
        }
        if !volume.serves(self.storage) {
            return Err((piece, ReceiveError::ForeignVolume));
        }
        let ahead = *self.ahead.get_or_insert_with(|| volume.sends_ahead());
        let unit = IO_UNIT as u32;
        let (offset, span) = piece.span();
        let layout = self.extent.layout;
        let joins = volume.joins_writes() && !volume.lists(self.object.units());
        let fronts = self.received == 0
            && !joins
            && layout.chunk_count() > 1
            && piece.fronts(layout.header_bytes() as u32);
        let backs = self.received > 0
            && self.received + len as u64 == self.object.payload_len()
            && !span.is_multiple_of(unit)
            && piece.backs();
        let whole = fronts || offset.is_multiple_of(unit) && (span.is_multiple_of(unit) || backs);
        let apart = self.reservation.layout().is_member()
            && self.received + len as u64 == self.object.payload_len();
        if (self.received == 0 && !fronts) || !whole || joins || apart {
            return self.copy_lent(volume, piece, checksum, budget);
        }
        let extent = self.extent;
        let layout = &extent.layout;
        let cut = Cut::of(volume, layout);
        let at = layout.header_bytes() as u64 + self.received - extent.offset;
        let mut index = self.staging.as_ref().map_or(0, |staging| staging.index);
        if at == cut.end(layout, index) {
            index += 1;
        }
        let ends = at + len as u64 == cut.end(layout, index);
        if let Err(refusal) = self.offered(volume, ends, budget) {
            return Err((piece, refusal));
        }
        let Some(staging) = self.staging.as_mut() else {
            unreachable!("the first fragment staged the fill")
        };
        let within = (at - cut.start(index)) as u32;
        let kind = usize::from(index > 0);
        let (set, run) = (staging.set, staging.lent[kind]);
        if run.len > 0 && run.at + run.len != within {
            return self.copy_lent(volume, piece, checksum, budget);
        }
        if index > 0 && staging.current.is_none() {
            match volume.acquire_write_buffer() {
                Ok(buffer) => staging.current = Some(buffer),
                Err(_) => return Err((piece, ReceiveError::PoolExhausted)),
            }
        }
        staging.index = index;
        self.kept.take(at, piece.bytes());
        if let Err(piece) = volume.lend(set, kind, piece, backs) {
            return self.copy_lent(volume, piece, checksum, budget);
        }
        let Some(staging) = self.staging.as_mut() else {
            unreachable!("the first fragment staged the fill")
        };
        let First::Filling(first) = &mut staging.first else {
            unreachable!("the first segment is staged until the whole payload arrived");
        };
        if self.stated == self.checked {
            self.check = staging.chunk;
        }
        put_chunk_crc(first.bytes_mut(), layout, staging.chunk, checksum);
        staging.chunk += 1;
        if let Some(range) = layout.chunk(staging.chunk) {
            staging.chunk_end = range.end;
        }
        let run = &mut staging.lent[kind];
        if run.len == 0 {
            run.at = within;
        }
        run.len += if backs {
            span.next_multiple_of(unit)
        } else {
            span
        };
        self.received += len as u64;
        self.stated += len as u64;
        #[cfg(test)]
        LENT.set((LENT.get().0, LENT.get().1 + 1));
        let received = self.received - extent.offset;
        if ends {
            // A fill that sends ahead passes the whole admission again at its next piece, ahead of the retry of a submit this flush leaves staged.
            self.admitted &= !ahead;
            if flush(
                (staging, &self.kept, &mut self.promise),
                &mut self.reservation,
                &self.record,
                volume,
                &extent,
                (received, true, ahead),
                budget,
            )
            .is_err()
            {
                self.submit_refused = true;
            }
        }
        Ok(())
    }

    /// `verified` preserves the fill and returns `false` if the fill is refuted or ended, all lent pieces are checked, or `place` differs from the oldest owed piece's starting payload offset. Otherwise, `verified` counts the piece and returns `true` if `checksum` matches its stored CRC32C; on a mismatch, `verified` marks the fill as refuted and returns `false`. Callers must retry `verified` for a later piece when it becomes the oldest owed piece.
    #[must_use]
    pub fn verified(&mut self, place: u64, checksum: u32) -> bool {
        if self.refuted || self.spent || self.stated == self.checked {
            return false;
        }
        let Some(range) = self.extent.layout.chunk(self.check) else {
            unreachable!("a piece owed is a chunk of the record")
        };
        if range.start != place {
            return false;
        }
        let stored = match self.staging.as_ref() {
            Some(staging) => staging.sum(&self.extent.layout, self.check),
            None => unreachable!("a piece owed was lent to a staged fill"),
        };
        if stored != checksum {
            self.refuted = true;
            return false;
        }
        self.checked += range.end - range.start;
        self.check += 1;
        true
    }

    /// Call `refuted` when a lent piece fails its CRC32C check. Subsequent [`lend`](Self::lend) calls return `Refuted` with the original piece. The receive path returns `Revoked` if the record is revoked and `Refuted` otherwise, before consuming input. [`verified`](Self::verified) and [`is_ready`](Self::is_ready) return `false`.
    pub fn refuted(&mut self) {
        self.refuted = true;
    }

    /// `offered` checks admission before lending a piece or retrying a staged submission. `ends` states whether the piece ends its segment.
    /// `offered` runs [`receive`](Self::receive)'s full admission checks for the first piece of each call. On a fill that sends ahead, it also runs them for each segment-ending piece and each piece immediately following a flush or a copied piece. For all other pieces, `offered` rechecks only the storage's cutoff and the record's revocation.
    fn offered<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        ends: bool,
        budget: &mut WorkBudget,
    ) -> Result<(), ReceiveError> {
        if !self.admitted || (ends && self.ahead == Some(true)) {
            self.receive_piece(volume, &[], None, budget)?;
            self.admitted = true;
            return Ok(());
        }
        // Between driver calls, the last admission's checks for volume loss, close, and serving authority remain valid.
        if self.storage.closed().load(Ordering::Relaxed) {
            return Err(ReceiveError::Closed);
        }
        if fill::revoked(self.record.state.load(Ordering::Relaxed)) {
            return Err(ReceiveError::Revoked);
        }
        self.submit_refused = false;
        let owed = self.stated != self.checked;
        self.retry_staged(volume, (owed, self.ahead == Some(true)), budget)
    }

    #[inline(always)]
    fn retry_staged<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        (owed, ahead): (bool, bool),
        budget: &mut WorkBudget,
    ) -> Result<(), ReceiveError> {
        let (extent, staging) = (self.extent, self.staging.as_mut().expect("staged above"));
        let received = self.received - extent.offset;
        let at = extent.layout.header_bytes() as u64 + received;
        let ended = |index| at == Cut::of(volume, &extent.layout).end(&extent.layout, index);
        if (staging.current.is_some() && ended(staging.index))
            || received == extent.layout.payload_len()
        {
            flush(
                (staging, &self.kept, &mut self.promise),
                &mut self.reservation,
                &self.record,
                volume,
                &extent,
                (received, owed, ahead),
                budget,
            )?;
        }
        Ok(())
    }

    fn copy_lent<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        piece: NicHold<'a>,
        checksum: u32,
        budget: &mut WorkBudget,
    ) -> Result<(), (NicHold<'a>, ReceiveError)> {
        let len = piece.bytes().len();
        let chunk = self.staging.as_ref().map_or(0, |staging| staging.chunk);
        match self.receive_piece(volume, piece.bytes(), Some(Given::Stated(checksum)), budget) {
            Ok(taken) => {
                assert_eq!(taken, len, "a fragment of the cut lies in one segment");
                if self.stated == self.checked {
                    self.check = chunk;
                }
                self.stated += len as u64;
                self.admitted &= self.ahead != Some(true);
                #[cfg(test)]
                LENT.set((LENT.get().0 + len, LENT.get().1));
                Ok(())
            }
            Err(refusal) => Err((piece, refusal)),
        }
    }

    fn next_fragment<D: Disk>(&self, volume: &Volume<'s, 'a, P, D>) -> Option<usize> {
        let layout = &self.extent.layout;
        let chunk = match &self.staging {
            // The piece that set `ahead` passed `lends`, whose terms stand for the fill's life, and the staging names the chunk that the next byte lies in.
            Some(staging) if self.ahead.is_some() => layout.chunk(staging.chunk)?,
            _ => {
                self.lends(volume)?;
                let at = layout.header_bytes() as u64 + self.received;
                let index = match self.received {
                    0 => 0,
                    _ => at / u64::from(layout.chunk_len()) - layout.first_window(),
                };
                layout.chunk(u32::try_from(index).ok()?)?
            }
        };
        (chunk.start == self.received).then_some((chunk.end - chunk.start) as usize)
    }

    /// [`receive`](Self::receive), with the crc32c of `input` when the caller verified one.
    fn receive_piece<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
        input: &[u8],
        checksum: Option<Given>,
        budget: &mut WorkBudget,
    ) -> Result<usize, ReceiveError> {
        let long = input.len() >= DERIVE_MIN;
        let part = checksum.and_then(|given| match given {
            Given::Verified(part) => Some(part),
            Given::Stated(checksum) => long.then_some(Part {
                checksum,
                taken: 0,
                behind: 0,
            }),
        });
        let behind = part.map_or(0, |part| part.behind);
        let derives = long && behind == 0 && part.is_some_and(|part| part.taken == 0);
        let mut unfolded = part.map(|part| match part.taken {
            0 => {
                let crc = volume.crc();
                crc.from_zero(part.checksum, &crc.zero_run((input.len() + behind) as u64))
            }
            _ => self.staging.as_ref().map_or(0, |staging| staging.rest),
        });
        let checked = matches!(checksum, Some(Given::Verified(_)));
        let owed = self.stated != self.checked;
        let stated = matches!(checksum, Some(Given::Stated(_)));
        let ahead = self.ahead == Some(true);
        self.submit_refused = false;
        if !volume.serves(self.storage) {
            return Err(ReceiveError::ForeignVolume);
        }
        if volume.is_lost() {
            return Err(ReceiveError::Lost);
        }
        // `Relaxed` suffices here: the cutoff never clears, and a receive admitted by a stale read writes only to an extent this owner holds.
        if volume.is_closed() || self.storage.closed().load(Ordering::Relaxed) {
            return Err(ReceiveError::Closed);
        }
        if !volume.admits_payload_writes() {
            return Err(ReceiveError::Bootstrapping);
        }
        // A pre-attach reservation can enter only the first serving lineage,
        // before any bytes were staged; a later lineage requires a new fill.
        if self.lineage == 0
            && volume
                .serving_token()
                .is_some_and(|token| token.lineage == 1)
            && self.staging.is_none()
            && self.received == 0
        {
            self.lineage = volume.serving_token().map_or(0, |token| token.lineage);
        }
        if !self.authority_current(volume) {
            return Err(ReceiveError::Closed);
        }
        if fill::revoked(self.record.state.load(Ordering::Relaxed)) {
            return Err(ReceiveError::Revoked);
        }
        if self.refuted {
            return Err(ReceiveError::Refuted);
        }
        if owed && !input.is_empty() && !stated {
            return Err(ReceiveError::Owed);
        }
        if self.received + input.len() as u64 > self.object.payload_len() {
            return Err(ReceiveError::LengthExceeded);
        }
        if self.staging.is_none() {
            // Each fill gets one write set. Publication ends that set even when a busy gate returns the fill bound.
            if self.bound != 0 || self.spent {
                return Err(ReceiveError::Closed);
            }
            let locator = self.locate(0).ok_or(ReceiveError::TableFull)?;
            let whole = self.extent.layout.record_units() as u32;
            let first = volume
                .acquire_fill_buffer(whole)
                .map_err(|_| ReceiveError::PoolExhausted)?;
            let id = self.reservation.id();
            let units = self.object.units();
            let Some(set) =
                volume.begin_fill(id, locator, units, self.record.state, self.record.serial)
            else {
                return Err(ReceiveError::PoolExhausted);
            };
            if locator.len_units() < whole {
                volume.stands_apart(set);
            }
            self.staging = Some(Staging::new(
                set,
                locator,
                first,
                &self.extent.layout,
                volume.crc(),
            ));
        }
        // A later segment submits once full, so a staged buffer is retried only when its segment ended at `at`; the first segment submits once the extent's payload is complete.
        self.retry_staged(volume, (owed, ahead), budget)?;
        let mut taken = 0;
        while taken < input.len() {
            if volume.is_lost() {
                if taken == 0 {
                    return Err(ReceiveError::Lost);
                }
                break;
            }
            // An extent whose payload arrived and whose header segment was accepted passes the stream to the next.
            if self.received == self.extent.offset + self.extent.layout.payload_len()
                && let Err(refusal) = self.advance(volume)
            {
                if taken == 0 {
                    return Err(refusal);
                }
                break;
            }
            let (extent, staging) = (self.extent, self.staging.as_mut().expect("staged above"));
            let layout = &extent.layout;
            let cut = Cut::of(volume, layout);
            let received = self.received - extent.offset;
            let at = layout.header_bytes() as u64 + received;
            let whole = self.object.geometry.extents() == 1
                && received == 0
                && input.len() as u64 == layout.payload_len();
            let one = part.is_none_or(|part| part.taken == 0 && part.behind == 0);
            if whole && one && !owed && !stated && layout.record_len() <= IO_UNIT as u64 {
                let laid = lay_in_run(
                    staging,
                    &mut self.reservation,
                    &self.record,
                    volume,
                    &extent,
                    (input, part.map(|part| part.checksum)),
                    budget,
                );
                match laid {
                    Ok(false) => {}
                    Ok(true) => {
                        self.kept.take(at, input);
                        self.received += input.len() as u64;
                        return Ok(input.len());
                    }
                    Err(refuted) => {
                        self.refuted = true;
                        return Err(refuted);
                    }
                }
            }
            let mut index = staging.index;
            let mut end = cut.end(layout, index);
            if at == end {
                index += 1;
                end = cut.end(layout, index);
            }
            if index > 0 && staging.current.is_none() {
                match volume.acquire_write_buffer() {
                    Ok(buffer) => staging.current = Some(buffer),
                    Err(_) if taken == 0 => return Err(ReceiveError::PoolExhausted),
                    Err(_) => break,
                }
            }
            staging.index = index;
            let count = ((end - at) as usize).min(input.len() - taken);
            let offset = (at - cut.start(index)) as usize;
            self.kept.take(at, &input[taken..taken + count]);
            match &mut unfolded {
                None => fold(
                    staging,
                    layout,
                    received,
                    &input[taken..taken + count],
                    (index, offset),
                    volume.crc(),
                    |running, part, to| running.update_and_copy(part, to),
                ),
                Some(register) => fold_derived(
                    staging,
                    layout,
                    received,
                    (input, taken..taken + count),
                    (register, behind, derives, checked),
                    (index, offset),
                    volume.crc(),
                ),
            }
            self.received += count as u64;
            taken += count;
            if let Some(Given::Stated(word)) = checksum
                && input.len() < DERIVE_MIN
                && staging.sum(layout, staging.chunk.saturating_sub(1)) != word
            {
                self.refuted = true;
                return Err(ReceiveError::Refuted);
            }
            if behind == 0 && taken == input.len() && unfolded.is_some_and(|rest| rest != 0) {
                self.refuted = true;
                return Err(ReceiveError::Refuted);
            }
            // A refusal leaves its segment staged; the next call retries it before taking a byte.
            if at + count as u64 == end
                && flush(
                    (staging, &self.kept, &mut self.promise),
                    &mut self.reservation,
                    &self.record,
                    volume,
                    &extent,
                    (received + count as u64, owed || stated, ahead),
                    budget,
                )
                .is_err()
            {
                self.submit_refused = true;
                break;
            }
        }
        if let (Some(rest), Some(staging)) = (unfolded, &mut self.staging) {
            staging.rest = rest;
        }
        Ok(taken)
    }

    /// The locator of extent `index`: the reservation's own for an object of
    /// one extent, else the one its sequence's block names, read under a
    /// quiet pool gate try; `None` while the gate is busy or poisoned or the
    /// storage is past its live phase.
    fn locate(&self, index: u32) -> Option<ExtentLocator> {
        if self.object.geometry.extents() == 1 {
            return Some(self.reservation.locator());
        }
        self.storage
            .live_pool()?
            .sequence_extent(self.reservation.id(), index)
    }

    /// Moves the stream to the next extent once the current one's header
    /// segment was accepted: its locator, a first buffer for its header and
    /// its first payload bytes, and the write set's next extent.
    ///
    /// # Errors
    ///
    /// `TableFull` while the header segment waits for its submit or the pool
    /// gate is busy or poisoned, or `PoolExhausted` with no buffer free; the
    /// stream stays at the current extent.
    fn advance<D: Disk>(&mut self, volume: &mut Volume<'s, 'a, P, D>) -> Result<(), ReceiveError> {
        let Some(staging) = self.staging.as_mut() else {
            unreachable!("a receive stages before it takes a byte")
        };
        if !matches!(staging.first, First::Submitted) {
            return Err(ReceiveError::TableFull);
        }
        let index = self.extent.index + 1;
        let next = self.object.extent(&self.storage.record, index);
        let locator = self.locate(index).ok_or(ReceiveError::TableFull)?;
        let first = volume
            .acquire_write_buffer()
            .map_err(|_| ReceiveError::PoolExhausted)?;
        let Some(staging) = self.staging.as_mut() else {
            unreachable!("a receive stages before it takes a byte")
        };
        volume.next_extent(staging.set, locator);
        *staging = Staging::new(staging.set, locator, first, &next.layout, volume.crc());
        self.extent = next;
        Ok(())
    }

    // The disposal is inlined here rather than reached through the drop glue, which is too large to inline once it holds the rollback and the abandonment.
    #[inline(always)]
    pub fn abort(self) {
        let mut owner = ManuallyDrop::new(self);
        owner.end();
    }

    /// Ends the fill as [`abort`](Self::abort) does, after recording `failure` as its terminal, so every follower joined to the fill reports `failure`.
    /// An abort or a drop records none, and neither does a fill an invalidation revoked, whose revocation the followers report as the key missing.
    pub fn fail(self, failure: FillFailure) {
        // The owner reads its own word: only the gate holder's revocation
        // and the owner's departure write it, and a revocation landing after
        // this read still leaves one terminal for every follower to read at
        // the departure.
        if !fill::revoked(self.record.state.load(Ordering::Relaxed)) {
            self.record.row.record_failure(failure);
        }
        self.abort();
    }

    pub(super) fn storage(&self) -> &'s Storage<P> {
        self.storage
    }

    /// The attempt's record, whose row the owner writes its terminal to.
    pub(super) fn record(&self) -> &AttemptRecord<'s> {
        &self.record
    }

    pub(super) fn kept(&self) -> KeptTail {
        self.kept
    }

    pub fn is_bound(&self) -> bool {
        self.bound != 0
    }

    pub fn returned(&self) -> bool {
        self.busy
    }

    #[inline(always)]
    pub(super) fn bind(
        &self,
        expires_at_ticks: u64,
        expiry: PortableExpiry,
        naming: Naming,
        budget: &mut WorkBudget,
    ) -> Result<(), CompleteError> {
        let (key, fingerprint) = (self.record.key, self.record.fingerprint);
        (self.reservation).bind(key, fingerprint, expires_at_ticks, expiry, naming, budget)
    }

    #[inline(always)]
    pub(super) fn end_writes<D: Disk>(&mut self, volume: &mut Volume<'s, 'a, P, D>) {
        if let Some(staging) = &self.staging {
            volume.end_fill(staging.set);
            self.staging = None;
        }
    }

    /// Ends the write set on `volume` and transfers the reservation, the undeparted record and the fill's two `Shared` credits, which spends the fill; the receiver owes the disposal and the departure in that order, and each credit's return or its transfer to a lease or the row. Staged buffers return to their pool.
    pub(super) fn take_parts<D: Disk>(
        &mut self,
        volume: &mut Volume<'s, 'a, P, D>,
    ) -> (ExtentReservation<'s, P>, AttemptRecord<'s>) {
        debug_assert!(!self.spent, "a fill leaves its parts once");
        self.spent = true;
        self.end_writes(volume);
        // SAFETY: the fill was unspent and `spent` keeps every later end off the reservation, so it is taken exactly once.
        let reservation = unsafe { ManuallyDrop::take(&mut self.reservation) };
        (reservation, self.record)
    }
}

#[derive(Clone, Copy)]
struct Cut {
    segment: u64,
}

impl Cut {
    fn of<P: Platform, D: Disk>(volume: &Volume<'_, '_, P, D>, layout: &RecordLayout) -> Self {
        let object = u64::from(layout.metadata_len()) + u64::from(layout.body_len());
        let whole = layout.payload_len() == object;
        let units = layout.record_units() as u32;
        Cut {
            segment: u64::from(volume.cut().command_len(units, whole)),
        }
    }

    fn start(&self, index: u64) -> u64 {
        index * self.segment
    }

    fn bound(&self, index: u64) -> u64 {
        (index + 1) * self.segment
    }

    fn end(&self, layout: &RecordLayout, index: u64) -> u64 {
        self.bound(index).min(layout.record_len())
    }
}

/// Submits segment `index` from `buffer` as its write command, after zeroing the buffer from the record's last byte to the extent's end when the segment is the last one; once the submit is accepted the reservation counts as written.
fn submit_segment<'s, 'a, P: Platform, D: Disk>(
    (set, locator): (WriteSet, ExtentLocator),
    reservation: &mut ExtentReservation<'s, P>,
    volume: &mut Volume<'s, 'a, P, D>,
    layout: &RecordLayout,
    (mut buffer, lent, kind): (Buffer<'a>, &mut Run, usize),
    (index, places): (u64, u32),
    budget: &mut WorkBudget,
) -> Result<(), (Buffer<'a>, ReceiveError)> {
    let unit = IO_UNIT as u64;
    let cut = Cut::of(volume, layout);
    let start = cut.start(index);
    let end = cut.bound(index).min(u64::from(locator.len_units()) * unit);
    if start == end {
        return Ok(());
    }
    if places > 1 && volume.pairs_writes() {
        let mut both = *budget;
        let first = cut.bound(0) as usize;
        let paid = (both.debit_command(WorkKind::Update, 0, (end - start) as usize))
            .and_then(|()| both.debit_command(WorkKind::Update, 0, first));
        if let Err(short) = paid {
            return Err((buffer, ReceiveError::Budget(short)));
        }
    }
    if let Err(short) = budget.debit_command(WorkKind::Update, 0, (end - start) as usize) {
        return Err((buffer, ReceiveError::Budget(short)));
    }
    let behind = lent.at + lent.len;
    // A lent run that reaches the final segment's end carries the record's padding in its last piece.
    let padded = lent.len > 0 && u64::from(behind) == end - start;
    if end >= layout.record_len() && !padded {
        buffer.bytes_mut()[(layout.record_len() - start) as usize..(end - start) as usize].fill(0);
    }
    let offset = (start / unit) as u32;
    let submitted = if layout.payload_len() == 0 {
        volume.write_empty_record(set, buffer)
    } else if lent.len == 0 {
        volume.write_placed(set, buffer, offset, places)
    } else {
        let len = (end - start) as u32;
        let tail = if behind < len { behind..len } else { 0..0 };
        // When a lent run starts inside an I/O unit, the copy combines the buffered header with the first piece.
        let listed = match lent.at.is_multiple_of(unit as u32) {
            true => volume.write_list(set, buffer, offset, (kind, lent.at, tail), places),
            false => Err((buffer, super::device::Refusal::Unaligned)),
        };
        match listed {
            Err((mut buffer, refusal)) if unlisted(refusal) => {
                volume.unlend(set, kind, &mut buffer, lent.at as usize);
                lent.len = 0;
                volume.write_placed(set, buffer, offset, places)
            }
            submitted => submitted,
        }
    };
    if let Err((buffer, refusal)) = submitted {
        return Err((buffer, ReceiveError::of_submit(refusal, volume.is_lost())));
    }
    lent.len = 0;
    reservation.mark_written();
    Ok(())
}

fn unlisted(refusal: super::device::Refusal) -> bool {
    use super::device::Refusal as Submit;
    matches!(
        refusal,
        Submit::Unaligned
            | Submit::SpanTooLong
            | Submit::TooLong
            | Submit::ForeignArena
            | Submit::Device(SubmitRefusal {
                reason: RefusalReason::Unsupported | RefusalReason::InvalidRange,
                ..
            })
    )
}

/// `fold` copies `piece` into segment `index`'s buffer at byte `offset`, updates chunk checksums, and writes each completed chunk's crc32c to the first buffer's chunk table. `received` is the payload byte offset where `piece` begins.
///
/// `part` copies each run of `piece` that lies in one chunk to its place in the buffer and brings the chunk's running checksum past it, as [`RunningCrc::update_and_copy`] does.
// `fold` and `flush` inline into `receive_piece` so the piece loop of an input that carries no checksum runs in one frame; for an input that carries one, `fold` inlines into `fold_derived`, which runs out of line.
#[inline(always)]
fn fold(
    staging: &mut Staging<'_>,
    layout: &RecordLayout,
    received: u64,
    piece: &[u8],
    (index, mut offset): (u64, usize),
    crc: Crc32c,
    mut part: impl FnMut(&mut RunningCrc, &[u8], &mut [u8]),
) {
    let Staging {
        first,
        current,
        chunk,
        chunk_end,
        running,
        ..
    } = staging;
    let First::Filling(first) = first else {
        unreachable!("the first segment is staged until the whole payload arrived");
    };
    let (target, mut table): (&mut [u8], Option<&mut Buffer<'_>>) = match current {
        Some(current) if index > 0 => (current.bytes_mut(), Some(first)),
        _ => (first.bytes_mut(), None),
    };
    let (mut at, mut rest) = (received, piece);
    while !rest.is_empty() {
        let take = ((*chunk_end - at) as usize).min(rest.len());
        part(running, &rest[..take], &mut target[offset..offset + take]);
        (at, offset, rest) = (at + take as u64, offset + take, &rest[take..]);
        if at == *chunk_end {
            let finished = std::mem::replace(running, crc.start()).finish();
            match &mut table {
                Some(first) => put_chunk_crc(first.bytes_mut(), layout, *chunk, finished),
                None => put_chunk_crc(target, layout, *chunk, finished),
            }
            *chunk += 1;
            if let Some(range) = layout.chunk(*chunk) {
                *chunk_end = range.end;
            }
        }
    }
}

/// [`fold`] for the bytes `piece` of an `input` whose crc32c the caller verified. `register` holds the register, folded from zero, of `input` from the piece's start to the input's end, and leaves holding that register from the piece's end.
///
/// The register of bytes folded from zero is linear in them: it is the register of a first part, carried past the bytes after that part, xor the register of those bytes. When `derives` is set, a part that is at least as long as the input after it is copied without a fold, its register being the difference carried back, at the cost of a fold over the shorter rest. Every other part is folded as it is copied, which yields the register of the rest. Either way the chunk's running checksum leaves a part as a fold of the part leaves it: past a part that was only copied, it resumes at the register that the chunk's earlier bytes and the part's derived register give.
// Out of line: the piece loop of an input that carries no checksum holds none of this code.
#[inline(never)]
fn fold_derived(
    staging: &mut Staging<'_>,
    layout: &RecordLayout,
    received: u64,
    (input, piece): (&[u8], Range<usize>),
    (register, behind, derives, checked): (&mut u32, usize, bool, bool),
    place: (u64, usize),
    crc: Crc32c,
) {
    let mut next = piece.start;
    fold(
        staging,
        layout,
        received,
        &input[piece],
        place,
        crc,
        |running, part, to| {
            next += part.len();
            let after = &input[next..];
            let run = crc.zero_run(part.len() as u64);
            // The register the chunk's bytes before `part` left, which `finish` inverts.
            let before = !running.finish();
            if derives && part.len() >= after.len() {
                let rest = crc.fold_from_zero(after);
                let derived = carried_back(crc, *register ^ rest, after.len() as u64);
                if checked {
                    debug_assert_eq!(
                        derived,
                        crc.fold_from_zero(part),
                        "a checksum of other bytes than the input's"
                    );
                }
                to.copy_from_slice(part);
                *running = RunningCrc::from_register(crc, crc.append(before, &run, derived));
                *register = rest;
            } else {
                running.update_and_copy(part, to);
                let folded = !running.finish() ^ run.advance(before);
                *register ^= carried(crc, folded, (after.len() + behind) as u64);
            }
        },
    );
}

/// The shortest input whose verified checksum the fill uses. Deriving a part's register costs a few carries, each a zero run and a multiply, whatever the input's length, and saves a fold in proportion to the part's length, so a shorter input is folded whole.
const DERIVE_MIN: usize = 4096;

/// The multiplicative order of `x` modulo the crc32c polynomial, the product of `x + 1` and a primitive polynomial of degree 31: carrying a value past this many zero bytes leaves it as it was.
const X_ORDER: u64 = (1 << 31) - 1;

/// `value`, a checksum or a register folded from zero, carried past `len` zero bytes.
#[inline]
fn carried(crc: Crc32c, value: u32, len: u64) -> u32 {
    if value == 0 || len == 0 {
        value
    } else {
        crc.zero_run(len).advance(value)
    }
}

/// The value that [`carried`] past `len` zero bytes is `value`: carrying past the bytes that complete a multiple of [`X_ORDER`] undoes the carry past `len`.
#[inline]
fn carried_back(crc: Crc32c, value: u32, len: u64) -> u32 {
    carried(crc, value, (X_ORDER - len % X_ORDER) % X_ORDER)
}

/// Lays a record of one unit whose whole `payload` arrived at once, checked, in the open run that its segment follows,
/// and joins it there: the payload is copied once, from the packet to the bytes the command sends. Returns `false`
/// with `staging` as it was where the segment follows no open run or the volume refuses it, and the caller then stages
/// the record in its own buffer.
///
/// The payload's check ended ahead of this call and the join is its last step, so no record is given up between the
/// two, and a page behind the run's end that no join counted is no part of the run.
///
/// # Errors
///
/// `Refuted` where the copied bytes have another crc32c than the `checksum` that the caller verified; nothing joined.
#[inline(always)]
fn lay_in_run<'s, 'a, P: Platform, D: Disk>(
    staging: &mut Staging<'a>,
    reservation: &mut ExtentReservation<'s, P>,
    record: &AttemptRecord<'s>,
    volume: &mut Volume<'s, 'a, P, D>,
    extent: &Extent,
    (payload, checksum): (&[u8], Option<u32>),
    budget: &mut WorkBudget,
) -> Result<bool, ReceiveError> {
    let (layout, crc) = (&extent.layout, volume.crc());
    let identity = RecordIdentity {
        key: record.key,
        allocation: reservation.id().record_tag(),
        session: volume.session(),
        version: record.version.0,
    };
    let position = ExtentPosition {
        index: extent.index,
        offset: extent.offset,
    };
    let mut paid = *budget;
    if !matches!(staging.first, First::Filling(_))
        || layout.chunk_count() != 1
        || paid.debit_command(WorkKind::Update, 0, IO_UNIT).is_err()
    {
        return Ok(false);
    }
    let Some((behind, page)) = volume.page_behind_run(staging.set) else {
        return Ok(false);
    };
    let (header, end) = (layout.header_bytes(), layout.record_len() as usize);
    let mut running = crc.start();
    running.update_and_copy(payload, &mut page[header..end]);
    let copied = running.finish();
    if checksum.is_some_and(|checksum| checksum != copied) {
        return Err(ReceiveError::Refuted);
    }
    put_chunk_crc(page, layout, 0, copied);
    seal_header(crc, layout, &identity, position, page);
    page[end..].fill(0);
    let First::Filling(first) = std::mem::replace(&mut staging.first, First::Submitted) else {
        unreachable!("checked above")
    };
    if let Err((first, _)) = volume.write_laid(staging.set, first, behind) {
        staging.first = First::Filling(first);
        return Ok(false);
    }
    *budget = paid;
    reservation.mark_written();
    if let Some(pool) = volume.storage().live_pool() {
        let slot = reservation.id().slot().0;
        pool.prefetch_retirement(slot);
        pool.prefetch_slot(slot);
    }
    Ok(true)
}

/// `staging` submits a full later segment first. After all payload bytes arrive and all later segments have been submitted, it submits the first segment with its header encoded and its tail zeroed. While pieces are `owed`, submission requires `ahead`; submitting the first segment also requires room in `sums` to retain its chunk checksums.
#[inline(always)]
fn flush<'s, 'a, P: Platform, D: Disk>(
    (staging, kept, promise): (&mut Staging<'a>, &KeptTail, &mut Option<TailPromise<'s>>),
    reservation: &mut ExtentReservation<'s, P>,
    record: &AttemptRecord<'s>,
    volume: &mut Volume<'s, 'a, P, D>,
    extent: &Extent,
    (received, owed, ahead): (u64, bool, bool),
    budget: &mut WorkBudget,
) -> Result<(), ReceiveError> {
    let layout = &extent.layout;
    let cut = Cut::of(volume, layout);
    let at = layout.header_bytes() as u64 + received;
    let carries = layout.chunk_count() as usize <= SUMS;
    let complete = received == layout.payload_len() && (!owed || (ahead && carries));
    // At `staging.index == 0`, `flush` preserves `staging.current` because the boundary belongs to the first segment.
    let later = staging.index > 0 && at == cut.end(layout, staging.index);
    if later && staging.current.is_some() && owed && !ahead {
        return Err(ReceiveError::Owed);
    }
    let both = later
        && staging.current.is_some()
        && complete
        && !matches!(staging.first, First::Submitted);
    if both {
        volume.hold_places(staging.set);
    }
    let mut sent = false;
    if later && let Some(current) = staging.current.take() {
        if let Err((current, refusal)) = submit_segment(
            (staging.set, staging.locator),
            reservation,
            volume,
            layout,
            (current, &mut staging.lent[1], 1),
            (staging.index, 1 + u32::from(both)),
            budget,
        ) {
            staging.current = Some(current);
            return Err(refusal);
        }
        sent = true;
    }
    let first = match staging.first {
        First::Submitted => None,
        _ if !complete => None,
        _ => Some(std::mem::replace(&mut staging.first, First::Submitted)),
    };
    let Some(first) = first else {
        if sent {
            let _ = volume.ring();
        }
        return join(staging, kept, promise, volume);
    };
    let first = match first {
        First::Submitted => unreachable!("a submitted header segment is matched above"),
        First::Sealed(first) => first,
        First::Filling(mut first) => {
            let identity = RecordIdentity {
                key: record.key,
                allocation: reservation.id().record_tag(),
                session: volume.session(),
                version: record.version.0,
            };
            let position = ExtentPosition {
                index: extent.index,
                offset: extent.offset,
            };
            seal_header(volume.crc(), layout, &identity, position, first.bytes_mut());
            if owed {
                for (chunk, sum) in (0..layout.chunk_count()).zip(&mut staging.sums) {
                    *sum = stored_chunk_crc(first.bytes(), layout, chunk);
                }
            }
            // When `volume.front` succeeds, the lent run starts at offset zero and includes the sealed header in the pad before its first piece. Otherwise, the run starts after the buffered header.
            let (header, run) = (layout.header_bytes(), &mut staging.lent[0]);
            let fronted = run.len > 0 && run.at as usize == header;
            if fronted && volume.front(staging.set, &first.bytes()[..header]) {
                (run.at, run.len) = (0, run.len + header as u32);
            }
            first
        }
    };
    let submitted = submit_segment(
        (staging.set, staging.locator),
        reservation,
        volume,
        layout,
        (first, &mut staging.lent[0], 0),
        (0, 1),
        budget,
    );
    // Prefetch hints at submission can overlap cache-line fetches with the device write.
    if submitted.is_ok()
        && let Some(pool) = volume.storage().live_pool()
    {
        let slot = reservation.id().slot().0;
        pool.prefetch_retirement(slot);
        pool.prefetch_slot(slot);
    }
    if sent || (submitted.is_ok() && layout.record_len() > cut.bound(0)) {
        let _ = volume.ring();
    }
    match submitted {
        Ok(()) => join(staging, kept, promise, volume),
        Err((first, refusal)) => {
            staging.first = First::Sealed(first);
            Err(refusal)
        }
    }
}

#[inline(always)]
fn join<'s, P: Platform, D: Disk>(
    staging: &mut Staging<'_>,
    kept: &KeptTail,
    promise: &mut Option<TailPromise<'s>>,
    volume: &mut Volume<'s, '_, P, D>,
) -> Result<(), ReceiveError> {
    if staging.tail != Tail::Owed || !matches!(staging.first, First::Submitted) {
        return Ok(());
    }
    let Some(tail) = kept.bytes() else {
        unreachable!("the record's last bytes were copied ahead of its header segment")
    };
    match volume.join_tail(staging.set, tail, promise) {
        Ok(()) => {
            staging.tail = Tail::Joined;
            Ok(())
        }
        Err(refusal) => Err(ReceiveError::of_submit(refusal, volume.is_lost())),
    }
}
impl<P: Platform> WritableFill<'_, '_, P> {
    /// The owner's end in place, run exactly once by `abort`, which returns the credits last. Disposal precedes departure: if the rollback or the abandonment panics, neither the extent nor the record is released and no abandonment is recorded, and finalization blocks on the occupied record rather than reuse a record whose extent may still be charged. An abandonment whose park finds the slot word malformed or naming another incarnation records nothing either, and the record stays occupied the same way.
    // Forced inline: out of line, the owner's fields are read back from the memory the caller's move just wrote them to.
    #[inline(always)]
    fn end(&mut self) {
        if std::mem::replace(&mut self.spent, true) {
            return;
        }
        if self.bound != 0 {
            return self.end_bound();
        }
        // The reservation is disposed of where it lies: a returned extent leaves it forgotten, and a retained one is abandoned in place, as its drop would.
        // An abandonment whose park found the slot word malformed or naming another incarnation left the slot to no one, so the record stays occupied.
        if self.reservation.rollback().is_ok() || self.reservation.abandon_in_place() {
            self.record.depart();
        }
        self.leave_set();
        return_fill_credits(self.storage);
    }

    #[cold]
    #[inline(never)]
    fn end_bound(&mut self) {
        let id = self.reservation.id();
        #[cfg(not(test))]
        let completed = Completed::new(self.storage, id);
        #[cfg(test)]
        let completed = Completed::new(self.storage, id, self.record.key);
        if ManuallyDrop::new(completed).abandon_in_place() {
            self.record.depart();
        }
        self.leave_set();
        return_credits(self.storage, usize::from(self.bound));
    }

    /// Drops the staged buffers of a fill that ends without its volume and counts the end, behind the fill's departure, so the volume's next walk returns the packets lent to the set.
    #[inline(always)]
    fn leave_set(&mut self) {
        if self.staging.take().is_some() {
            self.storage.unlent.fetch_add(1, Ordering::Release);
        }
        drop(self.promise.take());
    }

    /// The end of an owner that was not aborted, once: the same disposal, departure and credit returns, the disposal and departure run out of line on the reservation and the record's state word and serial rather than on the owner, so the out-of-line part never receives the owner's address.
    /// Only a panicking disposal differs: here the unwinding reservation parks its abandonment.
    #[inline(always)]
    pub(super) fn dispose(&mut self) {
        if std::mem::replace(&mut self.spent, true) {
            return;
        }
        if self.bound != 0 {
            return self.end_bound();
        }
        // SAFETY: the fill was unspent and `spent` is set, so the reservation is taken exactly once, here.
        let reservation = unsafe { ManuallyDrop::take(&mut self.reservation) };
        end_parts(self.record.state, self.record.serial, reservation);
        self.leave_set();
        return_fill_credits(self.storage);
    }
}

impl<P: Platform> Drop for WritableFill<'_, '_, P> {
    /// The bounded fallback for an owner that was neither aborted nor published.
    #[inline(always)]
    fn drop(&mut self) {
        self.dispose();
    }
}

/// The drop's end on the owner's parts: the disposal returns an extent no write was submitted for or, failing, abandons the reservation as its drop does; then the record departs.
/// If the disposal panics, the unwinding reservation parks its abandonment and the record stays occupied; it stays occupied too when the abandonment's park finds the slot word malformed or naming another incarnation.
#[inline(never)]
fn end_parts<P: Platform>(
    state: &AtomicU64,
    serial: FillSerial,
    reservation: ExtentReservation<'_, P>,
) {
    if reservation.dispose() {
        depart_word(state, serial);
    }
}

#[cfg(test)]
thread_local! {
    /// Runs once after a fill's extent is claimed and before its shard gate attempt, so a test can close admission where only the read under the shard gate can catch it.
    pub(crate) static INTERPOSE_BEFORE_REVALIDATION: std::cell::Cell<Option<fn(&std::sync::atomic::AtomicBool)>> =
        const { std::cell::Cell::new(None) };
    /// The payload bytes this thread's fills copied from lent pieces, and the lent pieces they took in place.
    pub(crate) static LENT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Verifies the decision against the live storage: the storage is live, the lengths lay out under its caps, the decision was made for those lengths under its record format, admission is open, and the volume's readiness admits a fill. Returns the pool and root, the geometry and both lengths.
#[inline(always)]
fn admitted_geometry<'s, P: Platform>(
    storage: &'s Storage<P>,
    admitted: Admitted,
    metadata_len: Option<usize>,
    body_len: Option<usize>,
) -> Result<Checked<'s>, FillReserveError> {
    let (live, root) = storage.live().ok_or(FillReserveError::TornDown)?;
    let geometry = object_geometry(
        metadata_len,
        body_len,
        root.metadata_cap,
        root.body_cap,
        &storage.record,
    )
    .map_err(FillReserveError::Layout)?;
    // The geometry accepted both lengths, so both are known.
    let lengths = (
        metadata_len.unwrap_or_default(),
        body_len.unwrap_or_default(),
    );
    admits(storage, admitted, lengths)?;
    Ok(((live, root), geometry, lengths))
}

/// Whether `admitted` was decided for `lengths` under the storage's record format, the admission is open and the volume's readiness admits a fill.
#[inline(always)]
fn admits<P: Platform>(
    storage: &Storage<P>,
    admitted: Admitted,
    lengths: (usize, usize),
) -> Result<(), FillReserveError> {
    if !admitted.describes(lengths.0, lengths.1, &storage.record) {
        return Err(FillReserveError::Superseded);
    }
    if storage.is_closed() {
        return Err(FillReserveError::Closed);
    }
    match storage.readiness.fill_refusal() {
        Some(refusal) => Err(refusal.into()),
        None => Ok(()),
    }
}

/// What [`admitted_geometry`] checked: the live pool and root, the object's geometry and its known lengths.
type Checked<'s> = (
    (&'s super::owner::Pool, &'s super::image::RootDescriptor),
    ObjectGeometry,
    (usize, usize),
);

/// Verifies the decision against the live storage and claims the one extent of an object the decision admits as one, with its slot from the key's placement window, sharing the caller's budget; the cutoff is read before the gate attempt and again under the pool gate.
#[inline(always)]
fn claim<'s, P: Platform>(
    storage: &'s Storage<P>,
    admitted: Admitted,
    fingerprint: u64,
    metadata_len: Option<usize>,
    body_len: Option<usize>,
    budget: &mut WorkBudget,
) -> Result<(ExtentReservation<'s, P>, Option<TailPromise<'s>>), FillReserveError> {
    let (live, root) = storage.live().ok_or(FillReserveError::TornDown)?;
    let layout = AllocationLayout::new(
        metadata_len,
        body_len,
        root.metadata_cap,
        root.body_cap,
        &storage.record,
    )
    .map_err(|error| match error {
        // `reserve_storage` sends a decision of several extents to `reserve_sequence`, so this one describes no lengths that need several.
        LayoutError::MultipleExtents { .. } => FillReserveError::Superseded,
        error => FillReserveError::Layout(error),
    })?;
    admits(
        storage,
        admitted,
        (layout.metadata_len(), layout.body_len()),
    )?;
    // A record of one unit has no whole unit ahead of its tail, so it has no row on a shared page.
    let layout = match layout.units() > 1 && live.tail_units().joins() {
        true => layout.sharing(&storage.record),
        false => layout,
    };
    Ok(storage.reserve_layout(live, layout, Some(fingerprint), budget)?)
}

/// Routes `record`'s fingerprint, takes its shard gate within `tries` and, under it, reads the cutoff and the record, then claims `id`'s index place and both credits, names the place in the record's place word, and marks the record's row upload-granted with `id` and the object's `lengths` word, so a follower may join from that hold on; a `Corrupt` refusal poisons the gate. Precondition: `storage` granted `record` and the attempt's borrow holds it live.
#[inline(always)]
fn revalidate<P: Platform>(
    storage: &Storage<P>,
    record: &AttemptRecord<'_>,
    id: AllocationId,
    lengths: (u32, u32),
    readiness: ReadinessRead,
    tries: usize,
    budget: &mut WorkBudget,
) -> Result<(), FillReserveError> {
    let shard = record.shard;
    let index = storage.index().ok_or(FillReserveError::Superseded)?;
    let (live, root) = storage.live().ok_or(FillReserveError::TornDown)?;
    let route = index
        .hasher
        .reroute_prefetching(record.fingerprint, &index.geometry, budget, Prefetch::NONE)
        .map_err(|error| match error {
            RouteError::BudgetExhausted => FillReserveError::BudgetExhausted,
            RouteError::NoEnabledShard => FillReserveError::Superseded,
        })?;
    // The grant routed this fingerprint to `shard`; a different route
    // supersedes the attempt.
    if route.shard() != shard || index.hasher.installed() != record.installed {
        return Err(FillReserveError::Superseded);
    }
    let table = storage
        .fill_table(shard)
        .ok_or(FillReserveError::Superseded)?;
    let image = index
        .image
        .shard(shard)
        .ok_or(FillReserveError::Contended)?;
    // SAFETY: the index mapping is owned and initialized while the storage is live, which the attempt's borrow guarantees.
    let (gate, control) = unsafe { (image.gate(&index.mapping), image.control(&index.mapping)) };
    // Revalidation explicitly releases or poisons the gate on every normal exit. Dropping a guard that still holds the gate therefore signals a panic during revalidation, even if the caller was already unwinding.
    let guard = take_gate(gate, control, tries, budget)?.poison_on_unwind();
    probe::note(Primitive::GateTaken);
    // SAFETY: the storage is live, `table` is one of its root image's tables, and the gate hold just taken makes the keys' `&mut` the only reference into them for the hold.
    let hold = unsafe { storage.fill_hold(table) };
    let outcome = check(storage, &hold, record, readiness, budget).and_then(|()| {
        // SAFETY: as for the fill hold, under the same gate hold.
        let mut tables = Tables {
            shard: image,
            hold: unsafe { image.hold(&index.mapping) },
            control,
        };
        let claimed =
            place_claim::claim(storage, &mut tables, &route, id, root.lease_limit, budget)?;
        let position = record.position(hold.view.states);
        hold.places[position] = claimed.word();
        record.row.mark_ready(id.record_tag(), lengths.0, lengths.1);
        Ok(())
    });
    match outcome {
        Err(FillReserveError::Corrupt) => guard.poison(),
        _ => guard.release(),
    }
    if matches!(outcome, Err(FillReserveError::IndexFull)) {
        live.ask_sweep();
    }
    outcome
}

/// The revalidation under the gate: the cutoff, the readiness word when `readiness` is `Read`, then one paid visit of the record and one paid comparison of its key.
#[inline(always)]
pub(super) fn check<P: Platform>(
    storage: &Storage<P>,
    hold: &FillHold<'_, '_>,
    record: &AttemptRecord<'_>,
    readiness: ReadinessRead,
    budget: &mut WorkBudget,
) -> Result<(), FillReserveError> {
    // `SeqCst` orders this reservation with concurrent close operations.
    if storage.closed().load(Ordering::SeqCst) {
        return Err(FillReserveError::Closed);
    }
    // A placement completed in an earlier call read the word only at its placements, so a close or a withdrawal since then refuses the hold before it claims anything.
    if readiness == ReadinessRead::Read
        && let Some(refusal) = storage.readiness.fill_refusal()
    {
        return Err(refusal.into());
    }
    budget.debit(WorkKind::Visit)?;
    probe::note(Primitive::Load);
    let next_serial = hold.view.control.next_serial.load();
    let word = record.state.load(Ordering::Relaxed);
    let decoded = fill::decode(word, next_serial).map_err(|_| FillReserveError::Corrupt)?;
    let current = matches!(
        decoded,
        Record::Occupied {
            serial,
            departed: false,
            revoked: false,
        } if serial == record.serial
    );
    if !current {
        return Err(FillReserveError::Superseded);
    }
    budget.debit(WorkKind::Comparison)?;
    if !same_key(&hold.keys[record.position(hold.view.states)], &record.key) {
        return Err(FillReserveError::Superseded);
    }
    Ok(())
}

#[inline(always)]
fn same_key(a: &Key, b: &Key) -> bool {
    const _: () = assert!(size_of::<Key>() == 32);
    let word = |key: &Key, at: usize| {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&key[at..at + 8]);
        u64::from_ne_bytes(bytes)
    };
    (word(a, 0) ^ word(b, 0))
        | (word(a, 8) ^ word(b, 8))
        | (word(a, 16) ^ word(b, 16))
        | (word(a, 24) ^ word(b, 24))
        == 0
}
