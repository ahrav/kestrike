//! Coverage holds a version exactly when it lies in an interval or hull of its key or on a saturated page; a merge
//! saturates when its encoded page exceeds `Limits::page_bytes`.

use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU16, NonZeroU32};

use super::super::super::seeded::SplitMix64;
use super::{
    Coverage, Draft, ENTRIES_READ, ENTRY_LEN, Entry, Fencing, GROUP_BYTES, Held, Interval, KeyHash,
    Limits, Marks, Progress, SHRINKS, Withdraw, decode_entries, encode_entries, loaded_within,
    merge, merge_each, merged, page_len, page_of, pages_of,
};
use crate::failover::records::{CoveragePage, Record, ShardRecord, SuccessorRule};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Key, Read, StoreError};
use crate::storage::store_tests::{client, page, record};
use crate::storage::{CacheVersion, session_at};

const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();
const MANY: NonZeroU16 = NonZeroU16::new(64).unwrap();

fn key(rng: &mut SplitMix64, page: u16) -> [u8; 32] {
    key_among(rng, PAGES, page)
}

pub(super) fn key_among(rng: &mut SplitMix64, pages: NonZeroU16, page: u16) -> [u8; 32] {
    let mut key = [0; 32];
    for byte in &mut key {
        *byte = rng.next_u64() as u8;
    }
    let head = rng.next_u64() / u64::from(pages.get()) * u64::from(pages.get()) + u64::from(page);
    key[..8].copy_from_slice(&head.to_le_bytes());
    key
}

pub(super) fn interval(low: u64, high: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(high)).unwrap()
}

/// On an unsaturated page, coverage requires the full key and a version within one of that key's intervals or its
/// hull; a key sharing the covered key's first 8 bytes is covered once the page saturates.
#[test]
fn membership_over_intervals_hulls_and_saturation() {
    let mut rng = SplitMix64::new(0x1289);
    let limits = Limits {
        intervals: 2,
        page_bytes: 1 << 20,
    };
    for case in 0..512 {
        let mut coverage = Coverage::new(PAGES, limits);
        let covered = key(&mut rng, 0);
        let other = key(&mut rng, 1);
        let mut sibling = covered;
        sibling[31] ^= 1;
        assert_eq!(
            (
                page_of(&covered, PAGES),
                page_of(&other, PAGES),
                page_of(&sibling, PAGES)
            ),
            (0, 1, 0)
        );
        let low = rng.below(1 << 40);
        let first = interval(low, low + rng.below(16));
        let gap = first.high().0 + 2 + rng.below(16);
        let second = interval(gap, gap + rng.below(16));
        let one = merged(&CoveragePage::default(), (covered, first), limits).unwrap();
        let page = merged(&one, (covered, second), limits).unwrap();
        assert!(coverage.absorb(0, &page), "case {case}");
        for version in [first.low(), first.high(), second.low(), second.high()] {
            assert!(
                coverage.covers(&covered, version),
                "case {case} {version:?}"
            );
            assert!(!coverage.covers(&sibling, version), "case {case}: sibling");
        }
        for version in [
            first.low().0.wrapping_sub(1),
            first.high().0 + 1,
            second.high().0 + 1,
        ] {
            assert!(
                !coverage.covers(&covered, CacheVersion(version)),
                "case {case} {version}"
            );
        }
        assert!(!coverage.covers(&other, first.low()), "case {case}");

        let exact = page.encode().len();
        let fits = Limits {
            intervals: 8,
            page_bytes: exact,
        };
        assert_eq!(
            merged(&one, (covered, second), fits).as_ref(),
            Some(&page),
            "case {case}: a merge of exactly page_bytes keeps its entries"
        );
        let over = Limits {
            page_bytes: exact - 1,
            ..fits
        };
        let saturated_merge = merged(&one, (covered, second), over).unwrap();
        assert!(
            saturated_merge.saturated && saturated_merge.entries.is_empty(),
            "case {case}: one byte less saturates"
        );

        let far = second.high().0 + 10;
        let third = interval(far, far);
        let hulled = merged(&page, (covered, third), limits).unwrap();
        let entries = decode_entries(&hulled.entries).unwrap();
        let hull = interval(first.low().0, far);
        assert_eq!(entries, [(covered, hull)], "case {case}");
        assert!(coverage.absorb(0, &hulled));
        assert!(
            coverage.covers(&covered, CacheVersion(first.high().0 + 1)),
            "case {case}: inside the hull"
        );
        assert!(
            !coverage.covers(&covered, CacheVersion(far + 1)),
            "case {case}: past the hull"
        );
        assert!(!coverage.covers(&sibling, first.low()), "case {case}");
        let mut only_hull = Coverage::new(PAGES, limits);
        only_hull.add(covered, hull);
        assert_eq!(
            coverage, only_hull,
            "case {case}: the hull replaces the intervals it contains"
        );

        let overflow = merged(&page, (covered, third), fits).unwrap();
        assert!(
            overflow.saturated && overflow.entries.is_empty(),
            "case {case}"
        );
        let mut saturated = Coverage::new(PAGES, limits);
        assert!(saturated.absorb(0, &overflow));
        for probe in [&covered, &sibling] {
            assert!(
                saturated.covers(probe, CacheVersion(rng.next_u64())),
                "case {case}: saturated page"
            );
        }
        assert!(
            !saturated.covers(&other, first.low()),
            "case {case}: another page"
        );
        assert!(coverage.absorb(0, &overflow));
        assert_eq!(
            coverage, saturated,
            "case {case}: saturation drops the page's keys"
        );
        coverage.add(sibling, third);
        assert_eq!(
            coverage, saturated,
            "case {case}: a saturated page holds no interval"
        );
    }
}

#[test]
fn absorb_refuses_a_page_past_b_or_a_key_of_another_page() {
    let limits = Limits {
        intervals: 2,
        page_bytes: 1 << 20,
    };
    let mut rng = SplitMix64::new(0x1383);
    let on_one = (key(&mut rng, 1), interval(1, 2));
    let misplaced = CoveragePage {
        entries: encode_entries(&[on_one]),
        ..CoveragePage::default()
    };
    let mut coverage = Coverage::new(PAGES, limits);
    assert!(!coverage.absorb(0, &misplaced));
    assert!(!coverage.absorb(PAGES.get(), &CoveragePage::default()));
    assert_eq!(coverage, Coverage::new(PAGES, limits));
    assert!(coverage.absorb(1, &misplaced));
    assert!(coverage.covers(&on_one.0, CacheVersion(2)));
}

#[test]
fn merged_replaces_the_intervals_a_new_interval_contains() {
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 20,
    };
    let mut rng = SplitMix64::new(0x1384);
    let k = key(&mut rng, 0);
    let inner = merged(&CoveragePage::default(), (k, interval(3, 4)), limits).unwrap();
    let outer = merged(&inner, (k, interval(1, 9)), limits).unwrap();
    assert_eq!(
        decode_entries(&outer.entries).unwrap(),
        [(k, interval(1, 9))]
    );
    assert_eq!(merged(&outer, (k, interval(2, 8)), limits), Some(outer));
}

fn intervals_on(page: &CoveragePage, key: &[u8; 32]) -> Vec<Interval> {
    let mut held: Vec<Interval> = decode_entries(&page.entries)
        .unwrap()
        .into_iter()
        .filter(|(other, _)| other == key)
        .map(|(_, interval)| interval)
        .collect();
    held.sort_unstable();
    held
}

#[test]
fn touching_and_overlapping_intervals_of_one_key_take_one_entry() {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(8),
    };
    let k = key(&mut SplitMix64::new(0x1501), 1);
    let mut page = CoveragePage::default();
    let mut coverage = Coverage::new(PAGES, limits);
    let steps: [(Interval, &[(u64, u64)]); 6] = [
        (interval(1, 1), &[(1, 1)]),
        (interval(2, 2), &[(1, 2)]),
        (interval(3, 3), &[(1, 3)]),
        (interval(5, 5), &[(1, 3), (5, 5)]),
        (interval(4, 4), &[(1, 5)]),
        (interval(4, 9), &[(1, 9)]),
    ];
    for (at, (next, held)) in steps.into_iter().enumerate() {
        page = merged(&page, (k, next), limits).unwrap();
        coverage.insert((k, next));
        let held: Vec<Interval> = held
            .iter()
            .map(|&(low, high)| interval(low, high))
            .collect();
        assert_eq!(intervals_on(&page, &k), held, "the page behind step {at}");
        assert_eq!(
            page.entries.len(),
            held.len() * ENTRY_LEN,
            "the page behind step {at} holds the key's entries alone"
        );
        assert_eq!(
            coverage.intervals_of(&k),
            held,
            "the coverage behind step {at}"
        );
    }
    for version in 1..=9 {
        assert!(
            coverage.covers(&k, CacheVersion(version)),
            "version {version}"
        );
    }
    assert!(!coverage.covers(&k, CacheVersion(0)));
    assert!(!coverage.covers(&k, CacheVersion(10)));
}

#[test]
fn intervals_one_version_apart_keep_their_gap() {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(8),
    };
    let k = key(&mut SplitMix64::new(0x1502), 1);
    let one = merged(&CoveragePage::default(), (k, interval(1, 1)), limits).unwrap();
    let page = merged(&one, (k, interval(3, 3)), limits).unwrap();
    assert_eq!(intervals_on(&page, &k), [interval(1, 1), interval(3, 3)]);
    let mut coverage = Coverage::new(PAGES, limits);
    coverage.insert((k, interval(1, 1)));
    coverage.insert((k, interval(3, 3)));
    assert_eq!(coverage.intervals_of(&k), [interval(1, 1), interval(3, 3)]);
    assert!(!coverage.covers(&k, CacheVersion(2)));
}

