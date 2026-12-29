use std::num::{NonZeroU16, NonZeroU32};

use super::owner_entry_tests::{active, entry, viewed};
use super::put_tests::{Scene, scene, versions};
use crate::failover::records::ShardRecord;
use crate::failover::report::alarm_tests::controls::{self, NEAR_CAP_BYTES, NEAR_CAP_ENTRIES};
use crate::failover::report::alarm_tests::fired_on_entries;
use crate::failover::report::{Gauge, Observed, VolumeEntry};
use crate::storage::page_coverage::{Fencing, Interval, Progress, page_of};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::{WorkBudget, store_tests};

const NEAR: &str = "coverage-page-near-cap";
const SATURATED: &str = "coverage-saturated";

pub(super) fn seeded(
    scene: &Scene<'_, '_>,
    pages: NonZeroU16,
    page_cap: u32,
) -> (Shared, ShardRecord) {
    let record = ShardRecord {
        pages,
        page_cap: NonZeroU32::new(page_cap).unwrap(),
        ..store_tests::record_under(scene.owner.tenure())
    };
    let store = Shared::new();
    store_tests::client(&store).create_shard(record).unwrap();
    (store, record)
}

pub(super) fn fenced(
    scene: &mut Scene<'_, '_>,
    store: &Shared,
    record: &ShardRecord,
) -> Client<Shared, MemLog> {
    let mut client = store_tests::client(store);
    let mut fencing = Fencing::new(record, scene.owner.tenure(), 4).unwrap();
    for page in 0..record.pages.get() {
        let fence = fencing.fence(&mut client, page);
        assert_eq!(fence, Ok(Progress::Done), "page {page}");
    }
    scene.owner.install_coverage(fencing).unwrap();
    client
}

pub(super) fn acknowledged(
    scene: &mut Scene<'_, '_>,
    client: &mut Client<Shared, MemLog>,
    key: [u8; 32],
    interval: Interval,
) {
    let mut budget = WorkBudget::new(1 << 12);
    let held = (scene.owner).invalidate_interval(&key, interval, 4, &mut budget);
    assert!(matches!(held, Ok(Some(_))), "{key:?}");
    let mut acknowledged = Vec::new();
    let covered = scene.owner.cover_pending(client, &mut acknowledged, 0);
    assert_eq!(
        (covered, acknowledged),
        (Ok(()), vec![(key, interval)]),
        "{key:?}"
    );
}

fn invalidated(
    scene: &mut Scene<'_, '_>,
    client: &mut Client<Shared, MemLog>,
    pages: NonZeroU16,
    (page, n): (u16, u64),
    now: u64,
) -> VolumeEntry {
    let mut key = [0; 32];
    let head = u64::from(page) + u64::from(pages.get()) * n;
    key[..8].copy_from_slice(&head.to_le_bytes());
    assert_eq!(page_of(&key, pages), page, "key {n} lies on page {page}");
    acknowledged(scene, client, key, versions(1, 1));
    entry(scene, now, &Observed::UNAVAILABLE)
}

#[test]
fn a_page_of_thirty_six_entries_reads_the_near_cap_control_s_fault_gauge() {
    let pages = NonZeroU16::new(2).unwrap();
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let (store, record) = seeded(&scene, pages, NEAR_CAP_BYTES);
        let mut client = fenced(&mut scene, &store, &record);
        let largest: Vec<Gauge> = (1..=36)
            .map(|n| invalidated(&mut scene, &mut client, pages, (1, n), now))
            .map(|entry| entry.coverage.largest)
            .collect();
        assert_eq!((NEAR_CAP_ENTRIES, NEAR_CAP_BYTES), (36, 1_941));
        let twin = controls::coverage_page_near_cap();
        assert_eq!(
            (largest[35], twin.fault),
            (Gauge::known(1_747, 1_941), Gauge::known(1_747, 1_941)),
            "19 bytes and 36 entries of 48 bytes"
        );
        assert_eq!(
            (largest[34], twin.clean),
            (Gauge::known(1_699, 1_941), Gauge::known(1_746, 1_941)),
            "35 entries, and one byte below the fault gauge, which no page length equals"
        );
    });
}

