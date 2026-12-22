//! Coverage of one key past the interval bound and of one page past its bytes.
//!
//! A disclosed behavior: past `Limits::intervals` intervals of one key on a page, the key's
//! intervals become their hull; past `Limits::page_bytes` encoded bytes, the page is written saturated, and the
//! saturated page blocks every version of every key on it.
//!
//! The scenario's key lies on page 1 of a shard of two pages, and the interval bound is 3. Four pairwise disjoint
//! intervals of the key are covered: versions 10 to 12, 20 to 22, 30 to 32 and 40 to 42. Their hull is 10 to 42:
//! the four intervals and the three gaps between them. Every test reads versions 1 to 50 of the key, of another
//! key of page 1 and of a key of page 0.
//!
//! - `past_the_bound_a_merged_page_holds_the_keys_hull`: the page value is built with `merged`, one interval at a
//!   time, in ascending and in descending order. The test judges that the value holds one entry of the key, the
//!   hull, and that the exact blocked set of the value (`Coverage::of_pages`) is the hull for the key and nothing
//!   for the other keys.
//! - `past_the_bound_a_fenced_tenure_writes_and_holds_the_keys_hull`: a tenure fences both pages of a simulated
//!   store and covers the four intervals with `Fencing::cover_page`, in both orders. The test judges the same of
//!   the page value the store holds, of `Fencing::admits` and of the tenure's in-memory coverage.
//! - `at_the_bound_the_intervals_stay_apart`: the counterpart. Three intervals, the bound itself: the page value and
//!   the in-memory coverage hold the three intervals and admit the versions in the gaps.
//! - `past_the_page_bytes_the_page_is_saturated`: three keys of page 1 are covered under a byte bound of two
//!   entries. The page value is saturated with no entry and its fence kept, and it and the in-memory coverage
//!   block every version of every key of page 1, a key never covered included, and nothing of page 0.
//! - `a_hull_only_the_page_makes_blocks_fills_before_its_write_is_issued`: the page holds the first three
//!   intervals apart, and the tenure holds, unwritten, one interval that contains them, so its in-memory coverage
//!   holds that one interval and no hull follows from adding the fourth to it. `Fencing::cover_begin` of the
//!   fourth drafts the write of the page's hull. The test judges that `Fencing::admits` refuses the hull, its gap
//!   from 33 to 39 included, once `cover_begin` returned and before the request runs, and again while the write is
//!   parked in the store with the stored page unchanged, and that the released write commits the hull.
//!
//! A check whose message starts with "premise:" forms the scenario and judges nothing of the bounds.

use std::num::NonZeroU32;

use super::page_coverage::{
    Cover, Coverage, Fencing, Interval, Limits, Progress, decode_entries, merged, page_len, page_of,
};
use super::store::sim::{Arm, Shared};
use super::store_tests::{client, page, record};
use super::{CacheVersion, session_at};
use crate::failover::records::{CoveragePage, ShardRecord};

/// The interval bound of the scenario: a key keeps at most this many intervals on a page.
const BOUND: usize = 3;

/// The low versions of the four covered intervals; each interval spans three versions.
const LOWS: [u64; BOUND + 1] = [10, 20, 30, 40];

/// The versions every test reads.
const VERSIONS: std::ops::RangeInclusive<u64> = 1..=50;

/// The hull of the four covered intervals.
const HULL: std::ops::RangeInclusive<u64> = 10..=42;

/// The page of the covered key.
const PAGE: u16 = 1;

/// Key number `n` of page `page` in the two-page shard of `store_tests::record`.
fn key(page: u16, n: u8) -> [u8; 32] {
    let pages = record().pages;
    let mut key = [n; 32];
    let head = u64::from(page) + u64::from(pages.get()) * u64::from(n);
    key[..8].copy_from_slice(&head.to_le_bytes());
    assert_eq!(
        page_of(&key, pages),
        page,
        "premise: the key lies on its page"
    );
    key
}

#[unit_fixture]
/// The covered key.
fn covered() -> [u8; 32] {
    key(PAGE, 1)
}

#[unit_fixture]
/// The interval of three versions from `low`.
fn interval(low: u64) -> Interval {
    Interval::new(CacheVersion(low), CacheVersion(low + 2)).expect("premise: low is below high")
}

#[unit_fixture]
/// The ascending and the descending order of the covered intervals' low versions.
fn orders() -> [Vec<u64>; 2] {
    [LOWS.to_vec(), LOWS.iter().rev().copied().collect()]
}

#[unit_fixture]
/// The limits of the hull cases: the scenario's interval bound and the record's page bytes.
fn limits() -> Limits {
    Limits {
        intervals: BOUND,
        page_bytes: record().page_cap.get() as usize,
    }
}

