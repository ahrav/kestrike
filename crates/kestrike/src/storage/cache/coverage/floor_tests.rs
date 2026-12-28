//! A coverage write under a floor excludes every version that the page it replaces excluded, raises the floor no
//! further than the page's bound requires, and saturates only where the entries that end at `u64::MAX` alone pass
//! the bound.

use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::floor::{EVERY_VERSION, floored};
use super::tests::{interval, key_among};
use super::{Entry, Limits, decode_entries, encode_entries, merged, page_len};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

const PAGES: NonZeroU16 = NonZeroU16::new(1).unwrap();

/// The limits of a page that holds `entries` entries and keeps two intervals of one key.
fn limits(entries: usize) -> Limits {
    Limits {
        intervals: 2,
        page_bytes: page_len(entries),
    }
}

fn page(entries: &[Entry]) -> CoveragePage {
    CoveragePage {
        fence: 7,
        saturated: false,
        entries: encode_entries(entries),
    }
}

fn key(n: u8) -> [u8; 32] {
    [n; 32]
}

/// Whether `page` under `floor` excludes `version` of `key`, by the rule of `Coverage::excludes` with the floor
/// beside the saturation: a version at or below a nonzero floor, a version in an interval of the key, and version
/// 0 while the page holds an interval of the key.
fn excludes(page: &CoveragePage, floor: CacheVersion, key: &[u8; 32], version: u64) -> bool {
    let held = decode_entries(&page.entries).expect("a written page decodes");
    let in_entry = |(of, interval): &Entry| {
        of == key && (version == 0 || interval.contains(CacheVersion(version)))
    };
    page.saturated
        || (floor != CacheVersion(0) && CacheVersion(version) <= floor)
        || held.iter().any(in_entry)
}

/// Three entries fill the page, with high ends 5, 9 and 7. A fourth, which `merged` answers with a saturated
/// page, leaves the floor at 5, the least high end, and the page holds the three entries above it in their order.
#[test]
fn a_write_past_the_bound_raises_the_floor_to_the_least_high_end_and_keeps_the_entries_above_it() {
    let held = page(&[
        (key(1), interval(1, 5)),
        (key(2), interval(1, 9)),
        (key(3), interval(1, 7)),
    ]);
    let fourth = (key(4), interval(1, 12));
    let saturating = merged(&held, fourth, limits(3)).unwrap();
    assert!(saturating.saturated && saturating.entries.is_empty());
    let above = page(&[
        (key(2), interval(1, 9)),
        (key(3), interval(1, 7)),
        (key(4), interval(1, 12)),
    ]);
    assert_eq!(
        floored(&held, CacheVersion(0), fourth, limits(3)),
        Some((above, CacheVersion(5)))
    );
}

/// A floor of 0 excludes nothing. The entry `0..=0` that leaves a full page leaves under a floor of 1, which
/// still excludes version 0 of its key.
#[test]
fn an_entry_that_leaves_at_a_high_end_of_zero_leaves_under_a_floor_of_one() {
    let held = page(&[(key(1), interval(0, 0))]);
    let (value, floor) =
        floored(&held, CacheVersion(0), (key(2), interval(3, 3)), limits(1)).unwrap();
    assert!(excludes(&value, floor, &key(1), 0));
    assert_eq!(
        (value, floor),
        (page(&[(key(2), interval(3, 3))]), CacheVersion(1))
    );
}

/// No floor below `u64::MAX` excludes an interval that ends there, so a page of one entry that holds such an
/// interval and takes a second one is written saturated, with no entry.
#[test]
fn a_page_that_intervals_ending_at_the_last_version_fill_saturates() {
    let held = page(&[(key(1), interval(1, u64::MAX))]);
    let second = (key(2), interval(6, u64::MAX));
    let saturated = CoveragePage {
        fence: 7,
        saturated: true,
        entries: Vec::new(),
    };
    assert_eq!(
        floored(&held, CacheVersion(4), second, limits(1)),
        Some((saturated, EVERY_VERSION))
    );
}

/// The floor 9 already excludes `1..=1` and `1..=9` of every key, so neither takes an entry of a page with room
/// for it.
#[test]
fn an_entry_at_or_below_the_floor_changes_nothing() {
    let held = page(&[(key(2), interval(1, 12))]);
    for high in [1, 9] {
        let below = (key(5), interval(1, high));
        assert_eq!(
            floored(&held, CacheVersion(9), below, limits(2)),
            Some((held.clone(), CacheVersion(9))),
            "high end {high}"
        );
    }
}

/// The floor and the page reach the write as two values. A page whose least high end, 3, lies below the floor it
/// is given, 10, takes a third entry under that floor: the returned floor stays 10, which excludes versions 4
/// through 10 as before, and the two entries above it stay.
#[test]
fn a_page_with_an_entry_below_its_floor_keeps_the_floor() {
    let held = page(&[(key(1), interval(1, 3)), (key(2), interval(1, 20))]);
    let third = (key(3), interval(1, 30));
    let above = page(&[(key(2), interval(1, 20)), (key(3), interval(1, 30))]);
    assert_eq!(
        floored(&held, CacheVersion(10), third, limits(2)),
        Some((above, CacheVersion(10)))
    );
}

/// Over seeded runs of writes to one page of one to six entries: the written page encodes within its bound, the
/// floor never falls, the page and floor exclude version 0 and both ends of every interval written so far, a
/// floor one lower would leave the page above its bound, and a write that `merged` keeps within the bound is
/// `merged`'s value under the unchanged floor.
#[test]
fn every_write_keeps_the_exclusions_it_replaces_within_the_bound_under_the_least_floor() {
    let mut rng = SplitMix64::new(0x0f1f_0075);
    for case in 0..256 {
        let room = 1 + rng.below(6) as usize;
        let limits = limits(room);
        let unbounded = Limits {
            page_bytes: usize::MAX,
            ..limits
        };
        let keys: Vec<[u8; 32]> = (0..12).map(|_| key_among(&mut rng, PAGES, 0)).collect();
        let (mut value, mut floor) = (CoveragePage::default(), CacheVersion(0));
        let mut written: Vec<Entry> = Vec::new();
        for write in 0..48 {
            let at = format!("case {case}, write {write}");
            let low = rng.below(40);
            let high = match rng.below(16) {
                0 => u64::MAX,
                _ => low + rng.below(8),
            };
            let entry = (keys[rng.below(12) as usize], interval(low, high));
            let whole = merged(&value, entry, unbounded).unwrap();
            let within = merged(&value, entry, limits).unwrap();
            let (next, raised) = floored(&value, floor, entry, limits).unwrap();
            written.push(entry);
            assert!(next.encoded_len() <= limits.page_bytes, "{at}");
            assert!(raised >= floor, "{at}");
            for (of, held) in &written {
                for version in [0, held.low().0, held.high().0] {
                    assert!(excludes(&next, raised, of, version), "{at}: {version}");
                }
            }
            if raised > floor {
                let lower = raised.0 - 1;
                let held = decode_entries(&whole.entries).unwrap();
                let above = |(_, held): &&Entry| lower == 0 || held.high().0 > lower;
                assert!(held.iter().filter(above).count() > room, "{at}");
            }
            let below = floor != CacheVersion(0) && CacheVersion(high) <= floor;
            if !within.saturated && !below {
                assert_eq!((&next, raised), (&within, floor), "{at}");
            }
            (value, floor) = (next, raised);
        }
    }
}
