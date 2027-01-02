//! The volume owner: attach, the read entries [`Volume::read`] and [`Volume::read_key`], cancel, close, release and its reports.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::allocation::AllocationId;
use super::super::budget::WorkBudget;
use super::super::device::{
    AttachFacts, AttachShape, BorrowUntilDrop, Buffer, BufferArena, CommandTable, CommandToken,
    DeviceNotes, Disk, EbsCounters, FewWrites, IO_UNIT, PersistenceProfile, PoolKind,
    QuiesceProgress, Quiesced, ReadShare, Refusal, Rejected, SMALL_EXTENT, StatisticsHandle,
    TableReport, Terminal, ValidDeviceGeometry, check_geometry, check_reserve,
    reservation_slot_bytes, slot_of,
};
use super::super::extent::ExtentLocator;
use super::super::geometry::EXTENT_PAYLOAD;
use super::super::held::Held;
use super::super::image::PoolDescriptor;
use super::super::join::{FillFollower, JoinedReadError, Observed, Sought, SoughtError};
use super::super::kept::KEPT_MAX;
use super::super::lease::{ExtentLease, ReadRight, release_right};
use super::super::ledger::EngineBudget;
use super::super::lookup::LookupError;
use super::super::os::Platform;
use super::super::owner::{Pool, Storage};
use super::super::portable::{ClockReport, PhysicalClock, ProviderShape};
use super::super::prepare::PreparedLookup;
use super::super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, RecordIdentity, ValidRecordConfig,
};
use super::super::recovery::checkpoint::UNIT_LEN;
use super::super::recovery::{Area, JournalWords};
use super::super::register::Registration;
use super::super::tail_page::MEMBER_UNITS;
use super::super::tail_page::TAIL_ROWS;
use super::clock::Clock;
use super::composed::{Composed, Counts, Driven, Pooled};
use super::config::{AttachError, TickConfig};
use super::helpers::contain;
use super::metadata::{
    Metadata, Reading, cells, mark_words, readings_len, root_area_len, survey_reads,
};
use super::read::{
    Ahead, Aheads, Command, ControlRefusal, Extent, Grant, Holder, JoinedRefusal, KeyRead,
    KeyReadError, MAX_READ_AHEAD, Noted, Places, RawRead, ReadOp, ReadRecord, ReadRefusal,
    ReadRefused, ReadSpan, ReadStatus, Row, Seconds, Sequence, Stage, Tail, ValidatedChunk,
    windows_of,
};
use super::ready::{SlotSet, WaitingSet};
use super::tick::{Submission, Unsubmitted};
use super::write::{EndedSets, WriteRecord};
use crate::index::Key;
use crate::records::Records;

const UNIT: u64 = IO_UNIT as u64;

/// Which record an outstanding command belongs to.
#[derive(Debug, Clone, Copy)]
pub(super) enum Owner {
    Read(u32),
    /// `slot` identifies the write set; `span` identifies the payload units the command writes.
    Write {
        slot: u32,
        span: ExtentLocator,
    },
    /// A joined write command: the index of its run record.
    Run(u32),
    /// The metadata command of a cell, the root cell or the journal cell.
    Metadata(u32),
    /// The `following` module maps the following-read token to `Owner::Following`.
    Following,
    Rewrite(u32),
}

/// Token bindings a volume keeps, reserved at attach so recording one allocates nothing.
#[cfg(test)]
const BOUND_ROOM: usize = 1 << 14;

#[cfg(test)]
fn written_room<T: Clone>(filler: T) -> Vec<T> {
    let mut room = Vec::with_capacity(BOUND_ROOM);
    room.resize(BOUND_ROOM, filler);
    room.clear();
    room
}

/// The owner a command token was bound to when the volume accepted its command: a write set with its fill's serial, or a read record's slot and generation.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bound {
    Write {
        set: super::write::WriteSet,
        serial: u64,
    },
    Read {
        slot: u32,
        generation: u64,
    },
    /// A metadata command of metadata block `block`.
    Metadata {
        block: u64,
    },
}

/// One outstanding command, keyed in the token map by its token's table slot.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mapped {
    pub(super) token: CommandToken,
    pub(super) owner: Owner,
}

/// What attach's checks derived, named so no two of its counts can trade places.
pub(super) struct Plan {
    read_windows: u32,
    read_fine: Option<(u64, u32)>,
    few: Option<FewWrites>,
    write_max: u32,
    write_part: u32,
    max_chunks: u32,
    max_units: u32,
    write_sets: u32,
    area: Area,
    charged: EngineBudget,
    warm: Option<super::warm::Planned>,
    /// The owner's recovery I/O share, admitting the largest recovery read plus one suffix block.
    io: super::super::recovery::IoShare,
    cells: usize,
    /// Units one checkpoint-unit command carries at most.
    pass_run: u32,
    joins_runs: bool,
    journal_run: u32,
    /// The checkpoint-unit read-back copy holds `unit_copy` bytes.
    unit_copy: usize,
    read_share: ReadShare,
    whole_unit: bool,
    side_by_side: bool,
    one_copy: bool,
    small_join: Option<u32>,
    pages_out: Option<u32>,
    pages_part: u32,
    page_wait_us: u64,
    writes_tails: bool,
    lends_large: bool,
    order: super::write::ReadOrder,
    pace: super::pace::Pace,
    following: Option<super::following::Following>,
    /// `Lending::bytes` and `Lending::new` use the same pair: total fill records across all index shards, then piece count.
    lending: (usize, usize),
}

impl Plan {
    /// `true` where the budget holds the cold plan of a warm source and not its warm plan.
    pub(super) fn unfit(&self) -> bool {
        self.warm.is_some_and(|plan| plan.envelope == 0)
    }
}

pub(super) struct Lent<'v> {
    pub(super) warm: Option<super::warm::Sourced<'v>>,
    pub(super) clock_bytes: usize,
    pub(super) label: super::super::recovery::Labeled,
    pub(super) of_session: bool,
    pub(super) bounds: &'v crate::failover::bounds::Bounds,
    pub(super) machine_bounds: bool,
}

impl<'v> Lent<'v> {
    pub(super) fn of(authority: &'v super::authority::ServingAuthority) -> Self {
        Self {
            warm: authority.warm.as_deref().map(|source| source.sourced()),
            clock_bytes: size_of_val(&*authority.clock),
            label: authority.label,
            of_session: authority.machine.built_from(&authority.session),
            bounds: &authority.bounds,
            machine_bounds: authority.bounds == authority.machine.bounds(),
        }
    }
}

/// Drops the authority an attach took at its claim and the physical clock it was given, each inside an unwind
/// boundary of its own: a drop that unwinds reaches neither the other value nor the frame that ends the attach.
fn disposed(authority: super::authority::ServingAuthority, clock: Box<dyn PhysicalClock>) {
    let _ = contain(move || drop(authority));
    let _ = contain(move || drop(clock));
}

/// The read path's shape, as [`Volume::read_shape`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadShape {
    /// The record chunk length, which is also each read window's length.
    pub chunk_len: u32,
    /// Bytes of one read-response buffer.
    pub response_buffer_len: u32,
    /// Read-response buffers in the arena.
    pub response_buffers: u32,
    /// Read-response buffers free now.
    pub response_free: u32,
    /// The device's largest transfer.
    pub max_transfer: u32,
    /// Bytes of the largest admissible local header.
    pub header_max: u32,
    /// Read operation records: the most reads in flight at once.
    pub read_ops: u32,
    /// Read operation records a read holds now.
    pub read_live: u32,
    /// Commands a read may submit ahead of its current one, under the conditions [`Volume::can_read_ahead`] checks.
    pub read_ahead: u8,
    /// The most record windows one read command carries, and so the most verified window checksums one chunk has.
    pub read_windows: u32,
    /// The read commands of the largest record where the volume cuts it finer than its buffers and holds objects of one
    /// extent alone, and `u32::MAX` on every other volume.
    pub record_commands: u32,
    /// `get_bytes` caps the total record bytes across the concurrent reads of an owner.
    pub get_bytes: Option<u64>,
}

impl ReadShape {
    fn over<P: Platform>(
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        max_transfer: u32,
        fine: Option<(u64, u32)>,
    ) -> Self {
        let pool = arena.config().pool(PoolKind::ReadResponse);
        let header_max = storage.pool.image.largest.header_bytes(0);
        let chunk_len = storage.record.chunk_len();
        let read = ReadSpan::new(chunk_len, pool.buffer_len, max_transfer, header_max);
        let write_max = (arena.config().pool(PoolKind::ReceiveWrite).buffer_len).min(max_transfer);
        let (read_windows, _) = read.meeting(chunk_len, write_max);
        let largest = storage.pool.image.largest;
        let end = largest.units(0) * UNIT;
        let command = u64::from(windows_of(read_windows, fine, end)) * u64::from(chunk_len);
        Self {
            chunk_len,
            response_buffer_len: pool.buffer_len,
            response_buffers: pool.count,
            response_free: arena.report(PoolKind::ReadResponse).free,
            max_transfer,
            header_max: header_max as u32,
            read_ops: storage.read_ops,
            read_live: 0,
            read_ahead: storage.read_ahead,
            read_windows,
            record_commands: fine.map_or(u32::MAX, |_| end.div_ceil(command) as u32),
            get_bytes: None,
        }
    }
}

/// Counters over the volume's life. Read and write counters count commands: every submitted command whose terminal the volume applies ends as done or failed exactly once, so `submitted == done + failed + in flight` for reads and for writes.
/// The status counters count delivered `Done` events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VolumeReport {
    pub reads_submitted: u64,
    /// Each table or driver refusal increments this counter, including initial read commands and later commands submitted by grants or ticks. Each refused retry counts separately; `reads_submitted` counts accepted commands.
    pub reads_refused: u64,
    /// Read commands whose bytes arrived successfully.
    pub reads_done: u64,
    /// Read commands that failed, were quiesced or ended abandoned after a cancel or a deadline.
    pub reads_failed: u64,
    pub writes_submitted: u64,
    /// `write_members` counts members across submitted payload write commands.
    pub write_members: u64,
    /// Write commands the table or its driver refused; a refused command never counts as submitted.
    pub writes_refused: u64,
    /// `writes_kept_back` alone counts payload writes that READ-ORDER holds back before they reach the table.
    pub writes_kept_back: u64,
    pub writes_done: u64,
    pub writes_failed: u64,
    /// Write commands submitted as a write list; each also counts in `writes_submitted`.
    pub write_lists: u64,
    pub write_lists_copied: u64,
    pub lends: u64,
    pub lends_checked: u64,
    /// Read commands that ended short; each also counts in `reads_failed`.
    pub short: u64,
    /// Counts reads with `ReadStatus::Complete`.
    pub complete: u64,
    pub complete_earlier: u64,
    /// Reads whose `Done` carried `Cancelled`.
    pub cancelled: u64,
    /// Reads whose `Done` carried `TimedOut`.
    pub timed_out: u64,
    /// Commands a cancel or a deadline moved into the table's quarantine over the volume's life; each stays there until its terminal or a proven stop, and the pool reports' `quarantined` counts the buffers there now.
    pub quarantines: u64,
    /// Reads whose `Done` carried a `HeaderMismatch`; `lookup_false_positives` counts the first extents' `Key` ones among them.
    pub header_mismatch: u64,
    /// Reads whose `Done` carried a `ChunkMismatch`.
    pub chunk_mismatch: u64,
    /// `reads_kept` counts commands that use the kept-bytes table for the record's last bytes.
    pub reads_kept: u64,
    pub kept_refused: u64,
    pub pages_read: u64,
    pub rows_waited: u64,
    pub rows_dropped: u64,
    /// Bytes of arrived reads that ticks folded into their running header and chunk checksums, each tick within its `validate_bytes` budget.
    pub validated_bytes: u64,
    /// Reads whose `Done` carried `HeaderMismatch(Key)` at the first extent:
    /// the record header named a key other than the lease's. The lease is on an object of a
    /// different key with an equal fingerprint, or the extent holds a stale
    /// record of another key.
    pub lookup_false_positives: u64,
    /// Reads whose first command waited for room under a kept grant, for a later tick to submit.
    pub reads_waited: u64,
    /// Read commands submitted ahead of their read's current command; each also counts in `reads_submitted`.
    pub reads_ahead: u64,
    /// Terminals whose token the volume did not map, and completions a tick's table poll matched to no command.
    pub stale: u64,
    /// Metadata commands the table accepted; the read and write counters above count payload commands only.
    pub metadata_submitted: u64,
    /// Metadata submits the table or its driver refused.
    pub metadata_refused: u64,
    /// Metadata reads whose bytes arrived and metadata writes whose terminal was `Written`.
    pub metadata_done: u64,
    /// Metadata terminals that reported `Failed`, `Quiesced` or `Abandoned`, a retried `Failed` terminal included.
    pub metadata_failed: u64,
    /// Warm reads of named-slot units or suffix blocks whose terminal reported the NVMe status Unrecovered Read Error; each also counts in `metadata_failed`.
    pub metadata_unreadable: u64,
    /// Following reads the table accepted.
    pub following_sent: u64,
    /// Following reads whose terminal reported `Failed`.
    pub following_failed: u64,
    /// Following reads whose terminal the volume applied, on every outcome.
    pub following_ended: u64,
    pub holder_refused: u64,
    pub read_errors: u64,
    pub write_errors: u64,
    /// `pairs_refused` counts read range-object pairs that `FailedWrites::record_read` refuses.
    pub pairs_refused: u64,
    /// The physical-clock provider's trust state, the monotonic sample after its last trusted reading, and the publications that persisted no portable pair, by cause.
    pub clock: ClockReport,
    pub statistics: Option<EbsCounters>,
    pub notes: DeviceNotes,
}

/// What one [`Volume::poll_storage`] call did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Commands the tick submitted: those of kept grants spent once their command verified, and retries of grants whose submit found the pool, the table or the device queue full.
    /// `submitted` includes commands covered by `submit_burst` plus up to one joined command per open run.
    pub submitted: u32,
    pub terminals: u32,
    pub validated_bytes: usize,
}

