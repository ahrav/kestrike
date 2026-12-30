use super::replayed::Replayed;
use crate::failover::records::{
    Ancestry, FIRST_SLOT_UNIT, Layout, NamedCheckpoint, ShardRecord, Suffix,
};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{Block, Cause, Record, room, seal};
use crate::storage::recovery::delta_tests::{
    SESSION, block, packed_as, packed_at, packed_sectored, packed_sectored_from, remove, shard,
    wide,
};
use crate::storage::{DeviceRange, IO_UNIT};

type Unit = Box<[u8; IO_UNIT]>;
type Row<'u> = (&'static str, u64, Vec<Suffix>, Vec<(u64, &'u Unit)>, u64);

/// The blocks of the journal's region.
const REGION: u64 = 4;
/// Three checkpoint slots of two units stand ahead of the journal's region.
const LAYOUT: Layout = Layout {
    units: FIRST_SLOT_UNIT + 6 + REGION,
    slots: 3,
    slot_units: 2,
    entries: 41,
};
/// A session behind [`SESSION`] in its generation.
const LATER: u64 = SESSION + 2;

pub(super) fn suffix(session: u64, start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session,
        start,
        certified,
        end,
    }
}

/// The record that a load from `cut` over `suffixes` took.
pub(super) fn loaded(cut: u64, suffixes: &[Suffix]) -> ShardRecord {
    ShardRecord {
        shard: shard(),
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session: SESSION,
            capture: 1,
            units: 1,
        }),
        cut,
        ancestry: Ancestry::new(suffixes).unwrap(),
        ..crate::storage::store_tests::record()
    }
}

/// The device's range of the journal's block `lsn`.
pub(super) fn at(lsn: u64) -> DeviceRange {
    let unit = FIRST_SLOT_UNIT + 6 + lsn % REGION;
    DeviceRange::new(unit * IO_UNIT as u64, IO_UNIT as u32).unwrap()
}

pub(super) fn begun() -> Replayed {
    let replayed = Replayed::default();
    replayed.begun(&LAYOUT);
    replayed
}

/// The count over the suffixes of `record`, in blocks of the atomic encoding.
pub(super) fn counted(replayed: &Replayed, record: &ShardRecord) -> Option<u64> {
    replayed.counted((record, &LAYOUT), (Crc32c::detect(), BlockWrite::Atomic))
}

/// The block `lsn` of `session` with two fills.
pub(super) fn two_fills(session: u64, lsn: u64) -> Unit {
    let fills = [0, 1].map(|slot| Record::Insert(wide(slot, 8 * slot as u64, 1)));
    let first = Block {
        session,
        ..block(lsn)
    };
    packed_as(first, &fills).remove(0)
}

/// The block `lsn` of `session` with one removal, whose sequence number continues a block of two fills.
pub(super) fn removal(session: u64, lsn: u64) -> Unit {
    let first = Block {
        session,
        ..block(lsn)
    };
    let removal = remove(&wide(0, 0, 1), Cause::Invalidate);
    packed_at(first, [(2, &removal)]).remove(0)
}

fn zeros() -> Unit {
    Box::new([0; IO_UNIT])
}

/// The block `lsn` of `session` with a fill, a removal whose cause byte names no cause, and a second fill. The
/// block's header and its three parts are whole, and the removal's body is no record.
fn fill_no_record_fill(session: u64, lsn: u64) -> Unit {
    let first = Block {
        session,
        ..block(lsn)
    };
    let gone = remove(&wide(2, 16, 1), Cause::Invalidate);
    let [fill, again] = [0, 1].map(|slot| Record::Insert(wide(slot, 8 * slot as u64, 1)));
    let unit = packed_as(first, &[fill, gone.clone(), again]).remove(0);
    let (_, body) = gone.body().unwrap();
    let mut payload = unit[IO_UNIT - room()..].to_vec();
    let found = payload.windows(body.len()).position(|bytes| bytes == body);
    let cause = found.expect("the removal's body") + body.len() - 1;
    payload[cause] = u8::MAX;
    seal(Crc32c::detect(), first, &payload)
}

