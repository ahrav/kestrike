//! The floor rule of a coverage page. Under it a page whose entries would pass `C_page` drops the entries with the
//! lowest high bounds behind a floor chunk, which blocks the versions up to the highest bound it dropped for every
//! key on the page, where the page would otherwise saturate and block every version. The cases hold the rule to
//! figures worked by hand and to a list of every interval a history covered, kept beside the page.

use std::num::NonZeroU32;

use super::super::super::seeded::SplitMix64;
use super::super::super::store::Client;
use super::super::super::store::sim::{Arm, MemLog, Shared};
use super::super::super::store_tests::{client, page, record, seeded};
use super::tests::{interval, key_among};
use super::{
    Coverage, ENTRY_LEN, Entry, Fencing, Progress, encode_entries, floor_chunk, floor_of, page_len,
    page_of,
};
use crate::failover::records::{CoveragePage, Record, ShardRecord, SuccessorRule};
use crate::storage::{CacheVersion, Session, session_at};

/// A page of four chunks: four entries, or a floor chunk and three.
const ROOM: usize = 4;

fn key(page: u16, n: u8) -> [u8; 32] {
    let pages = record().pages;
    let mut key = [n; 32];
    let head = u64::from(page) + u64::from(pages.get()) * u64::from(n);
    key[..8].copy_from_slice(&head.to_le_bytes());
    key
}

/// The entry of key `n` of page 1 that covers its versions 1 through `n`.
fn entry(n: u8) -> Entry {
    (key(1, n), interval(1, u64::from(n)))
}

fn fencing(session: &Session) -> Fencing {
    let four_chunks = ShardRecord {
        page_cap: NonZeroU32::new(page_len(ROOM) as u32).unwrap(),
        ..record()
    };
    Fencing::new(&four_chunks, session, 4).unwrap()
}

fn under_floors(mut fencing: Fencing) -> Fencing {
    fencing.set_floors();
    fencing
}

fn fenced(client: &mut Client<Shared, MemLog>, mut fencing: Fencing) -> Fencing {
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done), "page {at}");
    }
    fencing
}

fn admits(fencing: &Fencing, key: &[u8; 32], version: u64) -> bool {
    fencing.admits(key, CacheVersion(version))
}

/// Five keys of one page, covered through their versions 1, 2, 3, 4 and 5 under a cap of four chunks. The fifth
/// write leaves a floor chunk and the three entries of the room: the two lowest high bounds go, so the floor is 2.
/// A wrong rule that saturates admits no version of the page, one that drops with no floor admits version 1 of
/// key 1 again, and one that floors at the highest bound refuses version 3 of a key nobody covered.
#[test]
fn a_write_past_the_cap_floors_the_page_at_the_highest_bound_it_drops() {
    let store = seeded();
    let mut client = client(&store);
    let mut tenure = fenced(&mut client, under_floors(fencing(&session_at(3, 0))));
    for n in 1..=4 {
        assert_eq!(
            tenure.cover_page(&mut client, &[entry(n)]),
            Ok(Progress::Done)
        );
    }
    let full = page(&store, 1);
    assert_eq!(
        (floor_of(&full.entries), full.entries.len()),
        (None, ROOM * ENTRY_LEN)
    );
    assert_eq!(
        tenure.cover_page(&mut client, &[entry(5)]),
        Ok(Progress::Done)
    );
    let stored = page(&store, 1);
    assert!(
        !stored.saturated,
        "the page takes a floor and no saturation"
    );
    assert_eq!(floor_of(&stored.entries), Some(2));
    let kept = encode_entries(&[entry(3), entry(4), entry(5)]);
    assert_eq!(stored.entries[ENTRY_LEN..], kept[..]);
    let later = fenced(&mut client, fencing(&session_at(3, 1)));
    for (name, reader) in [("the writing tenure", &tenure), ("a later tenure", &later)] {
        for n in 1..=5 {
            for version in 0..=u64::from(n) {
                assert!(
                    !admits(reader, &key(1, n), version),
                    "{name}: key {n} at {version}"
                );
            }
        }
        assert!(
            admits(reader, &key(1, 3), 4),
            "{name}: above key 3's interval"
        );
        assert!(
            admits(reader, &key(1, 1), 3),
            "{name}: above the floor, key 1 dropped"
        );
        for version in 0..=2 {
            assert!(
                !admits(reader, &key(1, 9), version),
                "{name}: under the floor"
            );
        }
        assert!(
            admits(reader, &key(1, 9), 3),
            "{name}: a key nobody covered"
        );
        assert!(admits(reader, &key(0, 9), 1), "{name}: a key of page 0");
    }
    assert!(
        tenure.acknowledged_blocks(entry(1)),
        "the floor holds a dropped entry"
    );
    assert!(tenure.acknowledged_blocks(entry(5)), "a kept entry");
    assert!(!tenure.acknowledged_blocks((key(1, 9), interval(1, 3))));
}

