//! [`Window::merged`], [`Window::excludes`] and [`Window::succeeds`] against the purges themselves, against the page
//! [`merged`] writes and against the coverage of that page.
//!
//! Past the bound the purges of a history are the oracle: a version of a key is excluded exactly when a purge of
//! the key contains it, or, for version 0, when the key has a purge, and a window may exclude more only at or below
//! its floor. Within the bound the references are the page [`merged`] writes and that page's [`Coverage`]. The
//! hand-worked cases state each floor, each kept entry and each successor's verdict from the high ends of their
//! purges.

use std::num::NonZeroU16;

use super::window::Window;
use super::{Coverage, Entry, Interval, Limits, decode_entries, encode_entries, merged, page_len};
use crate::failover::records::{CoveragePage, SuccessorRule};
use crate::storage::CacheVersion;
use crate::storage::seeded::SplitMix64;

fn key(n: u64) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key[8..16].copy_from_slice(&n.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    key
}

fn purge(n: u64, low: u64, high: u64) -> Entry {
    let interval = Interval::new(CacheVersion(low), CacheVersion(high)).expect("low <= high");
    (key(n), interval)
}

/// The bounds of a page that takes `room` entries.
fn limits(room: usize, intervals: usize) -> Limits {
    Limits {
        intervals,
        page_bytes: page_len(room),
    }
}

fn empty() -> Window {
    Window {
        floor: None,
        page: CoveragePage::default(),
    }
}

fn written(window: &Window, entry: Entry, limits: Limits) -> Window {
    window.merged(entry, limits).expect("the page decodes")
}

/// Whether `purges` exclude `version` of `key`.
fn purged(purges: &[Entry], key: &[u8; 32], version: CacheVersion) -> bool {
    (purges.iter().filter(|(of, _)| of == key))
        .any(|(_, interval)| version == CacheVersion(0) || interval.contains(version))
}

/// Within the bound a window is the page: four keys of at most four intervals each never pass sixteen entries, so
/// every write returns the page [`merged`] writes and no floor, and the window excludes exactly the versions that
/// the coverage of that page excludes, of the four keys and of a key with no purge. A window that dropped or
/// reordered an entry within the bound would differ from that page, and one that judged version 0 or an interval's
/// ends by another rule would differ from that coverage.
#[test]
fn within_the_bound_a_window_is_the_page_merged_writes_and_excludes_what_its_coverage_excludes() {
    let limits = limits(16, 4);
    let mut rng = SplitMix64::new(0x77_1D);
    let (mut window, mut page) = (empty(), CoveragePage::default());
    for _ in 0..400 {
        let low = rng.below(60);
        let entry = purge(rng.below(4), low, low + rng.below(6));
        page = merged(&page, entry, limits).expect("the page decodes");
        window = written(&window, entry, limits);
        assert!(!page.saturated, "premise: the page stays within its bound");
        assert_eq!((window.floor, &window.page), (None, &page));
        // One page takes every key, so the coverage of this page is the coverage of its shard.
        let coverage = Coverage::of_pages(NonZeroU16::MIN, std::slice::from_ref(&page));
        for n in 0..=4 {
            for version in (0..=70).map(CacheVersion) {
                assert_eq!(
                    window.excludes(&key(n), version),
                    coverage.excludes(&key(n), version),
                    "key {n} at {version:?}"
                );
            }
        }
    }
    let torn = Window {
        floor: None,
        page: CoveragePage {
            entries: vec![0; 47],
            ..CoveragePage::default()
        },
    };
    assert_eq!(torn.merged(purge(1, 1, 1), limits), None);
}

/// A page of three entries. The fourth purge leaves high ends 5, 9, 7 and 8, so the write drops the 5 and the floor
/// is 5. The fifth purge ends at 6, the lowest of 9, 7, 8 and 6, so the write drops it again and the floor is 6. A
/// write that dropped the oldest entry or the highest end, or that raised the floor past the highest dropped end,
/// would keep other entries or another floor.
#[test]
fn a_write_past_the_bound_drops_the_lowest_high_ends_and_raises_the_floor_to_the_highest_of_them() {
    let limits = limits(3, 4);
    let mut window = empty();
    for entry in [purge(1, 1, 5), purge(2, 1, 9), purge(3, 1, 7)] {
        window = written(&window, entry, limits);
    }
    assert_eq!(window.floor, None);
    let kept = encode_entries(&[purge(2, 1, 9), purge(3, 1, 7), purge(4, 1, 8)]);
    window = written(&window, purge(4, 1, 8), limits);
    assert_eq!(
        (window.floor, &window.page.entries),
        (Some(CacheVersion(5)), &kept)
    );
    window = written(&window, purge(5, 2, 6), limits);
    assert_eq!(
        (window.floor, &window.page.entries),
        (Some(CacheVersion(6)), &kept)
    );
    // The floor blocks the whole of each interval, so neither write changes the window.
    for entry in [purge(6, 1, 6), purge(3, 3, 3)] {
        assert_eq!(written(&window, entry, limits), window);
    }
    assert!(!window.page.saturated);
    for (n, version, excluded) in [
        (1, 5, true),
        (1, 7, false),
        (7, 0, true),
        (7, 6, true),
        (7, 7, false),
        (3, 7, true),
        (3, 8, false),
        (2, 9, true),
        (2, 10, false),
    ] {
        assert_eq!(
            window.excludes(&key(n), CacheVersion(version)),
            excluded,
            "key {n} at version {version}"
        );
    }
    // Two entries share the lowest high end: the floor that leaves two entries within the bound drops both.
    let pair = Limits {
        page_bytes: page_len(2),
        ..limits
    };
    let mut tied = empty();
    for entry in [purge(1, 1, 4), purge(2, 1, 4), purge(3, 1, 9)] {
        tied = written(&tied, entry, pair);
    }
    assert_eq!(tied.floor, Some(CacheVersion(4)));
    assert_eq!(tied.page.entries, encode_entries(&[purge(3, 1, 9)]));
}