/// The one device volume of a [`Storage`], driven by one owner thread.
///
/// The volume borrows its storage and the integrator's buffer arena and owns the command table, the read-operation array with its chunk-table copies and its ready and waiting sets of read slots, the write-set array, the token map and a terminal scratch vector, all allocated once at attach.
/// It is the storage's one payload path: [`WritableFill::receive`](super::super::WritableFill::receive) writes a fill's record through its write sets, [`Volume::read`] reads a hit's object under its [`ExtentLease`], and [`Volume::read_key`] reads it under its lookup's right.
/// Its `_borrows` field keeps the storage and the arena borrowed until the volume drops.
///
/// A volume cannot leave its thread or be shared:
///
/// ```compile_fail,E0277
/// use kestrike::storage::{Disk, Platform, Volume};
///
/// fn requires_send<T: Send>(_: T) {}
///
/// fn send<P: Platform + Send + Sync, D: Disk + Send>(volume: Volume<'_, '_, P, D>) {
///     requires_send(volume);
/// }
/// ```
///
/// ```compile_fail,E0277
/// use kestrike::storage::{Disk, Platform, Volume};
///
/// fn requires_sync<T: Sync>(_: &T) {}
///
/// fn share<P: Platform + Send + Sync, D: Disk + Sync>(volume: &Volume<'_, '_, P, D>) {
///     requires_sync(volume);
/// }
/// ```
///
/// The storage cannot be finalized while a volume borrows it:
///
/// ```compile_fail,E0502
/// use kestrike::storage::{
///     BufferArena, Disk, EngineBudget, LinuxPlatform, PhysicalClock, Storage, TickConfig, Volume,
///     WorkBudget,
/// };
///
/// fn finalize_under_volume<D: Disk>(
///     mut storage: Storage<LinuxPlatform>,
///     arena: BufferArena<LinuxPlatform>,
///     disk: D,
///     clock: Box<dyn PhysicalClock>,
///     authority: kestrike::storage::ServingAuthority,
/// ) {
///     let tick = TickConfig { submit_burst: 1, terminal_burst: 1, validate_bytes: 1 };
///     let Ok(_volume) = Volume::attach(&storage, &arena, disk, clock, authority, 2, tick, &mut EngineBudget::new(1 << 20)) else {
///         return;
///     };
///     let _ = storage.finalize(&mut WorkBudget::new(1));
/// }
/// ```
pub struct Volume<'s, 'a, P: Platform, D: Disk> {
    /// Owner-thread window, token, joined evidence and Report custody.
    pub(super) authority: super::authority::ServingAuthority,
    pub(super) storage: &'s Storage<P>,
    /// The storage's pool descriptor, immutable for the storage's life; every read and write command takes its device range from [`PoolDescriptor::device_range`].
    pub(super) descriptor: &'s PoolDescriptor,
    pub(super) journal_words: &'s JournalWords,
    pub(super) arena: &'a BufferArena<P>,
    pub(super) table: CommandTable<'a, D>,
    pub(super) crc: Crc32c,
    /// The tenure's session the bootstrap wrote, which every payload record header a fill of this volume writes carries; zero until both RESET roots are persisted or the warm bootstrap commits allocation readiness, which writes no root.
    pub(super) session: u64,
    pub(super) metadata: Metadata<'a>,
    /// The recovery report as the attach records it.
    pub(super) recovery: super::report::Recorder,
    /// The volume's recovery I/O share, the one owner of its accounting.
    pub(super) recovery_io: super::super::recovery::IoShare,
    /// A warm bootstrap charges its reader estimate and install allocations to the volume's budget for the volume's
    /// lifetime.
    pub(super) budget: EngineBudget,
    pub(super) record: ValidRecordConfig,
    pub(super) tick: TickConfig,
    /// [`ReadSpan::meeting`] caps the number of whole record-aligned windows per read command.
    pub(super) read_windows: u32,
    /// Which records leave in commands of fewer windows than `read_windows` (`KindFacts::fine_cut`).
    pub(super) read_fine: Option<(u64, u32)>,
    /// Bytes one write command may carry: `min(receive-write buffer length, max_transfer)`.
    pub(super) write_max: u32,
    /// [`ReadSpan::meeting`] caps the bytes of each write command of a record that [`lists`](Self::lists) and leaves in parts.
    pub(super) write_part: u32,
    /// `pass_run` caps each checkpoint-unit command at
    /// `max(1, min(maintenance buffer length, long, io.bulk_room()) / UNIT_LEN)` units, where `long` is
    /// `max(min(long_write, long_read), geometry.max_transfer())`.
    pub(super) pass_run: u32,
    pub(super) joins_runs: bool,
    /// `journal_run` caps each suffix-block command at
    /// `max(1, min(maintenance buffer length, max(long_write, geometry.max_transfer())) / UNIT_LEN)` units.
    pub(super) journal_run: u32,
    /// The most chunks a header whose lengths fill at most `max_units` units can name: each read slot's share of `crcs`.
    pub(super) max_chunks: u32,
    /// Units of the largest admissible extent; a read of a longer locator is refused.
    pub(super) max_units: u32,
    pub(super) reads: Records<ReadRecord<'a>>,
    /// This pool lends `Places` to reads that submit a command ahead.
    #[expect(
        clippy::vec_box,
        reason = "a read borrows its places as the box, so a lend moves one pointer"
    )]
    pub(super) places: Vec<Box<Places<'a>>>,
    pub(super) seconds: Seconds,
    /// Table slots reads may hold at once, `1 <= read_commands < depth`.
    pub(super) read_commands: u32,
    /// `read_free` equals `read_commands` minus the number of occupied read slots. Each read command, including the following read, occupies one slot under a mapped token from submission acceptance through terminal application.
    /// `read_free` is zero exactly when read commands occupy the entire read share. [`share_full`](Self::share_full) reports the share full when `read_free` is at most the number of read slots writes have borrowed.
    pub(super) read_free: u32,
    /// Commands a read may submit ahead of its current one, under the conditions [`can_read_ahead`](Self::can_read_ahead) checks.
    pub(super) read_ahead: u8,
    pub(super) shares_tails: bool,
    /// [`write_room`](Self::write_room) also counts unclaimed metadata slots and, while `read_share` is `Lent`, lent read slots.
    pub(super) write_commands: u32,
    /// [`write_room`](Self::write_room) counts lent read slots when `read_share` is `Lent`, the `ebs` kind's read share; the `nvme` and `hdd` kinds attach `Kept`.
    pub(super) read_share: ReadShare,
    pub(super) whole_unit: bool,
    /// Whether a read of several commands submits them one behind another in the waiting pass: the row's `side_by_side`, on a volume that reads ahead.
    pub(super) side_by_side: bool,
    /// Whether a read of several commands has submitted its first one since the last tick, while the caller has still to grant its further ones.
    pub(super) parts_due: bool,
    pub(super) one_copy: bool,
    pub(super) touches: Option<super::touches::Touches>,
    pub(super) touches_taken: bool,
    pub(super) rewrites: super::rewrite::Rewrites,
    pub(super) fill_waits: bool,
    pub(super) pair_waits: Option<super::write::WriteSet>,
    pub(super) pair_paid: bool,
    pub(super) pair_rests: bool,
    pub(super) small_join: Option<u32>,
    pub(super) pages_out: Option<u32>,
    pub(super) pages_part: u32,
    pub(super) page_wait_us: u64,
    pub(super) lends_large: bool,
    pub(super) order: super::write::ReadOrder,
    /// Write commands charged against the write share, the unclaimed metadata slots and the lent read slots: each from before its driver call to its applied terminal, a definite refusal, or the proven stop that fails a submit whose driver call unwound.
    pub(super) write_held: u32,
    /// The most write commands `write_held` counts at once, lent read slots among them (OPEN-WRITES-BOUND in the
    /// `write` module). An attach leaves it at `u32::MAX`, under which the shares and the lending alone bound the
    /// writes; [`bound_open_writes`](Self::bound_open_writes) sets it.
    pub(super) open_writes: u32,
    pub(super) large: super::write::LargeWrites,
    pub(super) get_bytes: Option<u64>,
    /// Write commands whose end lowered their set's outstanding count: one for each applied terminal, and one for each submit whose driver call unwound, at the proven stop that fails it. A submit the driver refuses leaves its set's count as the call found it and adds nothing here. A set's outstanding count falls only where this rises, so while it stands every set's count is at or above the value last read.
    pub(super) write_ends: u64,
    pub(super) client_writes: super::write::ClientWrites,
    pub(super) write_strayed: bool,
    pub(super) ended: EndedSets,
    /// A flush sets `refusal_saved` when it saves a refusal; [`take_refusal_saved`](Self::take_refusal_saved) clears the flag.
    pub(super) refusal_saved: bool,
    /// The ready set contains read slots whose operations have tick work.
    /// A submit whose driver call unwound loses the volume; a tick that unwinds may leave its slot's bit set until the next tick, which visits every live record of the lost volume and clears it, and the unwound record ends at its deadline or at the first tick after the proven stop.
    pub(super) ready: SlotSet,
    /// The read slots of an open volume whose operation holds a kept grant and whose last submit was [`Submission::Busy`] or [`Submission::Deferred`], or which a tick left waiting with no submit: a `Stage::Next` read, outside the ready set with its deadline under `next_deadline`, or a read whose command ahead found no room, which may also be in the ready set while it verifies.
    /// The set marks the members that wait for a command of the read share, and a read's first submit and a grant's submit, and in the tick's scan a kept grant's next command and a hand-off's command ahead, wait behind the marked members alone; a member whose last submit found the share with room and waits for its sequence locator, a response buffer, the table or the device queue carries no mark until a tick, or a terminals call about to take terminals, finds the read share full (`share_full`).
    pub(super) waiting: WaitingSet,
    /// Each read slot's copy of its header's chunk table, `max_chunks` entries per slot.
    pub(super) crcs: Box<[u32]>,
    /// Each read-response buffer's row of the verified checksums of the windows its chunk spans, `read_windows` entries per buffer, written when the chunk is handed off and read through [`chunk_crcs`](Self::chunk_crcs) while the chunk lives.
    pub(super) window_crcs: Box<[u32]>,
    pub(super) writes: Records<WriteRecord<'s>>,
    pub(super) lending: super::write::Lending<'a>,
    pub(super) write_join: u32,
    pub(super) segment_end: u64,
    pub(super) sent_end: u64,
    pub(super) adjoining: bool,
    pub(super) company: super::write::Company,
    pub(super) runs: Box<[super::write::Run<'a>]>,
    pub(super) open_runs: std::collections::VecDeque<u32>,
    pub(super) idle_runs: Vec<u32>,
    pub(super) tails: super::tail::Tails<'s, P>,
    /// Indexed by a token's table-slot bits; holds the full token, compared on every terminal.
    pub(super) tokens: Box<[Option<Mapped>]>,
    /// Terminals taken from the table and not yet applied, at most `terminal_burst`.
    pub(super) scratch: Vec<Terminal<'a>>,
    pub(super) report: VolumeReport,
    /// The physical-clock provider attach took, read by a publication made a millisecond or more of the monotonic clock after the latest reading's sample.
    pub(super) clock: Clock,
    pub(super) closed: bool,
    pub(super) ahead: bool,
    pub(super) returning: bool,
    /// Sticky once the table's admission was seen `Lost` or a driver call unwound; each tick and each `close` latch it first, because a proven stop moves the table's admission from `Lost` to `Stopped`.
    pub(super) lost: bool,
    /// The flag stays set during a tick, `close`'s quiesce, and each driver loss query outside a tick. If any of those operations unwinds, the flag stays set and marks the volume lost. [`is_lost`](Volume::is_lost) uses a `Cell` to set the flag through `&self`.
    pub(super) armed: Cell<bool>,
    /// Set once the table proved a stop and delivered every record, or `close` reported `Quiesced`: no command can touch host memory again.
    pub(super) quiesced: bool,
    /// The microseconds a [`close_for_terminals`](Self::close_for_terminals) leaves the driver running for the terminals of its open commands (CLOSE-TAKES-TERMINALS), zero on a volume no caller armed.
    pub(super) close_wait_us: u64,
    /// The platform's clock sample at the volume's first close that waited, behind following reads or for the terminals of its open commands (ONE-DEADLINE).
    pub(super) closing: Option<u64>,
    /// Set by a close that goes on to the table's quiesce; every later close goes on to it as well.
    pub(super) stop_asked: bool,
    /// Write submits whose driver call unwound, each still counted in its set's `outstanding` until the first tick after the proven stop with every taken terminal applied, or `release`.
    pub(super) unwound_writes: u32,
    /// Payload commands the owner's turn may still submit, set by `begin_write_turn`; a flush submits a run only while one is left. `None` on a volume that no owner turn drives, whose flushes submit every run.
    pub(super) turn_writes: Option<u32>,
    pub(super) turn_us: Option<u64>,
    pub(super) run_opened_us: Option<u64>,
    /// `begin_write_turn` captures the hold at turn start; `owed_runs` and `first_stays` use that value throughout the turn.
    pub(super) pace: super::pace::Pace,
    pub(super) joins: u64,
    /// Set when the device queue refused a Report, another reservation command or a metadata command as full; the tick's work step clears it ahead of its Report and reads it to end the call's submits.
    pub(super) queue_full: bool,
    /// Every accepted command's token and the owner it was bound to, in acceptance order, within the room reserved at attach; `bound_overflow` marks an acceptance past it.
    #[cfg(test)]
    pub(super) bound: Vec<(CommandToken, Bound)>,
    #[cfg(test)]
    pub(super) bound_overflow: bool,
    /// Every read identity the volume minted, in order, within the room reserved at attach; each is minted before its read's first fallible submit, and `minted_overflow` marks one past the room.
    #[cfg(test)]
    pub(super) minted: Vec<(u32, u64)>,
    #[cfg(test)]
    pub(super) minted_overflow: bool,
    /// A scan starts at `cursor`; each tick that serves, one with at least two spare output slots, a live read and work to do, advances `cursor` by one to rotate access to the budget, and every other tick leaves it.
    pub(super) cursor: u32,
    /// The tick's waiting pass starts at `waiting_cursor`, which moves to the slot after each read the pass submits and stays on every other call, so the pass reaches every member of the waiting set within one round of it.
    pub(super) waiting_cursor: u32,
    /// A lower bound on the deadlines of the records outside the ready set: every `Stage::Reading` record, every read waiting for a grant, every member of the waiting set and every record whose submit unwound; a tick at or past it visits every live record.
    pub(super) next_deadline: u64,
    /// Dropping the volume is a use of its storage and arena borrows.
    _borrows: (BorrowUntilDrop<'s>, BorrowUntilDrop<'a>),
    pub(super) pick_drained: std::cell::Cell<bool>,
    /// `metadata_step` uses samples at or above `sample_floor` for deadline checks and command stamps.
    pub(super) sample_floor: std::cell::Cell<super::metadata::Sample>,
    /// The next `metadata_step` call consumes the pending `asked` sample.
    pub(super) asked: std::cell::Cell<super::metadata::Sample>,
    pub(super) following: Option<super::following::Following>,
    pub(super) hits: Option<super::hit_checks::HitChecks>,
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// Attaches the storage's one volume over `disk` with a command table of `depth` slots and starts its bootstrap.
    ///
    /// Attach derives the persistence profile from the driver's [`Disk::attach_facts`] and tiles the storage's metadata prefix in blocks of the profile's unit, every block qualifying. After a [`Storage::withdraw`](super::super::Storage::withdraw) the volume attaches `Withheld`, which suspends bootstrap command submission and keeps [`metadata_outcome`](Self::metadata_outcome) at `Bootstrapping`.
    /// The ticks authorized by the serving machine run the bootstrap ([`metadata_outcome`](Self::metadata_outcome)). It opens with the attach gate, which passes at once on the restart's fencing-boundary value an authority from `ServingAuthority::restarted` carries, and otherwise, under a serving machine that holds a token, runs Register, type-2 Acquire and Report, the only commands before it, while the readiness stays `Detached`; the gate pass admits the driver's medium commands ([`Disk::admit_medium`]); a gate refusal ends the bootstrap `Unfenced` and closes admission, and a driver without reservation commands refuses `Unsupported`. After the gate passes the readiness moves to `Loading` and the ticks read root slot A, then B, and RESET both slots under the authority's [`Session`](super::super::Session), the slot without the highest root first, refusing typed when a slot is unreadable, unsupported or foreign, the slots disagree, or a valid root holds a generation at or above the session; with both slots invalid the volume waits for [`format`](Self::format).
    /// An authority carrying a [`WarmSource`](super::warm::WarmSource) runs the warm bootstrap in place of the RESET:
    /// after the gate the ticks probe root slot A, then B, and refuse `ForeignFormat` over a root pair of another
    /// encoding version and `SlotUnreadable` over a whole root of another version beside an unreadable slot.
    /// Receives refuse `Bootstrapping` until the volume opens: both RESET roots are persisted, or the warm bootstrap committed allocation readiness with no root write. Fill reservations and builder promises refuse `Bootstrapping` until the readiness reaches `Live`, which a matching [`begin_replay`](Self::begin_replay) reaches over no restored binding and [`complete_replay`](Self::complete_replay) reaches after one. Every record a fill then writes carries the session in its header, which every read checks before exposing payload bytes (IDENTITY-BEFORE-BYTES).
    /// A labeled volume begins replay through [`begin_replay_under`](Self::begin_replay_under), and `begin_replay` returns `NotReady` for it.
    ///
    /// The volume's arrays and command table's metadata share one charge. Attach allocates bounded Report scratch after validation and chooses the crc32c mechanism once.
    ///
    /// The integrator reserves the arena's receive-write pool for this volume's fills and its maintenance pool for this volume's metadata commands; attach trusts the integrator to enforce both preconditions. `ReceiveBuffersBelowFills` compares `fill_records + 1` with the receive-write buffers plus the receive-small buffers of at least `SMALL_EXTENT` bytes, each count less its retired buffers. A later segment's buffer comes from the receive-write pool, so some fill acquires one while the fills staged on that pool number fewer than its buffers that are not retired.
    ///
    /// # Errors
    ///
    /// The first failing check wins, and each refusal returns `disk` with `budget` unchanged and drops `clock`: `TornDown`, `Closed` once the storage's admission closed, `MissingKind` for the first storage kind the arena lacks, `ZeroTickField`, `Table` for the geometry, a zero depth, a depth above the device's, or an invalid reservation reserve, `VolumeExceedsDevice`, `BurstAboveDepth`, `ReadCommandsOutOfRange`, `ReadAheadOutOfRange`, `NoAttachFacts`, `Profile`, `Metadata`, `ZeroMetadataField`, `RecoveryLimits`, `MaintenanceShort`, `MetadataCommandsOutOfRange`, with a warm source `NamedSlot` and then `RecoveryLimits` for limits short of its read, `ClockScale`, `ChunkLenNotDividingBuffer`, `ReadCommandFit`, `WriteJoin`, `ReceiveBuffersBelowFills`, `Envelope`, `AuthoritySession` when the machine was built from another session, `AuthorityBounds` when the machine or driver limits disagree with the serving bounds, `RecoveryLimits` when the recovery I/O share's owner part is short of the largest recovery read plus one suffix block or the share is invalid, then `AlreadyAttached`.
    /// `attach` takes the authority by value, and an authority that no volume took drops inside an unwind boundary. Ahead of the claim of the storage the checks borrow it: behind a refusal, and behind an unwind of the driver's or the clock's code inside a check, this function drops it ahead of the refusal's return and ahead of the resume of the unwind's own payload. Behind the claim the attach drops it the same way where the command table's build refuses or unwinds. A drop that unwinds is contained and changes neither end: a refusal returns its error and `disk` with `budget` unchanged, and an unwind goes on with its own payload. A caller that keeps the authority through a refusal or an unwind ahead of the claim lends it to the crate-visible `attach_lent`.
    #[expect(
        clippy::too_many_arguments,
        reason = "attach takes explicit clock and authority inputs with its device and budgets"
    )]
    pub fn attach(
        storage: &'s Storage<P>,
        arena: &'a BufferArena<P>,
        disk: D,
        clock: Box<dyn PhysicalClock>,
        authority: super::authority::ServingAuthority,
        depth: u16,
        tick: TickConfig,
        budget: &mut EngineBudget,
    ) -> Result<Self, (AttachError, D)> {
        // The slot stands outside the boundary, so an authority the attach did not take at its claim is still in
        // it behind a refusal and behind an unwind. It drops inside a boundary of its own, where a drop that
        // unwinds reaches neither the result nor the payload.
        let mut lent = Some(authority);
        let attached = catch_unwind(AssertUnwindSafe(|| {
            let counts = Counts::of(storage, depth);
            Self::attach_lent(
                storage,
                arena,
                disk,
                clock,
                &mut lent,
                &counts,
                tick,
                (budget, 0),
            )
        }));
        let _ = contain(move || drop(lent));
        match attached {
            Ok(attached) => attached,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// [`attach`](Self::attach) over an authority its caller lends in `lent`, with the table depth and the read share of `counts` (COUNTS-AT-OR-UNDER in the `composed` module). The attach takes the authority out of `lent` at its claim of the storage, the point from which the storage's words are published under it.
    ///
    /// The volume's read operation records, its read share and its commands ahead are `counts`' own, which stand at or under the storage's, and the write share is what the depth leaves beside that read share. `attach` passes the storage's own read share.
    ///
    /// Ahead of the claim every check borrows the authority, so a refusal leaves it in `lent`, and so does an unwind of the driver's or the clock's code inside a check: the caller drops it where its own rules ask.
    /// Behind the claim the command table's build is the one call that reads the driver and the one step that can refuse. Where it refuses or unwinds, the attach drops the authority and then `clock`, each inside an unwind boundary of its own, ahead of the refusal's return and ahead of the resume of the unwind's own payload. A drop that unwinds there is contained and changes neither end: the refusal keeps its error and the unwind its payload.
    ///
    /// # Errors
    ///
    /// As [`attach`](Self::attach). Every refusal leaves the authority in `lent` but a `Table` refusal of the command table's build, which only a driver that answers its geometry or its reservation limits otherwise than it answered the checks reaches.
    ///
    /// # Panics
    ///
    /// When `lent` holds no authority at the call.
    #[expect(
        clippy::too_many_arguments,
        reason = "the lent form takes the inputs of attach"
    )]
    pub(crate) fn attach_lent(
        storage: &'s Storage<P>,
        arena: &'a BufferArena<P>,
        disk: D,
        clock: Box<dyn PhysicalClock>,
        lent: &mut Option<super::authority::ServingAuthority>,
        counts: &Counts,
        tick: TickConfig,
        (budget, later): (&mut EngineBudget, usize),
    ) -> Result<Self, (AttachError, D)> {
        let held = lent.as_ref().expect("the caller lends an authority");
        let depth = counts.depth();
        // Every check runs before the claim, on borrowed inputs, so a refusal hands the driver back and leaves the
        // authority lent.
        let checked = || -> Result<_, AttachError> {
            if storage.root().is_none() {
                return Err(AttachError::TornDown);
            }
            if storage.is_closed() {
                return Err(AttachError::Closed);
            }
            // A torn-down storage holds no pool to compose from, so the composition is read behind that check.
            let composed = Composed::of(storage).counted(counts);
            let plan = Self::plan(
                &composed,
                &Pooled::of(arena),
                &Driven::of(&disk),
                ProviderShape::of(&*clock),
                &Lent::of(held),
                depth,
                tick,
                (budget, later),
            )?;
            Ok((plan, composed))
        };
        let (
            Plan {
                read_windows,
                read_fine,
                few,
                write_max,
                write_part,
                max_chunks,
                max_units,
                write_sets,
                area,
                mut charged,
                warm,
                io,
                cells,
                pass_run,
                joins_runs,
                journal_run,
                unit_copy,
                read_share,
                whole_unit,
                side_by_side,
                one_copy,
                small_join,
                pages_out,
                pages_part,
                page_wait_us,
                writes_tails,
                lends_large,
                order,
                pace,
                following,
                lending,
            },
            composed,
        ) = match checked() {
            Ok(planned) => planned,
            Err(error) => return Err((error, disk)),
        };
        // The last read of the driver ahead of the claim. A driver answers the same limits for its whole life, so
        // this answer sizes the Report scratch and the write share alike.
        let limits = disk.reservation_limits();
        let read_ops = composed.read_ops;
        let runs = RunSizes::of(&composed, depth);
        // The relaxed swap elects a single attach through the bit's modification order.
        if storage.attached().swap(true, Ordering::Relaxed) {
            return Err((AttachError::AlreadyAttached, disk));
        }
        // The words take one publication in their life. A storage whose words another publication claimed is
        // attached by that publication's account, and this attach leaves its pair, layout and verdict as they stand.
        let words = storage.pool().journal_words();
        let Some(publication) = words.claim() else {
            return Err((AttachError::AlreadyAttached, disk));
        };
        let _ = storage.pool().place.allocate();
        let mut authority = lent.take().expect("the checks read the lent authority");
        if let Some(limits) = limits {
            let pair = crate::failover::evidence::Pair {
                exhid: crate::failover::identity::Exhid::new([1; 16])
                    .expect("nonzero scratch identity"),
                key: crate::failover::identity::Key::decode((1 << 32) | 1)
                    .expect("valid scratch key"),
            };
            authority.entries = vec![
                crate::failover::evidence::Registrant {
                    cntlid: 0,
                    holder: false,
                    pair
                };
                limits.registrants() as usize
            ]
            .into_boxed_slice();
            authority
                .pending
                .reserve_exact(limits.registrants() as usize);
        }
        authority.publish(&storage.readiness);
        // The bootstrap replaces the membership, so a capture pass or proof from before the gate rose cannot publish.
        storage.pool().replaced();
        let session = authority.session();
        // The attach binds one layout, the layout a warm source reads under and otherwise the layout the authority
        // carries from its volume record, and from here on the volume admits that layout alone for its checkpoint
        // units and suffix blocks. The publication stores the pair and the layout ahead of the verdict's release
        // store, so a reader that acquires the verdict reads both whole.
        publication.publish(
            (session.shard(), session.get()),
            authority.bound_layout(),
            area.block_write(),
        );
        let report_commands = limits.map_or(0, |limits| limits.commands());
        // Every check `CommandTable::new` makes passed above, and `trial` shows the budget covers its charge. The
        // build reads the driver again, behind the claim, so it runs inside an unwind boundary: where it unwinds,
        // or refuses for a driver that answers otherwise than it answered the checks, the authority and the clock
        // drop in boundaries of their own ahead of that end.
        let built = catch_unwind(AssertUnwindSafe(|| {
            CommandTable::new(disk, arena, depth, &mut charged)
        }));
        let table = match built {
            Ok(Ok(table)) => table,
            Ok(Err((error, disk))) => {
                disposed(authority, clock);
                return Err((AttachError::Table(error), disk));
            }
            Err(payload) => {
                disposed(authority, clock);
                resume_unwind(payload)
            }
        };
        *budget = charged;
        let mut metadata = Metadata::new(
            area,
            storage.metadata_retries,
            cells,
            (authority.label, unit_copy),
        );
        metadata.warm_source = (authority.warm.take().zip(warm)).map(|(source, plan)| {
            let source = match plan.envelope {
                0 => source.uncovered(),
                _ => *source,
            };
            Box::new((source, plan))
        });
        if writes_tails {
            storage.pool().tail_units().permit();
        }
        Ok(Self {
            authority,
            storage,
            descriptor: storage.pool().descriptor(),
            journal_words: words,
            arena,
            table,
            crc: Crc32c::detect(),
            session: 0,
            recovery: super::report::Recorder::default(),
            recovery_io: io,
            budget: EngineBudget::new(warm.map_or(0, |plan| plan.envelope)),
            metadata,
            record: storage.record,
            tick,
            read_windows,
            read_fine,
            write_max,
            write_part,
            pass_run,
            joins_runs,
            journal_run,
            max_chunks,
            max_units,
            reads: Records::new(read_ops),
            places: (0..places_of(read_ops, composed.read_ahead, composed.tail_slots > 0))
                .map(|_| Places::new())
                .collect(),
            seconds: Seconds::new(),
            read_commands: composed.read_commands,
            read_free: composed.read_commands,
            read_ahead: composed.read_ahead,
            shares_tails: composed.tail_slots > 0,
            write_commands: u32::from(depth)
                - composed.read_commands
                - storage.metadata_commands
                - report_commands,
            read_share,
            whole_unit,
            side_by_side,
            parts_due: false,
            one_copy,
            touches_taken: false,
            rewrites: super::rewrite::Rewrites::new(),
            fill_waits: false,
            pair_waits: None,
            pair_paid: true,
            pair_rests: false,
            touches: None,
            small_join,
            pages_out,
            pages_part,
            page_wait_us,
            lends_large,
            order,
            write_held: 0,
            open_writes: u32::MAX,
            large: super::write::LargeWrites::of(few, write_max),
            get_bytes: None,
            write_ends: 0,
            client_writes: super::write::ClientWrites::default(),
            write_strayed: false,
            ended: EndedSets::new(),
            refusal_saved: false,
            ready: SlotSet::new(read_ops),
            waiting: WaitingSet::new(read_ops),
            crcs: vec![0; read_ops as usize * max_chunks as usize].into_boxed_slice(),
            window_crcs: vec![
                0;
                arena.config().pool(PoolKind::ReadResponse).count as usize
                    * read_windows as usize
            ]
            .into_boxed_slice(),
            writes: Records::new(write_sets),
            lending: super::write::Lending::new(write_sets, lending.0, lending.1),
            write_join: storage.write_join,
            segment_end: 0,
            sent_end: 0,
            adjoining: false,
            company: super::write::Company::Comes,
            runs: (0..runs.records)
                .map(|_| super::write::Run::idle(runs.members))
                .collect(),
            tails: super::tail::Tails::new(runs.pages),
            open_runs: std::collections::VecDeque::with_capacity(runs.records),
            idle_runs: (0..runs.records as u32).rev().collect(),
            tokens: vec![None; usize::from(depth)].into_boxed_slice(),
            scratch: Vec::with_capacity(tick.terminal_burst as usize),
            report: VolumeReport::default(),
            clock: Clock::new(clock),
            closed: false,
            ahead: false,
            returning: false,
            lost: false,
            armed: Cell::new(false),
            quiesced: false,
            close_wait_us: 0,
            closing: None,
            stop_asked: false,
            unwound_writes: 0,
            turn_writes: None,
            turn_us: None,
            run_opened_us: None,
            pace,
            joins: 0,
            queue_full: false,
            #[cfg(test)]
            bound: written_room((
                CommandToken::from_raw(0),
                Bound::Read {
                    slot: 0,
                    generation: 0,
                },
            )),
            #[cfg(test)]
            bound_overflow: false,
            #[cfg(test)]
            minted: written_room((0, 0)),
            #[cfg(test)]
            minted_overflow: false,
            cursor: 0,
            waiting_cursor: 0,
            next_deadline: u64::MAX,
            _borrows: (BorrowUntilDrop::new(), BorrowUntilDrop::new()),
            pick_drained: std::cell::Cell::new(false),
            sample_floor: std::cell::Cell::new(super::metadata::Sample::NONE),
            asked: std::cell::Cell::new(super::metadata::Sample::NONE),
            following,
            hits: None,
        })
    }

    /// Holds the write commands that stand open at once to `most`, lent read slots counted
    /// (OPEN-WRITES-BOUND in the `write` module). The serving start calls it behind the attach with the open
    /// writes of the shape its gate derived. Writes already open keep their slots to their ends, and the room
    /// reads zero while they number `most` or more.
    pub(crate) fn bound_open_writes(&mut self, most: u32) {
        self.open_writes = most;
    }

    /// Holds each journal command to the run of an owner whose volume's rates are `stated`
    /// (`AttachShape::suffix_run_of`). The serving start calls it behind the attach.
    pub(crate) fn bound_journal_run(&mut self, stated: bool) {
        let kind = self.table.attach_facts().map(|facts| facts.kind);
        let most = kind.map_or(1, |kind| AttachShape::suffix_run_of(kind, stated));
        self.journal_run = self.journal_run.min(most as u32);
    }

    pub(crate) fn bound_gets(&mut self, bytes: Option<u64>) {
        self.get_bytes = bytes;
    }

    /// `shape_ahead` returns the pre-attachment [`ReadShape`], or `None` if `CommandTable::check_driver` rejects
    /// `disk`.
    pub(crate) fn shape_ahead(
        storage: &'s Storage<P>,
        arena: &'a BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Option<ReadShape> {
        let geometry = CommandTable::check_driver(disk, depth).ok()?;
        Some(ReadShape::over(
            storage,
            arena,
            geometry.max_transfer(),
            None,
        ))
    }

    /// The bytes [`attach`](Self::attach) charges for these inputs: the
    /// volume's arrays and its command table's metadata, after attach's
    /// checks that derive them.
    ///
    /// # Errors
    ///
    /// The first failing check of [`attach`](Self::attach) from `TornDown`
    /// through `ReceiveBuffersBelowFills`, `Envelope` when the volume's
    /// charge exceeds `usize::MAX`, then `AuthoritySession` when the machine was built from
    /// another session, `AuthorityBounds` when the machine or driver
    /// limits disagree with the serving bounds, and `RecoveryLimits` when
    /// the recovery I/O share's owner part is short or the share is invalid.
    pub fn attach_charge(
        storage: &'s Storage<P>,
        arena: &'a BufferArena<P>,
        disk: &D,
        clock: &dyn PhysicalClock,
        authority: &super::authority::ServingAuthority,
        depth: u16,
        tick: TickConfig,
    ) -> Result<usize, AttachError> {
        if storage.root().is_none() {
            return Err(AttachError::TornDown);
        }
        if storage.is_closed() {
            return Err(AttachError::Closed);
        }
        let plan = Self::plan(
            &Composed::of(storage),
            &Pooled::of(arena),
            &Driven::of(disk),
            ProviderShape::of(clock),
            &Lent::of(authority),
            depth,
            tick,
            (&EngineBudget::new(usize::MAX), 0),
        )?;
        Ok(plan.charged.used()
            + CommandTable::<D>::metadata_bytes(depth)
                .saturating_add(CommandTable::<D>::reservation_metadata_bytes(disk)))
    }

    /// Attach's checks after the teardown check, and the charges they
    /// derive, taken on a copy of `budget`.
    #[expect(
        clippy::too_many_arguments,
        reason = "the dry-run uses the same explicit attach inputs"
    )]
    pub(super) fn plan(
        composed: &Composed<'_>,
        pooled: &Pooled,
        driven: &Driven<'_>,
        clock: ProviderShape,
        lent: &Lent<'_>,
        depth: u16,
        tick: TickConfig,
        (budget, later): (&EngineBudget, usize),
    ) -> Result<Plan, AttachError> {
        if let Some(kind) = PoolKind::STORAGE
            .into_iter()
            .find(|kind| pooled.pool(*kind).count == 0)
        {
            return Err(AttachError::MissingKind(kind));
        }
        if tick.submit_burst == 0 || tick.terminal_burst == 0 || tick.validate_bytes == 0 {
            return Err(AttachError::ZeroTickField);
        }
        let geometry = check_geometry(driven.geometry, depth).map_err(AttachError::Table)?;
        let reserve = pooled.pool(PoolKind::Reservation);
        check_reserve(
            driven.reservation,
            (reserve.free, reserve.buffer_len),
            depth,
            geometry,
        )
        .map_err(AttachError::Table)?;
        let raw_bytes = composed.geometry.volume_units() * IO_UNIT as u64;
        if raw_bytes > geometry.capacity() {
            return Err(AttachError::VolumeExceedsDevice {
                raw_bytes,
                capacity: geometry.capacity(),
            });
        }
        let burst = tick.submit_burst.max(tick.terminal_burst);
        if burst > u32::from(depth) {
            return Err(AttachError::BurstAboveDepth { burst, depth });
        }
        let (read_ops, read_commands) = (composed.read_ops, composed.read_commands);
        if read_commands == 0 || read_commands >= u32::from(depth) {
            return Err(AttachError::ReadCommandsOutOfRange {
                read_commands,
                depth,
            });
        }
        if composed.read_ahead > MAX_READ_AHEAD {
            return Err(AttachError::ReadAheadOutOfRange {
                read_ahead: composed.read_ahead,
            });
        }
        let facts = driven.facts.ok_or(AttachError::NoAttachFacts)?;
        let area = Self::metadata_area(composed, pooled, driven.reservation, facts, depth)?;
        let warm = (lent.warm)
            .map(|source| Self::warm_limits(composed, pooled, geometry, source))
            .transpose()?;
        let warm_buffers = warm.map(|_| pooled.pool(PoolKind::Maintenance).count);
        if clock.scale != composed.clock.scale {
            return Err(AttachError::ClockScale {
                provider: clock.scale,
                contract: composed.clock.scale,
            });
        }
        let record = composed.record;
        let (chunk_len, buffer_len) = (
            record.chunk_len(),
            pooled.pool(PoolKind::ReceiveWrite).buffer_len,
        );
        if !buffer_len.is_multiple_of(chunk_len) {
            return Err(AttachError::ChunkLenNotDividingBuffer {
                chunk_len,
                buffer_len,
            });
        }
        let largest = composed.largest;
        let header_max = largest.header_bytes(0);
        let read = ReadSpan::new(
            chunk_len,
            pooled.pool(PoolKind::ReadResponse).buffer_len,
            geometry.max_transfer(),
            header_max,
        );
        if !read.holds_header() {
            return Err(AttachError::ReadCommandFit {
                needed: read.needed(),
                limit: u64::from(read.limit()),
            });
        }
        // Every local header fits one write command: it fits
        // `LOCAL_HEADER_LIMIT` and is shorter than one unit, and both the
        // receive-write buffer, a multiple of the window, and the device's
        // validated largest transfer are positive unit multiples.
        let write_max = buffer_len.min(geometry.max_transfer());
        debug_assert!(header_max <= u64::from(write_max));
        let write_join = composed.write_join;
        if !write_join.is_multiple_of(UNIT as u32) || write_join > write_max {
            return Err(AttachError::WriteJoin {
                write_join,
                write_max,
            });
        }
        let (read_windows, write_part) = read.meeting(chunk_len, write_max);
        // A retired buffer never returns to the free stack, so no fill takes it.
        let receive = pooled.pool(PoolKind::ReceiveWrite);
        let small = pooled.pool(PoolKind::ReceiveSmall);
        let small = match small.buffer_len >= SMALL_EXTENT {
            true => small.count - small.retired,
            false => 0,
        };
        let (buffers, needed) = (
            (receive.count - receive.retired).saturating_add(small),
            composed.fill_records.saturating_add(1),
        );
        if (buffers as usize) < needed {
            return Err(AttachError::ReceiveBuffersBelowFills { buffers, needed });
        }
        // One extent charges at most 64 units.
        let max_units = largest.units(0) as u32;
        // A header whose lengths fill at most `max_units` units names at
        // most the windows those units reach.
        let max_chunks = (u64::from(max_units) * UNIT).div_ceil(u64::from(chunk_len)) as u32;
        // Saturating, so a count past `u32::MAX` meets the envelope check instead of wrapping.
        let pinned = usize::from(depth).saturating_mul((write_join as usize / IO_UNIT).max(1));
        let runs = RunSizes::of(composed, depth);
        let write_sets =
            u32::try_from(composed.fill_records.saturating_add(pinned)).unwrap_or(u32::MAX);
        let response_buffers = pooled.pool(PoolKind::ReadResponse).count as usize;
        let maintenance = pooled.pool(PoolKind::Maintenance).buffer_len;
        // A run goes out as one write and comes back as one read.
        let long = (driven.long_write.min(driven.long_read)).max(geometry.max_transfer());
        let run_units = (maintenance.min(long) as usize / UNIT_LEN).max(1);
        let unit_copy = run_units.min(super::checkpoint::TURN_UNITS as usize) * UNIT_LEN;
        let row = AttachShape::facts(facts.kind);
        // A read of several extents holds commands of more than one record, and each fills its buffers.
        let fine = row.fine_cut(composed.read_ahead, read_windows * chunk_len, read_windows);
        let read_fine = fine.filter(|_| largest.extents() == 1);
        let few = row
            .few_cut(composed.read_ahead, write_max, write_part)
            .filter(|_| largest.extents() == 1);
        let lends_large = row.lends_large;
        let pages_out = row.pages_out;
        let pages_part = match (pages_out, composed.pages_out) {
            (Some(most), 0) => most,
            (Some(most), asked) => asked.min(most),
            (None, _) => 0,
        };
        let listed = write_join == 0 || lends_large || pages_out.is_some();
        let lending = (
            composed.fill_records,
            super::write::Lending::pieces(write_max, chunk_len, listed),
        );
        // Saturating, so a sum past `usize` meets the envelope check, which refuses it.
        let arrays = [
            super::write::Lending::bytes(write_sets, lending.0, lending.1),
            Records::<ReadRecord<'a>>::metadata_bytes(read_ops),
            (places_of(read_ops, composed.read_ahead, composed.tail_slots > 0) as usize)
                .saturating_mul(size_of::<Places<'a>>() + size_of::<Box<Places<'a>>>()),
            SlotSet::metadata_bytes(read_ops).saturating_add(WaitingSet::metadata_bytes(read_ops)),
            (read_ops as usize)
                .saturating_mul(max_chunks as usize)
                .saturating_mul(size_of::<u32>()),
            response_buffers
                .saturating_mul(read_windows as usize)
                .saturating_mul(size_of::<u32>()),
            Records::<WriteRecord<'s>>::metadata_bytes(write_sets),
            runs.records.saturating_mul(
                size_of::<super::write::Run<'a>>()
                    + runs.members * size_of::<super::write::Member>()
                    + 2 * size_of::<u32>(),
            ),
            super::tail::Tails::<P>::bytes(runs.pages),
            usize::from(depth) * size_of::<Option<Mapped>>(),
            (tick.terminal_burst as usize).saturating_mul(size_of::<Terminal<'a>>()),
            clock.bytes,
            lent.clock_bytes,
            driven.reservation.map_or(0, |limits| {
                limits.registrants() as usize
                    * (size_of::<crate::failover::evidence::Registrant>()
                        + size_of::<(crate::failover::evidence::Pair, u64)>())
            }),
            unit_copy,
            size_of::<super::metadata::Copies>(),
            root_area_len(&area, lent.label),
            readings_len(&area).saturating_mul(size_of::<Reading>()),
            mark_words(&area).saturating_mul(size_of::<u64>()),
            composed
                .recovery
                .input_bytes
                .saturating_add(composed.recovery.output_bytes),
            (composed.recovery.helpers as usize)
                .saturating_mul(size_of::<std::thread::JoinHandle<()>>()),
            composed.index.map_or(0, |index| {
                let inventory = index.inventory();
                inventory.geometry_bytes + inventory.hash_state_bytes
            }),
        ]
        .into_iter()
        .fold(0usize, usize::saturating_add);
        let command = size_of::<Option<super::metadata::Command<'a>>>();
        let table = CommandTable::<D>::metadata_bytes(depth)
            .saturating_add(reservation_slot_bytes(driven.reservation));
        let charge = |cells: usize, envelope: usize, later: usize| {
            let mut charged = *budget;
            charged.charge(arrays.saturating_add(cells.saturating_mul(command)))?;
            charged.charge(envelope)?;
            // Charged on a copy, so `CommandTable::new` cannot refuse its own charge after the claim.
            let mut trial = charged;
            trial.charge(table.saturating_add(later)).map(|()| charged)
        };
        let buffers = pooled.pool(PoolKind::Maintenance).count;
        let survey = survey_reads(read_commands, composed.metadata_commands, buffers);
        let cold = cells(composed.metadata_commands, survey, None);
        let (warm, cells, charged) = match warm {
            None => (None, cold, charge(cold, 0, 0)),
            Some(plan) => {
                let read = cells(composed.metadata_commands, survey, warm_buffers);
                let envelope = plan.envelope.saturating_sub(plan.shared());
                match (charge(read, envelope, later), charge(cold, 0, later)) {
                    (Ok(charged), _) => (Some(plan), read, Ok(charged)),
                    (Err(_), Ok(charged)) => (Some(plan.unfit()), cold, Ok(charged)),
                    (Err(_), Err(_)) => (Some(plan), read, charge(read, envelope, 0)),
                }
            }
        };
        let charged = charged.map_err(AttachError::Envelope)?;
        if !lent.of_session {
            return Err(AttachError::AuthoritySession);
        }
        if !lent.machine_bounds
            || driven
                .reservation
                .is_some_and(|limits| !limits.agrees_with(lent.bounds))
        {
            return Err(AttachError::AuthorityBounds);
        }
        let bulk_max = warm
            .filter(|plan| plan.envelope > 0)
            .map_or(0, |plan| plan.read_len())
            .max(u64::from(area.layout().unit));
        let bytes = (run_units * UNIT_LEN) as u64;
        let joins_runs = AttachShape::joins_runs(facts.kind)
            && composed.recovery.io.part(bulk_max.max(2 * bytes)).is_some();
        let bulk_max = if joins_runs {
            bulk_max.max(2 * bytes)
        } else {
            bulk_max
        };
        let io = super::super::recovery::IoShare::of(composed.recovery.io, bulk_max).ok_or(
            AttachError::RecoveryLimits {
                unit: bulk_max as u32,
            },
        )?;
        // A run's charge fits the share's bulk room, so an empty bucket holds every checkpoint-unit command.
        let pass_run = (bytes.min(io.bulk_room()) / UNIT_LEN as u64).max(1) as u32;
        let long = maintenance.min(driven.long_write.max(geometry.max_transfer()));
        let journal_run = (long as usize / UNIT_LEN).max(1) as u32;
        Ok(Plan {
            read_windows,
            read_fine,
            few,
            write_max,
            write_part,
            max_chunks,
            max_units,
            write_sets,
            area,
            charged,
            warm,
            io,
            cells,
            pass_run,
            joins_runs,
            journal_run,
            unit_copy,
            read_share: facts.read_share,
            whole_unit: AttachShape::facts(facts.kind).whole_unit,
            side_by_side: AttachShape::facts(facts.kind).side_by_side && composed.read_ahead > 0,
            one_copy: AttachShape::facts(facts.kind).one_copy,
            small_join: AttachShape::facts(facts.kind).small_join,
            pages_out,
            pages_part,
            page_wait_us: AttachShape::facts(facts.kind).page_wait_us,
            writes_tails: AttachShape::shares_tails(facts.kind),
            lends_large,
            order: super::write::ReadOrder::of(facts),
            pace: super::pace::Pace::of(
                |length| AttachShape::near_full_rate(facts.kind, length),
                facts.identity.capacity,
            ),
            following: super::following::Following::on(facts, read.limit()),
            lending,
        })
    }

    /// The plan of a warm bootstrap of `source` and the bounds it needs: the layout spans the whole metadata prefix,
    /// so every read stays in the prefix and the payload a restored locator names starts where its writer's did, and
    /// the recovery limits hold one read window's charge, one destination guard's bytes and a job for every window and
    /// destination.
    fn warm_limits(
        composed: &Composed<'_>,
        pooled: &Pooled,
        geometry: ValidDeviceGeometry,
        source: super::warm::Sourced<'_>,
    ) -> Result<super::warm::Planned, AttachError> {
        let metadata_units = composed.geometry.metadata_units();
        let layout = source.layout;
        if layout.units != metadata_units {
            return Err(AttachError::NamedSlot {
                units: layout.units,
                metadata_units,
            });
        }
        let lens = (
            pooled.pool(PoolKind::Maintenance).buffer_len,
            geometry.max_transfer(),
        );
        let plan = super::warm::Planned::of(composed, lens, source).ok_or(
            AttachError::RecoveryLimits {
                unit: IO_UNIT as u32,
            },
        )?;
        let ((window, guard), recovery) = (plan.charges(), &composed.recovery);
        if recovery.input_bytes < window.input.max(guard)
            || recovery.output_bytes < window.output
            || (recovery.jobs as usize) < plan.jobs()
        {
            return Err(AttachError::RecoveryLimits {
                unit: window.input as u32,
            });
        }
        debug_assert!(
            plan.shared() <= recovery.input_bytes.saturating_add(recovery.output_bytes),
            "the plan's shared bytes pass the recovery limits' bytes"
        );
        Ok(plan)
    }

    /// The metadata area attach admits: the profile `facts` derive, the prefix tiled in qualifying blocks of its unit, a nonzero metadata share and retry count, a maintenance pool holding `metadata_commands` buffers of at least one block, and a split leaving fills a slot.
    fn metadata_area(
        composed: &Composed<'_>,
        pooled: &Pooled,
        reservation: Option<super::super::device::ReservationLimits>,
        facts: &AttachFacts,
        depth: u16,
    ) -> Result<Area, AttachError> {
        let profile = PersistenceProfile::derive(facts).map_err(AttachError::Profile)?;
        let metadata_units = composed.geometry.metadata_units();
        let area =
            Area::new(profile, metadata_units, facts.block_write).map_err(AttachError::Metadata)?;
        let (commands, retries) = (composed.metadata_commands, composed.metadata_retries);
        if commands == 0 || retries == 0 {
            return Err(AttachError::ZeroMetadataField);
        }
        let unit = area.layout().unit;
        let recovery = &composed.recovery;
        let block = super::helpers::Charge::decode(unit as usize);
        if recovery.helpers == 0
            || recovery.helpers > recovery.jobs
            || recovery.jobs == 0
            || recovery.adopt == 0
            || recovery.input_bytes < block.input
            || recovery.output_bytes < block.output
            || recovery.cpus.is_empty()
        {
            return Err(AttachError::RecoveryLimits { unit });
        }
        let pool = pooled.pool(PoolKind::Maintenance);
        if pool.free < commands || pool.buffer_len < unit {
            return Err(AttachError::MaintenanceShort {
                buffers: pool.free,
                buffer_len: pool.buffer_len,
            });
        }
        let read_commands = composed.read_commands;
        let report_commands = reservation.map_or(0, |limits| limits.commands());
        if !super::config::VolumeConfig::leaves_writes_a_slot(
            read_commands,
            commands,
            report_commands,
            depth,
        ) {
            return Err(AttachError::MetadataCommandsOutOfRange {
                read_commands,
                metadata_commands: commands,
                reservation_commands: report_commands,
                depth,
            });
        }
        Ok(area)
    }

    /// Begins a read of the object `lease` names and submits its first command, or keeps it waiting under a kept grant when the read share, the table or the device queue is full, another read waits for a command of the read share or, for a sequence read, its first extent's locator is unavailable; the command reads whole windows from the record's first byte and carries its header.
    /// Each later command waits for its own [`grant_read`](Self::grant_read), which submits it.
    ///
    /// The read consumes the lease: the layout check, the response buffer and a free operation record come first, then the lease ends into the operation, whose record takes over the lease's right on the slot while the lease's credit returns, then the record is stored and its first command submitted.
    /// A refusal before that hand-over returns the lease whole in [`ReadRefused::lease`].
    /// [`share_full`](Self::share_full) counts the read slots that writes hold toward the read share. If a first submit finds the read share full, another read waiting for a read-share command, the table full or the device queue full, or, for a sequence read, its first extent's locator unavailable, the read returns its buffer to the pool and waits under a kept grant with its record and right, marked for the read share when its submit found the share full or waited behind a marked read and unmarked for a locator wait, which found the share with room; the waiting pass of a later [`poll_storage`](Self::poll_storage) retries it with the other waiting reads in slot order from the pass's cursor while the read share has room and the call's submit quota lasts, the retry can defer again or meet a full table or device queue, and the read's deadline, a close or the volume's loss can end it first. For any other first-submit refusal, the call frees the record, returns the buffer to its pool and releases the right.
    /// The key comes from the lease, which copied the key it was taken for, and the allocation, slot and incarnation from the lease's identity, fixed while a right is counted; the session is the slot's record generation, which `bind` sets to the volume's session and the restored install to the record's own, and the cache version is the slot's; the read predicate checks them and the header's session against the volume's session. The lengths and checksums come from the verified header.
    /// RAM matched the object by its fingerprint, so a first extent's header naming another key ends the read `Done { HeaderMismatch(Key) }` with no byte exposed and counts in [`VolumeReport::lookup_false_positives`].
    /// The operation's right keeps the object's extents and, for a sequence, its block, and is released on this thread once the operation's last command reached its terminal.
    /// The first tick with output room whose `now` is at or past `deadline` ends the read `Done { TimedOut }`, also when its command's terminal arrives in that tick; the record, buffer and right stay held until its commands' terminals.
    /// The timeout cancels the command only while the table holds it pending with admission open or lost: once `close` closed the table, or with its terminal already taken into the scratch vector, the command stays attached until that terminal ends it.
    /// A first submit whose driver call unwinds leaves the operation admitted while this call unwinds: a later tick delivers its `Done { Lost }` at the proven stop, or its `Done { TimedOut }` at its deadline, naming an operation the caller holds no handle for.
    /// The read keeps the lease's right in place of a new one, so the object's count stays within the `C + 1` the lookup's retain bound holds it to.
    ///
    /// # Errors
    ///
    /// In this order, each with the lease returned: `Lost`, `Closed` for a closed volume, one that has not passed its attach gate or an authority refusal, `ForeignLease`, `Closed` once the storage left its live phase, `Layout`, `PoolExhausted`, `OpsExhausted`; then a refusal of the first command other than a full read share, table or device queue, a read waiting for a command of the read share or an unavailable first sequence locator, with the lease ended: `Lost` when it lost the volume, else `Submit` with the table's refusal.
    pub fn read(
        &mut self,
        lease: ExtentLease<'s, P>,
        deadline: u64,
    ) -> Result<ReadOp, ReadRefused<'s, P>> {
        let refuse = |refusal, lease| {
            Err(ReadRefused {
                refusal,
                lease: Some(lease),
            })
        };
        if let Err(refusal) = self.admission_at_sample() {
            return refuse(refusal, lease);
        }
        if !std::ptr::eq(lease.storage(), self.storage) {
            return refuse(ReadRefusal::ForeignLease, lease);
        }
        let Some(pool) = self.storage.live_pool() else {
            return refuse(ReadRefusal::Closed, lease);
        };
        let request = Self::request(pool, lease.id(), lease.key());
        let apart = stands_apart(pool, lease.id(), request.locator);
        let buffer = match self.admit(&request, apart) {
            Ok(buffer) => buffer,
            Err(refusal) => return refuse(refusal, lease),
        };
        let right = lease.into_read_right();
        self.begin(&request, (buffer, apart), deadline, Some(right), None)
            .map_err(|refusal| ReadRefused {
                refusal,
                lease: None,
            })
    }

    /// Looks `key` up through `registration` and begins a read of the object it finds, as [`read`](Self::read) of the lookup's lease would, with the lookup's right handed straight to the read's record.
    /// The lookup reserves only the right, under `Credit::Read`: the read's operation record, one of the volume's `read_ops`, bounds the right in place of `L`.
    /// The registration check runs first; then the lookup, with [`Registration::lookup`]'s order, charges and pinned interval, which ends before the read's checks; then [`read`](Self::read)'s checks in its order, `ForeignLease` aside, each refusal releasing the right; then the first command, which waits under a kept grant when the read share, the table or the device queue is full, another read waits for a command of the read share or, for a sequence object, its first extent's locator is unavailable; any other refusal of it frees the record and releases the right.
    ///
    /// # Errors
    ///
    /// `ForeignRegistration` before any step when `registration` is another storage's; `Lookup` with the lookup's refusal, never `LeaseLimit`; then `Read` with `Lost`, `Closed`, `Layout`, `PoolExhausted` or `OpsExhausted`, then the first command's `Lost` or `Submit` for a refusal other than a full read share, table or device queue, a read waiting for a command of the read share or an unavailable first sequence locator, which leaves the read waiting as under [`read`](Self::read).
    pub fn read_key(
        &mut self,
        registration: &mut Registration<'s, P>,
        key: &Key,
        retries: usize,
        budget: &mut WorkBudget,
        deadline: u64,
    ) -> Result<ReadOp, KeyReadError> {
        let prepared = PreparedLookup::scalar(self.storage, key);
        self.read_key_prepared(
            registration,
            &prepared,
            None,
            retries,
            budget,
            deadline,
            |_| true,
        )
    }

    /// [`read_key`](Self::read_key) of `prepared`'s key, its lookup starting from the route preparation derived for it when `prepared` carries one; the route chooses where the search starts, and the lookup validates and reserves as an unrouted one does.
    ///
    /// # Errors
    ///
    /// As [`read_key`](Self::read_key); `ForeignRegistration`, before any step, when `registration` or `prepared` belongs to another storage.
    /// After its checks and before command submission, the read calls `admit` once with the object's [`ByteBound`]. If `admit` returns `false`, the read releases the response buffer and the right and returns `Read(Declined)`.
    #[expect(
        clippy::too_many_arguments,
        reason = "a key read takes its lookup's inputs, its read's inputs and the caller's predicate"
    )]
    pub(crate) fn read_key_prepared(
        &mut self,
        registration: &mut Registration<'s, P>,
        prepared: &PreparedLookup<'s, P>,
        holder: Option<Holder>,
        retries: usize,
        budget: &mut WorkBudget,
        deadline: u64,
        admit: impl FnOnce(ByteBound<'_>) -> bool,
    ) -> Result<ReadOp, KeyReadError> {
        if !std::ptr::eq(registration.storage(), self.storage) || !prepared.is_for(self.storage) {
            return Err(KeyReadError::ForeignRegistration);
        }
        let right = registration
            .lookup_right_prepared(prepared, retries, budget)
            .map_err(KeyReadError::Lookup)?;
        self.read_right(prepared.key(), right, holder, deadline, admit)
            .map_err(KeyReadError::Read)
    }

    /// [`read_key_prepared`](Self::read_key_prepared), except that a lookup
    /// that proves the key missing joins the key's fill within
    /// `max_observers` followers, along the lookup's route, and returns the
    /// follower; `retries` bounds the join's gate tries as well. A visible
    /// object is read as `read_key_prepared` reads it.
    ///
    /// # Errors
    ///
    /// As [`read_key_prepared`](Self::read_key_prepared), with a miss that
    /// finds no joinable fill the lookup's `Missing` and a refused join
    /// `Join`.
    #[expect(
        clippy::too_many_arguments,
        reason = "a key read takes its lookup's inputs, its read's inputs and the caller's predicate"
    )]
    pub(crate) fn read_or_join_prepared(
        &mut self,
        registration: &mut Registration<'s, P>,
        prepared: &PreparedLookup<'s, P>,
        (holder, max_observers): (Option<Holder>, u64),
        retries: usize,
        budget: &mut WorkBudget,
        deadline: u64,
        admit: impl FnOnce(ByteBound<'_>) -> bool,
    ) -> Result<KeyRead<'s, P>, KeyReadError> {
        if !std::ptr::eq(registration.storage(), self.storage) || !prepared.is_for(self.storage) {
            return Err(KeyReadError::ForeignRegistration);
        }
        let sought = registration
            .lookup_right_or_join(prepared, max_observers, retries, retries, budget)
            .map_err(|error| match error {
                SoughtError::Missing => KeyReadError::Lookup(LookupError::Missing),
                SoughtError::Lookup(error) => KeyReadError::Lookup(error),
                SoughtError::Join(error) => KeyReadError::Join(error),
            })?;
        match sought {
            Sought::Hit(right) => self
                .read_right(prepared.key(), right, holder, deadline, admit)
                .map(KeyRead::Started)
                .map_err(KeyReadError::Read),
            Sought::Joined(follower) => Ok(KeyRead::Joined(follower)),
        }
    }

    /// Observes `follower` under its shard gate, within `tries` attempts
    /// charged to `budget`, leaving the follower joined: `Ok` once its fill
    /// ended, or for a follower of another storage, which leaves the outcome
    /// to [`read_joined`](Self::read_joined).
    ///
    /// # Errors
    ///
    /// `Pending` while the fill has not ended, `Contended` or
    /// `BudgetExhausted` when the gate or the budget refused the
    /// observation, and `Corrupt` when the observation found the record
    /// malformed and poisoned the gate.
    pub(crate) fn joined_wait(
        &self,
        follower: &FillFollower<'s, P>,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<(), JoinedReadError> {
        if !std::ptr::eq(follower.storage(), self.storage) {
            return Ok(());
        }
        match follower.observe(tries, budget)? {
            Observed::Pending => Err(JoinedReadError::Pending),
            Observed::Ended(_) => Ok(()),
        }
    }

    /// Acquires the right on the version `follower`'s fill published, under
    /// `Credit::Read`, within `tries` gate attempts charged to `budget`, and
    /// begins its read as [`read_key_prepared`](Self::read_key_prepared)
    /// begins a hit's, the follower's interest ending with the acquisition.
    ///
    /// # Errors
    ///
    /// `Follower` with the follower, still joined, and its acquisition's
    /// refusal; `Read` with `ForeignLease` for another storage's follower,
    /// which detaches, or with the read's refusal after the acquisition, the
    /// right released.
    /// `read_joined` passes `admit` to the read's last check, as `read_key_prepared` does.
    pub(crate) fn read_joined(
        &mut self,
        follower: FillFollower<'s, P>,
        holder: Option<Holder>,
        tries: usize,
        budget: &mut WorkBudget,
        deadline: u64,
        admit: impl FnOnce(ByteBound<'_>) -> bool,
    ) -> Result<ReadOp, JoinedRefusal<'s, P>> {
        if !std::ptr::eq(follower.storage(), self.storage) {
            return Err(JoinedRefusal::Read(ReadRefusal::ForeignLease));
        }
        let key = *follower.key();
        let right = follower
            .acquire_right(tries, budget)
            .map_err(|(follower, error)| JoinedRefusal::Follower(follower, error))?;
        self.read_right(&key, right, holder, deadline, admit)
            .map_err(JoinedRefusal::Read)
    }

    /// Begins the read of `key`'s object, whose right a lookup reserved,
    /// with [`read`](Self::read)'s checks in its order, `ForeignLease`
    /// aside; a refusal releases the right.
    /// As its last check, `read_right` calls `admit` with the object's [`ByteBound`]. If `admit` returns `false`, `read_right` returns `Declined`.
    fn read_right(
        &mut self,
        key: &Key,
        right: ReadRight<'s, P>,
        holder: Option<Holder>,
        deadline: u64,
        admit: impl FnOnce(ByteBound<'_>) -> bool,
    ) -> Result<ReadOp, ReadRefusal> {
        self.admission_at_sample()?;
        let Some(pool) = self.storage.live_pool() else {
            return Err(ReadRefusal::Closed);
        };
        if let Some(holder) = holder
            && self.holder_full(pool, holder, right.id())
        {
            self.report.holder_refused += 1;
            return Err(ReadRefusal::HolderRights);
        }
        let request = Self::request(pool, right.id(), key);
        let apart = stands_apart(pool, right.id(), request.locator);
        // `right` drops on a refusal here, releasing the lookup's right.
        let buffer = self.admit(&request, apart)?;
        let bound = ByteBound {
            locator: request.locator,
            apart,
            pool,
            id: right.id(),
        };
        if !admit(bound) {
            return Err(ReadRefusal::Declined);
        }
        self.begin(
            &request,
            (buffer, apart),
            deadline,
            Some(right.into_id()),
            holder,
        )
    }

    fn holder_full(&self, pool: &Pool, holder: Holder, id: AllocationId) -> bool {
        let cap = pool.image.holder_rights as usize;
        let counted = pool.records()[id.slot().0].ident.load(Ordering::Relaxed);
        if super::super::word::refs(counted) <= cap {
            return false;
        }
        let held = (0..self.reads.high_water())
            .filter_map(|slot| self.reads.slot(slot))
            .filter(|read| read.holder == Holder::stored(Some(holder)) && read.right == Some(id))
            .count();
        held >= cap
    }

    /// The raw read of the object `id` names, taken for `key`; a right on `id` keeps the object's extents from returning, so the locator, an extent or a sequence handle, is the object's.
    pub(super) fn request(pool: &Pool, id: AllocationId, key: &Key) -> RawRead {
        // The columns' stores precede the publication's `Release` install, or the restored install's `Release` exchange, in one gate hold. A lookup's right comes from an `Acquire` load of the slot word that reads that write or its release sequence; a follower's comes after `fill::observe`'s `Acquire` load of the departed fill record, which pairs with the `Release` store `depart_held` makes after `bind`; the publisher's own lease follows `bind` on its thread. The held right keeps the return from clearing the columns, so relaxed loads see the slot's record generation and cache version.
        let slot = id.slot().0;
        let locator = pool.records()[slot].locator();
        // Admission hints the kept tag and tail bytes for a possible read on first submit.
        if may_keep_tail(locator) {
            pool.kept().hint(slot);
        }
        RawRead {
            locator,
            key: *key,
            allocation: id.record_tag(),
            session: pool.generations()[slot].load(Ordering::Relaxed),
            version: pool.versions()[slot].load(Ordering::Relaxed),
        }
    }

    /// Begins a raw read of one record and submits its first command, or keeps it waiting as [`read`](Self::read) does; the command reads whole windows from the record's first byte and carries its header; the read takes no right, so its caller keeps the extent.
    ///
    /// # Errors
    ///
    /// In this order: `Lost`, `Closed`, `Layout`, `PoolExhausted`, `OpsExhausted`, then `Lost` when the first command's refusal lost the volume, else `Submit` with the table's refusal, or `Submit(OutOfCapacity)` when its device range does not fit `u64`; a full read share, table or device queue, or another read waiting for a command of the read share, leaves the read waiting as under [`read`](Self::read).
    #[cfg(test)]
    pub(crate) fn read_raw(
        &mut self,
        request: &RawRead,
        deadline: u64,
    ) -> Result<ReadOp, ReadRefusal> {
        self.admission_at_sample()?;
        let buffer = self.admit(request, false)?;
        self.begin(request, (buffer, false), deadline, None, None)
    }

    /// `is_lost` returns `true` if the table's admission is `Lost` or the volume previously observed that admission. An unwind during a tick, `close`, or a loss query also leaves the volume lost.
    /// While the table's admission is `Open`, `CommandTable::lost` queries the driver, and a device loss the driver latched makes `is_lost` return `true`.
    /// `is_lost` treats a set arm as a loss. It queries [`CommandTable::lost`] only when both `self.lost` and the arm are clear.
    ///
    /// Observing the loss through `is_lost` withdraws the storage's readiness attempt.
    /// `is_lost` leaves `self.lost` unchanged even when it returns `true`.
    pub fn is_lost(&self) -> bool {
        let lost =
            self.lost || self.armed.get() || Self::with_arm(self, |volume| volume.table.lost());
        if lost {
            let _ = self
                .storage
                .readiness
                .apply(super::super::readiness::Event::Withdraw);
        }
        lost
    }

    #[inline(always)]
    pub(super) fn past_gate(&self) -> Result<(), ReadRefusal> {
        if self.is_lost() {
            return Err(ReadRefusal::Lost);
        }
        if self.closed || self.metadata.fenced.is_none() {
            return Err(ReadRefusal::Closed);
        }
        Ok(())
    }

    /// Reads check loss, closure and the attach gate before the current serving token and window;
    /// an authority refusal returns `Closed` while retaining command custody.
    pub(super) fn admission(&self) -> Result<(), ReadRefusal> {
        self.past_gate()?;
        self.admit_authority(
            crate::failover::serving::Operation::Read,
            self.serving_token(),
        )
        .map(|_| ())
        .map_err(|_| ReadRefusal::Closed)
    }

    /// Read admission uses a sampled time for the authority check.
    pub(super) fn admission_at_sample(&self) -> Result<(), ReadRefusal> {
        self.past_gate()?;
        self.admit_authority_at_sample(
            crate::failover::serving::Operation::Read,
            self.serving_token(),
        )
        .map(|_| ())
        .map_err(|_| ReadRefusal::Closed)
    }

    /// The layout check of a direct extent, the response buffer and then a free operation record of a read, each refused with nothing held; the buffer comes back for [`begin`](Self::begin). A sequence's extents are checked as the read reaches them; each extent its block holds has at most the largest extent's units.
    fn admit(&mut self, request: &RawRead, apart: bool) -> Result<Buffer<'a>, ReadRefusal> {
        let sequence = matches!(Held::decode(request.locator), Some(Held::Sequence { .. }));
        let len_units = request.locator.len_units();
        if !sequence && (len_units == 0 || len_units > self.max_units) {
            return Err(ReadRefusal::Layout);
        }
        if apart {
            let reach = u64::from(self.read_windows) * u64::from(self.record.chunk_len());
            let end = u64::from(len_units) * UNIT + KEPT_MAX as u64;
            if len_units > MEMBER_UNITS || end > reach {
                return Err(ReadRefusal::Layout);
            }
        }
        let buffer = self
            .table
            .pools()
            .acquire_unclaimed(PoolKind::ReadResponse)
            .map_err(|_| ReadRefusal::PoolExhausted)?;
        if !self.reads.has_free() {
            return Err(ReadRefusal::OpsExhausted);
        }
        Ok(buffer)
    }

    /// Stores the record of a read `admit` accepted, holding `right`, in the free slot `admit` confirmed, then submits its first command into `buffer`.
    /// On a live volume, a full read share, table or device queue, another read waiting for a command of the read share, or an unavailable first sequence locator keeps the record in the waiting set with its grant retained and its deadline covered by `next_deadline`; any other refusal frees the record and its right, and a refusal that lost the volume returns `Lost`. A driver call that unwinds loses the volume and leaves the record stored, `unmapped`, and outside the ready set until a tick reaches its deadline or the first tick after a proven stop ends the record.
    fn begin(
        &mut self,
        request: &RawRead,
        (buffer, apart): (Buffer<'a>, bool),
        deadline: u64,
        right: Option<AllocationId>,
        holder: Option<Holder>,
    ) -> Result<ReadOp, ReadRefusal> {
        // A sequence's first locator comes from its block at the first command's submit; until then the extent fields are zero.
        let sequence = match Held::decode(request.locator) {
            Some(Held::Sequence { count, .. }) => Some(Sequence {
                id: right.expect("a read of a sequence holds its object's right"),
                count,
                locate: true,
            }),
            _ => None,
        };
        let (start_unit, end, len_units) = match sequence {
            Some(_) => (0, 0, 0),
            None => (
                request.locator.start_unit(),
                read_end(
                    request.locator,
                    self.table.geometry().block_size(),
                    self.whole_unit,
                ),
                request.locator.len_units(),
            ),
        };
        // The record is stored with a zero key and the key copied into the entry, which keeps the identity out of a stack temporary.
        let record = ReadRecord {
            expected: ExpectedHeader {
                identity: RecordIdentity {
                    key: [0; 32],
                    allocation: request.allocation,
                    session: request.session,
                    version: request.version,
                },
                reader: self.session(),
                position: ExtentPosition::FIRST,
                len_units,
                lengths: None,
            },
            authority: self.serving_token(),
            deadline,
            start_unit,
            end,
            next_chunk: 0,
            layout: None,
            grants: 0,
            token: None,
            unmapped: false,
            command: Command {
                tail: match (sequence, right) {
                    _ if apart => Tail::Apart(Row::Wanted),
                    (None, Some(_)) if may_keep_tail(request.locator) => Tail::Open,
                    _ => Tail::Device,
                },
                ..Command::default()
            },
            stage: Stage::Next,
            ahead: Aheads::new(),
            right,
            holder: Holder::stored(holder),
            sequence,
            lent: None,
        };
        let Ok((slot, generation)) = self.reads.insert(record) else {
            unreachable!("a free record was confirmed before the submit")
        };
        #[cfg(test)]
        if self.minted.len() < self.minted.capacity() {
            self.minted.push((slot, generation));
        } else {
            self.minted_overflow = true;
        }
        if let Some((_, record)) = self.reads.slot_mut(slot) {
            record.expected.identity.key = request.key;
        }
        // SIDE-BY-SIDE: a read of several commands that finds no place for them all, or another such read whose further commands are still to come, leaves its first one to the waiting pass, which submits it with the ones the caller grants by then.
        let parts = match sequence {
            Some(_) => 1,
            None => end.div_ceil(
                u64::from(windows_of(self.read_windows, self.read_fine, end))
                    * u64::from(self.record.chunk_len()),
            ),
        };
        if self.side_by_side && parts > 1 {
            let parts = parts.min(1 + u64::from(self.read_ahead)) as u8;
            let share = self.waiting.share() || !self.fits_side_by_side(parts, 1);
            if share || self.parts_due {
                drop(buffer);
                if let Some((_, record)) = self.reads.slot_mut(slot) {
                    record.grants = 1;
                    self.next_deadline = self.next_deadline.min(record.deadline);
                }
                self.waiting.wait(slot, share);
                self.report.reads_waited += u64::from(share);
                return Ok(ReadOp { slot, generation });
            }
            self.parts_due = true;
        }
        match self.submit_command(slot, buffer, false, true) {
            Ok(()) if self.ahead_waits(slot) => self.waiting.wait(slot, self.share_full()),
            Ok(()) => {}
            Err(unsubmitted) if !self.is_lost() && unsubmitted.waits() => {
                // The read waits for room outside the ready set, so its deadline joins the bound.
                if let Some((_, record)) = self.reads.slot_mut(slot) {
                    record.grants = 1;
                    self.next_deadline = self.next_deadline.min(record.deadline);
                }
                let share = matches!(unsubmitted, Unsubmitted::Behind) || self.share_full();
                self.waiting.wait(slot, share);
                self.report.reads_waited += 1;
            }
            Err(unsubmitted) => {
                #[cfg(test)]
                if self.minted.last() == Some(&(slot, generation)) {
                    self.minted.pop();
                }
                self.free_read(slot);
                return Err(match unsubmitted {
                    Unsubmitted::Refused(refusal) if !self.is_lost() => {
                        ReadRefusal::Submit(refusal)
                    }
                    _ => ReadRefusal::Lost,
                });
            }
        }
        Ok(ReadOp { slot, generation })
    }

    /// Frees the read in `slot`, which holds no command, releasing its right with [`release_right`].
    pub(super) fn free_read(&mut self, slot: u32) {
        if self.seconds.reading(slot) || self.rewrites.of_read(slot) {
            self.ready.set(slot, false);
            self.waiting.set(slot, false);
            return;
        }
        if let Some((_, record)) = self.reads.slot_mut(slot) {
            debug_assert!(
                !record.outstanding(),
                "a read freed with a command outstanding"
            );
            if let Some(id) = record.right {
                release_right(self.storage, id);
            }
            if let Some(places) = record.ahead.give_back() {
                self.places.push(places);
            }
        }
        self.reads.remove(slot);
        self.ready.set(slot, false);
        self.waiting.set(slot, false);
    }

    /// Whether reads hold every slot of the read share that the writes left them.
    /// Writes that exceed the combined write and metadata shares borrow read slots.
    #[inline]
    pub(super) fn share_full(&self) -> bool {
        self.free_reads() == 0
    }

    /// The slots of the read share that a read can take now: the free ones less those the writes borrowed.
    #[inline]
    fn free_reads(&self) -> u32 {
        self.read_free.saturating_sub(self.borrowed_read_slots())
    }

    /// Whether the read share has a slot and the response pool a buffer for each of a read's `commands`, or for as many as the share and the pool hold at all; the caller has `held` of the buffers.
    pub(super) fn fits_side_by_side(&self, commands: u8, held: u32) -> bool {
        let pool = self.table.pools().pool(PoolKind::ReadResponse);
        let buffers = pool.span().1.count - pool.retired();
        let most = self.read_commands.min(buffers);
        self.free_reads().min(pool.free_count() + held) >= u32::from(commands).min(most)
    }

    /// Records `token`'s binding, or marks the record incomplete once its reserved room is full.
    #[cfg(test)]
    pub(super) fn record_bound(&mut self, token: CommandToken, owner: Bound) {
        if self.bound.len() < self.bound.capacity() {
            self.bound.push((token, owner));
        } else {
            self.bound_overflow = true;
        }
    }

    /// Submits the next command of the read in `slot` into `buffer` and counts it; a refusal returns the buffer to its pool and leaves the record and `next_deadline` as they were.
    /// An accepted command moves the record to `Reading` with the command, its token and its end as `next_chunk`.
    /// `next_deadline` is lowered to the record's deadline before the driver call, so a call that unwinds leaves the record `unmapped` and reachable by the tick at its deadline, which ends it `TimedOut`, or by the first tick after the proven stop.
    pub(super) fn submit_read(&mut self, slot: u32, buffer: Buffer<'a>) -> Result<(), Unsubmitted> {
        self.submit_command(slot, buffer, false, false)
    }

    /// Submits the next command of the read in `slot` into `buffer` ahead of its current command, which stays outstanding or verifying; the command waits in the record's `ahead` until the current one hands off.
    /// Refusals behave as [`submit_read`](Self::submit_read)'s.
    pub(super) fn submit_ahead(
        &mut self,
        slot: u32,
        buffer: Buffer<'a>,
    ) -> Result<(), Unsubmitted> {
        self.submit_command(slot, buffer, true, false)
    }

    /// Whether the read in `slot` may submit a command ahead now: the volume reads ahead and is neither lost nor closed, the current command is outstanding or verifying with no submit of it unwinding, fewer than `read_ahead` commands are already ahead, and the record holds more to read.
    /// More to read is [`ReadRecord::plans_ahead`]: within the current extent, once its header verified, chunks at or past `next_chunk`, and before it, the extent's end past the newest command's bytes, so the next command ahead starts at that command's end window; then the commands of the [`MAX_READ_AHEAD`] extents after it, the furthest a command ahead reaches.
    pub(super) fn can_read_ahead(&self, slot: u32) -> bool {
        (self.read_ahead > 0 || self.shares_tails)
            && !self.lost
            && !self.closed
            && self
                .reads
                .generation_of(slot)
                .and_then(|generation| self.reads.get(slot, generation))
                .is_some_and(|record| {
                    record.owes_page()
                        || (matches!(record.stage, Stage::Reading | Stage::Verifying(_))
                            && !record.unmapped
                            && record.ahead.len() < self.read_ahead
                            && record.plans_ahead())
                })
    }

    /// Submits the read in `slot`'s next command into `buffer`, ahead of its current one when `ahead`; while a read waits for a command of the read share, a `first` command submits nothing here and joins the waiting set, whose members the tick's waiting pass submits in slot order from its own cursor.
    fn submit_command(
        &mut self,
        slot: u32,
        mut buffer: Buffer<'a>,
        ahead: bool,
        first: bool,
    ) -> Result<(), Unsubmitted> {
        let authority = self
            .reads
            .generation_of(slot)
            .and_then(|generation| self.reads.get(slot, generation))
            .and_then(|record| record.authority);
        if self
            .admit_authority(crate::failover::serving::Operation::Read, authority)
            .is_err()
        {
            return Err(Refusal::Closed.into());
        }
        if self.share_full() {
            return Err(Refusal::TableFull {
                abandoned: self.table.report().abandoned,
            }
            .into());
        }
        if first && self.waiting.share() {
            return Err(Unsubmitted::Behind);
        }
        let Some((_, record)) = self.reads.slot_mut(slot) else {
            return Err(Refusal::Closed.into());
        };
        let page = ahead && record.owes_page();
        if !page && self.rewrites.any() && record.right.is_some_and(|id| self.rewrites.names(id)) {
            return Err(Unsubmitted::Rewrite);
        }
        let wanted = !ahead && record.command.tail == Tail::Apart(Row::Wanted);
        if (ahead || wanted) && !record.ahead.placed() {
            let Some(places) = self.places.pop() else {
                unreachable!("a volume that reads ahead keeps places for each read operation")
            };
            record.ahead.lend(places);
        }
        let (chunk_len, windows) = (
            self.record.chunk_len(),
            windows_of(self.read_windows, self.read_fine, record.end),
        );
        // Planning inside the current extent stays inline, so the command stays in registers; only a sequence's extent boundary calls out of line.
        let mut command = if page {
            let pool = self.storage.live_pool();
            let place = (pool.zip(record.right))
                .and_then(|(pool, id)| pool.tail_places().get(id.slot().0))
                .ok_or(Refusal::Closed)?;
            Command {
                start_unit: place.unit(),
                len: UNIT as u32,
                tail: Tail::Page,
                ..Command::default()
            }
        } else if record.plans_in_current(ahead) {
            // Every command ahead submits under `can_read_ahead`, so the current extent holds more to read.
            debug_assert!(!ahead || record.more_in_current());
            record.plan_current(ahead, chunk_len, windows)
        } else {
            let block = self.table.geometry().block_size();
            plan_in_sequence(
                self.storage,
                record,
                ahead,
                (chunk_len, windows),
                (block, self.whole_unit),
            )
            .ok_or(Unsubmitted::Locator)?
        };
        let current = record.expected.position.index;
        let units = record.expected.len_units;
        let kept = match (record.command.tail, record.right) {
            (Tail::Open, Some(id))
                if !ahead
                    && record.layout.is_none()
                    && command.offset == 0
                    && !command.leaves(record.end) =>
            {
                let kept = self.storage.live_pool().map(|pool| pool.kept());
                kept.and_then(|kept| {
                    let units_ahead = u32::try_from(u64::from(units - 1) * UNIT).ok()?;
                    let len = kept.len(id)?;
                    let end = units_ahead.checked_add(u32::from(len))?;
                    let behind = (buffer.bytes_mut())
                        .get_mut(units_ahead as usize..end as usize)
                        .filter(|_| end <= command.len)?;
                    kept.copy(id, len, behind).then_some(units_ahead)
                })
            }
            _ => None,
        };
        let row = match record.right {
            Some(id) if wanted => self.storage.live_pool().and_then(|pool| {
                let behind = (buffer.bytes_mut()).get_mut(command.len as usize..)?;
                if let Some(len) = pool.kept().len(id) {
                    let behind = behind.get_mut(..usize::from(len))?;
                    return pool.kept().copy(id, len, behind).then_some(len);
                }
                if !pool.tail_places().is_listed(id.slot_index()) {
                    return None;
                }
                let row = self.tails.row(id)?;
                behind.get_mut(..row.len())?.copy_from_slice(row);
                Some(row.len() as u8)
            }),
            _ => None,
        };
        let wants_page = wanted && row.is_none();
        if wants_page {
            let unwritten = |(pool, id): (&Pool, AllocationId)| {
                pool.tail_places().is_listed(id.slot_index()) && self.tails.awaits(id)
            };
            if (self.storage.live_pool().zip(record.right)).is_some_and(unwritten) {
                return Err(Unsubmitted::Rewrite);
            }
            let spare = (self.table.pools().acquire_unclaimed(PoolKind::ReadResponse))
                .map_err(|_| Unsubmitted::Buffer)?;
            record.ahead.spare(spare);
        }
        let device_len = kept.unwrap_or(command.len);
        command.tail = match (kept, row) {
            _ if page => Tail::Page,
            (Some(_), _) => Tail::Kept,
            (None, Some(len)) => Tail::Apart(Row::Kept(len)),
            (None, None) => record.command.tail,
        };
        let range = self
            .descriptor
            .device_range(command.start_unit, command.offset, device_len)
            .ok_or(Refusal::OutOfCapacity)?;
        debug_assert!(self.scratch.is_empty(), "terminals apply before submits");
        let bound = self.next_deadline;
        self.next_deadline = bound.min(record.deadline);
        record.unmapped = true;
        let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
        let result = self.table.submit_read(buffer, range);
        withdrawal.returned();
        record.unmapped = false;
        match result {
            Ok(token) => {
                record.grants = record.grants.saturating_sub(1);
                if record.layout.is_some() && command.extent == current {
                    record.next_chunk = command.end;
                }
                if ahead {
                    self.report.reads_ahead += u64::from(!page);
                    self.report.pages_read += u64::from(page);
                    record.ahead.push(Ahead {
                        command,
                        token: Some(token),
                        arrived: None,
                    });
                } else {
                    record.token = Some(token);
                    record.command = command;
                    record.stage = Stage::Reading;
                    self.report.reads_kept += u64::from(kept.is_some() || row.is_some());
                }
                map_token(&mut self.tokens, token, Owner::Read(slot));
                #[cfg(test)]
                if let Some(generation) = self.reads.generation_of(slot) {
                    self.record_bound(token, Bound::Read { slot, generation });
                }
                self.read_free -= 1;
                self.report.reads_submitted += 1;
                self.observe_recorded_loss();
                if wants_page {
                    self.ask_page(slot);
                }
                Ok(())
            }
            Err(Rejected { buffer, refusal }) => {
                if page {
                    record.ahead.spare(buffer);
                } else if wants_page {
                    drop(record.ahead.take_spare());
                }
                self.next_deadline = bound;
                self.report.reads_refused += 1;
                Err(refusal.into())
            }
        }
    }

    /// Each read can submit at most one retry. The volume allows at most one retry in progress per object, subject to capacity in `self.seconds` and the read share.
    pub(super) fn second_read(&mut self, slot: u32, status: ReadStatus) {
        let Some(failed) = self.seconds.take(slot) else {
            return;
        };
        let Some((_, record)) = self.reads.slot_mut(slot) else {
            return;
        };
        let first = record.expected.position.index == 0;
        let (command, authority) = (record.command, record.authority);
        let Some(object) = record.right else {
            return;
        };
        if !(self.one_copy || failed.read.is_some()) || !failed.ends(&command, status, first) {
            return;
        }
        let Some(span) = command.span() else {
            return;
        };
        let serving = crate::failover::serving::Operation::Read;
        if self.lost || self.closed || self.admit_authority(serving, authority).is_err() {
            return;
        }
        if self.seconds.reads(object) || self.seconds.full() || self.share_full() {
            return;
        }
        if self.rewrites.names(object) {
            return;
        }
        let range = (self.descriptor).device_range(command.start_unit, command.offset, command.len);
        let Some(range) = range else {
            return;
        };
        let Ok(buffer) = self.table.pools().acquire_unclaimed(PoolKind::ReadResponse) else {
            return;
        };
        let Some((_, record)) = self.reads.slot_mut(slot) else {
            return;
        };
        record.unmapped = true;
        let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
        let result = self.table.submit_read(buffer, range);
        withdrawal.returned();
        record.unmapped = false;
        match result {
            Ok(token) => {
                let held = self.seconds.read(Noted {
                    slot,
                    failed,
                    reading: Some((token, object, span)),
                });
                debug_assert!(held, "the table had a free entry before the submit");
                map_token(&mut self.tokens, token, Owner::Read(slot));
                #[cfg(test)]
                if let Some(generation) = self.reads.generation_of(slot) {
                    self.record_bound(token, Bound::Read { slot, generation });
                }
                self.read_free -= 1;
                self.report.reads_submitted += 1;
                self.observe_recorded_loss();
            }
            Err(Rejected { refusal, .. }) => {
                self.report.reads_refused += 1;
                if super::tick::lost(refusal) {
                    self.lose();
                }
            }
        }
    }

    /// Cancels a live read by moving it to `Ending(Cancelled)`; a later [`poll_storage`](Self::poll_storage) pushes that `Done`, the read's final event.
    /// A read with an outstanding command retains its record, buffer and command until that command's terminal releases them. For a read between commands, entering `Ending` immediately returns a buffer under verification to its pool, and the tick frees the record when it delivers `Done`.
    ///
    /// # Errors
    ///
    /// `Closed` after [`close`](Self::close); `Stale` if the handle names no live operation or its outcome is already decided.
    pub fn cancel_read(&mut self, op: ReadOp) -> Result<(), ControlRefusal> {
        let record = self.undecided(op)?;
        let token = record.token;
        let mut ahead = [None; MAX_READ_AHEAD as usize];
        for (slot, command) in ahead.iter_mut().zip(record.ahead.iter_mut()) {
            if !command.out() {
                command.arrived = None;
            }
            *slot = command.token;
        }
        record.grants = 0;
        record.end(ReadStatus::Cancelled);
        self.ready.set(op.slot, true);
        self.waiting.set(op.slot, false);
        self.quarantine(token);
        for token in ahead {
            self.quarantine(token);
        }
        Ok(())
    }

    /// Permits the live read `op` one more command: a read waiting for its grant submits that command in this call, as [`read`](Self::read) submits the first; on a volume that reads ahead, a read with its current command outstanding or being verified, more to read in its current extent or the [`MAX_READ_AHEAD`] extents after it and fewer than `read_ahead` commands ahead submits the next command ahead in this call, before or after its header verified; either submit waits in the waiting set, as one refused as full does, while another read waits there for a command of the read share; a read whose own submit found the share with room, and which waits for its locator, a buffer, the table or the device queue, delays no grant; any other read keeps the grant for the tick that verifies and hands off its current command's chunks, within that tick's submit burst, where the command joins the waiting set while another read waits for a command of the read share.
    ///
    /// [`read`](Self::read) submits a read's first command, which carries its header, or keeps it waiting under a kept grant, and every later command needs its own grant; a read waiting for one holds no buffer and no table slot and stays outside the tick's work, so the caller bounds how many response buffers each read holds.
    /// A kept grant admits one command however many grants kept it, except that a waiting read on a volume whose reads leave side by side keeps one grant for each command left in its extent, and a cancel or the delivery of the operation's `Done` clears it, so an ended operation submits nothing more.
    /// The call returns [`Grant::Exhausted`] when submitted commands reach the end of the read's last extent; otherwise, it returns [`Grant::Merged`] if the read holds a kept grant or [`Grant::Added`] if it does not.
    /// A grant reserves nothing in the arena: the command acquires its response buffer at its submit, and a submit the pool, the read share, the table or the device queue refuses as full keeps the grant in the waiting set for a later [`poll_storage`](Self::poll_storage) to retry, a command ahead included, so a read whose command ahead found no room still submits it before its current command's terminal once room frees; any other refusal of a waiting read's command ends the read as a tick's refused submit does, `Quiesced`, `Lost` or `DeviceError`, delivered by the next tick, and any other refusal of a command ahead keeps the grant for the read's next command.
    /// A submit whose driver call unwinds leaves the read admitted and `unmapped` while this call unwinds, as a first submit's does under `read`.
    /// On a lost volume the call records the grant, and the volume's loss fences the submit.
    ///
    /// # Errors
    ///
    /// `Closed` after [`close`](Self::close); `Stale` if the handle names no live operation or its outcome is already decided.
    pub fn grant_read(&mut self, op: ReadOp) -> Result<Grant, ControlRefusal> {
        // A tick that unwound outside a submit's driver call leaves the table admitting, so the volume's own loss state fences the submit.
        let lost = self.is_lost();
        let (chunk_len, windows, ahead) =
            (self.record.chunk_len(), self.read_windows, self.read_ahead);
        let fine = self.read_fine;
        let together = op.slot < self.reads.len() && self.waits_side_by_side(op.slot);
        let record = self.undecided(op)?;
        if !record.more_to_read() {
            return Ok(Grant::Exhausted);
        }
        let deadline = record.deadline;
        let kept = record.granted();
        // SIDE-BY-SIDE: a waiting read with several commands left keeps a grant for each of them, and the waiting pass submits them one behind another.
        if kept && together {
            let windows = windows_of(windows, fine, record.end);
            let most = record.kept_most((chunk_len, windows), ahead);
            if u32::from(record.grants) < most {
                record.grants += 1;
                return Ok(Grant::Added);
            }
            if most > 1 {
                return Ok(Grant::Merged);
            }
        }
        record.grants = record.grants.max(1);
        let next = matches!(record.stage, Stage::Next) && !record.unmapped;
        // While another read waits for a command of the read share, this grant's submit joins the waiting set for the tick's waiting pass.
        let behind = self.waiting.share_other(op.slot);
        if next && !lost {
            let submission = if behind {
                Submission::Busy
            } else {
                self.submit_next(op.slot)
            };
            match submission {
                Submission::Submitted => self.waiting.set(op.slot, self.ahead_waits(op.slot)),
                // The read waits for room outside the ready set, so its deadline joins the bound.
                Submission::Busy => {
                    self.next_deadline = self.next_deadline.min(deadline);
                    self.waiting.wait(op.slot, behind || self.share_full());
                }
                Submission::Deferred => {
                    self.next_deadline = self.next_deadline.min(deadline);
                    self.waiting.wait(op.slot, false);
                }
                Submission::Ended => {
                    self.waiting.set(op.slot, false);
                    self.ready.set(op.slot, true);
                }
            }
        } else if !lost && self.can_read_ahead(op.slot) {
            let submission = if behind {
                Submission::Busy
            } else {
                self.submit_next_ahead(op.slot)
            };
            match submission {
                Submission::Busy => self.waiting.wait(op.slot, behind || self.share_full()),
                Submission::Deferred => self.waiting.wait(op.slot, false),
                // The emptiness check runs here, so a grant on a volume with no waiting read makes no call to the set.
                Submission::Submitted if self.waiting.any() => self.waiting.set(op.slot, false),
                // The refusal reports no full share: the read keeps its grant, and `unshare` clears its share mark and leaves its membership of the waiting set as it was.
                Submission::Ended => self.waiting.unshare(op.slot),
                Submission::Submitted => {}
            }
        }
        Ok(if kept { Grant::Merged } else { Grant::Added })
    }

    /// The record of the live read `op` whose outcome is still open, for a control call.
    ///
    /// # Errors
    ///
    /// `Closed` after [`close`](Self::close); `Stale` if the handle names no live operation or its outcome is already decided.
    fn undecided(&mut self, op: ReadOp) -> Result<&mut ReadRecord<'a>, ControlRefusal> {
        if self.closed {
            return Err(ControlRefusal::Closed);
        }
        self.reads
            .get_mut(op.slot, op.generation)
            .filter(|record| !matches!(record.stage, Stage::Ending(_) | Stage::Ended))
            .ok_or(ControlRefusal::Stale)
    }

    /// A live `op` returns `true` if another command remains to submit beyond those it holds. A stale `op` returns `false`.
    pub(crate) fn more_to_read(&self, op: ReadOp) -> bool {
        (self.reads.get(op.slot, op.generation)).is_some_and(ReadRecord::more_to_read)
    }

    /// Whether the read `op`, admitted by this volume, holds no command and no record any longer, so no device transfer of it can still touch a buffer, its right or the extent.
    ///
    /// True once the handle's slot holds no record or a later generation: a record frees only after its `Done` was delivered and its last command reached its terminal, or, for a command whose submit unwound, at the first tick after the proven stop.
    /// False while the record lives, including after a delivered `Done` whose command still waits for its terminal, after a cancel or a deadline that left a command quarantined, and after a submit whose driver call unwound, which keeps the record until the proven stop.
    /// A `Done` alone therefore proves no drain.
    /// A handle from another volume names this volume's slot, so the answer is meaningful only for this volume's handles.
    pub(crate) fn read_drained(&self, op: ReadOp) -> bool {
        self.reads.get(op.slot, op.generation).is_none()
    }

    /// Counts the device reference returns that ended the last reference to a read-response buffer, wrapping; each such return increments it, so a value equal to an earlier call's shows that no read-response buffer stopped being read by a device in between, short of 2^64 returns.
    pub(crate) fn response_holds_ended(&self) -> u64 {
        self.table.pools().holds_ended(PoolKind::ReadResponse)
    }

    /// Puts every read waiting for its next command into the ready set, once, as the volume closes; later ticks end each one `Quiesced`, or `TimedOut` past its deadline or `Lost` on a lost volume, as output room allows.
    /// A record whose submit unwound has no tick work before the proven stop and stays outside the set.
    /// Every read leaves the waiting set, one whose kept grant waited for a command ahead included: a closed volume submits nothing, so a member would count as a step no tick can take.
    fn wake_waiting(&mut self) {
        for slot in 0..self.reads.len() {
            if let Some((_, record)) = self.reads.slot_mut(slot) {
                if record.has_work(true) {
                    self.ready.set(slot, true);
                }
                self.waiting.set(slot, false);
            }
        }
    }

    /// Cancels `token`'s command in the table, which quarantines its buffer until its terminal; see [`quarantine`](super::tick::quarantine).
    pub(super) fn quarantine(&mut self, token: Option<CommandToken>) {
        super::tick::quarantine(&mut self.table, &mut self.report, token);
    }

    /// Closes admission and works toward a proven quiesce; idempotent, also on a lost volume, and once `Quiesced` every later call reports `Quiesced`.
    ///
    /// The first call puts every read waiting for its next command, granted or not, into the ready set, except a record whose submit unwound, which waits for the proven stop; later ticks end each one without submitting, `Quiesced` unless its deadline passed or the volume is lost.
    ///
    /// Terminals it takes, including every outstanding command's after a proven stop, apply at the next [`poll_storage`](Self::poll_storage) whose output has two spare slots, which ends each affected operation once.
    /// A proven stop ends device access to host memory only: writes outstanding at the stop have unknown outcomes, and their sets fail when a tick applies their `Quiesced` terminals.
    /// A driver call of the quiesce that unwinds loses the volume, as one in a tick does.
    /// When only following reads remain outstanding, `close` returns `Draining` during the FOLLOW-CLOSE wait. When the wait ends, `close` quiesces the table.
    pub fn close(&mut self) -> QuiesceProgress {
        self.close_behind(false)
    }

    /// Arms CLOSE-TAKES-TERMINALS: each [`close_for_terminals`](Self::close_for_terminals) of this volume leaves the driver running for the terminals of its open commands, for `wait_us` microseconds from the volume's first close that waited (ONE-DEADLINE). A volume no caller armed asks the driver's stop at its first close, as [`close`](Self::close) does.
    pub fn take_terminals_at_close(&mut self, wait_us: u64) {
        self.close_wait_us = wait_us;
    }

    /// [`close`](Self::close) for a caller that takes the terminals of its open commands ahead of the driver's stop (CLOSE-TAKES-TERMINALS).
    ///
    /// On a volume armed by [`take_terminals_at_close`](Self::take_terminals_at_close) the close shuts the table's admission, takes the terminals the driver holds and returns `Draining`, with no stop asked of the driver, while five conditions hold: the table still holds a pending or an abandoned command behind that pick, the volume is live and its device shows no loss, no withdrawal of the tenure named a successor, no earlier close asked the driver's stop, and the platform's monotonic clock reads less than the armed bound past its sample at the volume's first close that waited (ONE-DEADLINE). The controller keeps running through the wait and ends its open commands, the journal's and a checkpoint's among them.
    /// A close whose pick leaves the table empty answers `AllReturned` with no call of the driver, so the caller's own stop of the driver disables a controller that holds no command. A close past the bound asks the driver's stop with its commands open, as `close` does at its first call, and so does a close whose clock gives no sample. A lost volume asks it at once: a device that is gone ends no command, and a volume lost to a driver call that unwound is stopped as before, though its device may still end commands.
    ///
    /// The first call closes the volume as `close` does, ahead of the wait: the volume admits no operation, its metadata is halted and its open runs have failed. A terminal taken in the wait applies at a later [`poll_storage`](Self::poll_storage) as every other terminal does and ends its operation. A write that succeeds there makes its set ready; nothing is published behind it because the owner has ended every PUT ahead of the volume's close and its publication refuses behind a close.
    pub fn close_for_terminals(&mut self) -> QuiesceProgress {
        self.close_behind(true)
    }

    /// The nanoseconds this close stands behind the volume's first close that waited, by the platform's monotonic clock (ONE-DEADLINE). `None` where the clock gives no sample.
    fn since_first_close(&mut self) -> Option<u64> {
        let now = self.storage.platform.now_ticks()?;
        let since = *self.closing.get_or_insert(now);
        Some(now.saturating_sub(since))
    }

    /// The body of [`close`](Self::close), and of [`close_for_terminals`](Self::close_for_terminals) with `takes` set.
    ///
    /// ONE-DEADLINE: the wait behind following reads (FOLLOW-CLOSE of `following`) and the wait for the open commands' terminals count from one sample of the platform's clock, taken at the volume's first close that waited under either. On an armed volume both waits end where a withdrawal of the tenure named a successor, whichever close asks: another host has fenced the tenure and gains nothing from this host's wait.
    fn close_behind(&mut self, takes: bool) -> QuiesceProgress {
        self.lost =
            self.lost || self.armed.get() || Self::with_arm(&*self, |volume| volume.table.lost());
        let _ = self
            .storage
            .readiness
            .apply(super::super::readiness::Event::Close);
        self.observe_recovery();
        self.halt_metadata();
        if !self.closed {
            self.closed = true;
            self.wake_waiting();
        }
        self.fail_open_runs();
        let armed = self.close_wait_us > 0;
        let deposed = armed && self.authority.machine.has_successor();
        let follows = self.follows_alone() && !deposed;
        let takes = takes && armed;
        let terminals = takes && !self.stop_asked && !self.lost && !deposed;
        let waited = match follows || terminals {
            true => self.since_first_close(),
            false => None,
        };
        let inside = |bound_ns: u64| waited.is_some_and(|waited| waited < bound_ns);
        let behind = follows && inside(super::following::CLOSE_WAIT_NS);
        let waits = terminals && inside(self.close_wait_us.saturating_mul(1_000));
        if behind && (!takes || waits) {
            let (stale, outstanding) = Self::with_arm(&mut *self, |volume| {
                volume.table.close();
                let picked = volume.table.poll(&mut volume.scratch);
                let table = volume.table.report();
                (picked.stale, table.pending + table.abandoned)
            });
            self.report.stale += stale as u64;
            if !self.observe_recorded_loss() && outstanding > 0 {
                return QuiesceProgress::Draining { outstanding };
            }
        }
        self.close_reaches_quiesce();
        // The table's one pick takes the terminals that came; where a command is still out and this close waits,
        // the table returns `Draining` with no stop asked of the driver.
        self.stop_asked |= !waits;
        let progress = Self::with_arm(&mut *self, |volume| {
            volume.table.quiesce_behind(&mut volume.scratch, waits)
        });
        self.observe_recorded_loss();
        self.quiesced |= matches!(progress, QuiesceProgress::Quiesced(_));
        progress
    }

    /// Consumes the volume once [`close`](Self::close) reports `Quiesced`, dropping the table; otherwise returns it with the progress.
    ///
    /// After the proven stop every outstanding command's terminal is taken, so release applies each terminal no tick applied, fails each write set still counting a submit whose driver call unwound and releases its right, and then frees every read still live, releasing each operation's right on its slot, so every right the volume took ends with it and service and finalization see only the storage's own holders.
    /// The `Done` of an operation ended here is not delivered, so a caller that needs every `Done` polls until each operation ended before releasing.
    /// Releasing the arena stays the integrator's step, refused while any buffer is held.
    ///
    /// # Errors
    ///
    /// While `close` reports progress short of `Quiesced`, `release` returns the volume and that progress. Before each retry the caller calls `poll_storage` on the returned volume with at least two spare output slots: that poll applies the terminals `close` collected and so frees the scratch slots the next `close` collects into.
    pub fn release(self) -> Result<Quiesced, Box<(Self, QuiesceProgress)>> {
        self.release_driver().map(|(proof, _driver)| proof)
    }

    /// [`release`](Self::release), handing back the driver. `Quiesced::AllReturned`
    /// proves that every command of the table returned, and the driver may still
    /// run; the integrator quiesces it to a proven stop and detaches it once the
    /// registration it reached the arena through was undone.
    ///
    /// [`SpdkDisk::detach`](crate::storage::SpdkDisk::detach) takes the driver
    /// by value, and `release_driver` hands the driver back only after
    /// [`close`](Self::close) permanently ends admission.
    /// [`disk_mut`](Self::disk_mut) lends the driver after admission permanently leaves `Open` and the pending and abandoned command counts both reach zero. If the caller replaces the driver through the loan, the volume still admits no new read and `release_driver` hands back the replacement.
    /// `Quiesced::DeviceStopped` records the stop proven by the driver the table's commands ran on, so the caller quiesces a replacement to its own proven stop before detaching it.
    /// Once a quiesce returned `Stopped`, the caller takes the driver's stop proof through the loan:
    ///
    /// ```
    /// use kestrike::native::DeviceStopped;
    /// use kestrike::storage::{Platform, SpdkDisk, Volume};
    ///
    /// fn stop_proof_on_loan<P: Platform>(
    ///     volume: &mut Volume<'_, '_, P, SpdkDisk<'_>>,
    /// ) -> Option<DeviceStopped> {
    ///     volume.disk_mut().and_then(|disk| disk.stop_proof())
    /// }
    /// ```
    ///
    /// Rust rejects the `detach` call because [`disk_mut`](Self::disk_mut) lends the driver and `detach` consumes it:
    ///
    /// ```compile_fail,E0507
    /// use kestrike::native::Unregistered;
    /// use kestrike::storage::{Platform, SpdkDisk, Volume};
    ///
    /// fn detach_on_loan<P: Platform>(
    ///     volume: &mut Volume<'_, '_, P, SpdkDisk<'_>>,
    ///     undone: &Unregistered<'_>,
    /// ) {
    ///     let _ = volume.disk_mut().map(|disk| disk.detach(undone));
    /// }
    /// ```
    ///
    /// `SpdkDisk` keeps its device lock in a private field, and `take_device_lock` exists in test builds alone, so Rust rejects this extraction through the loan:
    ///
    /// ```compile_fail,E0599
    /// use kestrike::storage::{Platform, SpdkDisk, Volume};
    ///
    /// fn lock_off_loan<P: Platform>(volume: &mut Volume<'_, '_, P, SpdkDisk<'_>>) {
    ///     let _ = volume.disk_mut().and_then(|disk| disk.take_device_lock());
    /// }
    /// ```
    ///
    /// After a proven stop, `close` collects as many outstanding terminals as fit in the scratch vector and reports `Delivering` while records remain. Whenever `release_driver` returns the volume with its close progress, the caller polls the volume with at least two spare output slots, so the poll applies the collected terminals and empties the scratch vector, then retries `release_driver`. Detaching the released driver requires a `Stopped` result from its `quiesce` and an `Unregistered` value matching its registration.
    ///
    /// ```
    /// use kestrike::native::Unregistered;
    /// use kestrike::storage::{Platform, SpdkDisk, Volume};
    ///
    /// fn detach_after_release<'s, 'a, 'd, P: Platform>(
    ///     volume: Volume<'s, 'a, P, SpdkDisk<'d>>,
    ///     undone: &Unregistered<'_>,
    /// ) -> Result<
    ///     Result<(), SpdkDisk<'d>>,
    ///     Box<(Volume<'s, 'a, P, SpdkDisk<'d>>, kestrike::storage::QuiesceProgress)>,
    /// > {
    ///     volume.release_driver().map(|(_, disk)| disk.detach(undone))
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// As for [`release`](Self::release).
    pub fn release_driver(mut self) -> Result<(Quiesced, D), Box<(Self, QuiesceProgress)>> {
        let proof = match self.close() {
            QuiesceProgress::Quiesced(proof) => proof,
            progress => return Err(Box::new((self, progress))),
        };
        while let Some(terminal) = self.scratch.pop() {
            self.apply(terminal, u64::MAX);
        }
        self.fail_unwound_writes();
        self.rewrites_released();
        for slot in 0..self.reads.len() {
            if let Some((_, record)) = self.reads.slot_mut(slot) {
                record.unmapped = false;
                record.settle(self.hits.as_mut());
                record.lent = None;
                record.ahead = Aheads::new();
                self.free_read(slot);
            }
        }
        debug_assert!(
            (0..self.writes.len()).all(|slot| self
                .writes
                .slot_mut(slot)
                .is_none_or(|(_, set)| set.progress.outstanding_commands == 0)),
            "a write set outstanding after a proven stop"
        );
        self.settle_released();
        let Ok(disk) = self.table.release_idle() else {
            unreachable!("a quiesced table holds no pending or abandoned record")
        };
        Ok((proof, disk))
    }

    /// The volume's driver, for a stop and teardown the driver proves itself,
    /// such as disabling its controller before its registration is undone.
    /// See [`CommandTable::disk_mut`] for driver access conditions.
    pub fn disk_mut(&mut self) -> Option<&mut D> {
        self.table.disk_mut()
    }

    /// The volume's driver while the table still reaches it.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn disk_reached(&self) -> Option<&D> {
        self.table.reached()
    }

    /// The device and Identify data the volume's driver established at attach; see [`Disk::attach_facts`].
    pub fn attach_facts(&self) -> Option<&AttachFacts> {
        self.table.attach_facts()
    }

    /// `service_disk` runs the driver's housekeeping after the attach gate passes and while the serving machine's withdrawal cause is `None`; see [`Disk::service`].
    pub fn service_disk(&mut self) {
        if self.services_driver() {
            Self::with_arm(&mut *self, |volume| {
                volume.table.service_disk();
                volume.observe_driver_loss();
            });
        }
    }

    fn services_driver(&self) -> bool {
        self.metadata.fenced.is_some() && self.authority.machine.cause().is_none()
    }

    /// `None` means the volume does not service the driver; `Some(false)` can also mean the table lacks a statistics handle.
    pub(crate) fn service_asked(&mut self, ask: bool) -> Option<bool> {
        if !self.services_driver() {
            return None;
        }
        let Some(statistics) = self.table.statistics_handle() else {
            return Some(false);
        };
        if ask {
            statistics.request();
        }
        self.service_disk();
        Some(self.table.service_waits())
    }

    pub fn ring(&mut self) -> u32 {
        Self::with_arm(&mut *self, |volume| volume.table.ring_disk())
    }

    /// The volume's counters and its clock report, copied without a clock read.
    pub fn report(&self) -> VolumeReport {
        let handle = self.table.statistics_handle();
        let reading = handle.as_ref().and_then(StatisticsHandle::latest);
        VolumeReport {
            clock: self.clock.report,
            statistics: reading.as_ref().and_then(EbsCounters::of),
            notes: self.device_notes(),
            ..self.report
        }
    }

    pub(crate) fn device_notes(&self) -> DeviceNotes {
        let handle = self.table.statistics_handle();
        handle.map(|handle| handle.notes()).unwrap_or_default()
    }

    pub fn read_count(&self) -> Option<super::touches::ReadCount> {
        self.touches.as_ref().map(super::touches::Touches::report)
    }

    /// The volume's counters where they lie: [`Self::report`] without the clock report, which reads its default
    /// here.
    pub(crate) fn counters(&self) -> &VolumeReport {
        &self.report
    }

    pub(crate) fn absent_counts(&self) -> &super::super::portable::AbsentCounts {
        &self.clock.report.absent
    }

    pub fn held_buffers(&self) -> u32 {
        let pools = self.arena.pools();
        pools.pool(PoolKind::ReadResponse).not_free()
            + pools.pool(PoolKind::ReceiveWrite).not_free()
            + pools.pool(PoolKind::ReceiveSmall).not_free()
    }

    /// The read path's shape: the record chunk, the read-response buffers, the device's largest transfer, the largest admissible local header and the operation records.
    pub(crate) fn read_shape(&self) -> ReadShape {
        ReadShape {
            read_ops: self.reads.len(),
            read_live: self.reads.live(),
            read_ahead: self.read_ahead,
            get_bytes: self.get_bytes,
            ..ReadShape::over(
                self.storage,
                self.arena,
                self.table.geometry().max_transfer(),
                self.read_fine,
            )
        }
    }

    /// The verified checksums of the windows `chunk`, a chunk this volume handed off, spans, in window order; they stay valid while the chunk lives, since its buffer returns to the pool only when it drops.
    pub fn chunk_crcs(&self, chunk: &ValidatedChunk<'a>) -> &[u32] {
        &self.window_crcs[chunk.buffer_index() * self.read_windows as usize..][..chunk.windows()]
    }

    /// The storage this volume serves.
    pub(crate) fn storage(&self) -> &'s Storage<P> {
        self.storage
    }

    /// The command table's per-slot tokens; see [`CommandTable::tokens`].
    #[cfg(test)]
    pub(crate) fn table_tokens(&self) -> Vec<(super::super::device::CommandToken, bool)> {
        self.table.tokens()
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn table_mut(&mut self) -> &mut CommandTable<'a, D> {
        &mut self.table
    }

    #[cfg(test)]
    pub(crate) fn fenced(&self) -> bool {
        self.metadata.fenced.is_some()
    }

    pub fn table_report(&self) -> TableReport {
        self.table.report()
    }

    /// The commands the volume's device owes an answer; see [`CommandTable::owed`].
    pub(crate) fn owed(&self) -> impl ExactSizeIterator<Item = Option<CommandToken>> + '_ {
        self.table.owed()
    }

    /// Whether the last tick's pick proved the device's completion queue empty: it ran with room, returned no
    /// completion and its driver stated its queue empty. A command the table still holds behind such a pick has
    /// no answer at the device.
    pub(crate) fn queue_empty(&self) -> bool {
        self.pick_drained.get()
    }

    pub(crate) fn report_timeout(&self) -> Option<u64> {
        (self.table.reservation_limits()).map(|limits| limits.report_timeout())
    }

    /// Ends the tenure's periodic Reports for good: none is due from here on. A Report that is out at the call still
    /// ends, or is given up at its deadline, and its terminal is judged, so it can move the window's end once more.
    ///
    /// The call leaves the authority's promise alone, that a volume serves only inside a window a certified Report
    /// opened: the last window runs out at its own time and no later one follows it. It costs availability alone. A
    /// caller that still serves must not call it.
    ///
    /// The end of a preempt makes the next Report due at once, so the call takes a volume with no preempt out. Only
    /// [`owner_reclaim`](Self::owner_reclaim) sends one, behind an owner's poll, and the soak makes no such poll.
    ///
    /// # Panics
    ///
    /// While a preempt is out.
    pub(crate) fn end_reports(&mut self) {
        assert!(self.authority.preempt.is_none(), "a preempt is out");
        self.authority.next_report = u64::MAX;
    }
}

