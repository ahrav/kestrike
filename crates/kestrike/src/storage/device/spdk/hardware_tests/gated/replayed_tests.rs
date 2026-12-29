use super::replayed::Replayed;
use crate::failover::records::{
    Ancestry, FIRST_SLOT_UNIT, Layout, NamedCheckpoint, ShardRecord, Suffix,
};
use crate::storage::recovery::delta::{Block, Cause, Record};
use crate::storage::recovery::delta_tests::{
    SESSION, block, packed_as, packed_at, packed_sectored, remove, shard, wide,
};
use crate::storage::{DeviceRange, IO_UNIT};

type Unit = Box<[u8; IO_UNIT]>;
type Row<'u> = (&'static str, u64, Vec<Suffix>, Vec<(u64, &'u Unit)>, u64);

/// The blocks of the journal's region.
const REGION: u64 = 4;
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
    let unit = FIRST_SLOT_UNIT + lsn % REGION;
    DeviceRange::new(unit * IO_UNIT as u64, IO_UNIT as u32).unwrap()
}

pub(super) fn begun(record: &ShardRecord) -> Replayed {
    let replayed = Replayed::default();
    let layout = Layout {
        units: FIRST_SLOT_UNIT + REGION,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    replayed.begun(record, &layout);
    replayed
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
fn removal(session: u64, lsn: u64) -> Unit {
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

/// The two kinds of block below hold two records and one, and the expected counts are their sums over the blocks that
/// a replay from the cut reads ahead of each suffix's first hole. Each block is read twice, as a recovery that confirms
/// its tail reads one.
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
    let rows: [Row<'_>; 8] = [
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
    ];
    for (name, cut, suffixes, blocks, expected) in rows {
        let record = loaded(cut, &suffixes);
        let replayed = begun(&record);
        for (lsn, unit) in blocks.iter().chain(&blocks) {
            assert!(replayed.takes(at(*lsn)), "{name}");
            replayed.read(at(*lsn), &unit[..]);
        }
        assert_eq!(replayed.counted(&record), Some(expected), "{name}");
        assert!(!replayed.takes(at(0)), "{name}: the count has ended");
    }
}

/// A count states no figure for a block that no read returned, takes no read ahead of the journal's region or past
/// it, and is begun by no restart whose record names no checkpoint, so the survey of a cold open is copied nowhere.
#[test]
fn a_block_that_no_read_returned_and_a_record_with_no_checkpoint_give_no_count() {
    let record = loaded(0, &[suffix(SESSION, 0, 2, 2)]);
    let replayed = begun(&record);
    let (first, last) = (at(0), at(REGION - 1));
    let ahead = DeviceRange::new(first.start() - IO_UNIT as u64, IO_UNIT as u32).unwrap();
    let past = DeviceRange::new(last.end(), IO_UNIT as u32).unwrap();
    let taken = [ahead, first, last, past].map(|device| replayed.takes(device));
    assert_eq!(taken, [false, true, true, false]);
    replayed.read(at(0), &two_fills(SESSION, 0)[..]);
    assert_eq!(replayed.counted(&record), None);

    let unnamed = ShardRecord {
        checkpoint: None,
        ..loaded(0, &[])
    };
    let replayed = begun(&unnamed);
    assert!((0..REGION).all(|lsn| !replayed.takes(at(lsn))));
    assert_eq!(replayed.counted(&unnamed), None);
}
