//! The volume's metadata command owner and the attach bootstrap it drives: pass the attach gate (the `fence` module), which admits the driver's medium commands, then probe both root slots, then either refuse, wait for an explicit format, or write a RESET root to each slot in the slot rule's order, and only then admit payload writes, or, under a warm source the attach carried, refuse a root pair of another format (FOREIGN-FORMAT in `recovery::root`) or a whole root of another version beside an unreadable slot (ROOT-GATE), and otherwise read the named slot and its suffix blocks through the metadata cells, install the load and commit readiness with no prefix write (the `warm` module); once open, the owner submits the suffix block write the `checkpoint` module stages in the journal cell and the checkpoint-unit commands it stages in the unit cells, the journal cell first.
//!
//! Invariants owned by this module:
//!
//! - ONE-WRITER: the owner thread submits every metadata command in the tick's metadata step, once the tick applied every terminal it took; applying a terminal records its outcome and submits nothing.
//! - The owner holds the root and journal cells and the read cells starting at [`READS`], counted by [`cells`]. Each cell holds at most one staged or outstanding command. Attach reserves `metadata_commands` table slots for metadata. A fill write can take an unclaimed reserved slot and holds it until its terminal. Warm slot reads bypass the capacity checks. All other commands stay staged while `write_held + outstanding >= write_commands + share`, and all but a checkpoint-unit command while `outstanding - units >= share`, where `units` counts outstanding checkpoint-unit commands. For cold bootstrap `Target::Survey` and `Target::Clear` commands with `write_held == 0`, `share` equals `metadata_commands + read_free`; all other limited commands use `metadata_commands`.
//! - UNIT-BESIDE-JOURNAL: On an open volume, [`JOURNAL`] and [`UNITS`] allow a suffix block write and up to two checkpoint-unit commands to be outstanding together, the second under `Metadata::paired` alone. While the other cells claim every reserved slot, WRITE-ROOM takes each checkpoint-unit command's slot from the write share, from staging through its terminal. At most one of the two is a read-back, since `Copies::unit_bytes` holds one read-back's bytes until the pass takes them.
//! - On `ebs` (`ReadShare::Lent`), `write_held` includes writes in lent read slots (WRITE-ROOM, the `write` module). Each metadata step submits at most `submit_burst` commands, root and journal cells first, subject to authority, the outstanding-command limit, the recovery I/O share, the table and the device queue. The bootstrap probes and RESETs through the root cell. A cold bootstrap's survey reads and clear writes take any free cell, subject to SURVEY-DEPTH. After its probes, a warm bootstrap's reads take any free cell, subject to WARM-DEPTH.
//! - SURVEY-DEPTH: a cold bootstrap holds at most [`survey_reads`] survey reads staged or outstanding, one for each free place of the read share (`read_free`) and each of the `metadata_commands`, within the maintenance pool's configured buffers and the cells. Each survey read holds a cell and a maintenance buffer until its terminal. `surveyed` leaves `Phase::Survey` only once `next == end` and no cell holds a survey read, so the second survey, the clear and the first root write follow the terminal of the last survey read (CLEAR-BEFORE-RESET). `Target::Clear` commands have the same bound, and `cleared` leaves `Phase::Clear` only once `next == end` and no cell holds one, so the verification survey follows the terminal of the last clear write.
//! - WARM-DEPTH: while `metadata.reading` holds the warm read, `metadata_step` stages only the reader's `Target::Slot` reads (slot and suffix reads). `submit` admits these reads independently of the `metadata_commands` test and the write-room sum. For every other metadata command, both tests count outstanding warm reads. `Loading` blocks data-read leases, fill reservations and payload writes (READ-READY and ALLOCATION-READY in the `warm` module). The table reserves `report_commands` slots for reservation commands, so table capacity and the reader's [`READ_DEPTH`] cap outstanding warm reads at `min(READ_DEPTH, depth - report_commands)`. A busy refusal leaves the read staged and refunds its recovery I/O charge. Each outstanding read holds a cell and a maintenance buffer until its terminal. Each submit charges the read's bytes to the recovery I/O share when `IoShare::charges_load` returns `true`. The share drains with time, so it spaces the submits it charges and bounds the bytes submitted in a window; the other bounds set the count of outstanding reads. On `ebs` (`ReadShare::Lent`), `write_room` lends read slots only once every warm read's cell is free.
//! - EVIDENCE-ORDER: a RESET's second write is staged only after the first write's [`Persisted`], and the outcome becomes `Open` only after the second's.
//! - A `Failed` write terminal stages the same buffer, with its bytes unchanged, for the next metadata step, at most `metadata_retries` times; a table or device queue refusing the submit as full leaves the command staged and spends no retry. A write whose `Failed` terminals exceed `metadata_retries`, for every `metadata_retries` up to `u32::MAX`, or that the table refuses for good while the device stays live, records `MetadataFailed`. A checkpoint-unit command runs once: its failed terminal, a refusal for good, or the volume's end, stop, close, loss or withdrawal yields `UnitDone::Failed`; a failed terminal and a refusal for good leave the metadata open, and the capture retires its checkpoint. A suffix block write's refusal for good, or its `Failed` terminal with `Failure::Device` or `Failure::Short`, parks a failed result and leaves the metadata open: the log keeps the block's bytes, the next delta stage stages them again in a new buffer, and more than `metadata_retries` failures of one block record `MetadataFailed`. A `Failed` terminal with `Failure::Deposed` and a `Quiesced` terminal park a failed result and set `delta_shut`, under which `stage_delta` stages no block. An `Abandoned`, `Read` or `Reservation` terminal parks a failed result, sets `delta_shut`, records the volume lost and halts the metadata.
//!   `stage_delta` restages the bytes when the log's `tenure()` is `Some(self.tenure_pair())`, or `None` for a log that never opened, and its `layout()` is `None` or a layout `Volume::admits_layout` admits.
//!   For a different pair, a log that opened and holds no pair, or a log opened over a layout the volume does not admit, `stage_delta` ends the metadata with `MetadataFailed` before it settles a poisoned capture mutex, which closes the log, and before taking the parked result from `self.metadata.delta`.
//! - NO-BYTE-READ: the bootstrap fills the range of each root probe and each survey read with a pattern ahead of the submit. A read that completes with a block still holding that pattern is submitted once more, over a later pattern that no block of the read holds. A block that holds the second pattern counts as not transferred, and so does such a block of a first read whose blocks hold every later pattern: the probe then ends as a failed read does, and the survey marks the block's unit for the clear.
//! - The probe reads slot A and then slot B and writes nothing before both reads ended; on a cold bootstrap a read of a root slot or of the scan that ends in a failure or a refusal for good while the device stays live, or that a stop ends within a tick, refuses `SlotUnreadable`, and so does a warm bootstrap's read of a wider root or of a slot B candidate ahead of its gate's outcome; a failed read among the cold root reads of a scan still running behind a refused load stores a false `WarmReport::cold_root` and ends the bootstrap with the load's refusal where that call's `Word::withhold_loading` moves the readiness word; a submit refused `DeviceLost` or `DeviceGone` loses the volume and keeps the outcome, except during an atomic area's scan, where the stop that the loss brings reports `SlotUnreadable` at slot B.
//! - ROOT-GATE: a warm bootstrap probes slot A and then slot B the same way before its first slot or delta read. A root pair that FOREIGN-FORMAT reads as another format ends it `ForeignFormat` with no other read, and a whole root of another version beside an unreadable slot, a pair no read decided, ends it `SlotUnreadable` at that slot (`warm_gate` in `recovery::root`); any other pair, an unreadable or invalid slot and a root whose version field was damaged included, goes on to the warm load under `Labeled::Shared`, so a damaged root area holds no warm volume; under another label `warm_gate_under` decides the pair, which admits a warm load only under a committed label that a valid root carries. On a sealed area under such a label, two invalid nominal slots send the warm bootstrap to read slot A at its recorded unit. A wider slot A whose crc32c checks sends the next read to slot B at the byte of that unit, and the pair ends with its validation refusal. Any other slot A sends the bootstrap through each slot B candidate of the cold bootstrap's scan before it ends with the gate's outcome. A pair with a valid root takes the two nominal reads, except one that `warm_gate_under` refuses `OtherDevice` under a committed label, which goes through the same scan, and where it passes the gate under a committed label `again` reads a second time each nominal block whose first read returned no valid root; a second read that fails or returns bytes of another crc32c ends the bootstrap `SlotUnreadable` at that slot. Under a committed label a pair that ends `OtherDevice` or `BlankDevice` takes the same second read of each block whose first read returned no valid root, the scan's blocks among them, before that end. On a sealed area, a warm load that ends refused with the cause `Saved` or `Limit` and no unread unit or block, over a pair that passed the gate and that the cold decision would write under, or whose slot A records a longer unit beside a slot B whose read returned a block, waits while the bootstrap reads the pair as a cold bootstrap reads it: slot A at its recorded length, slot B and each slot B candidate, each charged to the recovery I/O share. Those reads decide `WarmReport::cold_root`: a refusing pair, a whole root at a candidate or a failed read among them stores `false`. Where none of them stores `false`, the bootstrap submits a confirming read of slot A's first block behind the last candidate. An answer is stored, and the bootstrap ends with the load's refusal, only by the call whose `Word::withhold_loading` moves the readiness word; a call that finds the word moved stops the bootstrap with the outcome `Bootstrapping`. A confirming read that completes whole stores `true` while the serving machine admits a checkpoint-root command and the volume reads no device loss behind that admission; where the machine denies it, the bootstrap withholds readiness and stops with the outcome `Bootstrapping`. A confirming read that fails or completes short stores `false`. A volume close or an observed device loss before the answer stops the bootstrap with the outcome `Bootstrapping`, and a device loss the volume observes later clears a stored answer. On an atomic area under `Labeled::Shared`, the gate stores the cold decision over two valid roots; beside a nominal block that decoded no valid root, a pair that the cold decision would write under takes the same wait behind such a refused load: the bootstrap reads slot A and slot B again, compares each with its first read, and submits the confirming read. Under `Labeled::Shared`, a load that opens makes the gate's two root reads, and a second one of a slot that showed no valid root, alone. On an atomic area under a label other than `Labeled::Shared`, two invalid nominal slots, a pair that passes the gate and, under a committed label, a pair the gate refuses `OtherDevice` send the bootstrap to check the root area's other blocks before it ends with the gate's outcome or goes on to the load; that check can end the bootstrap with its own refusal, and every other refused pair ends on the two nominal reads.
//! - FIRST-FORMAT-GUARD: When `first_format_check` returns `Some`, `format_from` returns the current outcome before write staging. A failed signature-place read yields `Looked::Unread`, which `first_format_check` maps to `HeldBack::Unread`.
//! - Every bootstrap that ends without opening closes the storage's admission through [`Storage::close`](super::super::Storage::close), so fills refuse `Closed`: a refusal names its cause in the outcome, and a clear or RESET write that a stop ends, a volume close or the volume's loss keeps the outcome it had, `Bootstrapping` or `Unformatted`, because an interrupted write's persistence remains uncertain. During an atomic area's scan, a stop, a volume close or the volume's loss reports `SlotUnreadable` at slot B, and the BOOTSTRAP-DEADLINE hold then writes back `Bootstrapping`.
//! - BOOTSTRAP-DEADLINE: Each accepted metadata `submit` clears its command's stamp while the bootstrap runs. When `pick_drained` holds and the sample is at or above `sample_floor`, `metadata_step` checks outstanding commands for expiry. If the sample exceeds any stamp by more than [`BOOTSTRAP_COMMAND_BOUND_US`], `metadata_step` polls the table once more; a loss the table recorded loses the volume and halts the bootstrap; with no loss recorded, where that pick ran with room, returned no completion and its driver stated its queue empty, `metadata_step` withholds readiness and stops the bootstrap, preserving its outcome (`Bootstrapping` during an atomic area's scan), and otherwise the command stays outstanding. Otherwise, `metadata_step` stamps every unstamped outstanding command with the sample, starting each command's deadline interval.

use std::cell::Cell;
use std::sync::atomic::Ordering;

#[cfg(test)]
use super::super::cache::coverage::Coverage;
use super::super::checkpoint::READ_DEPTH;
use super::super::device::{
    BlockWrite, Buffer, CommandToken, DeviceRange, Disk, Failure, PoolKind, ReadDone, Refusal,
    Rejected, Terminal,
};
use super::super::os::Platform;
use super::super::readiness::{Event, ReadinessError, State};
use super::super::recovery::checkpoint::ReadEnd;
use super::super::recovery::{
    Area, Decision, Elsewhere, FormatId, HeldBack, IoClass, Labeled, LoadRefusal, Looked,
    MetadataOutcome, Pattern, Persisted, Probe, Probed, ROOT_AREA, Recorded, Root, Slot,
    StoreLabel, UNIT_BYTES, Undecodable, Under, WIDER_READ, Wide, beside, candidates, damaged,
    decide, decide_kept, decide_under, elsewhere, encode_in, look, patterned, probe, unowned,
    warm_format, warm_gate_under,
};
use super::attach::{Owner, Volume, map_token};
use super::fence::{Fenced, GateStep};
use super::tick::{busy, lost};
use crate::entropy::{EntropyError, nonce_from, os_entropy};
use crate::failover::records::{Label, LabelState, ShardRecord};
use crate::storage::store::Read;

/// The root cell: the bootstrap's probes and RESET writes, and on an open volume the root of its warm tenure.
pub(super) const ROOT: usize = 0;
/// The journal cell: one suffix block write at a time on an open volume.
pub(super) const JOURNAL: usize = 1;
/// The first read cell; a warm bootstrap's reads take any free cell.
pub(super) const READS: usize = 2;
/// The unit cells: on an open volume the first two read cells hold the checkpoint-unit commands, one at a time, or two while `Metadata::paired` is set.
pub(super) const UNITS: [usize; 2] = [READS, READS + 1];

/// The bootstrap assumes this 30-second working bound. The longest wait of a healthy bootstrap command in twenty runs on one device was 0.669 ms on an instance's NVMe disk and 381.024 ms on an `st1` volume; no other device type is measured.
pub(crate) const BOOTSTRAP_COMMAND_BOUND_US: u64 = 30_000_000;

/// [`BOOTSTRAP_COMMAND_BOUND_US`] in the nanoseconds [`Platform::now_ticks`] counts.
pub(super) const BOOTSTRAP_COMMAND_BOUND_NS: u64 = BOOTSTRAP_COMMAND_BOUND_US * 1_000;

fn overdue(stamp: u64, sample: u64) -> bool {
    sample.saturating_sub(stamp) > BOOTSTRAP_COMMAND_BOUND_NS
}

