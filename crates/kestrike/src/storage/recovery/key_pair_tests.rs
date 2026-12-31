//! A checkpoint whose unit 0 states an index key pair routes its entries under that pair.

use super::capture::CaptureEntry;
use super::checkpoint::{
    Checkpoint, Cut, OWN_PAIR, SlotLoad, UNIT_LEN, Units, Work, encode, encode_counted, run,
};
use super::checkpoint_tests::{Fed, SESSION, canonical, checkpoint, entries, limits, routing};
use super::delta::Record;
use crate::index::{KeyHasher, KeyPair, LANES, reduce};
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;

pub(crate) fn writer() -> KeyPair {
    KeyPair::new(0x0051_a7ed_0000_0001, 0x0ddb_a110_0000_0002)
}

const BOTH: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

/// `keyed` records `pair` in unit 0.
pub(crate) fn keyed(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    pair: KeyPair,
) -> Units {
    let (mut cut, budget) = (Cut::new(), EngineBudget::unlimited());
    for entry in entries {
        cut.push(entry, &budget).expect("an unlimited budget");
    }
    cut.key(pair);
    let members = (&cut, cut.counted());
    encode_counted(
        (Crc32c::detect(), write),
        checkpoint,
        members,
        u32::MAX,
        &mut Vec::new(),
    )
    .expect("an encodable cut")
}

fn print(hasher: &KeyHasher, key: &[u8; 32]) -> u64 {
    let mut words = [0; LANES];
    hasher.fingerprints(std::slice::from_ref(key), &mut words);
    words[0]
}

/// `routed_by` checks each stored fingerprint and shard against `hasher`.
pub(crate) fn routed_by(load: &SlotLoad, hasher: &KeyHasher) -> Vec<CaptureEntry> {
    let destinations = load.shards.len();
    let mut held = Vec::new();
    for (destination, chunks) in load.shards.iter().enumerate() {
        for (entry, stored) in chunks.iter().flat_map(|chunk| chunk.captured()) {
            let expected = print(hasher, &entry.key);
            assert_eq!(stored, expected, "the fingerprint of {:?}", entry.key);
            assert_eq!(
                reduce(expected, destinations),
                destination,
                "the destination of {:?}",
                entry.key
            );
            held.push(entry);
        }
    }
    canonical(held)
}

pub(crate) fn hasher_of(pair: KeyPair) -> KeyHasher {
    KeyHasher::keyed(pair)
}

fn landed(write: BlockWrite, units: &Units, order: impl Iterator<Item = usize>) -> SlotLoad {
    let named = units.len() as u32;
    let mut fed = Fed::reading_under(write, units.len(), (limits(), named), 4, (SESSION, 5));
    for at in order {
        fed.land(at, &units[at][..]);
    }
    fed.finish()
}

#[test]
fn the_two_pairs_of_these_cases_route_some_key_to_different_destinations() {
    let (own, writer) = (routing(4).0, hasher_of(writer()));
    let moved = entries(100)
        .iter()
        .filter(|entry| reduce(print(&own, &entry.key), 4) != reduce(print(&writer, &entry.key), 4))
        .count();
    assert!(moved > 0, "premise: the pairs agree on every destination");
}

#[test]
fn a_slot_whose_unit_0_states_a_key_pair_routes_every_entry_under_that_pair() {
    for write in BOTH {
        let entries = entries(100);
        let units = keyed(write, checkpoint(5), &entries, writer());
        let load = landed(write, &units, 0..units.len());
        assert_eq!(load.pair, Some(writer()), "{write:?}");
        assert_eq!(load.verdict, Ok(()), "{write:?}");
        assert_eq!(
            routed_by(&load, &hasher_of(writer())),
            canonical(entries),
            "{write:?}"
        );
    }
}

#[test]
fn a_slot_whose_unit_0_states_no_key_pair_routes_under_the_reader_s_hasher() {
    let entries = entries(100);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    assert!(
        units[0][UNIT_LEN - 512..].iter().all(|&byte| byte == 0),
        "premise: unit 0 ends in zeros"
    );
    let load = landed(BlockWrite::Atomic, &units, 0..units.len());
    assert_eq!(load.pair, None);
    assert_eq!(routed_by(&load, &routing(4).0), canonical(entries));
}

#[test]
fn a_window_that_lands_ahead_of_unit_0_waits_and_routes_under_the_stated_pair() {
    let entries = entries(100);
    let units = keyed(BlockWrite::Atomic, checkpoint(5), &entries, writer());
    let forward = landed(BlockWrite::Atomic, &units, 0..units.len());
    let reverse = landed(BlockWrite::Atomic, &units, (0..units.len()).rev());
    assert_eq!(
        (forward.pair, reverse.pair),
        (Some(writer()), Some(writer()))
    );
    assert_eq!((forward.verdict, reverse.verdict), (Ok(()), Ok(())));
    let stated = routed_by(&reverse, &hasher_of(writer()));
    assert_eq!(stated, canonical(entries));
    assert_eq!(stated, routed_by(&forward, &hasher_of(writer())));
}

#[test]
fn a_replay_that_ran_ahead_of_unit_0_routes_its_live_entries_under_the_stated_pair() {
    let entries = entries(100);
    let fresh: Vec<CaptureEntry> = (500..520)
        .map(|slot| {
            let start = 64 * slot as u64;
            let mut made = super::capture_tests::entry(slot, 4, start);
            made.session = SESSION;
            made.extents = vec![ExtentLocator::new(start, 1).unwrap().bits()];
            made
        })
        .collect();
    let records: Vec<Record> = fresh.iter().cloned().map(Record::Insert).collect();
    let units = keyed(BlockWrite::Atomic, checkpoint(5), &entries, writer());
    let mut fed = Fed::with_suffix(units.len(), &records, limits());
    let mut jobs = 0;
    while let Some(job) = fed.decode.work() {
        let replays = matches!(job, Work::Replay(_) | Work::Lists(_));
        assert!(replays, "the suffix's live entries wait for unit 0");
        fed.decode.landed(run(job));
        jobs += 1;
    }
    assert_eq!(jobs, 3, "the fold and the two halves of its settle");
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let load = fed.finish();
    assert_eq!((load.pair, load.verdict), (Some(writer()), Ok(())));
    let all = canonical(entries.into_iter().chain(fresh).collect());
    assert_eq!(routed_by(&load, &hasher_of(writer())), all);
}

#[test]
fn control_a_decode_that_reads_past_the_stated_pair_routes_under_the_reader_s_hasher() {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            OWN_PAIR.set(false);
        }
    }
    let entries = entries(100);
    let units = keyed(BlockWrite::Atomic, checkpoint(5), &entries, writer());
    let _cleared = Cleared;
    OWN_PAIR.set(true);
    let load = landed(BlockWrite::Atomic, &units, 0..units.len());
    let violation = "a decode routed the entries of a checkpoint that states a pair under the reader's own hasher";
    assert_eq!(load.pair, None, "{violation}");
    assert_eq!(
        routed_by(&load, &routing(4).0),
        canonical(entries),
        "{violation}"
    );
}
