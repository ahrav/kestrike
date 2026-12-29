//! A warm load rebuilds tail-unit counts from restored member entries.

use std::sync::Arc;

use super::super::super::budget::WorkBudget;
use super::super::super::device::sim::{Media, SimControl};
use super::super::super::extent::ExtentLocator;
use super::super::super::publication_tests::{drain as serve, publish};
use super::super::super::publish_tests::key;
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::{CaptureEntry, LoadRefusal};
use super::super::super::store_tests::shard;
use super::super::super::tail_page::{ReadPlaces, TAIL_ROWS, TailPlace, member_tail};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{
    Device, TestVolume, arena_with, attach_over, fenced, prefix_layout,
};
use super::super::super::{MaintainDue, MetadataOutcome, ReserveError, Storage};
use super::super::helpers::PARK;
use super::super::journal_tests::prefixed_storage_with;
use super::sim_tests::SUFFIX_LIMITS;
use super::tests::{
    decoded, handed, many_with, read_or_miss, relaunch_in, replayed, served, settle, tick,
    two_shards_with, units, written_in,
};
use crate::failover::records::Suffix;

fn sharing() -> Storage<TestPlatform> {
    prefixed_storage_with(|volume| volume.shared_tails = true)
}

fn many_sharing() -> Storage<TestPlatform> {
    many_with(|volume| volume.shared_tails = true)
}

fn wide_sharing() -> Storage<TestPlatform> {
    two_shards_with([61, 61], |volume| volume.shared_tails = true)
}

fn place(unit: u64) -> TailPlace {
    TailPlace::new(unit).unwrap()
}

fn entry_of(entries: &mut [CaptureEntry], n: u8) -> &mut CaptureEntry {
    let mut found = entries.iter_mut().filter(|entry| entry.key == key(n));
    found.next().expect("the writer captured the key")
}

fn plant(entries: &mut [CaptureEntry], named: &[(u8, u64)]) -> Vec<(u64, u64)> {
    let mut plants = Vec::new();
    for &(n, unit) in named {
        let entry = entry_of(entries, n);
        entry.tail = member_tail(40);
        plants.push((entry.allocation, unit));
    }
    plants
}

fn reopen<R>(
    make: fn() -> Storage<TestPlatform>,
    store: &Media,
    (entries, plants): (&[CaptureEntry], &[(u64, u64)]),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let load = |storage: &Storage<TestPlatform>, _| handed(storage, entries.to_vec());
    relaunch_in(make, store, &[], load, |storage, volume, control| {
        let places = ReadPlaces::new(storage.pool().descriptor().slot_count);
        for &(allocation, unit) in plants {
            places.put(allocation, place(unit));
        }
        let shares = storage.pool().image.tables.shares_tails();
        volume.metadata.places = shares.then(|| Arc::new(places));
        body(storage, volume, control)
    })
}

fn expire(entries: &mut [CaptureEntry], n: u8) {
    let entry = entry_of(entries, n);
    entry.deadline_ns = u64::from(entry.lifetime_ms) * 1_000_000 + 1;
}

fn counted(storage: &Storage<TestPlatform>, unit: u64) -> (u8, bool) {
    storage.pool().tail_units().read(place(unit))
}

fn is_free(storage: &Storage<TestPlatform>, unit: u64) -> bool {
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let runs = access.tables().extents().free_set();
    access.release();
    (runs.iter()).any(|&(start, len)| (start..start + len).contains(&unit))
}

fn open_tail(storage: &Storage<TestPlatform>) -> Result<TailPlace, ReserveError> {
    storage.open_tail_unit(1, &mut None, &mut WorkBudget::new(1 << 16))
}

fn open_log(storage: &Storage<TestPlatform>, volume: &mut TestVolume<'_, '_>) {
    let own = Suffix {
        session: volume.authority.session().get(),
        start: 0,
        certified: 0,
        end: 8,
    };
    let layout = prefix_layout(storage);
    let limits = (SUFFIX_LIMITS, &layout);
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), limits, own, 0));
    assert_eq!(opened, Ok(true), "premise: the warm tenure's log opens");
    storage.readiness.opened();
    volume.certify_to(u64::MAX);
}

fn remove(
    storage: &Storage<TestPlatform>,
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    n: u8,
) {
    let ended = storage.invalidate(&key(n), 4, &mut WorkBudget::new(1 << 20));
    assert!(
        ended.as_ref().is_ok_and(|ended| ended.removed.is_some()),
        "premise: key {n} was resident: {ended:?}"
    );
    for _ in 0..64 {
        tick(volume, control);
    }
    serve(storage);
}

fn opened(storage: &Storage<TestPlatform>, volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    settle(volume, control);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    replayed(storage, volume);
    open_log(storage, volume);
}

