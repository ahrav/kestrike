//! Warm loads of drawn captures under drawn saturated coverage pages: each captured entry off the saturated pages is
//! served its published bytes, and each one on them is omitted and counted.
//!
//! The cases of `warm::tests` stand in a file that `verification/invariants/project.yaml` freezes while a row of its
//! ledger is credited, so this case stands apart from them, with its own copy of the helpers that are private there.

use std::num::NonZeroU16;
use std::rc::Rc;
use std::sync::Arc;

use super::super::tests::{
    decoded, first_publish, live, read_or_miss, settle, two_shards_with, units,
};
use crate::failover::records::CoveragePage;
use crate::index::ShardIndex;
use crate::storage::budget::WorkBudget;
use crate::storage::cache::coverage::{
    Coverage, Interval, Limits, decode_entries, merged, page_len, page_of,
};
use crate::storage::device::sim::{Media, media};
use crate::storage::publication_tests::{DEADLINE, payload};
use crate::storage::publish_tests::{TRIES, budget, key};
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::capture_tests::drain;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::helpers::PARK;
use crate::storage::volume_fixture::{Device, MEDIA, arena_with, attach_over};
use crate::storage::writable_tests::reserve_at;
use crate::storage::{CacheVersion, IO_UNIT, MetadataOutcome, Storage};

/// The page count of the coverage that a load is handed. Of its four pages, page 2 holds key 1 with keys 5 and 9, and
/// page 0 holds key 2 with keys 7 and 12; the case leaves pages 1 and 3 empty.
const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();

/// The page of [`PAGES`] that holds key 1, and the keys of it whose invalidations saturate it.
const ONE: (u16, [u8; 2]) = (2, [5, 9]);

/// The page of [`PAGES`] that holds key 2, and the keys of it whose invalidations saturate it.
const TWO: (u16, [u8; 2]) = (0, [7, 12]);

/// The keys a drawn load can publish: eight that [`PAGES`] places on the page of key 1, and eight that it places on
/// the page of key 2. None of them saturates a page.
const DRAWN: [(u16, [u8; 8]); 2] = [
    (ONE.0, [1, 10, 11, 13, 20, 26, 31, 35]),
    (TWO.0, [2, 19, 22, 27, 33, 37, 44, 46]),
];

/// The seeds of the drawn loads. The first saturates the page of key 1 alone, and the second saturates both pages.
const SEEDS: [u64; 2] = [4, 0];

/// The latest version at which a drawn fill begins.
const LATER: u64 = 5;

/// The receive-write buffers of an attach of [`wide`]: one for each of its eight fill records and one more.
const RECEIVE: u32 = 9;

/// The storage the writer and each relaunch run: 64 slots over two index shards under fixed index hash keys, with
/// bodies of at most three units.
fn wide() -> Storage<TestPlatform> {
    two_shards_with([61, 61], |_| {})
}

/// What a writer left: its media, its captured entries and its count of free units.
type Written = (Media, Vec<CaptureEntry>, u64);

