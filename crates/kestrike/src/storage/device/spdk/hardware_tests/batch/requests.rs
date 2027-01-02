//! One batch, its rows and the digest of their work.
//!
//! The fills are the keys from 0 up, one each at version 1 in the class the cell's pattern gives the key for the seed. The hits are the gets of the batch's [`Hits`]: for a count, keys that `SplitMix64` on the seed draws below the count of fills, so keys repeat and a filled key can be drawn by none; for the word `each`, every filled key once, in key order from 0 up. [`work`] folds what each request moved in the order of the rows, so the digest is the same for every order in which the requests ended. A hit adds its key, the count of its bytes and their checksum. A fill adds its key and the record length of its class, so a row of fills follows the seed through the class the pattern draws for each key.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::super::cell::ops::{Class, Op, Request, content, key_bytes};
use super::super::cell::owner::{CHUNK_LEN, Cut, Shape};
use super::super::cell::pattern::Pattern;
use super::super::cell::timed;
use super::sums::Slot;
use crate::storage::layout::ObjectGeometry;
use crate::storage::record::{RecordConfig, ValidRecordConfig, claim_header};
use crate::storage::seeded::SplitMix64;
use crate::storage::{Crc32c, IO_UNIT};

/// The row a run measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Fill,
    Hit,
}

impl Row {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Hit => "hit",
        }
    }

    pub(super) fn parse(word: &str) -> Option<Self> {
        [Self::Fill, Self::Hit]
            .into_iter()
            .find(|row| row.word() == word)
    }

    /// Whether a run of the row opens warm behind its fills: row `hit` for its counted gets, and row `fill` with the word `each` to read its fills back.
    pub(super) fn reopens(self, hits: Hits) -> bool {
        self == Self::Hit || hits == Hits::Each
    }
}

/// What a run reads, as the hits' variable states it. A batch holds its hits as this one value, so the word `each` stands beside no count: its count is the count of the fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hits {
    /// That many gets, each of a key that `SplitMix64` on the seed draws below the count of fills. Row `fill` sends none of them.
    Drawn(u64),
    /// One get of each filled key, in key order from 0 up: the counted gets of row `hit`, and the gets by which row `fill` reads its fills back.
    Each,
}

impl Hits {
    /// The word of the hits' variable that states [`Self::Each`], which the record of a run with it names.
    pub(super) const EACH: &'static str = "each";

    /// The count of the gets over `filled` fills.
    pub(super) fn count(self, filled: u64) -> u64 {
        match self {
            Self::Drawn(count) => count,
            Self::Each => filled,
        }
    }
}

/// One batch: the row, the pattern of the seed over its keys, which are the fills, the hits, the shape of the tenure and the reading of the monotonic clock at which the run's limit passes.
///
/// The count of fills stands once, as the pattern's count of keys: the fills are the keys `0..pattern.keys`. A batch that a run sends holds `pattern` over `shape.classes`, in their order, and counts one request or more: the pattern gives a request its class and the shape that class's lengths. The run refuses another batch ahead of its first act. Its caller bounds the count of fills and a count of hits: the rows of a stretch stand in memory together, in room that is reserved ahead of the stretch's open.
#[derive(Debug, Clone)]
pub(super) struct Batch {
    pub(super) row: Row,
    pub(super) pattern: Pattern,
    pub(super) hits: Hits,
    pub(super) shape: Shape,
    pub(super) limit_us: u64,
}

impl Batch {
    /// The count of the hits: the count that was given, and with the word `each` the count of the fills.
    pub(super) fn hits(&self) -> u64 {
        self.hits.count(self.pattern.keys)
    }

    /// The count of the requests the row counts: the fills of row `fill`, which are the pattern's keys, and the hits of row `hit`.
    pub(super) fn count(&self) -> u64 {
        match self.row {
            Row::Fill => self.pattern.keys,
            Row::Hit => self.hits(),
        }
    }

    /// Whether the run reads back what its counted fills stored: row `fill` with the word `each`.
    pub(super) fn reads_back(&self) -> bool {
        self.row == Row::Fill && self.hits == Hits::Each
    }

