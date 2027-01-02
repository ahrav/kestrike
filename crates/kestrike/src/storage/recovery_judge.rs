//! The judge of the recovery formats: what a load may install from an edited checkpoint slot or an edited pair of
//! journal blocks, held as one [`RecoveryVerdict`] an image.
//!
//! An image is judged beside its stored generation, the committed fixture of its length that differs from it in the
//! fewest units, the atomic one that states no place at a tie, so an image whose units all differ meets the atomic
//! readers alone. A unit that differs is damaged where a checksum it stores fails the judge's own computation over the
//! unit's fields, and intact where all of them hold. An image of no generation's length is refused: the verdict is
//! agreement, with no load and no property checked.
//!
//! - ENTRIES-OF-THE-STORED-IMAGE: where every differing unit is damaged, a load refuses, or each entry it installs
//!   equals an entry of the stored generation in every field of [`CaptureEntry`]. A slot loads through [`SlotDecode`].
//!   Blocks replay as one suffix, once with the certified end at the suffix's end and once at its start, so a first
//!   hole is damage in the one run and can be the tail in the other. A read the load asks for a second time returns the
//!   same bytes. A load installs what the decode or the replay hands on as installable. The warm attach behind it does
//!   not run: it refuses a load with a withheld entry and leaves out an entry that is expired or live-only.
//! - ENCODES-BACK: an accepted journal block sealed again from its decoded parts equals its bytes, and so does an
//!   accepted slot of the written form encoded again from its entries, and one of the form that states places from its
//!   entries and the places its decode read. An accepted slot of the compact form, which no build writes, loads the
//!   same entries as its encoding. A slot is accepted where every unit decodes and the load installs every entry of it,
//!   none withheld. The sealer and the encoder fill buffers that hold other bytes, so a byte that one of them leaves
//!   unwritten differs. This holds for the image and for a copy whose differing units the judge seals again, over which
//!   the load also runs to its end. The judge writes checksums and no write identity, so a sealed block with an edited
//!   identity in a later sector stays refused in the copy, under checksums that hold. A checkpoint unit of the sealed
//!   encoding stays in the copy as it is.
//! - WHOLE-UNITS-ALONE: a journal block's buffer that is empty, ends inside the header, or is one byte short of a unit
//!   or one byte past it reads as unread. So does each unit that a slot read does not hold whole, in an empty read, in
//!   one that ends inside the second unit's header and in one a byte short. This holds for the image and the copy. A
//!   slot read past the units asked for is no such buffer: the decode drops the surplus and reads the units before it.
//! - NO-PANIC: no decoder, replay, encoder or sealer panics over the image or the copy. A panic leaves the judge with
//!   no verdict.
//!
//! ENCODES-BACK excepts the spare entry of a unit's chunk table. A sealer writes it as zero and a reader
//! checks it by the header crc alone, as the case `the_reader_accepts_a_resealed_nonzero_tail` of `record::fuzz_tests`
//! states, so a unit that holds another value there under its header crc is whole and no damage. For such a unit the
//! sealer's own entry has to be zero under a header crc that holds. The comparison then takes that entry from the
//! accepted unit and the header crc over it from the judge's own checksum. A unit that differs from the stored one in
//! no other field is held to ENTRIES-OF-THE-STORED-IMAGE as a damaged one is.
//!
//! ENCODES-BACK treats unit 0's eviction-hand slot and session as exceptions. The reader accepts every slot of 32
//! bits and every session. For a unit 0 that records a value other than zero in either field, both fields of the
//! encoding have to be zero. The comparison then takes both from the accepted unit and the unit's three checksums
//! from the judge's own computation.
//!
//! The entries that ENTRIES-OF-THE-STORED-IMAGE expects are the literals of `recovery::stored_generation_tests` and
//! `recovery::sector_tests`, the cases that hold the stored generations. Those of the two generations that state places
//! are the judge's own, and one of its cases holds both files to them. The limits, the layouts, the unit header's
//! offsets and the damage rule are the judge's own copies, so none of them comes from a decoder.

use std::sync::{Arc, LazyLock};

use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::index::{KeyHasher, KeyPair};
use crate::net::ownership::Shard;

use super::device::BlockWrite;
use super::ledger::EngineBudget;
use super::record::Crc32c;
use super::recovery::checkpoint::{
    Checkpoint, Counted, Cut, EncodeRefusal, Loaded, Member, Members, SlotDecode, SlotLoad,
    UNIT_LEN, Units, encode_counted, run,
};
use super::recovery::delta::{self, Block, BlockHole, Change, Part, Record};
use super::recovery::delta_replay::patch;
use super::recovery::{CaptureEntry, Captured, LoadLimits, SideList};
use super::tail_page::{ReadPlaces, TailPlace};

/// Where a unit's payload starts: 108 bytes of fixed header fields, then a chunk table of two 4-byte entries.
const HEADER: usize = 116;

/// Where the second entry of that table starts, which a unit of one chunk leaves spare.
const SPARE: usize = 112;

/// Where unit 0 of a slot states the slot's form, behind its row, entry and unit counts, and the compact form there.
const SLOT_FORM: std::ops::Range<usize> = HEADER + 20..HEADER + 24;
const COMPACT_FORM: u32 = 1;
const PLACED_FORM: u32 = 2;