/// A writer on [`wide`] that publishes one object for each `(n, version, len)` of `keyed`, `len` body bytes under key
/// `n` in a fill begun at `version`, and captures them. Asserts that the capture holds one entry for each.
fn written_at(keyed: &[(u8, u64, usize)]) -> Written {
    let store = media(MEDIA);
    let storage = wide();
    let buffers = arena_with(4, RECEIVE);
    let mut dev = Device::over(&storage, &buffers, Rc::clone(&store));
    for &(n, version, len) in keyed {
        let (key, body) = (key(n), vec![n; len]);
        let mut fill = reserve_at(&storage, &key, CacheVersion(version), 4, body.len()).unwrap();
        dev.fill(&mut fill, &payload(&key, &body));
        let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
        drop(published.unwrap());
        for shard in 0..storage.index().unwrap().geometry.enabled().len() {
            let mut budget = WorkBudget::new(1 << 20);
            storage
                .service_fills(ShardIndex(shard), 8, &mut budget)
                .unwrap();
        }
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    assert_eq!(entries.len(), keyed.len());
    let free = units(&storage).0;
    (store, entries, free)
}

/// The values of the four pages, where the page of key 2 holds `two` and the page of key 1 holds `one`.
fn paged(two: CoveragePage, one: CoveragePage) -> [CoveragePage; 4] {
    [two, CoveragePage::default(), one, CoveragePage::default()]
}

/// The value of a coverage page of [`PAGES`] behind its saturation, built by the merge function under a cap of one
/// entry from the entries that two invalidations at version 0 would write: that of `key(held)`, then that of
/// `key(over)`, which would pass the cap. Asserts as premises that both keys lie on `page`, that the value ahead of
/// the second holds its one entry and reads unsaturated, and that the value behind it reads saturated and holds none,
/// since a fence refuses a page that reads saturated beside an entry.
fn saturating((page, [held, over]): (u16, [u8; 2])) -> CoveragePage {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(1),
    };
    let zero = CacheVersion(0);
    let entry = |n: u8| (key(n), Interval::new(zero, zero).unwrap());
    assert_eq!([held, over].map(|n| page_of(&key(n), PAGES)), [page; 2]);
    let before = merged(&CoveragePage::default(), entry(held), limits).unwrap();
    let after = merged(&before, entry(over), limits).unwrap();
    assert_eq!(decode_entries(&before.entries), Some(vec![entry(held)]));
    assert_eq!((before.saturated, after.saturated), (false, true));
    assert!(after.entries.is_empty(), "a saturated page holds no entry");
    after
}

/// What a load showed for one captured key: the key, and the bytes a read of it delivered at `Live` or `None` where
/// the key read missing.
type Shown = ([u8; 32], Option<Vec<u8>>);

/// What a load counted: the entries it installed, omitted and judged expired, by its recovery report, and the units it
/// left free beyond the writer's.
#[derive(Debug, PartialEq)]
struct Counts {
    installed: u64,
    omitted: u64,
    expired: u64,
    freed: u64,
}

/// Runs a warm load of the entries a writer captured on a relaunch of [`wide`] over its media, under the coverage of
/// `pages`, the values of the pages in page order, to `Live`. Asserts that the load ends open, that its recovery report
/// holds the warm attempt's own installed and omitted counts and that the free units are the writer's ahead of the
/// first Publish. Returns what the load counted and what a read of each captured key showed, in key order.
fn loaded_on((store, entries, free): &Written, pages: &[CoveragePage; 4]) -> (Counts, Vec<Shown>) {
    let storage = wide();
    let buffers = arena_with(4, RECEIVE);
    let (mut volume, control) = attach_over(&storage, &buffers, store).unwrap();
    let load = decoded(&storage, entries, volume.authority.session().get(), false);
    let coverage = Arc::new(Coverage::of_pages(PAGES, pages));
    volume.assume_warm(load, coverage).unwrap();
    PARK.with(|park| park.set(true));
    settle(&mut volume, &control);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let warm = volume.metadata.warm.as_ref().unwrap();
    let report = volume.recovery_report().warm;
    assert_eq!(
        (report.installed, report.omitted),
        (warm.rows(), warm.omitted)
    );
    assert_eq!(
        units(&storage).0,
        *free,
        "the omitted entries keep their units ahead of the first Publish"
    );
    let counts = Counts {
        installed: report.installed,
        omitted: report.omitted,
        expired: report.expired,
        freed: first_publish(&storage, &mut volume),
    };
    live(&storage, &mut volume);
    let mut reader = storage.register().unwrap();
    let mut shown: Vec<Shown> = (entries.iter())
        .map(|entry| {
            let read = read_or_miss(&mut reader, &mut volume, &control, &entry.key);
            (entry.key, read)
        })
        .collect();
    shown.sort();
    PARK.with(|park| park.set(false));
    (counts, shown)
}

