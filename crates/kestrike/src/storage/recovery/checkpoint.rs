//! Checkpoint units: one checkpoint encoded into the units of a slot, and the decode that admits a unit only when it
//! carries the named checkpoint's identity and an intact payload, and admits the slot's entries only through the load
//! guard (`SelfValidatingRead`).
//!
//! - Unit `j` of checkpoint `c` by session `s` is a one-extent record in the record header format: key
//!   [`key`]`(shard)`, or [`sectored_key`]`(shard)` behind the sector tags, allocation word `c·2^32 + j`, session
//!   `s`, cache version `c`, and one chunk crc over the
//!   unit's payload. A reader checks the identity through the read predicate, so a unit written by another capture,
//!   another session or another shard fails before its payload is read.
//! - Unit 0 carries the row, entry and unit counts and its form. Each later unit carries its form and up to
//!   [`UNIT_ENTRIES`] rows of [`ROW_LEN`] bytes under form 0, or up to the capacity its mask gives under the compact
//!   form 1, one row per extent of an entry, entries in capture order and extents in sequence order. The encode
//!   writes form 2 for a cut that states places and form 0 for every other. When an entry needs more rows than remain
//!   in the slot, the encode skips that entry and continues with the next.
//! - A slot's entries are returned only after every unit the checkpoint names arrived or failed, the rows of the
//!   decoded units regrouped into whole entries, and the load guard, checked by destination jobs that each own one
//!   shard of the keys, slots and payload units, judged those entries. A unit that fails its identity or crc check,
//!   or its read, loses only the entries with a row on it (`LossIsFaultLocal`), and the decode lists it as failed or
//!   unread. Intact units must agree with each other and with unit 0's counts. All intact units must use the same
//!   form.
//! - CONFIRM-BEFORE-COUNT: a check failure describes one read.
//!   Incorrect bytes in a device read can invalidate checks for multiple units and blocks in that read.
//!   When a unit fails its check, the decode requests a second read ([`Reread`]) before it counts the unit.
//!   The decode uses the second read to decode the deferred window.
//!   A read opens a block when the block passes its header and chunk checks and its parts decode.
//!   A block that any issue of its read left without bytes is unread for this load.
//!   The bytes of a block that was never written fail the magic check.
//!   If a record remains open at the suffix's end, the record check fails at the suffix's last block.
//! - The checkpoint's ancestry suffixes replay in one job at a time beside the slot's windows, and each destination gives its
//!   whole entries their fate under the replay's [`Patch`] and withholds those of a session the reader does not admit,
//!   as the replay withholds them; the load is the destination's kept entries and the suffix's live entries routed to
//!   it. The guard returns `LoadRefusal::Entries` when the final set contains more than `n_max` entries.
//!
//! Payload offsets start after the record header, and behind the sector tags they count into the payload as
//! [`sector::gather`] joins the payload. The decoder selects each unit's layout from its form field.
//!
//! - Unit 0: `0..8` row count, `8..16` entry count, `16..20` unit count, `20..24` form, `24..32` the parts it states
//!   (bit 0 the writer's index key pair, bit 1 the eviction hand), `32..48` the pair, `48..52` the hand's slot,
//!   `52..56` zero, `56..64` the hand's session. A clear bit in `24..32` requires every byte of its part to be
//!   zero, and every byte from 64 on is zero.
//! - A later unit: `0..4` its row count, `4` its form, `5` its mask, `6..8` zero, then from byte 8 its stated
//!   fields and rows, followed by zero padding. Form 0 uses a zero mask and starts its rows at byte 8.
//! - A row of form 0: `0..32` entry key, `32..40` allocation, `40..48` session, `48..56` cache version, `56..64`
//!   deadline, `64..68` lifetime, `68..70` tail, `70..72` the extent's index in its entry, `72..74` the entry's extent
//!   count, `74` the entry's read mark in bit 0, `75..80` zero, `80..88` the extent's locator bits, `88..96` zero.
//!   A row behind the sector tags holds bytes `0..88` of this layout. The read mark is set only in the first row of
//!   an entry, in a slot whose unit 0 states the hand.
//! - A compact data unit (form 1) states once, from byte 8, each field its mask names, in mask-bit order: bit 0 the
//!   session (8 bytes), bit 1 the cache version (8), bit 2 the deadline (8), bit 3 the lifetime (4), bit 4 the tail
//!   (2), bit 5 the extent's index (2) and bit 6 the entry's extent count (2); bit 7 is zero. Each row then holds the key (32), the allocation (8) and the extent's locator (8), then each field the
//!   mask leaves out, packed in mask-bit order. The compact unit's row count is at most the room less 8 and the
//!   stated fields, divided by the row's bytes. The room is `UNIT_LEN - UNIT_OVERHEAD`, or
//!   `sector::room(UNIT_OVERHEAD)` behind the sector tags: 48 and 46 rows with no field stated, 81 and 79 with all
//!   seven.
//! - A compact unit 0 specifies `ceil(rows / capacity) + 1` to `units(rows)` units, where `capacity` is 81, or 79
//!   behind the sector tags. Its row count is at most `(named - 1) · UNIT_ENTRIES`, capped at the slot's
//!   `(slot_units - 1) · UNIT_ENTRIES`: the rows the decode's estimate charges. A compact slot whose decoded rows pass
//!   that count loads cold.
//!
//! The estimate charges `UNIT_ENTRIES` rows per named data unit before the decoder reads any unit.
//!
//! Deadline and lifetime keep their written bytes in either form.
//!
//! Every multibyte field is little-endian, as in the record header, except the shard inside [`key`], which is
//! big-endian.

use crate::failover::records::{
    ENTRY_BYTES, Layout, Suffix, UNIT_ENTRIES, UNIT_OVERHEAD, slot_units,
};
use crate::index::{Key, KeyHasher, KeyPair, LANES, reduce};
use crate::net::ownership::Shard;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use super::super::IO_UNIT;
use super::super::allocation::AllocationId;
use super::super::device::{BlockWrite, DeviceStatus, RefusalReason};
use super::super::extent::LOCATOR_START_LIMIT;
use super::super::geometry::{DIRECT_UNITS, EXTENT_LIMIT};
use super::super::ledger::EngineBudget;
use super::super::portable::PortableExpiry;
use super::super::portable::recovery::absent;
use super::super::prefetch::{LINE, RMW_WAITS_FOR_HINTS, hint};
use super::super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity,
    RecordLayout, RecordPricer, ValidRecordConfig, admits, encode_header, header_bytes,
    verify_header,
};
use super::super::tail_page::{ReadPlaces, TailPlace};
use super::capture::{CaptureEntry, Captured};
use super::delta::{BlockHole, Identity, identity_of};
use super::delta_replay::{
    Fate, Fold, Listed, Patch, Seek, Settle, SuffixReport, Unlisted, replayed,
};
use super::held::{Lists, Live, LiveEntry};
use super::load_guard::{
    LoadCause, LoadLimits, LoadRefusal, apart_in_bounds, checked, direct, end_fits,
    entry_in_bounds, extent_range, fingerprint, key_high, shared_key,
};
use super::sector::{self, WriteId};

/// The bytes of one checkpoint unit.
pub const UNIT_LEN: usize = IO_UNIT;

/// The bytes of one row.
pub const ROW_LEN: usize = ENTRY_BYTES;

/// Rows a unit after unit 0 holds.
const ROWS: usize = UNIT_ENTRIES as usize;

/// The per-unit row count sits at the payload's start, and rows follow it.
const ROWS_AT: usize = 8;

const _: () = assert!(ROWS_AT + ROWS * ROW_LEN <= UNIT_LEN - UNIT_OVERHEAD);

const KEY_PREFIX: [u8; 8] = *b"IMGCKCK1";
const SECTORED_KEY_PREFIX: [u8; 8] = *b"IMGCKCS1";
pub(crate) const KEY_PREFIXES: [[u8; 8]; 2] = [KEY_PREFIX, SECTORED_KEY_PREFIX];

/// The checkpoint key of `shard`: `"IMGCKCK1"`, then the shard big-endian, then zeros. Object keys are content
/// hashes of 32 bytes, so a checkpoint key names no object.
pub fn key(shard: Shard) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&KEY_PREFIX);
    key[8..12].copy_from_slice(&shard.get().to_be_bytes());
    key
}

/// For the same `shard`, [`sectored_key`] and [`key`] differ only in their eight-byte prefix.
pub fn sectored_key(shard: Shard) -> [u8; 32] {
    let mut key = key(shard);
    key[..8].copy_from_slice(&SECTORED_KEY_PREFIX);
    key
}

/// Which checkpoint a unit belongs to: the shard, the capturing session `s` and the capture number `c`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    pub shard: Shard,
    pub session: u64,
    pub capture: u32,
}

impl Checkpoint {
    fn identity(self, unit: u32) -> RecordIdentity {
        RecordIdentity {
            key: key(self.shard),
            allocation: (u64::from(self.capture) << 32) | u64::from(unit),
            session: self.session,
            version: u64::from(self.capture),
        }
    }

    fn identity_under(self, write: BlockWrite, unit: u32) -> RecordIdentity {
        let identity = self.identity(unit);
        match write {
            BlockWrite::Atomic => identity,
            BlockWrite::Sealed => RecordIdentity {
                key: sectored_key(self.shard),
                ..identity
            },
        }
    }

    fn write(self, unit: u32) -> WriteId {
        let identity = self.identity(unit);
        WriteId {
            session: identity.session,
            sequence: identity.allocation,
        }
    }
}

/// A sealed row: the first 88 bytes of the atomic row, whose last word `put_row` writes as zero.
const SECTORED_ROW: usize = ROW_LEN - 8;

pub(super) const fn row_stride(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => ROW_LEN,
        BlockWrite::Sealed => SECTORED_ROW,
    }
}

const _: () = assert!(ROWS_AT + ROWS * SECTORED_ROW <= sector::room(UNIT_OVERHEAD));

/// [`Context::unit`] reads each unit's form from that unit's payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Form 0: each row holds every field of its extent at [`row_stride`] bytes.
    Rows = 0,
    /// Form 1: a data unit states the fields its mask names once, and each row holds the others.
    Compact = 1,
    Placed = 2,
}

impl Form {
    fn of(word: u32) -> Option<Self> {
        match word {
            0 => Some(Self::Rows),
            1 => Some(Self::Compact),
            PLACED_FORM => Some(Self::Placed),
            _ => None,
        }
    }

    /// The fewest and the most rows a data unit of this form holds when it precedes the last unit.
    const fn rows(self, write: BlockWrite) -> (usize, usize) {
        match self {
            Self::Rows | Self::Placed => (ROWS, ROWS),
            Self::Compact => (least(write), most(write)),
        }
    }

    /// The most rows of one entry a data unit of this form holds. One entry's rows carry distinct extent indices, so a
    /// compact unit holding two or more of them stores each extent index in its row.
    const fn run(self, write: BlockWrite) -> usize {
        match self {
            Self::Rows | Self::Placed => ROWS,
            Self::Compact => capacity(write, FIELD_MASK & !INDEX_BIT),
        }
    }

    const fn shape(self) -> usize {
        match self {
            Self::Rows | Self::Placed => 0,
            Self::Compact => 1,
        }
    }
}

/// `fewest` and `most` bound the row count of a nonfinal data unit of one form, and `run` bounds its rows of one entry.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    fewest: usize,
    most: usize,
    run: usize,
}

impl Counts {
    const fn form(form: Form, write: BlockWrite) -> Self {
        let (fewest, most) = form.rows(write);
        Self {
            fewest,
            most,
            run: form.run(write),
        }
    }

    /// Callers index the counts for `write` by [`Form::shape`], so `Rows` and `Placed` share an entry.
    const fn of(write: BlockWrite) -> [Self; 2] {
        [
            Self::form(Form::Rows, write),
            Self::form(Form::Compact, write),
        ]
    }
}

const FORM_AT: usize = 20;

const KEYED_AT: usize = 24;

const PAIR_AT: usize = 32;

const PAIR_END: usize = PAIR_AT + 16;

const HAND_AT: usize = PAIR_END;

const HAND_END: usize = HAND_AT + 16;

/// Bit 0 of unit 0's word at [`KEYED_AT`] states the writer's index key pair.
const STATES_PAIR: u64 = 1;

/// Bit 1 of unit 0's word at [`KEYED_AT`] states the eviction hand.
const STATES_HAND: u64 = 2;

/// Bit 16 of a row's word at byte 72 is bit 0 of byte 74, the entry's read mark.
const ROW_MARK: u64 = 1 << 16;

pub(crate) const KEYED_VERSION: u32 = READ_FORM + 1;

pub(crate) const MARKED_VERSION: u32 = KEYED_VERSION + 1;

/// The family version of a slot in form 2, whatever its `parts` word states.
pub(crate) const PLACED_VERSION: u32 = MARKED_VERSION + 1;

/// Unit 0's `form` and its `parts` word at [`KEYED_AT`] determine the slot's checkpoint family version.
const fn version(form: Form, parts: u64) -> u32 {
    match form {
        Form::Rows | Form::Compact if parts & STATES_HAND != 0 => MARKED_VERSION,
        Form::Rows | Form::Compact if parts & STATES_PAIR != 0 => KEYED_VERSION,
        Form::Rows | Form::Compact => form as u32,
        Form::Placed => PLACED_VERSION,
    }
}

/// Captures write `WRITTEN_VERSION` as their checkpoint family version.
pub(crate) const WRITTEN_VERSION: u32 = MARKED_VERSION;

pub(crate) const KEPT_VERSION: u32 = KEYED_VERSION;

pub(crate) const WRITTEN_FORM: u32 = Form::Rows as u32;

pub(crate) const LEAST_READ_FORM: u32 = Form::Rows as u32;

pub(crate) const READ_FORM: u32 = Form::Compact as u32;

pub(crate) const PLACED_FORM: u32 = 2;

const PLACE_SHIFT: u32 = 24;

/// The widths of the fields a compact data unit can state once, in mask-bit order: session, cache version, deadline,
/// lifetime, tail, the extent's index and the entry's extent count.
const STATED: [usize; 7] = [8, 8, 8, 4, 2, 2, 2];

const _: () = assert!(STATED[3] == size_of::<u32>() && STATED[4] == size_of::<u16>());
const _: () = assert!(STATED[5] == size_of::<u16>() && STATED[6] == size_of::<u16>());

/// A compact data unit may set bit `i` for field `i` of [`STATED`].
const FIELD_MASK: u8 = (1 << STATED.len()) - 1;

/// The mask bit that states the extent's index once.
const INDEX_BIT: u8 = 1 << 5;

/// Every compact row stores the key, the allocation and the extent's locator in these bytes.
const OWN: usize = 48;

/// The payload bytes a data unit's counts and rows fit in: the unit less the header budget, and less the sector tags
/// under `Sealed`.
const fn room(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => UNIT_LEN - UNIT_OVERHEAD,
        BlockWrite::Sealed => sector::room(UNIT_OVERHEAD),
    }
}

// The header of a one-unit record fits the header budget, so a unit's payload after its header holds `room` bytes.
const _: () = assert!(header_bytes(UNIT_LEN as u64, UNIT_LEN as u64) as usize <= UNIT_OVERHEAD);

const _: () = assert!(
    UNIT_OVERHEAD + HAND_END <= sector::SECTOR,
    "unit 0's form and parts lie in sector 0, ahead of every sector tag"
);

pub(crate) fn stated_version(unit: &[u8; UNIT_LEN]) -> Option<u32> {
    let payload = &unit[layout().1.header_bytes()..];
    let form = u32::from_le_bytes(payload[FORM_AT..KEYED_AT].try_into().unwrap());
    let parts = u64::from_le_bytes(payload[KEYED_AT..PAIR_AT].try_into().unwrap());
    let form = Form::of(form).filter(|_| parts & !(STATES_PAIR | STATES_HAND) == 0)?;
    Some(version(form, parts))
}

const fn stated(mask: u8) -> usize {
    let (mut at, mut bytes) = (0, 0);
    while at < STATED.len() {
        if mask >> at & 1 == 1 {
            bytes += STATED[at];
        }
        at += 1;
    }
    bytes
}

const fn compact_len(mask: u8) -> usize {
    OWN + stated(FIELD_MASK) - stated(mask)
}

const fn capacity(write: BlockWrite, mask: u8) -> usize {
    (room(write) - ROWS_AT - stated(mask)) / compact_len(mask)
}

/// Mask 0 gives the least capacity of any mask.
const fn least(write: BlockWrite) -> usize {
    capacity(write, 0)
}

/// Mask [`FIELD_MASK`] gives the most capacity of any mask.
const fn most(write: BlockWrite) -> usize {
    capacity(write, FIELD_MASK)
}

/// Under either block-write encoding, a data unit's rows beyond the first [`ROWS`] fit in one additional window of
/// [`ROWS`] rows.
const _: () = assert!(most(BlockWrite::Atomic) <= 2 * ROWS && most(BlockWrite::Sealed) <= 2 * ROWS);

/// Unit 0 stores checkpoint counts; row capacity starts at unit 1.
const fn slot_rows(slot_units: u32) -> u64 {
    (slot_units.saturating_sub(1) as u64) * UNIT_ENTRIES
}

const _: () = {
    let (atomic, sealed) = (BlockWrite::Atomic, BlockWrite::Sealed);
    assert!(least(atomic) == 48 && least(sealed) == 46);
    assert!(most(atomic) == 81 && most(sealed) == 79);
    // A compact data unit before the last holds more rows than a unit of form 0, so `slot_units` sizes either form.
    assert!(least(sealed) > ROWS);
    let mut mask = 0;
    while mask <= FIELD_MASK {
        assert!(least(atomic) <= capacity(atomic, mask) && capacity(atomic, mask) <= most(atomic));
        assert!(least(sealed) <= capacity(sealed, mask) && capacity(sealed, mask) <= most(sealed));
        mask += 1;
    }
};

/// The record layout of every unit: one extent of `UNIT_LEN` bytes whose payload follows the header.
pub(super) fn layout() -> (ValidRecordConfig, RecordLayout) {
    let config = RecordConfig {
        chunk_len: UNIT_LEN as u32,
    }
    .validate()
    .expect("one unit is a valid chunk length");
    let payload = config
        .payload_of(UNIT_LEN as u64)
        .expect("a unit holds a payload after its header");
    (config, config.layout(0, payload as u32))
}

/// The units a checkpoint of `rows` rows spans: unit 0 and one unit per [`UNIT_ENTRIES`] rows, the slot sizing of
/// [`slot_units`] applied to rows.
pub fn units(rows: u64) -> u64 {
    slot_units(rows)
}

/// The rows `entries` encode to: one per extent.
pub fn rows(entries: &[CaptureEntry]) -> u64 {
    entries.iter().map(|entry| entry.extents.len() as u64).sum()
}

/// Why an entry set cannot be encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeRefusal {
    /// An entry owns no extent, or more than `u16::MAX`.
    Extents {
        allocation: u64,
    },
    EmptySlot,
    /// The allocator refused a unit or the unit list.
    Memory,
}

/// Encodes `entries` as the units of checkpoint `checkpoint` in a slot of `slot_units` units, unit 0 first. Each
/// extent takes one row and the slot holds at most `(slot_units - 1) · UNIT_ENTRIES` rows, so the encode skips each
/// entry whose rows exceed the remaining capacity and keeps capture order among the entries it encodes.
///
/// # Errors
///
/// `Extents` for an entry with no extent or more than `u16::MAX`, `EmptySlot` when `slot_units` is zero, `Memory`
/// when the allocator refuses a unit or the unit list.
pub fn encode(
    crc: Crc32c,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    slot_units: u32,
) -> Result<Vec<Box<[u8; UNIT_LEN]>>, EncodeRefusal> {
    let counted = Counted::of(entries);
    encode_counted(
        (crc, BlockWrite::Atomic),
        checkpoint,
        (entries, counted),
        slot_units,
        &mut Vec::new(),
    )
}

/// The rows of an entry set and the allocation of its first entry that owns no extent or more than `u16::MAX`,
/// from one pass over the entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counted {
    pub(crate) rows: u64,
    invalid: Option<u64>,
}

impl Counted {
    pub(crate) fn of(entries: &[CaptureEntry]) -> Self {
        let mut counted = Self::default();
        for entry in entries {
            counted.add(entry.allocation, entry.extents.len());
        }
        counted
    }

    /// Counts `members` more entries of one extent each.
    fn add_singles(&mut self, members: usize) {
        #[cfg(test)]
        COUNTED.with(|entries| entries.set(entries.get() + members as u64));
        self.rows += members as u64;
    }

    /// Counts one more entry of `extents` extents.
    pub(super) fn add(&mut self, allocation: u64, extents: usize) {
        #[cfg(test)]
        COUNTED.with(|entries| entries.set(entries.get() + 1));
        self.rows += extents as u64;
        if self.invalid.is_none() && (extents == 0 || extents > usize::from(u16::MAX)) {
            self.invalid = Some(allocation);
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static COUNTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The words of one row before its extent count: the key in four words, the allocation, the session, the cache
/// version, the deadline, and the lifetime with the tail in the 16 bits above it. Each word is the value its eight
/// row bytes hold little-endian, so a row is these words, the extent's index above the tail, the extent count, the
/// extent and a zero word.
const FIELDS: usize = 9;

/// One member as the encode reads it: its rows' leading words and its extent words.
#[derive(Clone, Copy)]
pub(crate) struct Member<'a> {
    fields: &'a [u64; FIELDS],
    extents: &'a [u64],
    /// `visited` carries the member's read mark.
    visited: bool,
    place: Option<TailPlace>,
}

#[cfg(any(test, fuzzing))]
impl Member<'_> {
    pub(crate) fn marked(self, visited: bool) -> Self {
        Self { visited, ..self }
    }
}

/// A capture writes the eviction hand's slot and writer session as zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hand {
    slot: u32,
    session: u64,
}

/// The values that lead each row of a member, as [`CaptureEntry`] names them.
#[derive(Clone, Copy)]
pub(crate) struct Lead<'a> {
    pub(crate) key: &'a [u8; 32],
    pub(crate) allocation: u64,
    pub(crate) session: u64,
    pub(crate) version: u64,
    pub(crate) deadline_ns: u64,
    pub(crate) lifetime_ms: u32,
    pub(crate) tail: u16,
}

impl<'a> Lead<'a> {
    #[inline(always)]
    fn of(entry: &'a CaptureEntry) -> Self {
        Self {
            key: &entry.key,
            allocation: entry.allocation,
            session: entry.session,
            version: entry.version,
            deadline_ns: entry.deadline_ns,
            lifetime_ms: entry.lifetime_ms,
            tail: entry.tail,
        }
    }

    #[inline(always)]
    fn words(self) -> [u64; FIELDS] {
        let key = |at: usize| {
            let mut word = [0; 8];
            word.copy_from_slice(&self.key[8 * at..8 * at + 8]);
            u64::from_le_bytes(word)
        };
        [
            key(0),
            key(1),
            key(2),
            key(3),
            self.allocation,
            self.session,
            self.version,
            self.deadline_ns,
            u64::from(self.lifetime_ms) | (u64::from(self.tail) << 32),
        ]
    }
}