/// Unit 0 of a slot sets `STATES_HAND` in the word at `STATED` when it records an eviction hand.
const STATED: usize = HEADER + 24;
const STATES_HAND: u64 = 2;

/// Unit 0 of a slot holds the hand's slot in the word at `HAND_SLOT` and the session that set the hand at
/// `HAND_SESSION`.
const HAND_SLOT: usize = HEADER + 48;
const HAND_SESSION: std::ops::Range<usize> = HEADER + 56..HEADER + 64;

/// Where a unit stores each of its checksums, and the judge's own computation of it. The header's covers the other
/// two, so it is written last.
const CHECKSUMS: [(usize, Checksum); 3] = [(108, chunk_crc), (104, context_crc), HEADER_CRC];
const HEADER_CRC: (usize, Checksum) = (12, header_crc);

type Checksum = fn(&[u8; UNIT_LEN]) -> u32;

/// The limits every generation loads under.
const LIMITS: LoadLimits = LoadLimits {
    payload_start: 0,
    payload_end: 1 << 20,
    reserve_units: 1,
    slot_count: 1 << 10,
    n_max: 1 << 10,
    record_chunk_len: 8192,
    extents: super::geometry::EXTENT_LIMIT as usize,
    tails: false,
};

const FOREIGN: &str =
    "a load over damaged units installs an entry that the stored generation does not hold";
const LENGTH: &str = "a buffer of another length than a unit's is not refused as unread";
const BLOCK: &str = "an accepted journal block sealed again differs from its bytes";
const SLOT: &str = "an accepted slot of the written form encoded again differs from its bytes";
const PLACED: &str = "an accepted slot that states places encoded again differs from its bytes";
const COMPACT: &str = "an accepted slot of the compact form loads other entries than its encoding";

/// `Stated` supplies the encoder with an accepted slot's `entries`, the read mark of each in `marks`, the key pair
/// that the slot's unit 0 records, and in `hand` whether that unit records a hand.
struct Stated<'e> {
    entries: &'e [CaptureEntry],
    marks: &'e [bool],
    pair: Option<KeyPair>,
    hand: bool,
}

impl Members for Stated<'_> {
    fn members(
        &self,
        mut each: impl FnMut(Member<'_>) -> Result<(), EncodeRefusal>,
    ) -> Result<(), EncodeRefusal> {
        let mut marks = self.marks.iter().copied();
        (self.entries).members(|member| each(member.marked(marks.next().unwrap_or(false))))
    }

    fn pair(&self) -> Option<KeyPair> {
        self.pair
    }

    fn states_marks(&self) -> bool {
        self.hand
    }
}

/// What the judge finds of one image.
#[must_use = "a verdict judges nothing until its caller checks it"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryVerdict {
    /// Every property holds, or the image is of no generation's length and none was checked. `installed` says whether
    /// a load over the image installs an entry.
    Agree { installed: bool },
    /// The property that fails, in words. A panic, which NO-PANIC rules out, never reaches it.
    Fails(&'static str),
}

/// The units of a stored generation and the identity their reader expects.
enum Format {
    Slot(Checkpoint),
    /// The block of the first unit; each later unit holds the block of the next LSN.
    Blocks(Block),
}

struct Generation {
    bytes: &'static [u8],
    write: BlockWrite,
    format: Format,
    /// The entries of a slot, or the inserts of the blocks' records, in stored order.
    entries: Vec<CaptureEntry>,
}

/// The session, shard and capture of both slot generations; the sealed blocks carry the same shard and session.
const SESSION: u64 = 0x0000_0003_0000_0004;
const SHARD: u32 = 7;
const CAPTURE: u32 = 5;

/// The stored generations, of each length the atomic one that states no place first.
static GENERATIONS: LazyLock<[Generation; 6]> = LazyLock::new(|| {
    let shard = |shard| Shard::new(shard).expect("a generation's shard is in range");
    let checkpoint = Checkpoint {
        shard: shard(SHARD),
        session: SESSION,
        capture: CAPTURE,
    };
    let atomic = Block {
        shard: shard(11),
        session: 0x0000_0006_0000_000C,
        lsn: 0x0000_0000_F304_0531,
    };
    let sealed = Block {
        shard: shard(SHARD),
        session: SESSION,
        lsn: 0x21,
    };
    let entries = |placed: Vec<(CaptureEntry, Option<u64>)>| {
        placed.into_iter().map(|(entry, _)| entry).collect()
    };
    [
        Generation {
            bytes: include_bytes!("recovery/fixtures/checkpoint-1.slot"),
            write: BlockWrite::Atomic,
            format: Format::Slot(checkpoint),
            entries: atomic_slot(),
        },
        Generation {
            bytes: include_bytes!("recovery/fixtures/checkpoint-sealed-1.slot"),
            write: BlockWrite::Sealed,
            format: Format::Slot(checkpoint),
            entries: (0..43)
                .map(|slot| {
                    numbered(
                        slot,
                        0x0203_0405_0607_0831 + u64::from(slot == 1),
                        8 * slot,
                        1,
                    )
                })
                .collect(),
        },
        Generation {
            bytes: include_bytes!("recovery/fixtures/delta-1.blocks"),
            write: BlockWrite::Atomic,
            format: Format::Blocks(atomic),
            entries: atomic_inserts(),
        },
        Generation {
            bytes: include_bytes!("recovery/fixtures/delta-sealed-1.blocks"),
            write: BlockWrite::Sealed,
            format: Format::Blocks(sealed),
            entries: vec![
                numbered(0, 0x0102_0304_0506_0721, 0, 1),
                numbered(1, 2, 8, 1),
                numbered(2, 2, 16, 1),
                numbered(3, 2, 24, 1),
                numbered(4, 0x0102_0304_0506_0722, 32, 1),
                numbered(7, 1, 4096, 600),
            ],
        },
        Generation {
            bytes: include_bytes!("recovery/fixtures/checkpoint-placed-1.slot"),
            write: BlockWrite::Atomic,
            format: Format::Slot(checkpoint),
            entries: entries(placed_slot()),
        },
        Generation {
            bytes: include_bytes!("recovery/fixtures/delta-placed-1.blocks"),
            write: BlockWrite::Atomic,
            format: Format::Blocks(Block {
                lsn: 0x0000_0000_F304_0541,
                ..atomic
            }),
            entries: entries(placed_inserts()),
        },
    ]
});

