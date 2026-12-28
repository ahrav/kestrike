//! `Placement::Two`: an entry stands on either of its key's two pages, a key new to both takes the page with fewer
//! entries, and a page saturates only when it and the other page of one of its keys are full. The blocked set of
//! the pages stays a superset of every acknowledged entry across tenures, and a tenure under `Placement::One`
//! refuses a page that holds an entry on its key's second page.
//!
//! The shares that `no_page_fills_far_ahead_of_the_others` holds come from a Monte Carlo of the page rule that
//! shares no code with this crate: over 300,000 runs on 64 pages of 32 entries, with keys of one entry each, the
//! first page was full at 0.36 to 0.84 of the room under one page a key, and at 0.91 to 0.99 under the lighter of
//! two.

use std::collections::HashMap;
use std::num::{NonZeroU16, NonZeroU32};

use super::super::super::store::Client;
use super::super::super::store::sim::{MemLog, Shared};
use super::super::super::store_tests::{PAGES, client, page, record, seeded};
use super::{
    Coverage, Entry, Fencing, Interval, Limits, Placement, Progress, SECOND, Withdraw,
    decode_entries, entry_in, page_len, page_of, pages_of,
};
use crate::failover::records::ShardRecord;
use crate::storage::{CacheVersion, Session, session_at};

/// SplitMix64 (Steele, Lea and Flood, 2014), so each case draws the same keys on every run.
struct Words(u64);

impl Words {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn key(&mut self) -> [u8; 32] {
        let mut key = [0; 32];
        for word in key.as_chunks_mut::<8>().0 {
            *word = self.next().to_le_bytes();
        }
        key
    }
}

fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

fn coverage(pages: u16, entries: usize, placement: Placement) -> Coverage {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(entries),
    };
    Coverage {
        placement,
        ..Coverage::new(NonZeroU16::new(pages).unwrap(), limits)
    }
}

/// The entries the table holds for each page, counted from its slots: a full slot's entry stands on the second page
/// of its key when its control byte holds `SECOND`. Slots of a saturated page are left out, as `on_page` leaves
/// them out.
fn counted(coverage: &Coverage) -> Vec<usize> {
    let mut on_page = vec![0; coverage.on_page.len()];
    let tables = [
        (&coverage.control, &coverage.slots),
        (&coverage.old.control, &coverage.old.slots),
    ];
    for (control, slots) in tables {
        for (at, slot) in slots.iter().enumerate() {
            let byte = (control[at / 8] >> ((at % 8) * 8)) as u8;
            // A full slot's control byte has its high bit set.
            if byte & 0x80 == 0 {
                continue;
            }
            let pages = pages_of(&entry_in(slot).0, coverage.pages);
            let page = usize::from(pages[usize::from(byte & SECOND != 0)]);
            on_page[page] += usize::from(!coverage.saturated[page]);
        }
    }
    on_page
}

#[test]
fn a_key_s_second_page_is_another_page_that_its_second_word_chooses() {
    let pages = NonZeroU16::new(4).unwrap();
    let mut key = [0; 32];
    // The first word is 5, so the first page is 5 mod 4 = 1. The second word is 7, so the step is
    // 1 + 7 mod 3 = 2 and the second page is (1 + 2) mod 4 = 3.
    key[..8].copy_from_slice(&5u64.to_le_bytes());
    key[8..16].copy_from_slice(&7u64.to_le_bytes());
    assert_eq!(pages_of(&key, pages), [1, 3]);
    // A second word of 5 steps by 1 + 5 mod 3 = 3, to page 0.
    key[8..16].copy_from_slice(&5u64.to_le_bytes());
    assert_eq!(pages_of(&key, pages), [1, 0]);
    let mut words = Words(1);
    for _ in 0..4096 {
        let key = words.key();
        for pages in [2, 3, 7, 430, 2400, u16::MAX] {
            let pages = NonZeroU16::new(pages).unwrap();
            let [first, second] = pages_of(&key, pages);
            assert_eq!(first, page_of(&key, pages));
            assert!(
                second < pages.get() && second != first,
                "{pages}: {first} {second}"
            );
        }
        assert_eq!(pages_of(&key, NonZeroU16::MIN), [0, 0]);
    }
}

