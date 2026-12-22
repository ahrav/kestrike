//! A floor page blocks what [`merged`]'s page blocks while its entries fit the cap; past the cap it keeps every
//! merged version blocked, fits, and admits the versions above its cells, where `merged` saturates.

use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::floors::{CELL_LEN, FloorPage, MARK_BITS, folded, mark};
use super::tests::{interval, key_among};
use super::{Coverage, Entry, Limits, decode_entries, merged, page_len};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();

/// A key of page 0 whose mark is `mark`.
fn marked(rng: &mut SplitMix64, mark: u32) -> [u8; 32] {
    let mut key = key_among(rng, PAGES, 0);
    key[8..12].copy_from_slice(&mark.to_le_bytes());
    key
}

fn excludes(page: &FloorPage, key: &[u8; 32], version: u64) -> bool {
    page.excludes(key, CacheVersion(version))
}

/// While the exact entries fit the cap, the page's entry bytes are `merged`'s, it holds no cell, and it excludes
/// the versions the exact coverage of `merged`'s page excludes, version 0 among them. Each run's cap is the most
/// entries its merges hold at once, so the page reaches its cap, and a fold at the cap, one entry early, changes
/// the bytes.
#[test]
fn a_page_within_its_cap_holds_the_entries_merged_writes_and_no_cell() {
    let mut rng = SplitMix64::new(0x51ab);
    for _ in 0..32 {
        let keys: Vec<[u8; 32]> = (0..8).map(|_| key_among(&mut rng, PAGES, 0)).collect();
        let entries: Vec<Entry> = (0..64)
            .map(|_| {
                let low = rng.below(40);
                (
                    keys[rng.below(8) as usize],
                    interval(low, low + rng.below(6)),
                )
            })
            .collect();
        let mut limits = Limits {
            intervals: 2,
            page_bytes: usize::MAX,
        };
        let mut uncapped = CoveragePage::default();
        limits.page_bytes = (entries.iter())
            .map(|&entry| {
                uncapped = merged(&uncapped, entry, limits).unwrap();
                uncapped.encoded_len()
            })
            .max()
            .unwrap();
        let (mut page, mut basis) = (FloorPage::default(), CoveragePage::default());
        for &entry in &entries {
            basis = merged(&basis, entry, limits).unwrap();
            page = folded(&page, entry, limits).unwrap();
            assert!(!basis.saturated);
            assert_eq!(page.entries(), &basis.entries[..]);
            assert_eq!((page.cells(), page.bits()), (&[][..], MARK_BITS));
            let exact = Coverage::of_pages(PAGES, std::slice::from_ref(&basis));
            for key in &keys {
                for version in 0..48 {
                    let version = CacheVersion(version);
                    assert_eq!(page.excludes(key, version), exact.excludes(key, version));
                }
            }
        }
    }
}

/// Past the cap every version of every merged interval stays excluded, with version 0 of its key, every probe a
/// page excluded stays excluded by its successors, and each value fits the cap. The caps hold zero to three
/// entries beside one to three cells and the marks share their top bits, so the runs fold entries and join cells.
/// A fold that drops an entry without raising its cell, a cell that blocks below its `high` alone, and a join that
/// keeps the smaller `high` or one cell of the two each leave a merged version admitted.
#[test]
fn a_page_past_its_cap_keeps_every_merged_version_excluded_and_fits() {
    let mut rng = SplitMix64::new(0x7f10);
    let (mut folds, mut joins) = (0, 0);
    for case in 0..48 {
        let limits = Limits {
            intervals: 1 + case % 2,
            page_bytes: page_len(case % 4) + CELL_LEN * (1 + case % 3),
        };
        let keys: Vec<[u8; 32]> = (0..10)
            .map(|_| {
                let top = (rng.below(4) << 30) | (rng.below(2) << 12);
                marked(&mut rng, top as u32)
            })
            .collect();
        let grid = |page: &FloorPage| -> Vec<bool> {
            (keys.iter())
                .flat_map(|key| (0..24).map(move |version| excludes(page, key, version)))
                .collect()
        };
        let mut page = FloorPage::default();
        let mut merges: Vec<Entry> = Vec::new();
        let mut before = grid(&page);
        for _ in 0..40 {
            let low = rng.below(16);
            let entry = (
                keys[rng.below(10) as usize],
                interval(low, low + rng.below(5)),
            );
            page = folded(&page, entry, limits).unwrap();
            merges.push(entry);
            assert!(page.len() <= limits.page_bytes);
            for (key, interval) in &merges {
                assert!(excludes(&page, key, 0));
                for version in interval.low().0..=interval.high().0 {
                    assert!(excludes(&page, key, version));
                }
            }
            let now = grid(&page);
            assert!(before.iter().zip(&now).all(|(was, is)| !was || *is));
            before = now;
        }
        folds += usize::from(!page.cells().is_empty());
        joins += usize::from(page.bits() < MARK_BITS);
    }
    assert!(
        folds > 0 && joins > 0,
        "the runs reached {folds} folds and {joins} joins"
    );
}

