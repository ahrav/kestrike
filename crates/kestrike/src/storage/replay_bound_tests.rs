//! Peak replay memory includes the retained suffix reads and the replay's own allocations. These cases hold that
//! peak within [`delta_replay::bytes`](crate::storage::recovery::delta_replay::bytes) of the suffix's blocks for
//! each densest block content, a wrapped suffix, a read that fails while others are outstanding, and the second
//! issue of every read behind a tail and of every read of a suffix that holds a withheld entry. Each measurement
//! ends before the first slot window lands.

use super::*;
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::recovery::checkpoint::Work;
use crate::storage::recovery::delta::{Cause, identity_of};
use crate::storage::recovery::delta_replay::bytes as replay_bytes;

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
    /// [`Kind::Widest`] under a reader's limit of one extent.
    Past,
    /// [`Kind::Past`] whose INSERTs each claim the units of the first. The replay withholds every one of them, so the
    /// load issues each read of the suffix once more.
    Lapped,
    /// [`Kind::Past`] whose extents each span two units across a 64-unit boundary of their own, so no two spans join and
    /// each takes two filter words.
    Crossing,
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

impl Kind {
    /// The most extents an INSERT of the kind carries, which the kind's replay takes as its reader's limit.
    fn extents(self) -> usize {
        match self {
            Self::Inserts | Self::Removes | Self::Past | Self::Lapped | Self::Crossing => 1,
            Self::Sevens | Self::Mixed => 7,
            Self::Widest | Self::Shared | Self::Replaces => EXTENT_LIMIT as usize,
        }
    }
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
        Kind::Widest | Kind::Past => {
            let wide = |serial| Record::Insert(wide(serial, EXTENT_LIMIT, limits));
            let kept = if kind == Kind::Past { 0 } else { 96 };
            ((1..=96).map(wide).collect(), SLOT + kept)
        }
        Kind::Lapped => {
            let units = wide(1, EXTENT_LIMIT, limits).extents;
            let wide = |serial| {
                let mut made = wide(serial, EXTENT_LIMIT, limits);
                made.extents.clone_from(&units);
                Record::Insert(made)
            };
            ((1..=96).map(wide).collect(), SLOT)
        }
        Kind::Crossing => {
            // 65 INSERTs of 2,115 extents hold 137,475 extents, just past 2^17, so a list of them that grew by
            // doubling has almost as much room again.
            let first = limits.payload_end.next_multiple_of(64);
            let crossing = |at| ExtentLocator::new(first + 64 * at + 63, 2).unwrap().bits();
            let past = |serial: usize| {
                let mut made = suffix_entry(serial, SLOT, 5, 0, limits);
                let at = (serial as u64 - 1) * EXTENT_LIMIT;
                made.extents = (at..at + EXTENT_LIMIT).map(crossing).collect();
                Record::Insert(made)
            };
            ((1..=65).map(past).collect(), SLOT)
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
    /// Each destination's last chunk, which is the suffix's run where the suffix kept an entry there: the entries it
    /// holds and the entries its storage has room for.
    routed: Vec<(usize, usize)>,
}

/// Returns the replay measurements and the entry count [`levels`] expects when every record applies.
fn replayed(kind: Kind, shards: usize, shape: Shape) -> (Replayed, usize) {
    let entries = entries(SLOT);
    let mut limits = load_limits(SLOT);
    limits.slot_count = 8 * SLOT + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    limits.extents = kind.extents();
    let (levels, held) = levels(kind, &entries, &mut limits);
    let written = suffix_image(&entries, &levels, (&[], false)).2[0].end;
    let from = match shape {
        Shape::Wrapped => written / 2 + 2,
        _ => 0,
    };
    let (layout, ck, mut ancestry, mut bytes) =
        suffix_image_at(&entries, &levels, (&[], false), (from, false));
    let region = crate::storage::recovery::delta::blocks(&layout);
    let delta = (layout.units - region) * IO_UNIT as u64;
    if shape == Shape::Tail {
        bytes[delta as usize + IO_UNIT..].fill(0xEE);
        ancestry[0].certified = 1;
    }
    let image = (layout, ck, ancestry, bytes);
    let what = format!("{kind:?} {shape:?}");
    let read = measured(&image, from, limits, shards, shape == Shape::Failed, &what);
    (read, held)
}

type Image = (Layout, NamedCheckpoint, Vec<Suffix>, Vec<u8>);

fn measured(
    (layout, ck, ancestry, bytes): &Image,
    from: u64,
    limits: LoadLimits,
    shards: usize,
    failing: bool,
    what: &str,
) -> Replayed {
    let region = crate::storage::recovery::delta::blocks(layout);
    let delta = (layout.units - region) * IO_UNIT as u64;
    let blocks = ancestry
        .iter()
        .map(|suffix| suffix.end - suffix.start)
        .sum();
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        (*ck, from, ancestry),
        SUFFIX_READER,
        (limits, &EngineBudget::unlimited()),
        routing(shards),
    )
    .unwrap();
    let image = |range: DeviceRange| bytes[range.start() as usize..range.end() as usize].to_vec();
    let depth = if failing { 4 } else { 1 };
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
            let fails = failing && !failed && pending.len() == 1;
            let job = if fails {
                failed = true;
                reader.failed(range, FAILED_READ)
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
    let last = slot.shards.iter().filter_map(|chunks| chunks.last());
    let routed = last.map(|chunk| (chunk.len(), chunk.storage().1)).collect();
    Replayed {
        blocks,
        peak,
        raw,
        reads,
        rereads,
        load,
        routed,
    }
}

fn within(read: &Replayed, per_block: usize) -> bool {
    read.peak <= read.blocks as usize * per_block
}

/// Whether `read`'s peak lies within the charge of its blocks for `kind`'s limit.
fn charged(read: &Replayed, kind: Kind) -> bool {
    read.peak <= replay_bytes(read.blocks, kind.extents()).unwrap()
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
            assert!(read.raw < read.peak && charged(&read, kind), "{what}");
        }
    }
}