/// [`Command::witnessed`] repeats the `turn` pattern across the command's read range.
fn witness(turn: u8) -> [u8; 8] {
    let mut pattern = *b"\xA5NOBYTE\x5A";
    pattern[7] ^= turn;
    pattern
}

/// `unmoved` returns true if any block matches the repeated `turn` pattern throughout, including a final block
/// shorter than `unit`.
fn unmoved(read: &[u8], unit: usize, turn: u8) -> bool {
    let pattern = witness(turn);
    let held = |block: &[u8]| {
        let mut pieces = block.chunks(pattern.len());
        pieces.all(|piece| piece == &pattern[..piece.len()])
    };
    read.chunks(unit).any(held)
}

fn sampled<P: Platform>(platform: &P, floor: &Cell<Sample>) -> Option<u64> {
    let sample = platform
        .now_ticks()
        .filter(|sample| *sample >= floor_of(floor))?;
    floor.set(Sample::of(Some(sample)));
    Some(sample)
}

/// Returns the bootstrap's sample floor, 0 until its first sample.
pub(super) fn floor_of(floor: &Cell<Sample>) -> u64 {
    floor.get().value().unwrap_or(0)
}

/// `Sample` stores an optional monotonic sample in nine bytes with one-byte alignment. Every bit pattern is valid.
#[derive(Clone, Copy)]
pub(super) struct Sample {
    tag: u8,
    bytes: [u8; 8],
}

impl Sample {
    pub(super) const NONE: Self = Self {
        tag: 0,
        bytes: [0; 8],
    };

    pub(super) fn of(sample: Option<u64>) -> Self {
        sample.map_or(Self::NONE, |sample| Self {
            tag: 1,
            bytes: sample.to_ne_bytes(),
        })
    }

    pub(super) fn value(self) -> Option<u64> {
        (self.tag != 0).then_some(u64::from_ne_bytes(self.bytes))
    }
}

/// Each deadline check classifies the bootstrap's outstanding commands against a monotonic clock sample.
enum Deadline {
    /// `Quiet` applies when the outstanding set is empty, the sample is unavailable or below the floor, or every
    /// outstanding command holds a stamp that remains unexpired at this check.
    Quiet,
    /// The check's sample, read in a tick whose `pick_drained` holds while an outstanding command lacks its stamp and no stamped command expires at this check.
    Unstamped(u64),
    /// The check's sample, read in a tick whose `pick_drained` holds, past the bound of a stamped outstanding command.
    Expired(u64),
}

/// `cells` counts the root and journal cells and the read cells. Survey and warm reads use any free cell. The cells number at least `survey` ([`survey_reads`]). For a warm source whose maintenance pool holds `warm_buffers` buffers, the read cells number at least `min(READ_DEPTH, warm_buffers)` (WARM-DEPTH).
pub(super) fn cells(metadata_commands: u32, survey: u32, warm_buffers: Option<u32>) -> usize {
    let reads = (metadata_commands as usize).saturating_sub(1).max(1);
    let warm = warm_buffers.map_or(0, |count| (count as usize).min(READ_DEPTH));
    (READS + reads.max(warm))
        .max(survey as usize)
        .max(UNITS[1] + 1)
}

/// SURVEY-DEPTH: a cold bootstrap holds at most this many survey reads staged or outstanding, one for each free read place and each metadata place, within the maintenance pool's `buffers`.
pub(super) fn survey_reads(read_free: u32, metadata_commands: u32, buffers: u32) -> u32 {
    read_free.saturating_add(metadata_commands).min(buffers)
}

pub(super) struct Cells<'a> {
    cells: Box<[Option<Command<'a>>]>,
    /// `claimed` counts metadata cells that hold a slot from staging until their command ends.
    claimed: u32,
}

impl<'a> Cells<'a> {
    fn new(cells: usize) -> Self {
        Self {
            cells: (0..cells).map(|_| None).collect(),
            claimed: 0,
        }
    }

    #[inline]
    pub(super) fn claimed(&self) -> u32 {
        debug_assert_eq!(self.claimed as usize, self.iter().flatten().count());
        self.claimed
    }

    pub(super) fn put(&mut self, cell: usize, command: Command<'a>) {
        let before = self.cells[cell].replace(command);
        self.claimed += u32::from(before.is_none());
    }

    pub(super) fn take_if(
        &mut self,
        cell: usize,
        ends: impl FnOnce(&Command<'a>) -> bool,
    ) -> Option<Command<'a>> {
        let taken = (self.cells.get_mut(cell)?).take_if(|command| ends(command));
        self.claimed -= u32::from(taken.is_some());
        taken
    }

    fn clear(&mut self, cell: usize) {
        self.take_if(cell, |_| true);
    }

    pub(super) fn command_mut(&mut self, cell: usize) -> Option<&mut Command<'a>> {
        self.cells[cell].as_mut()
    }

    fn commands_mut(&mut self) -> impl Iterator<Item = &mut Command<'a>> {
        self.cells.iter_mut().flatten()
    }
}

impl<'a> std::ops::Deref for Cells<'a> {
    type Target = [Option<Command<'a>>];

    fn deref(&self) -> &Self::Target {
        &self.cells
    }
}

/// The metadata owner's state; see the module documentation.
pub(super) struct Metadata<'a> {
    pub(super) area: Area,
    pub(super) retries: u32,
    pub(super) commands: Cells<'a>,
    /// The count of cells that hold a staged command, one whose buffer waits for its submit. [`stage`](Self::stage)
    /// and each site that stages a command in place, takes or returns a command's buffer, or drops a staged command
    /// adjust it, and `metadata_ready` reads from it whether a command waits; a debug build checks it against the cells.
    pub(super) staged: u32,
    pub(super) phase: Phase,
    /// `wider` holds a probe's wider read while it awaits a read: slot A's fold once its first block begins one, and a slot B candidate from the step that stages its first read; `phase` identifies the slot.
    pub(super) wider: Option<Wide>,
    /// When a probe begins a longer read of slot A, `wide_a` records the longer layout's slot B area block.
    pub(super) wide_a: Option<u64>,
    pub(super) cold_reads: bool,
    pub(super) cold_owed: bool,
    pub(super) refused: Option<LoadRefusal>,
    pub(super) confirming: bool,
    /// On a sealed area, the warm gate read only the first block of slot A's recorded unit.
    pub(super) wide_gate: bool,
    pub(super) patterned: Option<(Slot, u32, Pattern)>,
    pub(super) guarded: bool,
    pub(super) looked: Option<Looked>,
    /// `held` stores the longer slot A read deferred by a warm probe.
    pub(super) held: Option<(u64, Probe)>,
    /// The gate samples the serving clock before submitting its pending command and stores the reading here. Read this value only while `phase` is a gate with a pending command.
    pub(super) gate_since: u64,
    pub(super) outcome: MetadataOutcome,
    pub(super) format: Option<FormatId>,
    /// The root the warm tenure owes ahead of its first suffix block, until that root persisted (the `floor` module).
    pub(super) floor: Option<Box<super::floor::Floor>>,
    /// The warm source the attach carried, which the first metadata step after the root gate's pass begins reading.
    pub(super) warm_source: Option<Box<(super::warm::WarmSource, super::warm::Planned)>>,
    /// A warm bootstrap's read, from its begin until the load finished.
    pub(super) reading: Option<Box<super::warm::Read<'a>>>,
    /// At read start, the bootstrap captures the warm source's layout to locate the named slot and suffix blocks.
    pub(super) warm_layout: Option<crate::failover::records::Layout>,
    /// A warm bootstrap's state from its stage on.
    pub(super) warm: Option<Box<super::warm::Warm>>,
    pub(super) places: Option<std::sync::Arc<super::super::tail_page::ReadPlaces>>,
    /// The finished load and coverage a test assumes for a warm bootstrap, staged at the root gate's pass.
    #[cfg(test)]
    pub(super) assumed: Option<Box<Assumed>>,
    /// Each attach stores [`Forwarded`] records in root-slot order (A, B).
    #[cfg(test)]
    pub(super) forwarded: [Forwarded; 2],
    /// Whether a probe read of each root slot's nominal block returned its bytes ahead of the slot's first forwarded verdict: slot A's flag, then slot B's.
    #[cfg(test)]
    pub(super) returned: [bool; 2],
    /// `helpers` runs the warm bootstrap's slot, conversion and free jobs, and a serving tenure's capture encodes; dropping the helper pool joins its threads. `attempts` counts the helper pools started; each pool takes its count as its tag.
    pub(super) helpers: Option<super::helpers::Helpers>,
    /// The cancelled pool the first encode's pool replaced, its threads finishing the jobs queued before the cancel; the volume's drop joins them.
    pub(super) retired: Option<super::helpers::Helpers>,
    pub(super) attempts: u64,
    /// The gate that admits medium commands, held from the gate on.
    pub(super) fenced: Option<Fenced>,
    /// `unit[n]` holds the result of the command of the cell `UNITS[n]` until the capture takes it.
    pub(super) unit: [Option<super::checkpoint::UnitDone>; UNITS.len()],
    /// `unit_lacks[n]` counts the units that the buffer of the write staged in the cell `UNITS[n]` still lacks. The
    /// command goes to the device at 0 (RUN-BY-TURNS).
    pub(super) unit_lacks: [u32; UNITS.len()],
    /// The pass may keep two unit commands out (UNIT-BESIDE-JOURNAL).
    pub(super) paired: bool,
    /// `copies` holds the bytes of the last checkpoint-unit read-back, the root area's copy and its read marks. `Metadata::new` allocates it at attach.
    pub(super) copies: Box<Copies>,
    /// The buffer of the last checkpoint-unit read-back where it is longer than `copies.unit_bytes`: the capture
    /// compares it in place, one turn's units at a time (RUN-BY-TURNS).
    pub(super) long_back: Option<ReadDone<'a>>,
    /// The units of the last checkpoint-unit read-back that the capture compared so far.
    pub(super) compared: u32,
    /// `submit` names the cell of a checkpoint-unit command here before its driver call and clears it after, so an
    /// unwound call leaves its cell named.
    pub(super) unit_unwound: Option<usize>,
    pub(super) unit_owed: bool,
    /// `delta` holds the last suffix block write's LSN and whether its terminal was `Written`, which persists the
    /// block. The `Target::Delta(lsn)` refusal branch records `Some((lsn, false))` and leaves the block queued for
    /// retry.
    pub(super) delta: Option<(u64, bool)>,
    /// Delta completions preserve `delta_shut` once set.
    pub(super) delta_shut: bool,
    /// The earliest time the delta writer tries a sealed block it could not stage for want of a maintenance buffer
    /// or of the serving table's admission, and the failed writes of the block at the head of the queue. The count
    /// is a `u64`, so it holds `retries + 1` for every `u32` value of `retries`.
    pub(super) delta_retry: (u64, u64),
    /// The clock sample of this tick's wake test, until the delta writer takes it.
    pub(super) delta_sampled: Cell<Option<u64>>,
    pub(super) unit_price: Option<(u64, u64)>,
}

/// `Again` classifies the outcome of a suffix-block write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Again {
    Persisted,
    Queued,
    Shut,
    /// `Failure::Unsent` sets `metadata.delta_shut` and ends metadata processing with
    /// `MetadataOutcome::MetadataFailed`.
    Unsent,
    Lost,
}

/// JOURNAL-ROOM: the room a checkpoint-unit command charged `bytes` asks of `share` where the journal's next command
/// carries up to `blocks` blocks (`AttachShape::unit_beside`): both, so the share holds that command behind the charge. It
/// is at most what an empty share holds, so a pass on a small share still ends.
pub(super) fn unit_room(blocks: u64, share: &super::super::recovery::IoShare, bytes: u64) -> u64 {
    let room = bytes.saturating_add(blocks * UNIT_BYTES);
    room.min(share.bulk_room()).max(bytes)
}

/// Boxing `Copies` lets its fields grow while preserving the size of `Metadata` and the offsets of its other fields.
pub(super) struct Copies {
    /// `unit_bytes` holds the bytes of the last checkpoint-unit read-back of its length or less. Attach allocates it for
    /// the longest run, and for one turn's units at the most.
    pub(super) unit_bytes: Box<[u8]>,
    pub(super) root_area: Option<Box<[u8]>>,
    /// Bit `n` is set once a read returned piece `n` of [`UNIT_BYTES`] bytes of `root_area`.
    pub(super) root_read: u64,
    /// One entry for each area block a probe read returned, in the order of the blocks' first reads.
    pub(super) readings: Vec<Reading>,
    /// During `Phase::Scan`, a wide slot B probe had a unit before `feed` returned `Probe::Decoded(Err(Undecodable::Invalid))`.
    pub(super) torn: bool,
    /// The survey sets bit `n % 64` of word `n / 64` to mark prefix unit `n` for clearing.
    pub(super) marked: Vec<u64>,
    /// The bootstrap finished clearing the marked units.
    pub(super) zeroed: bool,
    /// `again` identifies the second delta survey after the first marks no unit.
    pub(super) again: bool,
}

impl Copies {
    fn mark(&mut self, unit: u64) {
        self.marked[(unit / 64) as usize] |= 1 << (unit % 64);
    }

    /// `marked_run` returns the first marked unit at or above `from` and the length of its run of consecutive marked units, capped at `most`.
    fn marked_run(&self, from: u64, most: u64) -> Option<(u64, u64)> {
        let marked = |unit: &u64| self.marked[(unit / 64) as usize] >> (unit % 64) & 1 == 1;
        let units = self.marked.len() as u64 * 64;
        let start = (from..units).find(marked)?;
        let run = (start..units).take_while(marked).take(most as usize);
        Some((start, run.count() as u64))
    }
}

/// The first reading of one area block by a root probe.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reading {
    pub(super) block: u64,
    /// The slot that the block's first read probed.
    pub(super) slot: Slot,
    /// The crc32c of the bytes the block's first read returned.
    pub(super) sum: u32,
    /// Set once the block decoded a valid root or a later read of it returned bytes of the same crc32c.
    pub(super) settled: bool,
}

impl Copies {
    /// Records `sum` as the first reading of `block`, or compares it with the recorded one and settles the block when they are equal. Returns false when the two sums differ.
    fn read(&mut self, block: u64, slot: Slot, sum: u32) -> bool {
        match self.readings.iter_mut().find(|read| read.block == block) {
            Some(read) => {
                read.settled |= read.sum == sum;
                read.sum == sum
            }
            None => {
                self.readings.push(Reading {
                    block,
                    slot,
                    sum,
                    settled: false,
                });
                true
            }
        }
    }

