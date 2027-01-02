//! Peak replay memory includes the retained suffix reads and the replay's own allocations. These cases hold that
//! peak within [`Bound::bytes`](crate::storage::recovery::held::Bound::bytes) of the suffix's blocks for
//! each densest block content, a wrapped suffix, a read that fails while others are outstanding, and the second
//! issue of every read behind a tail and of every read of a suffix that holds a withheld entry. Each measurement
//! ends before the first slot window lands, and takes in the job behind it that copies the suffix's entries out of the
//! replay's table into the load.

use super::*;
use crate::instrument::{live_bytes, peak_bytes};
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::recovery::checkpoint::{Done, Work};
use crate::storage::recovery::delta::{Cause, identity_of};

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
            Self::Inserts | Self::Removes | Self::Past | Self::Lapped => 1,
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
    /// The bytes that stand once `peak` is read, with the most that the copy of the suffix's entries adds.
    copied: usize,
    charge: usize,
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
    let mut folding = true;
    let (mut most, mut ahead) = (0, 0);
    let live = live_bytes();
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
            if !folding {
                rereads += 1;
                assert!(reader.completed(range, image(range)).job().is_none());
                continue;
            }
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
            while let Some(job) = reader.decode().work() {
                let lists = match job {
                    Work::Replay(_) => false,
                    Work::Lists(_) => true,
                    other => panic!("{what}: {other:?} ahead of the slot"),
                };
                let before = peak_bytes();
                crate::instrument::reset_peak();
                let done = run(job);
                folding &= matches!(done, Done::Folded(_) | Done::Lists(_));
                // The rest job can run when the lists job reaches its peak, so `ahead` counts the difference between the
                // lists job's peak and final values.
                let peak = peak_bytes();
                most = most.max(before.wrapping_sub(live));
                most = most.max(peak.wrapping_sub(live) + ahead);
                if lists {
                    ahead = peak.wrapping_sub(live_bytes());
                }
                reader.decode().landed(done);
            }
        }
    }
    while let Some(range) = reader.next_read() {
        if range.start() < delta {
            slots.push(range);
            continue;
        }
        rereads += 1;
        assert!(reader.completed(range, image(range)).job().is_none());
    }
    let peak = most.max(peak_bytes().wrapping_sub(live));
    let (stands, mut copied) = (live_bytes().wrapping_sub(live), 0);
    while !slots.is_empty() {
        for range in slots.drain(..) {
            if let Some(job) = reader.completed(range, image(range)).job() {
                reader.decode().landed(run(job));
            }
        }
        while let Some(job) = reader.decode().work() {
            let copies = matches!(job, Work::Route(_));
            let before = live_bytes();
            crate::instrument::reset_peak();
            let done = run(job);
            if copies {
                copied = stands + peak_bytes().wrapping_sub(before);
            }
            reader.decode().landed(done);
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
        copied,
        charge: replayed_bytes(blocks, 1, &limits),
        raw,
        reads,
        rereads,
        load,
    }
}

fn within(read: &Replayed, per_block: usize) -> bool {
    read.peak <= read.blocks as usize * per_block
}

/// Whether `read`'s peak lies within the charge of its blocks for `kind`'s limit, and the copy of its entries as well.
fn charged(read: &Replayed) -> bool {
    read.peak <= read.charge && read.copied <= read.charge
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
            assert!(charged(&read), "{what}");
        }
    }
}

#[test]
fn inserts_past_the_reader_s_limit_replay_within_the_charge_of_that_limit_and_install_none() {
    let (read, held) = replayed(Kind::Past, 4, Shape::InOrder);
    assert_eq!(held, SLOT);
    assert_eq!((read.load, read.rereads), ((held, 0, true), 0), "{read:?}");
    assert!(charged(&read), "{read:?}");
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
    assert!(charged(&read), "{read:?}");
}

#[test]
fn a_read_that_fails_among_outstanding_reads_leaves_the_replay_within_its_charge() {
    for kind in KINDS {
        let read = replayed(kind, 4, Shape::Failed).0;
        let (_, missed, installable) = read.load;
        assert!(missed > 0 && !installable, "{kind:?}: {read:?}");
        assert!(charged(&read), "{kind:?}: {read:?}");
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
        assert!(charged(&read), "{kind:?}: {read:?}");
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

fn dense(mut blocks: Vec<Box<[u8; UNIT_LEN]>>, limits: LoadLimits, what: &str) -> Replayed {
    let end = blocks.len() as u64;
    blocks.last_mut().unwrap()[UNIT_LEN / 2] ^= 1;
    let (slot_layout, ck, mut bytes) = slot_image(&entries(SLOT), false);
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
        session: DENSE,
        start: 0,
        certified: end - 1,
        end,
    }];
    let read = measured(&(layout, ck, ancestry, bytes), 0, limits, 4, false, what);
    assert_eq!((read.blocks, read.raw), (end, end as usize * IO_UNIT));
    read
}

const DENSE: u64 = (3 << 32) | 2;

fn records_ended(blocks: &[Box<[u8; UNIT_LEN]>]) -> usize {
    const HEADER: usize = 116;
    const PARTS_AT: usize = 10;
    const PART_HEADER: usize = 16;
    let mut ended = 0;
    for block in blocks {
        let (payload, mut at) = (&block[HEADER..], PARTS_AT);
        for _ in 0..payload[8] {
            let word = |from| u16::from_le_bytes([payload[at + from], payload[at + from + 1]]);
            ended += usize::from(word(12) + 1 == word(14));
            at += PART_HEADER + usize::from(word(2));
        }
    }
    ended
}