#[test]
fn a_stream_of_new_keys_fires_the_near_cap_row_ahead_of_each_saturated_page_and_coverage_saturated_once_at_the_first()
 {
    let pages = NonZeroU16::new(8).unwrap();
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let (store, record) = seeded(&scene, pages, NEAR_CAP_BYTES);
        let mut client = fenced(&mut scene, &store, &record);
        let rounds = (1..=10).flat_map(|n| (0..8).map(move |page| (page, n)));
        let filled = (0..4).flat_map(|page| (11..=41).map(move |n| (page, n)));
        let stream: Vec<(u16, u64)> = rounds.chain(filled).chain([(4, 11), (4, 12)]).collect();
        let entries: Vec<VolumeEntry> = (stream.iter())
            .map(|&key| invalidated(&mut scene, &mut client, pages, key, now))
            .collect();
        let read = |at: usize| {
            let coverage = entries[at].coverage;
            (coverage.saturated, coverage.largest)
        };
        let saturated = |pages: u64| Gauge::known(pages, 8);
        let page_of_entries = |entries: u64| Gauge::known(19 + 48 * entries, 1_941);
        assert_eq!(
            read(79),
            (saturated(0), page_of_entries(10)),
            "ten keys a page"
        );
        assert_eq!(
            read(105),
            (saturated(0), page_of_entries(36)),
            "page 0 at 36 entries"
        );
        assert_eq!(
            read(109),
            (saturated(0), page_of_entries(40)),
            "page 0 full"
        );
        assert_eq!(
            read(110),
            (saturated(1), page_of_entries(10)),
            "the 41st key saturates page 0, which holds no entry, so the largest page is one of the other seven"
        );
        assert_eq!(
            read(172),
            (saturated(3), page_of_entries(10)),
            "pages 0 to 2"
        );
        assert_eq!(
            read(205),
            (saturated(4), page_of_entries(12)),
            "pages 0 to 3"
        );
        let fired = |id: &str, reports: usize| fired_on_entries(id, &entries[..reports]);
        assert_eq!(fired(NEAR, 105), 0, "35 of page 0's 40 entries");
        assert_eq!(
            fired(NEAR, 106),
            1,
            "the first report at nine tenths, with 36 of page 0's 40 entries"
        );
        assert_eq!(
            fired(NEAR, 110),
            1,
            "every report ahead of the first saturated page"
        );
        assert_eq!(
            fired(NEAR, 173),
            3,
            "once ahead of each of the three saturated pages"
        );
        assert_eq!(fired(NEAR, 206), 4, "and of the fourth");
        assert_eq!(fired(SATURATED, 110), 0, "no page saturated");
        assert_eq!(
            fired(SATURATED, 111),
            1,
            "the first report with a saturated page, one of eight"
        );
        assert_eq!(
            fired(SATURATED, 206),
            1,
            "no second firing as three more pages saturate"
        );
    });
}

/// Key `n` of those whose two pages among `pages` are `first` and `second` in a spread fencing.
fn key_of_pages(pages: NonZeroU16, first: u16, second: u16, n: u64) -> [u8; 32] {
    use crate::storage::page_coverage::pages_of;
    let count = u64::from(pages.get());
    let step = (u64::from(second) + count - u64::from(first)) % count;
    let mut key = [n as u8; 32];
    key[..8].copy_from_slice(&(u64::from(first) + count * n).to_le_bytes());
    key[8..16].copy_from_slice(&(step - 1 + (count - 1) * n).to_le_bytes());
    assert_eq!(pages_of(&key, pages), [first, second], "key {n}");
    key
}

/// The owner's own holds and page writes over a spread fencing. Four INVALIDATEs of keys that share the pages 0
/// and 1 are held ahead of any write, on pages that take two entries: each hold takes the emptier page, the owner
/// keeps that page with the held pair, and one pass of page writes commits two keys on each page and answers all
/// four with no page saturated. An owner that takes a held pair's page from the key's first eight bytes asks
/// page 0's write to carry the keys that stand on page 1, which the fencing refuses.
#[test]
fn an_owner_over_a_spread_fencing_writes_each_held_key_to_the_page_its_hold_took() {
    use std::collections::BTreeSet;

    use crate::storage::page_coverage::{decode_entries, page_len};

    let pages = NonZeroU16::new(4).unwrap();
    scene(&[], |mut scene| {
        viewed(&mut scene, active());
        let (store, record) = seeded(&scene, pages, page_len(2) as u32);
        let mut client = store_tests::client(&store);
        let mut fencing = Fencing::new(&record, scene.owner.tenure(), 4)
            .unwrap()
            .spread();
        for page in 0..pages.get() {
            let fence = fencing.fence(&mut client, page);
            assert_eq!(fence, Ok(Progress::Done), "page {page}");
        }
        scene.owner.install_coverage(fencing).unwrap();
        let keys: Vec<[u8; 32]> = (1..=4).map(|n| key_of_pages(pages, 0, 1, n)).collect();
        let mut budget = WorkBudget::new(1 << 12);
        for key in &keys {
            let held = (scene.owner).invalidate_interval(key, versions(1, 1), 4, &mut budget);
            assert!(matches!(held, Ok(Some(_))), "{key:?}");
        }
        let mut acknowledged = Vec::new();
        let covered = scene.owner.cover_pending(&mut client, &mut acknowledged, 0);
        assert_eq!(covered, Ok(()));
        let answered: BTreeSet<[u8; 32]> = acknowledged.iter().map(|(key, _)| *key).collect();
        assert_eq!(answered, keys.iter().copied().collect::<BTreeSet<_>>());
        let on = |page: u16| -> BTreeSet<[u8; 32]> {
            let stored = store_tests::page(&store, page);
            assert!(!stored.saturated, "page {page}");
            let entries = decode_entries(&stored.entries).expect("a stored page decodes");
            entries.into_iter().map(|(key, _)| key).collect()
        };
        assert_eq!(on(0), BTreeSet::from([keys[0], keys[2]]));
        assert_eq!(on(1), BTreeSet::from([keys[1], keys[3]]));
        assert!(on(2).is_empty() && on(3).is_empty());
    });
}
