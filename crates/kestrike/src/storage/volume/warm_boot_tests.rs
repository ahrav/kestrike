use super::super::super::device::BlockWrite;
use super::super::super::device::sim::{Media, SimControl};
use super::super::super::extent::ExtentLocator;
use super::super::super::portable::boot_tests::{BOOT, HOST, here, witness};
use super::super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use super::super::super::portable::{
    BootStamp, BootWitness, ClockInput, ClockReason, PhysicalClock, Trust, Untrusted,
};
use super::super::super::publish_tests::key;
use super::super::super::readiness::State;
use super::super::super::recovery::checkpoint::Checkpoint;
use super::super::super::recovery::dated_tests::{
    dated_insert, dated_slot, packed_bodies, stamp_record,
};
use super::super::super::recovery::delta::{Block, Record};
use super::super::super::recovery::{CaptureEntry, LoadCause, LoadRefusal};
use super::super::super::store_tests::shard;
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{TestVolume, arena_with, attach_under_clock, fenced};
use super::super::super::{IO_UNIT, MetadataOutcome, Storage};
use super::super::helpers::PARK;
use super::WarmSource;
use super::read_tests::{
    checkpointed, inserting, load, manifest, plant_suffix, sourced, to_the_root_gate,
};
use super::tests::{live, read_or_miss, resident};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, NamedCheckpoint, Suffix};

const OBJECTS: u8 = 6;
const LIVE: u32 = 900_000;

struct Written {
    store: Media,
    entries: Vec<CaptureEntry>,
    named: NamedCheckpoint,
    layout: Layout,
    writer: u64,
}

fn written() -> Written {
    let (store, entries, named, layout, writer, _) = checkpointed(OBJECTS);
    Written {
        store,
        entries,
        named,
        layout,
        writer,
    }
}

fn object(entry: &CaptureEntry) -> u8 {
    (1..=OBJECTS)
        .find(|n| key(*n) == entry.key)
        .expect("a captured object")
}

fn live_second(entry: &CaptureEntry) -> u32 {
    LIVE + u32::from(object(entry))
}

fn with_seconds(written: &Written, objects: &[u8]) -> Vec<CaptureEntry> {
    let mut entries = written.entries.clone();
    for entry in &mut entries {
        if objects.contains(&object(entry)) {
            (entry.deadline_ns, entry.lifetime_ms) = (0, live_second(entry));
        }
    }
    entries
}

fn date(written: &Written, entries: &[CaptureEntry], stamp: Option<&BootStamp>) {
    let checkpoint = Checkpoint {
        shard: shard(),
        session: written.writer,
        capture: written.named.capture,
    };
    let units = dated_slot(BlockWrite::Atomic, checkpoint, entries, stamp);
    assert_eq!(units.len() as u32, written.named.units);
    let slot = u64::from(written.named.slot) * u64::from(written.layout.slot_units);
    let first = (FIRST_SLOT_UNIT + slot) as usize * IO_UNIT;
    let mut store = written.store.borrow_mut();
    for (at, unit) in units.iter().enumerate() {
        let start = first + at * IO_UNIT;
        store[start..start + IO_UNIT].copy_from_slice(&unit[..]);
    }
}

fn clock(trusted: bool, boot: Option<BootWitness>) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::with_script();
    if trusted {
        script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    }
    script.boot(boot);
    clock
}

fn relaunch<R>(
    written: &Written,
    ancestry: &[Suffix],
    clock: Box<dyn PhysicalClock>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let storage = sourced();
    let buffers = arena_with(4, 9);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let generation = authority.session.generation().get();
    let record = manifest(written.named, 0, ancestry, generation);
    let source = WarmSource::new(&record, written.layout, &authority.session, &fenced(&[]));
    authority.warm = source.map(Box::new);
    let (mut volume, control) =
        attach_under_clock(&storage, &buffers, &written.store, authority, clock).expect("attach");
    assert_eq!(volume.metadata.area.block_write(), BlockWrite::Atomic);
    PARK.with(|park| park.set(true));
    to_the_root_gate(&mut volume, &control);
    load(&mut volume, &control);
    let result = body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    result
}

fn deadline(storage: &Storage<TestPlatform>, entry: &CaptureEntry) -> u32 {
    storage.live_pool().unwrap().records()[entry.slot()].expires_at_s()
}

fn present<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, '_>,
    control: &SimControl,
) -> Vec<u8> {
    live(storage, volume);
    let mut reader = storage.register().unwrap();
    let served = (1..=OBJECTS).filter(|&n| {
        let bytes = read_or_miss(&mut reader, volume, control, &key(n));
        let whole = [&key(n)[..4], &[n; 40][..]].concat();
        assert!(bytes.as_ref().is_none_or(|bytes| *bytes == whole));
        bytes.is_some()
    });
    served.collect()
}