/// An entry of a sealed generation: its slot in the key's first byte, and `count` extents of one unit from `start`.
fn numbered(slot: u64, version: u64, start: u64, count: u64) -> CaptureEntry {
    let mut key = [0; 32];
    key[0] = slot as u8;
    CaptureEntry {
        key,
        allocation: slot << 32 | 2,
        session: SESSION,
        version,
        deadline_ns: 0,
        lifetime_ms: 0,
        tail: 0,
        extents: (start..start + count)
            .map(|unit| 0x0000_0100_0000_0000 | unit)
            .collect(),
    }
}

/// The entries of `checkpoint-1.slot`.
fn atomic_slot() -> Vec<CaptureEntry> {
    let mut long = vec![0x0000_0260_0000_0400];
    long.extend((1..45).map(|at| 0x0000_0100_0000_0500 + at));
    vec![
        CaptureEntry {
            key: *b"checkpoint generation 1: long...",
            allocation: 0x0000_0021_0000_0007,
            session: 0x0000_0003_0000_0002,
            version: 0x0203_0405_0607_0831,
            deadline_ns: 0x4455_6677_8899_AABB,
            lifetime_ms: 0x3B3C_3D3E,
            tail: 0x0234,
            extents: long,
        },
        CaptureEntry {
            key: *b"checkpoint generation 1: one....",
            allocation: 0x0000_0022_0000_0008,
            session: 0x0000_0003_0000_0004,
            version: 0x0203_0405_0607_0832,
            deadline_ns: 0x5566_7788_99AA_BBCC,
            lifetime_ms: 0x4B4C_4D4E,
            tail: 0x0345,
            extents: vec![0x0000_0400_0000_0600],
        },
        CaptureEntry {
            key: *b"checkpoint generation 1: two....",
            allocation: 0x0000_0023_0000_0009,
            session: 0x0000_0003_0000_0002,
            version: 0x0203_0405_0607_0833,
            deadline_ns: 0x6677_8899_AABB_CCDD,
            lifetime_ms: 0x5B5C_5D5E,
            tail: 0x0456,
            extents: vec![0x0000_0100_0000_0700, 0x0000_0200_0000_0710],
        },
    ]
}

/// The inserts of `delta-1.blocks`, the new entry of its REPLACE among them. Its removals name no entry of these.
fn atomic_inserts() -> Vec<CaptureEntry> {
    vec![
        CaptureEntry {
            key: *b"delta generation 1: INSERT short",
            allocation: 0x0000_0011_0000_0001,
            session: 0x0000_0006_0000_0006,
            version: 0x0102_0304_0506_0721,
            deadline_ns: 0x1122_3344_5566_7788,
            lifetime_ms: 0x0A0B_0C0D,
            tail: 0x0123,
            extents: vec![0x0000_03A0_0000_1234, 0x0000_0100_0000_1240],
        },
        CaptureEntry {
            key: *b"delta generation 1: REPLACE new.",
            allocation: 0x0000_0015_0000_0005,
            session: 0x0000_0006_0000_0008,
            version: 0x0102_0304_0506_0725,
            deadline_ns: 0x2233_4455_6677_8899,
            lifetime_ms: 0x1B1C_1D1E,
            tail: 0x0456,
            extents: vec![
                0x0000_0100_0000_2000,
                0x0000_0200_0000_2010,
                0x0000_0300_0000_2020,
            ],
        },
        CaptureEntry {
            key: *b"delta generation 1: INSERT wide.",
            allocation: 0x0000_0016_0000_0006,
            session: 0x0000_0006_0000_000A,
            version: 0x0102_0304_0506_0726,
            deadline_ns: 0x3344_5566_7788_99AA,
            lifetime_ms: 0x2B2C_2D2E,
            tail: 0x0789,
            extents: (0..600).map(|at| 0x0000_0100_0000_4000 + at).collect(),
        },
    ]
}