/// Coverage bounds its in-memory state: a key's disjoint intervals past `intervals` become their hull, and a page
/// whose held intervals would encode past `page_bytes` saturates.
#[test]
fn coverage_holds_its_hull_and_page_bounds() {
    let limits = Limits {
        intervals: 2,
        page_bytes: page_len(4),
    };
    let mut rng = SplitMix64::new(0x1385);
    let mut coverage = Coverage::new(PAGES, limits);
    let k = key(&mut rng, 0);
    for low in [1, 10, 20, 30] {
        coverage.add(k, interval(low, low));
    }
    assert_eq!(
        coverage.intervals_of(&k),
        [interval(1, 20), interval(30, 30)]
    );
    assert!(coverage.covers(&k, CacheVersion(15)));
    let others: Vec<_> = (0..3).map(|_| key(&mut rng, 0)).collect();
    for (n, other) in (0..).zip(&others[..2]) {
        coverage.add(*other, interval(n, n));
    }
    assert!(!coverage.saturated[0]);
    coverage.add(others[2], interval(0, 0));
    assert!(coverage.saturated[0] && coverage.entries().is_empty());
    assert!(coverage.covers(&key(&mut rng, 0), CacheVersion(u64::MAX)));
}

fn slots_of(coverage: &Coverage) -> BTreeMap<Entry, usize> {
    coverage
        .full_slots()
        .map(|at| (super::entry_in(&coverage.slots[at]), at))
        .collect()
}

#[test]
fn a_saturation_changes_no_slot_and_holds_none_of_its_page_s_entries() {
    let limits = Limits {
        intervals: 2,
        page_bytes: 1 << 20,
    };
    let mut rng = SplitMix64::new(0x1289_0004);
    let mut coverage = Coverage::new(MANY, limits);
    let entries: Vec<Entry> = (0..600)
        .map(|n| {
            let low = rng.below(1 << 20);
            (
                key_among(&mut rng, MANY, n % MANY.get()),
                interval(low, low + 3),
            )
        })
        .collect();
    for &(key, interval) in &entries {
        coverage.add(key, interval);
    }
    let before = slots_of(&coverage);
    assert_eq!(before.len(), entries.len());
    let table = (
        coverage.control.as_ptr(),
        coverage.slots.as_ptr(),
        coverage.control.len(),
    );

    coverage.saturate(0);

    assert_eq!(
        (
            coverage.control.as_ptr(),
            coverage.slots.as_ptr(),
            coverage.control.len()
        ),
        table,
        "saturation keeps the table's allocation"
    );
    assert_eq!(slots_of(&coverage), before, "every entry keeps its slot");
    let mut kept: Vec<Entry> = (entries.iter().copied())
        .filter(|(key, _)| page_of(key, MANY) != 0)
        .collect();
    kept.sort_unstable();
    assert_eq!(
        coverage.entries(),
        kept,
        "the other pages' entries stay held"
    );
    assert_eq!(coverage.full, kept.len());
    assert_eq!(coverage.on_page[0], 0);
    for &(key, interval) in &entries {
        assert!(coverage.covers(&key, interval.low()));
        assert_eq!(
            coverage.covers(&key, CacheVersion(interval.high().0 + 1)),
            page_of(&key, MANY) == 0,
            "only the saturated page covers past an interval"
        );
    }
}

#[test]
fn the_entries_of_a_filled_page_leave_with_the_next_move_while_the_page_reads_closed() {
    let limits = Limits {
        intervals: 2,
        page_bytes: page_len(300),
    };
    let mut rng = SplitMix64::new(0x1695_0004);
    let mut coverage = Coverage::new(MANY, limits);
    let filled: Vec<[u8; 32]> = (0..301).map(|_| key_among(&mut rng, MANY, 0)).collect();
    for key in &filled {
        coverage.insert((*key, interval(1, 1)));
    }
    assert!(coverage.saturated[0], "301 entries pass a page of 300");
    let (table, groups) = (coverage.slots.as_ptr(), coverage.control.len());
    let mut others = 0;
    while coverage.slots.as_ptr() == table || coverage.full_slots().count() != coverage.full {
        assert!(others < 4_096, "the move that follows the fill has no end");
        let before = coverage.full_slots().count();
        let page = 1 + others % (MANY.get() - 1);
        coverage.insert((key_among(&mut rng, MANY, page), interval(1, 1)));
        others += 1;
        assert!(
            coverage.control.len() >= groups,
            "insert {others}: a table of {} groups replaced the table of {groups}",
            coverage.control.len()
        );
        let placed = coverage.full_slots().count().saturating_sub(before);
        assert!(placed <= 65, "insert {others} placed {placed} entries");
        for key in [filled[0], filled[300], key_among(&mut rng, MANY, 0)] {
            assert!(
                coverage.covers(&key, CacheVersion(9)) && coverage.excludes(&key, CacheVersion(0)),
                "insert {others}: the filled page reads open"
            );
        }
    }
    let left = slots_of(&coverage);
    assert_eq!(
        (left.len(), coverage.entries().len()),
        (usize::from(others), usize::from(others)),
        "the table holds the other pages' entries alone"
    );
    assert!(left.keys().all(|(key, _)| page_of(key, MANY) != 0));
}