fn refused_on_the_clock(volume: &TestVolume<'_, '_>, storage: &Storage<TestPlatform>, what: &str) {
    let unrestorable = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    assert_eq!(volume.metadata_outcome(), unrestorable, "{what}");
    assert_eq!(volume.readiness(), State::Withheld, "{what}");
    assert_eq!(resident(storage), 0, "{what}");
    let warm = volume.recovery_report().warm;
    assert_eq!(warm.cause, Some(LoadCause::Clock), "{what}");
}

#[test]
fn a_same_boot_load_under_an_untrusted_reading_opens_warm_with_each_live_second_as_it_stood() {
    let written = written();
    let every: Vec<u8> = (1..=OBJECTS).collect();
    let entries = with_seconds(&written, &every);
    date(
        &written,
        &entries,
        Some(&BootStamp::of(&here(), written.writer)),
    );
    relaunch(
        &written,
        &[],
        clock(false, Some(here())),
        |storage, volume, control| {
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted), (u64::from(OBJECTS), 0));
            assert_eq!((warm.cause, warm.reason), (None, None));
            for entry in &entries {
                assert_eq!(deadline(storage, entry), live_second(entry));
            }
            let untrusted = Trust::Untrusted(Untrusted::NoSnapshot);
            assert_eq!(volume.report().clock.trust, Some(untrusted));
            assert_eq!(present(storage, volume, control), every);
        },
    );
}

#[test]
fn a_load_with_no_witness_or_on_another_boot_omits_each_live_second_or_is_refused_on_the_clock() {
    let elsewhere: [(&str, Option<BootWitness>); 5] = [
        ("no witness", None),
        (
            "another host",
            Some(witness("i-0fedcba9876543210", BOOT, 7, (100, 200))),
        ),
        (
            "another boot",
            Some(witness(
                HOST,
                "11111111-2222-4333-8444-555555555555",
                7,
                (100, 200),
            )),
        ),
        ("another marker", Some(witness(HOST, BOOT, 8, (100, 200)))),
        ("a suspend", Some(witness(HOST, BOOT, 7, (201, 300)))),
    ];
    for (what, boot) in elsewhere {
        let written = written();
        let entries = with_seconds(&written, &[1, 2, 3]);
        date(
            &written,
            &entries,
            Some(&BootStamp::of(&here(), written.writer)),
        );
        relaunch(
            &written,
            &[],
            clock(true, boot),
            |storage, volume, control| {
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{what}");
                let warm = volume.recovery_report().warm;
                assert_eq!((warm.installed, warm.omitted), (3, 3), "{what}");
                assert_eq!(present(storage, volume, control), [4, 5, 6], "{what}");
            },
        );
        relaunch(&written, &[], clock(false, boot), |storage, volume, _| {
            refused_on_the_clock(volume, storage, what);
            let missing = ClockReason::MissingInput(ClockInput::Segment);
            let warm = volume.recovery_report().warm;
            assert_ne!(warm.reason, Some(missing), "{what}");
            assert!(warm.reason.is_some(), "{what}");
        });
    }
}

#[test]
fn a_same_boot_load_of_a_slot_with_pairs_and_seconds_restores_both_under_a_trusted_reading_and_is_refused_on_the_clock_under_an_untrusted_one()
 {
    let written = written();
    let entries = with_seconds(&written, &[1, 2, 3]);
    date(
        &written,
        &entries,
        Some(&BootStamp::of(&here(), written.writer)),
    );
    relaunch(
        &written,
        &[],
        clock(true, Some(here())),
        |storage, volume, control| {
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.installed, warm.omitted), (u64::from(OBJECTS), 0));
            for entry in &entries {
                let second = deadline(storage, entry);
                match object(entry) <= 3 {
                    true => assert_eq!(second, live_second(entry)),
                    false => assert_ne!(second, live_second(entry)),
                }
            }
            assert_eq!(present(storage, volume, control), [1, 2, 3, 4, 5, 6]);
        },
    );
    relaunch(
        &written,
        &[],
        clock(false, Some(here())),
        |storage, volume, _| {
            refused_on_the_clock(volume, storage, "an untrusted reading");
        },
    );
}

