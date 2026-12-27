//! Peak replay memory includes the retained suffix reads and the replay's own allocations. These cases hold that
//! peak within [`delta_replay::bytes`](crate::storage::recovery::delta_replay::bytes) of the suffix's blocks for
//! each densest block content, a wrapped suffix, a read that fails while others are outstanding, and the second
//! issue of every read behind a tail and of every read of a suffix that holds a withheld entry. Each measurement
//! ends before the first slot window lands.

use super::*;
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::recovery::checkpoint::Work;
use crate::storage::recovery::delta::{COMMIT_BLOCKS, Cause, identity_of};
use crate::storage::recovery::delta_replay::{bytes as replay_bytes, charge as replay_charge};

/// Every suffix of these cases replays over a checkpoint of `SLOT` entries.
const SLOT: usize = 41 * 64 * 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// INSERTs of one extent, the shortest record that keeps an entry.
    Inserts,
    /// REMOVEs, the shortest record.
    Removes,
    Sevens,
    /// INSERTs of `EXTENT_LIMIT` extents, the most a record takes.
    Widest,
    /// [`Kind::Widest`] whose second INSERT claims the first unit of the first. The replay withholds both entries,
    /// so the load issues each read of the suffix once more.
    Shared,
    /// REPLACEs of a checkpoint entry by an entry of `EXTENT_LIMIT` extents, the widest record body.
    Replaces,
    /// The record sequence cycles through one-extent INSERTs, REMOVEs of checkpoint entries, REPLACEs, and
    /// seven-extent INSERTs.
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    InOrder,
    /// The suffix starts past the middle of its region, so its blocks wrap the region's end.
    Wrapped,
    /// Four reads are outstanding at a time and complete newest first, and one of the first four fails.
    Failed,
    /// Only the first block passes its checks, so the hole at the second block is a tail and the load issues
    /// every read behind it a second time.
    Tail,
}

const KINDS: [Kind; 7] = [
    Kind::Inserts,
    Kind::Removes,
    Kind::Sevens,
    Kind::Widest,
    Kind::Shared,
    Kind::Replaces,
    Kind::Mixed,
];

/// Distinct serials occupy disjoint ranges of one-unit extents when `count <= EXTENT_LIMIT`.
fn wide(serial: usize, count: u64, limits: &LoadLimits) -> CaptureEntry {
    let mut made = suffix_entry(serial, SLOT, 5, 0, limits);
    let start = limits.payload_end + serial as u64 * (EXTENT_LIMIT + 1);
    let extent = |at| ExtentLocator::new(start + at, 1).unwrap().bits();
    made.extents = (0..count).map(extent).collect();
    made
}

/// One level of `kind`'s records over the checkpoint `entries`, and the entry count of a load that holds both.
/// `limits.payload_end` rises by the range that [`wide`] entries of serials up to `SLOT` occupy.
fn levels(
    kind: Kind,
    entries: &[CaptureEntry],
    limits: &mut LoadLimits,
) -> (Vec<Vec<Record>>, usize) {
    let old = |serial: usize| identity_of(&entries[serial]);
    let replace = |serial: usize, new| Record::Replace {
        old: old(serial),
        cause: Cause::Evict,
        new,
    };
    let (records, held): (Vec<Record>, usize) = match kind {
        Kind::Inserts => (dense_levels(0, SLOT, limits).remove(0), 3 * SLOT),
        Kind::Removes => (dense_levels(1, SLOT, limits).remove(0), SLOT),
        Kind::Sevens => (dense_levels(2, SLOT, limits).remove(0), 3 * SLOT),
        Kind::Widest => {
            let wide = |serial| Record::Insert(wide(serial, EXTENT_LIMIT, limits));
            ((1..=96).map(wide).collect(), SLOT + 96)
        }
        Kind::Shared => {
            let shared = wide(1, 1, limits).extents[0];
            let wide = |serial| {
                let mut made = wide(serial, EXTENT_LIMIT, limits);
                if serial == 2 {
                    made.extents[0] = shared;
                }
                Record::Insert(made)
            };
            ((1..=96).map(wide).collect(), SLOT + 94)
        }
        Kind::Replaces => {
            let wide = |serial| replace(serial, wide(serial, EXTENT_LIMIT, limits));
            ((1..=96).map(wide).collect(), SLOT)
        }
        Kind::Mixed => {
            let record = |serial: usize| match serial % 4 {
                0 => Record::Insert(suffix_entry(serial, SLOT, 5, 0, limits)),
                1 => Record::Remove {
                    identity: old(serial),
                    cause: Cause::Invalidate,
                },
                2 => replace(serial, wide(serial, 7, limits)),
                _ => Record::Insert(wide(serial, 7, limits)),
            };
            let inserted = (1..SLOT).filter(|serial| serial % 4 != 1).count();
            let removed = (1..SLOT)
                .filter(|serial| matches!(serial % 4, 1 | 2))
                .count();
            ((1..SLOT).map(record).collect(), SLOT + inserted - removed)
        }
    };
    limits.payload_end += (SLOT as u64 + 2) * (EXTENT_LIMIT + 1);
    (vec![records], held)
}