/// The entries of `checkpoint-placed-1.slot`, each with the unit of the tail page that its row states. The second and
/// the third share one page and hold the fewest and the most tail bytes a row of it takes. The first and the last end
/// in units of their own.
fn placed_slot() -> Vec<(CaptureEntry, Option<u64>)> {
    let mut long = vec![0x0000_0260_0000_0800];
    long.extend((1..45).map(|at| 0x0000_0100_0000_0900 + at));
    vec![
        (
            CaptureEntry {
                key: *b"checkpoint placed 1: long.......",
                allocation: 0x0000_0031_0000_0007,
                session: 0x0000_0003_0000_0002,
                version: 0x0203_0405_0607_0841,
                deadline_ns: 0x4455_6677_8899_AAC1,
                lifetime_ms: 0x3B3C_3D41,
                tail: 0x0234,
                extents: long,
            },
            None,
        ),
        (
            CaptureEntry {
                key: *b"checkpoint placed 1: least tail.",
                allocation: 0x0000_0032_0000_0008,
                session: 0x0000_0003_0000_0004,
                version: 0x0203_0405_0607_0842,
                deadline_ns: 0x5566_7788_99AA_BBC2,
                lifetime_ms: 0x4B4C_4D42,
                tail: 0x1001,
                extents: vec![0x0000_0400_0000_0A00],
            },
            Some(0x000A_B1C2),
        ),
        (
            CaptureEntry {
                key: *b"checkpoint placed 1: most tail..",
                allocation: 0x0000_0033_0000_0009,
                session: 0x0000_0003_0000_0002,
                version: 0x0203_0405_0607_0843,
                deadline_ns: 0x6677_8899_AABB_CCD3,
                lifetime_ms: 0x5B5C_5D43,
                tail: 0x1080,
                extents: vec![0x0000_0100_0000_0A10],
            },
            Some(0x000A_B1C2),
        ),
        (
            CaptureEntry {
                key: *b"checkpoint placed 1: own tail...",
                allocation: 0x0000_0034_0000_000A,
                session: 0x0000_0003_0000_0004,
                version: 0x0203_0405_0607_0844,
                deadline_ns: 0x7788_99AA_BBCC_DDE4,
                lifetime_ms: 0x6B6C_6D44,
                tail: 0x0345,
                extents: vec![0x0000_0200_0000_0A20],
            },
            None,
        ),
    ]
}

/// The inserts of `delta-placed-1.blocks`, each with the place its record states: a record of kind 4, the new entry of
/// one of kind 5, and one of kind 1 that spans both blocks. The removal of the second names no entry of these.
fn placed_inserts() -> Vec<(CaptureEntry, Option<u64>)> {
    vec![
        (
            CaptureEntry {
                key: *b"delta placed 1: INSERT placed...",
                allocation: 0x0000_0011_0000_0001,
                session: 0x0000_0006_0000_0006,
                version: 0x0102_0304_0506_0731,
                deadline_ns: 0x1122_3344_5566_7791,
                lifetime_ms: 0x0A0B_0C11,
                tail: 0x1023,
                extents: vec![0x0000_03A0_0000_1234],
            },
            Some(0x000C_D1E2),
        ),
        (
            CaptureEntry {
                key: *b"delta placed 1: REPLACE new.....",
                allocation: 0x0000_0015_0000_0005,
                session: 0x0000_0006_0000_0008,
                version: 0x0102_0304_0506_0735,
                deadline_ns: 0x2233_4455_6677_88A5,
                lifetime_ms: 0x1B1C_1D25,
                tail: 0x1080,
                extents: vec![0x0000_0200_0000_2010],
            },
            Some(0x000C_D1E3),
        ),
        (
            CaptureEntry {
                key: *b"delta placed 1: INSERT wide.....",
                allocation: 0x0000_0016_0000_0006,
                session: 0x0000_0006_0000_000A,
                version: 0x0102_0304_0506_0736,
                deadline_ns: 0x3344_5566_7788_99B6,
                lifetime_ms: 0x2B2C_2D36,
                tail: 0x0789,
                extents: (0..600).map(|at| 0x0000_0100_0000_4000 + at).collect(),
            },
            None,
        ),
    ]
}

/// Judges `image` as the module states.
///
/// # Panics
///
/// Where NO-PANIC fails, or where an expectation of the judge's own on a load or an encode does.
pub fn judge_recovery(image: &[u8]) -> RecoveryVerdict {
    let Some(stored) = nearest(image) else {
        return RecoveryVerdict::Agree { installed: false };
    };
    match stored.judged(image) {
        Ok(installed) => RecoveryVerdict::Agree { installed },
        Err(fails) => RecoveryVerdict::Fails(fails),
    }
}

fn nearest(image: &[u8]) -> Option<&'static Generation> {
    let alike = GENERATIONS
        .iter()
        .filter(|stored| stored.bytes.len() == image.len());
    alike.min_by_key(|stored| stored.differing(image).len())
}

/// Unit `at` of `bytes`, which hold it whole.
fn unit(bytes: &[u8], at: usize) -> &[u8; UNIT_LEN] {
    &bytes.as_chunks().0[at]
}

/// Whether the three checksums `unit` stores hold.
fn intact(unit: &[u8; UNIT_LEN]) -> bool {
    CHECKSUMS.into_iter().all(|crc| holds(unit, crc))
}

fn holds(unit: &[u8; UNIT_LEN], (at, crc): (usize, Checksum)) -> bool {
    unit[at..at + 4] == crc(unit).to_le_bytes()
}

