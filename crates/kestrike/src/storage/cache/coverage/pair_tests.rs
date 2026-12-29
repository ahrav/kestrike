//! Under two-choice placement the pages of a coverage fill together, a key lies on one page of its pair, and a
//! covered pair stays covered when a page of its pair saturates.

use std::collections::BTreeSet;
use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::pair::{emptier, excluded, lies_on, pages_of};
use super::tests::interval;
use super::{ENTRY_LEN, Entry, Limits, decode_entries, merged, page_len, page_of};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

fn key(rng: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for word in key.as_chunks_mut::<8>().0 {
        *word = rng.next_u64().to_le_bytes();
    }
    key
}

/// A seeded key whose pair among `count` pages is `pair`.
fn key_with(rng: &mut SplitMix64, count: NonZeroU16, pair: [u16; 2]) -> [u8; 32] {
    loop {
        let key = key(rng);
        if pages_of(&key, count) == pair {
            return key;
        }
    }
}

/// A shard's pages under two-choice placement. A key that a page of its pair holds is written to that page, any
/// other key to the [`emptier`] page of its pair, each through [`merged`], and a key with a saturated page in its
/// pair is written nowhere.
struct Pages {
    count: NonZeroU16,
    limits: Limits,
    values: Vec<CoveragePage>,
}

impl Pages {
    /// `count` pages that each take `room` entries.
    fn new(count: NonZeroU16, room: usize) -> Self {
        Self {
            count,
            limits: Limits {
                intervals: 4,
                page_bytes: page_len(room),
            },
            values: vec![CoveragePage::default(); usize::from(count.get())],
        }
    }

    fn entries(&self) -> Vec<usize> {
        (self.values.iter())
            .map(|value| value.entries.len() / ENTRY_LEN)
            .collect()
    }

    fn saturated(&self) -> Vec<bool> {
        self.values.iter().map(|value| value.saturated).collect()
    }

    fn held(&self, page: u16) -> Vec<Entry> {
        decode_entries(&self.values[usize::from(page)].entries).unwrap()
    }

    /// The page that the write of `entry` put a value over, with whether that value is saturated; `None` where a
    /// saturated page of the key's pair already excludes the key.
    fn cover(&mut self, entry: Entry) -> Option<(u16, bool)> {
        let pair = pages_of(&entry.0, self.count);
        if excluded(pair, &self.saturated()) {
            return None;
        }
        let holds = |&page: &u16| self.held(page).iter().any(|(key, _)| *key == entry.0);
        let page =
            (pair.iter().copied().find(holds)).unwrap_or_else(|| emptier(pair, &self.entries()));
        let value = &mut self.values[usize::from(page)];
        *value = merged(value, entry, self.limits).unwrap();
        Some((page, value.saturated))
    }

    fn covers(&self, key: &[u8; 32], version: u64) -> bool {
        let pair = pages_of(key, self.count);
        let within = |(of, run): &Entry| of == key && run.contains(CacheVersion(version));
        excluded(pair, &self.saturated())
            || pair.iter().any(|&page| self.held(page).iter().any(within))
    }
}

#[test]
fn the_first_page_of_a_pair_is_page_of_and_the_second_is_another_page() {
    let mut rng = SplitMix64::new(0x0A1);
    for count in [1, 2, 3, 85, 430, 2_400, u16::MAX].map(pages) {
        for _ in 0..4_096 {
            let key = key(&mut rng);
            let [first, second] = pages_of(&key, count);
            assert_eq!(first, page_of(&key, count));
            assert!(second < count.get());
            assert_eq!(first == second, count.get() == 1, "{count} pages");
            assert!(lies_on(&key, first, count) && lies_on(&key, second, count));
        }
    }
}

/// The pairs of three keys, worked outside this crate from the rule's text: the first page is the key's first eight
/// bytes as a little-endian number mod `B`, and the second lies `1 + floor(mix * (B - 1) / 2^64)` pages past it,
/// where `mix` folds the key's four little-endian words through SplitMix64's output function from 0.
#[test]
fn pages_of_gives_the_pairs_of_an_independent_computation() {
    let count: [u8; 32] = std::array::from_fn(|at| at as u8);
    let vectors = [
        ([0; 32], 2, [0, 1]),
        ([0; 32], 2_400, [0, 312]),
        ([0; 32], u16::MAX, [0, 8_497]),
        (count, 2, [0, 1]),
        (count, 2_400, [928, 2_069]),
        (count, u16::MAX, [4_108, 35_276]),
        ([0xFF; 32], 2, [1, 0]),
        ([0xFF; 32], 2_400, [1_215, 281]),
        ([0xFF; 32], u16::MAX, [0, 40_038]),
    ];
    for (key, count, pair) in vectors {
        assert_eq!(pages_of(&key, pages(count)), pair, "{count} pages");
    }
}