#[derive(Debug)]
struct Replayed {
    blocks: u64,
    /// Peak increase in live bytes over the pre-read baseline, measured through the suffix reread loop.
    peak: usize,
    /// Bytes from suffix reads that completed before the replay job.
    raw: usize,
    reads: usize,
    rereads: usize,
    /// The finished load's entry count, its unread suffix blocks, and its suffix report's `installable`.
    load: (usize, u64, bool),
}

/// Returns the replay measurements and the entry count [`levels`] expects when every record applies.
fn replayed(kind: Kind, shards: usize, shape: Shape) -> (Replayed, usize) {
    let entries = entries(SLOT);
    let mut limits = load_limits(SLOT);
    limits.slot_count = 8 * SLOT + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let (levels, held) = levels(kind, &entries, &mut limits);
    let written = suffix_image(&entries, &levels, (&[], false)).2[0].end;
    let from = match shape {
        Shape::Wrapped => written / 2 + 2,
        _ => 0,
    };
    let (layout, ck, ancestry, bytes) =
        suffix_image_at(&entries, &levels, (&[], false), (from, false));
    let image = (layout, ck, ancestry, bytes);
    let what = format!("{kind:?} {shape:?}");
    (read(image, limits, (from, shards), shape, &what), held)
}

/// The replay measurements of a load of `image`, a prefix image as [`suffix_image_at`] returns it, whose first
/// suffix starts at `from`.
fn read(
    (layout, ck, mut ancestry, mut bytes): (Layout, NamedCheckpoint, Vec<Suffix>, Vec<u8>),
    limits: LoadLimits,
    (from, shards): (u64, usize),
    shape: Shape,
    what: &str,
) -> Replayed {
    let region = crate::storage::recovery::delta::blocks(&layout);
    let delta = (layout.units - region) * IO_UNIT as u64;
    if shape == Shape::Tail {
        bytes[delta as usize + IO_UNIT..].fill(0xEE);
        ancestry[0].certified = 1;
    }
    let blocks = ancestry[0].end - ancestry[0].start;
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        &layout,
        shard(),
        (ck, from, &ancestry),
        SUFFIX_READER,
        (limits, &EngineBudget::unlimited()),
        routing(shards),
    )
    .unwrap();
    let image = |range: DeviceRange| bytes[range.start() as usize..range.end() as usize].to_vec();
    let depth = if shape == Shape::Failed { 4 } else { 1 };
    let (mut slots, mut pending) = (Vec::with_capacity(32), Vec::with_capacity(depth));
    let (mut raw, mut failed, mut reads, mut rereads) = (0, false, 0, 0);
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    while slots.is_empty() {
        while pending.len() < depth && slots.is_empty() {
            match reader.next_read() {
                Some(range) if range.start() < delta => slots.push(range),
                Some(range) => pending.push(range),
                None => break,
            }
        }
        assert!(!pending.is_empty() || !slots.is_empty(), "{what}");
        while let Some(range) = pending.pop() {
            reads += 1;
            let fails = shape == Shape::Failed && !failed && pending.len() == 1;
            let job = if fails {
                failed = true;
                reader.failed(range)
            } else {
                raw += range.byte_len() as usize;
                reader.completed(range, image(range))
            };
            assert!(job.job().is_none(), "a suffix read");
        }
    }
    let job = reader.decode().work().expect("the replay job");
    assert!(matches!(job, Work::Replay(_)), "{what}");
    reader.decode().landed(run(job));
    while let Some(range) = reader.next_read() {
        if range.start() < delta {
            slots.push(range);
            continue;
        }
        rereads += 1;
        assert!(reader.completed(range, image(range)).job().is_none());
    }
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    while !slots.is_empty() {
        for range in slots.drain(..) {
            if let Some(job) = reader.completed(range, image(range)).job() {
                reader.decode().landed(run(job));
            }
        }
        while let Some(job) = reader.decode().work() {
            reader.decode().landed(run(job));
        }
        slots.extend(std::iter::from_fn(|| reader.next_read()));
    }
    assert!(reader.done(), "{what}");
    let slot = reader.finish().unwrap();
    assert_eq!((slot.verdict, slot.damage), (Ok(()), None), "{what}");
    let entries = slot.shards.iter().flatten().map(Chunk::len).sum();
    let load = (entries, slot.suffix.missed, slot.suffix.installable());
    Replayed {
        blocks,
        peak,
        raw,
        reads,
        rereads,
        load,
    }
}

fn within(read: &Replayed, per_block: usize) -> bool {
    read.peak <= read.blocks as usize * per_block
}

fn charge() -> usize {
    replay_bytes(1).unwrap()
}

#[test]
fn a_dense_suffix_replays_within_its_charge_in_order_and_wrapped() {
    for kind in KINDS {
        for (shape, shards) in [
            (Shape::InOrder, 4),
            (Shape::InOrder, 64),
            (Shape::Wrapped, 4),
        ] {
            let (read, held) = replayed(kind, shards, shape);
            let what = format!("{kind:?} {shape:?}, {shards} shards: {read:?}");
            let rereads = match kind {
                Kind::Shared => read.reads,
                _ => 0,
            };
            assert_eq!(
                (read.load, read.rereads),
                ((held, 0, true), rereads),
                "{what}"
            );
            assert!(read.raw < read.peak && within(&read, charge()), "{what}");
        }
    }
}

