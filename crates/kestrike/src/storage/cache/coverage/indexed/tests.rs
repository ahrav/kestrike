//! A lookup through the pages' indexes answers what the tenure's table answers for the same known values, and holds
//! no second copy of an entry.

use std::collections::HashMap;
use std::num::{NonZeroU16, NonZeroU32};
use std::sync::Arc;

use super::super::tests::{interval, key_among};
use super::super::{
    ENTRY_LEN, Entry, Fencing, KeyHash, Progress, encode_entries, page_len, page_of,
};
use super::Indexed;
use crate::failover::records::{CoveragePage, ShardRecord};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::{client, record, seed_shard};
use crate::storage::{CacheVersion, session_at};

const SEEDS: [u64; 5] = [
    0x243F_6A88_85A3_08D3,
    0x1319_8A2E_0370_7344,
    0xA409_3822_299F_31D0,
    0x082E_FA98_EC4E_6C89,
    0x4528_21E6_38D0_1377,
];

/// The intervals of one key a page keeps in these cases.
const INTERVALS: usize = 4;

fn shaped(pages: u16) -> ShardRecord {
    ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(1 << 18).unwrap(),
        ..record()
    }
}

/// A store whose shard `record` holds `held[p]` as page `p`'s entries, in order, and whose pages `saturated` read
/// saturated with no entry. The store takes a value of the record's page cap.
fn stored(record: &ShardRecord, held: &[Vec<Entry>], saturated: &[u16]) -> Shared {
    let store = Shared::new();
    let cap = record.page_cap.get() as usize;
    let limit = store.0.borrow().limit.max(cap);
    store.0.borrow_mut().limit = limit;
    seed_shard(&store, *record);
    let mut writer = client(&store);
    for (page, entries) in (0..).zip(held) {
        let key = Key::Page(record.shard, page);
        let read = writer.read::<CoveragePage>(key).unwrap();
        let next = match saturated.contains(&page) {
            true => CoveragePage {
                saturated: true,
                ..read.value().clone()
            },
            false => CoveragePage {
                entries: encode_entries(entries),
                ..read.value().clone()
            },
        };
        writer.replace(&read, next).unwrap();
    }
    store
}

/// A tenure that fenced every page of `record` in `store`, hashing under [`SEEDS`], with the client it fenced
/// through.
fn fenced(
    store: &Shared,
    record: &ShardRecord,
    intervals: usize,
) -> (Client<Shared, MemLog>, Fencing) {
    let mut client = client(store);
    let mut fencing = Fencing::new(record, &session_at(3, 0), intervals).unwrap();
    Arc::make_mut(&mut fencing.coverage).seeds = SEEDS;
    for _ in 0..4 {
        if fencing.fence_all(&mut client) == Ok(Progress::Done) {
            return (client, fencing);
        }
    }
    panic!("the fence did not complete");
}

/// Asserts that `indexed` and the table of `fencing` give one answer for `version` of `key`, and returns it as
/// `(covers, excludes)`.
fn answered(indexed: &Indexed, fencing: &Fencing, key: &[u8; 32], version: u64) -> (bool, bool) {
    let table = fencing.coverage().expect("a complete fencing");
    let version = CacheVersion(version);
    let answer = (indexed.covers(key, version), indexed.excludes(key, version));
    let by_table = (table.covers(key, version), table.excludes(key, version));
    assert_eq!(answer, by_table, "{key:?} at {version:?}");
    answer
}

/// One to [`INTERVALS`] intervals of a new key on `page`, from version 2 on, each at least two versions past the
/// one before it.
fn apart(rng: &mut SplitMix64, pages: NonZeroU16, page: u16) -> Vec<Entry> {
    let key = key_among(rng, pages, page);
    let mut low = 2 + rng.below(1 << 20);
    (0..1 + rng.below(INTERVALS as u64))
        .map(|_| {
            let high = low + rng.below(3);
            let entry = (key, interval(low, high));
            low = high + 2 + rng.below(5);
            entry
        })
        .collect()
}