/// The share of the room of `pages` pages of `entries` entries that keys of one entry each fill before the first
/// page saturates.
fn first_full(pages: u16, entries: usize, placement: Placement, words: &mut Words) -> f64 {
    let mut coverage = coverage(pages, entries, placement);
    let mut placed = 0;
    loop {
        coverage.insert((words.key(), interval(5, 9)));
        if coverage.saturated_pages != 0 {
            return f64::from(placed) / (f64::from(pages) * entries as f64);
        }
        placed += 1;
    }
}

#[test]
fn no_page_fills_far_ahead_of_the_others() {
    for seed in 1..=8 {
        let one = first_full(64, 32, Placement::One, &mut Words(seed));
        let two = first_full(64, 32, Placement::Two, &mut Words(seed));
        assert!(
            one < 0.85,
            "seed {seed}: one page a key filled {one} of the room"
        );
        assert!(
            two > 0.90,
            "seed {seed}: the lighter of two pages filled {two} of the room"
        );
    }
}

#[test]
fn every_added_interval_stays_covered_and_each_page_counts_its_own_entries() {
    for seed in 1..=64 {
        let mut words = Words(seed);
        let (pages, room) = (8, 12);
        let mut coverage = coverage(pages, room, Placement::Two);
        let keys: Vec<[u8; 32]> = (0..48).map(|_| words.key()).collect();
        let mut added: HashMap<[u8; 32], Vec<Interval>> = HashMap::new();
        for step in 0..160 {
            let key = keys[(words.next() % 48) as usize];
            // Three bands of versions a key, and the intervals of one band share a version, so a page holds at
            // most three intervals of a key: under the bound of four, past which a hull would cover versions
            // that no added interval holds.
            let low = 20 * (words.next() % 3) + words.next() % 5;
            let add = interval(low, low + 4 + words.next() % 4);
            let page = coverage.add(key, add);
            assert!(
                pages_of(&key, coverage.pages).contains(&page),
                "seed {seed} step {step}"
            );
            added.entry(key).or_default().push(add);
            assert_eq!(
                counted(&coverage),
                coverage.on_page,
                "seed {seed} step {step}"
            );
            assert_eq!(coverage.full, coverage.on_page.iter().sum::<usize>());
            assert!(coverage.on_page.iter().all(|&held| held <= room));
        }
        for (key, intervals) in &added {
            for version in 0..70 {
                let version = CacheVersion(version);
                let held = intervals.iter().any(|held| held.contains(version));
                let saturated = pages_of(key, coverage.pages)
                    .iter()
                    .any(|&page| coverage.saturated[usize::from(page)]);
                assert_eq!(
                    coverage.covers(key, version),
                    held || saturated,
                    "seed {seed}: version {version:?} of a key with intervals {intervals:?}"
                );
            }
        }
    }
}

/// A key of four pages whose pages are `first` and `second`.
fn key(first: u16, second: u16, n: u8) -> [u8; 32] {
    let pages = NonZeroU16::new(4).unwrap();
    let mut key = [n; 32];
    key[..8].copy_from_slice(&(u64::from(first) + 4 * u64::from(n)).to_le_bytes());
    let step = u64::from((second + 4 - first) % 4);
    key[8..16].copy_from_slice(&(step - 1 + 3 * u64::from(n)).to_le_bytes());
    assert_eq!(pages_of(&key, pages), [first, second]);
    key
}

fn entry(first: u16, second: u16, n: u8) -> Entry {
    (key(first, second, n), interval(5, 9))
}

/// A fencing of four pages of two entries each.
fn unfenced(session: &Session) -> Fencing {
    let two_entries = ShardRecord {
        page_cap: NonZeroU32::new(page_len(2) as u32).unwrap(),
        ..record()
    };
    Fencing::new(&two_entries, session, 4).unwrap()
}

