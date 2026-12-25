//! The judge of the recovery formats: what a load may install from an edited checkpoint slot or an edited pair of
//! journal blocks, held as one [`RecoveryVerdict`] an image.
//!
//! An image is judged beside its stored generation, the committed fixture of its length that differs from it in the
//! fewest units, the atomic one at a tie. A unit that differs is damaged where a checksum it stores fails the
//! judge's own computation over the unit's fields, and intact where all of them hold. An image of no generation's
//! length is refused with no load.
//!
//! - ENTRIES-OF-THE-STORED-IMAGE: where every differing unit is damaged, a load refuses, or each entry it installs
//!   equals an entry of the stored generation field for field. A slot loads through [`SlotDecode`]. Blocks replay as
//!   one suffix, once with the certified end at the suffix's end and once at its start, so a first hole is damage in
//!   the one run and can be the tail in the other. A read the load asks for a second time returns the same bytes.
//! - ENCODES-BACK: an accepted journal block sealed again from its decoded parts equals its bytes, and so does an
//!   accepted slot of the written form encoded again from its entries. An accepted slot of the compact form, which no
//!   build writes, loads the same entries as its encoding. A slot is accepted where every unit decodes and the load
//!   installs every entry of it, none withheld. This holds for the image and for a copy whose differing units the
//!   judge seals again, over which the load also runs to its end. A checkpoint unit of the sealed encoding stays in
//!   the copy as it is.
//! - WHOLE-UNITS-ALONE: a journal block's buffer one byte short of a unit or one byte past it, and the last unit of a
//!   slot read that ends one byte short, read as unread.
//!
//! ENCODES-BACK excepts one field, the spare entry of a unit's chunk table. A sealer writes it as zero and a reader
//! checks it by the header crc alone, as `the_reader_accepts_a_resealed_nonzero_tail` of the record header's cases
//! states, so a unit that holds another value there under its header crc is whole and no damage. For such a unit the
//! comparison takes that entry from the accepted unit and the header crc over it from the judge's own checksum, and a
//! unit that differs from the stored one in no other field is held to ENTRIES-OF-THE-STORED-IMAGE as a damaged one is.
//!
//! The entries that ENTRIES-OF-THE-STORED-IMAGE expects are the literals of the cases that hold the stored
//! generations, and the limits, the layouts, the unit header's offsets and the damage rule are the judge's own copies,
//! so none of them comes from a decoder.

use std::sync::LazyLock;

use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::index::KeyHasher;
use crate::net::ownership::Shard;

use super::device::BlockWrite;
use super::record::Crc32c;
use super::recovery::checkpoint::{
    Checkpoint, Counted, Loaded, SlotDecode, SlotLoad, UNIT_LEN, Units, WRITTEN_FORM,
    encode_counted, run,
};
use super::recovery::delta::{self, Block, BlockHole, Change, Part, Record};
use super::recovery::delta_replay::patch;
use super::recovery::{CaptureEntry, LoadLimits};

/// Where a unit's payload starts: 108 bytes of fixed header fields, then a chunk table of two 4-byte entries.
const HEADER: usize = 116;

/// Where the second entry of that table starts, which a unit of one chunk leaves spare.
const SPARE: usize = 112;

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
};

const FOREIGN: &str =
    "a load over damaged units installs an entry that the stored generation does not hold";
const LENGTH: &str = "a buffer of another length than a unit's is not refused as unread";
const BLOCK: &str = "an accepted journal block sealed again differs from its bytes";
const SLOT: &str = "an accepted slot of the written form encoded again differs from its bytes";
const COMPACT: &str = "an accepted slot of the compact form loads other entries than its encoding";

/// What the judge finds of one image.
#[must_use = "a verdict judges nothing until its caller checks it"]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryVerdict {
    /// Every property holds. `installed` says whether a load over the image installs an entry.
    Agree { installed: bool },
    /// The property that fails, in words.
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