#[test]
fn inserts_past_the_reader_s_limit_replay_within_the_charge_of_that_limit_and_install_none() {
    for kind in [Kind::Past, Kind::Crossing] {
        let (read, held) = replayed(kind, 4, Shape::InOrder);
        assert_eq!(held, SLOT);
        assert_eq!(
            (read.load, read.rereads),
            ((held, 0, true), 0),
            "{kind:?}: {read:?}"
        );
        assert!(
            read.raw < read.peak && charged(&read, kind),
            "{kind:?}: {read:?}"
        );
    }
}

#[test]
fn inserts_past_the_reader_s_limit_on_the_same_units_replay_within_the_charge_of_that_limit() {
    let (read, held) = replayed(Kind::Lapped, 4, Shape::InOrder);
    assert_eq!(held, SLOT);
    assert_eq!(
        (read.load, read.rereads),
        ((held, 0, true), read.reads),
        "{read:?}"
    );
    assert!(
        read.raw < read.peak && charged(&read, Kind::Lapped),
        "{read:?}"
    );
}

#[test]
fn a_read_that_fails_among_outstanding_reads_leaves_the_replay_within_its_charge() {
    for kind in KINDS {
        let read = replayed(kind, 4, Shape::Failed).0;
        let (_, missed, installable) = read.load;
        assert!(missed > 0 && !installable, "{kind:?}: {read:?}");
        assert!(
            read.raw < read.peak && charged(&read, kind),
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
            read.raw < read.peak && charged(&read, kind),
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

#[test]
fn a_dense_suffix_of_8_216_blocks_replays_within_its_charge_and_above_the_records_of_1_027_blocks()
{
    use crate::storage::recovery::delta::{Block, PART_HEADER};
    use crate::storage::recovery::delta_tests::packed_at;
    // 41 one-extent INSERTs of 96 bytes take 3,936 of a block's 3,980 payload bytes.
    const A_BLOCK: usize = 41;
    const BLOCKS: usize = 8 * 1_027;
    let entries = entries(SLOT);
    let first = Record::Insert(suffix_entry(1, SLOT, 5, 0, &load_limits(SLOT)));
    let part = PART_HEADER + first.body().unwrap().1.len();
    assert_eq!(part, 96);
    let count = BLOCKS * A_BLOCK;
    let mut limits = load_limits(SLOT);
    limits.slot_count = SLOT + count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    limits.extents = 1;
    let insert = |serial| Record::Insert(suffix_entry(serial, SLOT, 5, 0, &limits));
    let records: Vec<Record> = (1..=count).map(insert).collect();
    let session = (3 << 32) | 2;
    let mut blocks = Vec::new();
    for (at, sealed) in records.chunks(A_BLOCK).enumerate() {
        let first = Block {
            shard: shard(),
            session,
            lsn: at as u64,
        };
        let packed = packed_at(first, ((at * A_BLOCK) as u64..).zip(sealed));
        assert_eq!(packed.len(), 1, "block {at}");
        blocks.extend(packed);
    }
    let end = blocks.len() as u64;
    assert_eq!(end, BLOCKS as u64);
    blocks.last_mut().unwrap()[UNIT_LEN / 2] ^= 1;
    let (slot_layout, ck, mut bytes) = slot_image(&entries, false);
    let layout = Layout {
        units: slot_layout.units + end + 2,
        ..slot_layout
    };
    bytes.resize(layout.units as usize * IO_UNIT, 0xEE);
    for (lsn, block) in blocks.iter().enumerate() {
        let at = (slot_layout.units as usize + lsn) * IO_UNIT;
        bytes[at..at + IO_UNIT].copy_from_slice(&block[..]);
    }
    let ancestry = vec![Suffix {
        session,
        start: 0,
        certified: end - 1,
        end,
    }];
    let what = "8,216 dense blocks";
    let read = measured(&(layout, ck, ancestry, bytes), 0, limits, 4, false, what);
    let held = SLOT + (BLOCKS - 1) * A_BLOCK;
    assert_eq!((read.blocks, read.raw), (end, end as usize * IO_UNIT));
    assert_eq!((read.load, read.rereads), ((held, 0, true), 1), "{read:?}");
    let charged = replay_bytes(end, 1).unwrap();
    assert!(read.peak <= charged, "{read:?} within {charged}");
    // The peak by hand, for each kept record: 100 bytes of its block's unit, at 41 records a block; its entry of 96
    // and its extent of 8; its fate; in the patch its key of 32, two bucket ends at the most, its slot, its span of 16
    // and two filter words at the most; and in `resolve` its slot pair of 16 and its span word of 8, each with growth
    // room of as much again at the most, and the span's sort word. That is 349 bytes. A replay that kept the growth
    // room of its entries, 53 bytes a record here, peaks above it.
    let kept = (BLOCKS - 1) * A_BLOCK;
    assert!(read.peak <= 349 * kept, "{read:?}");
    // Each destination's last chunk is the suffix's run, reserved at its count. A run that grew as it filled holds
    // room past its entries.
    let runs: usize = read.routed.iter().map(|run| run.0).sum();
    assert_eq!((read.routed.len(), runs), (4, kept), "{read:?}");
    let exact = |&(entries, room): &(usize, usize)| entries == room;
    assert!(read.routed.iter().all(exact), "{read:?}");
    // A charge that counts the units of every block and the records of 1,027 blocks alone, each payload byte at 17
    // bytes, is too low.
    let short = BLOCKS * IO_UNIT + 1_027 * 3_980 * 17;
    assert!(read.peak > short, "{read:?} above {short}");
}