#[test]
fn a_member_one_load_omitted_on_another_boot_stays_omitted_at_a_later_load_of_the_first_boot() {
    let other = witness(HOST, "11111111-2222-4333-8444-555555555555", 7, (100, 200));
    for left in ["a stamped suffix", "an unstamped suffix", "no suffix"] {
        let written = written();
        let entries = with_seconds(&written, &[1, 2, 3]);
        date(
            &written,
            &entries,
            Some(&BootStamp::of(&here(), written.writer)),
        );
        let between = written.writer + 2;
        relaunch(
            &written,
            &[],
            clock(true, Some(other)),
            |storage, volume, control| {
                assert_eq!(volume.tenure().get(), between);
                let warm = volume.recovery_report().warm;
                assert_eq!((warm.installed, warm.omitted), (3, 3), "{left}");
                assert_eq!(present(storage, volume, control), [4, 5, 6], "{left}");
            },
        );
        let first = Block {
            shard: shard(),
            session: between,
            lsn: 0,
        };
        let Record::Insert(mut joined) = inserting(&written.entries)(OBJECTS + 1) else {
            panic!("the maker makes an insert");
        };
        joined.session = between;
        let mut bodies = vec![dated_insert(&joined)];
        if left == "a stamped suffix" {
            bodies.insert(0, stamp_record(&BootStamp::of(&other, between)));
        }
        let blocks = packed_bodies(BlockWrite::Atomic, first, &bodies);
        let suffix = Suffix {
            session: between,
            start: 0,
            certified: blocks.len() as u64,
            end: blocks.len() as u64,
        };
        let ancestry: &[Suffix] = match left {
            "no suffix" => &[],
            _ => {
                plant_suffix(&written.store, &written.layout, 0, &blocks);
                std::slice::from_ref(&suffix)
            }
        };
        let joined = u64::from(!ancestry.is_empty());
        relaunch(
            &written,
            ancestry,
            clock(true, Some(here())),
            |storage, volume, _| {
                assert_eq!(volume.tenure().get(), between + 2, "{left}");
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{left}");
                let warm = volume.recovery_report().warm;
                assert_eq!((warm.installed, warm.omitted), (3 + joined, 3), "{left}");
                assert_eq!(resident(storage) as u64, 3 + joined, "{left}");
            },
        );
        relaunch(
            &written,
            ancestry,
            clock(false, Some(here())),
            |storage, volume, _| {
                refused_on_the_clock(volume, storage, left);
            },
        );
    }
}

#[test]
fn a_covered_load_refuses_a_two_extent_pair_on_the_clock_under_an_untrusted_reading_and_omits_it_expired_under_a_trusted_one()
 {
    for trusted in [true, false] {
        let written = written();
        let mut entries = with_seconds(&written, &[1, 2, 3, 4, 5]);
        let ends = entries.iter().flat_map(|entry| &entry.extents).map(|bits| {
            let locator = ExtentLocator::from_bits(*bits);
            locator.start_unit() + u64::from(locator.len_units())
        });
        let past = ends.max().unwrap();
        let wide = entries.iter_mut().find(|entry| object(entry) == 6).unwrap();
        (wide.deadline_ns, wide.lifetime_ms) = (2_000_000, 1);
        let second = ExtentLocator::new(past, 1).unwrap().bits();
        wide.extents.push(second);
        date(
            &written,
            &entries,
            Some(&BootStamp::of(&here(), written.writer)),
        );
        relaunch(
            &written,
            &[],
            clock(trusted, Some(here())),
            |storage, volume, control| {
                assert_eq!(volume.tenure().get(), written.writer + 2, "{trusted}");
                if trusted {
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                    let warm = volume.recovery_report().warm;
                    assert_eq!((warm.installed, warm.omitted), (5, 1));
                    assert_eq!(present(storage, volume, control), [1, 2, 3, 4, 5]);
                } else {
                    refused_on_the_clock(volume, storage, "an untrusted reading");
                    let warm = volume.recovery_report().warm;
                    assert!(warm.reason.is_some());
                }
            },
        );
    }
}

fn fail_unit_0(written: &Written) {
    let slot = u64::from(written.named.slot) * u64::from(written.layout.slot_units);
    let first = (FIRST_SLOT_UNIT + slot) as usize * IO_UNIT;
    written.store.borrow_mut()[first + IO_UNIT - 1] ^= 1;
}

#[test]
fn a_dated_slot_whose_unit_0_fails_is_refused_where_an_entry_holds_a_live_second_and_opens_where_each_holds_a_pair()
 {
    for live in [&[1u8][..], &[][..]] {
        let written = written();
        let entries = with_seconds(&written, live);
        date(
            &written,
            &entries,
            Some(&BootStamp::of(&here(), written.writer)),
        );
        fail_unit_0(&written);
        relaunch(
            &written,
            &[],
            clock(true, Some(here())),
            |storage, volume, control| {
                let warm = volume.recovery_report().warm;
                if live.is_empty() {
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                    assert_eq!((warm.installed, warm.omitted), (u64::from(OBJECTS), 0));
                    assert_eq!(present(storage, volume, control), [1, 2, 3, 4, 5, 6]);
                } else {
                    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
                    assert_eq!(volume.metadata_outcome(), stale);
                    assert_eq!(warm.cause, Some(LoadCause::Saved));
                    assert_eq!((warm.installed, warm.omitted), (0, 0));
                    assert_eq!(resident(storage), 0);
                }
            },
        );
    }
}