/// The rule that what a load showed breaks against a reference: `pages`, the values of the coverage pages in page
/// order, and `published`, the bytes the writer published under each captured key, in the key order of `shown`. The
/// judge reads a key's page with `page_of` and a value's `saturated` flag and entries, and never the coverage's own
/// exclusion rule. A key on a saturated page must read missing. The reference holds the coverage alone, so the judge
/// takes each captured key for an entry that the load restores unless its coverage excludes it, neither live-only
/// nor expired, as every entry of [`written_at`] is: nothing excludes such a key whose page is not saturated and
/// holds no entry of the key, so the load must serve it its published bytes. The judge rules on no captured key that
/// an entry of an unsaturated page names: the coverage excludes such a key at version 0 under any interval and at a
/// later version under an interval that contains it, and the reference holds no captured version. It asserts that
/// the reference names no such key, and that `shown` holds each captured key once, in the order of `published`.
fn judged(
    shown: &[Shown],
    pages: &[CoveragePage; 4],
    published: &[([u8; 32], Vec<u8>)],
) -> Result<(), &'static str> {
    assert!(
        (shown.iter().map(|(key, _)| key)).eq(published.iter().map(|(key, _)| key)),
        "what the load showed holds each captured key once, in the order of the published bytes"
    );
    for ((key, bytes), (_, exact)) in shown.iter().zip(published) {
        let value = &pages[usize::from(page_of(key, PAGES))];
        let entries = decode_entries(&value.entries).expect("a reference value's entries decode");
        assert!(
            value.saturated || entries.iter().all(|(of, _)| of != key),
            "the judge rules on no captured key that an entry of an unsaturated page names"
        );
        if value.saturated && bytes.is_some() {
            return Err("a captured key on a saturated page is served");
        }
        if !value.saturated && bytes.as_ref() != Some(exact) {
            return Err("a captured key that nothing excludes is missing or is served other bytes");
        }
    }
    Ok(())
}

/// What a seed draws for one load: the key, the version its fill begins at and the body length of each object the
/// writer publishes, in key order, and whether the page of key 1 and the page of key 2 are saturated.
#[derive(Debug)]
struct Drawn {
    keyed: Vec<(u8, u64, usize)>,
    saturated: [bool; 2],
}

/// The draw of `seed`: three to eight distinct keys of [`DRAWN`], so two at least lie on one page, each at version 0
/// or at one of 1 to [`LATER`] with equal odds and with 1 to 200 body bytes; and one page saturated, the other, or
/// both. The first object on the page of key 1, which both [`SEEDS`] saturate, has one unit of body bytes more, so it
/// fills two units where every other object fills one.
fn drawn(seed: u64) -> Drawn {
    let mut rng = SplitMix64::new(seed);
    let mut keys = DRAWN.map(|(_, keys)| keys).concat();
    let count = 3 + rng.below(6);
    let object = |_| {
        let n = keys.swap_remove(rng.below(keys.len() as u64) as usize);
        let version = rng.below(2) * (1 + rng.below(LATER));
        (n, version, 1 + rng.below(200) as usize)
    };
    let mut keyed: Vec<_> = (0..count).map(object).collect();
    keyed.sort_unstable();
    let pages = 1 + rng.below(3);
    let grown = keyed.iter_mut().find(|(n, ..)| DRAWN[0].1.contains(n));
    grown.expect("a seed draws a key of the page of key 1").2 += IO_UNIT;
    Drawn {
        keyed,
        saturated: [pages & 1 != 0, pages & 2 != 0],
    }
}