/// Behind a fence the table holds the blocked sets of the known values and nothing else. A held chunk blocks its own
/// interval and neither version beside it, version 0 is excluded by a held key alone, a key that shares all but
/// its last byte with a held key answers for its own chunk, a saturated page blocks every key on it, and each
/// answer is the table's.
#[test]
fn behind_a_fence_a_lookup_through_the_indexes_answers_what_the_table_answers() {
    let mut rng = SplitMix64::new(0x001D_E7ED);
    for (pages, most) in [(1_u16, 40_u64), (4, 300), (64, 24)] {
        let record = shaped(pages);
        let mut held: Vec<Vec<Entry>> = Vec::new();
        for page in 0..pages {
            let mut entries = Vec::new();
            for _ in 0..rng.below(most + 1) {
                let runs = apart(&mut rng, record.pages, page);
                if rng.below(4) == 0 {
                    let (mut twin, last) = runs[runs.len() - 1];
                    twin[31] ^= 0x80;
                    let beside = last.high().0 + 1;
                    entries.push((twin, interval(beside, beside)));
                }
                entries.extend(runs);
            }
            // A key's chunks stand apart in the page's value.
            for at in (1..entries.len()).rev() {
                entries.swap(at, rng.below(at as u64 + 1) as usize);
            }
            held.push(entries);
        }
        let saturated: Vec<u16> = (pages - 1..pages).filter(|&page| page > 0).collect();
        let store = stored(&record, &held, &saturated);
        let (_, fencing) = fenced(&store, &record, INTERVALS);
        let indexed = Indexed::of(&fencing).expect("a complete fencing");
        for (page, entries) in (0..).zip(&held) {
            let whole = saturated.contains(&page);
            for &(key, run) in entries {
                assert_eq!(page_of(&key, record.pages), page);
                let (low, high) = (run.low().0, run.high().0);
                for inside in [low, high] {
                    assert_eq!(answered(&indexed, &fencing, &key, inside), (true, true));
                }
                for beside in [low - 1, high + 1] {
                    assert_eq!(answered(&indexed, &fencing, &key, beside), (whole, whole));
                }
                assert_eq!(answered(&indexed, &fencing, &key, 0), (whole, true));
                let mut other = key;
                other[31] ^= 0x01;
                for version in [low, 0] {
                    assert_eq!(
                        answered(&indexed, &fencing, &other, version),
                        (whole, whole)
                    );
                }
            }
            let absent = key_among(&mut rng, record.pages, page);
            let version = 1 + rng.below(1 << 20);
            assert_eq!(
                answered(&indexed, &fencing, &absent, version),
                (whole, whole)
            );
        }
    }
}

/// Two keys of one page whose hashes share a first group and a control byte are candidates of one probe. While
/// the page holds one of them the other answers as an absent key does, and where it holds both each answers for
/// its own chunk.
#[test]
fn two_keys_that_share_a_group_and_a_control_byte_never_answer_for_each_other() {
    let mut rng = SplitMix64::new(0x001D_E7EE);
    let record = shaped(1);
    let mut seen = HashMap::new();
    // The index of a value of one chunk or of two has two groups.
    let (held, twin) = std::iter::repeat_with(|| key_among(&mut rng, record.pages, 0))
        .find_map(|key| {
            let hash = KeyHash::of(&SEEDS, &key);
            let probed = (hash.group(2), hash.byte());
            seen.insert(probed, key).map(|earlier| (earlier, key))
        })
        .expect("two keys of one group and control byte");
    assert_ne!(held, twin);

    let store = stored(&record, &[vec![(held, interval(5, 9))]], &[]);
    let (_, alone) = fenced(&store, &record, INTERVALS);
    let indexed = Indexed::of(&alone).expect("a complete fencing");
    assert_eq!(answered(&indexed, &alone, &held, 7), (true, true));
    assert_eq!(answered(&indexed, &alone, &twin, 7), (false, false));
    assert_eq!(answered(&indexed, &alone, &twin, 0), (false, false));

    let entries = vec![(held, interval(5, 9)), (twin, interval(20, 20))];
    let store = stored(&record, &[entries], &[]);
    let (_, both) = fenced(&store, &record, INTERVALS);
    let indexed = Indexed::of(&both).expect("a complete fencing");
    assert_eq!(answered(&indexed, &both, &held, 7), (true, true));
    assert_eq!(answered(&indexed, &both, &held, 20), (false, false));
    assert_eq!(answered(&indexed, &both, &twin, 20), (true, true));
    assert_eq!(answered(&indexed, &both, &twin, 7), (false, false));
}

