//! A warm load rebuilds tail-unit counts from restored member entries.

use std::sync::Arc;

use super::super::super::budget::WorkBudget;
use super::super::super::device::sim::{Media, SimControl};
use super::super::super::extent::ExtentLocator;
use super::super::super::publication_tests::{drain as serve, publish};
use super::super::super::publish_tests::key;
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::checkpoint::Checkpoint;
use super::super::super::recovery::checkpoint_tests::{payload_of, unit_with};
use super::super::super::recovery::delta::{Block, Cause, Record, UNIT_LEN};
use super::super::super::recovery::delta_tests::{placed_body, remove as removal, sealed_bodies};
use super::super::super::recovery::{CaptureEntry, LoadRefusal};
use super::super::super::store_tests::shard;
use super::super::super::tail_page::{Member, ReadPlaces, TAIL_ROWS, TailPlace, member_tail};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{
    Device, TestVolume, arena_with, attach_over, block_write, fenced, prefix_layout,
};
use super::super::super::{
    IO_UNIT, MaintainDue, MetadataOutcome, OpenReason, ReserveError, Storage,
};
use super::super::helpers::PARK;
use super::super::journal_tests::prefixed_storage_with;
use super::WarmSource;
use super::read_tests::{
    WIDE_LAYOUT, checkpointed_on, inserting, load, manifest, plant_suffix, relaunch_sourced_on,
    wide_key, wide_with,
};
use super::sim_tests::SUFFIX_LIMITS;
use super::tests::{
    decoded, handed, live, many_with, read_or_miss, relaunch_in, replayed, served, settle, tick,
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

type Plants<'a> = (&'a [CaptureEntry], &'a [(u64, u64)]);

fn reopen<R>(
    make: fn() -> Storage<TestPlatform>,
    store: &Media,
    plants: Plants<'_>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    reopen_behind(make, store, plants, &[], body)
}

fn reopen_behind<R>(
    make: fn() -> Storage<TestPlatform>,
    store: &Media,
    (entries, rows): Plants<'_>,
    suffix: &[Member],
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let load = |storage: &Storage<TestPlatform>, _| handed(storage, entries.to_vec());
    relaunch_in(make, store, &[], load, |storage, volume, control| {
        let places = ReadPlaces::new(storage.pool().descriptor().slot_count);
        for &(allocation, unit) in rows {
            places.row(allocation, place(unit));
        }
        places.took(suffix.to_vec(), Vec::new());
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

pub(super) fn open_log(storage: &Storage<TestPlatform>, volume: &mut TestVolume<'_, '_>) {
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
    let shared = ExtentLocator::from_bits(entry_of(&mut entries, 2).extents[0]).start_unit();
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
            remove(storage, volume, control, 2);
            assert!(
                is_free(storage, shared),
                "key 2's removal returned its unit"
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
    plant(&mut entries, &[(1, 5), (2, 5)]);
    let [first, second] = [1, 2].map(|n| entry_of(&mut entries, n).clone());
    let rows = [
        (first.allocation, 5),
        (second.allocation, 7),
        (7 << 32 | 3, 5),
    ];
    let suffix = |entry: &CaptureEntry, session, unit| Member {
        allocation: entry.allocation,
        session,
        unit,
    };
    let suffix = [
        suffix(&first, first.session + 1, 6),
        suffix(&second, second.session, 5),
    ];
    reopen_behind(
        sharing,
        &store,
        (&entries, &rows),
        &suffix,
        |storage, volume, control| {
            opened(storage, volume, control);
            let counts =
                |storage: &Storage<TestPlatform>| [5, 6, 7].map(|unit| counted(storage, unit));
            assert_eq!(counts(storage), [(2, true), (0, true), (0, true)]);
            assert_eq!(units(storage).0, writer.0 - 3, "three tail units");
            volume.replaced();
            serve(storage);
            assert_eq!(counts(storage), [(2, false), (0, false), (0, false)]);
            let free = [5, 6, 7].map(|unit| is_free(storage, unit));
            assert_eq!(free, [false, true, true]);
        },
    );
}

fn member_of(record: Record, key: crate::index::Key) -> CaptureEntry {
    let Record::Insert(entry) = record else {
        panic!("the maker returns inserts: {record:?}");
    };
    CaptureEntry {
        key,
        tail: member_tail(40),
        ..entry
    }
}

#[test]
fn a_load_counts_each_member_by_the_unit_its_row_or_its_record_names() {
    let objects = (1..=4).map(|n| (wide_key(n), vec![n as u8; 40]));
    let writer = wide_with(|_| {});
    let (store, entries, named, layout, session, _) =
        checkpointed_on(&writer, WIDE_LAYOUT, objects);
    let of = |n| {
        (entries.iter())
            .find(|entry| entry.key == wide_key(n))
            .unwrap()
    };
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let slot = layout.prefix_unit(named.slot, 0).unwrap() as usize;
    let rows = [(1, 700), (2, 700), (3, 701)];
    for at in 0..2 {
        let range = (slot + at) * IO_UNIT..(slot + at + 1) * IO_UNIT;
        let mut medium = store.borrow_mut();
        let unit: &mut [u8; UNIT_LEN] = (&mut medium[range]).try_into().unwrap();
        let (mut payload, stride) = payload_of(block_write(), unit);
        let start = if at == 0 { 20 } else { 4 };
        payload[start] = 2;
        for (n, tail) in rows.iter().filter(|_| at == 1) {
            let row = entries.iter().position(|entry| entry.key == wide_key(*n));
            let row = &mut payload[start + 4 + row.unwrap() * stride..][..stride];
            row[68..70].copy_from_slice(&member_tail(40).to_le_bytes());
            row[75..80].copy_from_slice(&u64::to_le_bytes(*tail)[..5]);
        }
        unit_with((checkpoint, at), block_write(), &payload, unit);
    }
    let mut insert = inserting(&entries);
    let mut member = |n| member_of(insert(0), wide_key(n));
    let (replaced, replacement) = (member(5), member(5));
    let (older, newer, rewritten) = (member(6), member(6), member(2));
    let gone = |entry| removal(entry, Cause::Invalidate).body().unwrap().1;
    let bodies = [
        (2, gone(of(3))),
        (4, placed_body(&replaced, 702)),
        (
            5,
            [gone(&replaced), placed_body(&replacement, 703)].concat(),
        ),
        (4, placed_body(&older, 704)),
        (4, placed_body(&newer, 705)),
        (4, placed_body(&rewritten, 705)),
    ];
    let block = Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    plant_suffix(&store, &layout, 0, &[sealed_bodies(block, &bodies)]);
    let suffix = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    let counts = [
        (700, (1, true)),
        (701, (0, false)),
        (702, (0, false)),
        (703, (1, false)),
        (704, (0, true)),
        (705, (2, false)),
    ];
    for shared in [true, false] {
        let storage = wide_with(|volume| volume.shared_tails = shared);
        let source = |session: &crate::storage::Session| {
            let record = manifest(named, 0, &[suffix], session.generation().get());
            WarmSource::new(&record, layout, session, &fenced(&[]))
        };
        relaunch_sourced_on(storage, &store, 1, source, |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.recovery_report().warm;
            let members = if shared { (5, 0) } else { (1, 4) };
            assert_eq!((warm.installed, warm.omitted_places), members, "{shared}");
            for (unit, expected) in counts.iter().filter(|_| shared) {
                assert_eq!(counted(storage, *unit), *expected, "unit {unit}");
                assert_eq!(
                    is_free(storage, *unit),
                    *expected == (0, false),
                    "unit {unit}"
                );
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let read = read_or_miss(&mut reader, volume, control, &wide_key(4));
            assert_eq!(read.map(|bytes| bytes[4..].to_vec()), Some(vec![4; 40]));
        });
    }
}

#[test]
fn a_start_with_no_room_for_the_tables_refuses_a_volume_with_members_and_the_start_behind_it_has_them()
 {
    let lacks = || prefixed_storage_with(|volume| volume.tails_short = Some(4_097));
    refused_and_opened(lacks, 4_097);
    let without_a_figure = || prefixed_storage_with(|volume| volume.tails_short = Some(0));
    refused_and_opened(without_a_figure, 0);
}

fn refused_and_opened(short: fn() -> Storage<TestPlatform>, lacks_bytes: u64) {
    let (store, mut entries, _) = written_in(sharing, 3);
    let plants = plant(&mut entries, &[(1, 5), (2, 5)]);
    reopen(
        short,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            settle(volume, control);
            let refused = MetadataOutcome::Unloadable(LoadRefusal::Memory);
            assert_eq!(volume.metadata_outcome(), refused);
            assert_eq!(volume.recovery_report().warm.installed, 0);
            assert!(!volume.recovery.warm_droppable(), "the checkpoint is kept");
            assert_eq!(
                volume.open_reason(),
                OpenReason::SharedPages { lacks_bytes }
            );
            let budget = &mut WorkBudget::new(1 << 16);
            assert!(storage.reserve(Some(0), Some(40), budget).is_err());
        },
    );
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted_places), (3, 0));
        },
    );
    let (store, entries, _) = written_in(sharing, 3);
    reopen(
        short,
        &store,
        (&entries, &[]),
        |storage, volume, control| {
            opened(storage, volume, control);
            assert_eq!(
                volume.recovery_report().warm.installed,
                3,
                "no object has a row"
            );
            assert_eq!(served(storage, volume, control, 3)[4..], [3; 40]);
        },
    );
}