#[test]
fn a_read_that_fails_among_outstanding_reads_leaves_the_replay_within_its_charge() {
    for kind in KINDS {
        let read = replayed(kind, 4, Shape::Failed).0;
        let (_, missed, installable) = read.load;
        assert!(missed > 0 && !installable, "{kind:?}: {read:?}");
        assert!(
            read.raw < read.peak && within(&read, charge()),
            "{kind:?}: {read:?}"
        );
    }
}

#[test]
fn the_second_issue_of_every_read_behind_a_tail_stays_within_the_charge() {
    for kind in KINDS {
        let read = replayed(kind, 4, Shape::Tail).0;
        let (_, missed, installable) = read.load;
        assert_eq!(
            (read.rereads, missed, installable),
            (read.reads, 0, true),
            "{kind:?}: {read:?}"
        );
        assert!(
            read.raw < read.peak && within(&read, charge()),
            "{kind:?}: {read:?}"
        );
    }
}

#[test]
fn a_charge_of_the_reads_alone_or_of_half_the_widest_replay_is_too_low() {
    let widest = replayed(Kind::Widest, 4, Shape::InOrder).0;
    let half = widest.peak / widest.blocks as usize / 2;
    for kind in KINDS {
        let read = replayed(kind, 4, Shape::InOrder).0;
        assert!(!within(&read, IO_UNIT), "{kind:?}: {read:?}");
        assert!(
            kind == Kind::Removes || !within(&read, half),
            "{kind:?}: {read:?}"
        );
    }
}

/// A prefix image of the checkpoint `entries` and one suffix whose every block holds the next `each` of `records`
/// and no part of another, as a log seals the changes of one poll, in the form [`suffix_image_at`] returns.
fn sparse_image(
    entries: &[CaptureEntry],
    (records, each): (&[Record], usize),
) -> (Layout, NamedCheckpoint, Vec<Suffix>, Vec<u8>) {
    use crate::storage::recovery::delta::Block;
    use crate::storage::recovery::delta_tests::packed_at;
    let session = (3 << 32) | 2;
    let (slot, ck, mut bytes) = slot_image(entries, false);
    let end = records.len().div_ceil(each) as u64;
    let layout = Layout {
        units: slot.units + end + 2,
        ..slot
    };
    bytes.resize(layout.units as usize * IO_UNIT, 0xEE);
    for (lsn, held) in (0..).zip(records.chunks(each)) {
        let first = Block {
            shard: shard(),
            session,
            lsn,
        };
        let sealed = packed_at(first, (each as u64 * lsn..).zip(held));
        assert_eq!(sealed.len(), 1, "block {lsn} holds its records");
        let at = (slot.units + lsn) as usize * IO_UNIT;
        bytes[at..at + IO_UNIT].copy_from_slice(&sealed[0][..]);
    }
    let suffix = Suffix {
        session,
        start: 0,
        certified: end,
        end,
    };
    (layout, ck, vec![suffix], bytes)
}

/// A suffix of 8,195 blocks, the delta region of eight times 1,024 blocks and the three of a prefix's rounding,
/// installs every record and replays within the charge of its blocks where each block holds one one-extent
/// INSERT, 106 payload bytes, and where each holds five, 490 payload bytes and 4,015,550 in all, under the
/// 4,087,460 a tenure commits. That charge is the charge of the 1,027 blocks whose whole payload a tenure commits
/// and one unit for each of the 7,168 blocks past them, and the replay holds every block's unit.
#[test]
fn a_suffix_of_few_records_a_block_past_the_committed_blocks_replays_within_its_charge() {
    const BLOCKS: usize = 8 * 1024 + 3;
    let committed = replay_bytes(COMMIT_BLOCKS).unwrap();
    let charge = replay_charge([BLOCKS as u64]).unwrap();
    assert_eq!(
        (COMMIT_BLOCKS, charge),
        (1_027, committed + 7_168 * IO_UNIT)
    );
    for each in [1, 5] {
        let entries = entries(SLOT);
        let mut limits = load_limits(SLOT);
        limits.slot_count = SLOT + each * BLOCKS + 64;
        (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
        let insert = |serial| Record::Insert(suffix_entry(serial, SLOT, 5, 0, &limits));
        let records: Vec<Record> = (1..=each * BLOCKS).map(insert).collect();
        let image = sparse_image(&entries, (&records, each));
        let what = format!("{each} records a block");
        let read = read(image, limits, (0, 4), Shape::InOrder, &what);
        assert_eq!(
            (read.blocks, read.load, read.raw),
            (
                BLOCKS as u64,
                (SLOT + each * BLOCKS, 0, true),
                BLOCKS * IO_UNIT
            ),
            "{what}: {read:?}"
        );
        assert!(
            read.raw < read.peak && read.peak <= charge,
            "{what}: {read:?} {charge}"
        );
    }
}