/// NO-ADMIT, FLOOR-BLOCKS and LOWEST-ENDS over seeded histories whose pages take one to twelve entries. After each
/// write the page encodes within its bound, every kept entry ends above the floor, and the window excludes every
/// version the purges exclude. The floor is the one the unbounded merge's high ends state: of those ends in
/// descending order, the first that `room` entries stand above, and the window's own floor where the merge fits or
/// the floor blocks the entry. With no bound on a key's intervals the page holds no hull, and the window then
/// judges every version above its floor exactly as the purges do. A write that dropped an entry and left the floor
/// below its end, or a floor read as exclusive, would admit a purged version; a write that took an entry ending at
/// the floor, or kept one, would leave an entry at or below the floor; a floor at another end than the least one
/// would differ from the stated floor.
#[test]
fn a_window_admits_no_version_its_purges_exclude_and_judges_each_version_above_its_floor_as_they_do()
 {
    let (mut raised, mut within) = (0, 0);
    for seed in 0..300 {
        let mut rng = SplitMix64::new(0xA17_0000 + seed);
        let exact = seed % 2 == 0;
        let room = 1 + rng.below(12) as usize;
        let limits = limits(room, if exact { usize::MAX } else { 4 });
        let keys = 2 + rng.below(10);
        let (mut window, mut purges) = (empty(), Vec::new());
        for _ in 0..60 {
            let low = rng.below(30);
            let entry = purge(rng.below(keys), low, low + rng.below(12));
            let next = written(&window, entry, limits);
            purges.push(entry);
            assert!(next.page.encoded_len() <= limits.page_bytes, "seed {seed}");
            let unbounded = Limits {
                page_bytes: usize::MAX,
                ..limits
            };
            let whole = merged(&window.page, entry, unbounded).expect("the page decodes");
            let mut ends: Vec<CacheVersion> = (decode_entries(&whole.entries)
                .expect("the merge decodes"))
            .iter()
            .map(|(_, held)| held.high())
            .collect();
            ends.sort_unstable_by(|a, b| b.cmp(a));
            let blocked = window.floor.is_some_and(|floor| entry.1.high() <= floor);
            let stated = match ends.get(room) {
                Some(&end) if !blocked => Some(window.floor.map_or(end, |floor| floor.max(end))),
                _ => window.floor,
            };
            assert_eq!(next.floor, stated, "seed {seed}");
            assert_eq!(next.succeeds(&window), Ok(()), "seed {seed}");
            let entries = decode_entries(&next.page.entries).expect("the page decodes");
            assert!(entries.len() <= room, "seed {seed}");
            assert!(
                (entries.iter())
                    .all(|(_, held)| next.floor.is_none_or(|floor| held.high() > floor)),
                "seed {seed}: an entry ends at or below the floor"
            );
            // Key `keys` has no purge.
            for n in 0..=keys {
                for version in (0..=45).map(CacheVersion) {
                    let (stated, judged) = (
                        purged(&purges, &key(n), version),
                        next.excludes(&key(n), version),
                    );
                    assert!(!stated || judged, "seed {seed}: key {n} at {version:?}");
                    if exact && next.floor.is_none_or(|floor| version > floor) {
                        assert_eq!(judged, stated, "seed {seed}: key {n} at {version:?}");
                    }
                }
            }
            window = next;
        }
        assert!(!window.page.saturated, "seed {seed}");
        raised += usize::from(window.floor.is_some());
        within += usize::from(window.floor.is_none());
    }
    assert!(
        raised >= 100 && within >= 5,
        "premise: histories of both kinds, {raised} past the bound and {within} within it"
    );
}