#[test]
fn entry_codec_bytes() {
    let entries = [(
        [7; 32],
        interval(0x0102_0304_0506_0708, 0x1112_1314_1516_1718),
    )];
    let mut bytes = vec![7; 32];
    bytes.extend([8, 7, 6, 5, 4, 3, 2, 1]);
    bytes.extend([0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11]);
    assert_eq!(encode_entries(&entries), bytes);
    assert_eq!(decode_entries(&bytes).unwrap(), entries);
    assert_eq!(decode_entries(&bytes[..47]), None);
    let mut inverted = bytes;
    inverted[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(decode_entries(&inverted), None);
    assert_eq!(Interval::new(CacheVersion(5), CacheVersion(4)), None);
}

/// `run_of` returns the maximal contiguous interval that contains `interval` and lies within the union of
/// `interval` and `held`.
fn run_of(interval: Interval, held: impl Iterator<Item = Interval> + Clone) -> Interval {
    let covers = |version: u64| {
        held.clone()
            .any(|other| other.contains(CacheVersion(version)))
    };
    let (mut low, mut high) = (interval.low().0, interval.high().0);
    while low > 0 && covers(low - 1) {
        low -= 1;
    }
    while covers(high + 1) {
        high += 1;
    }
    self::interval(low, high)
}

/// SetModel stores an interval antichain for each key and tracks saturated pages.
struct SetModel {
    limits: Limits,
    keys: BTreeMap<[u8; 32], BTreeSet<Interval>>,
    on_page: Vec<usize>,
    saturated: Vec<bool>,
}

impl SetModel {
    fn new(limits: Limits) -> Self {
        let pages = usize::from(PAGES.get());
        Self {
            limits,
            keys: BTreeMap::new(),
            on_page: vec![0; pages],
            saturated: vec![false; pages],
        }
    }

    fn add(&mut self, key: [u8; 32], interval: Interval) {
        let page = page_of(&key, PAGES);
        let at = usize::from(page);
        if self.saturated[at] {
            return;
        }
        let held = self.keys.entry(key).or_default();
        if held.iter().any(|other| interval.within(*other)) {
            return;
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
            self.saturate(page);
        }
    }

    fn saturate(&mut self, page: u16) {
        let at = usize::from(page);
        if !self.saturated[at] {
            self.saturated[at] = true;
            self.on_page[at] = 0;
            self.keys.retain(|key, _| page_of(key, PAGES) != page);
        }
    }

    fn covers(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.saturated[usize::from(page_of(key, PAGES))]
            || self
                .keys
                .get(key)
                .is_some_and(|held| held.iter().any(|interval| interval.contains(version)))
    }

    fn entries(&self) -> Vec<Entry> {
        self.keys
            .iter()
            .flat_map(|(key, held)| held.iter().map(|&interval| (*key, interval)))
            .collect()
    }
}

#[test]
fn coverage_matches_a_set_model_through_growth_removal_and_saturation() {
    let mut rng = SplitMix64::new(0x1289_0002);
    for case in 0..48 {
        let limits = Limits {
            intervals: 1 + rng.below(3) as usize,
            page_bytes: page_len([6, 40, 160, 4096][rng.below(4) as usize]),
        };
        let mut coverage = Coverage::new(PAGES, limits);
        let mut model = SetModel::new(limits);
        let keys: Vec<[u8; 32]> = (0..240).map(|n| key(&mut rng, n % PAGES.get())).collect();
        for step in 0..1500 {
            if rng.below(40) == 0 {
                let page = rng.below(u64::from(PAGES.get())) as u16;
                let entries: Vec<Entry> = (0..rng.below(6))
                    .map(|_| {
                        let low = rng.below(48);
                        let fresh = key(&mut rng, page);
                        let key = if rng.below(2) == 0 {
                            fresh
                        } else {
                            let at =
                                rng.below(keys.len() as u64 / 4) as usize * 4 + usize::from(page);
                            keys[at]
                        };
                        (key, interval(low, low + rng.below(4)))
                    })
                    .collect();
                let value = CoveragePage {
                    fence: 0,
                    saturated: rng.below(8) == 0,
                    entries: encode_entries(&entries),
                };
                let value = if value.saturated {
                    CoveragePage {
                        entries: Vec::new(),
                        ..value
                    }
                } else {
                    value
                };
                assert!(coverage.absorb(page, &value), "case {case} step {step}");
                if value.saturated {
                    model.saturate(page);
                } else {
                    for (key, interval) in entries {
                        model.add(key, interval);
                    }
                }
            } else {
                let key = keys[rng.below(keys.len() as u64) as usize];
                let low = rng.below(48);
                let entry = interval(low, low + rng.below(6));
                coverage.add(key, entry);
                model.add(key, entry);
            }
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
    }
}

#[test]
fn an_insert_places_at_most_sixty_four_moved_entries_beside_its_own() {
    let limits = Limits {
        intervals: 2,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0001);
    let mut coverage = Coverage::new(MANY, limits);
    let placed = |coverage: &mut Coverage, entry: Entry| {
        let (table, groups) = (coverage.slots.as_ptr(), coverage.control.len());
        let before = coverage.full_slots().count();
        coverage.insert(entry);
        let after = coverage.full_slots().count();
        let replaced = coverage.slots.as_ptr() != table;
        let placed = if replaced {
            after
        } else {
            after.saturating_sub(before)
        };
        assert!(placed <= 65, "an insert placed {placed} entries");
        (replaced, coverage.control.len() == groups)
    };
    let keys: Vec<[u8; 32]> = (0..7 * 1024 - 40)
        .map(|n| key_among(&mut rng, MANY, n % MANY.get()))
        .collect();
    let mut doublings = 0;
    for key in &keys {
        let (replaced, _) = placed(&mut coverage, (*key, interval(1, 1)));
        doublings += usize::from(replaced);
    }
    assert_eq!(
        (doublings, coverage.control.len()),
        (10, 1024),
        "2 groups, then nine doublings"
    );
    assert_eq!(
        coverage.full_slots().count(),
        keys.len(),
        "the last doubling's move has ended"
    );
    // A third interval apart from a key's two folds them into a hull. The fold can leave a deleted slot, and
    // deleted slots use up the table's room until it is replaced at its own size.
    let mut same_size = 0;
    for key in &keys {
        for low in [5, 9] {
            let (replaced, kept) = placed(&mut coverage, (*key, interval(low, low)));
            assert!(
                !replaced || kept,
                "the entry count stays under the doubling"
            );
            same_size += usize::from(replaced);
        }
    }
    assert!(same_size > 0, "removals forced no replacement");
    assert_eq!(coverage.entries().len(), keys.len());
}

#[test]
fn coverage_matches_a_set_model_while_each_growth_moves_its_entries_by_steps() {
    let mut rng = SplitMix64::new(0x1695_0002);
    let limits = Limits {
        intervals: 3,
        page_bytes: page_len(700),
    };
    let mut coverage = Coverage::new(PAGES, limits);
    let mut model = SetModel::new(limits);
    let mut keys: Vec<[u8; 32]> = Vec::new();
    let mut clones: Vec<(Coverage, Vec<Entry>)> = Vec::new();
    let (mut since, mut behind_a_fill) = (usize::MAX, 0);
    for step in 0..6_000 {
        let table = coverage.slots.as_ptr();
        let low = rng.below(48);
        let (changed, entry) = if keys.is_empty() || rng.below(4) != 0 {
            let page = [0, 0, 0, 1, 2, 3][rng.below(6) as usize];
            keys.push(key(&mut rng, page));
            (keys[keys.len() - 1], interval(low, low + rng.below(3)))
        } else {
            let held = keys[rng.below(keys.len() as u64) as usize];
            (held, interval(low, low + rng.below(6)))
        };
        coverage.add(changed, entry);
        model.add(changed, entry);
        if coverage.slots.as_ptr() == table {
            since = since.saturating_add(1);
        } else {
            since = 0;
            behind_a_fill += usize::from(model.saturated.contains(&true));
            clones.push((coverage.clone(), model.entries()));
        }
        assert_eq!(coverage.on_page, model.on_page, "step {step}");
        assert_eq!(coverage.saturated, model.saturated, "step {step}");
        let held = [0, 1].map(|_| keys[rng.below(keys.len() as u64) as usize]);
        for probe in [changed, held[0], held[1], key(&mut rng, 0)] {
            for version in [low, 7, 23, 47, 53] {
                let version = CacheVersion(version);
                assert_eq!(
                    coverage.covers(&probe, version),
                    model.covers(&probe, version),
                    "step {step}: {version:?}"
                );
            }
            let saturated = model.saturated[usize::from(page_of(&probe, PAGES))];
            assert_eq!(
                coverage.excludes(&probe, CacheVersion(0)),
                saturated || model.keys.get(&probe).is_some_and(|held| !held.is_empty()),
                "step {step}: version 0"
            );
        }
        if since < 80 || step % 97 == 0 {
            assert_eq!(coverage.entries(), model.entries(), "step {step}");
        }
    }
    assert_eq!(coverage.entries(), model.entries());
    assert!(
        clones.len() >= 8 && behind_a_fill > 0,
        "{} replacements of the table, {behind_a_fill} behind a filled page",
        clones.len()
    );
    for (clone, entries) in clones {
        assert_eq!(clone.entries(), entries);
    }
}

#[test]
fn a_reservation_for_a_load_s_pages_leaves_one_table() {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0003);
    let mut coverage = Coverage::new(MANY, limits);
    for n in 0..448 {
        coverage.insert((key_among(&mut rng, MANY, n % MANY.get()), interval(1, 1)));
    }
    let loaded: Vec<Entry> = (0..2_000)
        .map(|_| (key_among(&mut rng, MANY, 0), interval(1, 1)))
        .collect();
    let page = CoveragePage {
        entries: encode_entries(&loaded),
        ..CoveragePage::default()
    };
    coverage.reserve_for([&page]);
    assert_eq!(
        coverage.heap_bytes(),
        coverage.successor_bytes(448 + 2_000, false)
    );
    assert_eq!(coverage.entries().len(), 448);
}

#[test]
fn a_reservation_for_a_load_s_pages_that_arrives_while_a_move_runs_leaves_one_table() {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0009);
    let mut coverage = Coverage::new(MANY, limits);
    for n in 0..452 {
        coverage.insert((key_among(&mut rng, MANY, 1 + n % 63), interval(1, 1)));
    }
    assert!(
        coverage.control.len() == 128 && coverage.old.slots.len() == 60 * 8,
        "premise: the table of 64 groups drains, 60 of them still held"
    );
    let loaded: Vec<Entry> = (0..448)
        .map(|_| (key_among(&mut rng, MANY, 0), interval(1, 1)))
        .collect();
    let page = CoveragePage {
        entries: encode_entries(&loaded),
        ..CoveragePage::default()
    };
    coverage.reserve_for([&page]);
    assert_eq!(
        coverage.heap_bytes(),
        coverage.successor_bytes(452 + 448, false),
        "900 entries pass the 896 that 128 groups hold once their move has ended"
    );
    assert_eq!(coverage.entries().len(), 452);
}

/// At the single 64-group table's 448-entry limit, rereading page 0's 100 held entries preserves `heap_bytes()` and `entries()`. Adding three fresh entries to that reread starts a 128-group table.
#[test]
fn a_reread_of_held_entries_keeps_one_table() {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0004);
    let mut coverage = Coverage::new(MANY, limits);
    let mut held = Vec::new();
    for n in 0..448u16 {
        let page = if n < 100 { 0 } else { 1 + n % 63 };
        let entry = (key_among(&mut rng, MANY, page), interval(1, 1));
        coverage.insert(entry);
        if n < 100 {
            held.push(entry);
        }
    }
    assert!(
        coverage.control.len() == 64 && coverage.old.control.is_empty(),
        "premise: 448 entries fill 64 groups to their limit, with no move in progress"
    );
    let (bytes, entries) = (coverage.heap_bytes(), coverage.entries());
    let mut page = CoveragePage {
        entries: encode_entries(&held),
        ..CoveragePage::default()
    };
    assert!(coverage.absorb(0, &page));
    assert_eq!(
        coverage.heap_bytes(),
        bytes,
        "a reread of held entries keeps the one table"
    );
    assert_eq!(coverage.entries(), entries);
    let fresh: Vec<Entry> = (0..3)
        .map(|_| (key_among(&mut rng, MANY, 0), interval(1, 1)))
        .collect();
    held.extend(&fresh);
    page.entries = encode_entries(&held);
    assert!(coverage.absorb(0, &page));
    assert_eq!(
        coverage.control.len(),
        128,
        "three entries past the limit begin the next table"
    );
    assert_eq!(coverage.entries().len(), 451);
    for (key, _) in &fresh {
        assert!(coverage.covers(key, CacheVersion(1)));
    }
}

/// A saturated page covers every version of every key on it, so absorbing a read value of that page takes zero table slots, even with the table at its 448-entry limit.
#[test]
fn a_page_held_saturated_reserves_nothing_for_its_read_value() {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0006);
    let mut coverage = Coverage::new(MANY, limits);
    let saturated = CoveragePage {
        saturated: true,
        ..CoveragePage::default()
    };
    assert!(coverage.absorb(0, &saturated));
    for n in 0..448u16 {
        coverage.insert((key_among(&mut rng, MANY, 1 + n % 63), interval(1, 1)));
    }
    assert!(
        coverage.control.len() == 64 && coverage.old.control.is_empty(),
        "premise: 448 entries fill 64 groups to their limit, with no move in progress"
    );
    let (bytes, entries) = (coverage.heap_bytes(), coverage.entries());
    let read: Vec<Entry> = (0..100)
        .map(|_| (key_among(&mut rng, MANY, 0), interval(1, 1)))
        .collect();
    let page = CoveragePage {
        entries: encode_entries(&read),
        ..CoveragePage::default()
    };
    assert!(coverage.absorb(0, &page));
    assert_eq!(
        coverage.heap_bytes(),
        bytes,
        "the saturated page takes none of the value's entries, so the one table stays"
    );
    assert_eq!(coverage.entries(), entries);
    for (key, _) in &read {
        assert!(coverage.covers(key, CacheVersion(7)));
    }
}

/// While the 1,024-group table drains, `old.slots` retains its base address and its capacity drops once, from 8,192 slots to at most 4,096.
#[test]
fn a_move_releases_the_draining_slots_where_they_stand() {
    let limits = Limits {
        intervals: 2,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0005);
    let mut coverage = Coverage::new(MANY, limits);
    let mut next = |coverage: &mut Coverage| {
        coverage.insert((key_among(&mut rng, MANY, 0), interval(1, 1)));
    };
    while coverage.control.len() < 2048 {
        next(&mut coverage);
    }
    let at = coverage.old.slots.as_ptr();
    let mut capacities = vec![coverage.old.slots.capacity()];
    assert!(
        coverage.old.control.len() == 1024 && capacities == [8192],
        "premise: the table of 1,024 groups drains, its slots unreleased"
    );
    loop {
        next(&mut coverage);
        if coverage.old.control.is_empty() {
            break;
        }
        assert_eq!(
            coverage.old.slots.as_ptr(),
            at,
            "the draining slots moved at {} of them",
            coverage.old.slots.len()
        );
        if capacities.last() != Some(&coverage.old.slots.capacity()) {
            capacities.push(coverage.old.slots.capacity());
        }
    }
    assert!(
        capacities.len() == 2 && capacities[1] <= 4096,
        "one release at 512 copied groups: {capacities:?}"
    );
}