/// The next command of `record`, a read of a sequence at an extent boundary, for [`Volume::submit_command`], whose device reads whole blocks of `block` bytes: the current extent's locator is read from the sequence's block first while `sequence.locate` is set, and a command ahead past the last command of the newest command's extent plans into the extent after it, whose locator the first such command reads and [`Sequence::next`] keeps. `None` while the pool gate is busy or poisoned, or once the storage left its live phase.
///
/// `#[inline(never)]` keeps the boundary planning out of `submit_command`'s body; [`ReadRecord::plans_in_current`] sends every other command to [`ReadRecord::plan_current`] inline.
#[inline(never)]
fn plan_in_sequence<P: Platform>(
    storage: &Storage<P>,
    record: &mut ReadRecord<'_>,
    ahead: bool,
    (chunk_len, windows): (u32, u32),
    (block, whole_unit): (u32, bool),
) -> Option<Command> {
    let current = record.expected.position.index;
    let Some(sequence) = record.sequence.as_mut() else {
        unreachable!("only a sequence read plans in its sequence")
    };
    if sequence.locate {
        let locator = locate(storage, sequence.id, current)?;
        sequence.locate = false;
        record.set_extent(Extent::of(locator, block, whole_unit));
    }
    let newest = *record.newest();
    if !ahead || (newest.extent == current && record.more_in_current()) {
        return Some(record.plan_current(ahead, chunk_len, windows));
    }
    let Some(sequence) = record.sequence else {
        unreachable!("only a sequence read plans in its sequence")
    };
    // Extents past the current one that the newest command reaches.
    let reach = newest.extent - current;
    if reach > 0 {
        let Some(extent) = record.ahead.planned(reach) else {
            unreachable!("a command ahead past the current extent planned its extent")
        };
        // A later command of the newest command's extent.
        if newest.leaves(extent.end) {
            return Some(newest.following(chunk_len, extent.end, windows));
        }
    }
    // The first command of the extent after the newest command's; `plans_ahead` keeps it within the entries.
    let next = match record.ahead.planned(reach + 1) {
        Some(next) => next,
        None => {
            let next = Extent::of(
                locate(storage, sequence.id, newest.extent + 1)?,
                block,
                whole_unit,
            );
            record.ahead.plan(reach, next);
            next
        }
    };
    let mut command = Command::plan(chunk_len, None, 0, next.end, windows);
    command.extent = newest.extent + 1;
    command.start_unit = next.start_unit;
    Some(command)
}