    fn settle(&mut self, block: u64) {
        if let Some(read) = self.readings.iter_mut().find(|read| read.block == block) {
            read.settled = true;
        }
    }

    /// The index of the first unsettled reading at or behind `from`.
    fn unsettled(&self, from: usize) -> Option<usize> {
        (from..self.readings.len()).find(|&at| !self.readings[at].settled)
    }

    /// When `root_area` is `Some`, `keep` copies the probe bytes from `block` that fit at byte offset `at * block.len()`. For `len` bytes copied at `offset`, `keep` sets bits `offset / UNIT_BYTES..(offset + len) / UNIT_BYTES` in `root_read`. If the offset overflows or exceeds the copy's length, `keep` drops the copy and the atomic-area scan ends with `SlotUnreadable`. `#[inline(never)]` keeps probe copying out of line in `apply_metadata`.
    #[cold]
    #[inline(never)]
    fn keep(&mut self, at: u64, block: &[u8]) {
        let Some(read) = self.root_area.as_deref_mut() else {
            return;
        };
        let unit = block.len();
        let at = usize::try_from(at)
            .ok()
            .and_then(|block| block.checked_mul(unit));
        match at.and_then(|at| Some((at, read.get_mut(at..)?))) {
            Some((at, into)) => {
                let len = into.len().min(unit);
                into[..len].copy_from_slice(&block[..len]);
                let piece = UNIT_BYTES as usize;
                let pieces = at / piece..(at + len) / piece;
                self.root_read |= pieces.fold(0, |bits, n| bits | 1 << n);
            }
            None => self.root_area = None,
        }
    }
}

/// A metadata command: staged while it holds its buffer, outstanding once its submit was accepted.
pub(super) struct Command<'a> {
    pub(super) target: Target,
    pub(super) recorded: Recorded,
    pub(super) buffer: Option<Buffer<'a>>,
    /// `Failed` terminals after which this command's write was staged again, at most `metadata_retries`.
    pub(super) failures: u32,
    stamp: Sample,
    /// The turn whose pattern fills this read's range: 0 until [`Command::reread`] stages the read again.
    turn: u8,
}

impl<'a> Command<'a> {
    pub(super) fn outstanding(&self) -> bool {
        self.buffer.is_none()
    }

    /// `witnessed` primes the read range with the `turn` pattern that `unmoved` checks after completion.
    fn witnessed(mut self) -> Self {
        self.fill();
        self
    }

    fn fill(&mut self) {
        let (len, pattern) = (self.recorded.range.byte_len() as usize, witness(self.turn));
        if let Some(buffer) = &mut self.buffer {
            for piece in buffer.bytes_mut()[..len].chunks_mut(pattern.len()) {
                piece.copy_from_slice(&pattern[..piece.len()]);
            }
        }
    }

    fn reread(&mut self, done: ReadDone<'a>, unit: usize) -> Option<ReadDone<'a>> {
        let read = &done.bytes()[..self.recorded.range.byte_len() as usize];
        let first = self.turn == 0 && unmoved(read, unit, 0);
        let fresh = |turn: &u8| !unmoved(read, unit, *turn);
        let Some(turn) = first.then(|| (1..=u8::MAX).find(fresh)).flatten() else {
            return Some(done);
        };
        self.turn = turn;
        self.buffer = Some(done.into_buffer());
        self.stamp = Sample::NONE;
        self.fill();
        None
    }

    /// `unit` identifies the block at which `range` starts: a prefix unit for prefix I/O or an area block for a piece of a wider root read. A checkpoint-unit run passes its first unit's prefix unit and a `range` over all of its units.
    pub(super) fn unit(target: Target, unit: u64, range: DeviceRange, buffer: Buffer<'a>) -> Self {
        Self {
            target,
            recorded: Recorded {
                block: unit,
                generation: 0,
                range,
            },
            buffer: Some(buffer),
            failures: 0,
            stamp: Sample::NONE,
            turn: 0,
        }
    }

    /// A staged command of `target` over metadata block `block` of `area`, reading or writing `buffer`, recorded under `generation`.
    pub(super) fn staged(
        area: &Area,
        target: Target,
        (block, generation): (u64, u64),
        buffer: Buffer<'a>,
    ) -> Self {
        let Some(range) = area.range(block) else {
            unreachable!("attach admitted only an area whose every block qualifies")
        };
        let recorded = Recorded {
            block,
            generation,
            range,
        };
        Self {
            target,
            recorded,
            buffer: Some(buffer),
            failures: 0,
            stamp: Sample::NONE,
            turn: 0,
        }
    }
}

/// What a metadata command reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// The probe read of root slot `slot`. `charged` marks a probe read that `Volume::submit` charges to the recovery I/O
    /// share.
    Probe { slot: Slot, charged: bool },
    /// A RESET root write.
    Root,
    /// A `Clear` command zeros one run of the delta region.
    Clear,
    /// A `Survey` command reads one run of the delta region before a RESET's first root write.
    Survey,
    /// A warm bootstrap's read of named-slot units or suffix blocks.
    Slot,
    /// The write of the tenure's suffix block of LSN `lsn`.
    Delta(u64),
    /// The write covers units `unit..unit + count` in checkpoint slot `slot`.
    UnitWrite { slot: u32, unit: u32, count: u32 },
    /// The read-back covers units `unit..unit + count` in checkpoint slot `slot`.
    UnitRead { slot: u32, unit: u32, count: u32 },
}

const _: () = assert!(ROOT_AREA as u64 / UNIT_BYTES <= u64::BITS as u64);

pub(super) fn root_area_len(area: &Area, label: Labeled) -> usize {
    match area.block_write() {
        BlockWrite::Atomic if label != Labeled::Shared => ROOT_AREA,
        _ => 0,
    }
}

/// [`Copies::marked`] uses one bit per metadata prefix unit.
pub(super) fn mark_words(area: &Area) -> usize {
    area.layout().metadata_units.div_ceil(64) as usize
}

fn invalid(probe: &Probed) -> bool {
    matches!(probe, Some(Err(Undecodable::Invalid | Undecodable::Blank)))
}

/// The bootstrap uses this count to reserve and budget `Reading` entries for its probes, with a minimum of two entries for the two root slots.
pub(super) fn readings_len(area: &Area) -> usize {
    let unit = area.layout().unit as usize;
    let blocks = match area.block_write() {
        BlockWrite::Atomic => ROOT_AREA.div_ceil(unit),
        BlockWrite::Sealed => 2 * WIDER_READ as usize / unit,
    };
    blocks.max(2)
}

pub(super) fn scan_step(
    pair: &(Probed, Probed),
    candidate: Result<(FormatId, Root), Undecodable>,
) -> Option<MetadataOutcome> {
    match candidate {
        Err(Undecodable::Invalid | Undecodable::Blank) => None,
        Err(whole) => Some(beside(&pair.0, &pair.1, (Slot::B, whole))),
        Ok(_) => Some(MetadataOutcome::FormatMismatch),
    }
}

/// The end of a slot B scan whose candidates ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanEnd {
    /// The confirming read of slot A follows.
    Confirm,
    /// The warm bootstrap ends with this outcome.
    Refused(MetadataOutcome),
    /// The warm bootstrap goes on to its load.
    Rooted,
    /// The cold bootstrap decides the nominal pair.
    Decide,
}

pub(super) fn scan_end(
    pair: &(Probed, Probed),
    label: impl Into<Under>,
    cold_reads: bool,
    warm: bool,
) -> ScanEnd {
    if cold_reads {
        ScanEnd::Confirm
    } else if !warm {
        ScanEnd::Decide
    } else {
        warm_gate_under(&pair.0, &pair.1, label).map_or(ScanEnd::Rooted, ScanEnd::Refused)
    }
}

/// The result a checkpoint-unit command of `target` ends with when it leaves its cell without a device terminal.
pub(super) fn unit_failed(target: Target) -> Option<super::checkpoint::UnitDone> {
    match target {
        Target::UnitWrite { slot, unit, count } | Target::UnitRead { slot, unit, count } => {
            Some(super::checkpoint::UnitDone::Failed { slot, unit, count })
        }
        _ => None,
    }
}

/// The bootstrap's step.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Phase {
    /// Metadata command submission requires the gate to pass.
    Gate {
        step: GateStep,
        pending: Option<CommandToken>,
    },
    /// Reading slot A.
    ProbeA,
    /// Reading slot B, with slot A's probe.
    ProbeB(Probed),
    /// Before writing a RESET or returning `Unformatted` for `pair`, a sealed cold bootstrap checks area block `block` for a longer layout's slot B root. With two invalid nominal slots and a label other than `Labeled::Shared`, a sealed warm bootstrap checks `block` before [`scan_end`] selects the next action.
    Scan {
        pair: (Probed, Probed),
        block: u64,
    },
    /// After both nominal probes return invalid results, `Widen` retains slot B's result `b` while the warm bootstrap reads slot A's later blocks at its recorded unit.
    Widen {
        b: Probed,
    },
    /// Before loading under a committed label, submitting a confirming read, writing a RESET, reporting `Unformatted`, or ending `OtherDevice` or `BlankDevice` under a committed label, the bootstrap rereads each unsettled block in `Copies::readings`. `at` indexes the reading for the next reread; `pair` holds the nominal probes; `found` holds a refusal from the scan of the other root positions.
    Again {
        pair: (Probed, Probed),
        at: usize,
        found: Option<MetadataOutcome>,
    },
    /// A warm bootstrap's root pair showed no volume of another format; the next metadata step begins the read of the
    /// named slot.
    Rooted,
    /// A warm bootstrap reads a named slot, with its state in `Metadata::reading`, then installs the load and commits
    /// readiness, with its state in `Metadata::warm`.
    Warm,
    /// Both slots decode invalid; [`Volume::format`] moves to `Survey`, or to `Reset` on a volume that holds no delta region.
    Unformatted,
    Look {
        block: u64,
    },
    Adopting {
        first: Slot,
        format: FormatId,
        session: u64,
    },
    /// Before its first root write, the bootstrap surveys delta-region bytes `start..end`. `next` identifies the first unread byte; `checks` identifies the survey after clearing.
    Survey {
        start: u64,
        next: u64,
        end: u64,
        checks: bool,
        first: Slot,
        format: FormatId,
        session: u64,
    },
    Clear {
        start: u64,
        next: u64,
        end: u64,
        first: Slot,
        format: FormatId,
        session: u64,
    },
    /// Writing `slot`'s RESET root of `format` under the tenure's session `session`; `first` is the slot the RESET wrote first.
    Reset {
        slot: Slot,
        first: Slot,
        format: FormatId,
        session: u64,
    },
    /// Both RESET roots persisted, or the warm bootstrap committed with no root write.
    Open,
    /// The bootstrap ended without opening; the outcome names why.
    Ended,
}

impl<'a> Metadata<'a> {
    pub(super) fn new(
        area: Area,
        retries: u32,
        cells: usize,
        (label, unit_copy): (Labeled, usize),
    ) -> Self {
        let root_area = root_area_len(&area, label);
        let readings = readings_len(&area);
        let marked = vec![0; mark_words(&area)];
        Self {
            area,
            retries,
            commands: Cells::new(cells),
            staged: 0,
            phase: Phase::Gate {
                step: GateStep::Register,
                pending: None,
            },
            wider: None,
            wide_a: None,
            cold_reads: false,
            cold_owed: false,
            refused: None,
            confirming: false,
            wide_gate: false,
            patterned: None,
            guarded: false,
            looked: None,
            held: None,
            gate_since: 0,
            outcome: MetadataOutcome::Bootstrapping,
            format: None,
            floor: None,
            warm_source: None,
            reading: None,
            warm_layout: None,
            warm: None,
            places: None,
            #[cfg(test)]
            assumed: None,
            #[cfg(test)]
            forwarded: [Forwarded::Unprobed, Forwarded::Unprobed],
            #[cfg(test)]
            returned: [false; 2],
            helpers: None,
            retired: None,
            attempts: 0,
            fenced: None,
            unit: [None, None],
            unit_lacks: [0; UNITS.len()],
            paired: false,
            copies: Box::new(Copies {
                unit_bytes: vec![0; unit_copy].into_boxed_slice(),
                root_area: (root_area > 0).then(|| vec![0; root_area].into_boxed_slice()),
                root_read: 0,
                readings: Vec::with_capacity(readings),
                torn: false,
                marked,
                zeroed: false,
                again: false,
            }),
            long_back: None,
            compared: 0,
            unit_unwound: None,
            unit_owed: false,
            delta: None,
            delta_shut: false,
            delta_retry: (0, 0),
            delta_sampled: Cell::new(None),
            unit_price: None,
        }
    }

    /// Puts `command`, staged with its buffer, into the empty cell `cell` and counts it in `staged`.
    pub(super) fn stage(&mut self, cell: usize, command: Command<'a>) {
        debug_assert!(self.commands[cell].is_none() && command.buffer.is_some());
        self.commands.put(cell, command);
        self.staged += 1;
    }

    #[track_caller]
    pub(super) fn check_staged(&self) {
        let cells = || {
            (self.commands.iter().flatten())
                .filter(|command| command.buffer.is_some())
                .count()
        };
        debug_assert!(
            self.staged as usize == cells(),
            "the staged count is {} and {} cells hold a buffer",
            self.staged,
            cells()
        );
    }

    pub(super) fn is_open(&self) -> bool {
        matches!(self.phase, Phase::Open)
    }

    /// The slots the unit cells claim: one for each checkpoint-unit command they hold, staged or outstanding
    /// (UNIT-BESIDE-JOURNAL).
    pub(super) fn unit_claim(&self) -> u32 {
        // The open tenure's root claims its slot beside the journal as a unit does, since its write can have no end.
        let root = self.is_open() && self.commands[ROOT].is_some();
        self.unit_commands().count() as u32 + u32::from(root)
    }

