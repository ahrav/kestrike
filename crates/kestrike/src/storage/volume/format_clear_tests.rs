//! The first format clears the delta region on the simulated device.

use std::rc::Rc;

use super::super::device::sim::{
    Captured, Fault, Media, Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, media,
    sim_attached,
};
use super::super::device::{BlockWrite, BufferArena, DeviceStatus, Operation};
use super::super::owner::Storage;
use super::super::recovery::{FormatId, HeldBack, Labeled, MetadataOutcome, Slot};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    DEPTH, OneBlock, TestVolume, decoded_roots, facts_for, fixture_format,
};
use super::bootstrap_tests::{arena_maintaining, attach_with, hold_new, submitted, tick};
use super::volume_tests::storage_changed;
use crate::failover::records::{Layout, UNIT_ENTRIES};
use crate::storage::ServingAuthority;

const UNIT: u64 = 4096;

/// `used_media` uses `USED` to represent preexisting media contents.
const USED: u8 = 0xEE;

/// Under `SMALL`, the delta region spans units 15 through 39: 102,400 bytes starting at byte 61,440.
const SMALL: Layout = Layout {
    units: 40,
    slots: 3,
    slot_units: 2,
    entries: UNIT_ENTRIES as u32,
};
const SMALL_AT: u64 = 15 * UNIT;

/// Under `PLAN`, the delta region spans units 213 through 1,239: 4,206,592 bytes starting at byte 872,448.
const PLAN: Layout = Layout {
    units: 1240,
    slots: 4,
    slot_units: 51,
    entries: 2048,
};

fn storage_under(layout: Layout) -> Storage<TestPlatform> {
    let grown = layout.units - 16;
    storage_changed(2, |volume| {
        volume.metadata_units += grown;
        volume.raw_bytes += grown as usize * UNIT as usize;
    })
    .expect("valid")
}

fn used_media(bytes: u64) -> Media {
    let store = media(bytes);
    store.borrow_mut().fill(USED);
    store
}

fn device(store: &Media, transfer: u32) -> (SimDisk, SimControl) {
    let capacity = store.borrow().len() as u64;
    let config = SimConfig {
        seed: 7,
        capacity,
        queue_depth: u32::from(DEPTH),
        max_transfer: transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    sim_attached(config, Rc::clone(store), facts_for(capacity, transfer))
}

fn attach<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    disk: SimDisk,
    layout: Layout,
) -> TestVolume<'s, 'a> {
    attach_with(
        storage,
        arena,
        disk,
        ServingAuthority::fixture().laid_out(layout),
    )
}

fn run(volume: &mut TestVolume<'_, '_>, control: &SimControl, ticks: usize) -> MetadataOutcome {
    for _ in 0..ticks {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        tick(volume, control);
    }
    volume.metadata_outcome()
}

fn written(control: &SimControl) -> Vec<(u64, u32)> {
    let events = control.capture().events;
    let write = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } => Some((device.start(), device.byte_len())),
        _ => None,
    };
    events.iter().filter_map(write).collect()
}

fn runs(at: u64, count: u64, (len, last): (u32, u32)) -> Vec<(u64, u32)> {
    let run = |n: u64| {
        (
            at + n * u64::from(len),
            if n + 1 == count { last } else { len },
        )
    };
    (0..count).map(run).collect()
}

const ROOTS: [(u64, u32); 2] = [(0, 4096), (4096, 4096)];

fn generations(store: &Media) -> [Option<u64>; 2] {
    let roots = super::super::recovery::Layout {
        unit: 4096,
        metadata_units: SMALL.units,
    };
    decoded_roots(store, roots).map(|root| root.map(|(_, root)| root.generation))
}

fn holds_zeros_in(store: &Media, zeroed: std::ops::Range<usize>) {
    let bytes = store.borrow();
    assert!(
        bytes[zeroed.clone()].iter().all(|&byte| byte == 0),
        "the region reads zero"
    );
    let kept = bytes[2 * 4096..zeroed.start]
        .iter()
        .chain(&bytes[zeroed.end..]);
    assert!(
        kept.copied().all(|byte| byte == USED),
        "a byte outside the region changed"
    );
}

