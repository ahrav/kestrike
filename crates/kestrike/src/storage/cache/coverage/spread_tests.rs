//! A spread coverage gives a key the two pages of `pages_of`: a key that holds no interval takes the emptier of
//! them and keeps it, a page saturates only where a key finds both of its pages full, and a saturated page then
//! excludes every key that has it among its two.

use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU16, NonZeroU32};

use super::super::super::seeded::SplitMix64;
use super::super::super::store::sim::Shared;
use super::super::super::store_tests::{client, page, record};
use super::{
    Coverage, Entry, Fencing, Interval, Limits, Progress, Withdraw, decode_entries, entry_in,
    page_len, page_of, pages_of, second_at,
};
use crate::failover::records::ShardRecord;
use crate::storage::{CacheVersion, session_at};

const FOUR: NonZeroU16 = NonZeroU16::new(4).unwrap();

fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

/// Key `n` of those whose two pages among `pages` are `first` and `second`.
fn key_on(pages: NonZeroU16, first: u16, second: u16, n: u64) -> [u8; 32] {
    let count = u64::from(pages.get());
    let step = (u64::from(second) + count - u64::from(first)) % count;
    let mut key = [n as u8; 32];
    key[..8].copy_from_slice(&(u64::from(first) + count * n).to_le_bytes());
    key[8..16].copy_from_slice(&(step - 1 + (count - 1) * n).to_le_bytes());
    assert_eq!(pages_of(&key, pages), [first, second], "key {n}");
    key
}

fn random_key(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for word in key.as_chunks_mut::<8>().0 {
        *word = rng.next_u64().to_le_bytes();
    }
    key
}

/// The second page comes from the key's second eight bytes and is never the first where the shard has two pages or
/// more. The vector is worked by hand: a head of 10 among 4 pages is page 2, a second word of 7 steps `1 + 7 % 3`
/// pages on, to page 0. An implementation that takes the second page from the head, or that lets it equal the
/// first, fails here.
#[test]
fn a_key_s_two_pages_are_its_page_and_another_that_its_second_eight_bytes_choose() {
    let mut key = [0xAB; 32];
    key[..8].copy_from_slice(&10u64.to_le_bytes());
    key[8..16].copy_from_slice(&7u64.to_le_bytes());
    assert_eq!(pages_of(&key, FOUR), [2, 0]);
    assert_eq!(pages_of(&key, NonZeroU16::new(1).unwrap()), [0, 0]);
    assert_eq!(pages_of(&key, NonZeroU16::new(2).unwrap()), [0, 1]);
    key[8..16].copy_from_slice(&8u64.to_le_bytes());
    assert_eq!(pages_of(&key, FOUR), [2, 1], "the second word alone moved");
    key[16..].fill(0);
    assert_eq!(pages_of(&key, FOUR), [2, 1], "bytes past 16 choose nothing");

    let mut rng = SplitMix64::new(0x1128_0001);
    for pages in [2, 3, 64, 2400, u16::MAX] {
        let pages = NonZeroU16::new(pages).unwrap();
        let mut seconds = BTreeSet::new();
        for _ in 0..4096 {
            let key = random_key(&mut rng);
            let [first, second] = pages_of(&key, pages);
            assert_eq!(first, page_of(&key, pages));
            assert!(second < pages.get() && second != first, "{pages} {key:?}");
            seconds.insert(
                (u32::from(second) + u32::from(pages.get()) - u32::from(first))
                    % u32::from(pages.get()),
            );
        }
        let steps = usize::from(pages.get() - 1).min(64);
        assert!(
            seconds.len() >= steps.min(3),
            "{pages}: {} steps",
            seconds.len()
        );
    }
}

fn shard() -> ShardRecord {
    ShardRecord {
        pages: FOUR,
        page_cap: NonZeroU32::new(page_len(2) as u32).unwrap(),
        ..record()
    }
}

fn keys_on(store: &Shared, at: u16) -> BTreeSet<[u8; 32]> {
    let entries = decode_entries(&page(store, at).entries).expect("a stored page decodes");
    entries.into_iter().map(|(key, _)| key).collect()
}

fn fenced(
    client: &mut crate::storage::store::Client<Shared, crate::storage::store::sim::MemLog>,
    attempts: u32,
) -> Fencing {
    let mut fencing = Fencing::new(&shard(), &session_at(3, attempts), 4)
        .unwrap()
        .spread();
    for at in 0..FOUR.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done), "page {at}");
    }
    fencing
}