/// A warm load that is handed a coverage with a saturated page serves each captured entry off the saturated pages its
/// exact published bytes at the entry's drawn length, and omits and counts each one on them. A read returns no
/// version, so the version is shown of the capture alone. For each of [`SEEDS`] the load ends open and the judge
/// accepts what it showed for every captured key against the page values and the published bytes, which the case
/// writes from the draw; the load installs the entries off the saturated pages, omits those on them and judges none
/// expired, and after the fixture signals first Publish the units of each omitted entry are free, two for the grown
/// object and one for every other. Asserts as premises that each page holds its keys of [`DRAWN`], that the captured
/// keys and versions are the drawn ones, that the same capture loaded under empty coverage omits nothing and serves
/// every drawn entry its bytes, since a load sets a live-only or expired entry aside whatever its page, and that the
/// seeds give each of five kinds of draw: at least two entries on a saturated page, at least two on an unsaturated
/// page beside a saturated one, a later version off the saturated pages, both pages saturated with an entry on each,
/// and an omitted entry of two units. Held to published bytes that differ in the first byte of the last entry served
/// in the order of the keys, with the earlier ones exact, the first load fails by the judge's second rule. [`wide`]
/// fixes its index hash keys, so a seed fixes the draw and the routing of its entries.
#[test]
fn a_load_serves_each_drawn_entry_off_its_saturated_pages_its_bytes_and_omits_the_others() {
    for (page, keys) in DRAWN {
        assert_eq!(keys.map(|n| page_of(&key(n), PAGES)), [page; 8], "premise");
    }
    let mut kinds = [false; 5];
    for seed in SEEDS {
        let draw = drawn(seed);
        let [one, two] = [ONE, TWO].map(saturating);
        let value = |at: usize, value: CoveragePage| match draw.saturated[at] {
            true => value,
            false => CoveragePage::default(),
        };
        let pages = paged(value(1, two), value(0, one));
        let written = written_at(&draw.keyed);
        let mut captured: Vec<_> = (written.1.iter())
            .map(|entry| (entry.key, entry.version))
            .collect();
        captured.sort();
        let keyed = draw.keyed.iter();
        let begun: Vec<_> = (keyed.clone())
            .map(|&(n, version, _)| (key(n), version))
            .collect();
        assert_eq!(captured, begun, "premise, seed {seed}: {draw:?}");
        let mut published: Vec<_> = (keyed.clone())
            .map(|&(n, _, len)| (key(n), payload(&key(n), &vec![n; len])))
            .collect();
        let empty = paged(CoveragePage::default(), CoveragePage::default());
        let (counts, shown) = loaded_on(&written, &empty);
        let count = draw.keyed.len() as u64;
        let all = Counts {
            installed: count,
            omitted: 0,
            expired: 0,
            freed: 0,
        };
        assert_eq!(
            (counts, judged(&shown, &empty, &published)),
            (all, Ok(())),
            "premise: every drawn entry is served under empty coverage, seed {seed}: {draw:?}"
        );
        let (counts, shown) = loaded_on(&written, &pages);
        assert_eq!(
            judged(&shown, &pages, &published),
            Ok(()),
            "seed {seed}: {draw:?}"
        );
        // The drawn entries on the page of key 1 and on the page of key 2.
        let on = DRAWN.map(|(_, keys)| keyed.clone().filter(|(n, ..)| keys.contains(n)).count());
        let omitted = (0..2).filter(|&at| draw.saturated[at]).map(|at| on[at]);
        let omitted = omitted.sum::<usize>() as u64;
        let served = |n: &u8| (0..2).any(|at| !draw.saturated[at] && DRAWN[at].1.contains(n));
        // A record's header, its four metadata bytes and a body of at most 200 bytes lie in one unit, so each whole
        // unit of a body adds one.
        let units = |len: usize| 1 + (len / IO_UNIT) as u64;
        let gone = keyed.clone().filter(|(n, ..)| !served(n));
        let freed = gone.map(|&(.., len)| units(len)).sum();
        let parted = Counts {
            installed: count - omitted,
            omitted,
            expired: 0,
            freed,
        };
        assert_eq!(counts, parted, "seed {seed}: {draw:?}");
        kinds[0] |= (0..2).any(|at| draw.saturated[at] && on[at] > 1);
        kinds[1] |= (0..2).any(|at| !draw.saturated[at] && on[at] > 1);
        kinds[2] |= keyed
            .clone()
            .any(|(n, version, _)| *version > 0 && served(n));
        kinds[3] |= draw.saturated == [true; 2] && on[0] > 0 && on[1] > 0;
        kinds[4] |= freed == omitted + 1;
        if seed == SEEDS[0] {
            let hit = |(n, ..): &(u8, u64, usize)| served(n);
            let (first, last) = (keyed.clone().position(hit), keyed.clone().rposition(hit));
            assert!(first < last, "premise: an earlier hit stays exact");
            published[last.unwrap()].1[0] ^= 1;
            assert_eq!(
                judged(&shown, &pages, &published),
                Err("a captured key that nothing excludes is missing or is served other bytes"),
                "held to published bytes that differ in one byte, seed {seed}: {draw:?}"
            );
        }
    }
    assert_eq!(
        kinds, [true; 5],
        "premise: the seeds give each kind of draw"
    );
}
