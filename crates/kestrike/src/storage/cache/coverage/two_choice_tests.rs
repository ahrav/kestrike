//! A coverage of two choices keeps a key's intervals on one of its two pages, the emptier one for a key it holds no
//! interval of, and a saturated page blocks the keys of both choices.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::super::super::store::Client;
use super::super::super::store::sim::{MemLog, Shared};
use super::super::super::store_tests::{PAGE_CAP, PAGES, client, page, record, seeded};
use super::tests::{interval, run_of};
use super::{
    Coverage, Entry, Fencing, Interval, Limits, Progress, Withdraw, decode_entries, encode_entries,
    page_len, pages_of,
};
use crate::failover::records::CoveragePage;
use crate::storage::{CacheVersion, session_at};

const VERSIONS: [u64; 4] = [0, 5, 7, u64::MAX];

/// A store of one shard of 4 pages that take `entries` entries each.
fn shaped(entries: usize) -> Shared {
    PAGES.with(|pages| pages.set(4));
    PAGE_CAP.with(|cap| cap.set(page_len(entries) as u32));
    seeded()
}

/// A key whose two pages among the shard's are `first` and `second`.
fn key(rng: &mut SplitMix64, first: u16, second: u16) -> [u8; 32] {
    let pages = record().pages;
    let mut key = [0; 32];
    for byte in &mut key {
        *byte = rng.next_u64() as u8;
    }
    let count = u64::from(pages.get());
    for (at, page) in [(0, first), (8, second)] {
        let word = (rng.next_u64() >> 1) / count * count + u64::from(page);
        key[at..at + 8].copy_from_slice(&word.to_le_bytes());
    }
    assert_eq!(pages_of(&key, pages), [first, second]);
    key
}

fn unfenced(tenure: u32, choices: u8) -> Fencing {
    Fencing::new(&record(), &session_at(3, tenure), 4)
        .unwrap()
        .choosing(choices)
}

/// A fencing of tenure `tenure` under `choices` pages a key, whose every page is fenced over `store`.
fn fenced(store: &Shared, tenure: u32, choices: u8) -> (Fencing, Client<Shared, MemLog>) {
    let mut client = client(store);
    let mut fencing = unfenced(tenure, choices);
    for at in 0..record().pages.get() {
        assert!(
            (0..8).any(|_| fencing.fence(&mut client, at) == Ok(Progress::Done)),
            "page {at} fences"
        );
    }
    (fencing, client)
}

fn cover(fencing: &mut Fencing, client: &mut Client<Shared, MemLog>, entry: Entry) {
    assert_eq!(fencing.cover_page(client, &[entry]), Ok(Progress::Done));
}

/// The entries that page `at` of `store` holds.
fn stored(store: &Shared, at: u16) -> Vec<Entry> {
    decode_entries(&page(store, at).entries).unwrap()
}

fn refuses_every_version(fencing: &Fencing, key: &[u8; 32]) -> bool {
    VERSIONS
        .iter()
        .all(|&version| !fencing.admits(key, CacheVersion(version)))
}

/// The share of the room of 64 pages of 85 entries that evenly spread keys of one entry each take before the
/// first page saturates.
fn fill(choices: u8, seed: u64) -> f64 {
    let pages = NonZeroU16::new(64).unwrap();
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(85),
    };
    let mut coverage = Coverage::new(pages, limits).choosing(choices);
    let mut rng = SplitMix64::new(seed);
    let mut placed = 0.0;
    loop {
        let mut key = [0; 32];
        for byte in &mut key {
            *byte = rng.next_u64() as u8;
        }
        coverage.insert((key, interval(5, 9)));
        if coverage.saturated_pages != 0 {
            return placed / (64.0 * 85.0);
        }
        placed += 1.0;
    }
}