fn write_crc(unit: &mut [u8; UNIT_LEN], (at, crc): (usize, Checksum)) {
    let crc = crc(unit);
    unit[at..at + 4].copy_from_slice(&crc.to_le_bytes());
}

/// The checksum of the payload, which is one chunk.
fn chunk_crc(unit: &[u8; UNIT_LEN]) -> u32 {
    crc32c(&[&unit[HEADER..]])
}

/// The checksum of the version, the identity with the lengths, and the position, followed by the payload.
fn context_crc(unit: &[u8; UNIT_LEN]) -> u32 {
    crc32c(&[&unit[8..12], &unit[16..80], &unit[88..104], &unit[HEADER..]])
}

/// The checksum of the header with its own field read as zero.
fn header_crc(unit: &[u8; UNIT_LEN]) -> u32 {
    crc32c(&[&unit[..12], &[0; 4], &unit[16..HEADER]])
}

/// The crc32c of `runs` joined, one bit at a time, so a fault of the crate's own checksum hides no damaged unit.
fn crc32c(runs: &[&[u8]]) -> u32 {
    let step = |crc: u32, _| crc >> 1 ^ (0x82F6_3B78 & (crc & 1).wrapping_neg());
    let bytes = runs.iter().copied().flatten();
    !bytes.fold(!0, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), step))
}

impl Generation {
    fn units(&self) -> usize {
        self.bytes.len() / UNIT_LEN
    }

    /// The units of `image`, of this generation's length, that differ from the stored ones.
    fn differing(&self, image: &[u8]) -> Vec<usize> {
        let differs = |at: &usize| unit(image, *at) != unit(self.bytes, *at);
        (0..self.units()).filter(differs).collect()
    }