#[test]
fn a_same_size_move_that_takes_new_entries_places_at_most_sixty_four_moved_entries_beside_each() {
    let limits = Limits {
        intervals: 2,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0007);
    let mut coverage = Coverage::new(MANY, limits);
    for n in 0..448u16 {
        let page = if n < 2 { 0 } else { 1 + n % 63 };
        coverage.insert((key_among(&mut rng, MANY, page), interval(1, 1)));
    }
    let saturated = CoveragePage {
        saturated: true,
        ..CoveragePage::default()
    };
    assert!(coverage.absorb(0, &saturated));
    assert!(
        coverage.control.len() == 64
            && coverage.old.control.is_empty()
            && (coverage.full, coverage.deleted) == (446, 2),
        "premise: 446 held entries and two deleted slots fill 64 groups to their limit, with no move in progress"
    );
    let mut inserts = 0;
    loop {
        let (table, before) = (coverage.slots.as_ptr(), coverage.full_slots().count());
        coverage.insert((key_among(&mut rng, MANY, 1 + inserts % 63), interval(1, 1)));
        inserts += 1;
        let after = coverage.full_slots().count();
        let placed = if coverage.slots.as_ptr() == table {
            after - before
        } else {
            after
        };
        assert!(placed <= 65, "insert {inserts} placed {placed} entries");
        assert_eq!(
            coverage.control.len(),
            64,
            "insert {inserts}: the move runs in a table of the old one's 64 groups"
        );
        if coverage.old.control.is_empty() {
            break;
        }
    }
    assert!(inserts > 1, "the move ended at its first entry");
    assert_eq!(coverage.entries().len(), 446 + usize::from(inserts));
}

#[test]
fn a_reservation_of_several_entries_that_arrives_while_a_move_runs_keeps_every_entry_held() {
    let limits = Limits {
        intervals: 2,
        page_bytes: usize::MAX,
    };
    let mut rng = SplitMix64::new(0x1695_0008);
    let mut coverage = Coverage::new(MANY, limits);
    let mut held: Vec<Entry> = (0..452u16)
        .map(|n| (key_among(&mut rng, MANY, 1 + n % 63), interval(1, 1)))
        .collect();
    for &entry in &held {
        coverage.insert(entry);
    }
    assert!(
        coverage.control.len() == 128 && coverage.old.slots.len() == 60 * 8,
        "premise: the table of 64 groups drains, 60 of them still held"
    );
    let arriving: Vec<Entry> = (0..500)
        .map(|_| (key_among(&mut rng, MANY, 0), interval(1, 1)))
        .collect();
    let page = CoveragePage {
        entries: encode_entries(&arriving),
        ..CoveragePage::default()
    };
    assert!(coverage.absorb(0, &page));
    assert_eq!(
        coverage.control.len(),
        256,
        "952 entries pass the 896 that 128 groups hold within seven eighths"
    );
    held.extend(&arriving);
    held.sort_unstable();
    assert_eq!(coverage.entries(), held);
    for (key, _) in &held {
        assert!(coverage.covers(key, CacheVersion(1)));
    }
}

/// `decoded_merge` replaces the key's intervals contained in the maximal run with the run itself.
fn decoded_merge(page: &CoveragePage, entry: Entry, limits: Limits) -> Option<CoveragePage> {
    let mut entries = decode_entries(&page.entries)?;
    let (key, interval) = entry;
    let blocked = entries
        .iter()
        .any(|(other, held)| *other == key && interval.within(*held));
    if page.saturated || blocked {
        return Some(page.clone());
    }
    let of_key = entries.iter().filter(|(other, _)| *other == key);
    let run = run_of(interval, of_key.map(|&(_, held)| held));
    entries.retain(|(other, held)| *other != key || !held.within(run));
    entries.push((key, run));
    if entries.iter().filter(|(other, _)| *other == key).count() > limits.intervals {
        let hull = entries
            .iter()
            .filter(|(other, _)| *other == key)
            .fold(interval, |hull, (_, other)| hull.hull(*other));
        entries.retain(|(other, _)| *other != key);
        entries.push((key, hull));
    }
    let next = CoveragePage {
        fence: page.fence,
        saturated: false,
        entries: encode_entries(&entries),
    };
    Some(if next.encoded_len() > limits.page_bytes {
        CoveragePage {
            fence: page.fence,
            saturated: true,
            entries: Vec::new(),
        }
    } else {
        next
    })
}

/// `merged` writes the bytes of the merge over decoded entries, on pages that repeat a key and on pages whose
/// entries fail to decode.
#[test]
fn merged_writes_the_bytes_of_the_decoded_merge() {
    let mut rng = SplitMix64::new(0x1289_0003);
    for case in 0..4000 {
        let limits = Limits {
            intervals: rng.below(4) as usize,
            page_bytes: page_len(rng.below(8) as usize) + rng.below(48) as usize,
        };
        let keys: Vec<[u8; 32]> = (0..1 + rng.below(3)).map(|_| key(&mut rng, 0)).collect();
        let entries: Vec<Entry> = (0..rng.below(8))
            .map(|_| {
                let low = rng.below(16);
                (
                    keys[rng.below(keys.len() as u64) as usize],
                    interval(low, low + rng.below(4)),
                )
            })
            .collect();
        let mut page = CoveragePage {
            fence: rng.below(4),
            saturated: rng.below(10) == 0,
            entries: encode_entries(&entries),
        };
        if rng.below(10) == 0 && !page.entries.is_empty() {
            page.entries[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        }
        let low = rng.below(16);
        let entry = (
            keys[rng.below(keys.len() as u64) as usize],
            interval(low, low + rng.below(6)),
        );
        let next = merged(&page, entry, limits);
        assert_eq!(next, decoded_merge(&page, entry, limits), "case {case}");
        let admitted = next.is_none_or(|next| next.succeeds(&page).is_ok());
        assert!(admitted, "case {case}: the merge succeeds its page");
    }
}

type Spans<'s> = &'s [([u8; 32], u64, u64)];

fn blocked(entries: Spans<'_>) -> BTreeSet<([u8; 32], u64)> {
    let versions = |&(key, low, high)| (low..=high).map(move |version| (key, version));
    entries.iter().flat_map(versions).collect()
}

#[test]
fn a_page_succeeds_another_exactly_when_it_blocks_every_version_the_other_blocked() {
    let mut twin = [7; 32];
    twin[31] = 8;
    let mut drawn = Vec::new();
    for key in [[7; 32], twin] {
        drawn.extend((0..4).flat_map(|low| (low..4).map(move |high| (key, low, high))));
    }
    let mut pages = vec![Vec::new()];
    pages.extend(drawn.iter().map(|&one| vec![one]));
    let pairs = drawn
        .iter()
        .flat_map(|&one| drawn.iter().map(move |&two| vec![one, two]));
    pages.extend(pairs);
    let threes = drawn[..10]
        .iter()
        .map(|&one| vec![one, (twin, 1, 1), ([7; 32], 3, 3)]);
    pages.extend(threes);
    for base in [0, u64::MAX - 3] {
        let coded: Vec<_> = (pages.iter())
            .map(|page| {
                let moved: Vec<_> = (page.iter())
                    .map(|&(key, low, high)| (key, base + low, base + high))
                    .collect();
                let entries: Vec<Entry> = (moved.iter())
                    .map(|&(key, low, high)| (key, interval(low, high)))
                    .collect();
                let value = CoveragePage {
                    entries: encode_entries(&entries),
                    ..CoveragePage::default()
                };
                (value, blocked(page))
            })
            .collect();
        let mut admitted = 0;
        for (prior, was) in &coded {
            for (next, is) in &coded {
                let expected = match was.is_subset(is) {
                    true => Ok(()),
                    false => Err(SuccessorRule::Blocked),
                };
                assert_eq!(next.succeeds(prior), expected, "{is:?} over {was:?}");
                admitted += usize::from(expected.is_ok());
            }
        }
        assert!(admitted > coded.len() && admitted < coded.len() * coded.len() / 2);
    }
}

#[test]
fn a_partial_or_inverted_entry_leaves_a_page_only_as_the_page_saturates() {
    let whole = encode_entries(&[([7; 32], interval(2, 6))]);
    let partial = [&whole[..], &[1; 5]].concat();
    let mut inverted = [&whole[..], &whole[..]].concat();
    inverted[ENTRY_LEN + 32] = 9;
    assert_eq!(decode_entries(&partial), None);
    assert_eq!(decode_entries(&inverted), None);
    for entries in [partial, inverted] {
        let prior = CoveragePage {
            entries,
            ..CoveragePage::default()
        };
        let raised = CoveragePage {
            fence: 1,
            ..prior.clone()
        };
        let saturated = CoveragePage {
            saturated: true,
            ..CoveragePage::default()
        };
        let dropped = CoveragePage {
            entries: whole.clone(),
            ..prior.clone()
        };
        let verdicts = [&prior, &raised, &saturated, &dropped].map(|next| next.succeeds(&prior));
        let blocked = Err(SuccessorRule::Blocked);
        assert_eq!(verdicts, [Ok(()), Ok(()), Ok(()), blocked]);
    }
}

/// A planted merge keeps the new entry alone, and the plant is off again ahead of the store call. So the successor
/// rule meets the page that a coverage write of the fencing itself built: the write sends no request, the tenure
/// withdraws on `Blocked`, and the stored page keeps the first entry.
#[test]
fn a_coverage_write_whose_merge_drops_an_entry_is_refused_ahead_of_its_request() {
    let mut rng = SplitMix64::new(0xC29);
    let (first, second) = (key(&mut rng, 0), key(&mut rng, 0));
    let store = Shared::new();
    let mut host = client(&store);
    host.create_shard(record()).unwrap();
    let mut fencing = Fencing::new(&record(), &session_at(3, 0), 4).unwrap();
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(&mut host, at), Ok(Progress::Done));
    }
    let stored = fencing.cover_page(&mut host, &[(first, interval(1, 2))]);
    assert_eq!(stored, Ok(Progress::Done));
    let before = page(&store, 0);
    SHRINKS.with(|plant| plant.set(true));
    let request = fencing.cover_begin(&[(second, interval(5, 9))]);
    SHRINKS.with(|plant| plant.set(false));
    let request = request.unwrap().expect("every page is fenced");
    let asked = store.0.borrow().asked();
    let ended = fencing.cover_end(request.run(&mut host));
    let blocked = Withdraw::Store(StoreError::Successor(SuccessorRule::Blocked));
    assert!(
        matches!(ended, Err(answer) if answer == blocked),
        "{ended:?}"
    );
    assert_eq!(store.0.borrow().asked(), asked, "no request left");
    assert_eq!(page(&store, 0), before);
}