/// The locator of extent `index` of the sequence `id` holds, or `None` while the pool gate is busy or poisoned, or once the storage left its live phase.
fn locate<P: Platform>(
    storage: &Storage<P>,
    id: AllocationId,
    index: u32,
) -> Option<ExtentLocator> {
    storage.live_pool()?.sequence_extent(id, index)
}

/// Read admission uses `ByteBound` as an upper bound on the payload bytes a read delivers for object `id`.
pub(crate) struct ByteBound<'p> {
    locator: ExtentLocator,
    apart: bool,
    pool: &'p Pool,
    id: AllocationId,
}

impl ByteBound<'_> {
    /// The allocation the read's right is counted on: the object a lookup found under the key, or the version a follower's fill published. Two identities compare inside one storage alone: there, equal identities name one allocation, the slot and the incarnation the slot had when it was issued, and so one published version, and an identity of another storage that reads equal names another object.
    pub(crate) fn id(&self) -> AllocationId {
        self.id
    }

    /// Each sequence extent contributes [`EXTENT_PAYLOAD`] to the byte bound by default; a direct extent uses `locator.record_end()`. When `look` is true and [`Pool::payload_hint`] returns the last record's payload length, a direct extent uses that length, and the final sequence extent contributes the lesser of that length and [`EXTENT_PAYLOAD`]. A record whose last bytes stand apart from its extent's whole units is charged `locator.record_end()` and [`KEPT_MAX`], the most bytes a record keeps apart, whether or not `look` is true.
    #[inline]
    pub(crate) fn bytes(&self, look: bool) -> u64 {
        if self.apart {
            return self.locator.record_end() + KEPT_MAX as u64;
        }
        let last = look.then(|| self.pool.payload_hint(self.id)).flatten();
        match Held::decode(self.locator) {
            Some(Held::Sequence { count, .. }) => {
                let tail = last.unwrap_or(EXTENT_PAYLOAD);
                u64::from(count - 1) * EXTENT_PAYLOAD + tail.min(EXTENT_PAYLOAD)
            }
            _ => last.unwrap_or_else(|| self.locator.record_end()),
        }
    }
}