    /// The bytes that the records of the batch's fills take on the volume: the units that the record format gives the record of each key's class. `None` where the format lays out no record of a class.
    pub(super) fn taken(&self) -> Option<u64> {
        let units = (0..self.pattern.keys).map(|key| {
            let class = &self.shape.classes[self.pattern.class(key)];
            Some(record(class)?.total_units())
        });
        Some(units.sum::<Option<u64>>()? * IO_UNIT as u64)
    }
}

/// The record format of the cell's chunk length.
fn format() -> Option<ValidRecordConfig> {
    let chunk_len = CHUNK_LEN;
    RecordConfig { chunk_len }.validate().ok()
}

/// The geometry that the record format gives the record of `class`.
fn record(class: &Class) -> Option<ObjectGeometry> {
    ObjectGeometry::new(class.staged() as u64, &format()?)
}

/// A reading of the places of a batch's fills, held to the records that the fills owe the device. The owner gives the fills their places in an order of its own, so each place names its key by its header. A record stands whole at a place where the header verifies for a key of the batch at version 1, states as many bytes as the key's class and the checksums of the cell's content for that key and version, where that content stands behind the header, and where no place ahead showed the key. The session and the allocation in the header and the rest of the last unit are the owner's and are not held. A record of more than one extent is not owed: a warm open serves none, so a run that fills one ends at that open or at its get.
pub(super) struct Records<'b> {
    batch: &'b Batch,
    crc: Crc32c,
    /// The keys whose records the places showed.
    shown: BTreeSet<u64>,
    /// The content of the record in hand, and how many of its bytes were held.
    record: (Vec<u8>, usize),
    /// The device byte up to which the places were held, and the reads that ended ahead of their turn.
    held: u64,
    ahead: BTreeMap<u64, Vec<u8>>,
    /// The first device byte whose unit shows no record that is owed.
    pub(super) unheld: Option<u64>,
}

impl<'b> Records<'b> {
    /// The records of `batch`, whose places start at the device byte `start`.
    pub(super) fn owed(batch: &'b Batch, start: u64) -> Self {
        Self {
            batch,
            crc: Crc32c::detect(),
            shown: BTreeSet::new(),
            record: (Vec::new(), 0),
            held: start,
            ahead: BTreeMap::new(),
            unheld: None,
        }
    }

    /// Holds `bytes`, the whole units that a read from the device byte `at` on returned, once the bytes ahead of them were held.
    pub(super) fn seen(&mut self, at: u64, bytes: &[u8]) {
        self.ahead.insert(at, bytes.to_vec());
        while let Some(bytes) = self.ahead.remove(&self.held) {
            for unit in bytes.chunks(IO_UNIT) {
                if self.unheld.is_none() && self.unit(unit) != Some(true) {
                    self.unheld = Some(self.held);
                }
                self.held += IO_UNIT as u64;
            }
        }
    }

    /// Whether `unit` is the next unit of the record in hand or, where that one is whole, the first unit of a record whose key no place showed. `None` where no such record starts there.
    fn unit(&mut self, unit: &[u8]) -> Option<bool> {
        let (pattern, mut from) = (&self.batch.pattern, 0);
        if self.record.1 == self.record.0.len() {
            let claimed = claim_header(self.crc, &format()?, unit).ok()?;
            let named = claimed.identity;
            let key = u64::from_be_bytes(named.key[24..].try_into().ok()?);
            let owed = key < pattern.keys && (named.key, named.version) == (key_bytes(key), 1);
            if !owed || !self.shown.insert(key) {
                return None;
            }
            let class = &self.batch.shape.classes[pattern.class(key)];
            let content = content(pattern.seed, key, 1, class.staged());
            if claimed.layout.payload_len() != content.len() as u64 {
                return None;
            }
            for index in 0..claimed.layout.chunk_count() {
                let chunk = claimed.layout.chunk(index)?;
                let bytes = &content[chunk.start as usize..chunk.end as usize];
                claimed.verified.verify_chunk(self.crc, index, bytes).ok()?;
            }
            (from, self.record) = (claimed.layout.header_bytes(), (content, 0));
        }
        let (content, held) = &mut self.record;
        let len = (unit.len() - from).min(content.len() - *held);
        let same = unit[from..from + len] == content[*held..*held + len];
        *held += len;
        Some(same)
    }
}