/// The leading words of `entry`'s rows.
fn fields(entry: &CaptureEntry) -> [u64; FIELDS] {
    Lead::of(entry).words()
}

impl Member<'_> {
    /// `entry` reconstructs a [`CaptureEntry`] from the packed fields and extents.
    fn entry(&self) -> CaptureEntry {
        let [
            k0,
            k1,
            k2,
            k3,
            allocation,
            session,
            version,
            deadline_ns,
            expiry,
        ] = *self.fields;
        let mut key = [0; 32];
        for (bytes, word) in key.as_chunks_mut::<8>().0.iter_mut().zip([k0, k1, k2, k3]) {
            *bytes = word.to_le_bytes();
        }
        CaptureEntry {
            key,
            allocation,
            session,
            version,
            deadline_ns,
            lifetime_ms: expiry as u32,
            tail: (expiry >> 32) as u16,
            extents: self.extents.to_vec(),
        }
    }
}

/// An entry set the encode reads in capture order.
pub(crate) trait Members {
    /// Calls `each` with every member in capture order, until one call fails.
    ///
    /// # Errors
    ///
    /// The first error `each` returns.
    fn members(
        &self,
        each: impl FnMut(Member<'_>) -> Result<(), EncodeRefusal>,
    ) -> Result<(), EncodeRefusal>;

    fn pair(&self) -> Option<KeyPair> {
        None
    }

    fn states_marks(&self) -> bool {
        false
    }

    fn places(&self) -> Option<u64> {
        None
    }
}

impl Members for [CaptureEntry] {
    fn members(
        &self,
        mut each: impl FnMut(Member<'_>) -> Result<(), EncodeRefusal>,
    ) -> Result<(), EncodeRefusal> {
        self.iter().try_for_each(|entry| {
            each(Member {
                fields: &fields(entry),
                extents: &entry.extents,
                visited: false,
                place: None,
            })
        })
    }
}

/// The words a [`Cut`] packs of one member before its extent words: its rows' leading words and its extent count.
const HEAD: usize = FIELDS + 1;

/// Bit 63 of a [`Cut`] member's count word carries the member's read mark.
const CUT_MARK: u64 = 1 << 63;

const CUT_COUNT: u64 = (1 << PLACE_SHIFT) - 1;

const _: () = assert!(EXTENT_LIMIT <= CUT_COUNT);
const _: () = assert!(LOCATOR_START_LIMIT <= CUT_MARK >> PLACE_SHIFT);

/// The words of one [`Cut`] chunk: 64 KiB, which holds the 4,510 words of the one-extent members of a walk turn of
/// 410 slots. A member larger than a chunk gets a chunk of its own size.
const CHUNK: usize = 8192;

/// The words a member of one extent packs into.
const MEMBER: usize = HEAD + 1;

/// The words of a member ahead of its extents: `lead`'s words and the count of its `extents`. The count carries
/// `CUT_MARK` when `visited` is true, and the unit of `place`.
#[inline(always)]
fn head(lead: Lead<'_>, extents: usize, Captured { visited, place }: Captured) -> [u64; HEAD] {
    let [f0, f1, f2, f3, f4, f5, f6, f7, f8] = lead.words();
    let mark = if visited { CUT_MARK } else { 0 };
    let beside = mark | place.map_or(0, |place| place.unit() << PLACE_SHIFT);
    [f0, f1, f2, f3, f4, f5, f6, f7, f8, extents as u64 | beside]
}

/// The words of a member of the one extent `extent`.
#[inline(always)]
fn single(lead: Lead<'_>, captured: Captured, extent: u64) -> [u64; MEMBER] {
    let [h0, h1, h2, h3, h4, h5, h6, h7, h8, h9] = head(lead, 1, captured);
    [h0, h1, h2, h3, h4, h5, h6, h7, h8, h9, extent]
}

/// The words between a member's first word and the nearer of the two lines that its push into a [`Singles`] asks for:
/// eight lines. The walk stores whole lines that no cache holds, faster than they come, and then waits for them at its
/// stores and at the release of its locks. It asks ahead, so that they are on their way before their stores; a call of
/// few slots still asks for most of its lines. No two asks in a row stand farther apart than a line, so between a
/// batch's first ask and its last each line of the chunk is asked for, except the last line of a chunk that ends
/// inside it.
const CHUNK_AHEAD: usize = 64;

const _: () = assert!(MEMBER * size_of::<u64>() <= 2 * LINE);

/// `pack` appends `entry`'s fields, extent count, and extents to `words`.
#[inline]
fn pack(words: &mut Vec<u64>, entry: &CaptureEntry, captured: Captured) {
    let lead = Lead::of(entry);
    // The single-extent branch appends the entire member in one fixed-size copy.
    match &entry.extents[..] {
        [extent] => words.extend_from_slice(&single(lead, captured, *extent)),
        extents => {
            words.extend_from_slice(&head(lead, extents.len(), captured));
            words.extend_from_slice(extents);
        }
    }
}

/// The chunk in use of a [`Cut`], which takes members of one extent while it has room for them.
pub(crate) struct Singles<'a> {
    words: &'a mut Vec<u64>,
    placed: bool,
}

impl Singles<'_> {
    /// Asks for two lines [`CHUNK_AHEAD`] words on, each where it lies inside the chunk. Where a locked instruction
    /// waits for the hints before it, the next call's locks would wait for these lines, so none is asked for there.
    #[inline(always)]
    fn ask_ahead(&mut self) {
        if RMW_WAITS_FOR_HINTS {
            return;
        }
        let spare = &*self.words.spare_capacity_mut();
        for at in [CHUNK_AHEAD, CHUNK_AHEAD + LINE / size_of::<u64>()] {
            if let Some(word) = spare.get(at) {
                hint(word.as_ptr().cast());
            }
        }
    }

    /// Appends the member of the one extent `extent`, or returns false where the chunk has no room for it.
    #[inline(always)]
    pub(crate) fn push(&mut self, lead: Lead<'_>, captured: Captured, extent: u64) -> bool {
        if self.words.capacity() - self.words.len() < MEMBER {
            return false;
        }
        self.placed |= captured.place.is_some();
        self.ask_ahead();
        let words = single(lead, captured, extent);
        self.words.extend_from_slice(&words);
        true
    }
}

/// `unpack` calls `each` with every member `words` packs, in order, until one call fails.
fn unpack(
    words: &[u64],
    each: &mut impl FnMut(Member<'_>) -> Result<(), EncodeRefusal>,
) -> Result<(), EncodeRefusal> {
    let mut rest = words;
    while let Some((head, after)) = rest.split_first_chunk::<HEAD>() {
        let [fields @ .., count] = head;
        let (extents, after) = after.split_at((*count & CUT_COUNT) as usize);
        each(Member {
            fields,
            extents,
            visited: *count & CUT_MARK != 0,
            place: TailPlace::new((*count & !CUT_MARK) >> PLACE_SHIFT),
        })?;
        rest = after;
    }
    Ok(())
}

/// `touch` brings forward any first-write page faults in `words`' spare capacity before a pass writes there.
fn touch(words: &mut Vec<u64>) {
    let spare = words.spare_capacity_mut();
    for word in spare.iter_mut().step_by(4096 / size_of::<u64>()) {
        word.write(0);
    }
    if let Some(last) = spare.last_mut() {
        last.write(0);
    }
}

const PLACED: u64 = 1 << 63;

/// `SideList` preserves insertion order and maintains a running row count.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SideList {
    words: Vec<u64>,
    counted: Counted,
    places: Option<u64>,
}

impl SideList {
    /// `reserve` requests space for `members` additional single-extent members.
    ///
    /// # Errors
    ///
    /// `reserve` returns [`EncodeRefusal::Memory`] if `members * MEMBER` overflows or the word reservation fails.
    pub(super) fn reserve(&mut self, members: usize) -> Result<(), EncodeRefusal> {
        (members.checked_mul(MEMBER))
            .and_then(|words| self.words.try_reserve_exact(words).ok())
            .ok_or(EncodeRefusal::Memory)
    }

    /// # Errors
    ///
    /// `push` returns [`EncodeRefusal::Memory`] if the word reservation fails, and leaves the list unchanged.
    pub(super) fn push(
        &mut self,
        entry: &CaptureEntry,
        place: Option<TailPlace>,
    ) -> Result<(), EncodeRefusal> {
        (self.words.try_reserve(HEAD + entry.extents.len())).map_err(|_| EncodeRefusal::Memory)?;
        let visited = false;
        pack(&mut self.words, entry, Captured { visited, place });
        self.counted.add(entry.allocation, entry.extents.len());
        self.places = self.places.or(place.map(|_| PLACED));
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.words.clear();
        (self.counted, self.places) = (Counted::default(), None);
    }

    pub(crate) fn stating_places(self, (payload_units, writes): (Option<u64>, bool)) -> Self {
        let placed = self.places.unwrap_or(0) | if writes { PLACED } else { 0 };
        Self {
            places: payload_units.map(|units| units | placed),
            ..self
        }
    }

    pub(crate) fn capacity(&self) -> usize {
        self.words.capacity()
    }

    pub(super) fn rows(&self) -> usize {
        usize::try_from(self.counted.rows).unwrap_or(usize::MAX)
    }