#[test]
fn a_tail_unit_an_omitted_member_names_stays_taken_until_the_first_publish() {
    const TAIL: u64 = 5;
    let (store, mut entries, writer) = written_in(sharing, 3);
    expire(&mut entries, 3);
    let plants = plant(&mut entries, &[(1, TAIL), (2, TAIL), (3, TAIL)]);
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            assert_eq!(counted(storage, TAIL), (2, true));
            assert_eq!(
                units(storage).0,
                writer.0 - 1,
                "three members' units and the tail unit are taken"
            );
            for (n, left) in [(1, 1), (2, 0)] {
                remove(storage, volume, control, n);
                assert_eq!(counted(storage, TAIL), (left, true), "behind key {n}");
                assert!(!is_free(storage, TAIL), "behind key {n}");
            }
            volume.replaced();
            assert_eq!(storage.maintain_due(), MaintainDue::Now);
            serve(storage);
            assert_eq!(counted(storage, TAIL), (0, false));
            assert_eq!(units(storage).0, writer.0 + 3, "every unit is free");
        },
    );
}

#[test]
fn negative_control_a_count_of_the_installed_members_alone_frees_a_unit_the_checkpoint_names() {
    const TAIL: u64 = 5;
    let (store, mut entries, _) = written_in(sharing, 3);
    let plants = plant(&mut entries, &[(1, TAIL), (2, TAIL)]);
    entries.retain(|entry| entry.key != key(3));
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            assert_eq!(counted(storage, TAIL), (2, false));
            for n in [1, 2] {
                remove(storage, volume, control, n);
            }
            assert!(is_free(storage, TAIL), "ahead of the first Publish");
        },
    );
}

#[test]
fn each_service_call_at_its_minimum_gives_back_one_marked_unit_behind_the_first_publish() {
    let (store, mut entries, writer) = written_in(sharing, 4);
    for n in [2, 3, 4] {
        expire(&mut entries, n);
    }
    let plants = plant(&mut entries, &[(1, 5), (2, 5), (3, 6), (4, 7)]);
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            let counts =
                |storage: &Storage<TestPlatform>| [5, 6, 7].map(|unit| counted(storage, unit));
            assert_eq!(counts(storage), [(1, true), (0, true), (0, true)]);
            let minimum = storage.service_minimum();
            let serviced = |storage: &Storage<TestPlatform>| {
                let mut budget = WorkBudget::new(minimum);
                let left = storage.service(&mut budget).unwrap().tail_units_left;
                (left, units(storage).0)
            };
            let taken = writer.0 - 3;
            assert_eq!(serviced(storage), (0, taken), "ahead of the first Publish");
            assert_eq!(counts(storage), [(1, true), (0, true), (0, true)]);
            volume.replaced();
            let shown: Vec<_> = (0..4).map(|_| serviced(storage)).collect();
            let free = taken + 3;
            assert_eq!(
                shown,
                [(1, free + 1), (0, free + 2), (0, free + 2), (0, free + 2)]
            );
            assert_eq!(counts(storage), [(1, false), (0, false), (0, false)]);
        },
    );
}

#[test]
fn a_tail_page_opens_behind_a_lost_checkpoint_unit_only_once_a_publish_is_acknowledged() {
    let (store, entries, _) = written_in(wide_sharing, 44);
    relaunch_in(
        wide_sharing,
        &store,
        &[],
        |storage, reader| decoded(storage, &entries, reader, true),
        |storage, volume, control| {
            opened(storage, volume, control);
            let failed = volume.recovery_report().warm.failed_units;
            assert_eq!(failed, 1, "premise: a unit of entries failed its read");
            assert_eq!(open_tail(storage), Err(ReserveError::Bootstrapping));
            let promise = storage.promise_tail_unit(&mut WorkBudget::new(1 << 16));
            assert_eq!(promise.err(), Some(ReserveError::Bootstrapping));
            volume.replaced();
            assert!(open_tail(storage).is_ok());
        },
    );
}

#[test]
fn a_tail_unit_inside_a_restored_extent_refuses_an_installed_member_and_stays_the_extent_s_for_an_omitted_one()
 {
    let (store, mut entries, writer) = written_in(sharing, 3);
    let shared = ExtentLocator::from_bits(entry_of(&mut entries, 1).extents[0]).start_unit();
    let plants = plant(&mut entries, &[(3, shared)]);
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |_, volume, control| {
            settle(volume, control);
            let refused = MetadataOutcome::Unloadable(LoadRefusal::Overlap);
            assert_eq!(volume.metadata_outcome(), refused);
        },
    );
    expire(&mut entries, 3);
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            assert_eq!(counted(storage, shared), (0, false));
            assert_eq!(units(storage).0, writer.0);
            remove(storage, volume, control, 1);
            assert!(
                is_free(storage, shared),
                "key 1's removal returned its unit"
            );
        },
    );
}

#[test]
fn a_tail_unit_holds_as_many_restored_members_as_a_page_has_rows() {
    const TAIL: u64 = 300;
    for members in [TAIL_ROWS, TAIL_ROWS + 1] {
        let (store, mut entries, _) = written_in(many_sharing, members);
        let named: Vec<(u8, u64)> = (1..=members).map(|n| (n, TAIL)).collect();
        let plants = plant(&mut entries, &named);
        reopen(
            many_sharing,
            &store,
            (&entries, &plants),
            |storage, volume, control| {
                for _ in 0..4 {
                    settle(volume, control);
                }
                let expected = match members == TAIL_ROWS {
                    true => MetadataOutcome::Open,
                    false => MetadataOutcome::Unloadable(LoadRefusal::Overlap),
                };
                assert_eq!(volume.metadata_outcome(), expected, "{members}");
                assert_eq!(counted(storage, TAIL), (TAIL_ROWS, false), "{members}");
            },
        );
    }
}