/// The least bytes of a body by which a unit shows that it was written. A record's bytes are words of 8 bytes that the seed draws, no two of them equal, so at most one word is zero, and any 23 bytes in a row hold two whole words.
pub(super) const TELLING: u64 = 23;

/// The bytes of its body that the last unit of the record of `class` holds.
pub(super) fn last_unit(class: &Class) -> Option<u64> {
    let record = record(class)?;
    let last = record.extent(record.extents() - 1);
    let bytes = last.header + last.coverage.end - last.coverage.start;
    Some((bytes - (last.units - 1) * IO_UNIT as u64).min(class.body as u64))
}

fn row(pattern: &Pattern, op: Op, key: u64) -> timed::Row {
    let request = Request {
        op,
        key,
        version: 1,
        class: pattern.class(key),
    };
    timed::Row {
        offset_us: None,
        request,
    }
}

thread_local! {
    /// A case's refusal of one reservation on its thread: `Some(ahead)` lets the next `ahead` calls of [`room`] pass and refuses the call behind them, as the allocator's refusal would be, and is `None` from then on.
    pub(super) static REFUSED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Whether a case refuses this reservation through [`REFUSED`].
fn refused() -> bool {
    let ahead = REFUSED.get();
    REFUSED.set(ahead.and_then(|ahead| ahead.checked_sub(1)));
    ahead == Some(0)
}

/// A vector with room for `count` items, or the cut `memory` where the count passes the address space or the allocator refuses the room. The room is reserved once, at the exact count, so a vector that takes `count` items or fewer allocates nothing behind this call. A host that overcommits its memory grants a room it has no pages for and refuses one only where the count passes what the process may map.
pub(super) fn room<T>(count: u64) -> Result<Vec<T>, Cut> {
    let mut room = Vec::new();
    let count = usize::try_from(count).ok().filter(|_| !refused());
    let reserved = count.and_then(|count| room.try_reserve_exact(count).ok());
    reserved.map(|()| room).ok_or_else(|| Cut::new("memory"))
}

/// The fills of the keys `0..count` in key order, in a vector reserved by [`room`].
pub(super) fn fills(pattern: &Pattern, count: u64) -> Result<Vec<timed::Row>, Cut> {
    let mut rows = room(count)?;
    rows.extend((0..count).map(|key| row(pattern, Op::Fill, key)));
    Ok(rows)
}

/// The gets of `hits` over the keys below `filled`, in a vector reserved by [`room`]: for a count, that many gets in the order of the draws, and for the word `each`, one get of each key in key order from 0 up.
///
/// # Panics
///
/// If `filled` is zero and a count of draws is not, behind a reservation of the rows' room that was granted.
pub(super) fn hits(pattern: &Pattern, filled: u64, hits: Hits) -> Result<Vec<timed::Row>, Cut> {
    let mut rows = room(hits.count(filled))?;
    match hits {
        Hits::Drawn(count) => {
            let mut draws = SplitMix64::new(pattern.seed);
            rows.extend((0..count).map(|_| row(pattern, Op::Get, draws.below(filled))));
        }
        Hits::Each => rows.extend((0..filled).map(|key| row(pattern, Op::Get, key))),
    }
    Ok(rows)
}

/// The CRC-32C over `slots` in their order, or `None` where a slot is empty. Each slot adds its key and its bytes as little-endian 64-bit numbers, and a get its checksum behind them as a little-endian 32-bit number.
pub(super) fn work(slots: &[Option<Slot>]) -> Option<u32> {
    let mut digest = Crc32c::detect().start();
    for slot in slots {
        let slot = slot.as_ref()?;
        digest.update(&slot.key.to_le_bytes());
        digest.update(&slot.bytes.to_le_bytes());
        if let Some(sum) = slot.sum {
            digest.update(&sum.to_le_bytes());
        }
    }
    Some(digest.finish())
}