/// Five keys covered through the last version, on a page of four chunks: a floor below that version would admit
/// the version of the key it dropped, so the fifth write saturates the page, as with the rule off.
#[test]
fn a_page_full_of_intervals_through_the_last_version_saturates() {
    let store = seeded();
    let mut client = client(&store);
    let mut tenure = fenced(&mut client, under_floors(fencing(&session_at(3, 0))));
    for n in 1..=5 {
        let entry = (key(1, n), interval(1, u64::MAX));
        assert_eq!(tenure.cover_page(&mut client, &[entry]), Ok(Progress::Done));
    }
    let stored = page(&store, 1);
    assert!(stored.saturated && stored.entries.is_empty(), "{stored:?}");
    assert!(tenure.known_saturated(&key(1, 9)));
}

fn floored_page(floor: u64, entries: &[Entry]) -> CoveragePage {
    let mut bytes = floor_chunk(floor).to_vec();
    bytes.extend(encode_entries(entries));
    CoveragePage {
        entries: bytes,
        ..CoveragePage::default()
    }
}

/// The successor rule over a page with floor 5 and key 1 covered through version 9: a page succeeds it only where
/// its floor is 5 or more and it still blocks key 1 through 9, by the entry or by a floor of 9 or more.
#[test]
fn a_successor_keeps_the_floor_and_each_entry_above_it() {
    let (one, two) = ((key(1, 1), interval(1, 9)), (key(1, 2), interval(3, 8)));
    let prior = floored_page(5, &[one]);
    let unfloored = CoveragePage {
        entries: encode_entries(&[one]),
        ..CoveragePage::default()
    };
    let refused = Err(SuccessorRule::Blocked);
    assert_eq!(floored_page(4, &[one]).succeeds(&prior), refused, "lower");
    assert_eq!(unfloored.succeeds(&prior), refused, "no floor");
    assert_eq!(floored_page(5, &[]).succeeds(&prior), refused, "key 1");
    assert_eq!(floored_page(8, &[]).succeeds(&prior), refused, "8 under 9");
    assert_eq!(floored_page(9, &[]).succeeds(&prior), Ok(()));
    assert_eq!(floored_page(6, &[one, two]).succeeds(&prior), Ok(()));
    assert_eq!(prior.succeeds(&unfloored), Ok(()), "a first floor");
}

/// The keys of the histories: six of each page, and the key of no byte set, which a floor chunk carries.
fn keys() -> Vec<[u8; 32]> {
    let mut keys: Vec<[u8; 32]> = (0..2)
        .flat_map(|page| (1..=6).map(move |n| key(page, n)))
        .collect();
    keys.push([0; 32]);
    keys
}