    pub fn len(&self) -> usize {
        (self.words.len() - self.rows()) / HEAD
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl IntoIterator for SideList {
    type Item = CaptureEntry;
    type IntoIter = std::vec::IntoIter<CaptureEntry>;
    fn into_iter(self) -> Self::IntoIter {
        let mut entries = Vec::with_capacity(self.len());
        let read = unpack(&self.words, &mut |member| {
            entries.push(member.entry());
            Ok(())
        });
        read.expect("the closure refuses no member");
        entries.into_iter()
    }
}

#[cfg(test)]
impl From<Vec<CaptureEntry>> for SideList {
    fn from(entries: Vec<CaptureEntry>) -> Self {
        let mut list = Self::default();
        for entry in &entries {
            (list.push(entry, None)).expect("the allocator serves the case");
        }
        list
    }
}

/// A capture's cut as its walk copies it: each walked member's fields and extent words packed into word chunks of a
/// fixed size, and the side list the walk took at its end. A push writes into the chunk in use or the next one, so
/// it moves no member copied before it, and the copy's work a turn is bounded by that turn's members.
#[derive(Debug, Default)]
pub struct Cut {
    chunks: Vec<Vec<u64>>,
    /// The chunks that hold members, the first `used`; the last of them takes the next push.
    used: usize,
    saved: SideList,
    members: usize,
    counted: Counted,
    /// The bytes the chunks reserved, those kept empty included.
    chunked: usize,
    pair: Option<KeyPair>,
    marks: bool,
    placed: bool,
    /// The slots that the walk visited for this cut, empty slots included.
    visited: usize,
}

impl Cut {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn provided(members: usize, budget: &EngineBudget) -> Self {
        let mut cut = Self::new();
        let chunk = CHUNK * size_of::<u64>() + size_of::<Vec<u64>>();
        let held = budget.limit().saturating_sub(budget.used()) / chunk;
        let wanted = members.div_ceil(CHUNK / MEMBER).min(held);
        if cut.chunks.try_reserve_exact(wanted).is_ok() {
            while cut.chunks.len() < wanted
                && let Ok(mut chunk) = cut.reserved(CHUNK, budget)
            {
                touch(&mut chunk);
                cut.chunks.push(chunk);
            }
        }
        if cut.saved.reserve(members).is_ok() {
            touch(&mut cut.saved.words);
        }
        cut
    }

    pub(crate) fn side_list(&mut self) -> &mut SideList {
        &mut self.saved
    }

    /// Copies `entry` behind the members pushed before it. A member that needs one more chunk takes the next kept
    /// chunk when that holds it, and otherwise reserves a chunk only when `budget` holds the cut's bytes with it.
    ///
    /// # Errors
    ///
    /// [`EncodeRefusal::Memory`] when `budget` cannot hold the new chunk or the allocator refuses it; the cut keeps
    /// the members it held.
    #[inline]
    pub fn push(
        &mut self,
        entry: &CaptureEntry,
        budget: &EngineBudget,
    ) -> Result<(), EncodeRefusal> {
        self.push_captured(entry, Captured::default(), budget)
    }

    /// `captured` sets the copied member's read mark and its tail unit.
    ///
    /// # Errors
    ///
    /// As [`push`](Self::push).
    #[inline]
    pub fn push_captured(
        &mut self,
        entry: &CaptureEntry,
        captured: Captured,
        budget: &EngineBudget,
    ) -> Result<(), EncodeRefusal> {
        let words = HEAD + entry.extents.len();
        let room =
            (self.chunks[..self.used].last()).map_or(0, |chunk| chunk.capacity() - chunk.len());
        if room < words {
            self.advance(words, budget)?;
        }
        pack(&mut self.chunks[self.used - 1], entry, captured);
        self.members += 1;
        self.placed |= captured.place.is_some();
        self.counted.add(entry.allocation, entry.extents.len());
        Ok(())
    }

    /// Runs `fill` on the chunk in use and counts the members that it appended. A cut with no chunk in use hands
    /// `fill` one without room, so its first member comes by [`push_captured`](Self::push_captured). Where `fill`
    /// unwinds, the cut holds members that it does not count.
    #[inline(always)]
    pub(crate) fn singles<T>(&mut self, fill: impl FnOnce(&mut Singles<'_>) -> T) -> T {
        let mut none = Vec::new();
        let words = (self.chunks[..self.used].last_mut()).unwrap_or(&mut none);
        let held = words.len();
        let mut singles = Singles {
            words,
            placed: false,
        };
        let filled = fill(&mut singles);
        let members = (singles.words.len() - held) / MEMBER;
        self.placed |= singles.placed;
        self.members += members;
        self.counted.add_singles(members);
        filled
    }

    /// Moves the fill to the next chunk for a member of `words` words: the kept chunk behind those in use when it
    /// holds the member, and otherwise a chunk reserved for it. Kept out of line so the push of a member that fits
    /// the chunk in use stays a few stores inside its caller's loop.
    #[cold]
    #[inline(never)]
    fn advance(&mut self, words: usize, budget: &EngineBudget) -> Result<(), EncodeRefusal> {
        if (self.chunks.get(self.used)).is_none_or(|kept| kept.capacity() < words) {
            let chunk = self.reserved(words.max(CHUNK), budget)?;
            self.chunks.insert(self.used, chunk);
        }
        self.used += 1;
        Ok(())
    }

    fn reserved(&mut self, words: usize, budget: &EngineBudget) -> Result<Vec<u64>, EncodeRefusal> {
        self.chunks
            .try_reserve(1)
            .map_err(|_| EncodeRefusal::Memory)?;
        let bytes = (words.checked_mul(size_of::<u64>()))
            .and_then(|chunk| chunk.checked_add(self.bytes()))
            .ok_or(EncodeRefusal::Memory)?;
        let mut scratch = *budget;
        scratch.charge(bytes).map_err(|_| EncodeRefusal::Memory)?;
        let mut chunk = Vec::new();
        chunk
            .try_reserve_exact(words)
            .map_err(|_| EncodeRefusal::Memory)?;
        self.chunked += chunk.capacity() * size_of::<u64>();
        Ok(chunk)
    }

    /// Moves the side list `saved` behind the walked members; its entries stay under the charge that held them.
    pub fn save(&mut self, saved: SideList) {
        let counted = saved.counted;
        self.counted.rows += counted.rows;
        self.counted.invalid = self.counted.invalid.or(counted.invalid);
        self.members += saved.len();
        self.saved = saved;
    }

    /// Empties the cut for the next pass, which writes into the chunks and the side list this one held.
    pub fn recycle(&mut self) {
        for chunk in &mut self.chunks[..self.used] {
            chunk.clear();
        }
        (self.used, self.members, self.counted) = (0, 0, Counted::default());
        (self.pair, self.marks, self.placed) = (None, false, false);
        self.visited = 0;
        self.saved.clear();
    }

    pub(crate) fn key(&mut self, pair: KeyPair) {
        self.pair = Some(pair);
    }

    pub(crate) fn visit(&mut self, slots: usize) {
        self.visited += slots;
    }

    pub(crate) fn visited(&self) -> usize {
        self.visited
    }

    pub(crate) fn state_marks(&mut self) {
        self.marks = true;
    }

    #[cfg(test)]
    pub(crate) fn state_places(&mut self, payload_units: u64) {
        self.saved.places = Some(payload_units | PLACED);
    }

    /// The most bytes one walk turn reserves when each member it copies takes fewer words than a chunk and the turn's
    /// members together take fewer than a chunk: none while a kept chunk follows the chunk in use, and otherwise one
    /// chunk and the chunk list's growth for it.
    #[inline]
    pub fn turn_reserve(&self) -> usize {
        if self.chunks.len() > self.used {
            return 0;
        }
        let list = match self.chunks.len() == self.chunks.capacity() {
            true => self.chunks.capacity().max(4) * size_of::<Vec<u64>>(),
            false => 0,
        };
        CHUNK * size_of::<u64>() + list
    }

    /// The members copied and saved.
    pub fn len(&self) -> usize {
        self.members
    }

    pub fn is_empty(&self) -> bool {
        self.members == 0
    }

    /// The bytes the cut's chunks and its chunk list reserved; the side list is outside them.
    pub fn bytes(&self) -> usize {
        self.chunked + self.chunks.capacity() * size_of::<Vec<u64>>()
    }

    pub(crate) fn counted(&self) -> Counted {
        self.counted
    }

    /// Each chunk in use: its words and the words that it has room for in all.
    #[cfg(test)]
    pub(crate) fn packed(&self) -> Vec<(&[u64], usize)> {
        (self.chunks[..self.used].iter())
            .map(|chunk| (&chunk[..], chunk.capacity()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn placed(&self) -> bool {
        self.placed
    }
}

impl Members for Cut {
    fn members(
        &self,
        mut each: impl FnMut(Member<'_>) -> Result<(), EncodeRefusal>,
    ) -> Result<(), EncodeRefusal> {
        for chunk in &self.chunks[..self.used] {
            unpack(chunk, &mut each)?;
        }
        unpack(&self.saved.words, &mut each)
    }

    fn pair(&self) -> Option<KeyPair> {
        self.pair
    }

    fn states_marks(&self) -> bool {
        self.marks
    }

    fn places(&self) -> Option<u64> {
        let stated = self.saved.places?;
        (self.placed || stated & PLACED != 0).then_some(stated & !PLACED)
    }
}

/// The unit buffers of an encode: unit 0 first, each [`UNIT_LEN`] bytes.
pub type Units = Vec<Box<[u8; UNIT_LEN]>>;

/// [`encode`] of `members` whose rows and first invalid entry `counted` holds, into the buffers of `kept` first and
/// fresh zeroed buffers after them. Each data unit's header is encoded as the unit fills, while its bytes are still
/// cached; unit 0's and the last unit's once every row is placed. On success `kept` holds the buffers the encode did
/// not use, in their order. A refusal for an unencodable member or an empty slot leaves `kept` as it was, and a
/// refusal of memory drops its buffers.
///
/// Every byte of a returned unit is written by this call, whatever a kept buffer held: the header by its seal, the
/// counts and rows by the fill, and every other payload byte as zero directly before the seal.
pub(crate) fn encode_counted<M: Members + ?Sized>(
    (crc, write): (Crc32c, BlockWrite),
    checkpoint: Checkpoint,
    (members, counted): (&M, Counted),
    slot_units: u32,
    kept: &mut Units,
) -> Result<Units, EncodeRefusal> {
    if let Some(allocation) = counted.invalid {
        return Err(EncodeRefusal::Extents { allocation });
    }
    let data_units = slot_units.checked_sub(1).ok_or(EncodeRefusal::EmptySlot)?;
    let room = u64::from(data_units) * UNIT_ENTRIES;
    let (_, layout) = layout();
    let start = layout.header_bytes();
    // Zeroes unit `at`'s payload from byte `written` on, past what the fill wrote, and seals the unit.
    let seal = |at: usize, unit: &mut [u8; UNIT_LEN], written: usize| {
        #[cfg(test)]
        let written = match STALE_TAIL.with(std::cell::Cell::get) {
            true => UNIT_LEN - start,
            false => written,
        };
        unit[start + written..].fill(0);
        if write == BlockWrite::Sealed {
            sector::spread(unit);
            sector::stamp(unit, checkpoint.write(at as u32));
        }
        encode_header(
            crc,
            &layout,
            &checkpoint.identity_under(write, at as u32),
            ExtentPosition::FIRST,
            &mut unit[..],
        )
        .expect("a unit holds its record");
    };
    // The payload bytes a data unit of `filled` rows holds: its count, four zero bytes, then its rows.
    let stride = row_stride(write);
    let rows_end = |filled: usize| ROWS_AT + filled * stride;
    let mut out = std::mem::take(kept);
    let wanted = units(counted.rows.min(room)) as usize;
    out.try_reserve_exact(wanted.saturating_sub(out.len()))
        .map_err(|_| EncodeRefusal::Memory)?;
    // The encode's units are the first `used` of `out`; the buffers behind them are kept ones it has not reached.
    let mut used = 0;
    next_unit(&mut out, &mut used)?;
    let (mut rows, mut entries) = (0u64, 0u64);
    let mut filled = ROWS;
    let (pair, marks) = (members.pair(), members.states_marks());
    let form = match members.places() {
        Some(_) => PLACED_FORM,
        None => WRITTEN_FORM,
    };
    members.members(|member| {
        let extents = member.extents.len() as u64;
        if extents > room - rows {
            return Ok(());
        }
        rows += extents;
        entries += 1;
        for (index, extent) in member.extents.iter().enumerate() {
            if filled == ROWS {
                let full = used - 1;
                if full > 0 {
                    seal(full, &mut out[full], rows_end(ROWS));
                }
                next_unit(&mut out, &mut used)?;
                let unit = &mut out[used - 1];
                unit[start + 4..start + ROWS_AT].copy_from_slice(&form.to_le_bytes());
                filled = 0;
            }
            let unit = &mut out[used - 1];
            let at = start + ROWS_AT + filled * stride;
            let marked = member.visited && marks && index == 0;
            if write == BlockWrite::Atomic {
                put_row(
                    &mut unit[at..at + ROW_LEN],
                    &member,
                    (index as u16, marked),
                    *extent,
                );
            } else {
                let mut row = [0; ROW_LEN];
                put_row(&mut row, &member, (index as u16, marked), *extent);
                debug_assert!(row[stride..].iter().all(|&byte| byte == 0));
                unit[at..at + stride].copy_from_slice(&row[..stride]);
            }
            filled += 1;
            unit[start..start + 4].copy_from_slice(&(filled as u32).to_le_bytes());
        }
        Ok(())
    })?;
    kept.extend(out.drain(used..));
    let count = out.len() as u32;
    let first = &mut out[0];
    first[start..start + 8].copy_from_slice(&rows.to_le_bytes());
    first[start + 8..start + 16].copy_from_slice(&entries.to_le_bytes());
    first[start + 16..start + 20].copy_from_slice(&count.to_le_bytes());
    first[start + FORM_AT..start + KEYED_AT].copy_from_slice(&form.to_le_bytes());
    let mut written = KEYED_AT;
    if pair.is_some() || marks {
        let stated = pair.map_or(0, |_| STATES_PAIR) | if marks { STATES_HAND } else { 0 };
        let [k0, k1] = pair.map_or([0, 0], KeyPair::words);
        first[start + KEYED_AT..start + PAIR_AT].copy_from_slice(&stated.to_le_bytes());
        first[start + PAIR_AT..start + PAIR_AT + 8].copy_from_slice(&k0.to_le_bytes());
        first[start + PAIR_AT + 8..start + PAIR_END].copy_from_slice(&k1.to_le_bytes());
        written = PAIR_END;
    }
    if marks {
        first[start + HAND_AT..start + HAND_END].fill(0);
        written = HAND_END;
    }
    seal(0, &mut out[0], written);
    let last = out.len() - 1;
    if last > 0 {
        seal(last, &mut out[last], rows_end(filled));
    }
    Ok(out)
}

pub(crate) fn placed_rows_decode(
    write: BlockWrite,
    bytes: &[u8; UNIT_LEN],
    payload_units: u64,
) -> bool {
    let start = layout().1.header_bytes();
    let mut whole = *bytes;
    if write == BlockWrite::Sealed {
        sector::gather(&mut whole);
    }
    let filled = u32::from_le_bytes(whole[start..start + 4].try_into().unwrap()) as usize;
    let stride = row_stride(write);
    let rows = whole[start + ROWS_AT..].chunks_exact(stride).take(filled);
    rows.map(|packed| {
        let mut whole = [0; ROW_LEN];
        whole[..stride].copy_from_slice(packed);
        row(&whole, true, Some((0, payload_units)))
    })
    .all(|row| row.is_some())
}

/// Makes the buffer behind the first `used` of `out` the encode's next unit: the kept buffer there, or a fresh zeroed
/// one.
fn next_unit(out: &mut Units, used: &mut usize) -> Result<(), EncodeRefusal> {
    if *used == out.len() {
        out.push(zeroed()?);
    }
    *used += 1;
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// A planted defect: a unit's seal leaves the payload past what the fill wrote as the buffer held it, so a kept
    /// buffer carries an earlier encode's bytes into the unit.
    pub(crate) static STALE_TAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static ROW_TAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn zeroed() -> Result<Box<[u8; UNIT_LEN]>, EncodeRefusal> {
    let unit = zeros::<u8>(UNIT_LEN).ok_or(EncodeRefusal::Memory)?;
    Ok(unit
        .into_boxed_slice()
        .try_into()
        .expect("the vector holds UNIT_LEN bytes"))
}

/// Whether any byte of `bytes` is nonzero, tested eight bytes at a time.
fn nonzero(bytes: &[u8]) -> bool {
    let (words, rest) = bytes.as_chunks::<8>();
    words.iter().any(|word| u64::from_ne_bytes(*word) != 0) || rest.iter().any(|&b| b != 0)
}

fn zeros<T: Clone + Default>(len: usize) -> Option<Vec<T>> {
    let mut zeros = Vec::new();
    zeros.try_reserve_exact(len).ok()?;
    zeros.resize(len, T::default());
    Some(zeros)
}

/// Writes the row of extent `extent`, the `index`th of `member`, whose extent count a row's 16 bits hold.
fn put_row(row: &mut [u8], member: &Member<'_>, (index, marked): (u16, bool), extent: u64) {
    let [f0, f1, f2, f3, f4, f5, f6, f7, expiry] = *member.fields;
    let count = member.extents.len() as u16;
    let mark = if marked { ROW_MARK } else { 0 };
    let place = (member.place).map_or(0, |place| place.unit() << PLACE_SHIFT);
    #[cfg(test)]
    let tail = u64::from(ROW_TAIL.with(std::cell::Cell::get));
    #[cfg(not(test))]
    let tail = 0;
    let words = [
        f0,
        f1,
        f2,
        f3,
        f4,
        f5,
        f6,
        f7,
        expiry | (u64::from(index) << 48),
        u64::from(count) | mark | place,
        extent,
        tail,
    ];
    for (at, word) in words.into_iter().enumerate() {
        row[8 * at..8 * at + 8].copy_from_slice(&word.to_le_bytes());
    }
}

/// One decoded row: an extent of an entry, with the entry's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    key: [u8; 32],
    allocation: u64,
    session: u64,
    version: u64,
    deadline_ns: u64,
    lifetime_ms: u32,
    tail: u16,
    index: u16,
    count: u16,
    extent: u64,
    /// The key's routing fingerprint and its destination, in a row that opens its entry.
    print: u64,
    dest: u32,
    form: Form,
    /// Only a row with `index == 0` can carry the entry's read mark.
    visited: bool,
}

impl Row {
    /// `left` counts the rows after this row that its regroup holds; each row supplies at most one extent, and a later
    /// window's continuation rows can grow the entry beyond that reservation.
    fn open(&self, left: usize) -> CaptureEntry {
        let room = usize::from(self.count)
            .min(left + 1)
            .min(EXTENT_LIMIT as usize);
        let mut extents = Vec::with_capacity(room);
        extents.push(self.extent);
        CaptureEntry {
            key: self.key,
            allocation: self.allocation,
            session: self.session,
            version: self.version,
            deadline_ns: self.deadline_ns,
            lifetime_ms: self.lifetime_ms,
            tail: self.tail,
            extents,
        }
    }

    /// The entry of a row that is its entry's only one, without its extent.
    fn loaded(&self) -> Loaded {
        Loaded {
            identity: Identity {
                key: self.key,
                allocation: self.allocation,
                session: self.session,
                version: self.version,
            },
            deadline_ns: self.deadline_ns,
            lifetime_ms: self.lifetime_ms,
            tail: marked(self.tail, self.visited),
            extents: 1,
            print: self.print,
        }
    }

    /// Whether this row continues `entry`: every entry field matches.
    fn continues(&self, entry: &CaptureEntry) -> bool {
        (
            self.key,
            self.allocation,
            self.session,
            self.version,
            self.deadline_ns,
            self.lifetime_ms,
            self.tail,
        ) == (
            entry.key,
            entry.allocation,
            entry.session,
            entry.version,
            entry.deadline_ns,
            entry.lifetime_ms,
            entry.tail,
        )
    }

    fn slot(&self) -> usize {
        AllocationId::of_record_tag(self.allocation).slot_index()
    }
}

fn row(bytes: &[u8; ROW_LEN], marks: bool, placed: Option<(u64, u64)>) -> Option<Row> {
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let u16_at = |at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    // Bytes `74..80` are the word at 72 above its low 16 bits, which hold the extent count.
    let above = u64_at(72) & !0xFFFF;
    let place = above >> PLACE_SHIFT;
    let above = above & ((1 << PLACE_SHIFT) - 1);
    let visited = above == ROW_MARK;
    if (above != 0 && !(visited && marks)) || u64_at(88) != 0 {
        return None;
    }
    let (index, count) = (u16_at(70), u16_at(72));
    let (tail, extent) = (u16_at(68), u64_at(80));
    let apart = apart_in_bounds(usize::from(count), tail);
    let stated = match (placed, place) {
        (None, place) => place == 0,
        (Some(_), 0) => !apart,
        (Some((from, to)), place) => {
            let (start, end) = super::delta::span(extent);
            let payload = from..to.min(LOCATOR_START_LIMIT);
            apart && payload.contains(&place) && !(start..end).contains(&place)
        }
    };
    (count > 0 && index < count && !(visited && index != 0) && stated).then(|| Row {
        key: bytes[..32].try_into().unwrap(),
        allocation: u64_at(32),
        session: u64_at(40),
        version: u64_at(48),
        deadline_ns: u64_at(56),
        lifetime_ms: u32::from_le_bytes(bytes[64..68].try_into().unwrap()),
        tail,
        index,
        count,
        extent,
        print: 0,
        dest: 0,
        form: match placed {
            Some(_) => Form::Placed,
            None => Form::Rows,
        },
        visited,
    })
}

/// The values of the [`STATED`] fields, in mask-bit order.
type Shared = [u64; STATED.len()];

/// The index key pair and the hand that a unit 0 states.
type Stated = (Option<KeyPair>, Option<Hand>);

/// Reads each field `mask` names from the front of `bytes` into `fields`, little-endian, and returns the bytes after
/// them.
fn read_fields<'a>(mut bytes: &'a [u8], mask: u8, fields: &mut Shared) -> &'a [u8] {
    for (at, &width) in STATED.iter().enumerate() {
        if mask >> at & 1 == 1 {
            let (field, rest) = bytes.split_at(width);
            let mut word = [0; 8];
            word[..width].copy_from_slice(field);
            fields[at] = u64::from_le_bytes(word);
            bytes = rest;
        }
    }
    bytes
}

/// Decodes the compact row `bytes` of a unit under `mask` whose stated fields `shared` holds. Returns `None` when the
/// extent count is zero or the extent index is greater than or equal to it. `bytes` has length `compact_len(mask)`.
fn compact_row(bytes: &[u8], mask: u8, shared: &Shared) -> Option<Row> {
    let mut fields = *shared;
    let rest = read_fields(&bytes[OWN..], !mask & FIELD_MASK, &mut fields);
    debug_assert!(rest.is_empty());
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    // Each field read from its width's bytes fits its type.
    let [session, version, deadline_ns, lifetime, tail, index, count] = fields;
    let (index, count) = (index as u16, count as u16);
    (count > 0 && index < count).then(|| Row {
        key: bytes[..32].try_into().unwrap(),
        allocation: u64_at(32),
        session,
        version,
        deadline_ns,
        lifetime_ms: lifetime as u32,
        tail: tail as u16,
        index,
        count,
        extent: u64_at(40),
        print: 0,
        dest: 0,
        form: Form::Compact,
        visited: false,
    })
}

/// `payload` starts with the shared fields selected by `mask`, followed by `filled` packed row slots. `decode_compact`
/// appends to `rows` the decoded rows whose position in the unit lies in `keep` and returns whether all `filled` rows
/// decoded. It returns `false` when `mask` sets any bit outside [`FIELD_MASK`], `filled` lies outside `1..=capacity`,
/// a byte after the rows is nonzero, or a row is malformed. On a malformed row, `rows` retains the preceding rows
/// selected by `keep`.
fn decode_compact(
    write: BlockWrite,
    payload: &[u8],
    (filled, mask): (usize, u8),
    keep: std::ops::Range<usize>,
    rows: &mut Vec<Row>,
) -> bool {
    if mask & !FIELD_MASK != 0 || filled == 0 || filled > capacity(write, mask) {
        return false;
    }
    let (mut shared, len) = (Shared::default(), compact_len(mask));
    // `capacity` keeps the stated fields and the rows inside the unit's room, which `payload` holds.
    let (packed, unused) = read_fields(payload, mask, &mut shared).split_at(filled * len);
    if nonzero(unused) {
        return false;
    }
    let from = rows.len();
    let decoded = packed.chunks_exact(len);
    let decoded = decoded.map(|packed| compact_row(packed, mask, &shared));
    if keep.start == 0 && filled <= keep.end {
        rows.extend(decoded.map_while(|row| row));
        return rows.len() - from == filled;
    }
    keep_rows(decoded, keep, rows) == filled
}

/// Appends to `rows` each row of `decoded` whose position lies in `keep`, and returns the count of rows that decode
/// before the first malformed one.
fn keep_rows(
    decoded: impl Iterator<Item = Option<Row>>,
    keep: std::ops::Range<usize>,
    rows: &mut Vec<Row>,
) -> usize {
    let mut count = 0;
    for row in decoded.map_while(|row| row) {
        if keep.contains(&count) {
            rows.push(row);
        }
        count += 1;
    }
    count
}

/// The damage of one unit of a slot, or of the slot's counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitDamage {
    /// The unit's record header failed: magic, crc, identity or position.
    Header { unit: u32, mismatch: HeaderMismatch },
    /// The payload's chunk crc differs from the header's.
    Chunk { unit: u32 },
    /// A count, a reserved byte or a row is malformed, a data unit before the last is short, two intact units name
    /// different forms, the slot's minimum row count exceeds its charged capacity, or the decoded rows conflict with
    /// unit 0's counted rows or counted entries.
    Content { unit: u32 },
    /// The unit count unit 0 records differs from the count the store names.
    Units { recorded: u32, named: u32 },
    /// The device could not read the unit.
    Unread { unit: u32 },
}

/// The damage of a decoded slot: the first damage by the precedence [`SlotDecode::finish`] states, which names the
/// unit of a cross-unit inconsistency, and the undecoded units, split by whether a read may still load them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damage {
    pub first: UnitDamage,
    /// Units that failed their identity, crc or content check; the entries with a row on them are lost.
    pub failed: Vec<u32>,
    /// Units the device could not read; a later read of the slot may load them.
    pub unread: Vec<u32>,
    /// `other` is true when `failed` is nonempty and every unit in `failed` decodes under the other block-write
    /// encoding: its header, its chunk crc, its sector stamps under `Sealed`, and its counts or rows pass that
    /// encoding's unit checks.
    pub other: bool,
}

impl Damage {
    /// The alarm the damage raises: `Unreadable` when the first damage is a failed read, which a failed check
    /// outranks, and `StaleWrite` otherwise.
    pub fn alarm(&self) -> LoadRefusal {
        match self.first {
            UnitDamage::Unread { .. } => LoadRefusal::Unreadable,
            _ => LoadRefusal::StaleWrite,
        }
    }

    /// Returns `Limit` when `failed` is nonempty and every unit in `failed` verifies under the other block-write
    /// encoding. Otherwise returns `Saved`.
    pub fn cause(&self) -> LoadCause {
        match self.other {
            true => LoadCause::Limit,
            false => LoadCause::Saved,
        }
    }
}

pub const SPARES: usize = 1;

pub(super) const LANDED_READS: usize = 32;

/// One whole entry of a load: its identity, expiry and tail, the count of its extents in its chunk's run, and its
/// key's routing fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loaded {
    pub identity: Identity,
    pub deadline_ns: u64,
    pub lifetime_ms: u32,
    /// Bits 0 to 14 hold the record's tail and bit 15 the entry's read mark.
    tail: u16,
    pub extents: u16,
    pub print: u64,
}

const LOADED_MARK: u16 = 1 << 15;

const _: () = assert!(IO_UNIT <= LOADED_MARK as usize);

fn marked(tail: u16, visited: bool) -> u16 {
    match visited && tail < LOADED_MARK {
        true => tail | LOADED_MARK,
        false => tail,
    }
}

impl Loaded {
    /// `entry`, of at most `u16::MAX` extents, with its key's routing fingerprint `print`.
    fn of(entry: &CaptureEntry, print: u64) -> Self {
        Self {
            identity: identity_of(entry),
            deadline_ns: entry.deadline_ns,
            lifetime_ms: entry.lifetime_ms,
            tail: entry.tail,
            extents: entry.extents.len() as u16,
            print,
        }
    }

    fn of_member(member: &LiveEntry<'_>, print: u64) -> Self {
        Self {
            identity: *member.identity,
            deadline_ns: member.deadline_ns,
            lifetime_ms: member.lifetime_ms,
            tail: member.tail,
            extents: member.extents.len() as u16,
            print,
        }
    }

    pub(crate) fn expiry(&self) -> PortableExpiry {
        PortableExpiry {
            deadline_ns: self.deadline_ns,
            lifetime_ms: self.lifetime_ms,
        }
    }

    pub fn tail(&self) -> u16 {
        self.tail & !LOADED_MARK
    }

    pub fn visited(&self) -> bool {
        self.tail & LOADED_MARK != 0
    }
}

/// Whole entries in order, and their extents in one run: each entry's extents in sequence order, the entries' runs in
/// entry order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entries {
    entries: Vec<Loaded>,
    extents: Vec<u64>,
}

impl Entries {
    /// Entries with room for `entries` entries of `extents` extents in all; `None` when the allocator refuses it.
    fn reserved(entries: usize, extents: usize) -> Option<Self> {
        let mut held = Self::default();
        let room = [
            held.entries.try_reserve_exact(entries),
            held.extents.try_reserve_exact(extents),
        ];
        room.iter().all(Result::is_ok).then_some(held)
    }

    /// Entries that hold `entries` placeholder entries and `extents` zero extents, which a [`Regroup`] replaces in
    /// place; `None` when the allocator refuses it.
    fn placed(entries: usize, extents: usize) -> Option<Self> {
        let mut held = Self::reserved(entries, extents)?;
        let empty = Loaded {
            identity: Identity {
                key: [0; 32],
                allocation: 0,
                session: 0,
                version: 0,
            },
            deadline_ns: 0,
            lifetime_ms: 0,
            tail: 0,
            extents: 0,
            print: 0,
        };
        held.entries.resize(entries, empty);
        held.extents.resize(extents, 0);
        Some(held)
    }

    /// Appends `entry`, of at most `u16::MAX` extents, with its key's routing fingerprint `print`.
    #[cfg(test)]
    fn push(&mut self, entry: &CaptureEntry, print: u64) {
        self.entries.push(Loaded::of(entry, print));
        self.extents.extend_from_slice(&entry.extents);
    }
}

/// A destination's whole entries of one window, of the owner's stitching or of the suffix: a run of entries and of
/// their extents in storage the window's destinations share, less the entries a window job or the destination's seal
/// dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    held: Arc<Entries>,
    entries: std::ops::Range<usize>,
    extents: std::ops::Range<usize>,
    /// One bit per dropped entry of the run; empty while the chunk holds every entry.
    dropped: Mask,
}

impl Chunk {
    /// The chunk of every entry of `held`.
    fn of(held: Entries) -> Self {
        let (entries, extents) = (0..held.entries.len(), 0..held.extents.len());
        Self {
            held: Arc::new(held),
            entries,
            extents,
            dropped: Vec::new(),
        }
    }

    /// The entries the chunk holds.
    pub fn len(&self) -> usize {
        let dropped: u32 = self.dropped.iter().map(|word| word.count_ones()).sum();
        self.entries.len() - dropped as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The address and the entry capacity of the storage the chunk's run lies in.
    #[cfg(test)]
    pub(crate) fn storage(&self) -> (usize, usize) {
        (
            Arc::as_ptr(&self.held) as usize,
            self.held.entries.capacity(),
        )
    }

    /// Each entry of the run with its extents, in order, dropped or not.
    fn run(&self) -> impl Iterator<Item = (&Loaded, &[u64])> + Clone {
        let mut rest = &self.held.extents[self.extents.clone()];
        self.held.entries[self.entries.clone()]
            .iter()
            .map(move |entry| {
                let (own, later) = rest.split_at(usize::from(entry.extents));
                rest = later;
                (entry, own)
            })
    }

    /// Each entry the chunk holds with its place in the run and its extents, in order.
    pub fn placed(&self) -> impl Iterator<Item = (usize, &Loaded, &[u64])> {
        let kept = self
            .run()
            .enumerate()
            .filter(|(at, _)| !bit(&self.dropped, *at));
        kept.map(|(at, (entry, extents))| (at, entry, extents))
    }

    /// The entry at place `at` of the run, a place [`placed`](Self::placed) gave.
    ///
    /// # Panics
    ///
    /// When `at` lies past the run.
    pub fn at(&self, at: usize) -> &Loaded {
        &self.held.entries[self.entries.clone()][at]
    }

    pub fn paired(&self) -> bool {
        let run = &self.held.entries[self.entries.clone()];
        (run.iter()).any(|entry| !absent((entry.deadline_ns, entry.lifetime_ms)))
    }
}

#[cfg(test)]
impl Chunk {
    /// The chunk of `entries`, each with its key's routing fingerprint, in their order.
    pub(crate) fn holding(entries: &[(CaptureEntry, u64)]) -> Self {
        let extents = entries.iter().map(|(entry, _)| entry.extents.len()).sum();
        let mut held = Entries::reserved(entries.len(), extents).expect("the test chunk fits");
        for (entry, print) in entries {
            held.push(entry, *print);
        }
        Self::of(held)
    }

    /// This chunk less the entries at `places` of its run, dropped as a seal drops a superseded entry.
    pub(crate) fn without(mut self, places: &[usize]) -> Self {
        self.dropped.resize(self.entries.len().div_ceil(64), 0);
        for &at in places {
            self.dropped[at / 64] |= 1 << (at % 64);
        }
        self
    }
}

/// What left a slot unit or a suffix block unread: how a read ended without its bytes, or for a slot unit that the
/// reader reads alone, why the reader takes no bytes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadEnd {
    /// The device failed the read: the status as the driver returned it.
    Status(DeviceStatus),
    /// The read moved `transferred` bytes, fewer than it asked for.
    Short { transferred: u32 },
    /// A proven stop ended the read ahead of its completion, the volume cancelled it, or its submission met a
    /// command table that reads closed or stopped.
    Stopped,
    /// The read's submission was refused for good, so the read reached no device: by the driver for its reason,
    /// or with `None` by the command table's own check of the request.
    Refused(Option<RefusalReason>),
    /// The deadline of a load's reads of one unit alone passed ahead of the end of the unit's read alone, and no
    /// earlier read of it alone had failed.
    Late,
    /// The unit's one whole read alone failed its check, and the load, which held already, issued no second read of
    /// it.
    Unconfirmed,
}

impl std::fmt::Display for ReadEnd {
    /// `Status` prints its status in the `Debug` form, the spelling of a failed device step in an open reason's
    /// code, `Short` prints `Short(transferred)`, `Refused` prints `Refused(reason)` with the driver's reason by its
    /// name, or `Refused(Table)` for the command table's own refusal, and each other end prints its name. Each end is
    /// one word of its line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(status) => write!(f, "{status:?}"),
            Self::Short { transferred } => write!(f, "Short({transferred})"),
            Self::Stopped => f.write_str("Stopped"),
            Self::Refused(Some(reason)) => write!(f, "Refused({reason:?})"),
            Self::Refused(None) => f.write_str("Refused(Table)"),
            Self::Late => f.write_str("Late"),
            Self::Unconfirmed => f.write_str("Unconfirmed"),
        }
    }
}

/// One bit per entry of a chunk, in its entries' order; a missing word holds no bit.
type Mask = Vec<u64>;

type Route = (u64, u32, bool);