fn fenced(client: &mut Client<Shared, MemLog>, session: &Session) -> Fencing {
    let mut fencing = unfenced(session).placed(Placement::Two);
    assert_eq!(fencing.fence_all(client), Ok(Progress::Done));
    fencing
}

fn keys_on(store: &Shared, at: u16) -> Vec<[u8; 32]> {
    let entries = decode_entries(&page(store, at).entries).unwrap();
    entries.into_iter().map(|(key, _)| key).collect()
}

#[test]
fn a_page_saturates_only_when_both_pages_of_a_key_are_full_and_a_later_tenure_keeps_every_entry() {
    PAGES.with(|pages| pages.set(4));
    let store = seeded();
    let mut client = client(&store);
    let mut fencing = fenced(&mut client, &session_at(3, 0));
    // Each key's pages are 1 and 2, and a page takes two entries. The first key finds both pages empty and takes
    // its first page; the second finds page 2 lighter; the third finds one entry on each and takes its first
    // page; the fourth finds page 2 lighter. Under one page a key the third entry would saturate page 1.
    let entries: Vec<Entry> = (1..=4).map(|n| entry(1, 2, n)).collect();
    for (entry, on) in entries.iter().zip([1, 2, 1, 2]) {
        assert_eq!(fencing.hold(*entry), on);
        assert_eq!(
            fencing.cover_page(&mut client, &[*entry]),
            Ok(Progress::Done)
        );
        assert!(fencing.acknowledged_blocks(*entry));
    }
    assert_eq!(keys_on(&store, 1), [entries[0].0, entries[2].0]);
    assert_eq!(keys_on(&store, 2), [entries[1].0, entries[3].0]);
    assert!((0..4).all(|at| !page(&store, at).saturated));
    let covers_all = |fencing: &Fencing| {
        entries.iter().all(|(key, _)| {
            !fencing.admits(key, CacheVersion(5))
                && !fencing.admits(key, CacheVersion(9))
                && fencing.admits(key, CacheVersion(10))
        })
    };
    assert!(covers_all(&fencing));

    // A later tenure under the same placement adopts each entry from the page it stands on, and holds a repeat
    // of an entry on that page with no change.
    let mut later = fenced(&mut client, &session_at(3, 1));
    assert!(covers_all(&later));
    assert_eq!(later.coverage(), fencing.coverage());
    for (entry, on) in entries.iter().zip([1, 2, 1, 2]) {
        assert_eq!(later.hold(*entry), on);
    }
    assert_eq!(later.coverage(), fencing.coverage());

    // A tenure that places one page a key reads page 2 as holding keys of another page, and adopts none of it.
    let mut one = unfenced(&session_at(3, 2));
    assert_eq!(
        one.fence_all(&mut client),
        Err(Withdraw::Malformed { page: 2 })
    );
    assert!(one.coverage().is_none());

    // The fifth key finds both of its pages full, and its first page saturates. From then on the tenure refuses
    // every version of each key that has page 1 as either page, the entries of page 2 among them.
    let mut fencing = fenced(&mut client, &session_at(3, 3));
    let fifth = entry(1, 2, 5);
    assert_eq!(fencing.hold(fifth), 1);
    assert_eq!(
        fencing.cover_page(&mut client, &[fifth]),
        Ok(Progress::Done)
    );
    assert!(page(&store, 1).saturated && !page(&store, 2).saturated);
    for key in [fifth.0, entries[1].0, key(1, 3, 6), key(0, 1, 7)] {
        assert!(fencing.known_saturated(&key));
        assert!(
            [0, 5, 10, u64::MAX]
                .iter()
                .all(|&version| !fencing.admits(&key, CacheVersion(version)))
        );
    }
    assert!(!fencing.known_saturated(&key(0, 3, 8)));
    assert!(fencing.admits(&key(0, 3, 8), CacheVersion(7)));
}