/// The bounds are those of a count that shares no code with the coverage: 3,000 runs of 64 bins of 85, each draw
/// to its first bin or to the emptier of its two, filled the first bin at 0.59 to 0.88 of the room under one
/// choice and at 0.970 to 0.994 under two. A coverage that reads a key's first page alone, or that takes the
/// fuller of the two, saturates a page under 0.90.
#[test]
fn two_choices_take_most_of_the_room_before_a_page_saturates() {
    for seed in 0..16 {
        let (one, two) = (fill(1, seed), fill(2, seed));
        assert!(one < 0.90, "seed {seed}: one choice held {one}");
        assert!(two > 0.95, "seed {seed}: two choices held {two}");
    }
}

/// A key the coverage holds no interval of takes the emptier of its two pages, the first on a tie; its later
/// intervals join it there, whichever page is the emptier then; and a later tenure reads each key where it
/// stands. A placement by the first page alone puts `second` on page 0, and one that chooses anew for a held key
/// puts its later interval on page 0.
#[test]
fn a_key_keeps_the_emptier_of_its_two_pages_across_tenures() {
    let store = shaped(4);
    let mut rng = SplitMix64::new(0x1069);
    let (first, second) = (key(&mut rng, 0, 1), key(&mut rng, 0, 1));
    let own = key(&mut rng, 1, 1);
    let (mut fencing, mut client) = fenced(&store, 0, 2);
    cover(&mut fencing, &mut client, (first, interval(5, 9)));
    cover(&mut fencing, &mut client, (second, interval(5, 9)));
    cover(&mut fencing, &mut client, (own, interval(5, 9)));
    cover(&mut fencing, &mut client, (second, interval(20, 29)));
    assert_eq!(stored(&store, 0), [(first, interval(5, 9))]);
    let mut on_one = stored(&store, 1);
    on_one.sort_unstable();
    let mut held = [
        (second, interval(5, 9)),
        (second, interval(20, 29)),
        (own, interval(5, 9)),
    ];
    held.sort_unstable();
    assert_eq!(on_one, held);

    let (mut later, _) = fenced(&store, 1, 2);
    for (version, admitted) in [(7, false), (15, true), (25, false), (30, true)] {
        assert_eq!(
            later.admits(&second, CacheVersion(version)),
            admitted,
            "{version}"
        );
    }
    assert!(later.admits(&first, CacheVersion(25)));
    assert_eq!(later.hold((second, interval(40, 49))), 1);
}

/// A tenure of one choice takes no page that holds a key on its second page.
#[test]
fn a_tenure_of_one_choice_refuses_a_page_that_holds_a_key_of_its_second_page() {
    let store = shaped(4);
    let mut rng = SplitMix64::new(0x1069);
    let (mut fencing, mut client) = fenced(&store, 0, 2);
    cover(
        &mut fencing,
        &mut client,
        (key(&mut rng, 0, 1), interval(5, 9)),
    );
    cover(
        &mut fencing,
        &mut client,
        (key(&mut rng, 0, 1), interval(5, 9)),
    );
    assert_eq!(stored(&store, 1).len(), 1);

    let mut one = unfenced(1, 1);
    assert_eq!(one.fence(&mut client, 0), Ok(Progress::Done));
    assert_eq!(
        one.fence(&mut client, 1),
        Err(Withdraw::Malformed { page: 1 })
    );
}