    /// Whether a load over `image` installs an entry, once every property holds of it.
    ///
    /// # Errors
    ///
    /// The first property that fails, in words.
    fn judged(&self, image: &[u8]) -> Result<bool, &'static str> {
        let differing = self.differing(image);
        let installs = self.installs(image);
        let foreign = |entry: &CaptureEntry| !self.entries.contains(entry);
        let held_to_load = |at: &usize| {
            let (stored, read) = (unit(self.bytes, *at), unit(image, *at));
            !intact(read) || seals_to(stored, read)
        };
        if installs.iter().flatten().any(foreign) && differing.iter().all(held_to_load) {
            return Err(FOREIGN);
        }
        self.encodes_back(image)?;
        self.refuses_other_lengths(image)?;
        let copy = self.resealed(image, &differing);
        if copy != image {
            // The load over the copy has to end. A unit sealed again is intact, so the load property bears on no edit
            // that it still holds.
            self.installs(&copy);
            self.encodes_back(&copy)?;
            self.refuses_other_lengths(&copy)?;
        }
        Ok(installs.iter().any(|entries| !entries.is_empty()))
    }

    /// The entries of each load over `image` that installs.
    fn installs(&self, image: &[u8]) -> Vec<Vec<CaptureEntry>> {
        match self.format {
            Format::Slot(checkpoint) => Vec::from_iter(installed(&self.loaded(checkpoint, image))),
            Format::Blocks(first) => [self.units() as u64, 0]
                .into_iter()
                .filter_map(|certified| self.replayed(first, certified, image))
                .collect(),
        }
    }

    /// The load of `bytes` as the slot of `checkpoint`, which one read hands over whole. The decode asks for no
    /// other read, so a read it asks for again is that one with the same bytes. Each call draws other hash keys. No
    /// verdict depends on them: the one destination takes every key, and [`installed`] leaves out `Loaded::print`.
    fn loaded(&self, checkpoint: Checkpoint, bytes: &[u8]) -> SlotLoad {
        self.placed(checkpoint, bytes).0
    }

    /// [`loaded`](Self::loaded) with the places its rows state.
    fn placed(&self, checkpoint: Checkpoint, bytes: &[u8]) -> (SlotLoad, Arc<ReadPlaces>) {
        let units = self.units() as u32;
        let prefix = Layout {
            units: FIRST_SLOT_UNIT,
            slots: 0,
            slot_units: units,
            entries: 0,
        };
        let mut decode = SlotDecode::new(
            (Crc32c::detect(), self.write),
            checkpoint,
            units,
            checkpoint.session,
            LIMITS,
            (KeyHasher::seeded(), 1),
            (prefix, 0, &[]),
        )
        .expect("the units fill the layout's slot and one destination takes every key");
        let places = Arc::new(ReadPlaces::new(LIMITS.slot_count));
        decode.reading_places(Arc::clone(&places));
        let read = || bytes.to_vec();
        let mut next = decode.window(0, units, read());
        while let Some(work) = next {
            decode.landed(run(work));
            next = decode.work().or_else(|| {
                decode.take_reread(|_, _| true)?;
                decode.window(0, units, read())
            });
        }
        let load = decode.finish();
        (load.expect("every unit landed and every job ran"), places)
    }

    /// The live entries of a replay of `bytes` as one suffix from `first` whose first `certified` blocks lie below
    /// its certified end, or `None` where the report holds the install.
    fn replayed(&self, first: Block, certified: u64, bytes: &[u8]) -> Option<Vec<CaptureEntry>> {
        let blocks = self.units() as u64;
        let prefix = Layout {
            units: FIRST_SLOT_UNIT + blocks,
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let suffix = Suffix {
            session: first.session,
            start: first.lsn,
            certified: first.lsn + certified,
            end: first.lsn + blocks,
        };
        let reader = (Crc32c::detect(), first.shard, first.session);
        let read = |lsn: u64, into: &mut [u8; UNIT_LEN]| {
            *into = *unit(bytes, (lsn - first.lsn) as usize);
            true
        };
        let bounds = (&prefix, &LIMITS, None);
        let (live, report, ..) = patch(self.write, reader, bounds, first.lsn, &[suffix], read)
            .expect("the judge's limits are valid");
        report.installable().then_some(live)
    }

    /// Whether what a decoder accepts of `bytes` encodes back, as ENCODES-BACK states.
    fn encodes_back(&self, bytes: &[u8]) -> Result<(), &'static str> {
        let crc = Crc32c::detect();
        let held = |holds: bool, fails| if holds { Ok(()) } else { Err(fails) };
        match self.format {
            Format::Slot(checkpoint) => {
                let (load, places) = self.placed(checkpoint, bytes);
                let Some(entries) = accepted(&load) else {
                    return Ok(());
                };
                let (marks, hand) = (marks(&load), stated_hand(unit(bytes, 0)));
                let stated = Stated {
                    entries: &entries,
                    marks: &marks,
                    pair: load.pair,
                    hand: hand.is_some(),
                };
                let members = (&stated, Counted::of(&entries));
                let (write, units) = ((crc, self.write), self.units() as u32);
                // The encode fills buffers that hold other bytes, so a byte it leaves unwritten differs.
                let mut kept = vec![Box::new([!0; UNIT_LEN]); units as usize];
                let states_places = bytes[SLOT_FORM] == PLACED_FORM.to_le_bytes();
                let fails = if states_places { PLACED } else { SLOT };
                let encoded = if states_places {
                    let place = |entry: &CaptureEntry| places.of(&delta::identity_of(entry));
                    let cut = placed_cut(&stated, place);
                    encode_counted(write, checkpoint, (&cut, cut.counted()), units, &mut kept)
                } else {
                    encode_counted(write, checkpoint, members, units, &mut kept)
                };
                let encoded = encoded.expect("a slot holds the entries it loads");
                let mut encoded = flat(&encoded);
                // A slot that mixes forms is refused, so unit 0 speaks for it. The compact form alone need not encode
                // back to its bytes.
                if bytes[SLOT_FORM] != COMPACT_FORM.to_le_bytes() {
                    let other = hand.filter(|&stated| stated != (0, 0));
                    if let Some((slot, session)) = other {
                        let first = &mut encoded.as_chunks_mut::<UNIT_LEN>().0[0];
                        if first[HAND_SLOT..HAND_SESSION.end] != [0; 16] {
                            return Err(fails);
                        }
                        first[HAND_SLOT..HAND_SLOT + 8]
                            .copy_from_slice(&u64::from(slot).to_le_bytes());
                        first[HAND_SESSION].copy_from_slice(&session.to_le_bytes());
                        CHECKSUMS.into_iter().for_each(|crc| write_crc(first, crc));
                    }
                    return held(seals_to(&encoded, bytes), fails);
                }
                let again = self.loaded(checkpoint, &encoded);
                let same = accepted(&again) == Some(entries) && self::marks(&again) == marks;
                held(same, COMPACT)
            }
            Format::Blocks(first) => (0..self.units()).try_for_each(|at| {
                let (block, mut opened) = (nth(first, at), *unit(bytes, at));
                let parts = delta::open(crc, self.write, block, block.session, &mut opened, vec![]);
                let Ok(parts) = parts else {
                    return Ok(());
                };
                // As for a slot, the sealer fills a buffer that holds other bytes.
                let mut again = [!0; UNIT_LEN];
                let mut payload = packed(&parts);
                let named = delta::command(block.lsn, unit(bytes, at));
                delta::restate(&mut payload, block.lsn - named);
                delta::seal_under(crc, self.write, block, &payload, &mut again);
                held(seals_to(&again, unit(bytes, at)), BLOCK)
            }),
        }
    }

    /// `image` with each unit of `differing` sealed again: the stored unit's header over the image's payload, under
    /// the judge's own checksums. The write identity of a sealed block's later sectors stays the image's, and a unit of
    /// a slot of the sealed encoding stays as it is.
    fn resealed(&self, image: &[u8], differing: &[usize]) -> Vec<u8> {
        let mut copy = image.to_vec();
        if matches!(self.format, Format::Slot(_)) && self.write == BlockWrite::Sealed {
            return copy;
        }
        for &at in differing {
            let into = &mut copy.as_chunks_mut().0[at];
            into[..HEADER].copy_from_slice(&unit(self.bytes, at)[..HEADER]);
            CHECKSUMS.into_iter().for_each(|crc| write_crc(into, crc));
        }
        copy
    }

    /// Whether the decoders refuse a buffer of another length than a unit's, as WHOLE-UNITS-ALONE states.
    fn refuses_other_lengths(&self, bytes: &[u8]) -> Result<(), &'static str> {
        let refused = match self.format {
            Format::Slot(checkpoint) => {
                let mut reads = [0, UNIT_LEN + HEADER - 1, bytes.len() - 1].into_iter();
                reads.all(|len| {
                    let load = self.loaded(checkpoint, &bytes[..len]);
                    let unread = Vec::from_iter((len / UNIT_LEN) as u32..self.units() as u32);
                    !load.installable() && load.damage.is_some_and(|damage| damage.unread == unread)
                })
            }
            Format::Blocks(first) => (0..self.units()).all(|at| {
                let (crc, block) = (Crc32c::detect(), nth(first, at));
                let mut buffers = [0, HEADER - 1, UNIT_LEN - 1, UNIT_LEN + 1].into_iter();
                buffers.all(|len| {
                    let mut buffer = unit(bytes, at).to_vec();
                    buffer.resize(len, 0);
                    let (reader, parts) = (block.session, vec![]);
                    let opened = delta::open(crc, self.write, block, reader, &mut buffer, parts);
                    opened == Err(BlockHole::Unread)
                })
            }),
        };
        if refused { Ok(()) } else { Err(LENGTH) }
    }
}