/// A key whose 20 chunks pass the eight slots of one group stands in three groups of its probe. A lookup reads
/// each of them: every one of the 20 intervals blocks its two versions and not the one behind them, and another
/// key of the page answers for its own chunk.
#[test]
fn a_key_whose_chunks_pass_one_group_is_answered_from_every_group_of_its_probe() {
    let mut rng = SplitMix64::new(0x001D_E7EF);
    let record = shaped(1);
    let many = key_among(&mut rng, record.pages, 0);
    let other = key_among(&mut rng, record.pages, 0);
    let mut entries: Vec<Entry> = (1..=20)
        .map(|at| (many, interval(3 * at, 3 * at + 1)))
        .collect();
    entries.insert(7, (other, interval(4, 4)));
    let store = stored(&record, &[entries], &[]);
    let (_, fencing) = fenced(&store, &record, 20);
    let indexed = Indexed::of(&fencing).expect("a complete fencing");
    for at in 1..=20 {
        assert_eq!(answered(&indexed, &fencing, &many, 3 * at), (true, true));
        assert_eq!(
            answered(&indexed, &fencing, &many, 3 * at + 1),
            (true, true)
        );
        assert_eq!(
            answered(&indexed, &fencing, &many, 3 * at + 2),
            (false, false)
        );
    }
    assert_eq!(answered(&indexed, &fencing, &many, 0), (false, true));
    assert_eq!(answered(&indexed, &fencing, &other, 4), (true, true));
    assert_eq!(answered(&indexed, &fencing, &other, 3), (false, false));
}

/// A value of more than 65,536 chunks holds positions past 16 bits. The chunk at position 65,536 answers for its
/// own key, which a position cut to 16 bits would look for at position 0, and the chunks at positions 0 and
/// 65,535 answer for theirs.
#[test]
fn a_value_of_more_than_65_536_chunks_is_indexed_by_wider_positions() {
    let mut rng = SplitMix64::new(0x001D_E7F2);
    let chunks = (1 << 16) + 1;
    let record = ShardRecord {
        page_cap: NonZeroU32::new(u32::try_from(page_len(chunks)).unwrap()).unwrap(),
        ..shaped(1)
    };
    let entries: Vec<Entry> = (0..chunks as u64)
        .map(|at| {
            (
                key_among(&mut rng, record.pages, 0),
                interval(2 + at, 2 + at),
            )
        })
        .collect();
    let store = stored(&record, std::slice::from_ref(&entries), &[]);
    let (_, fencing) = fenced(&store, &record, INTERVALS);
    let indexed = Indexed::of(&fencing).expect("a complete fencing");
    for at in [0, 1, (1 << 16) - 1, 1 << 16] {
        let (key, run) = entries[at];
        assert_eq!(
            answered(&indexed, &fencing, &key, run.low().0),
            (true, true),
            "position {at}"
        );
        assert_eq!(
            answered(&indexed, &fencing, &key, run.low().0 + 1),
            (false, false),
            "position {at}"
        );
    }
}