/// A named slot's load with its ancestry suffixes. A caller installs `shards` once `verdict` is `Ok` and
/// [`installable`](Self::installable) holds, raises the damage's alarm and reports the suffix; the warm install also
/// refuses a load that withheld a slot or suffix entry.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotLoad {
    /// `Ok` when the final entries pass the load guard, else the refusal by the precedence [`SlotDecode::finish`]
    /// states; the warm install also refuses an `Ok` load that withheld a slot or suffix entry.
    pub verdict: Result<(), LoadRefusal>,
    pub cause: Option<LoadCause>,
    final_set: bool,
    /// Each destination's final entries: the slot's whole entries of sessions the reader admits that the suffix left in
    /// place, in unit order, then the suffix's live entries, in replay order. Element `d` is destination `d`, which
    /// holds every entry whose fingerprint the index's shard reduction routes to the `d`th enabled shard; `d` is that
    /// shard's position among the enabled shards, not its shard index.
    pub shards: Vec<Vec<Chunk>>,
    pub damage: Option<Damage>,
    /// The replay's report, whose `superseded` names the suffix's superseded entries.
    pub suffix: SuffixReport,
    pub lost: Vec<u32>,
    /// The slot's entries a suffix entry superseded.
    pub slot_superseded: u64,
    /// The slot's entries withheld because the reader does not admit their session.
    pub slot_withheld: u64,
    /// The slot's whole entries the decode found on its intact units, before the suffix.
    pub slot_found: u64,
    pub disputed_units: u32,
    pub(crate) pair: Option<KeyPair>,
    /// `None` when no read of unit 0 passed its checks.
    pub version: Option<u32>,
    /// `second_reads` counts rereads when the decoder returns them for issuance, saturating at `u32::MAX`.
    pub second_reads: u32,
    /// What left [`first_unread_unit`](Self::first_unread_unit) unread, the end of the unit's own read where one
    /// failed, and how the read that left the suffix's `first_missed` LSN unread ended. Each is `None` where the
    /// place's two completed reads returned other bytes, where nothing is unread, and in a load that no reader
    /// finished.
    pub first_unit_read: Option<ReadEnd>,
    pub first_lsn_read: Option<ReadEnd>,
    /// The replay's patch, which the load holds until it is dropped: finishing a load then releases no large
    /// allocation while the helpers release the seals' buffers.
    patch: Arc<Patch>,
}

impl SlotLoad {
    /// The whole, warm load of `shards` under an empty suffix, as a guard that accepted them hands it over.
    #[cfg(test)]
    pub(crate) fn handed(shards: Vec<Vec<Chunk>>) -> Self {
        Self {
            verdict: Ok(()),
            cause: None,
            final_set: false,
            shards,
            damage: None,
            suffix: SuffixReport::default(),
            lost: Vec::new(),
            slot_superseded: 0,
            slot_withheld: 0,
            slot_found: 0,
            disputed_units: 0,
            pair: None,
            version: None,
            second_reads: 0,
            first_unit_read: None,
            first_lsn_read: None,
            patch: Arc::new(Patch::empty()),
        }
    }

    /// The lowest unit of a damaged slot that the load left unread, a lost one among them.
    pub fn first_unread_unit(&self) -> Option<u32> {
        let damage = self.damage.as_ref()?;
        damage.unread.iter().chain(&self.lost).copied().min()
    }

    /// Unread units and blocks may yield entries on a later read, so a caller rereads the slot before it installs a
    /// load with an unread unit or suffix block, and a load whose suffix history is damaged does not install.
    pub fn installable(&self) -> bool {
        let unread = self
            .damage
            .as_ref()
            .is_some_and(|damage| !damage.unread.is_empty());
        !unread && self.suffix.installable()
    }

    pub(crate) fn refused_by_final_set(&self) -> bool {
        self.final_set
    }

    #[cfg(test)]
    pub(crate) fn mark_final_set(&mut self) {
        self.final_set = true;
    }

    /// `replace_verdict` clears `final_set` because the caller supplies the replacement refusal.
    #[cfg(test)]
    pub(crate) fn replace_verdict(&mut self, refusal: LoadRefusal, cause: Option<LoadCause>) {
        (self.verdict, self.cause, self.final_set) = (Err(refusal), cause, false);
    }
}

/// One destination's share of the load guard: its slots and payload units through one bit each, and the whole entries
/// routed to it, whose keys its seal compares. One job at a time holds it (ONE-OWNER-PER-RANGE), and its flags are
/// unions over the facts it applied, whatever their order.
#[derive(Debug, Default)]
struct DestGuard {
    /// Set for every slot of the range an entry names, and every unit of the range an in-bounds extent covers.
    slots: Vec<u64>,
    marked: Vec<u64>,
    /// The whole entries routed here, in unit order, and the chunks among them no window job classified under the
    /// patch, by their place.
    chunks: Vec<Chunk>,
    pending: Vec<usize>,
    /// The key fingerprint of each entry in `chunks`, in their order.
    words: Vec<u64>,
    /// Two entries share a slot.
    slot: bool,
    /// Two in-bounds extents cover a common unit.
    overlap: bool,
    /// Set by [`seal`](Self::seal): `Key` when two entries share a key, or `Memory` when the allocator refused the key
    /// comparison's scratch.
    key: Option<LoadRefusal>,
    gone: Gone,
    sealed: bool,
    /// The bitmaps and key words the seal is done with, which [`Done::spent`] hands to the job's runner.
    spent: Vec<Vec<u64>>,
}

/// The guard requests the bitmap word of the span this many spans ahead of the one it marks, and a classification
/// requests the patch's filter words of the entry this many entries ahead of the one it judges.
const AHEAD: usize = 8;

#[cfg(test)]
thread_local! {
    /// Destination jobs on this thread check overlap only among one window's extents: a negative control.
    pub(crate) static PER_WINDOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Destination jobs run on this thread panic: the containment tests' planted helper failure.
    pub(crate) static PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Window jobs run on this thread panic.
    pub(crate) static WINDOW_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Replay jobs run on this thread panic.
    pub(crate) static REPLAY_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Counts the suffix replay passes that replay jobs ran on this thread.
    pub(crate) static REPLAYS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub(crate) static KEEP_DISPUTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static OWN_PAIR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When `KEEP_DISPUTED_UNITS` is true, window jobs on this thread keep second-read units even when the two reads
    /// disagree.
    pub(crate) static KEEP_DISPUTED_UNITS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Seals on this thread keep the entries the patch supersedes: a negative control.
    pub(crate) static KEEP_SUPERSEDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Seals on this thread keep every entry of a chunk no window job classified: a negative control.
    pub(crate) static SKIP_UNCLASSIFIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The seal of this destination, on this thread, finds its scratch refused.
    pub(crate) static SEAL_REFUSED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Destination jobs on this thread find the room for a window refused.
    pub(crate) static ROOM_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Window jobs on this thread find their chunk reservations refused.
    pub(crate) static CHUNKS_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// While `HELD` holds a list, it records each window decoded on this thread as
    /// `(first_unit, skip_count, row_count)`.
    pub(crate) static HELD: std::cell::RefCell<Option<Vec<(u32, usize, usize)>>> =
        const { std::cell::RefCell::new(None) };
    /// While `OPENED` holds a list, it records each window decoded on this thread as
    /// `(first_unit, skip_count, capacity)`, the last the extent capacity of the entry the window leaves open, 0 when
    /// it leaves none.
    pub(crate) static OPENED: std::cell::RefCell<Option<Vec<(u32, usize, usize)>>> =
        const { std::cell::RefCell::new(None) };
}

impl DestGuard {
    /// `apply` returns `true` after applying `facts`, or `false` before applying them if reserving storage for the
    /// window's fingerprints, chunks, or pending places fails.
    fn apply(&mut self, facts: Facts, dest: usize) -> bool {
        let stitched = Some(facts.stitched).filter(|stitched| !stitched.entries.is_empty());
        let stitched = stitched.map(Chunk::of);
        let added = stitched.as_ref().map_or(0, |chunk| chunk.entries.len());
        let added = added + facts.entries.entries.len();
        let room = [self.chunks.try_reserve(3), self.pending.try_reserve(2)];
        if self.words.try_reserve(added).is_err() || room.iter().any(Result::is_err) {
            return false;
        }
        #[cfg(test)]
        if ROOM_REFUSED.with(std::cell::Cell::get) {
            return false;
        }
        self.gone.add(facts.gone);
        #[cfg(test)]
        if PER_WINDOW.with(std::cell::Cell::get) {
            self.marked.fill(0);
        }
        let (slots, spans) = facts.marks.of(dest);
        // Each loop gathers its flag in a local and the guard takes it once: a flag updated in the guard for every
        // mark is a load, an `or` and a store of the guard's byte per mark, each load waiting on the store before it.
        let mut shared = false;
        for &slot in slots {
            shared |= mark(&mut self.slots, slot, slot + 1);
        }
        self.slot |= shared;
        // A window's spans land on bitmap words far apart, so the guard requests each span's first word while it
        // marks the spans before it.
        let words = self.marked.as_ptr();
        let mut overlap = false;
        for (at, &(start, end)) in spans.iter().enumerate() {
            if let Some(&(ahead, _)) = spans.get(at + AHEAD) {
                hint(words.wrapping_add((ahead / 64) as usize).cast());
            }
            overlap |= mark(&mut self.marked, start, end);
        }
        self.overlap |= overlap;
        // A chunk the patch classified holds its drops; any other waits for the seal.
        let chunks = [(stitched, false), (Some(facts.entries), facts.classified)];
        for (chunk, classified) in chunks {
            let Some(chunk) = chunk.filter(|chunk| !chunk.entries.is_empty()) else {
                continue;
            };
            let keys = chunk
                .run()
                .map(|(entry, _)| fingerprint(&entry.identity.key));
            self.words.extend(keys);
            if !classified {
                self.pending.push(self.chunks.len());
            }
            self.chunks.push(chunk);
        }
        true
    }

    /// Allocates the bits of `context`'s ranges once; false when the allocator refuses either. The key words start
    /// empty and [`apply`](Self::apply) grows them by doubling, so every guard holds fewer than twice its entries, or
    /// four words, whatever the routing.
    fn allocate(&mut self, context: &Context) -> bool {
        if self.slots.is_empty() {
            let (slots, units) = (context.slots.div_ceil(64), context.units.div_ceil(64));
            match (zeros(slots as usize), zeros(units as usize)) {
                (Some(slots), Some(marked)) => (self.slots, self.marked) = (slots, marked),
                _ => return false,
            }
        }
        true
    }

    /// Whether two entries here share a key: the batch guard's sort of their fingerprints and comparison of the keys of
    /// every run of equal fingerprint bits. Equal keys route to one destination, so the destinations' checks together
    /// cover every pair. The unit bitmap, whose flags are final, becomes the sort's scratch as it stands, grown to the
    /// entries when they outnumber its words. `Memory` when the allocator refuses that growth.
    fn shared_key(&mut self) -> Option<LoadRefusal> {
        let mut words = std::mem::take(&mut self.words);
        let mut aux = std::mem::take(&mut self.marked);
        let count = words.len();
        let more = count.saturating_sub(aux.len());
        if aux.try_reserve_exact(more).is_err() {
            return Some(LoadRefusal::Memory);
        }
        aux.resize(aux.len() + more, 0);
        let high = key_high(count);
        for (at, word) in words.iter_mut().enumerate() {
            *word = *word & high | at as u64;
        }
        let starts: Vec<usize> = (self.chunks.iter())
            .scan(0, |start, chunk| {
                Some(std::mem::replace(start, *start + chunk.entries.len()))
            })
            .collect();
        let key_at = |at: usize| {
            let chunk = starts.partition_point(|&start| start <= at) - 1;
            let run = &self.chunks[chunk];
            &run.held.entries[run.entries.start + at - starts[chunk]]
                .identity
                .key
        };
        let shared = shared_key(key_at, &mut words, &mut aux[..count], high);
        self.spent.extend([words, aux]);
        shared.then_some(LoadRefusal::Key)
    }

    /// Sets the slot bitmap, whose flags are final, aside as spent, compares the keys of every entry here, which
    /// spends the unit bitmap and the key words, then classifies each chunk no window job classified under `patch`:
    /// its drops, like those the window jobs made, leave the kept units. A dropped entry stays in its window's
    /// storage, and its chunk leaves it out.
    fn seal(&mut self, patch: &Patch, context: &Context) {
        self.spent.push(std::mem::take(&mut self.slots));
        self.key = self.shared_key();
        self.sealed = true;
        if self.key == Some(LoadRefusal::Memory) {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        #[cfg(test)]
        let pending = match SKIP_UNCLASSIFIED.with(std::cell::Cell::get) {
            true => Vec::new(),
            false => pending,
        };
        for at in pending {
            let gone = classify(&mut self.chunks[at], Some(patch), context);
            self.gone.add(gone);
        }
    }
}

/// `Gone` counts dropped entries for one destination and separately tallies entries a patch superseded and entries
/// the reader withheld because it rejected their session.
#[derive(Debug, Default, Clone, Copy)]
struct Gone {
    dropped: u64,
    superseded: u64,
    withheld: u64,
}

impl Gone {
    fn add(&mut self, more: Self) {
        self.dropped += more.dropped;
        self.superseded += more.superseded;
        self.withheld += more.withheld;
    }
}

/// Whether bit `at` of `bits` is set; a missing word holds no bit.
fn bit(bits: &[u64], at: usize) -> bool {
    bits.get(at / 64)
        .is_some_and(|word| word >> (at % 64) & 1 == 1)
}

/// Drops from `chunk` each entry it still holds of a session the reader of `context` does not admit and, under a
/// `patch`, each one the patch excludes or supersedes, and returns what the drops take. A chunk that drops no entry
/// keeps an empty mask.
fn classify(chunk: &mut Chunk, patch: Option<&Patch>, context: &Context) -> Gone {
    let patch = patch.filter(|patch| !patch.is_empty());
    let (mut gone, mut dropped) = (Gone::default(), std::mem::take(&mut chunk.dropped));
    let (mut ahead, mut seek) = (chunk.run().skip(AHEAD), Seek::default());
    for (at, (entry, extents)) in chunk.run().enumerate() {
        if let (Some(patch), Some((entry, extents))) = (patch, ahead.next()) {
            patch.request(&entry.identity, extents);
        }
        if bit(&dropped, at) {
            continue;
        }
        let misfit = !admits(&entry.identity, &entry.identity, context.reader);
        let fate = match patch {
            Some(patch) if !misfit => patch.fate(&mut seek, &entry.identity, extents),
            _ => Fate::Kept,
        };
        #[cfg(test)]
        let fate = match fate {
            Fate::Superseded if KEEP_SUPERSEDED.with(std::cell::Cell::get) => Fate::Kept,
            fate => fate,
        };
        if let (Fate::Excluded, Some(places)) = (fate, &context.places) {
            places.excluded(entry.identity.allocation);
        }
        if misfit || fate != Fate::Kept {
            dropped.resize(chunk.entries.len().div_ceil(64), 0);
            dropped[at / 64] |= 1 << (at % 64);
            gone.add(Gone {
                dropped: 1,
                superseded: u64::from(fate == Fate::Superseded),
                withheld: u64::from(misfit),
            });
        }
    }
    drop(ahead);
    chunk.dropped = dropped;
    gone
}

fn verdict(
    context: &Context,
    tally: Tally,
    (found, entries): (u64, u64),
    guards: &[DestGuard],
) -> Result<(), (LoadRefusal, Option<LoadCause>, bool)> {
    let (_, capacity) = context.checked.map_err(|refusal| (refusal, None, false))?;
    let slot = guards.iter().any(|g| g.slot);
    let key = guards.iter().find_map(|g| g.key);
    let n_max = context.limits.n_max as u64;
    let (saved, limit) = (Some(LoadCause::Saved), Some(LoadCause::Limit));
    let slot_rules = [
        (found > n_max, LoadRefusal::Entries, limit),
        (tally.shape, LoadRefusal::Bounds, saved),
        (
            key.is_some(),
            key.unwrap_or(LoadRefusal::Key),
            saved.filter(|_| key == Some(LoadRefusal::Key)),
        ),
        (
            tally.slot || slot,
            LoadRefusal::Slot,
            if slot { saved } else { limit },
        ),
        (
            tally.bounds,
            LoadRefusal::Bounds,
            if tally.indirect { saved } else { limit },
        ),
        (tally.total > capacity, LoadRefusal::Units, limit),
        (
            guards.iter().any(|g| g.overlap),
            LoadRefusal::Overlap,
            saved,
        ),
    ];
    let final_rules = [(entries > n_max, LoadRefusal::Entries, limit)];
    let first = |rules: &[(bool, LoadRefusal, Option<LoadCause>)], final_set| {
        let failed = rules.iter().find(|(fails, ..)| *fails);
        failed.map(|&(_, refusal, cause)| (refusal, cause, final_set))
    };
    let refused = first(&slot_rules, false).or_else(|| first(&final_rules, true));
    refused.map_or(Ok(()), Err)
}

fn shares(limits: &LoadLimits, destinations: usize) -> (u64, u64) {
    let count = destinations.max(1) as u64;
    let payload = limits.payload_end.saturating_sub(limits.payload_start);
    let slots = slot_bits(limits).div_ceil(count).max(1);
    (slots, payload.div_ceil(count).max(1))
}

/// The rows the decode's estimate charges: [`ROWS`] rows for each named data unit, capped at the
/// `(slot_units - 1) · ROWS` rows the slot holds.
pub(crate) fn rows_bound(units: u32, slot_units: u32) -> u128 {
    u128::from(charged_rows(units, slot_units))
}

const fn charged_rows(units: u32, slot_units: u32) -> u64 {
    let rows = units.saturating_sub(1) as u64 * UNIT_ENTRIES;
    let room = slot_rows(slot_units);
    if rows < room { rows } else { room }
}

const fn past_charge(units: u32, slot_units: u32) -> bool {
    let data = units.saturating_sub(1) as u64;
    let (atomic, sealed) = (least(BlockWrite::Atomic), least(BlockWrite::Sealed));
    let fewest = if atomic < sealed { atomic } else { sealed } as u64;
    data >= 2 && (data - 1) * fewest >= charged_rows(units, slot_units)
}

/// `split_reads` bounds how many of `reads` span two windows in a slot that loads warm. A read spans two windows when
/// its rows exceed the first window's capacity. Each split requires a distinct compact data unit before the last, so
/// a slot with fewer than two data units splits none. When the data units before the last, at the smaller [`least`]
/// capacity across both encodings, account for at least [`charged_rows`] rows, a compact slot loads cold and
/// [`SlotDecode::join`] clears the facts of its windows, so `split_reads` returns 0.
pub(crate) fn split_reads(units: u32, slot_units: u32, reads: usize) -> usize {
    let data = units.saturating_sub(1) as usize;
    match data >= 2 && !past_charge(units, slot_units) {
        true => reads.min(data - 1),
        false => 0,
    }
}

fn touched(units: u32, window_len: u128) -> (u128, u128) {
    let per = (window_len / UNIT_LEN as u128).max(1);
    (per, u128::from(units.saturating_sub(1)).div_ceil(per) + 1)
}

/// [`SlotDecode::bytes`] uses this estimate to charge for chunk state: per window of the slot and destination, four
/// chunk handles, four pending places, and two four-word masks; and per window, the `Arc` block of the one chunk the
/// owner stitches when the window completes an entry an earlier window opened. Each read [`split_reads`] counts adds
/// its second window.
pub(crate) fn chunk_bytes(
    (units, slot_units): (u32, u32),
    destinations: usize,
    window_len: u128,
) -> u128 {
    let (_, touched) = touched(units, window_len);
    let reads = usize::try_from(touched).unwrap_or(usize::MAX);
    let windows = touched + split_reads(units, slot_units, reads) as u128;
    let chunk = 4 * size_of::<Chunk>() + 4 * size_of::<usize>() + 2 * size_of::<[u64; 4]>() + 32;
    // An `Arc` block holds two counts beside its value.
    let stitched = 2 * size_of::<usize>() + size_of::<Entries>();
    windows * (destinations.max(1) as u128 * chunk as u128 + stitched as u128)
}

/// The bytes the guards of a decode of `units` units under `limits` over `destinations` destinations hold at most in
/// their buffers, whatever the routing of the rows: each guard's slot and unit bitmaps and the four key words of a
/// vector's least capacity, and per row of a full slot its key fingerprint word, which may double while its guard's
/// words grow, beside the seal's sort scratch.
pub(crate) fn guard_buffers(
    (units, slot_units): (u32, u32),
    limits: &LoadLimits,
    destinations: usize,
) -> u128 {
    let count = destinations.max(1);
    let rows = rows_bound(units, slot_units);
    let guard = guard_len(shares(limits, count)) + 4 * size_of::<u64>() as u128;
    count as u128 * guard + rows * 3 * size_of::<u64>() as u128
}

fn guard_len((slots, payload): (u64, u64)) -> u128 {
    u128::from(slots.div_ceil(64) + payload.div_ceil(64)) * 8
}

/// The bytes of one destination's slot and unit bitmaps under `limits` over `destinations` destinations, which a
/// destination job holds under its input charge; a pool whose `input_bytes` is below it admits no destination job.
pub fn guard_bytes(limits: &LoadLimits, destinations: usize) -> usize {
    guard_len(shares(limits, destinations)) as usize
}

/// The slots a slot bitmap covers: the slot count, at most `2^32`, since a slot index is the high 32 bits of an
/// allocation tag.
fn slot_bits(limits: &LoadLimits) -> u64 {
    (limits.slot_count as u64).min(1 << 32)
}

/// Sets bits `[start, end)` of `bits`, which holds at least `end` bits, and returns whether any was already set.
pub(crate) fn mark(bits: &mut [u64], start: u64, end: u64) -> bool {
    let mut seen = false;
    let mut at = start;
    while at < end {
        let low = at % 64;
        let len = (end - at).min(64 - low);
        let mask = (u64::MAX >> (64 - len)) << low;
        let word = &mut bits[(at / 64) as usize];
        seen |= *word & mask != 0;
        *word |= mask;
        at += len;
    }
    seen
}

/// What every job of one slot decode reads, and its `destinations` destinations: destination `d` owns the keys whose
/// `hasher` fingerprints route to the `d`th of `destinations` enabled shards, the slots `[d·slots, (d+1)·slots)` and
/// the payload units `d·units` to `(d+1)·units` past the payload start, so every key, slot and unit has one
/// destination.
#[derive(Debug)]
struct Context {
    crc: Crc32c,
    write: BlockWrite,
    checkpoint: Checkpoint,
    reader: u64,
    named: u32,
    config: ValidRecordConfig,
    layout: RecordLayout,
    limits: LoadLimits,
    checked: Result<(RecordPricer, u64), LoadRefusal>,
    hasher: KeyHasher,
    routing: std::sync::OnceLock<Option<KeyHasher>>,
    /// A successful `routing.set(stated)` with `marks == false` sets `unmarked` to true, indicating that every row in the slot is free of read marks.
    unmarked: std::sync::atomic::AtomicBool,
    places: Option<Arc<ReadPlaces>>,
    destinations: usize,
    slots: u64,
    units: u64,
    /// The rows [`SlotDecode::bytes`] charges: [`ROWS`] rows for each named data unit, capped at the slot's rows.
    charged_rows: u64,
    /// When `past_charge` is true, the named unit count guarantees that a compact slot loads cold.
    past_charge: bool,
}

/// What decoded units add to a decode: unit 0's counts and whether it contradicts them or the named count, the data
/// rows, the first short data unit before the last, and the checks the decoder can perform on each row independently:
/// an entry's shape, an extent's or last record's bounds, a slot past the count, and the in-bounds extent total.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    counts: Option<(u64, u64)>,
    unit_0: bool,
    later: bool,
    rows: u64,
    short: Option<usize>,
    shape: bool,
    bounds: bool,
    /// A row's extent failed [`direct`], which selects `Saved` over `Limit` when `bounds` refuses.
    indirect: bool,
    /// A unit failed [`Context::unit`] under the reader's block-write encoding and under the other one.
    damaged: bool,
    slot: bool,
    total: u64,
    /// For each form code, `forms` stores 0 until the first unit arrives, then stores `unit.saturating_add(1)`. Ascending unit order makes that unit the lowest.
    forms: [u32; 4],
    /// A compact data unit passed every check of its form.
    compact: bool,
    top: Option<u32>,
    pair: Option<KeyPair>,
    hand: Option<Hand>,
}