#[unit_fixture]
/// The intervals `value` holds for `key`, in ascending order.
fn intervals_of(value: &CoveragePage, key: &[u8; 32]) -> Vec<Interval> {
    let mut held: Vec<Interval> = decode_entries(&value.entries)
        .expect("premise: the page's entries decode")
        .into_iter()
        .filter(|(other, _)| other == key)
        .map(|(_, interval)| interval)
        .collect();
    held.sort_unstable();
    held
}

#[unit_fixture]
/// Judges one reader of a blocked set, `blocks`, named `what`: it blocks the covered key's versions inside
/// `expected` alone, and no version of another key of the page or of a key of page 0.
fn judge_key_alone(
    what: &str,
    expected: impl Fn(u64) -> bool,
    blocks: impl Fn(&[u8; 32], CacheVersion) -> bool,
) {
    for version in VERSIONS {
        assert_eq!(
            blocks(&covered(), CacheVersion(version)),
            expected(version),
            "{what} blocks version {version} of the covered key exactly when the hull holds it"
        );
        for other in [key(PAGE, 2), key(0, 1)] {
            assert!(
                !blocks(&other, CacheVersion(version)),
                "{what} leaves version {version} of another key admitted"
            );
        }
    }
}

#[unit_fixture]
/// The exact blocked set of page 1's value `value` beside an empty page 0.
fn blocked_set(value: &CoveragePage) -> Coverage {
    Coverage::of_pages(record().pages, &[CoveragePage::default(), value.clone()])
}

/// A tenure that fenced both pages of a new simulated store holding `shard`, keeping `BOUND` intervals a key.
fn fenced(
    shard: ShardRecord,
) -> (
    Shared,
    super::store::Client<Shared, super::store::sim::MemLog>,
    Fencing,
) {
    let store = Shared::new();
    let mut client = client(&store);
    client
        .create_shard(shard)
        .expect("premise: the store takes the shard record");
    let mut fencing = Fencing::new(&shard, &session_at(3, 0), BOUND)
        .expect("premise: the tenure's session fences the record");
    for at in 0..shard.pages.get() {
        assert_eq!(
            fencing.fence(&mut client, at),
            Ok(Progress::Done),
            "premise: the tenure fences page {at}"
        );
    }
    (store, client, fencing)
}

#[test]
fn past_the_bound_a_merged_page_holds_the_keys_hull() {
    for order in orders() {
        let mut value = CoveragePage::default();
        for (count, &low) in (1..).zip(&order) {
            value = merged(&value, (covered(), interval(low)), limits())
                .expect("premise: the page's entries decode");
            if count <= BOUND {
                assert_eq!(
                    intervals_of(&value, &covered()).len(),
                    count,
                    "premise: up to the bound the key's intervals stay apart, order {order:?}"
                );
            }
        }
        assert_eq!(
            intervals_of(&value, &covered()),
            [Interval::new(CacheVersion(*HULL.start()), CacheVersion(*HULL.end())).unwrap()],
            "past the bound the page holds one entry of the key, the hull, order {order:?}"
        );
        assert!(
            !value.saturated,
            "the hull keeps the page unsaturated, order {order:?}"
        );
        let blocked = blocked_set(&value);
        judge_key_alone(
            "the merged page value",
            |version| HULL.contains(&version),
            |key, version| blocked.covers(key, version),
        );
    }
}

#[test]
fn past_the_bound_a_fenced_tenure_writes_and_holds_the_keys_hull() {
    for order in orders() {
        let (store, mut client, mut fencing) = fenced(record());
        for &low in &order {
            assert_eq!(
                fencing.cover_page(&mut client, &[(covered(), interval(low))]),
                Ok(Progress::Done),
                "premise: the coverage write of the interval from {low} is acknowledged"
            );
        }
        let written = page(&store, PAGE);
        assert_eq!(
            fencing.known(PAGE).map(|read| read.value()),
            Some(&written),
            "premise: the tenure knows the page value the store holds"
        );
        assert_eq!(
            intervals_of(&written, &covered()),
            [Interval::new(CacheVersion(*HULL.start()), CacheVersion(*HULL.end())).unwrap()],
            "past the bound the written page holds one entry of the key, the hull, order {order:?}"
        );
        assert!(
            !written.saturated,
            "the hull keeps the written page unsaturated, order {order:?}"
        );
        let blocked = blocked_set(&written);
        judge_key_alone(
            "the written page value",
            |version| HULL.contains(&version),
            |key, version| blocked.covers(key, version),
        );
        judge_key_alone(
            "FILL admission (Fencing::admits)",
            |version| HULL.contains(&version),
            |key, version| !fencing.admits(key, version),
        );
        let held = fencing
            .coverage()
            .expect("premise: the fenced tenure serves its coverage");
        judge_key_alone(
            "the tenure's in-memory coverage",
            |version| HULL.contains(&version),
            |key, version| held.covers(key, version),
        );
    }
}