/// 24,000 keys with one head share a first page, and their second pages are the 239 others at a mean of 100.4 keys
/// and a standard deviation of 10 a page, so six deviations hold each count between 40 and 161. A second page
/// taken from the key's head alone would put every key on one page.
#[test]
fn keys_that_share_their_first_eight_bytes_spread_over_the_other_pages() {
    let count = pages(240);
    let mut rng = SplitMix64::new(0x0A2);
    let mut seconds = [0usize; 240];
    for _ in 0..24_000 {
        let mut key = key(&mut rng);
        key[..8].copy_from_slice(&7u64.to_le_bytes());
        let [first, second] = pages_of(&key, count);
        assert_eq!(first, 7);
        seconds[usize::from(second)] += 1;
    }
    for (page, &keys) in seconds.iter().enumerate() {
        if page == 7 {
            assert_eq!(keys, 0);
        } else {
            assert!(
                (40..=161).contains(&keys),
                "page {page} is the second page of {keys} keys"
            );
        }
    }
}

/// On 256 pages of 64 entries the fullest page leads the mean by `log2(ln 256) + O(1)` entries under two choices,
/// 2.5 and a constant, so no page is full before nine tenths of the room, a mean of 57.6 entries, are used. Under
/// one choice the lead at that mean is about `sqrt(2 * 57.6 * ln 256)`, 25 entries: a rule that always takes the
/// first page of the pair fills a page at about seven tenths of the room.
#[test]
fn two_choices_use_nine_tenths_of_the_room_before_a_page_is_full() {
    let (count, room) = (pages(256), 64);
    for seed in 1..=4 {
        let mut rng = SplitMix64::new(seed);
        let mut shard = Pages::new(count, room);
        let mut placed = 0;
        loop {
            let key = key(&mut rng);
            let (page, saturated) = shard.cover((key, interval(1, 1))).unwrap();
            assert!(lies_on(&key, page, count));
            if saturated {
                break;
            }
            placed += 1;
        }
        let total = usize::from(count.get()) * room;
        assert!(
            placed * 10 >= total * 9,
            "seed {seed}: the first page was full at {placed} of {total} entries"
        );
    }
}

/// Page 0 saturates under a key of the pair `[0, 1]` while it holds a key whose first page is 2. That key's
/// interval left with the page's entries, so the saturated second page of its pair excludes it; a rule that reads
/// the first page's flag alone would admit the version its INVALIDATE covered.
#[test]
fn a_saturated_second_page_excludes_the_key_it_held() {
    let count = pages(4);
    let mut rng = SplitMix64::new(0x0A3);
    let mut shard = Pages::new(count, 2);
    let ahead = key_with(&mut rng, count, [2, 3]);
    let moved = key_with(&mut rng, count, [2, 0]);
    let apart = key_with(&mut rng, count, [3, 2]);
    assert_eq!(shard.cover((ahead, interval(5, 9))), Some((2, false)));
    // Page 2 holds one entry and page 0 none, so the key takes its second page.
    assert_eq!(shard.cover((moved, interval(5, 9))), Some((0, false)));
    let filling: [[u8; 32]; 4] = std::array::from_fn(|_| key_with(&mut rng, count, [0, 1]));
    let written: Vec<_> = (filling.iter())
        .map(|&key| shard.cover((key, interval(5, 9))))
        .collect();
    assert_eq!(
        written,
        [
            Some((1, false)),
            Some((0, false)),
            Some((1, false)),
            Some((0, true))
        ]
    );
    for key in filling.iter().chain([&moved]) {
        for version in [0, 5, 7, u64::MAX] {
            assert!(shard.covers(key, version), "version {version}");
        }
    }
    assert!(shard.covers(&ahead, 7) && !shard.covers(&ahead, 10));
    assert!(!shard.covers(&apart, 7));
    assert_eq!(shard.cover((moved, interval(20, 21))), None);
}

/// Over 400 writes of 96 keys on 8 pages of 8 entries, every version an INVALIDATE covered stays covered, through
/// each merge, hull and saturation, and no key lies on two pages. The versions are kept beside the pages as the
/// writes name them.
#[test]
fn a_covered_pair_stays_covered_and_a_key_lies_on_one_page() {
    let count = pages(8);
    for seed in 1..=4 {
        let mut rng = SplitMix64::new(seed);
        let keys: Vec<[u8; 32]> = (0..96).map(|_| key(&mut rng)).collect();
        let mut shard = Pages::new(count, 8);
        let mut covered = BTreeSet::new();
        for step in 0..400 {
            let key = keys[rng.below(96) as usize];
            let low = rng.below(16);
            let high = low + rng.below(3);
            shard.cover((key, interval(low, high)));
            covered.extend((low..=high).map(|version| (key, version)));
            for (key, version) in &covered {
                assert!(
                    shard.covers(key, *version),
                    "seed {seed}, step {step}, version {version}"
                );
            }
            for key in &keys {
                let on = (0..count.get())
                    .filter(|&page| shard.held(page).iter().any(|(of, _)| of == key))
                    .collect::<Vec<_>>();
                assert!(on.len() <= 1 && on.iter().all(|&page| lies_on(key, page, count)));
            }
        }
        assert!(
            shard.saturated().contains(&true),
            "seed {seed} saturated no page"
        );
    }
}