impl Tally {
    /// Adds the tally of later units.
    fn add(&mut self, later: Tally) {
        self.counts = self.counts.or(later.counts);
        self.unit_0 |= later.unit_0;
        self.later |= later.later;
        self.rows += later.rows;
        self.short = self.short.or(later.short);
        self.shape |= later.shape;
        self.bounds |= later.bounds;
        self.indirect |= later.indirect;
        self.damaged |= later.damaged;
        self.slot |= later.slot;
        self.total = self.total.saturating_add(later.total);
        for (held, later) in self.forms.iter_mut().zip(later.forms) {
            *held = if *held == 0 { later } else { *held };
        }
        self.compact |= later.compact;
        self.top = later.top.or(self.top);
        self.pair = self.pair.or(later.pair);
        self.hand = self.hand.or(later.hand);
    }

    /// Units arrive in ascending order, so the first unit recorded for each form code is the lowest.
    fn form(&mut self, code: u32, unit: u32) {
        let held = &mut self.forms[code as usize];
        *held = if *held == 0 {
            unit.saturating_add(1)
        } else {
            *held
        };
    }

    fn has_compact(&self) -> bool {
        self.forms[Form::Compact as usize] != 0
    }

    fn version(&self) -> Option<u32> {
        let stated = |form: &Form| self.forms[*form as usize] == 1;
        let form = [Form::Rows, Form::Compact, Form::Placed]
            .into_iter()
            .find(stated)?;
        let parts = self.pair.map_or(0, |_| STATES_PAIR) | self.hand.map_or(0, |_| STATES_HAND);
        Some(version(form, parts))
    }

    /// `past` compares the combined row count with `charged` when the tally includes `Form::Compact`.
    fn past(&self, charged: u64) -> bool {
        self.has_compact() && self.rows > charged
    }

    fn clears(&self, charged: u64, past_charge: bool) -> bool {
        self.past(charged) || (past_charge && self.compact)
    }

    /// `mixed` returns the earliest decoded unit whose form code differs from the first decoded unit's, or `None` if fewer than two codes occur.
    fn mixed(&self) -> Option<u32> {
        let mut lowest = self.forms.map(|unit| unit.wrapping_sub(1));
        lowest.sort_unstable();
        (lowest[1] != u32::MAX).then_some(lowest[1])
    }
}

/// What a window job counts and collects for one destination as it checks its rows: the openers routed to it, the
/// rows from each of them up to the next opener, and the slots and extent spans of its ranges, relative to them.
#[derive(Debug, Default)]
struct Routed {
    openers: usize,
    /// The window's rows from each opener routed here up to the next opener: the most extents the window's own
    /// entries here hold.
    rows: usize,
    slots: Vec<u64>,
    spans: Vec<(u64, u64)>,
}

/// One window's slots and extent spans, each destination's in one run: `ends[d]` is the end of destination `d`'s
/// slots and of its spans.
#[derive(Debug, Default)]
struct Marks {
    slots: Vec<u64>,
    spans: Vec<(u64, u64)>,
    ends: Vec<(usize, usize)>,
}

impl Marks {
    /// The slots and the spans of destination `dest`.
    fn of(&self, dest: usize) -> (&[u64], &[(u64, u64)]) {
        let (from, to) = (
            dest.checked_sub(1).map_or((0, 0), |at| self.ends[at]),
            self.ends[dest],
        );
        (&self.slots[from.0..to.0], &self.spans[from.1..to.1])
    }
}

/// One window's facts for one destination: the window's marks, which hold the destination's slots and spans, and the
/// whole entries routed to it: the entries the window completed that opened before it, then the window's own, whose
/// chunk contains the entries the window's job kept.
#[derive(Debug)]
struct Facts {
    marks: Arc<Marks>,
    stitched: Entries,
    entries: Chunk,
    /// What the entries the window's job dropped take, and whether the job held the patch: a job without it drops
    /// only the entries of a session the reader does not admit.
    gone: Gone,
    classified: bool,
}

impl Facts {
    fn clear(&mut self, empty: &Chunk) {
        (self.stitched, self.entries) = (Entries::default(), empty.clone());
        self.gone = Gone::default();
    }
}

#[derive(Debug)]
pub struct Window {
    context: Arc<Context>,
    first: u32,
    count: u32,
    bytes: Vec<u8>,
    patch: Option<Arc<Patch>>,
    /// The most rows the window holds: [`ROWS`] for each unit of its read.
    room: usize,
    /// When the previous window ends partway through this window's first unit, `rest` counts the rows of that unit the
    /// previous window holds.
    rest: Option<usize>,
    /// `confirms` supplies first-read unit numbers and `Seen` records for comparison on the second read.
    confirms: Option<Arc<[(u32, Seen)]>>,
    undecoded: Vec<u32>,
    lost: Vec<u32>,
}

pub(in crate::storage) struct Alone {
    pub bytes: Vec<u8>,
    pub failed: Vec<u32>,
    pub lost: Vec<u32>,
    pub unread: Vec<u32>,
}

/// `Failed` pairs a unit's failed check with the checksum of the full unit.
type Failed = (UnitDamage, u32);

/// `Seen` pairs a unit's first-read result with the checksum of the full unit: the failed check, or `None` when
/// the read opened the unit. A unit that the first read returned no bytes of holds `UnitDamage::Unread` and 0.
type Seen = (Option<UnitDamage>, u32);

/// A decoded window: each undecoded unit with its failed check or `None` when unread, and its regroup, tally and facts.
#[derive(Debug)]
pub struct WindowOut {
    context: Arc<Context>,
    first: u32,
    count: u32,
    damage: Vec<(u32, Option<Failed>)>,
    lost: Vec<u32>,
    /// `opened` pairs each unit opened on the first read with its full-unit checksum.
    opened: Vec<(u32, u32)>,
    regroup: Regroup,
    tally: Tally,
    facts: Vec<Facts>,
    /// A reservation for the window's entry chunks failed.
    refused: bool,
    confirms: bool,
    disputed: u32,
    /// `SlotDecode::keep_spare` can retain the window's read buffer for reuse.
    bytes: Vec<u8>,
    /// The unit whose rows pass the window's room and the count of its rows the window holds.
    rest: Option<(u32, usize)>,
    room: usize,
}

/// A destination's guard, the facts of each stitched window it applies next, and the patch it seals with once every
/// unit stitched.
#[derive(Debug)]
pub struct DestJob {
    context: Arc<Context>,
    dest: usize,
    guard: DestGuard,
    windows: Vec<Facts>,
    applied: usize,
    patch: Option<Arc<Patch>>,
    refused: bool,
}

#[derive(Debug)]
pub struct ReplayJob {
    context: Arc<Context>,
    prefix: Layout,
    cut: u64,
    ancestry: Vec<Suffix>,
    fold: Option<Result<Fold, LoadRefusal>>,
    apart: Option<(Option<Lists>, Settle)>,
    marks: Vec<Mark>,
    sums: Vec<u32>,
    reads: Vec<(u64, u64, Vec<u8>)>,
    last: bool,
}

#[derive(Debug, Clone, Copy)]
struct Mark {
    first: u64,
    count: u32,
    at: Option<std::num::NonZeroU32>,
}

type Reads = BTreeMap<u64, (u64, Vec<u8>)>;

type Firsts = BTreeMap<u64, (u64, Vec<u32>)>;