/// A cap of four entries takes a fifth by folding the two of lowest `high`: 5 entries pass the cap by 48 bytes,
/// 4 entries and a cell by 12, and 3 entries and 2 cells fit. A folded key is excluded from 0 to its `high` and
/// admitted above, a key that shares its mark is excluded over the same versions, and a key of another mark is
/// admitted at every version. `merged`'s page of the same five merges is saturated and excludes each of these.
/// Two more merges fold one entry each, and the second leaves 3 entries and 4 cells, which fill the cap, so a
/// fold that runs until the page is under its cap folds one entry more.
#[test]
fn a_fold_admits_the_versions_above_its_cells_where_merged_saturates() {
    let mut rng = SplitMix64::new(0x2d);
    let limits = Limits {
        intervals: 2,
        page_bytes: page_len(4),
    };
    let keys: Vec<[u8; 32]> = (1..=5).map(|at| marked(&mut rng, at << 28)).collect();
    let (mut page, mut basis) = (FloorPage::default(), CoveragePage::default());
    for (at, key) in (0..).zip(&keys) {
        let entry = (*key, interval(3, 10 + at));
        page = folded(&page, entry, limits).unwrap();
        basis = merged(&basis, entry, limits).unwrap();
    }
    assert!(basis.saturated);
    assert_eq!(
        page.cells(),
        &[(1 << 28, CacheVersion(10)), (2 << 28, CacheVersion(11))]
    );
    assert_eq!(
        decode_entries(page.entries()).unwrap(),
        vec![
            (keys[2], interval(3, 12)),
            (keys[3], interval(3, 13)),
            (keys[4], interval(3, 14))
        ]
    );
    assert_eq!(page.len(), page_len(3) + 2 * CELL_LEN);
    // The fold widened `[3, 10]` of the first key to `[0, 10]`.
    let at =
        |key: &[u8; 32], versions: [u64; 4]| versions.map(|version| excludes(&page, key, version));
    assert_eq!(at(&keys[0], [0, 1, 10, 11]), [true, true, true, false]);
    assert_eq!(at(&keys[1], [0, 2, 11, 12]), [true, true, true, false]);
    // An exact entry excludes its interval, and version 0 of its key, alone.
    assert_eq!(at(&keys[2], [0, 2, 12, 13]), [true, false, true, false]);
    let sibling = marked(&mut rng, mark(&keys[1]));
    assert_eq!(at(&sibling, [0, 2, 11, 12]), [true, true, true, false]);
    let stranger = marked(&mut rng, 0x7777_7777);
    assert_eq!(at(&stranger, [0, 1, 11, 15]), [false; 4]);
    let whole = Coverage::of_pages(PAGES, std::slice::from_ref(&basis));
    for key in [&keys[0], &keys[2], &sibling, &stranger] {
        assert!(
            [0, 1, 15, u64::MAX]
                .iter()
                .all(|&version| whole.excludes(key, CacheVersion(version)))
        );
    }
    let more: Vec<[u8; 32]> = (6..=7).map(|at| marked(&mut rng, at << 28)).collect();
    for (at, key) in (5..).zip(&more) {
        page = folded(&page, (*key, interval(3, 10 + at)), limits).unwrap();
    }
    assert_eq!(
        page.cells(),
        &[
            (1 << 28, CacheVersion(10)),
            (2 << 28, CacheVersion(11)),
            (3 << 28, CacheVersion(12)),
            (4 << 28, CacheVersion(13))
        ]
    );
    assert_eq!(
        decode_entries(page.entries()).unwrap(),
        vec![
            (keys[4], interval(3, 14)),
            (more[0], interval(3, 15)),
            (more[1], interval(3, 16))
        ]
    );
    assert_eq!(page.len(), limits.page_bytes);
}

/// A cap of two cells joins three cells whose marks open `001`, `011` and `101` at one index bit: the first two
/// share index 0 under the larger `high`, 9, and the third keeps 7 at index 1. A key of either index is excluded
/// up to its cell's `high` and admitted above it. A `high` of `u64::MAX` makes the cell that excludes every version of
/// its keys and leaves the other cell. A cap of one cell joins every key of the page under one `high`.
#[test]
fn a_join_keeps_the_larger_high_of_the_cells_it_joins() {
    let mut rng = SplitMix64::new(0x9c);
    let two = Limits {
        intervals: 2,
        page_bytes: page_len(0) + 2 * CELL_LEN,
    };
    let [first, second, third, apart] =
        [0x2000_0000, 0x6000_0000, 0xa000_0000, 0xf000_0000].map(|mark| marked(&mut rng, mark));
    let mut page = FloorPage::default();
    page = folded(&page, (first, interval(2, 5)), two).unwrap();
    page = folded(&page, (second, interval(0, 9)), two).unwrap();
    assert_eq!(
        (page.cells(), page.bits()),
        (
            &[
                (0x2000_0000, CacheVersion(5)),
                (0x6000_0000, CacheVersion(9))
            ][..],
            MARK_BITS
        )
    );
    page = folded(&page, (third, interval(1, 7)), two).unwrap();
    assert_eq!(
        (page.cells(), page.bits()),
        (&[(0, CacheVersion(9)), (1, CacheVersion(7))][..], 1)
    );
    assert!(page.entries().is_empty());
    assert_eq!(
        [
            (&first, 9),
            (&first, 10),
            (&third, 7),
            (&third, 8),
            (&apart, 7),
            (&apart, 8)
        ]
        .map(|(key, version)| excludes(&page, key, version)),
        [true, false, true, false, true, false]
    );
    let last = marked(&mut rng, 0x0100_0000);
    page = folded(&page, (last, interval(4, u64::MAX)), two).unwrap();
    assert_eq!(
        page.cells(),
        &[(0, CacheVersion(u64::MAX)), (1, CacheVersion(7))]
    );
    assert!(excludes(&page, &first, u64::MAX) && !excludes(&page, &third, 8));

    let one = Limits {
        intervals: 2,
        page_bytes: page_len(0) + CELL_LEN,
    };
    let mut page = FloorPage::default();
    page = folded(&page, (first, interval(2, 5)), one).unwrap();
    page = folded(&page, (third, interval(1, 7)), one).unwrap();
    assert_eq!(
        (page.cells(), page.bits()),
        (&[(0, CacheVersion(7))][..], 0)
    );
    assert!(excludes(&page, &apart, 7) && !excludes(&page, &apart, 8));
}