#[test]
fn a_member_that_the_load_read_and_did_not_install_marks_its_unit() {
    let (store, mut entries, writer) = written_in(sharing, 2);
    let mut plants = plant(&mut entries, &[(1, 5), (2, 5)]);
    let (older, elsewhere) = (entries[0].allocation + 1, 7 << 32 | 3);
    plants.extend([(older, 6), (elsewhere, 5)]);
    for turned in [false, true] {
        if turned {
            plants.reverse();
        }
        reopen(
            sharing,
            &store,
            (&entries, &plants),
            |storage, volume, control| {
                opened(storage, volume, control);
                let counts =
                    |storage: &Storage<TestPlatform>| [5, 6].map(|unit| counted(storage, unit));
                assert_eq!(counts(storage), [(2, true), (0, true)], "{turned}");
                assert_eq!(units(storage).0, writer.0 - 2, "{turned}: two tail units");
                volume.replaced();
                serve(storage);
                assert_eq!(counts(storage), [(2, false), (0, false)], "{turned}");
                assert!(is_free(storage, 6) && !is_free(storage, 5), "{turned}");
            },
        );
    }
}

#[test]
fn a_member_whose_unit_no_table_counts_is_left_out_and_every_fill_waits_for_a_publish() {
    let apart = || prefixed_storage_with(|_| {});
    let makes: [(fn() -> Storage<TestPlatform>, u64); 3] =
        [(apart, 5), (sharing, 9), (sharing, 1 << 36)];
    for (make, unit) in makes {
        let (store, mut entries, _) = written_in(sharing, 3);
        let plants = plant(&mut entries, &[(1, unit), (2, unit)]);
        reopen(
            make,
            &store,
            (&entries, &plants),
            |storage, volume, control| {
                opened(storage, volume, control);
                let warm = volume.recovery_report().warm;
                let counts = (warm.installed, warm.omitted, warm.omitted_places);
                assert_eq!(counts, (1, 2, 2), "{unit}");
                assert_eq!(served(storage, volume, control, 3)[4..], [3; 40], "{unit}");
                assert_eq!(
                    units(storage).0,
                    9 - 3,
                    "{unit}: three first pages are taken"
                );
                let claim = |storage: &Storage<TestPlatform>| {
                    let budget = &mut WorkBudget::new(1 << 16);
                    storage.reserve(Some(0), Some(40), budget).err()
                };
                assert_eq!(claim(storage), Some(ReserveError::Bootstrapping), "{unit}");
                volume.replaced();
                assert_eq!(claim(storage), None, "{unit}");
                serve(storage);
                assert_eq!(units(storage).0, 9 - 1, "{unit}: key 3 holds its unit");
            },
        );
    }
}

#[test]
fn a_volume_that_a_plan_without_tables_refilled_serves_each_object_its_own_bytes_under_one_with_them()
 {
    const TAIL: u64 = 5;
    let (store, mut entries, _) = written_in(sharing, 3);
    let plants = plant(&mut entries, &[(1, TAIL), (2, TAIL)]);
    let refilled = {
        let storage = prefixed_storage_with(|_| {});
        let buffers = arena_with(4, 9);
        let (mut volume, control) = attach_over(&storage, &buffers, &store).unwrap();
        let load = handed(&storage, entries.clone());
        volume.assume_warm(load, fenced(&[])).unwrap();
        PARK.with(|park| park.set(true));
        opened(&storage, &mut volume, &control);
        PARK.with(|park| park.set(false));
        volume.replaced();
        let mut dev = Device { volume, control };
        for n in 11..=17 {
            drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
            let budget = &mut WorkBudget::new(1 << 20);
            let shard = crate::index::ShardIndex(0);
            storage.service_fills(shard, 8, budget).unwrap();
        }
        storage.start_capture(1024, true, 1024).unwrap();
        drain(&storage)
    };
    let start = |entry: &CaptureEntry| ExtentLocator::from_bits(entry.extents[0]).start_unit();
    assert!(
        refilled.iter().any(|entry| start(entry) == TAIL),
        "premise: a fill took the tail unit: {refilled:?}"
    );
    let left: Vec<(u64, u64)> = Vec::new();
    assert_eq!(plants.len(), 2, "premise");
    reopen(
        sharing,
        &store,
        (&refilled, &left),
        |storage, volume, control| {
            opened(storage, volume, control);
            assert_eq!(counted(storage, TAIL), (0, false));
            for n in (11..=17).chain([3]) {
                assert_eq!(served(storage, volume, control, n)[4..], [n; 40], "key {n}");
            }
            let mut reader = storage.register().unwrap();
            for n in [1, 2] {
                assert_eq!(read_or_miss(&mut reader, volume, control, &key(n)), None);
            }
        },
    );
}