/// An [`Indexed`] shares each page's known value with its fencing, so it copies no entry, and beside a value of
/// seven chunks or more it holds at most 7 bytes of index for each chunk.
#[test]
fn an_indexed_shares_each_known_value_and_adds_at_most_7_bytes_of_index_an_entry() {
    let mut rng = SplitMix64::new(0x001D_E7F0);
    let record = shaped(16);
    let held: Vec<Vec<Entry>> = (0..16_u16)
        .map(|page| {
            (0..7 + 67 * u64::from(page))
                .flat_map(|_| apart(&mut rng, record.pages, page))
                .collect()
        })
        .collect();
    let store = stored(&record, &held, &[]);
    let (_, fencing) = fenced(&store, &record, INTERVALS);
    let indexed = Indexed::of(&fencing).expect("a complete fencing");
    assert_eq!(indexed.held.len(), held.len());
    let mut all = 0;
    for (page, (read, index)) in indexed.held.iter().enumerate() {
        let known = fencing.known[page].as_ref().expect("a fenced page");
        assert!(Arc::ptr_eq(read, known), "page {page}");
        let chunks = read.value().entries.len() / ENTRY_LEN;
        assert_eq!(chunks, held[page].len(), "page {page}");
        let bytes = index.heap_bytes();
        assert!(
            bytes <= 7 * chunks,
            "page {page}: {bytes} bytes for {chunks} chunks"
        );
        all += bytes;
    }
    assert_eq!(indexed.index_bytes(), all);
}

/// A tenure's own coverage writes replace its known values: a write joins intervals that touch, puts a hull in the
/// place of a key's intervals past the interval bound, and writes a page saturated at its cap. With every write
/// acknowledged, the known values block what the table blocks, and the indexes answer it.
#[test]
fn a_lookup_follows_the_known_values_that_acknowledged_writes_leave() {
    let mut rng = SplitMix64::new(0x001D_E7F1);
    let record = ShardRecord {
        page_cap: NonZeroU32::new(u32::try_from(page_len(24)).unwrap()).unwrap(),
        ..shaped(4)
    };
    let store = stored(&record, &[], &[]);
    let (mut client, mut fencing) = fenced(&store, &record, 2);
    // Pages 0 and 1 draw from 6 keys, at most 12 chunks under the bound of 2; pages 2 and 3 draw from 20.
    let pool: Vec<Vec<[u8; 32]>> = (0..4_u16)
        .map(|page| {
            let keys = if page < 2 { 6 } else { 20 };
            (0..keys)
                .map(|_| key_among(&mut rng, record.pages, page))
                .collect()
        })
        .collect();
    for _ in 0..160 {
        let keys = &pool[rng.below(4) as usize];
        let entries: Vec<Entry> = (0..1 + rng.below(3))
            .map(|_| {
                let low = 1 + rng.below(40);
                let key = keys[rng.below(keys.len() as u64) as usize];
                (key, interval(low, low + rng.below(3)))
            })
            .collect();
        assert_eq!(
            fencing.cover_page(&mut client, &entries),
            Ok(Progress::Done)
        );
    }
    let saturated = |page: u16| {
        fencing
            .known(page)
            .is_some_and(|read| read.value().saturated)
    };
    assert!(
        !saturated(0) && !saturated(1) && (saturated(2) || saturated(3)),
        "premise: the writes saturated a page of 20 keys and no page of 6"
    );
    let indexed = Indexed::of(&fencing).expect("a complete fencing");
    let mut blocked = 0;
    for key in pool[..2].iter().flatten() {
        for version in 0..48 {
            blocked += usize::from(answered(&indexed, &fencing, key, version).0);
        }
    }
    assert!(
        (1..12 * 47).contains(&blocked),
        "premise: the unsaturated pages block some versions of their keys and not all: {blocked}"
    );
    for key in pool[2..].iter().flatten() {
        for version in 0..48 {
            answered(&indexed, &fencing, key, version);
        }
    }
}