    pub(super) fn unit_commands(&self) -> impl Iterator<Item = &Command<'a>> {
        let unit = |command: &&Command<'_>| unit_failed(command.target).is_some();
        self.commands[UNITS[0]..=UNITS[1]]
            .iter()
            .flatten()
            .filter(unit)
    }

    /// Whether the bootstrap may still open: it has neither opened nor ended.
    pub(super) fn running(&self) -> bool {
        matches!(
            self.phase,
            Phase::Gate { .. }
                | Phase::ProbeA
                | Phase::ProbeB(_)
                | Phase::Scan { .. }
                | Phase::Widen { .. }
                | Phase::Again { .. }
                | Phase::Rooted
                | Phase::Warm
                | Phase::Unformatted
                | Phase::Survey { .. }
                | Phase::Clear { .. }
                | Phase::Look { .. }
                | Phase::Adopting { .. }
                | Phase::Reset { .. }
        )
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// The volume reports attach-bootstrap progress, bootstrap refusal, or terminal metadata failure ([`MetadataOutcome::MetadataFailed`]).
    pub fn metadata_outcome(&self) -> MetadataOutcome {
        self.metadata.outcome
    }

    /// Formats the volume: draws a fresh format ID from the operating system's entropy, surveys the delta region of the layout the attach bound and RESETs both root slots, slot A first, under the tenure's session.
    ///
    /// `format` accepts a request only in the bootstrap's `Unformatted` phase, after both root slots were read and both decoded invalid. The survey and the RESET writes follow in later ticks.
    ///
    /// CLEAR-BEFORE-RESET: On first format or cold RESET over a valid root, the bootstrap surveys the delta region before the first root write. Clearing protects against replay of an earlier block with the expected shard, session, and LSN.
    ///
    /// # Errors
    ///
    /// Once the attempt is withheld, `format` returns the current outcome and leaves the slots as they are.
    /// Outside the `Unformatted` phase, `format` preserves the slots and returns the current outcome. If the entropy draw fails or returns all zeros, `format` returns `EntropyUnavailable`, sets the outcome to `EntropyUnavailable`, and closes admission.
    /// Labeled volumes format through [`format_under`](Self::format_under). For these volumes, `format` preserves the volume state and returns `Err(self.metadata.outcome)`.
    pub(crate) fn format(&mut self) -> Result<(), MetadataOutcome> {
        self.format_from(os_entropy)
    }

    pub(crate) fn format_id(&self) -> Option<FormatId> {
        self.metadata.format
    }

    pub(crate) fn label(&self) -> Labeled {
        self.authority.label()
    }

    pub(super) fn shared(&self) -> bool {
        #[cfg(test)]
        if PLANT.get() == Some(Plant::LabelUnread) {
            return true;
        }
        self.label() == Labeled::Shared
    }

    /// When admission fails, [`format_from`](Self::format_from) returns `Err(self.metadata.outcome)` before calling
    /// `fill`.
    pub(crate) fn format_admitted(&self) -> bool {
        matches!(self.metadata.phase, Phase::Unformatted) && !self.readiness().stops_metadata()
    }

    fn format_due(&mut self) -> bool {
        !self.observe_loss_between_ticks()
            && self.format_admitted()
            && self.first_format_check().is_none()
    }

    /// `stated` returns the label of `read`'s record when the volume's label differs from `Labeled::Shared` and the record names the volume's tenure by shard, `(g, owner, E)` and active volume. For every other volume and record, `stated` returns `None`.
    ///
    /// LABEL-UNDER-READ: `format_under` stages a RESET only under the pending label that `stated(read)` obtains from the volume's tenure record.
    pub(super) fn stated(&self, read: &Read<ShardRecord>) -> Option<Label> {
        let labeled = self.label() != Labeled::Shared && read.names_tenure(self.tenure());
        read.value().label.filter(|_| labeled)
    }

    /// `format_from` formats `Labeled::Shared` volumes using `fill` as the entropy source for the format ID.
    ///
    /// # Errors
    ///
    /// As [`format`](Self::format). Under a label other than `Labeled::Shared`, `format_from` returns `Err(self.metadata.outcome)` before calling `fill`.
    pub(crate) fn format_from(
        &mut self,
        fill: impl FnOnce(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<(), MetadataOutcome> {
        if !self.shared() || !self.format_due() {
            return Err(self.metadata.outcome);
        }
        let Ok(format) = nonce_from(fill) else {
            self.end(MetadataOutcome::EntropyUnavailable);
            return Err(self.metadata.outcome);
        };
        self.reset_under(FormatId(format));
        Ok(())
    }

    /// `format_under` formats a volume whose label differs from `Labeled::Shared`. The format ID is the ID of the pending label that [`stated`](Self::stated) returns for `read`.
    ///
    /// # Errors
    ///
    /// `format_under` returns `Err(self.metadata.outcome)` before any state change when `stated(read)` returns `None` or a committed label. After that check, `format_under` returns the errors that [`format`](Self::format) returns for a withheld attempt and for a phase other than `Unformatted`.
    pub(crate) fn format_under(&mut self, read: &Read<ShardRecord>) -> Result<(), MetadataOutcome> {
        let pending = self
            .stated(read)
            .filter(|label| label.state == LabelState::Pending);
        match pending {
            Some(Label { id, .. }) if self.format_due() => {
                self.reset_under(id);
                Ok(())
            }
            _ => Err(self.metadata.outcome),
        }
    }

    /// `format_undrawn` handles the caller's failed format ID draw in volume metadata. If `format_due()` returns true, `format_undrawn` sets the outcome to `EntropyUnavailable` and closes admission. It always returns `self.metadata.outcome`.
    pub(crate) fn format_undrawn(&mut self) -> MetadataOutcome {
        if self.format_due() {
            self.end(MetadataOutcome::EntropyUnavailable);
        }
        self.metadata.outcome
    }

    fn reset_under(&mut self, format: FormatId) {
        self.metadata.format = Some(format);
        self.metadata.outcome = MetadataOutcome::Bootstrapping;
        let session = self.authority.session().get();
        self.metadata.phase = self.reset_from(Slot::A, format, session);
    }

    fn reset_from(&mut self, first: Slot, format: FormatId, session: u64) -> Phase {
        let units = self.descriptor.geometry.metadata_units();
        match self.journal_words.delta_region(units) {
            Some(region) => {
                self.metadata.copies.marked.fill(0);
                let start = region.start.saturating_mul(UNIT_BYTES);
                Phase::Survey {
                    start,
                    next: start,
                    end: region.end.saturating_mul(UNIT_BYTES),
                    checks: false,
                    first,
                    format,
                    session,
                }
            }
            None => Phase::Reset {
                slot: first,
                first,
                format,
                session,
            },
        }
    }

    pub(crate) fn zeroed(&self) -> bool {
        self.metadata.copies.zeroed
    }

    /// A pending label from either the shard record or the soak store identifies a pending first format.
    fn format_pending(&self) -> bool {
        matches!(self.authority.label, Labeled::Pending(_))
            || matches!(self.authority.store_label, StoreLabel::Pending(_))
    }

    /// `guard_first_format` skips arming only when `Labeled::Shared`, `StoreLabel::Unstated`, and
    /// `BlockWrite::Sealed` coincide.
    pub(crate) fn guard_first_format(&mut self) {
        let (label, store) = (self.authority.label, self.authority.store_label);
        if !look::armed(label, store, self.metadata.area.block_write()) {
            return;
        }
        self.metadata.guarded = true;
        if self.metadata.looked.is_none() && self.format_admitted() {
            self.metadata.outcome = MetadataOutcome::Bootstrapping;
            self.look_from(None);
        }
    }

    pub(crate) fn looking(&self) -> bool {
        matches!(self.metadata.phase, Phase::Look { .. })
    }

    /// When the guard holds back an admitted first format, `first_format_held` ends it with
    /// `MetadataOutcome::Unformatted`.
    pub(crate) fn first_format_held(&mut self) -> Option<HeldBack> {
        let held = self.first_format_check();
        if held.is_some() && self.format_admitted() {
            self.end(MetadataOutcome::Unformatted);
        }
        held
    }

    pub(crate) fn first_format_check(&self) -> Option<HeldBack> {
        if !self.metadata.guarded {
            return None;
        }
        look::held(self.metadata.patterned, self.metadata.looked)
    }

    pub(crate) fn adoption(&self) -> Option<FormatId> {
        match self.metadata.phase {
            Phase::Adopting { format, .. } => Some(format),
            _ => None,
        }
    }

    pub(crate) fn adopt(&mut self) {
        if let Phase::Adopting {
            first,
            format,
            session,
        } = self.metadata.phase
        {
            self.metadata.phase = self.reset_from(first, format, session);
        }
    }

    fn look_from(&mut self, after: Option<u64>) {
        self.metadata.wider = None;
        match look::next(self.metadata.area.layout().unit, after) {
            Some(block) => self.metadata.phase = Phase::Look { block },
            None => self.looked(Looked::Clear),
        }
    }

    fn looked(&mut self, looked: Looked) {
        self.metadata.looked = Some(looked);
        self.metadata.phase = Phase::Unformatted;
        self.metadata.outcome = MetadataOutcome::Unformatted;
    }

    /// `look_run` groups consecutive place blocks starting at `at` into one read.
    fn look_run(&self, at: u64, usable: u64) -> Option<DeviceRange> {
        let unit = self.metadata.area.layout().unit;
        let buffer = self.arena.report(PoolKind::Maintenance).buffer_len;
        let most = buffer.min(self.table.geometry().max_transfer()) / unit;
        let start = at.checked_mul(u64::from(unit))?;
        let fit = usable.checked_sub(start)? / u64::from(unit);
        let blocks = look::run(unit, at, u64::from(most.max(1))).min(fit);
        let bytes = u32::try_from(blocks).ok()?.checked_mul(unit)?;
        DeviceRange::new(start, bytes).ok().filter(|_| blocks > 0)
    }

    /// Whether the metadata step has a command to stage or submit, a gate to end after authority loss or an overdue `Register` or `Acquire`, a helper terminal to adopt, an open volume's halt to publish, a withdrawn attempt's helpers to cancel, or a suffix block write's parked result or a suffix block due to seal or stage, or, through `deadline_due`, in a tick whose `pick_drained` holds, a running bootstrap's outstanding command that lacks its stamp or passed [`BOOTSTRAP_COMMAND_BOUND_US`]; that check takes one clock sample, raises `sample_floor` to a valid one and hands it to the step it asks for.
    pub(super) fn metadata_ready(&self) -> bool {
        if !self.closed && !self.lost && self.gate_refusal().is_some() {
            return true;
        }
        if self.readiness().stops_metadata() {
            // An open volume stays ready for the one step that marks its shared words `halted`, and a loading one for the step that cancels its helpers.
            return (self.metadata.is_open() && !self.journal_words.halted.load(Ordering::Relaxed))
                || (self.metadata.helpers.as_ref())
                    .is_some_and(super::helpers::Helpers::accepting);
        }
        if self.bootstrap_shut_out() {
            return true;
        }
        let metadata = &self.metadata;
        metadata.check_staged();
        metadata.staged > 0
            || match &metadata.phase {
                Phase::Open => self.delta_wake(),
                Phase::Warm => {
                    metadata.reading.is_some()
                        || (metadata.warm.as_ref()).is_some_and(|warm| warm.pending())
                        || (metadata.helpers.as_ref()).is_some_and(super::helpers::Helpers::busy)
                        || self.deadline_due()
                }
                Phase::ProbeA
                | Phase::ProbeB(_)
                | Phase::Scan { .. }
                | Phase::Widen { .. }
                | Phase::Again { .. }
                | Phase::Look { .. }
                | Phase::Reset { .. } => metadata.commands[ROOT].is_none() || self.deadline_due(),
                &Phase::Survey { next, end, .. } => {
                    (next < end && self.cells_of(Target::Survey) < self.survey_depth())
                        || self.deadline_due()
                }
                &Phase::Clear { next, end, .. } => {
                    (next < end && self.cells_of(Target::Clear) < self.survey_depth())
                        || self.deadline_due()
                }
                Phase::Gate { pending, .. } => pending.is_none() && self.gate_admitted(),
                Phase::Rooted => true,
                Phase::Unformatted | Phase::Adopting { .. } | Phase::Ended => false,
            }
    }

    /// Before the gate, the tick's metadata step either submits the gate's next reservation command or passes a restart's fencing-boundary value. From the gate onward, the step stages the bootstrap's next command. `stage_delta` stages the journal cell's suffix block write, and the unit cells hold the checkpoint-unit commands `stage_unit` staged. The step offers staged cells to `submit` in cell order, root and journal first. Each call submits at most `quota` commands and returns the commands it submitted.
    /// A submit refused `DeviceLost` or `DeviceGone` loses the volume.
    /// A gate whose serving machine lost authority ends `Unfenced(AuthorityLost)`; a gate whose `Register` or `Acquire` is overdue ends `Unfenced(CommandFailed(step))`.
    /// An outstanding bootstrap metadata command expires when, in a tick whose `pick_drained` holds, the deadline check's monotonic clock sample exceeds its stamp by more than [`BOOTSTRAP_COMMAND_BOUND_US`]. On expiry, `metadata_step` polls the table once more and withholds readiness and stops the bootstrap only where that pick ran with room, returned no completion and its driver stated its queue empty; a terminal that pick takes waits in `scratch` for the first later tick or terminals call of the owner with output room. A check in a tick whose `pick_drained` holds, whose sample stands at or above `sample_floor` and that finds no expiry, gives that sample to each outstanding command that has no stamp, so a command's count starts at the first such check behind its accepted submit.
    pub(super) fn metadata_step(&mut self, quota: u32) -> u32 {
        let asked = self.asked.get().value();
        if asked.is_some() {
            self.asked.set(Sample::NONE);
        }
        // The flag holds this call's refusals alone: the submit loop below ends at the first submit the device queue refuses as full.
        self.queue_full = false;
        if self.closed || self.lost || !self.scratch.is_empty() {
            return 0;
        }
        if let Some(refusal) = self.gate_refusal() {
            self.end(MetadataOutcome::Unfenced(refusal));
            return 0;
        }
        if self.readiness().stops_metadata() {
            if self.metadata.is_open() {
                self.journal_words.halted.store(true, Ordering::Relaxed);
                self.fail_unmapped_unit();
            }
            // The attempt adopts nothing more, so its helpers end once the jobs already queued ran; the pool stays with the volume, whose drop joins the threads. A warm attempt's installed entries stay anchored (the `warm` module's ENDED-HOLDS).
            self.cancel_helpers();
            return 0;
        }
        match self.deadline(asked) {
            Deadline::Expired(_) => {
                // The tick samples expiry after its first `pick`. The second `pick` triggers `hold_bootstrap` only when it polls with room, finds zero completions, and the driver reports an empty queue. A terminal completion stays in `scratch` until a later tick or the owner's terminals call applies it with output room.
                let proved = self.pick();
                if self.observe_recorded_loss() {
                    return 0;
                }
                if proved {
                    self.hold_bootstrap();
                }
                return 0;
            }
            Deadline::Unstamped(sample) => {
                for command in self.metadata.commands.commands_mut() {
                    if command.outstanding() && command.stamp.value().is_none() {
                        command.stamp = Sample::of(Some(sample));
                    }
                }
            }
            Deadline::Quiet => {}
        }
        if let Phase::Gate { .. } = self.metadata.phase {
            let gated = if quota == 0 || !self.gate_admitted() {
                0
            } else {
                self.gate_step()
            };
            if !matches!(self.metadata.phase, Phase::ProbeA) {
                return gated;
            }
        }
        if self.bootstrap_shut_out() {
            self.hold_bootstrap();
            return 0;
        }
        if !self.metadata_staging_admitted() {
            return 0;
        }
        if let Phase::Rooted = self.metadata.phase
            && let Some(source) = self.metadata.warm_source.take()
        {
            match source.1.envelope {
                0 => self.refuse_unfit(),
                _ => self.begin_warm(*source),
            }
        }
        #[cfg(test)]
        if let Phase::Rooted = self.metadata.phase
            && let Some(assumed) = self.metadata.assumed.take()
        {
            let Assumed { load, coverage } = *assumed;
            self.stage_warm(load, coverage, Vec::new());
        }
        if self.metadata.running() {
            if let Phase::Warm = self.metadata.phase {
                self.warm_step();
            } else if let Phase::Survey { .. } = self.metadata.phase {
                self.stage_survey(quota);
            } else if let Phase::Clear { .. } = self.metadata.phase {
                self.stage_clear(quota);
            } else if self.metadata.commands[ROOT].is_none()
                && !matches!(self.metadata.phase, Phase::Rooted)
                && !matches!(
                    self.metadata.phase,
                    Phase::Unformatted | Phase::Adopting { .. }
                )
            {
                self.stage();
            }
        } else if let Phase::Open = self.metadata.phase {
            self.stage_delta();
        }
        self.metadata.check_staged();
        if self.metadata.staged == 0 {
            return 0;
        }
        let mut submitted = 0;
        for cell in 0..self.metadata.commands.len() {
            if submitted >= quota || self.queue_full {
                break;
            }
            let staged = self.metadata.commands[cell]
                .as_ref()
                .is_some_and(|command| command.buffer.is_some());
            if staged {
                submitted += self.submit(cell);
            }
        }
        submitted
    }

    fn bootstrap_shut_out(&self) -> bool {
        let metadata = &self.metadata;
        let a = &self.authority;
        metadata.running()
            && (!a.machine.can_renew(a.now) || a.refused > a.bounds.retry_max())
            && metadata.fenced.is_some()
            && !(metadata.commands.iter().flatten()).any(Command::outstanding)
            && !self.metadata_staging_admitted()
    }

    fn deadline_due(&self) -> bool {
        let sample = match self.deadline(None) {
            Deadline::Quiet => return false,
            Deadline::Unstamped(sample) | Deadline::Expired(sample) => sample,
        };
        self.asked.set(Sample::of(Some(sample)));
        true
    }

    fn hold_bootstrap(&mut self) {
        let _ = self.storage.readiness.withhold_loading();
        let outcome = self.metadata.outcome;
        self.stop();
        self.metadata.outcome = outcome;
    }

    /// When bootstrap is running, each `deadline` check classifies outstanding commands against a single monotonic clock sample.
    fn deadline(&self, asked: Option<u64>) -> Deadline {
        let metadata = &self.metadata;
        let mut outstanding = (metadata.commands.iter().flatten())
            .filter(|command| command.outstanding())
            .peekable();
        if !metadata.running() || outstanding.peek().is_none() {
            return Deadline::Quiet;
        }
        let floor = &self.sample_floor;
        let Some(sample) = (asked.filter(|asked| *asked >= floor_of(floor)))
            .or_else(|| sampled(&self.storage.platform, floor))
        else {
            return Deadline::Quiet;
        };
        if !self.pick_drained.get() {
            return Deadline::Quiet;
        }
        let mut unstamped = false;
        for command in outstanding {
            match command.stamp.value() {
                Some(stamp) if overdue(stamp, sample) => return Deadline::Expired(sample),
                Some(_) => {}
                None => unstamped = true,
            }
        }
        if unstamped {
            Deadline::Unstamped(sample)
        } else {
            Deadline::Quiet
        }
    }

    /// `submit` requires `metadata.fenced.is_some()` and `metadata_authorized(kind)`. Warm `Target::Slot` reads bypass the capacity checks. All other commands stay staged while `write_held + outstanding >= write_commands + share`, and all but a checkpoint-unit command while `outstanding - units >= share`. For `Target::Survey` and `Target::Clear` commands with `write_held == 0`, `share` equals `metadata_commands + read_free`; otherwise, `share` equals `metadata_commands`. `outstanding` includes slot reads and checkpoint-unit commands; `units` counts outstanding checkpoint-unit commands. A full table or a full device queue also leaves the command staged. On any other refusal, `submit` reports `UnitDone::Failed` for a checkpoint-unit command, saves a suffix block write's failed result for the next delta stage, or ends metadata processing with `unprobed` for a probe or `MetadataFailed` for a write. After accepting a slot read, `submit` includes that read in the count it passes to `record_warm_reads`.
    fn submit(&mut self, cell: usize) -> u32 {
        use crate::failover::serving::MetadataKind;
        let Some(target) = self.metadata.commands[cell].as_ref().map(|c| c.target) else {
            return 0;
        };
        let kind = match target {
            Target::Delta(_) | Target::UnitWrite { .. } | Target::UnitRead { .. } => {
                MetadataKind::CheckpointUnit
            }
            Target::Probe { .. } | Target::Root | Target::Clear | Target::Survey | Target::Slot => {
                MetadataKind::CheckpointRoot
            }
        };
        if self.metadata.fenced.is_none() || !self.metadata_authorized(kind) {
            return 0;
        }
        let bootstrap = self.metadata.running();
        let metadata = &mut self.metadata;
        let warm_read = target == Target::Slot && metadata.reading.is_some();
        let (outstanding, slot_reads, units) = (metadata.commands.iter().flatten())
            .filter(|command| command.buffer.is_none())
            .fold((0u32, 0u32, 0u32), |(all, slots, units), command| {
                let root = command.target == Target::Delta(super::floor::FLOOR);
                let unit = root || unit_failed(command.target).is_some();
                (
                    all + 1,
                    slots + u32::from(command.target == Target::Slot),
                    units + u32::from(unit),
                )
            });
        let Some(command) = metadata.commands.command_mut(cell) else {
            return 0;
        };
        // RETRY-FIRST: a pending journal retry takes priority over a staged checkpoint-unit command.
        let unit = unit_failed(target).is_some();
        if unit && metadata.delta_retry.1 > 0 && !metadata.delta_shut {
            return 0;
        }
        if unit && metadata.unit_lacks[cell - UNITS[0]] > 0 {
            return 0;
        }
        if !warm_read {
            // SURVEY-DEPTH: a survey read holds a free read place or a metadata place.
            let places = match target {
                Target::Survey | Target::Clear if self.write_held == 0 => self.read_free,
                _ => 0,
            };
            let share = self.storage.metadata_commands.saturating_add(places);
            // UNIT-BESIDE-JOURNAL: Reserved metadata slots remain available to the journal while a checkpoint-unit command is outstanding.
            if !unit && outstanding - units >= share {
                return 0;
            }
            // WRITE-ROOM: a write that took this command's slot while no cell claimed it holds the slot until its terminal.
            // On the `ebs` kind (`ReadShare::Lent`), writes above `write_commands + metadata_commands` hold lent read slots, and this command waits for those writes' terminals too.
            if self.write_held.saturating_add(outstanding)
                >= self.write_commands.saturating_add(share)
            {
                return 0;
            }
        }
        // SHARE-BEFORE-ISSUE: `Volume::submit` charges the recovery I/O share before issuing the command.
        // Checkpoint-unit commands and probe reads marked `charged` charge their byte counts against the recovery I/O
        // share. Slot commands charge their byte counts when `self.recovery_io.charges_load()` returns `true`.
        let price = match target {
            Target::UnitWrite { .. } | Target::UnitRead { .. } => metadata.unit_price,
            _ => None,
        };
        let charged = match target {
            Target::Slot => self.recovery_io.charges_load(),
            Target::UnitWrite { .. } | Target::UnitRead { .. } => true,
            Target::Probe { charged, .. } => charged,
            Target::Root | Target::Clear | Target::Survey | Target::Delta(_) => false,
        }
        .then(|| {
            super::super::recovery::priced(price, u64::from(command.recorded.range.byte_len()))
        });
        let facts = self.table.attach_facts();
        let blocks = facts.map_or(0, |facts| {
            super::super::device::AttachShape::unit_beside(facts.kind, self.journal_run)
        });
        if let Some(bytes) = charged.filter(|_| unit) {
            let room = unit_room(blocks, &self.recovery_io, bytes);
            if !self
                .recovery_io
                .holds(self.recovery.now(), room, IoClass::Bulk)
            {
                return 0;
            }
        }
        // When `recovery_io.admit` denies admission, `Volume::submit` returns 0 and leaves the command staged with its buffer.
        if let Some(bytes) = charged
            && !(self.recovery_io).admit(self.recovery.now(), bytes, IoClass::Bulk)
        {
            return 0;
        }
        let Some(buffer) = command.buffer.take() else {
            return 0;
        };
        metadata.staged -= 1;
        let range = command.recorded.range;
        #[cfg(test)]
        let block = command.recorded.block;
        metadata.unit_unwound = unit.then_some(cell);
        let reads = matches!(
            target,
            Target::Probe { .. } | Target::Survey | Target::Slot | Target::UnitRead { .. }
        );
        let result = if reads {
            let named = (target == Target::Slot).then_some((cell as u32, 0));
            self.table.write_lane(named);
            let result = self.table.submit_read(buffer, range);
            self.table.write_lane(None);
            result
        } else {
            self.table.submit_write(buffer, range)
        };
        metadata.unit_unwound = None;
        match result {
            Ok(token) => {
                map_token(&mut self.tokens, token, Owner::Metadata(cell as u32));
                if !reads {
                    self.pace.sent(range.byte_len());
                }
                if bootstrap {
                    command.stamp = Sample::NONE;
                }
                #[cfg(test)]
                self.record_bound(token, super::attach::Bound::Metadata { block });
                if warm_read {
                    self.recovery.record_warm_reads(slot_reads + 1);
                }
                self.report.metadata_submitted += 1;
                1
            }
            Err(Rejected { buffer, refusal }) => {
                self.report.metadata_refused += 1;
                // A refused submission refunds the bytes this call's `recovery_io.admit` charged; a suffix block write keeps the charge its staging took.
                if let Some(bytes) = charged {
                    self.recovery_io.refund(bytes);
                }
                if busy(refusal) {
                    self.queue_full |= super::tick::queue_full(refusal);
                    command.buffer = Some(buffer);
                    metadata.staged += 1;
                    return 0;
                }
                metadata.commands.clear(cell);
                drop(buffer);
                let failed = unit_failed(target);
                let unit_command = failed.is_some();
                if unit_command {
                    metadata.unit[cell - UNITS[0]] = failed;
                }
                if lost(refusal) {
                    self.lost = true;
                    self.halt_metadata();
                    return 0;
                }
                if unit_command {
                    return 0;
                }
                if let Target::Delta(lsn) = target {
                    self.report.write_errors += 1;
                    // The block stays queued with its payload; the next stage takes it again.
                    metadata.delta_ended(lsn, false);
                    return 0;
                }
                if target == Target::Slot {
                    // A read the device refused for good counts as unread; the reader decides the load.
                    let end = match refusal {
                        Refusal::Closed | Refusal::Stopped => ReadEnd::Stopped,
                        Refusal::Device(refused) => ReadEnd::Refused(Some(refused.reason)),
                        _ => ReadEnd::Refused(None),
                    };
                    self.slot_read(range, super::warm::SlotEnd::Failed(end));
                    return 0;
                }
                if let Target::Probe { slot, .. } = target {
                    self.unprobed(slot);
                    return 0;
                }
                self.end(MetadataOutcome::MetadataFailed);
                0
            }
        }
    }

    /// Staging a bootstrap command requires an available maintenance buffer.
    fn stage(&mut self) {
        let sealed = self.metadata.area.block_write() == BlockWrite::Sealed;
        let (slot, at, written) = match &self.metadata.phase {
            Phase::ProbeA | Phase::Widen { .. } => (Slot::A, Slot::A.block(), None),
            Phase::ProbeB(_) => (Slot::B, Slot::B.block(), None),
            &Phase::Scan { block, .. } | &Phase::Look { block } => (Slot::B, block, None),
            &Phase::Again { at, .. } => {
                let read = self.metadata.copies.readings[at];
                (read.slot, read.block, None)
            }
            &Phase::Reset {
                slot,
                format,
                session,
                ..
            } => (slot, slot.block(), Some((format, session))),
            _ => unreachable!("only a probe or a RESET stages a command of the root cell"),
        };
        // The device's usable capacity bounds each piece because a wider root read can extend beyond the metadata prefix.
        let usable = self.table.geometry().capacity();
        let looks = matches!(self.metadata.phase, Phase::Look { .. });
        let wide = match (&self.metadata.wider, &self.metadata.phase) {
            (Some(wide), _) if written.is_none() => Some(wide.block()),
            (None, Phase::Again { .. }) if sealed => Some(at),
            _ => None,
        };
        let piece = match wide {
            Some(block) => match self.metadata.area.piece(block, usable) {
                Some(range) => Some((block, range)),
                None => return self.unprobed(slot),
            },
            None if looks => match self.look_run(at, usable) {
                Some(range) => Some((at, range)),
                None => return self.look_from(Some(at)),
            },
            None => None,
        };
        let metadata = &mut self.metadata;
        let Ok(mut buffer) = self.arena.acquire(PoolKind::Maintenance) else {
            return;
        };
        let layout = metadata.area.layout();
        let target = if let Some((format, session)) = written {
            let block = &mut buffer.bytes_mut()[..layout.unit as usize];
            encode_in(
                self.crc,
                &metadata.area,
                format,
                &Root::reset(
                    session,
                    self.storage.clock.encode(),
                    self.storage.feed.encode(),
                ),
                slot,
                block,
            );
            Target::Root
        } else {
            let again = match metadata.phase {
                Phase::Again { .. } => sealed || self.authority.label != Labeled::Shared,
                _ => false,
            };
            Target::Probe {
                slot,
                charged: !looks
                    && (piece.is_some()
                        || metadata.cold_reads
                        || again
                        || matches!(metadata.phase, Phase::Scan { .. })),
            }
        };
        let generation = written.map_or(0, |(_, session)| session);
        let command = match piece {
            Some((block, range)) => Command::unit(target, block, range, buffer),
            None => Command::staged(&metadata.area, target, (at, generation), buffer),
        };
        let command = match written {
            Some(_) => command,
            None => command.witnessed(),
        };
        metadata.stage(ROOT, command);
    }

    /// The step may stage a survey read when fewer than `quota.max(1)` reads await submission and fewer than [`survey_depth`](Self::survey_depth) reads hold cells. A zero submit budget allows the step to stage one read for later submission.
    fn stage_survey(&mut self, quota: u32) {
        let transfer = u64::from(self.table.geometry().max_transfer());
        while let Some(cell) = self.free_cell(Target::Survey, quota) {
            let metadata = &mut self.metadata;
            let Phase::Survey { next, end, .. } = &mut metadata.phase else {
                return;
            };
            if *next >= *end {
                return;
            }
            let Ok(buffer) = self.arena.acquire(PoolKind::Maintenance) else {
                return;
            };
            let most = (buffer.capacity() as u64).min(transfer).min(*end - *next);
            let len = u32::try_from(most - most % UNIT_BYTES).ok();
            let Some(range) = len.and_then(|len| metadata.area.span(*next, len)) else {
                drop(buffer);
                return self.end(MetadataOutcome::MetadataFailed);
            };
            let unit = *next / UNIT_BYTES;
            *next = range.end();
            let command = Command::unit(Target::Survey, unit, range, buffer);
            metadata.stage(cell, command.witnessed());
        }
    }

    fn cells_of(&self, target: Target) -> usize {
        let commands = self.metadata.commands.iter().flatten();
        commands.filter(|command| command.target == target).count()
    }

    fn free_cell(&self, target: Target, quota: u32) -> Option<usize> {
        let commands = &self.metadata.commands;
        let staged = |command: &&Command<'_>| command.target == target && command.buffer.is_some();
        let waiting = commands.iter().flatten().filter(staged).count();
        let room = self.cells_of(target) < self.survey_depth() && waiting < (quota as usize).max(1);
        commands.iter().position(Option::is_none).filter(|_| room)
    }

    fn survey_depth(&self) -> usize {
        let buffers = self.arena.config().pool(PoolKind::Maintenance).count;
        let reads = survey_reads(self.read_free, self.storage.metadata_commands, buffers);
        (reads as usize).min(self.metadata.commands.len())
    }

    /// `surveyed` waits until survey reads complete for `start..end`. A first survey that marks no unit starts a second survey of `start..end`. A mark in either survey enters `Phase::Clear`; two surveys with no mark enter `Phase::Reset`. The verification survey ends bootstrap with `MetadataFailed` if any mark remains; otherwise it sets `Copies::zeroed` and calls `hold_bootstrap`.
    fn surveyed(&mut self) {
        let Phase::Survey {
            start,
            next,
            end,
            checks,
            first,
            format,
            session,
        } = self.metadata.phase
        else {
            return;
        };
        if next < end || self.cells_of(Target::Survey) > 0 {
            return;
        }
        let marked = self.metadata.copies.marked.iter().any(|word| *word != 0);
        let again = std::mem::take(&mut self.metadata.copies.again);
        match (marked, checks) {
            (false, false) if !again => {
                self.metadata.copies.again = true;
                self.metadata.phase = Phase::Survey {
                    start,
                    next: start,
                    end,
                    checks,
                    first,
                    format,
                    session,
                };
            }
            (false, false) => {
                self.metadata.phase = Phase::Reset {
                    slot: first,
                    first,
                    format,
                    session,
                };
            }
            (true, false) => {
                self.metadata.phase = Phase::Clear {
                    start,
                    next: start,
                    end,
                    first,
                    format,
                    session,
                };
            }
            (false, true) => {
                self.metadata.copies.zeroed = true;
                self.hold_bootstrap();
            }
            (true, true) => self.end(MetadataOutcome::MetadataFailed),
        }
    }

    fn stage_clear(&mut self, quota: u32) {
        let buffer = self.arena.report(PoolKind::Maintenance).buffer_len;
        let most = u64::from(buffer.min(self.table.geometry().max_transfer())) / UNIT_BYTES;
        while let Some(cell) = self.free_cell(Target::Clear, quota) {
            let metadata = &mut self.metadata;
            let Phase::Clear { next, end, .. } = &mut metadata.phase else {
                return;
            };
            if *next >= *end {
                return;
            }
            let run = metadata.copies.marked_run(*next / UNIT_BYTES, most);
            let range = run.and_then(|(unit, count)| {
                let len = u32::try_from(count.checked_mul(UNIT_BYTES)?).ok()?;
                let range = metadata.area.span(unit.checked_mul(UNIT_BYTES)?, len)?;
                Some((unit, range))
            });
            let Some((unit, range)) = range else {
                return self.end(MetadataOutcome::MetadataFailed);
            };
            let Ok(mut buffer) = self.arena.acquire(PoolKind::Maintenance) else {
                return;
            };
            let left = metadata.copies.marked_run(range.end() / UNIT_BYTES, 1);
            *next = left.map_or(*end, |(unit, _)| unit * UNIT_BYTES);
            buffer.bytes_mut()[..range.byte_len() as usize].fill(0);
            metadata.stage(cell, Command::unit(Target::Clear, unit, range, buffer));
        }
    }

    fn cleared(&mut self) {
        let Phase::Clear {
            start,
            next,
            end,
            first,
            format,
            session,
        } = self.metadata.phase
        else {
            return;
        };
        if next < end || self.cells_of(Target::Clear) > 0 {
            return;
        }
        self.metadata.copies.marked.fill(0);
        self.metadata.phase = Phase::Survey {
            start,
            next: start,
            end,
            checks: true,
            first,
            format,
            session,
        };
    }

    /// Applies the terminal of `cell`'s command: a read's bytes become its slot's probe, a `Written` clear command starts the verification survey once `next == end` and no cell holds a clear command, a persisted root write advances the RESET, a failed clear or root write is staged again within its retries, a checkpoint-unit command ends once, as `Written` or `Read` for a device success while the volume still admits checkpoint-unit commands and as `Failed` for every other terminal, a suffix block write parks whether its terminal was `Written` for the next delta stage, a failed or stopped read ends as unreadable, a stopped write during the bootstrap ends it with no evidence, a stopped write once open clears its cell, and a terminal that arrives after its command was dropped only counts.
    pub(super) fn apply_metadata(&mut self, cell: u32, terminal: Terminal<'a>) {
        if matches!(terminal, Terminal::Read { .. } | Terminal::Written { .. }) {
            self.report.metadata_done += 1;
        } else {
            self.report.metadata_failed += 1;
        }
        let write = super::super::device::Operation::Write;
        if matches!(
            terminal,
            Terminal::Failed { op, .. } | Terminal::Quiesced { op, .. } | Terminal::Abandoned { op, .. }
                if op == write
        ) {
            self.journal_words.stray();
        }
        let warm = self.warm_rooting();
        let cold = !warm || self.metadata.cold_reads;
        let held = warm && self.authority.label != Labeled::Shared;
        let pending = self.format_pending();
        if let Some(command) = (self.metadata.commands).take_if(cell as usize, |command| {
            unit_failed(command.target).is_some()
        }) {
            self.apply_unit(cell as usize - UNITS[0], command.target, terminal);
            return;
        }
        let metadata = &mut self.metadata;
        let cell = cell as usize;
        let Some(command) = metadata.commands.command_mut(cell) else {
            return;
        };
        let (target, recorded) = (command.target, command.recorded);
        let unit = match target {
            Target::Survey => UNIT_BYTES as usize,
            _ => metadata.area.layout().unit as usize,
        };
        let terminal = match terminal {
            Terminal::Read {
                token,
                done,
                status,
            } if matches!(target, Target::Probe { .. } | Target::Survey) => {
                let Some(done) = command.reread(done, unit) else {
                    metadata.staged += 1;
                    return;
                };
                Terminal::Read {
                    token,
                    done,
                    status,
                }
            }
            terminal => terminal,
        };
        let turn = command.turn;
        match (terminal, target) {
            (ended, Target::Delta(lsn)) => {
                // Under the persistence profile a `Written` terminal of the qualified range is the block's
                // persistence.
                let again = match &ended {
                    Terminal::Written { .. } => Again::Persisted,
                    Terminal::Failed {
                        failure: Failure::Device | Failure::Short { .. },
                        ..
                    } => Again::Queued,
                    Terminal::Failed {
                        failure: Failure::Deposed,
                        ..
                    }
                    | Terminal::Quiesced { .. } => Again::Shut,
                    Terminal::Failed {
                        failure: Failure::Unsent,
                        ..
                    } => Again::Unsent,
                    Terminal::Abandoned { .. }
                    | Terminal::Read { .. }
                    | Terminal::Reservation { .. } => Again::Lost,
                };
                metadata.commands.clear(cell);
                drop(ended);
                metadata.delta_ended(lsn, again == Again::Persisted);
                metadata.delta_shut |= matches!(again, Again::Shut | Again::Unsent | Again::Lost);
                if again == Again::Lost {
                    self.lost = true;
                    self.halt_metadata();
                }
                if again == Again::Unsent {
                    self.report.write_errors += 1;
                    self.end(MetadataOutcome::MetadataFailed);
                }
            }
            (Terminal::Read { done, .. }, Target::Probe { slot, .. })
                if unmoved(
                    &done.bytes()[..recorded.range.byte_len() as usize],
                    unit,
                    turn,
                ) =>
            {
                metadata.commands.clear(cell);
                drop(done);
                self.unprobed(slot);
            }
            (Terminal::Read { done, .. }, Target::Probe { .. })
                if matches!(metadata.phase, Phase::Look { .. }) =>
            {
                let unit = metadata.area.layout().unit as usize;
                let read = &done.bytes()[..recorded.range.byte_len() as usize];
                let blocks = read.chunks_exact(unit).zip(recorded.block..);
                let (mut found, mut last) = (false, recorded.block);
                for (bytes, block) in blocks {
                    found |= look::matched(block, bytes);
                    last = block;
                }
                metadata.commands.clear(cell);
                drop(done);
                match found {
                    true => self.looked(Looked::Signature),
                    false => self.look_from(Some(last)),
                }
            }
            (Terminal::Read { done, .. }, Target::Probe { .. }) if metadata.confirming => {
                metadata.commands.clear(cell);
                drop(done);
                self.confirmed();
            }
            (Terminal::Read { done, .. }, Target::Probe { .. })
                if matches!(metadata.phase, Phase::Again { .. }) =>
            {
                let block = &done.bytes()[..metadata.area.layout().unit as usize];
                let agrees =
                    metadata
                        .copies
                        .read(recorded.block, Slot::B, self.crc.checksum(block));
                metadata.commands.clear(cell);
                self.read_again(agrees);
            }
            (Terminal::Read { done, .. }, Target::Probe { slot, .. }) => {
                #[cfg(test)]
                if recorded.block == slot.block()
                    && metadata.forwarded[slot.block() as usize] == Forwarded::Unprobed
                {
                    metadata.returned[slot.block() as usize] = true;
                }
                let block = &done.bytes()[..metadata.area.layout().unit as usize];
                if !(metadata.copies).read(recorded.block, slot, self.crc.checksum(block)) {
                    metadata.commands.clear(cell);
                    return self.unprobed(slot);
                }
                if recorded.block == slot.block() && metadata.patterned.is_none() {
                    // A RESET writes slot A first, so a torn landing of the pending format lies in slot A.
                    let torn = pending && slot == Slot::A;
                    metadata.patterned = patterned(block, metadata.area.block_write(), torn)
                        .map(|(block, pattern)| (slot, block, pattern));
                }
                metadata.copies.keep(command.recorded.block, block);
                let nominal = metadata.wider.is_none();
                let step = match metadata.wider.take() {
                    Some(wide) => {
                        let begun = wide.unit().is_some();
                        let step = wide.feed(self.crc, &metadata.area, block);
                        let failed = matches!(step, Probe::Decoded(Err(Undecodable::Invalid)));
                        metadata.copies.torn |=
                            begun && failed && matches!(metadata.phase, Phase::Scan { .. });
                        step
                    }
                    None => match probe(self.crc, &metadata.area, block, slot, true) {
                        // The warm gate judges slot A on the one block this read holds.
                        Probe::Read(wide) if !cold => {
                            metadata.wide_gate = true;
                            if held && matches!(metadata.phase, Phase::ProbeA) {
                                let unit = wide.unit().map_or(0, u64::from);
                                let slot_b = unit / u64::from(metadata.area.layout().unit);
                                metadata.held = Some((slot_b, Probe::Read(wide)));
                            }
                            probe(self.crc, &metadata.area, block, slot, false)
                        }
                        step => step,
                    },
                };
                // Slot B's nominal block can supply the second block of a longer slot A root, so the held slot A probe consumes it when both nominal probes report invalid.
                if nominal
                    && slot == Slot::B
                    && matches!(
                        step,
                        Probe::Decoded(Err(Undecodable::Invalid | Undecodable::Blank))
                    )
                    && matches!(&metadata.phase, Phase::ProbeB(a) if invalid(a))
                    && let Some((slot_b, Probe::Read(wide))) = metadata.held.take()
                {
                    let fed = wide.feed(self.crc, &metadata.area, block);
                    metadata.held = Some((slot_b, fed));
                }
                if let (Probe::Read(wide), Slot::A, None) = (&step, slot, metadata.wide_a) {
                    let unit = wide.unit().map_or(0, u64::from);
                    metadata.wide_a = Some(unit / u64::from(metadata.area.layout().unit));
                }
                metadata.commands.clear(cell);
                if recorded.block == slot.block() && matches!(step, Probe::Decoded(Ok(_))) {
                    metadata.copies.settle(recorded.block);
                }
                match step {
                    Probe::Read(wide) => metadata.wider = Some(wide),
                    Probe::Decoded(decoded) if matches!(metadata.phase, Phase::Scan { .. }) => {
                        self.scanned(decoded)
                    }
                    Probe::Decoded(decoded) => self.probed(slot, Some(decoded)),
                }
            }
            (Terminal::Read { done, .. }, Target::Slot) => {
                metadata.commands.clear(cell);
                self.slot_read(recorded.range, super::warm::SlotEnd::Read(done));
            }
            (ended, Target::Slot) => {
                metadata.commands.clear(cell);
                let unreadable = matches!(
                    &ended,
                    Terminal::Failed { failure: Failure::Device, status, .. }
                        if status.unrecovered_read()
                );
                // The load's report names this end for the lowest unit or block the read left unread.
                let read = match &ended {
                    Terminal::Failed {
                        failure: Failure::Short { transferred },
                        ..
                    } => ReadEnd::Short {
                        transferred: *transferred,
                    },
                    Terminal::Failed { status, .. } => ReadEnd::Status(*status),
                    _ => ReadEnd::Stopped,
                };
                drop(ended);
                self.report.metadata_unreadable += u64::from(unreadable);
                let end = match unreadable {
                    true => super::warm::SlotEnd::Unreadable(read),
                    false => super::warm::SlotEnd::Failed(read),
                };
                self.slot_read(recorded.range, end);
            }
            (written @ Terminal::Written { .. }, Target::Clear) => {
                metadata.commands.clear(cell);
                drop(written);
                self.cleared();
            }
            (Terminal::Read { done, .. }, Target::Survey) => {
                let read = &done.bytes()[..recorded.range.byte_len() as usize];
                let (shard, own) = (
                    self.authority.session().shard(),
                    self.authority.session().get(),
                );
                let (units, _) = read.as_chunks::<{ UNIT_BYTES as usize }>();
                let mut marks = false;
                for (unit, bytes) in (recorded.block..).zip(units) {
                    if super::super::recovery::delta::claims(bytes, shard, own)
                        || unmoved(bytes, UNIT_BYTES as usize, turn)
                    {
                        metadata.copies.mark(unit);
                        marks = true;
                    }
                }
                // The first survey marked no unit, so a second-survey read that marks one counts as a read error.
                if marks && metadata.copies.again {
                    self.report.read_errors += 1;
                }
                metadata.commands.clear(cell);
                drop(done);
                self.surveyed();
            }
            (Terminal::Failed { buffer, .. }, Target::Survey) => {
                let units = u64::from(recorded.range.byte_len()) / UNIT_BYTES;
                for unit in recorded.block..recorded.block + units {
                    metadata.copies.mark(unit);
                }
                metadata.commands.clear(cell);
                drop(buffer);
                self.surveyed();
            }
            (terminal @ Terminal::Written { .. }, _) => {
                let persisted = Persisted::of(&terminal, &recorded, &metadata.area);
                metadata.commands.clear(cell);
                drop(terminal);
                if let Some(persisted) = persisted {
                    self.persisted(persisted);
                }
            }
            (Terminal::Failed { buffer, .. }, Target::Root | Target::Clear) => {
                // The count rises only while it is below `retries`, so it stays within `u32`, and a `Failed`
                // terminal that finds it equal to `retries` is failure number `retries + 1` of this write.
                if command.failures < metadata.retries
                    && metadata.outcome != MetadataOutcome::MetadataFailed
                {
                    command.failures += 1;
                    command.buffer = Some(buffer);
                    command.stamp = Sample::NONE;
                    metadata.staged += 1;
                } else {
                    metadata.commands.clear(cell);
                    drop(buffer);
                    self.end(MetadataOutcome::MetadataFailed);
                }
            }
            (ended, _) => {
                metadata.commands.clear(cell);
                drop(ended);
                if let Target::Probe { slot, .. } = target {
                    self.unprobed(slot);
                } else if self.metadata.running() {
                    self.stop();
                }
            }
        }
    }

    /// `apply_metadata` removes the checkpoint-unit command from its cell before calling `apply_unit`.
    /// `apply_unit` records `Failed` before calling `observe_driver_loss`, so the result remains `Failed` if the call unwinds.
    fn apply_unit(&mut self, at: usize, target: Target, terminal: Terminal<'a>) {
        use super::checkpoint::UnitDone;
        self.metadata.unit[at] = unit_failed(target);
        let admits = matches!(terminal, Terminal::Read { .. } | Terminal::Written { .. })
            && !self.observe_driver_loss()
            && !self.closed
            && !self.readiness().stops_metadata()
            && self.metadata.is_open()
            && self.metadata_admitted(
                crate::failover::serving::MetadataKind::CheckpointUnit,
                self.authority.now,
            );
        match (terminal, target) {
            (Terminal::Written { .. }, Target::UnitWrite { slot, unit, count }) if admits => {
                self.metadata.unit[at] = Some(UnitDone::Written { slot, unit, count });
            }
            (Terminal::Read { done, .. }, Target::UnitRead { slot, unit, count }) if admits => {
                let len = count as usize * super::super::recovery::checkpoint::UNIT_LEN;
                self.metadata.compared = 0;
                self.metadata.long_back = match self.metadata.copies.unit_bytes.get_mut(..len) {
                    Some(copy) => {
                        copy.copy_from_slice(&done.bytes()[..len]);
                        None
                    }
                    None => Some(done),
                };
                self.metadata.unit[at] = Some(UnitDone::Read { slot, unit, count });
            }
            (ended, _) => drop(ended),
        }
    }

    /// When `metadata.cold_reads` is set, an unread root counts as `false` even during `Phase::Scan`. Otherwise, outside `Phase::Scan`, the warm gate treats an unread root as showing no format when `metadata.wider` is `None`.
    fn unprobed(&mut self, slot: Slot) {
        if matches!(self.metadata.phase, Phase::Look { .. }) {
            return self.looked(Looked::Unread);
        }
        let scan = matches!(
            self.metadata.phase,
            Phase::Scan { .. } | Phase::Again { .. }
        );
        if self.metadata.cold_reads {
            self.rooted(false);
        } else if self.warm_rooting() && !scan && self.metadata.wider.is_none() {
            self.probed(slot, None);
        } else {
            self.end(MetadataOutcome::SlotUnreadable { slot });
        }
    }

    /// Whether the root probes belong to a warm bootstrap: the attach carried a warm source, or a test assumed a load,
    /// and the read of the named slot has not begun.
    fn warm_rooting(&self) -> bool {
        #[cfg(test)]
        if self.metadata.assumed.is_some() {
            return true;
        }
        self.metadata.warm_source.is_some()
    }

    /// After probing slot A, the bootstrap probes slot B. A warm bootstrap then uses `warm_gate_under` in `recovery::root` to decide the pair; on a sealed area under a label other than `Labeled::Shared`, two invalid nominal slots first enter `Phase::Widen` for a held longer slot A read, or `Phase::Scan` with the gate's outcome. A pair that `warm_gate_under` refuses `OtherDevice` under a committed label enters `Phase::Scan` as well, and so does a pair that `decide_under` refuses `OtherDevice` there on a cold bootstrap. A sealed cold bootstrap enters `Phase::Scan` before writing a RESET or returning `Unformatted`.
    fn probed(&mut self, slot: Slot, probed: Probed) {
        debug_assert!(
            !matches!(self.metadata.phase, Phase::Scan { .. }),
            "a probe of the slot B scan goes to `scanned` or `unprobed`"
        );
        #[cfg(test)]
        let probed = self.forward(slot, probed);
        match (&self.metadata.phase, slot) {
            (Phase::ProbeA, Slot::A) => {
                if let Some(block) = self.metadata.wide_a
                    && !invalid(&probed)
                {
                    self.metadata.wider = Some(Wide::candidate(block));
                }
                self.metadata.phase = Phase::ProbeB(probed);
                return;
            }
            (Phase::ProbeB(_), Slot::B) => {}
            (Phase::Widen { .. }, Slot::A) => return self.widened(probed),
            _ => return,
        }
        let Phase::ProbeB(a) = std::mem::replace(&mut self.metadata.phase, Phase::Ended) else {
            unreachable!("slot B's probe follows slot A's")
        };
        let label = self.authority.label;
        let session = self.authority.session();
        let decision = decide_under(&a, &probed, session, (label, self.authority.head));
        let writes = !matches!(decision, Decision::Refused(_));
        let refused_other = |outcome: Option<MetadataOutcome>| {
            matches!(label, Labeled::Committed(_)) && outcome == Some(MetadataOutcome::OtherDevice)
        };
        let sealed = self.metadata.area.block_write() == BlockWrite::Sealed;
        #[cfg(test)]
        let skips = !sealed && PLANT.with(std::cell::Cell::get) == Some(Plant::SkipsOtherRoots);
        #[cfg(not(test))]
        let skips = false;
        let checks = label != Labeled::Shared && !skips;
        if self.warm_rooting() && !self.metadata.cold_reads {
            let gated = warm_gate_under(&a, &probed, (label, self.authority.head));
            if checks && (refused_other(gated) || invalid(&a) && invalid(&probed)) {
                if let Some((slot_b, read)) = self.metadata.held.take() {
                    self.metadata.wide_a = Some(slot_b);
                    self.metadata.phase = Phase::Widen { b: probed };
                    return match read {
                        Probe::Read(wide) => self.metadata.wider = Some(wide),
                        Probe::Decoded(a) => self.probed(Slot::A, Some(a)),
                    };
                }
                return self.scan((a, probed), Slot::B.block());
            }
            match gated {
                Some(outcome) => self.end(outcome),
                None => {
                    self.metadata.format = warm_format(&a, &probed, label);
                    self.metadata.floor = self.floor_over(&a, &probed);
                    // A cold probe reads slot A at its recorded length, so the cold pair decides the stored answer.
                    let wider = self.metadata.wide_gate && probed.is_some();
                    // Behind a slot that showed no root a former owner's write can still land, so a refusal asks again.
                    let settled = self.metadata.copies.unsettled(0).is_none();
                    self.metadata.cold_owed = sealed && wider || writes && (sealed || !settled);
                    // READ-TWICE (the `floor` module): a slot that showed no root is read again.
                    match checks && !sealed {
                        true => self.scan((a, probed), Slot::B.block()),
                        false => self.again((a, probed), 0, None),
                    }
                }
            }
            return;
        }
        if self.metadata.cold_reads {
            return match (writes, sealed) {
                (true, true) => self.scan((a, probed), Slot::B.block()),
                (true, false) => self.again((a, probed), 0, None),
                (false, _) => self.rooted(false),
            };
        }
        let cold_writes = writes || !matches!(decide(&a, &probed, session), Decision::Refused(_));
        let other = matches!(decision, Decision::Refused(outcome) if refused_other(Some(outcome)));
        if cold_writes || checks && other {
            return match sealed || checks {
                true => self.scan((a, probed), Slot::B.block()),
                false => self.again((a, probed), 0, None),
            };
        }
        self.decided(&a, &probed);
    }

    #[cfg(test)]
    fn forward(&mut self, slot: Slot, probed: Probed) -> Probed {
        let warm = self.warm_rooting();
        let seen = &mut self.metadata.forwarded[slot.block() as usize];
        let first = *seen == Forwarded::Unprobed;
        let replaced = first && warm && invalid(&probed);
        let probed = match PLANT.with(std::cell::Cell::get) {
            Some(Plant::InvalidAsUnread) if replaced => None,
            Some(Plant::InvalidAsOtherLayout) if replaced => Some(Err(Undecodable::ForeignLayout)),
            _ => probed,
        };
        *seen = if first {
            Forwarded::Once(probed.clone())
        } else {
            Forwarded::Repeated
        };
        probed
    }

    /// The record of the verdicts [`probed`](Self::probed) took for `slot` over this attach.
    #[cfg(test)]
    pub(crate) fn forwarded(&self, slot: Slot) -> &Forwarded {
        &self.metadata.forwarded[slot.block() as usize]
    }

    /// Whether a probe read of `slot`'s nominal block ended with a `Read` terminal ahead of the slot's first
    /// forwarded verdict. The record is made where the terminal is applied, before its bytes are decoded, so it is
    /// independent of the verdict [`probed`](Self::probed) then takes.
    #[cfg(test)]
    pub(crate) fn root_returned(&self, slot: Slot) -> bool {
        self.metadata.returned[slot.block() as usize]
    }

    /// `cold_root` records the cold attach's decision, which can be false even when the warm root gate passes.
    fn rooted(&mut self, cold_root: bool) {
        self.metadata.cold_reads = false;
        self.metadata.wide_gate = false;
        self.metadata.wider = None;
        self.metadata.wide_a = None;
        self.metadata.held = None;
        self.metadata.confirming = false;
        let Some(refusal) = self.metadata.refused.take() else {
            self.recovery.warm_rooted(cold_root);
            self.metadata.phase = Phase::Rooted;
            return;
        };
        if !self.storage.readiness.withhold_loading() {
            return self.stop();
        }
        self.recovery.warm_rooted(cold_root);
        self.end(MetadataOutcome::Unloadable(refusal));
    }

    fn confirm(&mut self) {
        self.metadata.confirming = true;
        self.metadata.phase = Phase::ProbeA;
    }

    fn confirmed(&mut self) {
        use crate::failover::serving::MetadataKind;
        let admitted = self.metadata_authorized(MetadataKind::CheckpointRoot);
        if self.observe_driver_loss() {
            return;
        }
        if admitted {
            self.rooted(true);
        } else {
            self.hold_bootstrap();
        }
    }

    pub(super) fn await_cold_root(&mut self, refusal: LoadRefusal) {
        self.shed();
        self.metadata.cold_owed = false;
        self.metadata.refused = Some(refusal);
        self.metadata.cold_reads = true;
        self.metadata.phase = Phase::ProbeA;
    }

    pub(super) fn cold_root_owed(&self) -> bool {
        self.metadata.cold_owed && self.recovery.warm_droppable()
    }

    fn scan(&mut self, pair: (Probed, Probed), after: u64) {
        let other = match self.metadata.area.block_write() {
            BlockWrite::Atomic => self.other_root(&pair, after),
            BlockWrite::Sealed => None,
        };
        let torn = self.metadata.wide_a.filter(|_| invalid(&pair.0));
        let next = candidates(&self.metadata.area, torn).find(|&block| block > after);
        let ends = next.is_none() && matches!(other, None | Some(MetadataOutcome::OtherDevice));
        if ends && self.damaged_elsewhere(&pair) {
            return self.end(MetadataOutcome::SlotUnreadable { slot: Slot::B });
        }
        if let Some(outcome) = other {
            return self.again(pair, 0, Some(outcome));
        }
        if let Some(block) = next {
            if self.metadata.area.block_write() == BlockWrite::Sealed {
                self.metadata.wider = Some(Wide::candidate(block));
            }
            self.metadata.phase = Phase::Scan { pair, block };
            return;
        }
        self.again(pair, 0, None);
    }

    /// Under a committed label, `OtherDevice` and `BlankDevice` remain provisional until the unsettled readings agree on reread. A wrong-block read can make the labeled device appear blank or look like another device.
    fn again(&mut self, pair: (Probed, Probed), from: usize, found: Option<MetadataOutcome>) {
        let label = self.authority.label;
        let end = match found {
            Some(outcome) => ScanEnd::Refused(outcome),
            None => scan_end(
                &pair,
                (label, self.authority.head),
                self.metadata.cold_reads,
                self.warm_rooting(),
            ),
        };
        let refusal = match end {
            ScanEnd::Refused(outcome) => Some(outcome),
            ScanEnd::Decide => {
                match decide_under(
                    &pair.0,
                    &pair.1,
                    self.authority.session(),
                    (label, self.authority.head),
                ) {
                    Decision::Refused(outcome) => Some(outcome),
                    Decision::Reset { .. } | Decision::Unformatted => None,
                }
            }
            ScanEnd::Confirm | ScanEnd::Rooted => None,
        };
        let absent = matches!(label, Labeled::Committed(_))
            && matches!(
                refusal,
                Some(MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice)
            );
        if (refusal.is_none() || absent)
            && let Some(at) = self.metadata.copies.unsettled(from)
        {
            self.metadata.phase = Phase::Again { pair, at, found };
            return;
        }
        match end {
            ScanEnd::Confirm => self.confirm(),
            ScanEnd::Refused(outcome) => self.end(outcome),
            ScanEnd::Rooted => {
                if let Some(outcome) = self.record_behind(&pair.0, &pair.1) {
                    return self.end(outcome);
                }
                let writes = !matches!(
                    decide_under(
                        &pair.0,
                        &pair.1,
                        self.authority.session(),
                        (label, self.authority.head)
                    ),
                    Decision::Refused(_)
                );
                let sealed = self.metadata.area.block_write() == BlockWrite::Sealed;
                self.rooted(!sealed && writes)
            }
            ScanEnd::Decide => self.decided(&pair.0, &pair.1),
        }
    }

    fn damaged_elsewhere(&self, pair: &(Probed, Probed)) -> bool {
        let Labeled::Committed(id) = self.authority.label else {
            return false;
        };
        let lost = matches!(
            unowned(&pair.0, &pair.1, id),
            MetadataOutcome::BlankDevice | MetadataOutcome::OtherDevice
        );
        let copies = &self.metadata.copies;
        lost && match copies.root_area.as_deref() {
            Some(read) => damaged(self.crc, &self.metadata.area, read, id),
            None => copies.torn,
        }
    }

    fn other_root(&self, pair: &(Probed, Probed), after: u64) -> Option<MetadataOutcome> {
        let unit = self.metadata.area.layout().unit as usize;
        let Some(read) = self.metadata.copies.root_area.as_deref() else {
            return Some(MetadataOutcome::SlotUnreadable { slot: Slot::B });
        };
        let last = usize::try_from(after).unwrap_or(usize::MAX);
        let to = last.saturating_add(1).saturating_mul(unit).min(read.len());
        let label = self.authority.label;
        let committed = match label {
            Labeled::Committed(id) => Some(id),
            Labeled::Shared | Labeled::Unlabeled | Labeled::Pending(_) => None,
        };
        let ends = candidates(&self.metadata.area, None).all(|block| block <= after);
        let from = match after == Slot::B.block() || (committed.is_some() && ends) {
            true => 0,
            false => last.saturating_mul(unit).min(to),
        };
        let own = match label {
            Labeled::Pending(id) | Labeled::Committed(id) => Some(id),
            Labeled::Shared | Labeled::Unlabeled => None,
        };
        let framed = [&pair.0, &pair.1].map(|probed| {
            matches!(
                probed,
                Some(Err(Undecodable::ForeignLayout
                    | Undecodable::Foreign { .. }
                    | Undecodable::Unsupported { .. }))
            )
        });
        let read = (&read[..to], self.metadata.copies.root_read);
        match elsewhere(self.crc, &self.metadata.area, read, from, framed, label) {
            Elsewhere::Clear => None,
            Elsewhere::Found(_, Ok(format)) if Some(format) == own => {
                Some(MetadataOutcome::FormatMismatch)
            }
            Elsewhere::Found(_, Ok(_)) => match committed.map(|id| unowned(&pair.0, &pair.1, id)) {
                None => Some(MetadataOutcome::OtherDevice),
                Some(MetadataOutcome::BlankDevice | MetadataOutcome::OtherDevice) => {
                    ends.then_some(MetadataOutcome::OtherDevice)
                }
                refusal => refusal,
            },
            Elsewhere::Found(slot, Err(whole)) => Some(beside(&pair.0, &pair.1, (slot, whole))),
            Elsewhere::Unread => Some(MetadataOutcome::SlotUnreadable {
                slot: if pair.0.is_none() { Slot::A } else { Slot::B },
            }),
        }
    }

    /// A slot B candidate that yields an outcome from `scan_step` takes precedence over the pending decision for the nominal pair.
    fn scanned(&mut self, candidate: Result<(FormatId, Root), Undecodable>) {
        let Phase::Scan { pair, block } = std::mem::replace(&mut self.metadata.phase, Phase::Ended)
        else {
            unreachable!("a candidate's probe follows the scan's start")
        };
        let step = match self.metadata.area.block_write() {
            BlockWrite::Atomic => None,
            BlockWrite::Sealed => scan_step(&pair, candidate),
        };
        match step {
            None => self.scan(pair, block),
            Some(_) if self.metadata.cold_reads => self.rooted(false),
            Some(outcome) => self.end(outcome),
        }
    }

    fn widened(&mut self, a: Probed) {
        let Phase::Widen { b } = std::mem::replace(&mut self.metadata.phase, Phase::Ended) else {
            unreachable!("a wider slot A read follows the nominal probes")
        };
        match (invalid(&a), self.metadata.wide_a) {
            (false, Some(block)) => {
                self.metadata.wider = Some(Wide::candidate(block));
                self.metadata.phase = Phase::ProbeB(a);
            }
            _ => self.scan((a, b), Slot::B.block()),
        }
    }

    fn decided(&mut self, a: &Probed, b: &Probed) {
        let (session, kept) = (self.authority.session(), self.authority.store_label);
        let decided = decide_under(a, b, session, (self.authority.label, self.authority.head));
        match decide_kept(decided, (a, b), session, kept) {
            Decision::Reset {
                format,
                session,
                first,
            } => {
                #[cfg(test)]
                let session = match PLANT.with(std::cell::Cell::get) {
                    Some(Plant::GenerationReuse) => {
                        let highest = |probe: &Probed| {
                            probe
                                .as_ref()
                                .and_then(|p| p.as_ref().ok())
                                .map(|(_, root)| root.generation)
                        };
                        highest(a).max(highest(b)).unwrap_or(session)
                    }
                    _ => session,
                };
                // The RESET writes first to the slot without the highest valid root, or to A when both hold the same root.
                self.metadata.format = Some(format);
                self.metadata.phase = match kept {
                    StoreLabel::Unrecorded => Phase::Adopting {
                        first,
                        format,
                        session,
                    },
                    _ => self.reset_from(first, format, session),
                };
            }
            Decision::Unformatted if self.metadata.guarded => self.look_from(None),
            Decision::Unformatted => {
                self.metadata.phase = Phase::Unformatted;
                self.metadata.outcome = MetadataOutcome::Unformatted;
            }
            Decision::Refused(outcome) => self.end(outcome),
        }
    }

    fn read_again(&mut self, agrees: bool) {
        let Phase::Again { pair, at, found } =
            std::mem::replace(&mut self.metadata.phase, Phase::Ended)
        else {
            unreachable!("a second read follows the scan's end")
        };
        if agrees {
            return self.again(pair, at + 1, found);
        }
        let slot = self.metadata.copies.readings[at].slot;
        self.metadata.phase = Phase::Again { pair, at, found };
        self.unprobed(slot);
    }

    /// `persisted` handles completion of a RESET root write: the first stages the second, and the second opens payload writes under the tenure's session. Outside the RESET a persisted write changes nothing.
    fn persisted(&mut self, persisted: Persisted) {
        let Phase::Reset {
            slot,
            first,
            session,
            ..
        } = &mut self.metadata.phase
        else {
            return;
        };
        let recorded = persisted.recorded();
        debug_assert_eq!(
            (recorded.block, recorded.generation),
            (slot.block(), *session)
        );
        if slot != first {
            let session = *session;
            self.open(session);
            assert_ne!(
                self.storage.readiness.state(),
                State::Live,
                "a RESET replaces the membership ahead of serving"
            );
            let pool = self.storage.pool();
            pool.replaced();
            if let Ok(access) = pool.try_lock_quiet() {
                pool.list_places();
                access.release();
            }
            let _ = self.storage.readiness.apply(Event::LoadComplete);
            return;
        }
        *slot = first.other();
    }

    /// Returns true on an open volume exactly when `ROOT`, `JOURNAL` and the `UNITS` cells are empty, and in every other
    /// volume state.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn journal_settled(&self) -> bool {
        let empty = |cell: usize| self.metadata.commands[cell].is_none();
        !self.metadata.is_open() || [ROOT, JOURNAL].into_iter().chain(UNITS).all(empty)
    }

    /// Stops a running bootstrap, or marks an open volume's shared words `halted` and fails its staged or unwound checkpoint-unit command.
    #[cold]
    pub(super) fn halt_metadata(&mut self) {
        // A lost volume can serve nothing more, so its loss withdraws recovered service and fill admission.
        if self.lost {
            let _ = self.storage.readiness.apply(Event::Withdraw);
            self.recovery.warm_rooted(false);
        }
        if self.metadata.running() {
            self.stop();
        } else if self.metadata.is_open() {
            self.journal_words.halted.store(true, Ordering::Relaxed);
            self.fail_unmapped_unit();
        }
    }

    /// `open` opens payload writes under `session` once both bootstrap roots of it persisted, or once the warm bootstrap committed allocation readiness with no root write.
    pub(super) fn open(&mut self, session: u64) {
        self.session = session;
        self.metadata.phase = Phase::Open;
        self.metadata.outcome = MetadataOutcome::Open;
    }

    /// `Volume::stop` ends an interrupted bootstrap and closes storage admission. Outside an atomic area scan, the outcome remains `Bootstrapping` or `Unformatted` because a lost or stopped command may have persisted. During the scan, a stop leaves the read position unverified, so the scan reports `SlotUnreadable` at slot B. `hold_bootstrap` writes back the outcome it read ahead of the stop.
    pub(super) fn stop(&mut self) {
        self.cancel_helpers();
        if matches!(self.metadata.phase, Phase::Scan { .. })
            && self.metadata.area.block_write() == BlockWrite::Atomic
        {
            self.metadata.outcome = MetadataOutcome::SlotUnreadable { slot: Slot::B };
        }
        // The stop drops the commands the device still holds; the terminals that drain afterward belong to the teardown, and a later stop finds the cells empty.
        for cell in 0..self.metadata.commands.len() {
            let dropped = self.metadata.commands.take_if(cell, |_| true);
            if let Some(failed) = dropped.and_then(|command| unit_failed(command.target)) {
                self.metadata.unit[cell - UNITS[0]] = Some(failed);
            }
        }
        self.metadata.staged = 0;
        self.metadata.phase = Phase::Ended;
        self.storage.close();
    }

    /// `cancel_helpers` cancels an accepting pool once; a pool already cancelled changes nothing.
    pub(super) fn cancel_helpers(&mut self) {
        if let Some(helpers) = self.metadata.helpers.as_mut() {
            helpers.cancel();
        }
        if let Some(reading) = self.metadata.reading.as_mut() {
            reading.landed.clear();
        }
    }

    /// An open volume stays open for reads after `end` closes the storage's admission; a staged command is dropped, and an outstanding command still takes its terminal.
    pub(super) fn end(&mut self, outcome: MetadataOutcome) {
        let event = match outcome {
            MetadataOutcome::Unfenced(_) => Event::Withdraw,
            MetadataOutcome::Bootstrapping
            | MetadataOutcome::Unformatted
            | MetadataOutcome::Open
            | MetadataOutcome::SlotUnreadable { .. }
            | MetadataOutcome::Unsupported { .. }
            | MetadataOutcome::ForeignFormat { .. }
            | MetadataOutcome::FormatMismatch
            | MetadataOutcome::TiedRoots
            | MetadataOutcome::StaleSession
            | MetadataOutcome::RecordBehind
            | MetadataOutcome::EntropyUnavailable
            | MetadataOutcome::MetadataFailed
            | MetadataOutcome::Collided
            | MetadataOutcome::OtherDevice
            | MetadataOutcome::BlankDevice
            | MetadataOutcome::Unloadable(_) => Event::Withhold,
        };
        let applied = self.storage.readiness.apply(event);
        debug_assert_ne!(applied, Err(ReadinessError::Invariant), "{outcome:?}");
        if matches!(
            outcome,
            MetadataOutcome::Unloadable(_)
                | MetadataOutcome::Collided
                | MetadataOutcome::MetadataFailed
        ) {
            self.recovery.warm_refused();
        }
        let metadata = &mut self.metadata;
        if !metadata.is_open() {
            metadata.phase = Phase::Ended;
        }
        metadata.outcome = outcome;
        self.shed();
        self.storage.close();
    }

    fn shed(&mut self) {
        self.cancel_helpers();
        let metadata = &mut self.metadata;
        for cell in 0..metadata.commands.len() {
            let staged = |command: &Command<'_>| command.buffer.is_some();
            let dropped = metadata.commands.take_if(cell, staged);
            if let Some(failed) = dropped.and_then(|command| unit_failed(command.target)) {
                metadata.unit[cell - UNITS[0]] = Some(failed);
            }
        }
        metadata.staged = 0;
    }
}

/// What a test assumes for a warm bootstrap: the finished load and the tenure's fenced coverage.
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Assumed {
    pub(super) load: super::super::recovery::checkpoint::SlotLoad,
    pub(super) coverage: Coverage,
}

/// A planted defect for a negative control.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The RESET writes the highest valid root generation in place of the tenure's session.
    GenerationReuse,
    SkipsOtherRoots,
    /// A warm bootstrap forwards a root slot's first verdict as an unread slot where the read decoded `Invalid`.
    InvalidAsUnread,
    /// A warm bootstrap forwards a root slot's first verdict as `ForeignLayout` where the read decoded `Invalid`.
    InvalidAsOtherLayout,
    /// With `Plant::LabelUnread` armed, `Volume::shared` returns `true` for every label.
    LabelUnread,
}

/// `Forwarded` tells whether `Volume::probed` took zero, one or several verdicts for one root slot during one
/// attach. `Once` holds the slot's first verdict until a second verdict replaces `Once` with `Repeated`.
/// A read that supplies no verdict to `Volume::probed` leaves the slot's record unchanged: a confirming read, a read
/// that plans a wider read, a read of a slot B scan candidate, and a failed read that ends the bootstrap.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Forwarded {
    /// No verdict has reached `Volume::probed` for the slot over this attach.
    Unprobed,
    /// One verdict reached `Volume::probed` for the slot; the `None` of an unread slot is such a verdict.
    Once(Probed),
    /// Two or more verdicts reached `Volume::probed` for the slot.
    Repeated,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}