/// With two invalid roots, format clears the delta region, then writes root A and root B in order. On both atomic and sealed areas, each write completes before the next starts. Each clear writes the minimum of the remaining delta bytes, the maintenance buffer size, and the device's transfer limit. Bytes outside the delta region and root blocks retain their contents.
#[test]
fn a_first_format_zeros_the_delta_region_in_runs_of_the_largest_write_ahead_of_both_roots() {
    // The cases exercise equal limits, a smaller maintenance buffer, and a smaller device transfer limit.
    let shapes = [
        ((16_384, 16_384), (7, (16_384, 4_096))),
        ((4_096, 16_384), (25, (4_096, 4_096))),
        ((16_384, 8_192), (13, (8_192, 4_096))),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for ((buffer, transfer), (count, lens)) in shapes {
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, buffer));
            let store = used_media(1 << 22);
            let (disk, control) = device(&store, transfer);
            let mut volume = attach(&storage, &arena, disk, SMALL);
            assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
            assert_eq!(written(&control), [], "{write:?}: the probe writes nothing");
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            assert_eq!(
                run(&mut volume, &control, 64),
                MetadataOutcome::Open,
                "{write:?}"
            );
            let mut expected = runs(SMALL_AT, count, lens);
            expected.extend(ROOTS);
            assert_eq!(written(&control), expected, "{write:?} {buffer} {transfer}");
            let tokens = submitted(&control, Operation::Write);
            for pair in tokens.windows(2) {
                let delivered = super::bootstrap_tests::positions(&control, pair[0].0).1;
                let next = super::bootstrap_tests::positions(&control, pair[1].0).0;
                assert!(delivered.is_some_and(|at| at < next), "one write at a time");
            }
            holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
            assert_eq!(generations(&store), [Some(volume.session()); 2]);
        }
    }
}

#[test]
fn the_plan_s_delta_region_takes_257_commands_of_its_16384_byte_buffer_on_an_atomic_and_on_a_sealed_area()
 {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let (storage, arena) = (storage_under(PLAN), arena_maintaining(1, 16_384));
        let store = used_media(1 << 24);
        let (disk, control) = device(&store, 262_144);
        let mut volume = attach(&storage, &arena, disk, PLAN);
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        assert_eq!(
            run(&mut volume, &control, 600),
            MetadataOutcome::Open,
            "{write:?}"
        );
        let mut expected = runs(872_448, 257, (16_384, 12_288));
        expected.extend(ROOTS);
        assert_eq!(written(&control), expected, "{write:?}");
        let cleared: u64 = expected[..257].iter().map(|&(_, len)| u64::from(len)).sum();
        assert_eq!(cleared, 4_206_592);
        holds_zeros_in(&store, 872_448..1240 * 4096);
    }
}

#[test]
fn a_crash_behind_each_clear_command_leaves_two_invalid_roots_and_the_next_format_clears_the_whole_region()
 {
    let all = runs(SMALL_AT, 7, (16_384, 4_096));
    // When `landed == all.len()`, the crash interrupts slot A's root write after every clear command has landed.
    for landed in 0..=all.len() {
        let store = used_media(1 << 22);
        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        let (mut seen, mut released) = (0, 0);
        let mut outstanding = None;
        for _ in 0..64 {
            if let [(token, start)] = hold_new(&control, &mut seen)[..] {
                if released == landed {
                    outstanding = Some(start);
                    break;
                }
                control.release(token);
                released += 1;
            }
            tick(&mut volume, &control);
        }
        let next = all.get(landed).map_or(0, |&(start, _)| start);
        assert_eq!(outstanding, Some(next), "{landed} commands landed");
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
        // Dropping `volume` models a crash that discards the held write.
        drop(volume);
        assert_eq!(generations(&store), [None; 2], "{landed}");
        let cleared = all[..landed]
            .iter()
            .map(|&(_, len)| len as usize)
            .sum::<usize>();
        holds_zeros_in(&store, SMALL_AT as usize..SMALL_AT as usize + cleared);

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        assert_eq!(
            run(&mut volume, &control, 64),
            MetadataOutcome::Unformatted,
            "{landed}"
        );
        assert_eq!(
            written(&control),
            [],
            "{landed}: the start writes nothing before a format"
        );
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        assert_eq!(
            run(&mut volume, &control, 64),
            MetadataOutcome::Open,
            "{landed}"
        );
        let mut expected = all.clone();
        expected.extend(ROOTS);
        assert_eq!(written(&control), expected, "{landed}");
        holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
    }
}