/// `places_of` counts one `Places` per read operation when `read_ahead` is positive or `shares_tails` is set.
fn places_of(read_ops: u32, read_ahead: u8, shares_tails: bool) -> u32 {
    if read_ahead > 0 || shares_tails {
        read_ops
    } else {
        0
    }
}

/// A record may keep a tail when its extent holds two units or more and its record ends within one sector of its last unit's start; the locator states the end in sectors.
fn may_keep_tail(locator: ExtentLocator) -> bool {
    let units = locator.len_units();
    units >= 2 && locator.record_end() <= u64::from(units - 1) * UNIT + super::super::SECTOR as u64
}

fn stands_apart(pool: &Pool, id: AllocationId, locator: ExtentLocator) -> bool {
    let places = pool.tail_places();
    !places.is_empty()
        && locator.record_end() == u64::from(locator.len_units()) * UNIT
        && (pool.kept().len(id).is_some() || places.get(id.slot().0).is_some())
}

/// For extents longer than one unit, `read_end` rounds the record end up to a `block` boundary and caps the result at the extent length.
pub(super) fn read_end(locator: ExtentLocator, block: u32, whole_unit: bool) -> u64 {
    let units = u64::from(locator.len_units()) * UNIT;
    if whole_unit && units == UNIT {
        return UNIT;
    }
    locator
        .record_end()
        .next_multiple_of(u64::from(block))
        .min(units)
}