#[test]
fn a_page_write_that_unblocks_a_version_reaches_no_request_and_one_that_blocks_them_all_commits() {
    let mut rng = SplitMix64::new(0xB10C_CED0);
    let (first, second) = (key(&mut rng, 0), key(&mut rng, 0));
    let prior = [(first, 2, 6), (second, 4, 4), (first, 7, 9)];
    let rows: [(&str, u64, bool, Spans<'_>); 12] = [
        ("drops the first", 2, false, &prior[1..]),
        ("drops the last", 2, false, &prior[..2]),
        ("drops one under a raised fence", 3, false, &prior[..2]),
        ("clears the page", 2, false, &[]),
        (
            "shortens one below",
            2,
            false,
            &[(first, 3, 6), prior[1], prior[2]],
        ),
        (
            "shortens one above",
            2,
            false,
            &[prior[0], prior[1], (first, 7, 8)],
        ),
        (
            "splits one with a gap",
            2,
            false,
            &[(first, 2, 3), (first, 5, 6), prior[1], prior[2]],
        ),
        (
            "gives one to another key",
            2,
            false,
            &[(second, 2, 6), prior[1], prior[2]],
        ),
        ("merges", 2, true, &[prior[1], (first, 1, 9)]),
        (
            "compacts under a raised fence",
            3,
            true,
            &[(first, 2, 9), prior[1]],
        ),
        (
            "splits one with no gap",
            2,
            true,
            &[(first, 2, 3), (first, 4, 9), prior[1]],
        ),
        (
            "adds one",
            2,
            true,
            &[prior[0], prior[1], prior[2], (second, 8, 8)],
        ),
    ];
    let page = |fence, saturated, entries: Spans<'_>| CoveragePage {
        fence,
        saturated,
        entries: encode_entries(
            &(entries.iter())
                .map(|&(key, low, high)| (key, interval(low, high)))
                .collect::<Vec<_>>(),
        ),
    };
    let saturates = ("saturates", true, page(2, true, &[]));
    let rows = rows.map(|(row, fence, admitted, entries)| {
        let covers = blocked(&prior).is_subset(&blocked(entries));
        assert_eq!(covers, admitted, "premise: {row}");
        (row, admitted, page(fence, false, entries))
    });
    let at = Key::Page(record().shard, 0);
    for (row, admitted, next) in rows.into_iter().chain([saturates]) {
        let store = Shared::new();
        let mut host = client(&store);
        host.create_shard(record()).unwrap();
        let empty = host.read::<CoveragePage>(at).unwrap();
        let held = host.replace(&empty, page(2, false, &prior)).unwrap();
        let asked = store.0.borrow().asked();
        let written = host.replace(&held, next.clone()).map(Read::into_value);
        let sent = store.0.borrow().asked() - asked;
        let stands = self::page(&store, 0);
        if admitted {
            assert_eq!(
                (written, sent, stands),
                (Ok(next.clone()), 1, next),
                "{row}"
            );
        } else {
            let refused = Err(StoreError::Successor(SuccessorRule::Blocked));
            assert_eq!((written, sent), (refused, 0), "{row}");
            assert_eq!(&stands, held.value(), "{row}: the page stands");
        }
    }
}

#[test]
fn a_batch_of_pages_refuses_the_one_that_unblocks_a_version_and_commits_the_pages_beside_it() {
    let mut rng = SplitMix64::new(0xC30);
    let keys = [0, 1, 2].map(|at| key(&mut rng, at));
    let page = |fence, at: usize, low| CoveragePage {
        fence,
        saturated: false,
        entries: encode_entries(&[(keys[at], interval(low, 6))]),
    };
    let shard = ShardRecord {
        pages: NonZeroU16::new(3).unwrap(),
        ..record()
    };
    let store = Shared::new();
    let mut host = client(&store);
    host.create_shard(shard).unwrap();
    let held = [0, 1, 2].map(|at| {
        let empty = host.read::<CoveragePage>(Key::Page(shard.shard, at as u16));
        host.replace(&empty.unwrap(), page(2, at, 2)).unwrap()
    });
    let next = [page(3, 0, 1), page(3, 1, 3), page(3, 2, 2)];
    let asked = store.0.borrow().asked();
    let written = host.replace_all(held.iter().zip(next.clone()));
    let written: Vec<_> = (written.into_iter())
        .map(|result| result.map(Read::into_value))
        .collect();
    let refused = Err(StoreError::Successor(SuccessorRule::Blocked));
    let [first, _, last] = next.clone();
    assert_eq!(written, [Ok(first), refused, Ok(last)]);
    assert_eq!(store.0.borrow().asked() - asked, 2, "two pages were sent");
    let stands = [0, 1, 2].map(|at| self::page(&store, at));
    let [first, _, last] = next;
    assert_eq!(stands, [first, held[1].value().clone(), last]);
}

/// `merge_each` gives the page and the changes of one merge per entry that reads the whole page, in order, whether
/// or not a key that nothing holds is stated fresh. The batches mix keys the page holds, keys an earlier entry of
/// the batch holds, keys nothing holds, and keys that share their first eight bytes with another key, on pages near
/// their interval and byte bounds.
#[test]
fn a_batch_merges_as_its_entries_one_by_one() {
    let mut rng = SplitMix64::new(0x1821_0001);
    let (mut unread, mut read, mut saturations) = (0, 0, 0);
    for case in 0..4000 {
        let limits = Limits {
            intervals: rng.below(4) as usize,
            page_bytes: page_len(rng.below(24) as usize) + rng.below(48) as usize,
        };
        let mut keys: Vec<[u8; 32]> = (0..6).map(|_| key(&mut rng, 0)).collect();
        for at in 0..4 {
            let mut twin = key(&mut rng, 0);
            twin[..8].copy_from_slice(&keys[at][..8]);
            keys.push(twin);
        }
        let drawn = |rng: &mut SplitMix64, count: u64| -> Vec<Entry> {
            (0..count)
                .map(|_| {
                    let low = rng.below(16);
                    (
                        keys[rng.below(keys.len() as u64) as usize],
                        interval(low, low + rng.below(4)),
                    )
                })
                .collect()
        };
        let stored = rng.below(12);
        let page = CoveragePage {
            fence: rng.below(4),
            saturated: rng.below(10) == 0,
            entries: encode_entries(&drawn(&mut rng, stored)),
        };
        let held = |page: &CoveragePage, key: &[u8; 32]| {
            let entries = decode_entries(&page.entries).unwrap();
            entries.iter().any(|(other, _)| other == key)
        };
        let count = rng.below(12);
        let batch = drawn(&mut rng, count);
        let mut expected = Vec::new();
        let mut folded = page.clone();
        for &entry in &batch {
            match held(&folded, &entry.0) {
                true => read += 1,
                false => unread += 1,
            }
            let mut draft = Draft::of(&folded);
            let change = merge(&mut draft, entry, limits, Held::Unread);
            folded = draft.next().over(&folded);
            saturations += usize::from(change == super::Change::Saturated);
            expected.push((entry, change));
        }
        // A key neither the page nor an earlier entry holds is stated fresh, except one in four of them.
        let fresh: Vec<bool> = (batch.iter().enumerate())
            .map(|(at, (key, _))| {
                let earlier = batch[..at].iter().any(|(other, _)| other == key);
                !held(&page, key) && !earlier && rng.below(4) != 0
            })
            .collect();
        let mut changes = Vec::new();
        let merged = merge_each(&page, &batch, &fresh, limits, None, |entry, change| {
            changes.push((entry, change));
        });
        assert_eq!(merged.over(&page), folded, "case {case}");
        assert_eq!(changes, expected, "case {case}");
    }
    assert!(
        unread > 2000 && read > 2000 && saturations > 200,
        "{unread} merges onto a page without the key, {read} with it, {saturations} saturations"
    );
}

#[test]
fn a_write_that_carries_one_key_twice_passes_over_its_page_once() {
    let mut rng = SplitMix64::new(0x0695_0008);
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 20,
    };
    let keys: Vec<[u8; 32]> = (0..8000).map(|_| key(&mut rng, 0)).collect();
    let stored: Vec<Entry> = keys.iter().map(|key| (*key, interval(1, 1))).collect();
    let page = CoveragePage {
        entries: encode_entries(&stored),
        ..CoveragePage::default()
    };
    let pair = [(keys[0], interval(1, 2)), (keys[0], interval(1, 3))];
    let others = keys[1..63].iter().map(|key| (*key, interval(1, 2)));
    let batch: Vec<Entry> = pair.into_iter().chain(others).collect();
    assert_eq!(batch.len(), 64);
    let mut folded = page.clone();
    for &entry in &batch {
        folded = merged(&folded, entry, limits).expect("the page's entries decode");
    }
    let before = ENTRIES_READ.get();
    let next = merge_each(&page, &batch, &[false; 64], limits, None, |_, _| {});
    let visited = ENTRIES_READ.get() - before;
    assert!(
        visited <= 8000 + 64 * 64,
        "{visited} entries visited: one pass over the page's 8,000 entries finds the write's keys, and each \
         merge reads at most the 64 entries of the write"
    );
    assert!(
        matches!(next, super::Next::Edited { .. }),
        "the draft leaves the page's entries in place"
    );
    assert_eq!(next.over(&page), folded);
}