/// Four keys share the pages 0 and 1 of a shard whose pages take two entries. Under one page a key the third of
/// them saturates page 0; spread, each new key takes the emptier page, the store holds two on each, no page
/// saturates and a fifth key of the same pages is still admitted. A successor carries the four, and a tenure that
/// reads the pages under one page a key refuses page 1, which holds keys of page 0.
#[test]
fn a_spread_fencing_writes_a_new_key_to_its_emptier_page_and_a_successor_carries_it() {
    let store = Shared::new();
    let mut client = client(&store);
    client.create_shard(shard()).unwrap();
    let mut fencing = fenced(&mut client, 0);
    let keys: Vec<[u8; 32]> = (1..=5).map(|n| key_on(FOUR, 0, 1, n)).collect();
    let mut cover = |fencing: &mut Fencing, key: &[u8; 32], low, high, at| {
        let entry = (*key, interval(low, high));
        assert_eq!(fencing.hold(entry), at, "the page the key's interval takes");
        assert_eq!(
            fencing.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
        assert!(keys_on(&store, at).contains(key), "page {at} holds the key");
        assert!(fencing.acknowledged_blocks(entry), "page {at}");
    };
    for (key, at) in keys.iter().zip([0, 1, 0]) {
        cover(&mut fencing, key, 5, 9, at);
    }
    // A later interval of a key stands with the key's first: page 0 for the first key, though page 1 is emptier.
    cover(&mut fencing, &keys[0], 10, 12, 0);
    cover(&mut fencing, &keys[3], 5, 9, 1);
    assert_eq!(keys_on(&store, 0), BTreeSet::from([keys[0], keys[2]]));
    assert_eq!(keys_on(&store, 1), BTreeSet::from([keys[1], keys[3]]));
    assert!((0..4).all(|at| !page(&store, at).saturated));
    assert!(
        fencing.admits(&keys[4], CacheVersion(7)),
        "the pages are full, none saturated"
    );
    assert!(!fencing.known_saturated(&keys[4]));

    let successor = fenced(&mut client, 1);
    for key in &keys[..4] {
        assert!(!successor.admits(key, CacheVersion(7)), "carried forward");
        assert!(successor.admits(key, CacheVersion(15)));
    }
    assert!(!successor.admits(&keys[0], CacheVersion(11)));
    assert!(successor.admits(&keys[4], CacheVersion(7)));

    let mut single = Fencing::new(&shard(), &session_at(3, 2), 4).unwrap();
    assert_eq!(single.fence(&mut client, 0), Ok(Progress::Done));
    assert_eq!(
        single.fence(&mut client, 1),
        Err(Withdraw::Malformed { page: 1 }),
        "a key of page 0 on page 1 is no page of a one-page shard"
    );
}

/// A key that finds both of its pages full saturates one of them, its first here, and the saturated page then
/// refuses every version of each key that has it as its first page or as its second, the keys whose entries stood
/// on it among them; a key of two other pages is still admitted. A successor reads the same.
#[test]
fn a_key_with_both_pages_full_saturates_one_and_the_page_refuses_each_key_that_names_it() {
    let store = Shared::new();
    let mut client = client(&store);
    client.create_shard(shard()).unwrap();
    let mut fencing = fenced(&mut client, 0);
    let keys: Vec<[u8; 32]> = (1..=5).map(|n| key_on(FOUR, 0, 1, n)).collect();
    for key in &keys {
        let entry = (*key, interval(5, 9));
        assert_eq!(
            fencing.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
    }
    let stored = page(&store, 0);
    assert!(stored.saturated && stored.entries.is_empty(), "{stored:?}");
    assert_eq!(keys_on(&store, 1), BTreeSet::from([keys[1], keys[3]]));
    let (first_here, second_here) = (key_on(FOUR, 0, 3, 9), key_on(FOUR, 2, 0, 9));
    let elsewhere = key_on(FOUR, 2, 3, 9);
    for fencing in [&fencing, &fenced(&mut client, 1)] {
        for key in keys.iter().chain([&first_here, &second_here]) {
            assert!(fencing.known_saturated(key));
            for version in [0, 7, 10, u64::MAX] {
                assert!(!fencing.admits(key, CacheVersion(version)), "{version}");
            }
        }
        assert!(!fencing.known_saturated(&elsewhere));
        assert!(fencing.admits(&elsewhere, CacheVersion(7)));
    }
}

/// The intervals that stand on each page of `coverage`, counted from its slots and their second-page bits.
fn standing(coverage: &Coverage) -> Vec<usize> {
    let mut on_page = vec![0; usize::from(coverage.pages.get())];
    let table = (coverage.full_slots()).map(|at| {
        (
            entry_in(&coverage.slots[at]),
            second_at(&coverage.control, at),
        )
    });
    let old = (coverage.old.full_slots()).map(|at| {
        (
            entry_in(&coverage.old.slots[at]),
            second_at(&coverage.old.control, at),
        )
    });
    for ((key, _), second) in table.chain(old) {
        let page = usize::from(pages_of(&key, coverage.pages)[usize::from(second)]);
        if !coverage.saturated[page] {
            on_page[page] += 1;
        }
    }
    on_page
}

/// Over random keys of one to three intervals each, with hulls past two intervals and pages small enough to
/// saturate: every version an insert covered stays covered, each key's intervals stand on one page, and the
/// per-page counts that decide a saturation equal the intervals that stand on the page, across the table's growth
/// and its moves. A table that lost a slot's second-page bit in a move, or that chose a held key's page again,
/// fails the count.
#[test]
fn a_spread_coverage_keeps_each_key_on_one_page_and_counts_what_stands_on_each() {
    let mut rng = SplitMix64::new(0x1128_0002);
    for case in 0..48 {
        let pages = NonZeroU16::new([2, 3, 8, 64][case % 4]).unwrap();
        let limits = Limits {
            intervals: 2,
            page_bytes: page_len([4, 12, 40][case % 3]),
        };
        let mut coverage = Coverage::new(pages, limits);
        coverage.spread = true;
        let room = usize::from(pages.get()) * (limits.page_bytes - page_len(0)) / 48;
        let keys: Vec<[u8; 32]> = (0..room).map(|_| random_key(&mut rng)).collect();
        let mut covered: Vec<(usize, u64)> = Vec::new();
        let mut homes = BTreeMap::new();
        for round in 0..3 * room {
            let at = rng.below(keys.len() as u64) as usize;
            let low = 10 * rng.below(6);
            let entry = (keys[at], interval(low, low + rng.below(3)));
            let blocked = coverage.page_saturated(&keys[at]);
            let page = coverage.add(entry.0, entry.1);
            assert!(pages_of(&keys[at], pages).contains(&page), "case {case}");
            if !blocked && !coverage.saturated[usize::from(page)] {
                assert_eq!(
                    *homes.entry(at).or_insert(page),
                    page,
                    "case {case} round {round}"
                );
            }
            covered.extend((entry.1.low().0..=entry.1.high().0).map(|version| (at, version)));
            if room < 64 || round % 8 == 0 {
                assert_eq!(
                    standing(&coverage),
                    coverage.on_page,
                    "case {case} round {round}"
                );
            }
        }
        assert_eq!(standing(&coverage), coverage.on_page, "case {case}");
        for (at, version) in covered {
            assert!(
                coverage.covers(&keys[at], CacheVersion(version)),
                "case {case}"
            );
        }
        assert_eq!(
            coverage.full,
            coverage.on_page.iter().sum::<usize>(),
            "case {case}"
        );
    }
}

/// The entries that `coverage` took of `keys`, one interval each, ahead of its first saturation, over its room.
fn share_at_first_saturation(mut coverage: Coverage, keys: &[[u8; 32]], room: usize) -> f64 {
    for (taken, key) in keys.iter().enumerate() {
        coverage.add(*key, interval(1, 1));
        if coverage.saturated_pages != 0 {
            return taken as f64 / room as f64;
        }
    }
    panic!("{} keys saturate no page of a room of {room}", keys.len());
}

/// Evenly spread keys of one interval each fill 64 pages of 85 entries. With one page a key the fullest of `B`
/// pages leads a mean of `m` entries by about `sqrt(2 m ln B)`, 27 of the 85 here, so the first page saturates
/// well under the room. Spread, the emptier of two pages leads by about `ln ln B / ln 2`, 2 entries, whatever the
/// mean (Azar, Broder, Karlin and Upfal, *Balanced Allocations*, 1994; Berenbrink, Czumaj, Steger and Voecking,
/// *Balanced Allocations: The Heavily Loaded Case*, 2000), and a key saturates a page only where both of its pages
/// are full, so the first saturation stands near the room. An implementation that takes a key's first page
/// whatever the pages hold fails the first bound.
#[test]
fn the_first_saturation_of_a_spread_coverage_stands_near_its_room() {
    let pages = NonZeroU16::new(64).unwrap();
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(85),
    };
    let room = 64 * 85;
    let mut rng = SplitMix64::new(0x1128_0003);
    let mut single_shares = Vec::new();
    for count in 0..24 {
        let keys: Vec<[u8; 32]> = (0..room + 1).map(|_| random_key(&mut rng)).collect();
        let single = share_at_first_saturation(Coverage::new(pages, limits), &keys, room);
        let mut spread = Coverage::new(pages, limits);
        spread.spread = true;
        let spread = share_at_first_saturation(spread, &keys, room);
        assert!(spread >= 0.95, "count {count}: {spread} of the room");
        assert!(single < spread, "count {count}: {single} against {spread}");
        single_shares.push(single);
    }
    single_shares.sort_by(f64::total_cmp);
    let median = single_shares[single_shares.len() / 2];
    assert!(median <= 0.85, "one page a key: a median of {median}");
}