/// The saturation of a page drops its entries, so it blocks every version of each key that has the page as
/// either of its two: `dropped` stood on page 1, its second page, and `never` held no interval. A saturation test
/// that reads a key's first page alone admits version 7 of `dropped`, which an acknowledged INVALIDATE named.
#[test]
fn a_saturated_page_blocks_the_keys_of_both_choices() {
    let store = shaped(2);
    let mut rng = SplitMix64::new(0x1069);
    let (kept, dropped) = (key(&mut rng, 0, 1), key(&mut rng, 0, 1));
    let (never, apart) = (key(&mut rng, 3, 1), key(&mut rng, 0, 2));
    let (mut fencing, mut client) = fenced(&store, 0, 2);
    cover(&mut fencing, &mut client, (kept, interval(5, 9)));
    cover(&mut fencing, &mut client, (dropped, interval(5, 9)));
    assert_eq!(stored(&store, 1), [(dropped, interval(5, 9))]);
    for _ in 0..2 {
        let own = key(&mut rng, 1, 1);
        cover(&mut fencing, &mut client, (own, interval(5, 9)));
    }
    let saturated = page(&store, 1);
    assert!(
        saturated.saturated && saturated.entries.is_empty(),
        "{saturated:?}"
    );

    let (later, _) = fenced(&store, 1, 2);
    for fencing in [&fencing, &later] {
        assert!(refuses_every_version(fencing, &dropped));
        assert!(refuses_every_version(fencing, &never));
        assert!(fencing.known_saturated(&dropped) && fencing.known_saturated(&never));
        assert!(!fencing.admits(&kept, CacheVersion(7)));
        assert!(fencing.admits(&apart, CacheVersion(7)));
        assert!(!fencing.known_saturated(&apart));
    }
}

/// A hold ahead of the fence takes a key's first page. Where the fence then reads the key on its other page, the
/// held interval joins the key there, and the write that covers it is that page's. A coverage that left the held
/// interval on page 0 would write the key onto a second page.
#[test]
fn a_read_page_that_holds_a_key_takes_the_intervals_held_on_its_other_page() {
    let store = shaped(4);
    let mut rng = SplitMix64::new(0x1069);
    let (first, moved) = (key(&mut rng, 0, 1), key(&mut rng, 0, 1));
    let (mut earlier, mut client) = fenced(&store, 0, 2);
    cover(&mut earlier, &mut client, (first, interval(5, 9)));
    cover(&mut earlier, &mut client, (moved, interval(20, 29)));
    assert_eq!(stored(&store, 1), [(moved, interval(20, 29))]);

    let mut fencing = unfenced(1, 2);
    assert_eq!(fencing.hold((moved, interval(5, 9))), 0);
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
    }
    let request = fencing
        .cover_begin(&[(moved, interval(5, 9))])
        .unwrap()
        .unwrap();
    assert_eq!(request.page(), 1);
    cover(&mut fencing, &mut client, (moved, interval(5, 9)));
    assert_eq!(stored(&store, 0), [(first, interval(5, 9))]);
    let mut on_one = stored(&store, 1);
    on_one.sort_unstable();
    assert_eq!(on_one, [(moved, interval(5, 9)), (moved, interval(20, 29))]);
}

/// A set model of a coverage of two choices over the 4 pages of `MODEL`: each key's page with its intervals, the
/// intervals each page holds and the saturated pages.
struct TwoModel {
    limits: Limits,
    keys: BTreeMap<[u8; 32], (u16, BTreeSet<Interval>)>,
    on_page: Vec<usize>,
    saturated: Vec<bool>,
}

const MODEL: NonZeroU16 = NonZeroU16::new(4).unwrap();