/// `Marks::insert` reports a mark new exactly once, through growth, for marks that repeat and for marks whose
/// probes start in the table's last slots and wrap to its first; the table stays a power of two, at most half full
/// and, past 8 slots, at least a quarter full.
#[test]
fn marks_report_each_mark_new_once() {
    let mut rng = SplitMix64::new(0x1821_0002);
    let mut marks = Marks::default();
    let mut model = BTreeSet::new();
    for round in 0..20_000 {
        let top = match round % 3 {
            0 => rng.below(1 << 12) << 20,
            1 => 0xFFFF_F000 | rng.below(1 << 12),
            _ => rng.next_u64() >> 32,
        };
        let hash = KeyHash(top << 32 | rng.next_u64() >> 32);
        assert_eq!(marks.insert(hash), model.insert(top as u32 | 1), "{round}");
        let slots = marks.slots.len();
        assert!(slots.is_power_of_two() && 2 * marks.len <= slots);
        assert!(
            slots <= (4 * marks.len).max(8),
            "{slots} slots for {}",
            marks.len
        );
    }
    assert_eq!(marks.len, model.len());
    assert!(model.len() > 8000, "{} marks", model.len());
}

/// `Marks::of` sizes the table for the value's entry count and marks every key: a value of 16 keys with 4
/// intervals each has at most 16 marks in the 128 slots that hold 64 marks at half full, and an empty value has no
/// table.
#[test]
fn marks_of_a_value_are_sized_for_its_entries() {
    let mut rng = SplitMix64::new(0x1821_0003);
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 20,
    };
    let coverage = Coverage::new(PAGES, limits);
    let keys: Vec<[u8; 32]> = (0..16).map(|_| key(&mut rng, 0)).collect();
    let entries: Vec<Entry> = (keys.iter())
        .flat_map(|key| (0..4).map(|i| (*key, interval(10 * i, 10 * i + 1))))
        .collect();
    let value = CoveragePage {
        entries: encode_entries(&entries),
        ..CoveragePage::default()
    };
    let mut marks = Marks::of(&value, &coverage);
    let built = (marks.len, marks.slots.len());
    assert!(built.0 <= 16 && built.1 == 128, "{built:?}");
    for key in &keys {
        assert!(!marks.insert(coverage.hash(key)));
    }
    assert_eq!((marks.len, marks.slots.len()), built);
    let empty = Marks::of(&CoveragePage::default(), &coverage);
    assert_eq!((empty.len, empty.slots.len()), (0, 0));
}

#[test]
fn a_page_write_merges_its_entries_in_order() {
    let mut rng = SplitMix64::new(0x1291_0001);
    for case in 0..400 {
        let intervals = 1 + rng.below(3) as usize;
        let shard = ShardRecord {
            page_cap: NonZeroU32::new(page_len(4 + rng.below(12) as usize) as u32).unwrap(),
            ..record()
        };
        let limits = Limits {
            intervals,
            page_bytes: shard.page_cap.get() as usize,
        };
        let store = Shared::new();
        let mut client = client(&store);
        client.create_shard(shard).unwrap();
        let mut fencing = Fencing::new(&shard, &session_at(3, 0), intervals).unwrap();
        for at in 0..shard.pages.get() {
            assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
        }
        let keys: Vec<[u8; 32]> = (0..3)
            .map(|_| key_among(&mut rng, shard.pages, 1))
            .collect();
        for round in 0..4 {
            let batch: Vec<Entry> = (0..1 + rng.below(6))
                .map(|_| {
                    let low = rng.below(16);
                    let key = keys[rng.below(keys.len() as u64) as usize];
                    (key, interval(low, low + rng.below(4)))
                })
                .collect();
            let basis = fencing.known(1).unwrap().value().clone();
            if rng.below(2) == 0 {
                let low = rng.below(16);
                fencing.hold((keys[0], interval(low, low + rng.below(8))));
            }
            let expected = (batch.iter())
                .try_fold(basis, |page, &entry| decoded_merge(&page, entry, limits))
                .unwrap();
            assert_eq!(fencing.cover_page(&mut client, &batch), Ok(Progress::Done));
            assert_eq!(page(&store, 1), expected, "case {case} round {round}");
            let coverage = fencing.coverage().unwrap();
            if expected.saturated {
                assert!(coverage.covers(&keys[0], CacheVersion(u64::MAX)));
            }
            for (key, interval) in decode_entries(&expected.entries).unwrap() {
                let (low, high) = (interval.low().0, interval.high().0);
                assert!((low..=high).all(|version| coverage.covers(&key, CacheVersion(version))));
            }
        }
    }
}