/// `faulted(i)` selects writes for I/O failure by zero-based submission index. `format_faulting` returns each write's start, length, and submitted bytes in submission order.
fn format_faulting(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    faulted: impl Fn(usize) -> bool,
) -> Vec<((u64, u32), Vec<u8>)> {
    volume
        .format_from(fixture_format)
        .expect("two invalid roots");
    let mut sent = Vec::new();
    for _ in 0..64 {
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        for (token, _) in submitted(control, Operation::Write).split_off(sent.len()) {
            let bytes = control.submitted(token).expect("pending");
            if faulted(sent.len()) {
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
            sent.push(bytes);
        }
        control.tick(64);
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
    }
    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    written(control).into_iter().zip(sent).collect()
}

fn blank_slots() -> Media {
    let store = used_media(1 << 22);
    store.borrow_mut()[..2 * 4096].fill(0);
    store
}

#[test]
fn a_first_format_that_the_guard_holds_back_leaves_every_byte_of_the_delta_region_unwritten() {
    const BTRFS: usize = 65_536 + 64;
    assert!((SMALL_AT as usize..40 * 4096).contains(&BTRFS), "premise");
    let labels = [Labeled::Unlabeled, Labeled::Pending(FormatId([0x42; 16]))];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (label, signed) in labels.into_iter().flat_map(|l| [(l, false), (l, true)]) {
            let case = format!("{write:?} {label:?}, a signature behind blank slots {signed}");
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let store = if signed {
                blank_slots()
            } else {
                used_media(1 << 22)
            };
            if signed {
                store.borrow_mut()[BTRFS..][..8].copy_from_slice(b"_BHRfS_M");
            }
            let before = store.borrow().clone();
            let (disk, control) = device(&store, 16_384);
            let authority = ServingAuthority::fixture().laid_out(SMALL).labeled(label);
            let mut volume = attach_with(&storage, &arena, disk, authority);
            volume.guard_first_format();
            let outcome = run(&mut volume, &control, 128);
            assert_eq!(outcome, MetadataOutcome::Unformatted, "{case}");
            let held = volume.first_format_held();
            let expected = match held {
                Some(HeldBack::Signature) => signed,
                Some(HeldBack::Pattern { slot, block, .. }) => {
                    !signed && (slot, block) == (Slot::A, 0)
                }
                _ => false,
            };
            assert!(expected, "{case}: {held:?}");
            assert_eq!(
                volume.format_from(fixture_format),
                Err(MetadataOutcome::Unformatted),
                "{case}"
            );
            for _ in 0..8 {
                tick(&mut volume, &control);
            }
            assert_eq!(written(&control), [], "{case}");
            assert!(*store.borrow() == before, "{case}: a byte changed");
        }
    }
}

#[test]
fn a_guarded_first_format_reads_both_slots_twice_and_then_each_signature_place_ahead_of_its_first_write()
 {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let store = blank_slots();
        let (disk, control) = device(&store, 16_384);
        let authority = ServingAuthority::fixture().laid_out(SMALL);
        let authority = authority.labeled(Labeled::Unlabeled);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        volume.guard_first_format();
        assert_eq!(
            run(&mut volume, &control, 128),
            MetadataOutcome::Unformatted,
            "{write:?}"
        );
        assert_eq!(volume.first_format_held(), None, "{write:?}");
        assert_eq!(written(&control), [], "{write:?}");
        let reads = submitted(&control, Operation::Read);
        let starts: Vec<u64> = reads.iter().map(|&(_, start)| start).collect();
        let places: Vec<u64> = [16_384, 65_536]
            .into_iter()
            .chain((131_072..262_144).step_by(16_384))
            .collect();
        let (probes, looks) = starts.split_at(starts.len() - places.len());
        assert_eq!(looks, places, "{write:?}: {starts:?}");
        for slot in [0, 4096] {
            let read = probes.iter().filter(|&&start| start == slot).count();
            assert_eq!(read, 2, "{write:?}: {starts:?}");
        }
        volume
            .format_from(fixture_format)
            .expect("the look passed two invalid roots");
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        let mut expected = runs(SMALL_AT, 7, (16_384, 4_096));
        expected.extend(ROOTS);
        assert_eq!(written(&control), expected, "{write:?}");
        assert_eq!(generations(&store), [Some(volume.session()); 2]);
    }
}

#[test]
fn a_clear_command_that_fails_past_its_retries_ends_the_format_and_writes_no_root() {
    let store = used_media(1 << 22);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let sent = format_faulting(&mut volume, &control, |_| true);
    // The storage's `metadata_retries` is 2, so the region's first run goes out three times.
    let first = ((SMALL_AT, 16_384), vec![0; 16_384]);
    assert_eq!(sent, [first.clone(), first.clone(), first]);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
    assert!(storage.is_closed());
    assert_eq!(volume.format(), Err(MetadataOutcome::MetadataFailed));
    for _ in 0..4 {
        tick(&mut volume, &control);
    }
    assert_eq!(
        written(&control).len(),
        3,
        "the ended format writes nothing more"
    );
    assert_eq!(generations(&store), [None; 2]);
    holds_zeros_in(&store, SMALL_AT as usize..SMALL_AT as usize);
}

#[test]
fn a_clear_command_that_fails_once_is_written_again_over_its_own_range_and_the_format_opens() {
    let store = used_media(1 << 22);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let sent = format_faulting(&mut volume, &control, |write| write == 1);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let mut expected = runs(SMALL_AT, 7, (16_384, 4_096));
    expected.insert(1, expected[1]);
    expected.extend(ROOTS);
    let ranges: Vec<_> = sent.iter().map(|&(range, _)| range).collect();
    assert_eq!(ranges, expected);
    assert!(
        sent[..8]
            .iter()
            .all(|(_, bytes)| bytes.iter().all(|&byte| byte == 0))
    );
    holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
    assert_eq!(generations(&store), [Some(volume.session()); 2]);
}