impl TwoModel {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            keys: BTreeMap::new(),
            on_page: vec![0; 4],
            saturated: vec![false; 4],
        }
    }

    /// Adds the interval and returns the page that takes it.
    fn add(&mut self, key: [u8; 32], interval: Interval) -> u16 {
        let [first, second] = pages_of(&key, MODEL);
        let on = |page: u16| self.on_page[usize::from(page)];
        let page = match self.keys.get(&key) {
            _ if self.saturated[usize::from(first)] => return first,
            _ if self.saturated[usize::from(second)] => return second,
            Some((page, _)) => *page,
            None if on(second) < on(first) => second,
            None => first,
        };
        let at = usize::from(page);
        let held = &mut self.keys.entry(key).or_insert((page, BTreeSet::new())).1;
        if held.iter().any(|other| interval.within(*other)) {
            return page;
        }
        let before = held.len();
        let interval = run_of(interval, held.iter().copied());
        held.retain(|other| !other.within(interval));
        held.insert(interval);
        if held.len() > self.limits.intervals {
            let hull = held.iter().fold(interval, |hull, other| hull.hull(*other));
            held.clear();
            held.insert(hull);
        }
        self.on_page[at] = self.on_page[at] - before + held.len();
        if page_len(self.on_page[at]) > self.limits.page_bytes {
            self.saturated[at] = true;
            self.on_page[at] = 0;
            self.keys.retain(|_, (on, _)| *on != page);
        }
        page
    }

    fn covers(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        let held = |(_, held): &(u16, BTreeSet<Interval>)| {
            held.iter().any(|interval| interval.contains(version))
        };
        pages_of(key, MODEL)
            .iter()
            .any(|&page| self.saturated[usize::from(page)])
            || self.keys.get(key).is_some_and(held)
    }

    fn entries(&self) -> Vec<Entry> {
        self.keys
            .iter()
            .flat_map(|(key, (_, held))| held.iter().map(|&interval| (*key, interval)))
            .collect()
    }

    /// The value of page `page`: saturated, or the entries of the keys that stand on it.
    fn value(&self, page: u16) -> CoveragePage {
        let entries: Vec<Entry> = (self.keys.iter())
            .filter(|(_, (on, _))| *on == page)
            .flat_map(|(key, (_, held))| held.iter().map(|&interval| (*key, interval)))
            .collect();
        CoveragePage {
            fence: 0,
            saturated: self.saturated[usize::from(page)],
            entries: encode_entries(&entries),
        }
    }
}

/// Through growth of the table, hulls and saturations, a coverage of two choices names the page, holds the
/// entries, counts the pages and covers the versions that the set model does, and a coverage that reads the
/// model's pages equals it.
#[test]
fn a_coverage_of_two_choices_matches_a_set_model_and_the_pages_it_reads_back() {
    let mut rng = SplitMix64::new(0x1069_0002);
    for case in 0..48 {
        let limits = Limits {
            intervals: 1 + rng.below(3) as usize,
            page_bytes: page_len([6, 40, 160, 4096][rng.below(4) as usize]),
        };
        let mut coverage = Coverage::new(MODEL, limits).choosing(2);
        let mut model = TwoModel::new(limits);
        let keys: Vec<[u8; 32]> = (0..240)
            .map(|n| {
                let mut key = [0; 32];
                for byte in &mut key {
                    *byte = rng.next_u64() as u8;
                }
                key[0] = n as u8;
                key
            })
            .collect();
        for step in 0..1500 {
            let key = keys[rng.below(keys.len() as u64) as usize];
            let low = rng.below(48);
            let entry = interval(low, low + rng.below(6));
            assert_eq!(
                coverage.add(key, entry),
                model.add(key, entry),
                "case {case} step {step}"
            );
            assert_eq!(coverage.on_page, model.on_page, "case {case} step {step}");
            assert_eq!(
                coverage.saturated, model.saturated,
                "case {case} step {step}"
            );
            if step % 50 == 0 {
                assert_eq!(
                    coverage.entries(),
                    model.entries(),
                    "case {case} step {step}"
                );
                for probe in &keys {
                    for version in [0, 7, 23, 47, 53] {
                        let version = CacheVersion(version);
                        assert_eq!(
                            coverage.covers(probe, version),
                            model.covers(probe, version),
                            "case {case} step {step}"
                        );
                    }
                }
            }
        }
        assert_eq!(coverage.entries(), model.entries(), "case {case}");
        let mut read = Coverage::new(MODEL, limits).choosing(2);
        for page in 0..MODEL.get() {
            assert!(
                read.absorb(page, &model.value(page)),
                "case {case} page {page}"
            );
        }
        assert_eq!(read, coverage, "case {case}");
    }
}