/// Six keys purged through versions 1 to 6 on a page of four entries. [`merged`] saturates the page at the fifth
/// key, and the page then blocks every version of every key. The window drops the ends 1 and 2, so its floor is 2
/// and it admits version 3 of a key that no purge names. A window that kept the saturation would exclude it.
#[test]
fn past_the_bound_a_window_admits_a_version_above_its_floor_where_the_merged_page_blocks_every_version()
 {
    let limits = limits(4, 4);
    let (mut window, mut page) = (empty(), CoveragePage::default());
    for n in 1..=6 {
        page = merged(&page, purge(n, 1, n), limits).expect("the page decodes");
        window = written(&window, purge(n, 1, n), limits);
        assert_eq!(page.saturated, n >= 5, "key {n}");
    }
    assert!(page.entries.is_empty());
    let saturated = Window { floor: None, page };
    assert_eq!(window.floor, Some(CacheVersion(2)));
    assert!(!window.page.saturated);
    let unnamed = key(9);
    for version in [0, 1, 2] {
        assert!(
            window.excludes(&unnamed, CacheVersion(version)),
            "{version}"
        );
    }
    for version in [3, 7, u64::MAX] {
        assert!(saturated.excludes(&unnamed, CacheVersion(version)));
        assert!(
            !window.excludes(&unnamed, CacheVersion(version)),
            "{version}"
        );
    }
    // The purges still above the floor exclude their versions, and a later version of their keys is admitted.
    assert!(window.excludes(&key(6), CacheVersion(6)));
    assert!(!window.excludes(&key(6), CacheVersion(7)));
}

/// An interval that ends at the highest version lies under no lower floor. A page of two entries that holds two
/// such intervals takes a third only under a floor at the highest version, which blocks every version: the write
/// returns the saturated page [`merged`] writes. Beside lower ends such an interval stays while they are dropped.
#[test]
fn an_end_at_the_highest_version_stays_above_every_lower_floor_and_saturates_the_window_at_its_own()
{
    let limits = limits(2, 4);
    let mut window = empty();
    for entry in [purge(1, 1, u64::MAX), purge(2, 1, 5), purge(3, 1, 7)] {
        window = written(&window, entry, limits);
    }
    assert_eq!(window.floor, Some(CacheVersion(5)));
    let kept = encode_entries(&[purge(1, 1, u64::MAX), purge(3, 1, 7)]);
    assert_eq!(window.page.entries, kept);
    window = written(&window, purge(4, 9, u64::MAX), limits);
    assert_eq!(window.floor, Some(CacheVersion(7)));
    let last = purge(5, 2, u64::MAX);
    let saturated = merged(&window.page, last, limits).expect("the page decodes");
    assert!(saturated.saturated && saturated.entries.is_empty());
    window = written(&window, last, limits);
    assert_eq!(window.floor, Some(CacheVersion(u64::MAX)));
    assert_eq!(window.page, saturated);
    for version in [0, 8, u64::MAX] {
        assert!(window.excludes(&key(9), CacheVersion(version)), "{version}");
    }
}

/// A prior value with floor 5 and entries that end at 9 and 7. A successor may raise the floor to 7 and drop the
/// entry that ends there, and may saturate. It is refused `Blocked` where it has no floor or floor 4, and where
/// its floor is 5 or 6 and it drops the entry that ends at 7, which admits version 7 of that key; `Fence` where its
/// fence fell; and `Saturation` where the prior value was saturated and it is not. A rule that compared the entries
/// alone would refuse the raised floor, and one that compared the floors alone would pass the dropped entry.
#[test]
fn a_successor_keeps_the_fence_the_floor_and_every_blocked_version_above_its_floor() {
    let window = |fence, floor: u64, entries: &[Entry]| Window {
        floor: Some(CacheVersion(floor)),
        page: CoveragePage {
            fence,
            saturated: false,
            entries: encode_entries(entries),
        },
    };
    let (nine, seven) = (purge(2, 1, 9), purge(3, 1, 7));
    let prior = window(4, 5, &[nine, seven]);
    assert_eq!(prior.succeeds(&prior), Ok(()));
    assert_eq!(window(4, 7, &[nine]).succeeds(&prior), Ok(()));
    assert_eq!(window(6, 5, &[nine, seven]).succeeds(&prior), Ok(()));
    let blocked = Err(SuccessorRule::Blocked);
    assert_eq!(window(4, 4, &[nine, seven]).succeeds(&prior), blocked);
    assert_eq!(window(4, 5, &[nine]).succeeds(&prior), blocked);
    assert_eq!(window(4, 6, &[nine]).succeeds(&prior), blocked);
    let unfloored = Window {
        floor: None,
        ..prior.clone()
    };
    assert_eq!(unfloored.succeeds(&prior), blocked);
    assert_eq!(
        window(3, 5, &[nine, seven]).succeeds(&prior),
        Err(SuccessorRule::Fence)
    );
    let saturated = Window {
        floor: Some(CacheVersion(u64::MAX)),
        page: CoveragePage {
            fence: 4,
            saturated: true,
            entries: Vec::new(),
        },
    };
    assert_eq!(saturated.succeeds(&prior), Ok(()));
    assert_eq!(prior.succeeds(&saturated), Err(SuccessorRule::Saturation));
}