/// The stored generations, each atomic one ahead of the sealed one of its length.
static GENERATIONS: LazyLock<[Generation; 4]> = LazyLock::new(|| {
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

/// Judges `image` as the module states.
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
    let holds = |(at, crc): &(usize, Checksum)| unit[*at..at + 4] == crc(unit).to_le_bytes();
    CHECKSUMS.iter().all(holds)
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
        let edited = |at: &usize| {
            let (stored, read) = (unit(self.bytes, *at), unit(image, *at));
            intact(read) && !seals_to(stored, read)
        };
        let foreign = |entry: &CaptureEntry| !self.entries.contains(entry);
        if !differing.iter().any(edited) && installs.iter().flatten().any(foreign) {
            return Err(FOREIGN);
        }
        let copy = self.resealed(image, &differing);
        // The load over the copy has to end. Its edited units are intact, so the load property does not bear on it.
        self.installs(&copy);
        self.encodes_back(image)?;
        self.encodes_back(&copy)?;
        self.refuses_other_lengths(image)?;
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
    /// other read, so a read it asks for again is that one with the same bytes.
    fn loaded(&self, checkpoint: Checkpoint, bytes: &[u8]) -> SlotLoad {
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
        let read = || bytes.to_vec();
        let mut next = Some(decode.window(0, units, read()));
        while let Some(work) = next {
            decode.landed(run(work));
            next = decode.work().or_else(|| {
                decode.take_reread(|_, _| true)?;
                Some(decode.window(0, units, read()))
            });
        }
        decode
            .finish()
            .expect("every unit landed and every job ran")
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
        let bounds = (&prefix, &LIMITS);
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
                let load = self.loaded(checkpoint, bytes);
                // The entries of a load with a damaged unit or a withheld entry are fewer than the slot's.
                if load.damage.is_some() || load.slot_withheld != 0 {
                    return Ok(());
                }
                let Some(entries) = installed(&load) else {
                    return Ok(());
                };
                let members = (&entries[..], Counted::of(&entries));
                let (write, units) = ((crc, self.write), self.units() as u32);
                let encoded = encode_counted(write, checkpoint, members, units, &mut Vec::new())
                    .expect("a slot holds the entries it loads");
                let encoded = flat(&encoded);
                let form = &bytes[HEADER + 20..HEADER + 24];
                if form == WRITTEN_FORM.to_le_bytes() {
                    return held(seals_to(&encoded, bytes), SLOT);
                }
                let again = installed(&self.loaded(checkpoint, &encoded));
                held(again == Some(entries), COMPACT)
            }
            Format::Blocks(first) => (0..self.units()).try_for_each(|at| {
                let (block, mut opened) = (nth(first, at), *unit(bytes, at));
                let parts = delta::open(crc, self.write, block, block.session, &mut opened, vec![]);
                let Ok(parts) = parts else {
                    return Ok(());
                };
                let mut again = [0; UNIT_LEN];
                delta::seal_under(crc, self.write, block, &packed(&parts), &mut again);
                held(seals_to(&again, unit(bytes, at)), BLOCK)
            }),
        }
    }

    /// `image` with each unit of `differing` sealed again: the stored unit's header over the image's payload, under
    /// the judge's own checksums. A unit of a slot of the sealed encoding stays as it is.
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
    fn refuses_other_lengths(&self, image: &[u8]) -> Result<(), &'static str> {
        let refused = match self.format {
            Format::Slot(checkpoint) => {
                let load = self.loaded(checkpoint, &image[..image.len() - 1]);
                let last = self.units() as u32 - 1;
                !load.installable() && load.damage.is_some_and(|damage| damage.unread == [last])
            }
            Format::Blocks(first) => [UNIT_LEN - 1, UNIT_LEN + 1].into_iter().all(|len| {
                let (crc, mut bytes) = (Crc32c::detect(), image[..len].to_vec());
                let opened = delta::open(crc, self.write, first, first.session, &mut bytes, vec![]);
                opened == Err(BlockHole::Unread)
            }),
        };
        if refused { Ok(()) } else { Err(LENGTH) }
    }
}

fn flat(units: &Units) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.iter().copied()).collect()
}

/// Whether `again`, units a sealer wrote, equals the accepted units `bytes`. A unit whose accepted one holds a nonzero
/// spare chunk-table entry first takes that entry and the judge's own header crc over it, the one exception of
/// ENCODES-BACK.
fn seals_to(again: &[u8], bytes: &[u8]) -> bool {
    let mut again = again.to_vec();
    let accepted = bytes.as_chunks::<UNIT_LEN>().0;
    for (written, unit) in again.as_chunks_mut().0.iter_mut().zip(accepted) {
        if unit[SPARE..HEADER] != [0; HEADER - SPARE] {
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

/// The entries `load` installs, each as the capture entry it stands for, or `None` for a load that installs nothing:
/// its verdict refuses, or a unit went unread.
fn installed(load: &SlotLoad) -> Option<Vec<CaptureEntry>> {
    let entry = |(_, loaded, extents): (usize, &Loaded, &[u64])| CaptureEntry {
        key: loaded.identity.key,
        allocation: loaded.identity.allocation,
        session: loaded.identity.session,
        version: loaded.identity.version,
        deadline_ns: loaded.deadline_ns,
        lifetime_ms: loaded.lifetime_ms,
        tail: loaded.tail,
        extents: extents.to_vec(),
    };
    let chunks = load.shards.iter().flatten();
    let installs = load.verdict.is_ok() && load.installable();
    installs.then(|| chunks.flat_map(|chunk| chunk.placed().map(entry)).collect())
}

/// The payload that holds `parts`: the first part's sequence, the count, then each part's header and body. The body of
/// a part that is one whole record is the encoding of what it decodes to; every other body is its own bytes.
fn packed(parts: &[Part]) -> Vec<u8> {
    let mut payload = parts[0].0.seq.to_le_bytes().to_vec();
    payload.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    for (head, body) in parts {
        payload.extend_from_slice(&[head.kind, 0]);
        payload.extend_from_slice(&(body.len() as u16).to_le_bytes());
        payload.extend_from_slice(&head.seq.to_le_bytes());
        payload.extend_from_slice(&head.index.to_le_bytes());
        payload.extend_from_slice(&head.count.to_le_bytes());
        let whole = (head.count == 1).then(|| Record::decode(head.kind, body));
        match whole.flatten() {
            Some(record) => changed(&record).write(&mut payload),
            None => payload.extend_from_slice(body),
        }
    }
    payload
}

fn changed(record: &Record) -> Change<'_> {
    let (removed, inserted) = match record {
        Record::Insert(entry) => (None, Some(entry)),
        Record::Remove { identity, cause } => (Some((identity, *cause)), None),
        Record::Replace { old, cause, new } => (Some((old, *cause)), Some(new)),
    };
    Change { removed, inserted }
}

#[cfg(test)]
#[path = "recovery_judge_tests.rs"]
mod tests;