fn image(bytes: &[u8], place: u64) -> Option<&[u8]> {
    let at = place as usize * UNIT_LEN;
    bytes.get(at..at + UNIT_LEN)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reread {
    /// The slot read of `count` units from unit `first`.
    Units { first: u32, count: u32 },
    /// The suffix read of `count` blocks from LSN `lsn`.
    Blocks { lsn: u64, count: u64 },
}

#[derive(Debug)]
struct Replayed {
    patch: Arc<Patch>,
    report: SuffixReport,
    chunks: Vec<Chunk>,
    unrouted: Option<Live>,
}

#[derive(Debug)]
pub struct Settled {
    context: Arc<Context>,
    patch: Unlisted,
    lists: Option<Listed>,
    report: SuffixReport,
    chunks: Vec<Chunk>,
    unrouted: Option<Live>,
    firsts: Firsts,
    taken: usize,
}

#[derive(Debug)]
pub struct ListsJob {
    context: Arc<Context>,
    lists: Lists,
}

#[derive(Debug)]
pub struct ListsDone {
    context: Arc<Context>,
    lists: Listed,
}

#[derive(Debug)]
pub struct RouteJob {
    context: Arc<Context>,
    live: Live,
}

#[derive(Debug)]
pub struct RoutedLive {
    context: Arc<Context>,
    chunks: Vec<Chunk>,
}

/// A job of one slot decode. It owns what it writes and shares only the decode's immutable context and patches, so
/// [`run`] runs it anywhere.
#[derive(Debug)]
#[must_use]
pub enum Work {
    Window(Box<Window>),
    Dest(Box<DestJob>),
    Replay(Box<ReplayJob>),
    Lists(Box<ListsJob>),
    Route(Box<RouteJob>),
}

/// A finished [`Work`], which [`SlotDecode::landed`] adopts.
#[derive(Debug)]
#[must_use]
pub enum Done {
    Window(Box<WindowOut>),
    Dest(Box<DestJob>),
    Replay(Box<Settled>),
    Lists(Box<ListsDone>),
    Folded(Box<ReplayJob>),
    Routed(Box<RoutedLive>),
}

impl Done {
    /// Takes the buffers a sealed destination job is done with. A runner on another thread than the decode's frees
    /// them after it handed the job back, so their release, which the kernel serializes across threads, stays off
    /// the path to [`SlotDecode::finish`]; a job landed with them frees them with its guard.
    pub fn spent(&mut self) -> Vec<Vec<u64>> {
        match self {
            Self::Dest(job) => std::mem::take(&mut job.guard.spent),
            _ => Vec::new(),
        }
    }
}

/// Runs `work`: a window's decode, a destination's guard applying its windows' facts and sealing, or the replay.
pub fn run(work: Work) -> Done {
    match work {
        Work::Window(window) => Done::Window(Box::new(window.decode())),
        Work::Dest(mut job) => {
            #[cfg(test)]
            assert!(
                !PANIC.with(std::cell::Cell::get),
                "a planted slot job panic"
            );
            job.refused |= !job.guard.sealed && !job.guard.allocate(&job.context);
            if job.refused || job.guard.sealed {
                return Done::Dest(job);
            }
            for facts in std::mem::take(&mut job.windows) {
                job.applied += 1;
                if !job.guard.apply(facts, job.dest) {
                    job.refused = true;
                    return Done::Dest(job);
                }
            }
            if let Some(patch) = &job.patch {
                job.guard.seal(patch, &job.context);
                #[cfg(test)]
                if SEAL_REFUSED.with(std::cell::Cell::get) == Some(job.dest) {
                    job.guard.key = Some(LoadRefusal::Memory);
                }
            }
            job.refused |= job.guard.key == Some(LoadRefusal::Memory);
            Done::Dest(job)
        }
        Work::Replay(job) => job.replay(),
        Work::Lists(job) => {
            let ListsJob { context, lists } = *job;
            let lists = lists.listed();
            Done::Lists(Box::new(ListsDone { context, lists }))
        }
        Work::Route(job) => {
            let RouteJob { context, live } = *job;
            let router = context.router().unwrap_or(&context.hasher);
            let chunks = context.routed(router, &live);
            Done::Routed(Box::new(RoutedLive { context, chunks }))
        }
    }
}

impl ReplayJob {
    fn after(&self, lsn: u64) -> Option<u64> {
        let mut runs = replayed(&self.ancestry, self.cut, &self.prefix);
        let run = runs.find(|run| run.start.max(lsn) < run.end)?;
        Some(run.start.max(lsn))
    }

    fn replay(mut self: Box<Self>) -> Done {
        #[cfg(test)]
        assert!(!REPLAY_PANIC.with(std::cell::Cell::get));
        if let Some((_, settle)) = self.apart.take() {
            return Done::Replay(Box::new(self.finish(settle, None)));
        }
        let context = Arc::clone(&self.context);
        let fold = self.fold.get_or_insert_with(|| {
            Fold::new(
                (context.crc, context.write),
                (context.checkpoint.shard, context.reader),
                (&self.prefix, &context.limits),
                (self.cut, &self.ancestry),
            )
        });
        for (first, count, bytes) in &mut self.reads {
            let whole = bytes.len() / UNIT_LEN == *count as usize;
            let at = std::num::NonZeroU32::new(self.sums.len() as u32 + 1);
            self.marks.push(Mark {
                first: *first,
                count: *count as u32,
                at: at.filter(|_| whole),
            });
            if whole {
                let units = bytes.as_chunks::<UNIT_LEN>().0.iter();
                self.sums
                    .extend(units.map(|unit| context.crc.checksum(unit)));
            }
            if let Ok(fold) = fold {
                fold.take(*first, *count, bytes);
            }
        }
        if self.last {
            let (lists, settle) = match self.fold.take() {
                Some(Ok(fold)) => fold.apart(),
                _ => {
                    let first = self.ancestry.first();
                    let first = first.map_or(self.cut, |suffix| suffix.start.max(self.cut));
                    let refused = SuffixReport {
                        unread: vec![first],
                        ..SuffixReport::default()
                    };
                    (Lists::default(), Settle::refused(refused))
                }
            };
            if lists.is_empty() {
                let lists = lists.listed();
                return Done::Replay(Box::new(self.finish(settle, Some(lists))));
            }
            self.apart = Some((Some(lists), settle));
        }
        Done::Folded(self)
    }

    fn finish(self, settle: Settle, lists: Option<Listed>) -> Settled {
        #[cfg(test)]
        REPLAYS.with(|replays| replays.set(replays.get() + 1));
        let context = Arc::clone(&self.context);
        let (live, report, patch, checked) = settle.settled();
        if let Some(places) = &context.places {
            places.replayed(&live);
        }
        let firsts = self.judged(&report, &checked).into_iter().map(|at| {
            let Mark { first, count, at } = self.marks[at];
            let sums = at.map_or_else(Vec::new, |at| {
                let from = at.get() as usize - 1;
                self.sums[from..from + count as usize].to_vec()
            });
            (first, (u64::from(count), sums))
        });
        let firsts = firsts.collect();
        let (chunks, unrouted) = match context.router() {
            Some(router) => (context.routed(router, &live), None),
            None => (Vec::new(), Some(live)),
        };
        Settled {
            context,
            patch,
            lists,
            report,
            chunks,
            unrouted,
            firsts,
            taken: self.reads.len(),
        }
    }

    fn judged(&self, report: &SuffixReport, checked: &[(u64, u64)]) -> BTreeSet<usize> {
        let holes = report.damage.iter().chain(&report.tails);
        let holes = holes.filter(|hole| hole.cause != BlockHole::Unread);
        let ranges = checked.iter().flat_map(|&(from, at)| from..=at);
        let rested = (holes.map(|hole| hole.lsn))
            .chain(report.other.iter().copied())
            .chain(ranges);
        let holding = |lsn: u64| {
            let place = self.marks.partition_point(|mark| mark.first <= lsn);
            let place = place.checked_sub(1)?;
            let mark = self.marks[place];
            (lsn - mark.first < u64::from(mark.count) && mark.at.is_some()).then_some(place)
        };
        let mut judged: BTreeSet<usize> = rested.filter_map(holding).collect();
        for tail in report.tails.iter().filter(|_| report.missed == 0) {
            let mut suffixes = replayed(&self.ancestry, self.cut, &self.prefix);
            let Some(suffix) = suffixes.find(|lsns| lsns.contains(&tail.lsn)) else {
                continue;
            };
            let behind = |mark: &Mark| {
                let end = suffix
                    .end
                    .min(mark.first.saturating_add(u64::from(mark.count)));
                mark.first.max(tail.lsn + 1) < end
            };
            judged.extend((0..self.marks.len()).filter(|&at| behind(&self.marks[at])));
        }
        // A suffix that holds a withheld entry takes a second read of each of its blocks.
        let withheld = (report.withheld_suffixes.iter())
            .filter_map(|&at| replayed(&self.ancestry, self.cut, &self.prefix).nth(at))
            .flatten();
        judged.extend(withheld.filter_map(holding));
        judged
    }
}

impl Window {
    /// Checks, routes, and regroups each unit's decoded rows. If decoding fails, the decoder checks the unit against
    /// the other block-write encoding. If both checks fail, it sets the tally's `damaged` flag.
    fn decode(self) -> WindowOut {
        #[cfg(test)]
        assert!(!WINDOW_PANIC.with(std::cell::Cell::get));
        self.held()
    }

    /// The window retains up to `self.room` rows in unit order.
    fn held(self) -> WindowOut {
        let (context, first) = (&self.context, self.first);
        let (mut damage, mut tally) = (Vec::new(), Tally::default());
        let mut disputed = 0;
        // Every decoded unit's rows lie in one vector, each unit's in the range it decoded to.
        let mut rows: Vec<Row> = Vec::with_capacity(self.room);
        let (mut units, mut rest) = (Vec::with_capacity(self.count as usize), None);
        for unit in first..first + self.count {
            let (at, from) = ((unit - first) as usize * UNIT_LEN, rows.len());
            let start = if unit == first {
                self.rest.unwrap_or(0)
            } else {
                0
            };
            let fits = if rest.is_some() {
                0
            } else {
                self.room - rows.len()
            };
            let keep = start..start + fits;
            let (mut counted, before) = (Tally::default(), tally);
            let decoded = match self.bytes.get(at..at + UNIT_LEN) {
                Some(bytes) if !self.undecoded.contains(&unit) => {
                    let tally = if self.rest.is_some() {
                        &mut counted
                    } else {
                        &mut tally
                    };
                    let decoded =
                        context.unit(context.write, unit, bytes, tally, (&mut rows, keep.clone()));
                    let seen = |failed| (unit, (failed, context.crc.checksum(bytes)));
                    let first = self.confirms.as_deref().filter(|_| self.rest.is_none());
                    #[cfg(test)]
                    let first = first.filter(|_| !KEEP_DISPUTED_UNITS.with(std::cell::Cell::get));
                    let lacked = first.is_some_and(|first| {
                        first.contains(&(unit, (Some(UnitDamage::Unread { unit }), 0)))
                    });
                    match decoded {
                        Err(_) if self.rest.is_some() => Err(None),
                        Ok(_) if first.is_some_and(|first| !first.contains(&seen(None))) => {
                            rows.truncate(from);
                            *tally = before;
                            disputed += u32::from(!lacked);
                            Err(None)
                        }
                        Ok(filled) => Ok(filled),
                        Err(failed) => match seen(Some(failed)) {
                            seen if first.is_some_and(|first| !first.contains(&seen)) => {
                                *tally = before;
                                disputed += u32::from(!lacked);
                                Err(None)
                            }
                            (_, (_, sum)) => {
                                let other = context.write.other();
                                tally.damaged |= !context.verifies(other, unit, bytes, &mut rows);
                                Err(Some((failed, sum)))
                            }
                        },
                    }
                }
                _ => Err(None),
            };
            if rest.is_none() {
                units.push(decoded.as_ref().ok().map(|_| from..rows.len()));
            }
            match decoded {
                Ok(filled) if rest.is_none() && filled > keep.end => rest = Some((unit, keep.end)),
                Ok(_) => {}
                Err(failed) if self.rest.is_none() => damage.push((unit, failed)),
                Err(_) => {}
            }
        }
        let failed = damage
            .iter()
            .any(|held: &(u32, Option<Failed>)| held.1.is_some());
        let mut opened = Vec::new();
        if failed && self.rest.is_none() && self.confirms.is_none() {
            opened.reserve_exact(self.count as usize);
            for unit in first..first + self.count {
                let at = (unit - first) as usize * UNIT_LEN;
                let bytes = self.bytes.get(at..at + UNIT_LEN);
                let bytes = bytes.filter(|_| damage.iter().all(|held| held.0 != unit));
                opened.extend(bytes.map(|bytes| (unit, context.crc.checksum(bytes))));
            }
        }
        #[cfg(test)]
        HELD.with_borrow_mut(|held| {
            if let Some(held) = held {
                held.push((first, self.rest.unwrap_or(0), rows.len()));
            }
        });
        // Each destination's spans reserve a quarter above an even share of the window's rows, and the destination of
        // the first row's slot reserves every row's slot, since a capture pass emits its members in slot order.
        let share = rows.len() / context.destinations;
        let mut routed = Vec::new();
        routed.resize_with(context.destinations, || Routed {
            spans: Vec::with_capacity(share + share / 4 + 8),
            ..Routed::default()
        });
        if let Some(row) = rows.first() {
            let dest = (row.slot() as u64 / context.slots) as usize;
            routed[dest.min(context.destinations - 1)]
                .slots
                .reserve(rows.len());
        }
        // The destination of the entry the latest opening row opened, which takes the rows up to the next opener.
        let mut dest = None;
        let router = context.router();
        if router.is_none() {
            rows.clear();
            units.iter_mut().for_each(|unit| *unit = None);
        }
        let router = router.unwrap_or(&context.hasher);
        for row in &mut rows {
            context.check(router, row, &mut tally, &mut routed);
            dest = if row.index == 0 { Some(row.dest) } else { dest };
            if let Some(dest) = dest {
                routed[dest as usize].rows += 1;
            }
        }
        // The window's whole entries regroup into storage its destinations share, each destination's in one run. A
        // run starts where the runs before it end and has room for one entry per opener routed to the destination
        // and one extent per row from each of those openers up to the next opener, the most entries and extents the
        // window completes there. A refused reservation fails the decode, and the window regroups nothing.
        let mut end = (0, 0);
        let starts = routed.iter().map(|routed| {
            let start = end;
            end = (start.0 + routed.openers, start.1 + routed.rows);
            start
        });
        let starts: Vec<(usize, usize)> = starts.collect();
        let held = Entries::placed(end.0, end.1);
        #[cfg(test)]
        let held = held.filter(|_| !CHUNKS_REFUSED.with(std::cell::Cell::get));
        let refused = held.is_none();
        let mut regroup = Regroup {
            chunks: vec![held.unwrap_or_default()],
            places: starts.clone(),
            counts: Counts::of(context.write),
            ..Regroup::default()
        };
        // An opening row reserves extents for the rows this window holds after it; the owner's regroup grows an entry
        // the window leaves open as a later window's rows continue it.
        let mut after = rows.len();
        for (at, unit) in (first as usize..).zip(units).filter(|_| !refused) {
            let unit = unit.map(|unit| &rows[unit]);
            after -= unit.map_or(0, <[Row]>::len);
            regroup.unit(at, unit, after);
        }
        #[cfg(test)]
        OPENED.with_borrow_mut(|opened| {
            if let Some(opened) = opened {
                let open = regroup.open.as_ref();
                let capacity = open.map_or(0, |(entry, ..)| entry.extents.capacity());
                opened.push((first, self.rest.unwrap_or(0), capacity));
            }
        });
        let ends = std::mem::take(&mut regroup.places);
        let held = regroup.chunks.pop().unwrap_or_default();
        let mut marks = Marks::default();
        for routed in routed.iter().filter(|_| !refused) {
            marks.slots.extend_from_slice(&routed.slots);
            marks.spans.extend_from_slice(&routed.spans);
            marks.ends.push((marks.slots.len(), marks.spans.len()));
        }
        marks
            .ends
            .resize(routed.len(), (marks.slots.len(), marks.spans.len()));
        let runs = starts.iter().zip(&ends).map(|(start, end)| match refused {
            true => (0..0, 0..0),
            false => (start.0..end.0, start.1..end.1),
        });
        let runs: Vec<_> = runs.collect();
        let (held, marks) = (Arc::new(held), Arc::new(marks));
        let facts = runs.into_iter().map(|(entries, extents)| {
            let mut entries = Chunk {
                held: Arc::clone(&held),
                entries,
                extents,
                dropped: Vec::new(),
            };
            Facts {
                marks: Arc::clone(&marks),
                stitched: Entries::default(),
                gone: classify(&mut entries, self.patch.as_deref(), context),
                classified: self.patch.is_some(),
                entries,
            }
        });
        let facts = facts.collect();
        WindowOut {
            context: Arc::clone(context),
            first,
            count: self.count,
            damage,
            opened,
            regroup,
            tally,
            facts,
            refused,
            confirms: self.confirms.is_some(),
            disputed,
            lost: self.lost,
            bytes: self.bytes,
            rest,
            room: self.room,
        }
    }
}

/// The decode of one named slot and its ancestry suffixes as jobs on the recovery helpers: a caller runs each
/// `window` and [`work`](Self::work) job through [`run`], hands each suffix read to
/// `blocks`, returns each job through [`landed`](Self::landed), and calls [`finish`](Self::finish) once
/// [`done`](Self::done). Windows stitch in unit order, regrouping only a window's rows before its first opening row;
/// each destination's guard moves into one job with every stitched window it has not applied, and a window is
/// released once every destination applied it. A replay job folds the suffix reads that landed in LSN order, and each guard seals
/// with its patch in the job after every unit stitched. `window` returns `None` for a window it stores in `waiting`;
/// while [`waits`](Self::waits) is `true`, [`resume`](Self::resume) selects a waiting window with the lowest `first`.
/// [`landed`](Self::landed) queues a [`Reread::Units`] for a first read with a failed unit and a [`Reread::Blocks`] for each first read of the adopted replay.
#[derive(Debug)]
pub struct SlotDecode {
    context: Arc<Context>,
    /// Windows that landed before every earlier unit stitched, by first unit; every unit before `next` stitched.
    landed: BTreeMap<u32, Box<WindowOut>>,
    next: u32,
    regroup: Regroup,
    tally: Tally,
    damage: Option<UnitDamage>,
    failed: Vec<u32>,
    unread: Vec<u32>,
    lost: Vec<u32>,
    confirming: BTreeMap<u32, Arc<[(u32, Seen)]>>,
    alone: Vec<(u32, Option<Kept>)>,
    rereads: VecDeque<Reread>,
    reissued: u32,
    /// Rereads that [`take_reread`](Self::take_reread) returned and whose second read has yet to arrive. A completion
    /// matches one by its kind and range, so a caller delivers each issued read's completion once.
    issued: Vec<Reread>,
    firsts: Firsts,
    disputed: u32,
    /// The whole entries the stitched windows routed.
    found: u64,
    /// Per destination: its guard while no job holds it, the facts of the stitched windows it has not taken, and the
    /// windows it applied.
    homes: Vec<Option<DestGuard>>,
    queues: Vec<Vec<Facts>>,
    confirmed: Vec<usize>,
    /// `replay` holds the job between helper runs. `suffix` holds completed reads awaiting replay, keyed by first LSN.
    replay: Option<Box<ReplayJob>>,
    suffix: Reads,
    fed: u64,
    folded: bool,
    batch: usize,
    landed_reads: usize,
    left: u64,
    reads: usize,
    halves: (Option<Box<Settled>>, Option<Listed>),
    replayed: Option<Replayed>,
    /// A helper failed a job, or the allocator refused a guard's bitmaps, a window's chunks, a destination's room or a
    /// seal's scratch.
    helper_failed: bool,
    settled: bool,
    pair: Option<KeyPair>,
    routing: bool,
    waiting: Vec<Waiting>,
    /// Emptied read buffers of landed windows, at most [`SPARES`], which [`spare`](Self::spare) hands out for the
    /// owner's copy of a later read.
    spares: Vec<Vec<u8>>,
    /// `rest` holds the rows beyond a stitched window's `room`.
    rest: Option<Rest>,
    stitched: usize,
    /// The stitched windows that left a [`Rest`].
    splits: usize,
}

type Classes = (Vec<u32>, Vec<u32>);

type Kept = (Vec<u8>, Vec<u32>);

#[derive(Debug)]
struct Waiting {
    first: u32,
    count: u32,
    bytes: Vec<u8>,
    classes: Classes,
}

/// `Rest` represents the rows beyond a stitched window's `room`.
#[derive(Debug)]
struct Rest {
    first: u32,
    skip: usize,
    count: u32,
    room: usize,
    bytes: Vec<u8>,
    after: usize,
    undecoded: Vec<u32>,
}

impl SlotDecode {
    pub(in crate::storage) fn reading_places(&mut self, places: Arc<ReadPlaces>) {
        let Some(replay) = self.replay.take() else {
            unreachable!("a decode takes its places ahead of its first job");
        };
        let ReplayJob {
            context,
            prefix,
            cut,
            ancestry,
            fold,
            apart,
            marks,
            sums,
            reads,
            last,
        } = *replay;
        drop(context);
        Arc::get_mut(&mut self.context)
            .expect("no job of the decode has started")
            .places = Some(places);
        self.replay = Some(Box::new(ReplayJob {
            context: Arc::clone(&self.context),
            prefix,
            cut,
            ancestry,
            fold,
            apart,
            marks,
            sums,
            reads,
            last,
        }));
    }

    /// A decode of the `units` units of `checkpoint` and of the suffixes `ancestry` from `cut` over the delta region of
    /// `prefix`, for a reader of session `reader`, guarded by `limits`, over `destinations` destinations whose keys
    /// route by `hasher`, one per enabled shard in enabled-shard order; `None` for zero `units`, `units` above
    /// `prefix.slot_units`, or zero
    /// `destinations`, when the suffix LSN count overflows `u64`, or when the allocator refuses the destination table.
    /// Each destination's first job allocates its guard.
    /// The caller hands `ancestry` as a shard record holds it, in the order of BOUNDED-MANIFEST: increasing sessions
    /// over disjoint ascending LSN ranges.
    pub fn new(
        (crc, write): (Crc32c, BlockWrite),
        checkpoint: Checkpoint,
        units: u32,
        reader: u64,
        limits: LoadLimits,
        (hasher, destinations): (KeyHasher, usize),
        (prefix, cut, ancestry): (Layout, u64, &[Suffix]),
    ) -> Option<Self> {
        if units == 0 || units > prefix.slot_units || destinations == 0 {
            return None;
        }
        let (slots, payload) = shares(&limits, destinations);
        let (config, layout) = layout();
        let context = Context {
            crc,
            write,
            checkpoint,
            reader,
            named: units,
            config,
            layout,
            limits,
            checked: checked(limits),
            hasher,
            routing: std::sync::OnceLock::new(),
            unmarked: std::sync::atomic::AtomicBool::new(false),
            places: None,
            destinations,
            slots,
            units: payload,
            charged_rows: charged_rows(units, prefix.slot_units),
            past_charge: past_charge(units, prefix.slot_units),
        };
        let context = Arc::new(context);
        let regroup = Regroup {
            opened: Some(0),
            chunks: zeros(destinations)?,
            counts: Counts::of(write),
            ..Regroup::default()
        };
        let mut lsns = replayed(ancestry, cut, &prefix);
        let (mut homes, mut queues) = (Vec::new(), Vec::new());
        homes.try_reserve_exact(destinations).ok()?;
        queues.try_reserve_exact(destinations).ok()?;
        homes.resize_with(destinations, || Some(DestGuard::default()));
        queues.resize_with(destinations, Vec::new);
        Some(Self {
            homes,
            queues,
            confirmed: zeros(destinations)?,
            replay: Some(Box::new(ReplayJob {
                context: Arc::clone(&context),
                prefix,
                cut,
                ancestry: ancestry.to_vec(),
                fold: None,
                apart: None,
                marks: Vec::new(),
                sums: Vec::new(),
                reads: Vec::new(),
                last: false,
            })),
            suffix: BTreeMap::new(),
            fed: 0,
            folded: false,
            batch: LANDED_READS / 2,
            landed_reads: 0,
            left: lsns.try_fold(0, |sum: u64, lsns| {
                sum.checked_add(lsns.end.saturating_sub(lsns.start))
            })?,
            context,
            landed: BTreeMap::new(),
            next: 0,
            regroup,
            tally: Tally::default(),
            damage: None,
            failed: Vec::new(),
            unread: Vec::new(),
            lost: Vec::new(),
            confirming: BTreeMap::new(),
            alone: Vec::new(),
            rereads: VecDeque::new(),
            reissued: 0,
            issued: Vec::new(),
            firsts: BTreeMap::new(),
            disputed: 0,
            found: 0,
            reads: 0,
            halves: (None, None),
            replayed: None,
            helper_failed: false,
            settled: false,
            pair: None,
            routing: false,
            waiting: Vec::new(),
            spares: Vec::new(),
            rest: None,
            stitched: 0,
            splits: 0,
        })
    }

    /// The estimated peak bytes a decode of `units` units in a slot of `slot_units` units under `limits` over
    /// `destinations` holds with at most
    /// `windows` windows of `window_len` bytes held and up to `SPARES` emptied read buffers kept for reuse, each spare
    /// contributing its byte capacity. Each held window contributes its buffer, and the windows the slot's units touch
    /// also count [`ROWS`] rows per unit. Per row of [`rows_bound`]: its entry with its routing
    /// fingerprint, its one extent's word in its window's run, its drop bit in a mask of up to two bits a row, and
    /// three words of its guard's buffers, its key fingerprint word, that word's doubling slack and its sort scratch;
    /// per destination, its guard's slot and unit bitmaps and four key words; and per window of the slot and
    /// destination, four chunk handles, four pending places and two masks of the least capacity, four words.
    /// `guard_buffers` sums the guards' buffers: the three words a row and each guard's bitmaps and four key words. A
    /// held window also counts each row's slot and span pieces twice, in its destination's list and in the window's
    /// marks, each list holding up to its reservation or twice its length. Each unit of a held window counts the
    /// comparison's state: the first read's `Seen` record, the `opened` pair and the `undecoded` number. Each held
    /// window counts three `confirming` entries, the two counts of its `Seen` slice, and two `Reread` values in each
    /// of `rereads` and `issued`. Per window of the slot, [`chunk_bytes`] adds the `Arc` block of one stitched chunk.
    /// `None` when the estimate overflows `usize`.
    pub fn bytes(
        (units, slot_units): (u32, u32),
        limits: &LoadLimits,
        destinations: usize,
        (windows, window_len): (usize, usize),
    ) -> Option<usize> {
        let count = destinations.max(1);
        let per_row = size_of::<Loaded>() + size_of::<u64>();
        let window_len = window_len as u128;
        // A guard's list of spent buffers holds up to four handles.
        let guard = size_of::<Option<DestGuard>>()
            + size_of::<usize>()
            + size_of::<DestGuard>()
            + 4 * size_of::<Vec<u64>>();
        let map_node = 12 * size_of::<(u32, Box<WindowOut>)>() + 4 * size_of::<usize>();
        let replay = size_of::<(ReplayJob, Settled, Patch, ListsJob, ListsDone)>()
            + 2 * size_of::<usize>()
            + 64;
        let queues = size_of::<Chunk>() + size_of::<Vec<Facts>>() + size_of::<Option<Vec<u64>>>();
        let fixed = size_of::<Arc<Context>>()
            + size_of::<Context>()
            + 2 * size_of::<usize>()
            + map_node
            + replay;
        let rows = rows_bound(units, slot_units);
        let chunks = chunk_bytes((units, slot_units), count, window_len);
        let spare = window_len + size_of::<Vec<u8>>() as u128;
        let held = Self::held_windows(units, limits, count, (windows, window_len))?
            .checked_add((SPARES as u128).checked_mul(spare)?)?;
        let total = (rows * per_row as u128 + u128::from(units) * 8 + rows.div_ceil(4))
            .checked_add(held)?
            .checked_add(chunks)?
            .checked_add(
                guard_buffers((units, slot_units), limits, count) + count as u128 * guard as u128,
            )?
            .checked_add(fixed as u128 + count as u128 * queues as u128)?;
        usize::try_from(total).ok()
    }

    /// [`bytes`](Self::bytes) includes this bound on memory for held-window buffers, metadata, and decoded rows.
    pub fn window_bytes(
        units: u32,
        limits: &LoadLimits,
        destinations: usize,
        (windows, window_len): (usize, usize),
    ) -> Option<usize> {
        let held = (windows, window_len as u128);
        usize::try_from(Self::held_windows(
            units,
            limits,
            destinations.max(1),
            held,
        )?)
        .ok()
    }

    fn held_windows(
        units: u32,
        limits: &LoadLimits,
        count: usize,
        (windows, window_len): (usize, u128),
    ) -> Option<u128> {
        let share = shares(limits, count);
        let pieces = (u64::from(DIRECT_UNITS).div_ceil(share.1) + 1).min(count as u64) as usize;
        let window_row = size_of::<Row>() + size_of::<CaptureEntry>() + 2 * size_of::<u64>();
        let facts_row = 4 * (size_of::<u64>() + pieces * size_of::<(u64, u64)>());
        let window_unit = 3 * size_of::<(usize, Option<Vec<Row>>)>()
            + 2 * size_of::<(u32, Option<Failed>)>()
            + size_of::<(u32, Seen)>()
            + size_of::<(u32, u32)>()
            + size_of::<u32>()
            + ROWS * (window_row + facts_row);
        let per_dest = 2 * size_of::<Facts>() + size_of::<Vec<Facts>>();
        let compared = 3 * size_of::<(u32, Arc<[(u32, Seen)]>)>()
            + 2 * size_of::<usize>()
            + 4 * size_of::<Reread>();
        let buffer = window_len + (size_of::<(Window, WindowOut)>() + compared) as u128;
        let dests = count as u128 * per_dest as u128;
        // A slot of `units` units starting inside an aligned window touches at most `ceil((units - 1) / per) + 1`
        // windows, and only those hold decoded rows, at most `units` units of them; a spare holds its bytes alone.
        let (per, touched) = touched(units, window_len);
        let decoding = (windows as u128).min(touched);
        (windows as u128)
            .checked_mul(buffer)?
            .checked_add(decoding.checked_mul(dests)?)?
            .checked_add(
                u128::from(units)
                    .min(decoding * per)
                    .checked_mul(window_unit as u128)?,
            )
    }

    /// The damage found so far, if any.
    #[cfg(test)]
    pub(super) fn damage(&self) -> Option<UnitDamage> {
        self.damage
    }

    /// The bytes of the bitmaps a destination's first job allocates.
    #[cfg(test)]
    pub(super) fn guard_capacity(&self) -> usize {
        let mut guard = DestGuard::default();
        assert!(guard.allocate(&self.context));
        (guard.slots.capacity() + guard.marked.capacity()) * 8
    }

    #[cfg(test)]
    pub(super) fn open_capacity(&self) -> usize {
        let open = self.regroup.open.as_ref();
        open.map_or(0, |(entry, ..)| entry.extents.capacity())
    }

    #[cfg(test)]
    pub(super) fn chunk_state(&self) -> usize {
        let guards = self.homes.iter().flatten();
        let state = guards.map(|guard| {
            let masks = guard.chunks.iter().map(|chunk| chunk.dropped.capacity());
            guard.chunks.capacity() * size_of::<Chunk>()
                + guard.pending.capacity() * size_of::<usize>()
                + masks.sum::<usize>() * size_of::<u64>()
        });
        state.sum()
    }

    /// The decode job of units `[first, first + count)`, clipped to the named units, from `bytes`, the whole units a
    /// read returned in a buffer the job takes; the units past them count as unread. The job classifies its entries
    /// under the patch once the replay landed.
    /// Only the job that consumes the issued reread of the same first unit and count carries the stored results for
    /// `first`.
    /// Returns `None` and stores the window in `waiting` when `first > 0` and both `settled` and `helper_failed` are
    /// `false`.
    pub(in crate::storage) fn window(
        &mut self,
        first: u32,
        count: u32,
        mut bytes: Vec<u8>,
    ) -> Option<Work> {
        let count = count.min(self.context.named.saturating_sub(first));
        bytes.truncate((bytes.len() / UNIT_LEN).min(count as usize) * UNIT_LEN);
        bytes.shrink_to_fit();
        self.job((first, count), bytes, Classes::default())
    }

    pub fn settled(&self) -> bool {
        self.settled || self.helper_failed
    }

    pub(in crate::storage) fn waits(&self) -> bool {
        self.settled && !self.helper_failed && !self.waiting.is_empty()
    }

    /// When `helper_failed` is `true`, `resume` discards all waiting windows. Otherwise, once `settled` is `true`,
    /// each call returns the job of a waiting window with the lowest `first`, if any.
    #[must_use]
    pub(in crate::storage) fn resume(&mut self) -> Option<Work> {
        if self.helper_failed {
            self.waiting.clear();
            return None;
        }
        if !self.settled {
            return None;
        }
        let at = (0..self.waiting.len()).min_by_key(|&at| self.waiting[at].first)?;
        let Waiting {
            first,
            count,
            bytes,
            classes,
        } = self.waiting.remove(at);
        self.job((first, count), bytes, classes)
    }

    pub(crate) fn stated(&self, unit: &[u8]) -> Option<KeyPair> {
        let pair = (self.context.stated(unit).ok()).and_then(|(pair, _)| pair);
        #[cfg(test)]
        let pair = pair.filter(|_| !OWN_PAIR.with(std::cell::Cell::get));
        pair
    }

    /// `stated` is `None` for a unit 0 that failed its checks or went unread; its slot's rows may carry read marks.
    fn settle(&mut self, stated: Option<Stated>) {
        let marks = stated.is_none_or(|(_, hand)| hand.is_some());
        let (pair, _) = stated.unwrap_or_default();
        #[cfg(test)]
        let pair = pair.filter(|_| !OWN_PAIR.with(std::cell::Cell::get));
        let stated = pair.map(KeyHasher::keyed);
        if self.context.routing.set(stated).is_ok() {
            let unmarked = &self.context.unmarked;
            unmarked.store(!marks, std::sync::atomic::Ordering::Release);
        }
        (self.settled, self.pair) = (true, pair);
    }

    pub(in crate::storage) fn window_of(
        &mut self,
        range: (u32, u32),
        bytes: Vec<u8>,
        classes: Classes,
    ) -> Option<Work> {
        if self.alone.iter().all(|window| window.0 != range.0) {
            self.alone.push((range.0, None));
        }
        self.job(range, bytes, classes)
    }

    fn job(
        &mut self,
        (first, count): (u32, u32),
        bytes: Vec<u8>,
        (lost, unread): Classes,
    ) -> Option<Work> {
        if first != 0 && !self.settled && !self.helper_failed {
            self.waiting.push(Waiting {
                first,
                count,
                bytes,
                classes: (lost, unread),
            });
            return None;
        }
        let second = self.take_issued(Reread::Units { first, count });
        #[cfg(test)]
        let second = second || super::super::checkpoint::unconfirmed();
        let undecoded: Vec<u32> = lost.iter().chain(&unread).copied().collect();
        if !self.settled && first == 0 {
            let unit = (bytes.get(..UNIT_LEN)).filter(|_| !undecoded.contains(&0));
            match unit.map(|unit| self.context.stated(unit)) {
                Some(Ok(stated)) => self.settle(Some(stated)),
                Some(Err(_)) if !second => {}
                _ => self.settle(None),
            }
        }
        let confirms = (self.confirming.get(&first)).filter(|_| second).cloned();
        Some(Work::Window(Box::new(Window {
            context: Arc::clone(&self.context),
            first,
            count,
            bytes,
            patch: (self.replayed.as_ref()).map(|replayed| Arc::clone(&replayed.patch)),
            room: count as usize * ROWS,
            rest: None,
            confirms,
            undecoded,
            lost,
        })))
    }

    pub(in crate::storage) fn take_alone(&mut self, first: u32) -> Option<Alone> {
        let window = self.alone.iter_mut().find(|window| window.0 == first)?;
        let (bytes, lost) = window.1.take()?;
        let (mut failed, mut unread) = (Vec::new(), Vec::new());
        for (unit, (damage, _)) in self.confirming.get(&first)?.iter() {
            match damage {
                Some(UnitDamage::Unread { .. }) if !lost.contains(unit) => unread.push(*unit),
                Some(UnitDamage::Unread { .. }) | None => {}
                Some(_) => failed.push(*unit),
            }
        }
        Some(Alone {
            bytes,
            failed,
            lost,
            unread,
        })
    }

    fn keep_spare(&mut self, out: &mut WindowOut) {
        if out.rest.is_none() && self.spares.len() < SPARES {
            let mut bytes = std::mem::take(&mut out.bytes);
            bytes.clear();
            self.spares.push(bytes);
        }
    }

    pub(in crate::storage) fn rereads(&self, first: u32, count: u32) -> bool {
        self.issued.contains(&Reread::Units { first, count })
    }

    fn take_issued(&mut self, reread: Reread) -> bool {
        let at = self.issued.iter().position(|issued| *issued == reread);
        at.map(|at| self.issued.swap_remove(at)).is_some()
    }

    /// Takes `bytes`, a read of the `count` suffix LSNs from `lsn`, empty when the read failed; the replay reads a
    /// unit the bytes do not hold whole as unread.
    /// While the replay waits, `blocks` keeps the count and bytes from the first read at each `lsn`. After the replay,
    /// the bytes count as the second read only when this call consumes the issued reread of the same LSN and count.
    pub(in crate::storage) fn blocks(&mut self, lsn: u64, count: u64, mut bytes: Vec<u8>) {
        bytes.truncate((bytes.len() / UNIT_LEN).min(count as usize) * UNIT_LEN);
        if !self.folded {
            if lsn < self.fed || self.suffix.contains_key(&lsn) {
                return;
            }
            bytes.shrink_to_fit();
            self.suffix.insert(lsn, (count, bytes));
            self.landed_reads += 1;
        } else if self.take_issued(Reread::Blocks { lsn, count }) {
            self.compare(lsn, &bytes);
            self.reads += 1;
            self.landed_reads += 1;
        } else {
            return;
        }
        self.left = self.left.saturating_sub(count);
    }

    #[cfg(test)]
    pub(in crate::storage) fn batched(&mut self, reads: usize) {
        self.batch = reads.max(1);
    }

    pub(in crate::storage) fn lists_due(&self) -> bool {
        let apart = self.replay.as_ref().and_then(|job| job.apart.as_ref());
        apart.is_some_and(|(lists, _)| lists.is_some())
    }

    /// `lists` returns the job that builds the patch's lists once the last reads folded. The replay job that
    /// [`work`](Self::work) returns next can run beside it, and the load takes both results before it adopts either.
    #[must_use]
    pub(in crate::storage) fn lists(&mut self) -> Option<Work> {
        let (lists, _) = self.replay.as_mut()?.apart.as_mut()?;
        let (context, lists) = (Arc::clone(&self.context), lists.take()?);
        Some(Work::Lists(Box::new(ListsJob { context, lists })))
    }

    fn feed(&mut self) -> Option<Work> {
        let job = self.replay.as_mut()?;
        if job.apart.is_some() {
            return self.replay.take().map(Work::Replay);
        }
        let all = self.left == 0;
        let mut next = self.fed;
        let landed = self.suffix.iter().take_while(|(first, (count, _))| {
            let follows = job.after(next) == Some(**first);
            next = first.saturating_add(*count);
            follows
        });
        let ready = landed.count();
        if !all && ready < self.batch {
            return None;
        }
        let taken = if all { self.suffix.len() } else { ready };
        while job.reads.len() < taken
            && let Some(read) = self.suffix.first_entry()
        {
            let (first, (count, bytes)) = read.remove_entry();
            self.fed = first.saturating_add(count);
            job.reads.push((first, count, bytes));
        }
        (job.last, self.folded) = (all, all);
        self.replay.take().map(Work::Replay)
    }

    fn compare(&mut self, read: u64, second: &[u8]) {
        let Some((count, first)) = self.firsts.remove(&read) else {
            return;
        };
        let Some(replayed) = &mut self.replayed else {
            return;
        };
        #[cfg(test)]
        if KEEP_DISPUTED.with(std::cell::Cell::get) {
            return;
        }
        let crc = self.context.crc;
        let differing = (0..count).filter_map(|place| {
            let first = first.get(place as usize).copied();
            let second = image(second, place).map(|unit| crc.checksum(unit));
            if first.is_none() || first != second {
                return Some((read + place, first.is_some() && second.is_some()));
            }
            None
        });
        replayed.report.withhold(differing);
    }

    /// When `landed` adopts the second read, the deferred window becomes available to `stitch()`.
    #[must_use]
    pub fn work(&mut self) -> Option<Work> {
        if self.helper_failed {
            return None;
        }
        if let Some(work) = self.lists().or_else(|| self.feed()) {
            return Some(work);
        }
        if self.settled
            && let Some(live) =
                (self.replayed.as_mut()).and_then(|replayed| replayed.unrouted.take())
        {
            self.routing = true;
            let context = Arc::clone(&self.context);
            return Some(Work::Route(Box::new(RouteJob { context, live })));
        }
        let stitched = self.next >= self.context.named && self.rest.is_none();
        let patch = (self.replayed.as_ref())
            .and_then(|replayed| stitched.then(|| Arc::clone(&replayed.patch)));
        let ready = |at: &usize| {
            self.homes[*at].as_ref().is_some_and(|guard| {
                !guard.sealed && (!self.queues[*at].is_empty() || patch.is_some())
            })
        };
        let dest = (0..self.homes.len())
            .filter(ready)
            .min_by_key(|&at| self.confirmed[at])?;
        let guard = self.homes[dest].take()?;
        Some(Work::Dest(Box::new(DestJob {
            context: Arc::clone(&self.context),
            dest,
            guard,
            windows: std::mem::take(&mut self.queues[dest]),
            applied: 0,
            patch,
            refused: false,
        })))
    }

    /// Adopts a finished job: a window stitches once every earlier unit has, so damage is taken in unit order, and
    /// queues its facts and entries for their destinations; a repeated window is dropped. A destination's guard returns
    /// home with the windows it did not apply queued first, failing the decode when the allocator refused its bitmaps,
    /// a window's room or its seal's scratch; a window whose chunk reservation failed fails the decode, and the
    /// replay's result is kept.
    /// `landed` defers a first read that holds a failed unit: it keeps the units' results in `confirming` and queues a `Reread::Units`.
    pub fn landed(&mut self, done: Done) {
        let ours = |context: &Arc<Context>| Arc::ptr_eq(context, &self.context);
        match done {
            Done::Window(mut out) if out.first >= self.next && ours(&out.context) => {
                let waits_for_second_read = self.confirming.contains_key(&out.first);
                let first_read = !out.confirms;
                let repeat =
                    first_read && (waits_for_second_read || self.landed.contains_key(&out.first));
                self.helper_failed |= out.refused && !repeat;
                #[cfg(test)]
                if super::super::checkpoint::unconfirmed() {
                    out.damage.clear();
                }
                let failed = out.damage.iter().any(|held| held.1.is_some());
                let defers = first_read && failed && !repeat;
                let alone = self.alone.iter_mut().find(|window| window.0 == out.first);
                match alone.filter(|_| defers) {
                    Some((_, kept)) => {
                        let lost = std::mem::take(&mut out.lost);
                        *kept = Some((std::mem::take(&mut out.bytes), lost));
                    }
                    None => self.keep_spare(&mut out),
                }
                let repeats_deferred_first_read = first_read && waits_for_second_read;
                if defers {
                    let (first, count) = (out.first, out.count);
                    let failed = |&(unit, failed): &(u32, Option<Failed>)| match failed {
                        Some((damage, sum)) => (unit, (Some(damage), sum)),
                        None => (unit, (Some(UnitDamage::Unread { unit }), 0)),
                    };
                    let opened = out.opened.iter().map(|&(unit, sum)| (unit, (None, sum)));
                    let seen = out.damage.iter().map(failed).chain(opened);
                    self.confirming.insert(first, seen.collect());
                    self.rereads.push_back(Reread::Units { first, count });
                } else if !repeats_deferred_first_read {
                    self.confirming.remove(&out.first);
                    self.disputed += out.disputed;
                    self.landed.entry(out.first).or_insert(out);
                }
            }
            Done::Dest(mut job) if ours(&job.context) => {
                self.confirmed[job.dest] += job.applied;
                self.helper_failed |= job.refused;
                job.windows.reserve_exact(self.queues[job.dest].len());
                job.windows.append(&mut self.queues[job.dest]);
                self.queues[job.dest] = job.windows;
                self.homes[job.dest] = Some(job.guard);
            }
            Done::Folded(mut job) if ours(&job.context) => {
                self.reads += job.reads.len();
                for (.., mut bytes) in job.reads.drain(..) {
                    if self.spares.len() < SPARES {
                        bytes.clear();
                        self.spares.push(bytes);
                    }
                }
                self.replay = Some(job);
            }
            Done::Replay(mut settled) if ours(&settled.context) => {
                self.reads += settled.taken;
                let lists = settled.lists.take();
                self.halves = (Some(settled), lists.or(self.halves.1.take()));
                self.adopt();
            }
            Done::Lists(done) if ours(&done.context) => {
                self.halves.1 = Some(done.lists);
                self.adopt();
            }
            Done::Routed(routed) if ours(&routed.context) => {
                if let Some(replayed) = &mut self.replayed {
                    replayed.chunks = routed.chunks;
                }
                self.routing = false;
            }
            _ => {}
        }
        self.stitch();
    }

    fn adopt(&mut self) {
        let halves = std::mem::take(&mut self.halves);
        let (Some(settled), Some(lists)) = halves else {
            self.halves = halves;
            return;
        };
        let Settled {
            context,
            patch,
            report,
            mut chunks,
            mut unrouted,
            firsts,
            ..
        } = *settled;
        self.left = firsts.values().map(|read| read.0).sum();
        let again = firsts.iter();
        let again = again.map(|(&lsn, &(count, ..))| Reread::Blocks { lsn, count });
        self.rereads.extend(again);
        self.firsts = firsts;
        if unrouted.as_ref().is_some_and(Live::is_empty) {
            unrouted = None;
            chunks = context.routed(&context.hasher, &Live::default());
        }
        self.replayed = Some(Replayed {
            patch: Arc::new(patch.listed(lists)),
            report,
            chunks,
            unrouted,
        });
    }

    /// Stitches the landed windows in unit order. The rows past a window's room decode on this thread into a window of
    /// the same room once every destination applied the window before them, and they stitch ahead of every later
    /// window, so that read holds one window's rows at a time.
    fn stitch(&mut self) {
        loop {
            let applied = self.confirmed.iter().min().copied().unwrap_or(0);
            let out = match self.rest.take() {
                Some(rest) if applied >= rest.after && !self.helper_failed => {
                    let mut out = Window {
                        context: Arc::clone(&self.context),
                        first: rest.first,
                        count: rest.count,
                        bytes: rest.bytes,
                        patch: (self.replayed.as_ref()).map(|replayed| Arc::clone(&replayed.patch)),
                        room: rest.room,
                        rest: Some(rest.skip),
                        confirms: None,
                        undecoded: rest.undecoded,
                        lost: Vec::new(),
                    }
                    .held();
                    self.helper_failed |= out.refused;
                    self.keep_spare(&mut out);
                    Box::new(out)
                }
                Some(rest) => return self.rest = Some(rest),
                None => {
                    let Some(out) = self.landed.remove(&self.next) else {
                        return;
                    };
                    self.next += out.count;
                    out
                }
            };
            self.join(out);
        }
    }

    fn join(&mut self, mut out: Box<WindowOut>) {
        self.regroup.append(out.regroup);
        self.tally.add(out.tally);
        let clears = (self.tally).clears(self.context.charged_rows, self.context.past_charge);
        let undecoded: Vec<u32> = out.damage.iter().map(|held| held.0).collect();
        let lost = std::mem::take(&mut out.lost);
        for (unit, damage) in out.damage {
            if let Some((damage, _)) = damage {
                self.failed.push(unit);
                if (self.damage).is_none_or(|held| matches!(held, UnitDamage::Unread { .. })) {
                    self.damage = Some(damage);
                }
            } else {
                match lost.contains(&unit) {
                    true => self.lost.push(unit),
                    false => self.unread.push(unit),
                }
                self.damage.get_or_insert(UnitDamage::Unread { unit });
            }
        }
        let empty = clears.then(|| Chunk::of(Entries::default()));
        for (dest, mut facts) in out.facts.into_iter().enumerate() {
            facts.stitched = std::mem::take(&mut self.regroup.chunks[dest]);
            self.found += (facts.stitched.entries.len() + facts.entries.entries.len()) as u64;
            if let Some(empty) = &empty {
                facts.clear(empty);
            }
            // Spare queue capacity counts toward heap usage at every destination; the memory estimate charges for
            // queued fact sets.
            self.queues[dest].reserve_exact(1);
            self.queues[dest].push(facts);
        }
        self.stitched += 1;
        if let Some((first, skip)) = out.rest {
            let mut bytes = std::mem::take(&mut out.bytes);
            bytes.drain(..((first - out.first) as usize * UNIT_LEN).min(bytes.len()));
            self.splits += 1;
            self.rest = Some(Rest {
                first,
                skip,
                count: out.first + out.count - first,
                room: out.room,
                bytes,
                after: self.stitched,
                undecoded,
            });
        }
    }

    /// The reads released: the slot windows every destination applied, in unit order, and the suffix reads landed.
    pub fn released(&self) -> usize {
        let applied = self.confirmed.iter().min().copied().unwrap_or(0);
        // Only the split that left `self.rest` can lie beyond `applied`.
        let waits = (self.rest.as_ref()).is_some_and(|rest| rest.after > applied);
        let suffix = self.landed_reads.min(self.reads + LANDED_READS);
        applied + usize::from(waits) - self.splits + suffix
    }

    /// Removes and returns the first queued reread the caller can issue. A slot reread reuses its first read's
    /// window. A suffix reread takes a window and names a device range, so it stays queued unless `suffix` admits
    /// its first LSN and block count. The caller delivers one completion for the returned range: [`blocks`](Self::blocks)
    /// or [`window`](Self::window), with empty bytes when its read failed.
    pub(in crate::storage) fn take_reread(
        &mut self,
        suffix: impl Fn(u64, u64) -> bool,
    ) -> Option<Reread> {
        let issuable = |reread: &Reread| match *reread {
            Reread::Units { .. } => true,
            Reread::Blocks { lsn, count } => suffix(lsn, count),
        };
        let at = self.rereads.iter().position(issuable)?;
        let reread = self.rereads.remove(at)?;
        self.reissued = self.reissued.saturating_add(1);
        self.issued.push(reread);
        Some(reread)
    }

    /// Returns a queued reread request and leaves the queue unchanged.
    pub(in crate::storage) fn pending_reread(&self) -> Option<Reread> {
        self.rereads.front().copied()
    }

    /// The bytes of one destination's slot and unit bitmaps, which a destination job holds under its input charge.
    /// [`bytes`](Self::bytes) counts the entries, fingerprints and seal scratch a guard holds beside them.
    pub fn guard_bytes(&self) -> usize {
        guard_len((self.context.slots, self.context.units)) as usize
    }

    /// An emptied buffer of a landed window, for the caller's copy of its next read: a fresh one when none is spare.
    pub(in crate::storage) fn spare(&mut self) -> Vec<u8> {
        self.spares.pop().unwrap_or_default()
    }

    #[cfg(test)]
    pub(in crate::storage) fn spares_is_empty(&self) -> bool {
        self.spares.is_empty()
    }

    /// Records that a recovery helper failed a job of this decode.
    pub fn fail(&mut self) {
        self.helper_failed = true;
    }

    /// Whether a helper failed a job ([`fail`](Self::fail)), the decode failed as [`landed`](Self::landed) states, or
    /// every unit stitched and every guard is home,
    /// sealed after applying every window.
    pub fn done(&self) -> bool {
        let sealed =
            (self.homes.iter()).all(|home| home.as_ref().is_some_and(|guard| guard.sealed));
        let routed = (self.replayed.as_ref())
            .is_none_or(|replayed| replayed.unrouted.is_none() && !self.routing);
        self.helper_failed
            || (self.next >= self.context.named
                && self.rest.is_none()
                && sealed
                && self.left == 0
                && routed)
    }
}

impl Context {
    /// Whether `bytes` decode as unit `unit` under `write` by every check of [`Context::unit`]. The decode's counts
    /// go to a scratch tally, and `rows` keeps its length.
    #[cold]
    #[inline(never)]
    fn verifies(&self, write: BlockWrite, unit: u32, bytes: &[u8], rows: &mut Vec<Row>) -> bool {
        let (from, mut scratch) = (rows.len(), Tally::default());
        let decoded = self.unit(write, unit, bytes, &mut scratch, (rows, 0..0));
        rows.truncate(from);
        decoded.is_ok() && scratch.short.is_none()
    }

    /// Decodes unit `unit` from `bytes`. Unit 0 records its counts in `tally` and returns 0. For a data unit, `unit`
    /// returns the unit's row count and appends to `rows` the rows whose position in the unit lies in `keep`, only
    /// after the identity, crc and content checks pass and every row of the unit decodes (CHECK-BEFORE-ROUTE).
    #[inline(never)]
    fn unit(
        &self,
        write: BlockWrite,
        unit: u32,
        bytes: &[u8],
        tally: &mut Tally,
        (rows, keep): (&mut Vec<Row>, std::ops::Range<usize>),
    ) -> Result<usize, UnitDamage> {
        let content = UnitDamage::Content { unit };
        let named = self.named;
        let expected = ExpectedHeader {
            identity: self.checkpoint.identity_under(write, unit),
            reader: self.reader,
            position: ExtentPosition::FIRST,
            len_units: 1,
            lengths: Some((0, self.layout.body_len())),
        };
        #[cfg(test)]
        let expected = match super::block::planted(super::block::Plant::AnyGeneration) {
            true => ExpectedHeader {
                reader: expected.identity.session >> 32 << 32 | expected.reader & 0xFFFF_FFFF,
                ..expected
            },
            false => expected,
        };
        let verified = verify_header(self.crc, &self.config, bytes, &expected)
            .map_err(|mismatch| UnitDamage::Header { unit, mismatch })?;
        let start = self.layout.header_bytes();
        if self.crc.checksum(&bytes[start..]) != verified.chunk_crc(0) {
            return Err(UnitDamage::Chunk { unit });
        }
        let gathered: [u8; UNIT_LEN];
        let payload = match write {
            BlockWrite::Atomic => &bytes[start..],
            BlockWrite::Sealed => {
                if !sector::stamped(bytes, self.checkpoint.write(unit)) {
                    return Err(UnitDamage::Chunk { unit });
                }
                let Ok(mut whole) = <[u8; UNIT_LEN]>::try_from(bytes) else {
                    return Err(UnitDamage::Chunk { unit });
                };
                sector::gather(&mut whole);
                gathered = whole;
                &gathered[start..]
            }
        };
        let stride = row_stride(write);
        let u64_at = |at: usize| u64::from_le_bytes(payload[at..at + 8].try_into().unwrap());
        if unit == 0 {
            let recorded = u32::from_le_bytes(payload[16..20].try_into().unwrap());
            let (rows, entries) = (u64_at(0), u64_at(8));
            let named_units = u64::from(named);
            let spans = |form: &Form| match form {
                Form::Rows | Form::Placed => units(rows) == named_units,
                Form::Compact => {
                    let fewest = rows.div_ceil(most(write) as u64) + 1;
                    rows <= self.charged_rows && (fewest..=units(rows)).contains(&named_units)
                }
            };
            let word = u64_at(KEYED_AT);
            let pair = match word & STATES_PAIR {
                0 => (!nonzero(&payload[PAIR_AT..PAIR_END])).then_some(None),
                _ => Some(Some(KeyPair::new(u64_at(PAIR_AT), u64_at(PAIR_AT + 8)))),
            };
            let hand = match word & STATES_HAND {
                0 => (!nonzero(&payload[HAND_AT..])).then_some(None),
                _ => (u64_at(HAND_AT) >> 32 == 0 && !nonzero(&payload[HAND_END..])).then(|| {
                    Some(Hand {
                        slot: u64_at(HAND_AT) as u32,
                        session: u64_at(HAND_AT + 8),
                    })
                }),
            };
            let stated = (pair.zip(hand)).filter(|_| word & !(STATES_PAIR | STATES_HAND) == 0);
            let counted = recorded == named && entries <= rows && stated.is_some();
            let form_word = u32::from_le_bytes(payload[FORM_AT..KEYED_AT].try_into().unwrap());
            let form = Form::of(form_word).filter(|form| counted && spans(form));
            if form.is_none() {
                // Unit 0 passed its identity and crc checks, so a count it contradicts marks another encoding.
                tally.unit_0 = true;
                tally.later |= form_word > PLACED_FORM || word & !(STATES_PAIR | STATES_HAND) != 0;
                return Err(match recorded == named {
                    true => content,
                    false => UnitDamage::Units { recorded, named },
                });
            };
            tally.counts = Some((rows, entries));
            (tally.pair, tally.hand) = stated.unwrap_or_default();
            tally.form(form_word, 0);
            Ok(0)
        } else {
            let marks = !self.unmarked.load(std::sync::atomic::Ordering::Acquire);
            let filled = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
            let mask = payload[5];
            let Some(form) = Form::of(u32::from(payload[4])) else {
                return Err(content);
            };
            let payload_units = (self.limits.payload_start, self.limits.payload_end);
            let placed = (form == Form::Placed).then_some(payload_units);
            // A unit with nonzero reserved bytes still contributes to the form tally.
            tally.form(form as u32, unit);
            if payload[6..ROWS_AT] != [0; 2] {
                return Err(content);
            }
            let from = rows.len();
            let whole = match form {
                Form::Rows | Form::Placed => {
                    let unused = &payload[ROWS_AT + filled.min(ROWS) * stride..];
                    if filled == 0 || filled > ROWS || mask != 0 || nonzero(unused) {
                        return Err(content);
                    }
                    let packed = &payload[ROWS_AT..ROWS_AT + filled * stride];
                    let widened = |packed: &[u8]| {
                        let mut whole = [0; ROW_LEN];
                        whole[..stride].copy_from_slice(packed);
                        row(&whole, marks, placed)
                    };
                    match (write, keep.start == 0 && filled <= keep.end) {
                        (BlockWrite::Atomic, true) => {
                            let whole = packed.as_chunks::<ROW_LEN>().0.iter();
                            rows.extend(whole.map_while(|packed| row(packed, marks, placed)));
                            rows.len() - from == filled
                        }
                        (_, true) => {
                            rows.extend(packed.chunks_exact(stride).map_while(widened));
                            rows.len() - from == filled
                        }
                        (_, false) => {
                            keep_rows(packed.chunks_exact(stride).map(widened), keep, rows)
                                == filled
                        }
                    }
                }
                Form::Compact => {
                    decode_compact(write, &payload[ROWS_AT..], (filled, mask), keep, rows)
                }
            };
            if !whole {
                rows.truncate(from);
                return Err(content);
            }
            if let (Form::Placed, Some(places)) = (form, &self.places) {
                let packed = &payload[ROWS_AT..ROWS_AT + filled * stride];
                for row in packed.chunks_exact(stride) {
                    let word = |at: usize| u64::from_le_bytes(row[at..at + 8].try_into().unwrap());
                    if let Some(place) = TailPlace::new(word(72) >> PLACE_SHIFT) {
                        places.row(word(32), place);
                    }
                }
            }
            tally.rows += filled as u64;
            tally.compact |= matches!(form, Form::Compact);
            tally.top = Some(unit);
            if filled < form.rows(write).0 && unit + 1 < named {
                tally.short.get_or_insert(unit as usize);
            }
            Ok(filled)
        }
    }

    fn router(&self) -> Option<&KeyHasher> {
        let stated = self.routing.get()?;
        Some(stated.as_ref().unwrap_or(&self.hasher))
    }

    fn routed(&self, router: &KeyHasher, live: &Live) -> Vec<Chunk> {
        let mut prints = Vec::with_capacity(live.len());
        let mut rooms = vec![(0, 0); self.destinations];
        for member in live.iter() {
            let (print, dest) = self.route(router, &member.identity.key);
            prints.push(print);
            rooms[dest].0 += 1;
            rooms[dest].1 += member.extents.len();
        }
        let room = |(entries, extents)| Entries {
            entries: Vec::with_capacity(entries),
            extents: Vec::with_capacity(extents),
        };
        let mut chunks: Vec<Entries> = rooms.into_iter().map(room).collect();
        for (member, print) in live.iter().zip(prints) {
            let dest = reduce(print, self.destinations);
            chunks[dest].entries.push(Loaded::of_member(&member, print));
            chunks[dest].extents.extend_from_slice(member.extents);
        }
        chunks.into_iter().map(Chunk::of).collect()
    }

    /// `route` returns the fingerprint that `router` gives `key` and the destination of that fingerprint.
    fn route(&self, router: &KeyHasher, key: &Key) -> (u64, usize) {
        let mut words = [0; LANES];
        router.fingerprints(std::slice::from_ref(key), &mut words);
        (words[0], reduce(words[0], self.destinations))
    }

    fn stated(&self, unit: &[u8]) -> Result<Stated, UnitDamage> {
        let mut tally = Tally::default();
        self.unit(self.write, 0, unit, &mut tally, (&mut Vec::new(), 0..0))?;
        Ok((tally.pair, tally.hand))
    }

    /// Adds `row`'s checks that need no other row to `tally`, routes an opening row's key into `row.print` and
    /// `row.dest`, counts it as its destination's opener, and routes its slot and in-bounds extent to their destinations'
    /// `facts`.
    fn check(&self, router: &KeyHasher, row: &mut Row, tally: &mut Tally, facts: &mut [Routed]) {
        if row.index == 0 {
            let count = usize::from(row.count);
            let apart = row.form == Form::Placed && apart_in_bounds(count, row.tail);
            tally.shape |= !(apart || entry_in_bounds(count, row.tail));
            let (print, dest) = self.route(router, &row.key);
            (row.print, row.dest) = (print, dest as u32);
            facts[dest].openers += 1;
            let slot = row.slot() as u64;
            match row.slot() < self.limits.slot_count {
                true => facts[(slot / self.slots) as usize]
                    .slots
                    .push(slot % self.slots),
                false => tally.slot = true,
            }
        }
        match extent_range(row.extent, &self.limits) {
            Ok((start, end)) => {
                tally.total = tally.total.saturating_add(end - start);
                let from = self.limits.payload_start;
                let (mut at, end) = (start - from, end - from);
                while at < end {
                    let (dest, base) = (at / self.units, at / self.units * self.units);
                    let edge = (base + self.units).min(end);
                    facts[dest as usize].spans.push((at - base, edge - base));
                    at = edge;
                }
            }
            Err(_) => {
                tally.indirect |= !direct(row.extent);
                tally.bounds = true;
            }
        }
        if row.index + 1 == row.count
            && let Ok((record, _)) = &self.checked
        {
            tally.bounds |= !end_fits(record, row.extent, row.tail);
        }
    }
}

impl SlotDecode {
    /// The load of the slot and its suffix: the final entries by destination and their verdict, the damage found, if
    /// any, and the suffix's report. Every other damage keeps the entries of the intact units
    /// (`LossIsFaultLocal`).
    ///
    /// The first damage is the lowest failed unit's, else the lowest unread unit's, except that a cross-unit
    /// inconsistency outranks a failed read. Each rule of the verdict is a predicate over the decoded rows and the
    /// replayed records, so the load is independent of window and job order. `None` when the decode is not done, a
    /// helper failed a job, or the allocator refused a guard's bitmaps, a window's chunks, a destination's room or a
    /// seal's scratch, so the caller keeps the record.
    #[must_use]
    pub fn finish(mut self) -> Option<SlotLoad> {
        if self.helper_failed || !self.done() {
            return None;
        }
        let last = self.context.named as usize - 1;
        if self.regroup.open.is_some() {
            self.regroup.broken.get_or_insert(last);
            self.regroup.foreign = true;
        }
        let mut guards = Vec::with_capacity(self.homes.len());
        guards.extend(self.homes.drain(..).flatten());
        let Tally {
            rows,
            short,
            counts,
            unit_0,
            later,
            ..
        } = self.tally;
        let Regroup {
            broken,
            foreign,
            starts,
            cut,
            hidden,
            proven: (above, below),
            witnessed,
            lone,
            ..
        } = self.regroup;
        let Replayed {
            report,
            chunks,
            patch,
            ..
        } = self.replayed?;
        let (held, failed, found) = (self.damage, self.failed, self.found);
        let (mut unread, mut lost) = (self.unread, self.lost);
        let kept = |unit: &u32| *unit > 0 && found > 0;
        unread.extend(lost.iter().copied().filter(|unit| !kept(unit)));
        unread.sort_unstable();
        lost.retain(kept);
        let content = |at: usize| UnitDamage::Content { unit: at as u32 };
        let mixed = self.tally.mixed().map(|unit| unit as usize);
        let compact = self.tally.has_compact();
        let form = if compact { Form::Compact } else { Form::Rows };
        let (fewest, most) = form.rows(self.context.write);
        // An undecoded data unit before the last holds `fewest` to `most` rows of the slot's form, and an undecoded last
        // unit 1 to `most`, so the slot's total row count lies between `low` and `high`.
        let undecoded = (failed.iter().chain(&unread).chain(&lost)).filter(|&&unit| unit > 0);
        let (low, high) = undecoded.fold((rows, rows), |(low, high), &unit| {
            let least = if unit as usize == last { 1 } else { fewest };
            (
                low.saturating_add(least as u64),
                high.saturating_add(most as u64),
            )
        });
        // The trailing hidden units hold at least `tail` rows. The `cut` entry needs `rest` rows from them, and the
        // rows of `rest` beyond `tail` raise `low`.
        let rest = cut.map_or(0, |(_, _, next, count)| {
            u64::from(count.saturating_sub(next))
        });
        let tail = (hidden as u64).saturating_sub(1) * fewest as u64 + u64::from(hidden > 0);
        let trail = rest.saturating_sub(tail);
        let (low, high) = (
            low.saturating_add(above).saturating_add(trail),
            high.saturating_sub(below),
        );
        let contradicts = counts.is_some_and(|(counted, whole)| {
            // The slot holds its decoded rows, the `witnessed` and `rest` rows of started entries on undecoded units,
            // and at least one row for each counted entry that no decoded row started.
            let started = rows.saturating_add(witnessed).saturating_add(rest);
            let unseen = whole.saturating_sub(starts);
            let floor = low.max(started.saturating_add(unseen));
            // Each gap counted by `lone` requires at least one entry starting on a hidden unit. The trailing hidden
            // units require one when their form or the counted rows give them more than `rest` rows, and counted
            // rows beyond `started` require one.
            let inner = high.saturating_sub(hidden as u64 * most as u64);
            let tail = tail.max(counted.saturating_sub(inner));
            let needed = lone.saturating_add(u64::from(tail > rest));
            let needed = needed.max(u64::from(counted > started));
            starts > whole || unseen < needed || !(floor..=high).contains(&counted)
        });
        let past_room = low > self.context.charged_rows;
        let inconsistent =
            short.is_some() || mixed.is_some() || foreign || unit_0 || contradicts || past_room;
        let cleared = (self.tally).clears(self.context.charged_rows, self.context.past_charge);
        debug_assert!(!cleared || inconsistent, "a cleared slot loads cold");
        // An inconsistency among decoded units outranks a failed read; a broken entry may follow the gap an unread
        // unit left. For a compact slot, the highest decoded data unit serves as the fallback location for reporting an
        // inconsistency.
        let shows = short.into_iter().chain(mixed).min();
        let counted_at = match (compact, self.tally.top) {
            (true, Some(top)) => top as usize,
            _ => last,
        };
        let sum = |count: fn(&DestGuard) -> u64| guards.iter().map(count).sum::<u64>();
        let live = chunks.iter().map(|chunk| chunk.len() as u64).sum::<u64>();
        let entries = found - sum(|g| g.gone.dropped) + live;
        let unchecked = self.context.checked.is_err();
        let guarded = verdict(&self.context, self.tally, (found, entries), &guards);
        let first = match held {
            Some(UnitDamage::Unread { .. }) if inconsistent => {
                Some(content(shows.or(broken).unwrap_or(counted_at)))
            }
            _ => held.or(shows.map(content)).or(broken.map(content)),
        }
        .or(inconsistent.then(|| content(counted_at)));
        let (verdict, cause, final_set) = match guarded {
            _ if later => (Err(LoadRefusal::StaleWrite), Some(LoadCause::Later), false),
            _ if inconsistent => (
                Err(LoadRefusal::StaleWrite),
                (!unchecked).then_some(LoadCause::Saved),
                false,
            ),
            Err((refusal, cause, final_set)) => (Err(refusal), cause, final_set),
            Ok(()) => (Ok(()), None, false),
        };
        let (slot_superseded, slot_withheld) =
            (sum(|g| g.gone.superseded), sum(|g| g.gone.withheld));
        let other = !failed.is_empty() && !self.tally.damaged;
        // Each destination's chunk list takes the suffix's chunk in place, so the load allocates no new list.
        let shards = (guards.into_iter().zip(chunks))
            .map(|(guard, live)| {
                let mut chunks = guard.chunks;
                chunks.extend(Some(live).filter(|live| !live.is_empty()));
                chunks
            })
            .collect();
        Some(SlotLoad {
            verdict,
            cause,
            final_set,
            shards,
            damage: first.map(|first| Damage {
                first,
                failed,
                unread,
                other,
            }),
            suffix: report,
            lost,
            slot_superseded,
            slot_withheld,
            slot_found: found,
            disputed_units: self.disputed,
            pair: self.pair,
            version: self.tally.version(),
            second_reads: self.reissued,
            first_unit_read: None,
            first_lsn_read: None,
            patch,
        })
    }
}

/// Rows regrouped into whole entries in capture order, with their keys' fingerprints, each routed to its destination's
/// chunk, as [`unit`](Self::unit) states.
#[derive(Debug, Default)]
struct Regroup {
    /// The rows of each unit before the first opening row, `None` for an undecoded unit, and that row's unit.
    lead: Vec<(usize, Option<Vec<Row>>)>,
    opened: Option<usize>,
    first: Option<Row>,
    /// Each destination's whole entries, or the one storage a window's destinations share.
    chunks: Vec<Entries>,
    /// Where each destination's next entry and extent go in the shared storage; empty when each destination's
    /// entries go to the end of its own chunk.
    places: Vec<(usize, usize)>,
    /// The open entry, with its fingerprint and destination, the extent index the next row must carry and the entry's
    /// extent count; an orphan entry, opened by a continuation row, consumes its rows and is never kept.
    open: Option<(CaptureEntry, Route, u16, u16)>,
    orphan: bool,
    /// The entry the last undecoded unit cut.
    cut: Option<(CaptureEntry, Route, u16, u16)>,
    /// The undecoded data units since the last regrouped row; while nonzero, the next row may continue the entry those
    /// units cut.
    hidden: usize,
    /// `proven.0` totals each judged gap's rows above `hidden * counts.fewest`, and `proven.1` each exact gap's room
    /// below `hidden * counts.most`.
    proven: (u64, u64),
    /// The rows of started entries that the judged gaps hold: an exact gap's rows, or the rest of the cut entry and the
    /// rows before the resuming row.
    witnessed: u64,
    /// `lone` counts gaps where `continues` is false and `rows < fewest`. Each such gap holds at least one entry that
    /// starts on a hidden unit.
    lone: u64,
    /// `counts[form as usize]` holds the [`Counts`] of that form under the slot's block-write encoding.
    counts: [Counts; 2],
    starts: u64,
    /// The first unit whose rows break an entry.
    broken: Option<usize>,
    /// A row break contradicts the decoded entry sequence.
    foreign: bool,
}

impl Regroup {
    /// Regroups `rows`, the rows of unit `at`, into whole entries; `None` stands for a unit that did not decode, and
    /// `after` counts the rows the caller passes in its later calls for the same window or lead.
    /// Callers pass each unit once, in unit order; until `opened` is set, rows before the first opening row go to
    /// `lead`. A missing unit or a row that does not continue the open entry drops that entry. A break is foreign
    /// unless it is a continuation row after an undecoded unit, before the next row that opens an entry.
    fn unit(&mut self, at: usize, mut rows: Option<&[Row]>, after: usize) {
        if self.opened.is_none() {
            let opens = rows.and_then(|rows| rows.iter().position(|row| row.index == 0));
            let (lead, body) = rows
                .map(|rows| rows.split_at(opens.unwrap_or(rows.len())))
                .unzip();
            self.lead.push((at, lead.map(<[Row]>::to_vec)));
            if opens.is_none() {
                return;
            }
            self.first = body.and_then(|rows: &[Row]| rows.first().copied());
            (rows, self.opened) = (body, Some(at));
        }
        let Some(rows) = rows else {
            if let Some(open) = self.open.take() {
                self.cut = Some(open);
            }
            // Entry rows reside in data units (`at > 0`), so only an undecoded data unit can interrupt an entry.
            if at > 0 {
                self.hidden += 1;
            }
            return;
        };
        // `left` counts the rows this call and the caller's later calls hold after the current row, the most extents an
        // entry opened here gains before a later window's rows continue it.
        let mut left = after + rows.len();
        // Each row is read where it lies in `rows`: a copy of the 96-byte row to the stack is stored in wide pieces, and
        // the loop's first reads are narrow fields out of the middle of those stores.
        for row in rows {
            left -= 1;
            let (entry, route) = match self.open.take() {
                Some((mut entry, route, next, count))
                    if row.index == next && row.count == count && row.continues(&entry) =>
                {
                    entry.extents.push(row.extent);
                    (entry, route)
                }
                // The general arm below with no held or cut entry and no hidden rows.
                None if row.index == 0 && self.cut.is_none() && self.hidden == 0 => {
                    self.starts += 1;
                    self.orphan = false;
                    if row.count == 1 {
                        self.put(row.dest as usize, row.loaded(), &[row.extent]);
                        continue;
                    }
                    (row.open(left), (row.print, row.dest, row.visited))
                }
                held => {
                    if !self.resumes(at, held.is_some(), row) {
                        self.starts += 1;
                    }
                    self.orphan = row.index != 0;
                    (row.open(left), (row.print, row.dest, row.visited))
                }
            };
            if row.index + 1 < row.count {
                self.open = Some((entry, route, row.index + 1, row.count));
            } else if !std::mem::take(&mut self.orphan) {
                let (print, dest, visited) = route;
                let mut whole = Loaded::of(&entry, print);
                whole.tail = marked(whole.tail, visited);
                self.put(dest as usize, whole, &entry.extents);
            }
        }
    }

    /// Adds the whole entry `entry` of extents `extents` to destination `dest`: at the destination's place in the
    /// shared storage, which then moves past the entry, or at the end of the destination's chunk. A destination's
    /// run in the shared storage has room for one entry per opener routed to it and one extent per row from each of
    /// those openers up to the next opener, so every place lies inside the run.
    // Forced inline into the row loop: an outlined call takes `entry` through the caller's stack, where the loop stores
    // it field by field, and reads it back in wide pieces to copy it to its place.
    #[inline(always)]
    fn put(&mut self, dest: usize, entry: Loaded, extents: &[u64]) {
        let Some((at, extent)) = self.places.get_mut(dest) else {
            let chunk = &mut self.chunks[dest];
            chunk.entries.reserve_exact(1);
            chunk.extents.reserve_exact(extents.len());
            chunk.entries.push(entry);
            return chunk.extents.extend_from_slice(extents);
        };
        let held = &mut self.chunks[0];
        held.entries[*at] = entry;
        held.extents[*extent..*extent + extents.len()].copy_from_slice(extents);
        (*at, *extent) = (*at + 1, *extent + extents.len());
    }

    /// Judges `row`, the first row at unit `at` after the open entry was lost, against the entry an undecoded unit cut
    /// and the `hidden` undecoded units. A row continues the cut entry across `hidden` units of [`Counts::fewest`] to
    /// [`Counts::run`] rows each. For an accepted continuation, the hidden units account for exactly `index - next`
    /// rows of the cut entry. A separate entry fits the gap when `!names_cut` and the cut entry's remaining rows plus
    /// `index` total at most `hidden * counts.run`, and the hidden units then account for at least that total.
    fn resumes(&mut self, at: usize, held: bool, row: &Row) -> bool {
        let (cut, hidden) = (self.cut.take(), std::mem::take(&mut self.hidden));
        let counts = self.counts[row.form.shape()];
        let (fewest, run, widest) = (
            hidden * counts.fewest,
            hidden * counts.run,
            hidden * counts.most,
        );
        let index = usize::from(row.index);
        let names_cut = cut.as_ref().is_some_and(|(entry, ..)| row.continues(entry));
        let gap = cut.as_ref().and_then(|(_, _, next, count)| {
            let gap = index.checked_sub(usize::from(*next))?;
            (names_cut && row.count == *count && (fewest..=run).contains(&gap)).then_some(gap)
        });
        let continues = gap.is_some();
        let rest = cut.map_or(0, |(_, _, next, count)| {
            usize::from(count.saturating_sub(next))
        });
        let fits = continues || (!names_cut && rest.saturating_add(index) <= run);
        if held || index != 0 || !fits {
            self.broken.get_or_insert(at);
            self.foreign |= held || hidden == 0 || !fits;
        }
        let rows = gap.unwrap_or(rest.saturating_add(index));
        self.witnessed = self.witnessed.saturating_add(rows as u64);
        self.lone += u64::from(!continues && fewest > rows);
        self.proven.0 = (self.proven.0).saturating_add(rows.saturating_sub(fewest) as u64);
        if continues {
            self.proven.1 = (self.proven.1).saturating_add(widest.saturating_sub(rows) as u64);
        }
        continues
    }

    /// Continues this regroup with `later`, the units after it: `later`'s lead regroups here, and its first opening row
    /// breaks the entry still open here. `later`'s completed chunks were handed to their destinations before the call,
    /// so `append` takes only its open, cut and lead state.
    fn append(&mut self, mut later: Regroup) {
        let lead = std::mem::take(&mut later.lead);
        let mut after: usize = (lead.iter())
            .filter_map(|(_, rows)| rows.as_ref().map(Vec::len))
            .sum();
        for (at, rows) in lead {
            after -= rows.as_ref().map_or(0, Vec::len);
            self.unit(at, rows.as_deref(), after);
        }
        let (Some(at), Some(first)) = (later.opened, later.first) else {
            return;
        };
        let held = self.open.take().is_some();
        self.resumes(at, held, &first);
        self.broken = self.broken.or(later.broken);
        self.foreign |= later.foreign;
        self.starts += later.starts;
        self.proven = (
            (self.proven.0).saturating_add(later.proven.0),
            (self.proven.1).saturating_add(later.proven.1),
        );
        self.witnessed = self.witnessed.saturating_add(later.witnessed);
        self.lone = self.lone.saturating_add(later.lone);
        (self.open, self.orphan) = (later.open, later.orphan);
        (self.cut, self.hidden) = (later.cut, later.hidden);
    }
}

#[cfg(kani)]
mod verification {
    use super::super::capture::CaptureEntry;
    use super::{Checkpoint, Member, ROW_LEN, UNIT_LEN, chunk_bytes, fields, put_row, row};
    use crate::net::ownership::Shard;

    /// Over two symbolic `(shard, session, capture, unit)` tuples: the unit identities are equal exactly when the
    /// tuples are, so a unit of another shard, session, capture or unit index fails a reader's identity check; the
    /// allocation word holds the capture above the unit index and the version is the capture.
    #[kani::proof]
    fn unit_identity_is_injective() {
        let (Some(s1), Some(s2)) = (Shard::new(kani::any()), Shard::new(kani::any())) else {
            return;
        };
        let a = Checkpoint {
            shard: s1,
            session: kani::any(),
            capture: kani::any(),
        };
        let b = Checkpoint {
            shard: s2,
            session: kani::any(),
            capture: kani::any(),
        };
        let (i, j): (u32, u32) = (kani::any(), kani::any());
        let (x, y) = (a.identity(i), b.identity(j));
        kani::cover!(x == y);
        kani::cover!(a == b && i != j);
        assert_eq!(x == y, (a, i) == (b, j));
        assert_eq!(x.allocation >> 32, u64::from(a.capture));
        assert_eq!(x.allocation as u32, i);
        assert_eq!(x.version, u64::from(a.capture));
        assert_eq!(x.session, a.session);
    }

    /// [`row`] admits exactly the rows whose reserved bytes are zero, whose byte 74 is zero or, for an extent index
    /// of zero under `marks`, one, and whose extent index lies below a nonzero extent count. [`put_row`] of an
    /// admitted row's fields and mark, for an entry of up to three extents, writes the same bytes back.
    #[kani::proof]
    #[kani::unwind(97)]
    fn row_codec_round_trips_and_refuses_reserved_bytes() {
        let bytes: [u8; ROW_LEN] = kani::any();
        let marks: bool = kani::any();
        let index = u16::from_le_bytes([bytes[70], bytes[71]]);
        let count = u16::from_le_bytes([bytes[72], bytes[73]]);
        let zero = bytes[75..80].iter().chain(&bytes[88..96]).all(|&b| b == 0);
        let mark = match bytes[74] {
            0 => Some(false),
            1 if marks && index == 0 => Some(true),
            _ => None,
        };
        let decoded = row(&bytes, marks, None);
        kani::cover!(decoded.is_some());
        kani::cover!(decoded.is_some_and(|row| row.visited));
        kani::cover!(decoded.is_none() && zero && bytes[74] == 1);
        assert_eq!(
            decoded.is_some(),
            zero && mark.is_some() && count > 0 && index < count
        );
        let Some(decoded) = decoded else {
            return;
        };
        assert_eq!(Some(decoded.visited), mark);
        kani::assume(decoded.count <= 3);
        let entry = CaptureEntry {
            key: decoded.key,
            allocation: decoded.allocation,
            session: decoded.session,
            version: decoded.version,
            deadline_ns: decoded.deadline_ns,
            lifetime_ms: decoded.lifetime_ms,
            tail: decoded.tail,
            extents: vec![decoded.extent; usize::from(decoded.count)],
        };
        let mut written = [0; ROW_LEN];
        let member = Member {
            fields: &fields(&entry),
            extents: &entry.extents,
            visited: decoded.visited,
            place: None,
        };
        let place = (decoded.index, decoded.visited);
        put_row(&mut written, &member, place, decoded.extent);
        assert!(written == bytes);
    }

    fn placed_slot() -> (u32, u32, u128, u128) {
        let units: u32 = kani::any();
        kani::assume((1..=4096).contains(&units));
        let slot_units: u32 = kani::any();
        kani::assume((units..=4096).contains(&slot_units));
        let shift: u32 = kani::any();
        kani::assume(shift <= 6);
        let per = 1u32 << shift;
        let start: u32 = kani::any();
        kani::assume(start < per);
        let last = (start + units - 1) >> shift;
        let window = chunk_bytes((1, 1), 1, UNIT_LEN as u128);
        let charged = chunk_bytes((units, slot_units), 1, u128::from(per) * UNIT_LEN as u128);
        (units, per, charged, (u128::from(last) + 1) * window)
    }

    #[kani::proof]
    fn the_chunk_state_charge_covers_every_window_a_slot_touches() {
        let (units, per, charged, touched) = placed_slot();
        assert!(
            charged >= touched,
            "the charge covers each window from the slot's first unit to its last"
        );
        kani::cover!(
            charged == touched && per == 64 && units == 56,
            "a slot of 56 units over two windows of 64 is charged exactly those two"
        );
        kani::cover!(
            charged == touched && per == 1,
            "a slot in one-unit windows is charged one window a unit"
        );
        kani::cover!(
            charged > touched && per == 1,
            "a slot with split reads is charged more"
        );
    }

    #[kani::proof]
    fn a_planted_charge_of_the_quotient_alone_misses_a_window() {
        let (units, per, _, touched) = placed_slot();
        let window = chunk_bytes((1, 1), 1, UNIT_LEN as u128);
        let quotient = u128::from(units.div_ceil(per)) * window;
        kani::cover!(
            quotient < touched && per == 64 && units == 56,
            "a planted charge of the quotient misses the second window of 56 units"
        );
    }
}