#[test]
fn short_removals_of_8_216_blocks_replay_within_their_charge_alone_and_with_the_entries_they_bring()
{
    use crate::storage::recovery::delta::Block;
    use crate::storage::recovery::delta_tests::{packed_bodies, short_body};
    const BLOCKS: usize = 8 * 1_027;
    const SAVED: usize = 100;
    let saved = entries(SLOT);
    for (what, brings, a_block) in [("removals", false, 159), ("fills", true, 37)] {
        let count = BLOCKS * a_block;
        let mut limits = load_limits(SLOT);
        limits.slot_count = SLOT + 2 * count + 64;
        (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
        limits.extents = 1;
        let record = |serial: usize| {
            let gone = match saved[..SAVED].get(serial - 1) {
                Some(entry) => entry.clone(),
                None => CaptureEntry {
                    session: DENSE,
                    ..suffix_entry(count + serial, SLOT, 5, 0, &limits)
                },
            };
            let new = brings.then(|| suffix_entry(serial, SLOT, 5, 0, &limits));
            let new = new.as_ref().map(|new| (new, None));
            let body = short_body(&gone, Cause::Evict, DENSE, new);
            (serial as u64 - 1, body)
        };
        let first = Block {
            shard: shard(),
            session: DENSE,
            lsn: 0,
        };
        let blocks = packed_bodies(BlockWrite::Atomic, first, (1..=count).map(record));
        assert!(blocks.len() > 8_000, "{what}: {} blocks", blocks.len());
        let brought = if brings {
            records_ended(&blocks[..blocks.len() - 1])
        } else {
            0
        };
        let read = dense(blocks, limits, what);
        assert_eq!(
            read.load,
            (SLOT - SAVED + brought, 0, true),
            "{what}: {read:?}"
        );
        assert!(charged(&read), "{what}: {read:?}");
    }
}

/// Each record removes by a short name under the part header of the entry that it brings, over one slot for each record and
/// 128 above. Nothing of the log or of the checkpoint holds a removed name, so the replay keeps each one. An entry's two
/// units lie in two blocks of 64, so it sets the filter for three rows, and 349,584 such entries, those of the records
/// that end ahead of the last block, take the filter past 2^25 bits, to 2^26. The dearest moment comes behind the
/// replay's two lists: the load copies each entry while the table still holds it.
#[test]
fn a_log_of_short_replacements_replays_within_its_charge_also_while_the_load_copies_its_entries() {
    use crate::storage::recovery::delta::Block;
    use crate::storage::recovery::delta_tests::{packed_bodies, short_body};
    const RECORDS: usize = 349_600;
    const SPARE: usize = 128;
    let slots = RECORDS + SPARE;
    let mut limits = load_limits(SLOT);
    (limits.slot_count, limits.n_max) = (slots, slots);
    (limits.payload_end, limits.extents) = (64 * (slots as u64 + 2), 1);
    let member = |slot: usize, count: u64| CaptureEntry {
        allocation: (slot as u64) << 32 | count,
        session: DENSE,
        extents: vec![ExtentLocator::new(64 * slot as u64 + 63, 2).unwrap().bits()],
        ..suffix_entry(slot, 0, 5, 0, &limits)
    };
    let record = |at: usize| {
        let (gone, new) = (member(SPARE + at, 3), member(at, 4));
        let body = short_body(&gone, Cause::Evict, DENSE, Some((&new, None)));
        (at as u64, body)
    };
    let first = Block {
        shard: shard(),
        session: DENSE,
        lsn: 0,
    };
    let blocks = packed_bodies(BlockWrite::Atomic, first, (0..RECORDS).map(record));
    let brought = records_ended(&blocks[..blocks.len() - 1]);
    let read = dense(blocks, limits, "short replacements");
    assert_eq!(read.load, (brought, 0, true), "{read:?}");
    assert!(charged(&read), "{read:?}");
    assert!(
        read.copied > read.peak,
        "the copy of the entries is the log's dearest moment: {read:?}"
    );
    let no_entry = LoadLimits {
        slot_count: 0,
        ..limits
    };
    let short = replayed_bytes(read.blocks, 1, &no_entry);
    assert!(
        read.copied > short,
        "{read:?} above {short}, the charge with no entry of the log"
    );
}

#[test]
fn a_dense_suffix_of_8_216_blocks_replays_within_its_charge_and_above_the_records_of_1_027_blocks()
{
    use crate::storage::recovery::delta::{Block, PART_HEADER};
    use crate::storage::recovery::delta_tests::packed_at;
    // 41 one-extent INSERTs of 96 bytes take 3,936 of a block's 3,980 payload bytes.
    const A_BLOCK: usize = 41;
    const BLOCKS: usize = 8 * 1_027;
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
    let mut blocks = Vec::new();
    for (at, sealed) in records.chunks(A_BLOCK).enumerate() {
        let first = Block {
            shard: shard(),
            session: DENSE,
            lsn: at as u64,
        };
        let packed = packed_at(first, ((at * A_BLOCK) as u64..).zip(sealed));
        assert_eq!(packed.len(), 1, "block {at}");
        blocks.extend(packed);
    }
    let end = blocks.len() as u64;
    assert_eq!(end, BLOCKS as u64);
    let read = dense(blocks, limits, "8,216 dense blocks");
    let held = SLOT + (BLOCKS - 1) * A_BLOCK;
    assert_eq!((read.load, read.rereads), ((held, 0, true), 1), "{read:?}");
    let charged = read.charge;
    assert!(read.peak <= charged, "{read:?} within {charged}");
    let short = replayed_bytes(1_027, 1, &limits);
    assert!(read.peak > short, "{read:?} above {short}");
}