#[test]
fn a_member_whose_unit_no_table_counts_is_left_out_and_every_fill_waits_for_a_publish() {
    let apart = || prefixed_storage_with(|_| {});
    type Make = fn() -> Storage<TestPlatform>;
    let makes: [(Make, u64); 3] = [(apart, 5), (sharing, 9), (sharing, 1 << 36)];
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

/// The owner's entry reads such a member in its omitted count. One member of a shared tail page names a unit that
/// no table of the reopened volume counts, so the load has no usable tail unit for it and leaves it out. The load
/// had every pair and no fenced coverage, so that member is the conversion's whole omitted count. The account
/// that the owner builds for `entries.retention` once the load is decided, [`Retention::of`] over the volume's
/// recovery record, holds the member in `omitted` beside the two entries installed, with nothing expired. An
/// account that counts the entries skipped for an absent pair and for fenced coverage alone reads 0 there.
///
/// The case shows an input on which the promise of the record
/// `owner-report-entry-fills-owner-fields-from-own-state-and-observed` that the conversion's omitted count is the
/// entries skipped for an absent pair or for fenced coverage is not kept. The intake row
/// `escape-the-omitted-count-is-the-entries-skipped-for-an-absent-pair-or-fenced-coverage-not-kept-on-a-tail-member`
/// holds it.
///
/// [`Retention::of`]: crate::failover::report::Retention::of
#[test]
fn the_entry_s_omitted_count_holds_a_member_left_out_for_want_of_a_usable_tail_unit() {
    use crate::failover::report::Retention;
    let (store, mut entries, _) = written_in(sharing, 3);
    let plants = plant(&mut entries, &[(1, 9)]);
    reopen(
        sharing,
        &store,
        (&entries, &plants),
        |storage, volume, control| {
            opened(storage, volume, control);
            let warm = volume.recovery_report().warm;
            assert_eq!(
                (warm.installed, warm.omitted, warm.omitted_places),
                (2, 1, 1),
                "premise: the load left one entry out, the member with no usable tail unit"
            );
            assert!(volume.warm_decided(), "the commit decides the account");
            let account = Retention::of(&volume.recovery_record());
            assert_eq!(
                (account.installed, account.omitted, account.expired),
                (Some(2), Some(1), Some(0))
            );
        },
    );
}

/// The line that a host prints for a hold on every fill past the log's open names no failed unit where the load
/// has none. Two loads of whole units set that hold: one whose conversion omitted two members, since a storage
/// without the tables counts no place of theirs, and one that read a place which no member took, at the unit where
/// the payload of nine units ends.
#[test]
fn a_hold_past_the_open_behind_a_load_of_whole_units_prints_a_line_that_names_no_failed_unit() {
    use crate::storage::{FillHold, HeldCause};
    let apart = || prefixed_storage_with(|_| {});
    type Make = fn() -> Storage<TestPlatform>;
    let print = |what: &'static str, make: Make, stray: Option<(u64, u64)>, members: (u64, u64)| {
        let (store, mut entries, _) = written_in(sharing, 3);
        let mut rows = plant(&mut entries, &[(1, 5), (2, 5)]);
        rows.extend(stray);
        reopen(
            make,
            &store,
            (&entries, &rows),
            |storage, volume, control| {
                opened(storage, volume, control);
                let warm = volume.recovery_report().warm;
                assert_eq!((warm.installed, warm.omitted_places), members, "{what}");
                let damage = (
                    warm.failed_units,
                    warm.unread_units,
                    warm.failed_reads.count(),
                );
                assert_eq!(damage, (0, 0, 0), "{what}: premise: every unit is whole");
                let held = volume.fills_held();
                let Some(FillHold {
                    cause: HeldCause::Unit,
                    units,
                }) = held
                else {
                    panic!("{what}: behind the log's open the volume holds {held:?}");
                };
                let wait = crate::host::serve::FillsWait {
                    held,
                    held_since: None,
                    waiting: None,
                    awaits_certified: false,
                };
                (what, units, wait.to_string())
            },
        )
    };
    // Both loads print ahead of the comparison, so a wrong sentence shows under each cause.
    let printed = [
        print("the conversion omitted places", apart, None, (1, 2)),
        print(
            "a place at the tail bound",
            sharing,
            Some((7 << 32 | 3, 9)),
            (3, 0),
        ),
    ];
    let expected = printed.each_ref().map(|(what, units, _)| {
        let line = format!(
            "fills: {units} units held until the first Publish, as the load left something its restored \
             units do not cover, since the load"
        );
        (*what, *units, line)
    });
    assert_eq!(printed, expected);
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

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        a_tail_unit_an_omitted_member_names_stays_taken_until_the_first_publish,
        negative_control_a_count_of_the_installed_members_alone_frees_a_unit_the_checkpoint_names,
        each_service_call_at_its_minimum_gives_back_one_marked_unit_behind_the_first_publish,
        a_tail_page_opens_behind_a_lost_checkpoint_unit_only_once_a_publish_is_acknowledged,
        a_tail_unit_inside_a_restored_extent_refuses_an_installed_member_and_stays_the_extent_s_for_an_omitted_one,
        a_tail_unit_holds_as_many_restored_members_as_a_page_has_rows,
        a_member_that_the_load_read_and_did_not_install_marks_its_unit,
        a_load_counts_each_member_by_the_unit_its_row_or_its_record_names,
        a_start_with_no_room_for_the_tables_refuses_a_volume_with_members_and_the_start_behind_it_has_them,
        a_member_whose_unit_no_table_counts_is_left_out_and_every_fill_waits_for_a_publish,
        the_entry_s_omitted_count_holds_a_member_left_out_for_want_of_a_usable_tail_unit,
        a_volume_that_a_plan_without_tables_refilled_serves_each_object_its_own_bytes_under_one_with_them,
    }
}
