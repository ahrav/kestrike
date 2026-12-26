use super::super::Stage;
use super::{
    CaptureEntry, LoadCause, LoadRefusal, LookupError, MetadataOutcome, TestVolume, handed, key,
    live, lookup, named, printed, reach, relaunch, relaunch_in, resident, served, settle, units,
    wide, written, written_in,
};
use crate::index::BucketView;
use crate::storage::config::StorageConfig;
use crate::storage::device::sim::SimControl;
use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use crate::storage::portable::{ClockOther, ClockReason, Untrusted};
use crate::storage::publish_tests::{PAGE, budget, index_config, storage_config, storage_from};
use crate::storage::recovery::checkpoint::SlotLoad;
use crate::storage::volume::clock::Clock;

fn deadline(entry: &CaptureEntry) -> u64 {
    entry.deadline_ns
}

fn scripted(volume: &mut TestVolume<'_, '_>, earliest: u64) {
    let (clock, script) = ScriptedClock::with_script();
    script.trusted(earliest, earliest + 2_000_000);
    volume.clock = Clock::new(clock);
}

fn suffix_pair_at(place: usize) -> impl FnOnce(&mut SlotLoad) {
    move |load| {
        load.suffix.paired = place as u64;
    }
}

#[test]
fn the_final_reading_judges_both_suffix_positions() {
    for (untrusted, place) in [(false, 0), (true, 1)] {
        let (store, entries, _) = written(1);
        relaunch(
            &store,
            |storage, _| {
                let mut load = handed(storage, entries);
                suffix_pair_at(place)(&mut load);
                load
            },
            |_, volume, control| {
                let (clock, script) = ScriptedClock::with_script();
                if !untrusted {
                    script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
                }
                script.observe(|| 1);
                volume.clock = Clock::new(clock);
                settle(volume, control);
                assert_eq!(script.observed().len(), 1);
                let expected = if untrusted {
                    MetadataOutcome::Unloadable(LoadRefusal::Unrestorable)
                } else {
                    MetadataOutcome::Open
                };
                assert_eq!(volume.metadata_outcome(), expected, "suffix {place}");
                let warm = volume.recovery_record().warm;
                assert_eq!(warm.cause, untrusted.then_some(LoadCause::Clock));
                assert_eq!(
                    warm.reason,
                    untrusted.then_some(ClockReason::Other(ClockOther::Provider(
                        crate::storage::portable::ProviderCause::new(Untrusted::NoSnapshot)
                            .unwrap(),
                    ))),
                    "suffix {place}"
                );
            },
        );
    }
}

#[test]
fn legacy_and_paired_entries_follow_their_own_stored_pairs() {
    let (store, mut entries, _) = written(2);
    (entries[0].deadline_ns, entries[0].lifetime_ms) = (0, 0);
    let past = deadline(&entries[1]) + 3_600_000_000_000;
    let (absent, other) = (entries[0].key[0], entries[1].key[0]);
    for (earliest, rows, omitted) in [(TEST_EARLIEST, 1, 1), (past, 0, 2)] {
        relaunch(
            &store,
            |storage, _| handed(storage, entries.clone()),
            |storage, volume, control| {
                scripted(volume, earliest);
                settle(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                let warm = volume.metadata.warm.as_ref().unwrap();
                let reported = volume.recovery_record().warm;
                assert_eq!((warm.rows(), reported.omitted), (rows, omitted));
                assert_eq!(resident(storage), rows as usize);
                live(storage, volume);
                let mut reader = storage.register().unwrap();
                let first = lookup(&mut reader, &key(absent), 4);
                assert!(
                    matches!(first, Err(LookupError::Missing)),
                    "legacy key at {earliest}: {first:?}"
                );
                if rows == 1 {
                    assert_eq!(
                        served(storage, volume, control, other),
                        [&key(other)[..4], &[other; 40][..]].concat()
                    );
                } else {
                    let second = lookup(&mut reader, &key(other), 4);
                    assert!(
                        matches!(second, Err(LookupError::Missing)),
                        "paired key at {earliest}: {second:?}"
                    );
                }
            },
        );
    }
}

fn restart_once(
    store: &crate::storage::device::sim::Media,
    entries: &[CaptureEntry],
    trusted: Option<u64>,
) -> (MetadataOutcome, u64, u64, (u64, u64), usize) {
    relaunch(
        store,
        |storage, _| handed(storage, entries.to_vec()),
        |storage, volume, control| {
            match trusted {
                Some(earliest) => scripted(volume, earliest),
                None => volume.clock = Clock::new(ScriptedClock::untrusted()),
            }
            settle(volume, control);
            let outcome = volume.metadata_outcome();
            if outcome == MetadataOutcome::Open {
                live(storage, volume);
            }
            let warm = volume.recovery_record().warm;
            (
                outcome,
                warm.installed,
                warm.omitted,
                units(storage),
                resident(storage),
            )
        },
    )
}

#[test]
fn three_starts_across_an_expiring_deadline_preserve_the_volume_and_expire_once() {
    let (store, entries, writer) = written(2);
    let past = deadline(&entries[0]) + 3_600_000_000_000;
    let pristine = (writer.0 + 2, writer.1 + 2);
    let first = restart_once(&store, &entries, Some(past));
    assert_eq!(first, (MetadataOutcome::Open, 0, 2, pristine, 0));
    let second = restart_once(&store, &entries, None);
    assert_eq!(
        second,
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            0,
            0,
            pristine,
            0,
        )
    );
    let third = restart_once(&store, &entries, Some(past));
    assert_eq!(third, first);
}

#[test]
fn a_deadline_between_conversion_and_live_never_serves_the_expired_entry() {
    let (store, entries, _) = written(1);
    relaunch(
        &store,
        |storage, _| handed(storage, entries),
        |storage, volume, control| {
            let (clock, script) = ScriptedClock::with_script();
            script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
            volume.clock = Clock::new(clock);
            reach(volume, control, Stage::Install);
            storage.platform.ticks(&[Some(u64::MAX / 2)]);
            settle(volume, control);
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(matches!(
                lookup(&mut reader, &key(1), 4),
                Err(LookupError::Expired)
            ));
        },
    );
}