/// Histories of invalidations through the store under the floor rule, on pages of 3 to 12 chunks, with writes whose
/// reply is lost, committed or not, and with restarts. The tenure excludes every interval it was handed from the
/// hold on, and a later tenure excludes every interval an earlier one acknowledged, each at version 0 and at both
/// of its ends. The store client refuses a value that breaks the successor rule, and a fence refuses a page past
/// its cap, so both withdraw a tenure that writes one. A rule that drops an entry above its floor, lowers a floor or
/// loses the floor chunk in a later merge fails here.
#[test]
fn an_acknowledged_interval_stays_excluded_through_floors_lost_replies_and_restarts() {
    let mut rng = SplitMix64::new(0x1239_F100);
    let keys = keys();
    let (mut floors, mut lost, mut restarts) = (0, 0, 0);
    for case in 0..64 {
        let shard = ShardRecord {
            page_cap: NonZeroU32::new(page_len(3 + rng.below(10) as usize) as u32).unwrap(),
            ..record()
        };
        let intervals = 1 + rng.below(4) as usize;
        let store = seeded();
        let mut client = client(&store);
        let open = |client: &mut _, epoch| {
            let fencing = Fencing::new(&shard, &session_at(3, epoch), intervals).unwrap();
            fenced(client, under_floors(fencing))
        };
        let mut epoch = 0;
        let mut tenure = open(&mut client, epoch);
        let mut acknowledged: Vec<Entry> = Vec::new();
        let mut pending: [Vec<Entry>; 2] = Default::default();
        for step in 0..120 {
            let at = format!("case {case} step {step}");
            for _ in 0..1 + rng.below(3) {
                let low = rng.below(48);
                let drawn = keys[rng.below(keys.len() as u64) as usize];
                let entry = (drawn, interval(low, low + rng.below(12)));
                tenure.hold(entry);
                pending[usize::from(page_of(&drawn, shard.pages))].push(entry);
            }
            for held in &mut pending {
                if held.is_empty() {
                    continue;
                }
                if rng.below(5) == 0 {
                    lost += 1;
                    let commit = rng.below(2) == 0;
                    store.schedule(Arm::Timeout { commit });
                }
                if tenure.cover_page(&mut client, held).expect(&at) == Progress::Done {
                    acknowledged.append(held);
                }
            }
            for (key, interval) in acknowledged.iter().chain(pending.iter().flatten()) {
                for version in [CacheVersion(0), interval.low(), interval.high()] {
                    assert!(!tenure.admits(key, version), "{at}: {version:?}");
                }
            }
            if rng.below(16) == 0 {
                (epoch, restarts) = (epoch + 1, restarts + 1);
                pending = Default::default();
                tenure = open(&mut client, epoch);
                for (key, interval) in &acknowledged {
                    for version in [CacheVersion(0), interval.low(), interval.high()] {
                        assert!(!tenure.admits(key, version), "{at}: restarted, {version:?}");
                    }
                }
            }
        }
        floors += (0..2)
            .filter(|&at| floor_of(&page(&store, at).entries).is_some())
            .count();
    }
    assert!(
        floors > 64 && lost > 1000 && restarts > 300,
        "{floors} {lost} {restarts}"
    );
}

/// With each write acknowledged and none waiting, the tenure's coverage holds the floors and the entries of the
/// stored pages and nothing else, so it lets go of each entry that a floor blocks: the entries its write dropped and
/// the write's own.
#[test]
fn the_coverage_holds_the_floors_and_the_entries_of_its_pages() {
    let mut rng = SplitMix64::new(0x1239_F101);
    let store = seeded();
    let mut client = client(&store);
    let shard = ShardRecord {
        page_cap: NonZeroU32::new(page_len(9) as u32).unwrap(),
        ..record()
    };
    let fencing = Fencing::new(&shard, &session_at(3, 0), 4).unwrap();
    let mut tenure = fenced(&mut client, under_floors(fencing));
    for step in 0..200 {
        let at = rng.below(2) as u16;
        let batch: Vec<Entry> = (0..1 + rng.below(3))
            .map(|_| {
                (
                    key_among(&mut rng, shard.pages, at),
                    interval(1, 1 + step + rng.below(30)),
                )
            })
            .collect();
        assert_eq!(tenure.cover_page(&mut client, &batch), Ok(Progress::Done));
        let read = Coverage::of_pages(shard.pages, &[page(&store, 0), page(&store, 1)]);
        let held = tenure.partial();
        assert_eq!(held.entries(), read.entries(), "step {step}");
        assert_eq!(held.on_page, read.on_page, "step {step}");
        for at in 0..2 {
            assert_eq!(held.below(at), read.below(at), "step {step} page {at}");
        }
    }
    assert!(tenure.partial().below(0) > 100 && tenure.partial().below(1) > 100);
}