/// The volume allocates one run record per table slot when `write_join > 0`.
#[derive(Clone, Copy)]
struct RunSizes {
    records: usize,
    members: usize,
    pages: usize,
}

impl RunSizes {
    fn of(composed: &Composed<'_>, depth: u16) -> Self {
        let shares = composed.tail_slots != 0;
        let depth = usize::from(depth);
        let kept = |stands: bool, count: usize| if stands { count } else { 0 };
        Self {
            records: kept(composed.write_join > 0 || shares, depth),
            members: composed.write_join as usize / IO_UNIT + kept(shares, usize::from(TAIL_ROWS)),
            pages: kept(shares, depth),
        }
    }
}

/// Records `token`'s owner in the map at its table slot.
///
/// The slot holds no live entry: the table reuses a slot only after delivering its terminal, and every tick applies each terminal it took before any submit, so the scratch vector is empty whenever the volume submits.
pub(super) fn map_token(tokens: &mut [Option<Mapped>], token: CommandToken, owner: Owner) {
    let entry = &mut tokens[usize::from(slot_of(token))];
    debug_assert!(entry.is_none(), "one live token per table slot");
    *entry = Some(Mapped { token, owner });
}

impl<P: Platform> Storage<P> {
    /// The volume attach bit, set once by the attach and never cleared. Precondition: `is_live()`.
    fn attached(&self) -> &AtomicBool {
        debug_assert!(self.is_live());
        // SAFETY: the root mapping is owned and the bit was initialized before the owner existed; atomics need no exclusion.
        unsafe { &self.root_image.attached.as_slice(&self.root)[0] }
    }

    /// Whether a volume attach has claimed this live storage; false once finalization starts, without touching the released root mapping. The attach sets the bit once, and it stays set while the storage is live.
    ///
    /// The load is relaxed because the attach's swap publishes the bit alone, and its readers in service and the allocation return combine it with the slot's capture step under the pool gate. A load that races an attach can return false; that caller then returns a resident directly unless its capture step is nonzero, which still forces retirement.
    pub(in crate::storage) fn volume_attached(&self) -> bool {
        self.is_live() && self.attached().load(Ordering::Relaxed)
    }
}

#[cfg(test)]
#[path = "attach_tests.rs"]
mod tests;