/// The two kinds of block below hold two records and one, and the expected counts are their sums over the blocks that
/// a replay from the cut reads ahead of each suffix's first hole. Each block is read twice, as a recovery that confirms
/// its tail reads one. A row that names a block twice reads zeros at it and then the block, so the count holds the
/// later read's bytes.
///
/// The count opens each block in the one encoding it is given, the attach's. A whole block of the other encoding,
/// whose record continues the sequence, ends its suffix as a hole does: a count that tried both encodings on each
/// block would hold its record.
#[test]
fn the_count_holds_each_whole_record_behind_the_cut_and_ahead_of_its_suffix_s_first_hole() {
    let one = |session, start, certified, end| vec![suffix(session, start, certified, end)];
    let spanning = packed_as(block(0), &[Record::Insert(wide(0, 0, 600))]);
    let [head, rest] = <[Unit; 2]>::try_from(spanning).unwrap();
    let sealed = packed_sectored(0, &[Record::Insert(wide(0, 0, 1))]).remove(0);
    let own = |lsn| (two_fills(SESSION, lsn), removal(SESSION, lsn + 1));
    let ((fills, gone), (_, behind), (zero, next)) =
        (own(0), own(1), (zeros(), two_fills(LATER, 2)));
    let (wrapped, wrapped_gone) = own(5);
    let closed = [suffix(SESSION, 0, 1, 2), suffix(LATER, 2, 2, 3)];
    let no_record = fill_no_record_fill(SESSION, 0);
    let third = Record::Insert(wide(2, 16, 1));
    let sealed_behind = packed_sectored_from(1, 2, std::slice::from_ref(&third)).remove(0);
    let atomic_behind = packed_at(block(1), [(1, &third)]).remove(0);
    let rows: [Row<'_>; 12] = [
        (
            "two blocks",
            0,
            one(SESSION, 0, 2, 2),
            vec![(0, &fills), (1, &gone)],
            3,
        ),
        (
            "a cut inside",
            1,
            one(SESSION, 0, 2, 2),
            vec![(1, &gone)],
            1,
        ),
        (
            "a hole ahead of a whole block",
            0,
            one(SESSION, 0, 0, 3),
            vec![(0, &fills), (1, &zero), (2, &behind)],
            2,
        ),
        (
            "a suffix that another session's closed at its certified end",
            0,
            closed.to_vec(),
            vec![(0, &fills), (1, &gone), (2, &next)],
            4,
        ),
        (
            "a suffix past the region's first lap",
            5,
            one(SESSION, 5, 7, 7),
            vec![(5, &wrapped), (6, &wrapped_gone)],
            3,
        ),
        (
            "a record of two blocks",
            0,
            one(SESSION, 0, 2, 2),
            vec![(0, &head), (1, &rest)],
            1,
        ),
        (
            "its first block alone",
            0,
            one(SESSION, 0, 0, 2),
            vec![(0, &head), (1, &zero)],
            0,
        ),
        (
            "a sealed block",
            0,
            one(SESSION, 0, 1, 1),
            vec![(0, &sealed)],
            1,
        ),
        (
            "a block that a later read returned whole",
            0,
            one(SESSION, 0, 2, 2),
            vec![(0, &zero), (0, &fills), (1, &gone)],
            3,
        ),
        (
            "a body that is no record, between two fills",
            0,
            one(SESSION, 0, 1, 1),
            vec![(0, &no_record)],
            1,
        ),
        (
            "a sealed block behind an atomic one",
            0,
            one(SESSION, 0, 2, 2),
            vec![(0, &fills), (1, &sealed_behind)],
            2,
        ),
        (
            "an atomic block behind a sealed one",
            0,
            one(SESSION, 0, 2, 2),
            vec![(0, &sealed), (1, &atomic_behind)],
            1,
        ),
    ];
    for (name, cut, suffixes, blocks, expected) in rows {
        let record = loaded(cut, &suffixes);
        let replayed = begun();
        for (lsn, unit) in blocks.iter().chain(&blocks) {
            assert!(replayed.takes(at(*lsn)), "{name}");
            replayed.read(at(*lsn), &unit[..]);
        }
        let write = match name {
            "a sealed block" | "an atomic block behind a sealed one" => BlockWrite::Sealed,
            _ => BlockWrite::Atomic,
        };
        let count = replayed.counted((&record, &LAYOUT), (Crc32c::detect(), write));
        assert_eq!(count, Some(expected), "{name}");
        assert!(!replayed.takes(at(0)), "{name}: the count has ended");
    }
}

/// A count takes the reads of the journal's region alone, from its first block behind the checkpoint slots to its
/// last. It states no figure for a block that no read returned, and none for a load of another layout, whose blocks
/// stand at other addresses.
#[test]
fn a_block_that_no_read_returned_and_a_load_of_another_layout_give_no_count() {
    let record = loaded(0, &[suffix(SESSION, 0, 2, 2)]);
    let replayed = begun();
    let (first, last) = (at(0), at(REGION - 1));
    let slot = DeviceRange::new(first.start() - IO_UNIT as u64, IO_UNIT as u32).unwrap();
    let past = DeviceRange::new(last.end(), IO_UNIT as u32).unwrap();
    let taken = [slot, first, last, past].map(|device| replayed.takes(device));
    assert_eq!(taken, [false, true, true, false]);
    replayed.read(at(0), &two_fills(SESSION, 0)[..]);
    assert_eq!(counted(&replayed, &record), None);

    let moved = Layout { slots: 4, ..LAYOUT };
    let record = loaded(0, &[suffix(SESSION, 0, 1, 1)]);
    for (layout, expected) in [(LAYOUT, Some(2)), (moved, None)] {
        let replayed = begun();
        replayed.read(at(0), &two_fills(SESSION, 0)[..]);
        let count = replayed.counted((&record, &layout), (Crc32c::detect(), BlockWrite::Atomic));
        assert_eq!(count, expected, "{layout:?}");
    }
}