#[test]
fn at_the_bound_the_intervals_stay_apart() {
    let lows = &LOWS[..BOUND];
    let inside = |version: u64| lows.iter().any(|low| (*low..=*low + 2).contains(&version));
    let mut value = CoveragePage::default();
    let mut fencing = Fencing::new(&record(), &session_at(3, 0), BOUND)
        .expect("premise: the tenure's session fences the record");
    for &low in lows {
        value = merged(&value, (covered(), interval(low)), limits())
            .expect("premise: the page's entries decode");
        fencing.hold((covered(), interval(low)));
    }
    assert_eq!(
        intervals_of(&value, &covered()),
        lows.iter().map(|low| interval(*low)).collect::<Vec<_>>(),
        "at the bound the page holds each interval of the key"
    );
    let blocked = blocked_set(&value);
    judge_key_alone(
        "the merged page value at the bound",
        inside,
        |key, version| blocked.covers(key, version),
    );
    judge_key_alone(
        "the in-memory coverage at the bound",
        inside,
        |key, version| fencing.partial().covers(key, version),
    );
}

#[test]
fn past_the_page_bytes_the_page_is_saturated() {
    let tight = Limits {
        intervals: BOUND,
        page_bytes: page_len(2),
    };
    let shard = ShardRecord {
        page_cap: NonZeroU32::new(page_len(2) as u32).unwrap(),
        ..record()
    };
    let mut value = CoveragePage {
        fence: 7,
        ..CoveragePage::default()
    };
    let mut fencing = Fencing::new(&shard, &session_at(3, 0), BOUND)
        .expect("premise: the tenure's session fences the record");
    for n in 1..=3 {
        if n == 3 {
            assert!(
                !value.saturated && value.entries.len() == page_len(2) - page_len(0),
                "premise: two entries fill the page's bytes and leave it unsaturated"
            );
        }
        let entry = (key(PAGE, n), interval(10));
        value = merged(&value, entry, tight).expect("premise: the page's entries decode");
        fencing.hold(entry);
    }
    assert!(
        value.saturated && value.entries.is_empty() && value.fence == 7,
        "past the page bytes the page is saturated, with no entry and its fence kept: {value:?}"
    );
    let blocked = blocked_set(&value);
    for version in 0..=*VERSIONS.end() {
        for n in 1..=4 {
            assert!(
                blocked.covers(&key(PAGE, n), CacheVersion(version)),
                "the saturated page blocks version {version} of key {n} of its page"
            );
            assert!(
                fencing
                    .partial()
                    .covers(&key(PAGE, n), CacheVersion(version)),
                "the in-memory coverage blocks version {version} of key {n} of the saturated page"
            );
        }
        assert!(
            !blocked.covers(&key(0, 1), CacheVersion(version))
                && !fencing.partial().covers(&key(0, 1), CacheVersion(version)),
            "a saturated page blocks nothing of another page, version {version}"
        );
    }
}

#[test]
fn a_hull_only_the_page_makes_blocks_fills_before_its_write_is_issued() {
    let (store, mut client, mut fencing) = fenced(record());
    let stored: Vec<Interval> = LOWS[..BOUND].iter().map(|low| interval(*low)).collect();
    for &held in &stored {
        assert_eq!(
            fencing.cover_page(&mut client, &[(covered(), held)]),
            Ok(Progress::Done),
            "premise: the coverage write of {held:?} is acknowledged"
        );
    }
    let containing = Interval::new(stored[0].low(), stored[BOUND - 1].high())
        .expect("premise: the first interval lies below the last");
    fencing.hold((covered(), containing));
    let gap = CacheVersion(containing.high().0 + 1);
    assert!(
        fencing.admits(&covered(), gap),
        "premise: before the fourth interval the gap above the held interval is admitted"
    );
    let request = fencing
        .cover_begin(&[(covered(), interval(LOWS[BOUND]))])
        .expect("premise: the tenure is not withdrawn")
        .expect("premise: every page is fenced");
    judge_key_alone(
        "FILL admission before the write is issued",
        |version| HULL.contains(&version),
        |key, version| !fencing.admits(key, version),
    );
    store.schedule(Arm::Hold);
    let reply = request.run(&mut client);
    assert!(
        matches!(fencing.cover_end(reply), Ok(Cover::Unresolved)),
        "premise: the parked write has no known outcome"
    );
    assert_eq!(
        intervals_of(&page(&store, PAGE), &covered()),
        stored,
        "premise: the stored page holds the three intervals while the write is parked"
    );
    judge_key_alone(
        "FILL admission while the write is parked",
        |version| HULL.contains(&version),
        |key, version| !fencing.admits(key, version),
    );
    store.release();
    assert_eq!(
        intervals_of(&page(&store, PAGE), &covered()),
        [Interval::new(CacheVersion(*HULL.start()), CacheVersion(*HULL.end())).unwrap()],
        "the released write commits the hull the tenure refused from its draft on"
    );
}