/// The cut that a capture hands the encoder where its storage shares tail pages: what `stated` holds, with the place
/// `place` gives each entry.
fn placed_cut(stated: &Stated<'_>, place: impl Fn(&CaptureEntry) -> Option<TailPlace>) -> Cut {
    let (mut cut, budget) = (Cut::new(), EngineBudget::new(usize::MAX));
    for (entry, &visited) in stated.entries.iter().zip(stated.marks) {
        let captured = Captured {
            visited,
            place: place(entry),
        };
        cut.push_captured(entry, captured, &budget)
            .expect("the allocator serves the judge");
    }
    if let Some(pair) = stated.pair {
        cut.key(pair);
    }
    if stated.hand {
        cut.state_marks();
    }
    cut.save(SideList::default().stating_places((Some(LIMITS.payload_end), true)));
    cut
}

fn flat(units: &Units) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.iter().copied()).collect()
}

/// Whether `again`, units a sealer wrote, equals the accepted units `bytes`. Where an accepted unit holds a nonzero
/// spare chunk-table entry, the sealer's has to hold a zero one under its own header crc, and then takes that entry
/// and the judge's header crc over it, the one exception of ENCODES-BACK.
fn seals_to(again: &[u8], bytes: &[u8]) -> bool {
    let mut again = again.to_vec();
    let accepted = bytes.as_chunks::<UNIT_LEN>().0;
    for (written, unit) in again.as_chunks_mut().0.iter_mut().zip(accepted) {
        if unit[SPARE..HEADER] != [0; HEADER - SPARE] {
            if written[SPARE..HEADER] != [0; HEADER - SPARE] || !holds(written, HEADER_CRC) {
                return false;
            }
            written[SPARE..HEADER].copy_from_slice(&unit[SPARE..HEADER]);
            write_crc(written, HEADER_CRC);
        }
    }
    again == bytes
}

/// The block `at` LSNs behind `first`.
fn nth(first: Block, at: usize) -> Block {
    Block {
        lsn: first.lsn + at as u64,
        ..first
    }
}

/// The entries of an accepted slot. A load with a damaged unit or a withheld entry returns fewer than its slot holds.
fn accepted(load: &SlotLoad) -> Option<Vec<CaptureEntry>> {
    let whole = load.damage.is_none() && load.slot_withheld == 0;
    installed(load).filter(|_| whole)
}

/// The entries `load` installs, each as the capture entry it stands for, or `None` for a load that installs nothing:
/// its verdict refuses, or a unit went unread. `Loaded::print` depends on the hasher's drawn keys and is left out.
fn installed(load: &SlotLoad) -> Option<Vec<CaptureEntry>> {
    let entry = |(_, loaded, extents): (usize, &Loaded, &[u64])| CaptureEntry {
        key: loaded.identity.key,
        allocation: loaded.identity.allocation,
        session: loaded.identity.session,
        version: loaded.identity.version,
        deadline_ns: loaded.deadline_ns,
        lifetime_ms: loaded.lifetime_ms,
        tail: loaded.tail(),
        extents: extents.to_vec(),
    };
    let chunks = load.shards.iter().flatten();
    let installs = load.verdict.is_ok() && load.installable();
    installs.then(|| chunks.flat_map(|chunk| chunk.placed().map(entry)).collect())
}

/// `marks` returns read marks in the same order as the entries from `accepted(&load)`.
fn marks(load: &SlotLoad) -> Vec<bool> {
    let chunks = load.shards.iter().flatten();
    (chunks.flat_map(|chunk| chunk.placed()))
        .map(|(_, loaded, _)| loaded.visited())
        .collect()
}

/// `stated_hand` returns the slot and the session of the hand that `first`, unit 0 of a slot, records, and `None`
/// when `STATES_HAND` is clear.
fn stated_hand(first: &[u8; UNIT_LEN]) -> Option<(u32, u64)> {
    let word = |at: usize| u64::from_le_bytes(first[at..at + 8].try_into().unwrap());
    (word(STATED) & STATES_HAND != 0).then(|| (word(HAND_SLOT) as u32, word(HAND_SESSION.start)))
}

/// The bytes ahead of a part's body.
const PART_HEADER: usize = 16;