#[test]
fn stale_checkpoint_attempt_after_ack_loses_its_units_and_resurrects_nothing() {
    use crate::failover::records::{Layout, NamedCheckpoint, UNIT_ENTRIES};
    use crate::storage::checkpoint::tests::Inline;
    use crate::storage::checkpoint::{Checkpoint, SlotReader, UNIT_LEN, encode};
    use crate::storage::recovery::capture_tests::{entry, limits};
    use crate::storage::{EngineBudget, GuardedLoad, IO_UNIT, LoadRefusal, record::Crc32c};

    let crc = Crc32c::detect();
    let shard = record();
    let session = session_at(3, 0);
    let mut rng = SplitMix64::new(0x1294_0004);
    let invalidated = key_among(&mut rng, shard.pages, 1);
    let entries = |capture: u32| -> Vec<_> {
        (0..2 * UNIT_ENTRIES as usize + 5)
            .map(|at| {
                let mut entry = entry(at, capture, 8 * at as u64);
                // The reader withholds an entry of a session it does not admit.
                entry.session = session.get();
                if at == 0 && capture == 1 {
                    entry.key = invalidated;
                    entry.version = 5;
                }
                entry
            })
            .collect()
    };
    let at = |capture| Checkpoint {
        shard: shard.shard,
        session: session.get(),
        capture,
    };
    for stale in [0, 1, 2] {
        let store = Shared::new();
        let mut client = client(&store);
        client.create_shard(shard).unwrap();
        let mut fencing = Fencing::new(&shard, &session, 2).unwrap();
        for page in 0..shard.pages.get() {
            assert_eq!(fencing.fence(&mut client, page), Ok(Progress::Done));
        }
        let first = encode(crc, at(1), &entries(1), u32::MAX).unwrap();
        let entry = (invalidated, interval(5, 5));
        let page = page_of(&invalidated, shard.pages);
        assert_eq!(
            fencing.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
        let third = encode(crc, at(3), &entries(3), u32::MAX).unwrap();
        let layout = Layout {
            units: crate::failover::records::FIRST_SLOT_UNIT + 3 * third.len() as u64,
            slots: 3,
            slot_units: third.len() as u32,
            entries: 3 * UNIT_ENTRIES as u32,
        };
        let mut image = vec![0; layout.units as usize * IO_UNIT];
        let start = crate::failover::records::FIRST_SLOT_UNIT as usize * IO_UNIT;
        for (unit, bytes) in third.iter().enumerate() {
            image[start + unit * UNIT_LEN..start + (unit + 1) * UNIT_LEN]
                .copy_from_slice(&bytes[..]);
        }
        for unit in 1..=stale {
            image[start + unit * UNIT_LEN..start + (unit + 1) * UNIT_LEN]
                .copy_from_slice(&first[unit][..]);
        }
        drop(fencing);
        let named = NamedCheckpoint {
            slot: 0,
            session: session.get(),
            capture: 3,
            units: third.len() as u32,
        };
        let limits = crate::storage::LoadLimits {
            payload_end: 8 * 100,
            slot_count: 100,
            n_max: 100,
            ..limits()
        };
        let mut reader = SlotReader::new(
            crc,
            &layout,
            shard.shard,
            (named, 0, &[]),
            session.get(),
            (limits, &EngineBudget::unlimited()),
            crate::storage::recovery::checkpoint_tests::routing(4),
        )
        .unwrap();
        while !reader.done() {
            let Some(range) = reader.next_read() else {
                unreachable!("a reader whose jobs ran and that is not done issues a read");
            };
            let begin = range.start() as usize;
            reader.complete(range, &image[begin..begin + range.byte_len() as usize]);
        }
        let load = reader.load();
        if stale == 0 {
            assert_eq!(
                (load.load(), load.damage),
                (GuardedLoad::Warm(entries(3)), None),
                "control: with no stale attempt the reused slot loads warm without the invalidated key"
            );
            continue;
        }
        let damaged = load.damage.clone().expect("a stale unit is damage");
        assert_eq!(
            (damaged.alarm(), damaged.failed),
            (LoadRefusal::StaleWrite, (1..=stale as u32).collect()),
            "{stale} stale attempts: the reader names each stale unit"
        );
        assert_eq!(
            load.load(),
            GuardedLoad::Warm(entries(3)[stale * UNIT_ENTRIES as usize..].to_vec()),
            "{stale} stale attempts: every entry of the intact units loads and the invalidated entry is not resurrected"
        );
        let pages: Vec<CoveragePage> = (0..shard.pages.get())
            .map(|at| crate::storage::store_tests::page(&store, at))
            .collect();
        let coverage = Coverage::of_pages(shard.pages, &pages);
        assert!(
            coverage.covers(&invalidated, CacheVersion(5)),
            "{stale} stale attempts: the invalidation on page {page} stays covered"
        );
    }
}

#[test]
fn successor_bytes_is_at_least_the_heap_of_a_coverage_built_afresh_from_the_same_pages() {
    let mut rng = SplitMix64::new(0x1695);
    let one = NonZeroU16::MIN;
    let limits = Limits {
        intervals: 4,
        page_bytes: 1 << 16,
    };
    let mut live = Coverage::of_pages(one, &[CoveragePage::default()]);
    let mut value = CoveragePage::default();
    for _ in 0..14 {
        let entry = (key_among(&mut rng, one, 0), interval(0, 0));
        live.insert(entry);
        value = merged(&value, entry, limits).unwrap();
    }
    let fresh = Coverage::of_pages(one, &[value]);
    assert!(
        live.heap_bytes() < fresh.heap_bytes(),
        "fourteen single adds"
    );
    assert_eq!(live.successor_bytes(14, false), fresh.heap_bytes());

    let mut grown = fresh.clone();
    grown.saturate(0);
    let page = CoveragePage {
        saturated: true,
        ..CoveragePage::default()
    };
    let refenced = Coverage::of_pages(one, &[page]);
    assert!(
        refenced.heap_bytes() < grown.heap_bytes(),
        "a saturated page"
    );
    assert_eq!(grown.successor_bytes(0, true), grown.heap_bytes());
    assert_eq!(grown.successor_bytes(0, false), refenced.heap_bytes());
}

fn reserved(entries: usize) -> usize {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let mut coverage = Coverage::new(NonZeroU16::MAX, limits);
    coverage.reserve(entries);
    coverage.heap_bytes()
}

#[test]
fn loaded_within_is_the_most_entries_one_reservation_holds_within_the_bytes() {
    let vectors = usize::from(u16::MAX) * (size_of::<usize>() + size_of::<bool>());
    assert_eq!((GROUP_BYTES, vectors), (392, 589_815));
    for (groups, entries) in [(2, 13), (4, 27), (1 << 19, 3_670_015)] {
        let bytes = vectors + groups * GROUP_BYTES;
        assert_eq!(
            (loaded_within(bytes), loaded_within(2 * bytes - vectors - 1)),
            (entries, entries),
            "{groups} groups"
        );
        assert_eq!(reserved(entries), bytes, "{groups} groups hold {entries}");
        let doubled = vectors + 2 * groups * GROUP_BYTES;
        assert_eq!(reserved(entries + 1), doubled, "{groups} groups");
    }
    assert_eq!(loaded_within(vectors + 2 * GROUP_BYTES - 1), 0);
    assert_eq!(loaded_within(0), 0);
}

fn one_entry_past_the_count_passes_the_bytes(load: fn(&mut Coverage, usize)) {
    let limits = Limits {
        intervals: 4,
        page_bytes: usize::MAX,
    };
    let vectors = usize::from(u16::MAX) * (size_of::<usize>() + size_of::<bool>());
    let bytes = vectors + 2 * GROUP_BYTES;
    let mut coverage = Coverage::new(NonZeroU16::MAX, limits);
    load(&mut coverage, loaded_within(bytes) + 1);
    assert!(
        coverage.heap_bytes() > bytes,
        "one entry past the count passes the bytes"
    );
}

#[test]
fn one_reservation_of_an_entry_past_the_count_passes_the_bytes() {
    one_entry_past_the_count_passes_the_bytes(|coverage, entries| coverage.reserve(entries));
}

#[test]
#[should_panic(expected = "one entry past the count passes the bytes")]
fn negative_control_entries_added_one_at_a_time_fill_the_table_one_past_the_count() {
    one_entry_past_the_count_passes_the_bytes(|coverage, entries| {
        let mut rng = SplitMix64::new(0x5eed);
        for _ in 0..entries {
            coverage.insert((key_among(&mut rng, NonZeroU16::MAX, 0), interval(1, 1)));
        }
    });
}

#[test]
fn admits_with_equals_admission_by_the_coverage_that_took_the_entry() {
    let mut rng = SplitMix64::new(0x2695);
    let (mut contained, mut folded, mut saturating, mut admitted_above) = (0, 0, 0, 0);
    for case in 0..256 {
        let limits = Limits {
            intervals: 1 + (rng.next_u64() % 4) as usize,
            page_bytes: page_len(3 + (rng.next_u64() % 6) as usize),
        };
        let mut coverage = Coverage::new(PAGES, limits);
        let keys: Vec<_> = (0..4).map(|_| key(&mut rng, 0)).collect();
        for _ in 0..12 {
            let low = rng.next_u64() % 12;
            let asked = interval(low, low + rng.next_u64() % 4);
            let entry = (keys[(rng.next_u64() % 4) as usize], asked);
            let mut next = coverage.clone();
            next.add(entry.0, entry.1);
            for version in 0..=20 {
                let version = CacheVersion(version);
                let admits = !next.excludes(&entry.0, version);
                assert_eq!(
                    coverage.admits_with(entry, version),
                    admits,
                    "case {case}: {entry:?} over {:?}, version {version:?}",
                    coverage.intervals_of(&entry.0)
                );
                admitted_above += usize::from(admits && version > asked.high());
            }
            let before = coverage.intervals_of(&entry.0);
            contained += usize::from(next == coverage && !coverage.saturated[0]);
            folded += usize::from(before.len() > 1 && next.intervals_of(&entry.0).len() == 1);
            saturating += usize::from(next.saturated[0] && !coverage.saturated[0]);
            coverage = next;
        }
    }
    assert!(
        contained > 0 && folded > 0 && saturating > 0 && admitted_above > 0,
        "the cases reach {contained} contained entries, {folded} folds, {saturating} saturations and \
         {admitted_above} admitted versions above an interval"
    );
}

#[test]
fn a_fencing_changes_its_coverage_in_a_copy_while_a_clone_of_its_pointer_lives_and_in_place_once_none_does()
 {
    use std::sync::Arc;
    let mut rng = SplitMix64::new(0x5A7E);
    let pages = record().pages;
    let keys = [0, 1, 2].map(|_| key_among(&mut rng, pages, 0));
    let store = Shared::new();
    let mut host = client(&store);
    host.create_shard(record()).unwrap();
    let mut fencing = Fencing::new(&record(), &session_at(3, 0), 4).unwrap();
    for at in 0..pages.get() {
        assert_eq!(fencing.fence(&mut host, at), Ok(Progress::Done));
    }
    let first = fencing.cover_page(&mut host, &[(keys[0], interval(1, 2))]);
    assert_eq!(first, Ok(Progress::Done));
    let source = Arc::clone(fencing.shared().expect("every page is fenced"));
    let table = Arc::as_ptr(&source);
    fencing.hold((keys[1], interval(3, 3)));
    let own = fencing.shared().expect("every page is fenced");
    assert!(
        !std::ptr::eq(Arc::as_ptr(own), table),
        "the change lands in a copy"
    );
    assert!(own.covers(&keys[0], CacheVersion(1)) && own.covers(&keys[1], CacheVersion(3)));
    assert!(
        source.covers(&keys[0], CacheVersion(1)) && !source.covers(&keys[1], CacheVersion(3)),
        "the clone reads the table as it stood"
    );
    drop(source);
    let kept = Arc::as_ptr(fencing.shared().expect("every page is fenced"));
    let third = fencing.cover_page(&mut host, &[(keys[2], interval(4, 4))]);
    assert_eq!(third, Ok(Progress::Done));
    let own = fencing.shared().expect("every page is fenced");
    assert!(
        std::ptr::eq(Arc::as_ptr(own), kept),
        "the change lands in place"
    );
    assert!(own.covers(&keys[2], CacheVersion(4)));
}

/// A key of `pages` pages, two or more, whose first page is `first` and whose second page is `second`, another page.
fn key_beside(rng: &mut SplitMix64, pages: NonZeroU16, first: u16, second: u16) -> [u8; 32] {
    let mut key = key_among(rng, pages, first);
    let (pages, others) = (u64::from(pages.get()), u64::from(pages.get()) - 1);
    let past = (u64::from(second) + pages - u64::from(first)) % pages;
    let word = rng.next_u64() / others * others + past - 1;
    key[8..16].copy_from_slice(&word.to_le_bytes());
    key
}

/// With 4 pages, a key whose first eight bytes read 6 and whose next eight read 5 has the first page `6 mod 4`,
/// page 2, and its second page lies `1 + 5 mod 3`, three pages, past it: page 1.
#[test]
fn the_second_page_of_a_key_lies_one_to_b_less_one_pages_past_its_first() {
    let key = |head: u64, word: u64| {
        let mut key = [0xA5; 32];
        key[..8].copy_from_slice(&head.to_le_bytes());
        key[8..16].copy_from_slice(&word.to_le_bytes());
        key
    };
    let pages = |count: u16| NonZeroU16::new(count).unwrap();
    assert_eq!(pages_of(&key(6, 5), pages(4)), [2, 1]);
    // 2^64 - 1 is a multiple of 3, so the second page is the one past the first, and the one past page 3 is page 0.
    assert_eq!(pages_of(&key(7, u64::MAX), pages(4)), [3, 0]);
    assert_eq!(pages_of(&key(2_399, 2_398), pages(2_400)), [2_399, 2_398]);
    assert_eq!(pages_of(&key(6, 5), pages(2)), [0, 1]);
    assert_eq!(pages_of(&key(7, 4), pages(2)), [1, 0]);
    assert_eq!(pages_of(&key(6, 5), pages(1)), [0, 0]);
    let mut rng = SplitMix64::new(0x7A61);
    for count in [2, 3, 430, 2_400, u16::MAX] {
        for _ in 0..512 {
            let key = key(rng.next_u64(), rng.next_u64());
            let [first, second] = pages_of(&key, pages(count));
            assert_eq!(first, page_of(&key, pages(count)));
            assert!(
                second < count && second != first,
                "{count} pages: {first} and {second}"
            );
        }
    }
}

/// Four pages of two entries each. A key that holds no interval takes its first page at equal counts and its
/// second where that one holds fewer intervals, so eight keys that all name page 0 fill the four pages evenly, and
/// the ninth saturates page 0. The saturated page then blocks every version of each key that names it, the six
/// keys whose intervals lie on their other page among them; their entries stay held.
#[test]
fn a_key_takes_the_lighter_of_its_two_pages_and_a_saturated_page_blocks_each_key_that_names_it() {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(2),
    };
    let mut rng = SplitMix64::new(0x7A64);
    let mut coverage = Coverage::lighter(PAGES, limits);
    let pages: [(u16, u16); 9] = [
        (0, 1),
        (0, 2),
        (0, 3),
        (1, 0),
        (0, 1),
        (0, 2),
        (0, 1),
        (0, 3),
        (0, 1),
    ];
    let keys = pages.map(|(first, second)| key_beside(&mut rng, PAGES, first, second));
    let counts = [
        [1, 0, 0, 0],
        [1, 0, 1, 0],
        [1, 0, 1, 1],
        [1, 1, 1, 1],
        [2, 1, 1, 1],
        [2, 1, 2, 1],
        [2, 2, 2, 1],
        [2, 2, 2, 2],
    ];
    for (key, on_page) in keys.iter().zip(counts) {
        coverage.add(*key, interval(5, 9));
        assert_eq!(coverage.on_page, on_page);
    }
    assert_eq!(coverage.saturated, [false; 4]);
    coverage.add(keys[8], interval(5, 9));
    assert_eq!(coverage.saturated, [true, false, false, false]);
    assert_eq!(coverage.on_page, [0, 2, 2, 2]);
    let mut held: Vec<Entry> = [1, 2, 3, 5, 6, 7]
        .map(|at| (keys[at], interval(5, 9)))
        .to_vec();
    held.sort_unstable();
    assert_eq!(coverage.entries(), held);
    for key in &keys {
        assert!(coverage.covers(key, CacheVersion(1)) && coverage.excludes(key, CacheVersion(0)));
    }
    let apart = key_beside(&mut rng, PAGES, 1, 2);
    assert!(
        !coverage.covers(&apart, CacheVersion(1)) && !coverage.excludes(&apart, CacheVersion(0))
    );
    coverage.add(keys[1], interval(20, 21));
    assert_eq!(coverage.on_page, [0, 2, 2, 2]);
}