/// The payload that holds `parts`: the first part's sequence, the count, then each part's header and body. The body of
/// a part that is one whole record is the encoding of what it decodes to; every other body is its own bytes. The
/// decoder gives one part for each record of a run. Those of one run lie byte to byte in the block, and a part header
/// parts them from every other.
fn packed(parts: &[Part]) -> Vec<u8> {
    let joins = |(ahead, one): &Part, (head, next): &Part| {
        let adjoin = one.as_ptr_range().end == next.as_ptr_range().start;
        ahead.run.is_some() && head.run.is_some() && adjoin
    };
    let parts_of_block = || parts.chunk_by(joins);
    let mut payload = match parts.first() {
        Some((head, _)) => head.seq.to_le_bytes().to_vec(),
        None => delta::PAD_MARK.to_vec(),
    };
    payload.extend_from_slice(&(parts_of_block().count() as u16).to_le_bytes());
    for part in parts_of_block() {
        let (head, body) = &part[0];
        if let Some(run) = &head.run {
            put_run(run.values(), part, &mut payload);
            continue;
        }
        payload.extend_from_slice(&[head.kind, 0]);
        payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
        payload.extend_from_slice(&head.seq.to_le_bytes());
        payload.extend_from_slice(&head.index.to_le_bytes());
        payload.extend_from_slice(&head.count.to_le_bytes());
        let whole = (head.count == 1).then(|| Record::decode(head.kind, body));
        match whole.flatten() {
            Some(Record::Move(moved)) => moved.write(&mut payload),
            Some(Record::Short { old, cause, new }) => {
                let place = delta::place_of(head.kind, body);
                old.write(cause, place.is_some(), &mut payload);
                let (removed, inserted) = (None, new.as_ref());
                Change {
                    removed,
                    inserted,
                    place: None,
                }
                .write(None, &mut payload);
                payload.extend(place.map(u64::to_le_bytes).into_iter().flatten());
            }
            Some(record) => {
                changed(&record).write(None, &mut payload);
                let place = delta::place_of(head.kind, body).map(u64::to_le_bytes);
                payload.extend(place.into_iter().flatten());
            }
            None => payload.extend_from_slice(body),
        }
    }
    payload
}

/// Appends the run that states `values` and holds the records of `parts`: a part of kind 9 under the one mask, the
/// stated part, and each record as the encoding of what it decodes to.
fn put_run(
    (session, second, expiry): (u64, u64, (u32, u16)),
    parts: &[Part],
    payload: &mut Vec<u8>,
) {
    let at = payload.len();
    payload.extend_from_slice(&[9, 0b0111_1001, 0, 0]);
    payload.extend_from_slice(&parts[0].0.seq.to_le_bytes());
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    payload.extend_from_slice(&session.to_le_bytes());
    payload.extend_from_slice(&expiry.0.to_le_bytes());
    for field in [expiry.1, 0, 1] {
        payload.extend_from_slice(&field.to_le_bytes());
    }
    payload.extend_from_slice(&second.to_le_bytes());
    for (head, body) in parts {
        let record = match Record::read(head, body) {
            Some((Record::Insert(new), place)) => Some((None, Some(new), place)),
            Some((Record::Short { old, cause, new }, place)) => {
                Some((Some((old, cause)), new, place))
            }
            _ => None,
        };
        let Some((old, new, place)) = record else {
            payload.extend_from_slice(body);
            continue;
        };
        let tag_at = payload.len();
        payload.push(0);
        let mut tag = 0;
        if let Some((old, cause)) = old {
            tag = 1 + cause as u8 + if new.is_some() { 3 } else { 0 };
            payload.extend_from_slice(&old.allocation.to_le_bytes());
            match old.session {
                None => {}
                Some(other) if other == second => tag |= 1 << 3,
                Some(other) => {
                    tag |= 2 << 3;
                    payload.extend_from_slice(&other.to_le_bytes());
                }
            }
        }
        if let Some(new) = new {
            let words = [new.allocation, new.extents[0], new.version, new.deadline_ns];
            payload.extend_from_slice(&new.key);
            payload.extend(words.into_iter().flat_map(u64::to_le_bytes));
            if (new.lifetime_ms, new.tail) != expiry {
                tag |= 1 << 6;
                payload.extend_from_slice(&new.lifetime_ms.to_le_bytes());
                payload.extend_from_slice(&new.tail.to_le_bytes());
            }
        }
        if let Some(place) = place {
            tag |= 1 << 5;
            payload.extend_from_slice(&place.to_le_bytes());
        }
        payload[tag_at] = tag;
    }
    let len = (payload.len() - at - PART_HEADER) as u16;
    payload[at + 2..at + 4].copy_from_slice(&len.to_le_bytes());
}

fn changed(record: &Record) -> Change<'_> {
    let (removed, inserted) = match record {
        Record::Insert(entry) => (None, Some(entry)),
        Record::Remove { identity, cause } => (Some((identity, *cause)), None),
        Record::Replace { old, cause, new } => (Some((old, *cause)), Some(new)),
        Record::Move(_) | Record::Short { .. } => (None, None),
    };
    Change {
        removed,
        inserted,
        place: None,
    }
}

#[cfg(test)]
#[path = "recovery_judge_tests.rs"]
mod tests;