/// A page value is absorbed where each of its keys names the page as its first or its second page.
#[test]
fn a_lighter_coverage_absorbs_a_key_on_either_of_its_pages_and_on_no_other() {
    let limits = Limits {
        intervals: 2,
        page_bytes: 1 << 20,
    };
    let mut rng = SplitMix64::new(0x7A63);
    let held = (key_beside(&mut rng, PAGES, 1, 3), interval(1, 2));
    let value = CoveragePage {
        entries: encode_entries(&[held]),
        ..CoveragePage::default()
    };
    for page in [0, 2, PAGES.get()] {
        let mut coverage = Coverage::lighter(PAGES, limits);
        assert!(!coverage.absorb(page, &value), "page {page}");
        assert_eq!(coverage, Coverage::lighter(PAGES, limits));
    }
    for page in [1, 3] {
        let mut coverage = Coverage::lighter(PAGES, limits);
        assert!(coverage.absorb(page, &value), "page {page}");
        assert!(coverage.covers(&held.0, CacheVersion(2)));
        let mut on_page = [0; 4];
        on_page[usize::from(page)] = 1;
        assert_eq!(coverage.on_page, on_page);
        coverage.add(held.0, interval(7, 8));
        on_page[usize::from(page)] = 2;
        assert_eq!(
            coverage.on_page, on_page,
            "the key's next interval joins it"
        );
    }
}

/// LighterModel stores an interval antichain for each key and the page that took the key's first interval, which
/// takes each later one, and tracks each page's interval count and the saturated pages.
struct LighterModel {
    limits: Limits,
    keys: BTreeMap<[u8; 32], BTreeSet<Interval>>,
    lain: BTreeMap<[u8; 32], u16>,
    on_page: Vec<usize>,
    saturated: Vec<bool>,
}

impl LighterModel {
    fn new(limits: Limits) -> Self {
        let pages = usize::from(PAGES.get());
        Self {
            limits,
            keys: BTreeMap::new(),
            lain: BTreeMap::new(),
            on_page: vec![0; pages],
            saturated: vec![false; pages],
        }
    }

    fn blocked(&self, key: &[u8; 32]) -> bool {
        let [first, second] = pages_of(key, PAGES);
        self.saturated[usize::from(first)] || self.saturated[usize::from(second)]
    }

    fn add(&mut self, key: [u8; 32], interval: Interval) {
        if self.blocked(&key) {
            return;
        }
        let [first, second] = pages_of(&key, PAGES);
        let page = match self.lain.get(&key) {
            Some(page) => *page,
            None if self.on_page[usize::from(second)] < self.on_page[usize::from(first)] => second,
            None => first,
        };
        self.add_on(page, key, interval);
    }

    fn add_on(&mut self, page: u16, key: [u8; 32], interval: Interval) {
        let at = usize::from(page);
        if self.saturated[at] {
            return;
        }
        assert_eq!(*self.lain.entry(key).or_insert(page), page);
        let held = self.keys.entry(key).or_default();
        if held.iter().any(|other| interval.within(*other)) {
            return;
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
            self.saturate(page);
        }
    }

    fn saturate(&mut self, page: u16) {
        let at = usize::from(page);
        if !self.saturated[at] {
            self.saturated[at] = true;
            self.on_page[at] = 0;
            self.keys.retain(|key, _| self.lain[key] != page);
        }
    }

    fn covers(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.blocked(key)
            || (self.keys.get(key))
                .is_some_and(|held| held.iter().any(|interval| interval.contains(version)))
    }

    fn entries(&self) -> Vec<Entry> {
        self.keys
            .iter()
            .flat_map(|(key, held)| held.iter().map(|&interval| (*key, interval)))
            .collect()
    }
}

#[test]
fn a_lighter_coverage_matches_a_set_model_through_growth_removal_and_saturation() {
    let mut rng = SplitMix64::new(0x1289_0007);
    let (mut on_second, mut held_beside_a_saturated_page, mut saturations) = (0, 0, 0);
    for case in 0..48 {
        let limits = Limits {
            intervals: 1 + rng.below(3) as usize,
            page_bytes: page_len([6, 40, 160, 4096][rng.below(4) as usize]),
        };
        let mut coverage = Coverage::lighter(PAGES, limits);
        let mut model = LighterModel::new(limits);
        let keys: Vec<[u8; 32]> = (0..240).map(|n| key(&mut rng, n % PAGES.get())).collect();
        for step in 0..1500 {
            if rng.below(40) == 0 {
                let page = rng.below(u64::from(PAGES.get())) as u16;
                // A page's value holds keys that name the page, and no key whose other page took an interval of it.
                let entries: Vec<Entry> = (0..rng.below(6))
                    .filter_map(|_| {
                        let low = rng.below(48);
                        let past = 1 + rng.below(u64::from(PAGES.get()) - 1) as u16;
                        let key = match rng.below(3) {
                            0 => key(&mut rng, page),
                            1 => key_beside(&mut rng, PAGES, (page + past) % PAGES.get(), page),
                            _ => keys[rng.below(keys.len() as u64) as usize],
                        };
                        let lain = model.lain.get(&key);
                        let fits = pages_of(&key, PAGES).contains(&page)
                            && lain.is_none_or(|on| *on == page);
                        fits.then(|| (key, interval(low, low + rng.below(4))))
                    })
                    .collect();
                let saturated = rng.below(8) == 0;
                let held = if saturated { &[][..] } else { &entries[..] };
                let value = CoveragePage {
                    fence: 0,
                    saturated,
                    entries: encode_entries(held),
                };
                assert!(coverage.absorb(page, &value), "case {case} step {step}");
                if saturated {
                    model.saturate(page);
                } else {
                    for (key, interval) in entries {
                        model.add_on(page, key, interval);
                    }
                }
            } else {
                let key = keys[rng.below(keys.len() as u64) as usize];
                let low = rng.below(48);
                let entry = interval(low, low + rng.below(6));
                let mut next = coverage.clone();
                next.add(key, entry);
                for version in [0, 7, 23, 47, 53].map(CacheVersion) {
                    assert_eq!(
                        coverage.admits_with((key, entry), version),
                        !next.excludes(&key, version),
                        "case {case} step {step}"
                    );
                }
                coverage = next;
                model.add(key, entry);
            }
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
                    for version in [0, 7, 23, 47, 53].map(CacheVersion) {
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
        for key in model.keys.keys() {
            on_second += usize::from(model.lain[key] != page_of(key, PAGES));
            held_beside_a_saturated_page += usize::from(model.blocked(key));
        }
        saturations += model
            .saturated
            .iter()
            .filter(|&&saturated| saturated)
            .count();
    }
    assert!(
        on_second > 0 && held_beside_a_saturated_page > 0 && saturations > 0,
        "the cases end with {on_second} keys on their second page, {held_beside_a_saturated_page} keys held \
         beside a saturated page and {saturations} saturated pages"
    );
}

/// 2,400 pages of 85 entries take nine tenths of their room in evenly spread keys of one entry each with no page
/// saturated where each key lies on the lighter of its two pages: the fullest page then stands a few entries above
/// the mean at any count (Berenbrink, Czumaj, Steger and Vöcking, *Balanced Allocations: The Heavily Loaded
/// Case*, SIAM J. Comput. 35(6), 2006). On first pages alone the fullest page stands about `sqrt(2 m ln B)`
/// above a mean of `m`, 34 entries above the 76.5 of these keys, so a page saturates inside them.
#[test]
fn evenly_spread_keys_fill_nine_tenths_of_a_room_on_lighter_pages_and_saturate_a_first_page() {
    const WIDE: NonZeroU16 = NonZeroU16::new(2_400).unwrap();
    const KEYS: usize = 2_400 * 85 * 9 / 10;
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(85),
    };
    let mut rng = SplitMix64::new(0x7A62);
    let mut lighter = Coverage::lighter(WIDE, limits);
    let mut first = Coverage::new(WIDE, limits);
    for _ in 0..KEYS {
        let mut key = [0; 32];
        for word in key.as_chunks_mut::<8>().0 {
            *word = rng.next_u64().to_le_bytes();
        }
        lighter.add(key, interval(1, 1));
        first.add(key, interval(1, 1));
    }
    assert_eq!(lighter.saturated_pages, 0);
    assert_eq!(lighter.on_page.iter().sum::<usize>(), KEYS);
    assert!(first.saturated_pages > 0);
}
