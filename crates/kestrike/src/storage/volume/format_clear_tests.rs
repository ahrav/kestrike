//! A first format and a cold RESET over valid roots clear the delta region on the simulated device.

use std::rc::Rc;

use super::super::device::sim::{
    Captured, Fault, Media, Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, media,
    sim_attached,
};
use super::super::device::{BlockWrite, BufferArena, DeviceStatus, Operation};
use super::super::owner::Storage;
use super::super::recovery::{FormatId, HeldBack, Labeled, MetadataOutcome, Slot, StoreLabel};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    DEPTH, OneBlock, TestVolume, decoded_roots, facts_for, fixture_format,
};
use super::bootstrap_tests::{
    FORMAT, STALE, arena_maintaining, attach_with, hold_new, place, reset_at, submitted, tick,
};
use super::gate_fixture::{ZeroClock, bounds_of, limits};
use super::helpers::PARK;
use super::volume_tests::storage_changed;
use crate::failover::records::{Layout, UNIT_ENTRIES};
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::device::CommandToken;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{Block, Cause, verifies};
use crate::storage::recovery::delta_tests::{packed_as, remove, wide};
use crate::storage::recovery::session_at;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{MEDIA, attach_under};
use crate::storage::warm_sim as warm;
use crate::storage::{Readiness, ServingAuthority};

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

fn formats(store: &Media) -> [Option<(FormatId, u64)>; 2] {
    let roots = super::super::recovery::Layout {
        unit: 4096,
        metadata_units: SMALL.units,
    };
    decoded_roots(store, roots).map(|root| root.map(|(format, root)| (format, root.generation)))
}

fn generations(store: &Media) -> [Option<u64>; 2] {
    formats(store).map(|root| root.map(|(_, generation)| generation))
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
fn a_cold_open_under_the_plan_s_layout_takes_257_clear_commands_of_its_16384_byte_buffer_on_an_atomic_and_on_a_sealed_area()
 {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let store = used_media(1 << 24);
        let cold_open = |formats: bool| {
            let (storage, arena) = (storage_under(PLAN), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 262_144);
            let mut volume = attach(&storage, &arena, disk, PLAN);
            if formats {
                assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
                volume
                    .format_from(fixture_format)
                    .expect("two invalid roots");
            }
            assert_eq!(
                run(&mut volume, &control, 600),
                MetadataOutcome::Open,
                "{write:?}"
            );
            written(&control)
        };
        let mut expected = runs(872_448, 257, (16_384, 12_288));
        expected.extend(ROOTS);
        assert_eq!(cold_open(true), expected, "{write:?}: the first format");
        let cleared: u64 = expected[..257].iter().map(|&(_, len)| u64::from(len)).sum();
        assert_eq!(cleared, 4_206_592);
        holds_zeros_in(&store, 872_448..1240 * 4096);
        store.borrow_mut()[872_448..1240 * 4096].fill(USED);
        assert_eq!(
            cold_open(false),
            expected,
            "{write:?}: the cold RESET over the format's roots"
        );
        holds_zeros_in(&store, 872_448..1240 * 4096);
    }
}

/// The held write marks the crash point: exactly `landed` writes precede it. The helper returns `None` if the write does not appear within 64 polls.
fn outstanding_behind(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    landed: usize,
) -> Option<(CommandToken, u64)> {
    let (mut seen, mut released) = (0, 0);
    for _ in 0..64 {
        if let [(token, start)] = hold_new(control, &mut seen)[..] {
            if released == landed {
                return Some((token, start));
            }
            control.release(token);
            released += 1;
        }
        tick(volume, control);
    }
    None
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
        let outstanding = outstanding_behind(&mut volume, &control, landed).map(|held| held.1);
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

/// All nine crash points leave two valid roots. Only `landed == 8` leaves roots from different sessions: slot A holds `crashed`, and slot B holds `formatted`.
#[test]
fn a_crash_at_each_write_of_a_cold_reset_leaves_valid_roots_and_the_next_reset_clears_the_whole_region()
 {
    let all = runs(SMALL_AT, 7, (16_384, 4_096));
    let order: Vec<u64> = all.iter().chain(&ROOTS).map(|&(start, _)| start).collect();
    for landed in 0..order.len() {
        let store = used_media(1 << 22);
        let formatted = {
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 16_384);
            let mut volume = attach(&storage, &arena, disk, SMALL);
            assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
            volume.session()
        };
        store.borrow_mut()[SMALL_AT as usize..40 * 4096].fill(USED);

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let crashed = crate::storage::upcoming_session();
        let mut volume = attach(&storage, &arena, disk, SMALL);
        let outstanding = outstanding_behind(&mut volume, &control, landed).map(|held| held.1);
        assert_eq!(outstanding, Some(order[landed]), "{landed} writes landed");
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
        drop(volume);
        let roots = match landed {
            8 => [Some(crashed), Some(formatted)],
            _ => [Some(formatted); 2],
        };
        assert_eq!(generations(&store), roots, "{landed}");
        let cleared = all[..landed.min(7)]
            .iter()
            .map(|&(_, len)| len as usize)
            .sum::<usize>();
        holds_zeros_in(&store, SMALL_AT as usize..SMALL_AT as usize + cleared);

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        assert_eq!(
            run(&mut volume, &control, 64),
            MetadataOutcome::Open,
            "{landed}"
        );
        let mut expected = all.clone();
        expected.extend(match landed {
            8 => [ROOTS[1], ROOTS[0]],
            _ => ROOTS,
        });
        assert_eq!(written(&control), expected, "{landed}");
        holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
        assert!(volume.session() > crashed.max(formatted), "{landed}");
        assert_eq!(generations(&store), [Some(volume.session()); 2]);
    }
}

#[test]
fn a_cold_reset_over_a_lower_root_of_another_format_id_clears_that_root_s_delta_block_ahead_of_slot_a_and_a_stop_inside_the_clear_leaves_both_roots()
 {
    let all = runs(SMALL_AT, 7, (16_384, 4_096));
    let first = SMALL_AT as usize..(SMALL_AT + UNIT) as usize;
    for landed in 0..=all.len() {
        let store = used_media(1 << 22);
        let earlier = crate::storage::next_session();
        let (low, high) = (earlier.get(), crate::storage::next_session().get());
        let slots = super::super::recovery::Layout {
            unit: 4096,
            metadata_units: SMALL.units,
        };
        place(&store, slots, STALE, &reset_at(low), Slot::A);
        place(&store, slots, FORMAT, &reset_at(high), Slot::B);
        let block = Block {
            shard: earlier.shard(),
            session: low,
            lsn: 0,
        };
        let sealed = packed_as(block, &[remove(&wide(0, 0, 1), Cause::Evict)]);
        store.borrow_mut()[first.clone()].copy_from_slice(&sealed[0][..]);
        let stands = |store: &Media| {
            let unit = &store.borrow()[first.clone()];
            verifies(Crc32c::detect(), BlockWrite::Atomic, block, low, unit)
        };
        assert!(
            stands(&store),
            "premise: the region's first unit verifies as delta block 0 of the lower root's session"
        );

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        let outstanding = outstanding_behind(&mut volume, &control, landed).map(|held| held.1);
        let next = all.get(landed).map_or(0, |&(start, _)| start);
        assert_eq!(outstanding, Some(next), "{landed} clear commands landed");
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
        drop(volume);
        assert_eq!(
            formats(&store),
            [Some((STALE, low)), Some((FORMAT, high))],
            "{landed}: the stop leaves both roots"
        );
        assert_eq!(
            stands(&store),
            landed == 0,
            "{landed}: the first clear command zeros the block"
        );
        if landed > 0 {
            let cleared = all[..landed]
                .iter()
                .map(|&(_, len)| len as usize)
                .sum::<usize>();
            holds_zeros_in(&store, SMALL_AT as usize..SMALL_AT as usize + cleared);
        }

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        assert_eq!(
            run(&mut volume, &control, 64),
            MetadataOutcome::Open,
            "{landed}"
        );
        let mut expected = all.clone();
        expected.extend(ROOTS);
        assert_eq!(
            written(&control),
            expected,
            "{landed}: the whole region, then slot A, then slot B"
        );
        holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
        assert_eq!(volume.format_id(), Some(FORMAT), "{landed}");
        assert_eq!(
            formats(&store),
            [Some((FORMAT, volume.session())); 2],
            "{landed}"
        );
    }
}

#[test]
fn an_adoption_over_valid_roots_of_a_store_with_no_label_record_clears_the_whole_region_ahead_of_both_roots()
 {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let under = |attempts| {
            ServingAuthority::fixture_under(session_at(1, attempts))
                .laid_out(SMALL)
                .store_labeled(StoreLabel::Unrecorded)
        };
        let store = used_media(1 << 22);
        {
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 16_384);
            let mut volume = attach_with(&storage, &arena, disk, under(2));
            let outcome = run(&mut volume, &control, 64);
            assert_eq!(outcome, MetadataOutcome::Unformatted, "{write:?}");
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        }
        store.borrow_mut()[SMALL_AT as usize..40 * 4096].fill(USED);

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach_with(&storage, &arena, disk, under(3));
        let outcome = run(&mut volume, &control, 64);
        assert_eq!(outcome, MetadataOutcome::Bootstrapping, "{write:?}");
        assert!(volume.adoption().is_some(), "{write:?}");
        assert_eq!(written(&control), [], "{write:?}: ahead of the adoption");

        volume.adopt();
        let outcome = run(&mut volume, &control, 64);
        assert_eq!(outcome, MetadataOutcome::Open, "{write:?}");
        let mut expected = runs(SMALL_AT, 7, (16_384, 4_096));
        expected.extend(ROOTS);
        assert_eq!(written(&control), expected, "{write:?}");
        holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
        assert_eq!(generations(&store), [Some(volume.session()); 2]);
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
            assert_eq!(
                volume.format_from(fixture_format),
                Err(MetadataOutcome::Unformatted),
                "{case}: a caller that asks no check"
            );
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
fn a_failed_first_read_of_the_look_holds_a_first_format_back_and_the_next_attach_clears_and_opens()
{
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let store = blank_slots();
        let before = store.borrow().clone();
        let authority = || {
            let laid = ServingAuthority::fixture().laid_out(SMALL);
            laid.labeled(Labeled::Unlabeled)
        };
        {
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 16_384);
            let mut volume = attach_with(&storage, &arena, disk, authority());
            volume.guard_first_format();
            let mut faulted = false;
            for _ in 0..128 {
                if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
                    break;
                }
                let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                if let Some(&(token, 16_384)) = submitted(&control, Operation::Read).last()
                    && volume.looking()
                    && !faulted
                {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    faulted = true;
                }
                control.tick(64);
            }
            assert!(faulted, "{write:?}: the look read its first place");
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unformatted,
                "{write:?}"
            );
            assert_eq!(
                volume.format_from(fixture_format),
                Err(MetadataOutcome::Unformatted),
                "{write:?}"
            );
            assert_eq!(
                volume.first_format_held(),
                Some(HeldBack::Unread),
                "{write:?}"
            );
            for _ in 0..8 {
                tick(&mut volume, &control);
            }
            assert_eq!(written(&control), [], "{write:?}");
        }
        assert!(*store.borrow() == before, "{write:?}: a byte changed");
        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach_with(&storage, &arena, disk, authority());
        volume.guard_first_format();
        assert_eq!(
            run(&mut volume, &control, 128),
            MetadataOutcome::Unformatted,
            "{write:?}"
        );
        assert_eq!(volume.first_format_held(), None, "{write:?}");
        volume
            .format_from(fixture_format)
            .expect("the second look passed");
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        let mut expected = runs(SMALL_AT, 7, (16_384, 4_096));
        expected.extend(ROOTS);
        assert_eq!(written(&control), expected, "{write:?}");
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

const OBJECTS: u8 = 4;
const REMOVED: u8 = 2;

fn content(n: u8) -> Vec<u8> {
    [&warm::object_key(n)[..4], &[n; 40][..]].concat()
}

/// `Loaded` records the successor's recovery outcome for a checkpoint whose one-block suffix records the removal of [`REMOVED`].
#[derive(Debug, PartialEq, Eq)]
struct Loaded {
    refused: bool,
    tails: u32,
    damage: u32,
    removed: Option<Result<(), LookupError>>,
}

/// The device holds the first volume's clear command across the drop. The fixture copies the second tenure's suffix block to LSN 0, where the held clear writes zeros if `lands` is true. The store certifies `certified` suffix blocks.
fn loaded_behind_a_held_clear(certified: u64, lands: bool) -> Loaded {
    let store = media(MEDIA);
    let first = warm::block_unit(0) as usize * UNIT as usize;
    let (dropped_storage, dropped_buffers) = (
        warm::storage(1),
        crate::storage::volume_fixture::arena_with(4, 9),
    );
    let authority = ServingAuthority::fixture_under(session_at(2, 1)).laid_out(warm::layout());
    let (mut dropped, old) = attach_under(&dropped_storage, &dropped_buffers, &store, authority)
        .expect("the cold attach admits");
    assert_eq!(run(&mut dropped, &old, 64), MetadataOutcome::Unformatted);
    dropped
        .format_from(fixture_format)
        .expect("two invalid roots");
    let (late, start) = outstanding_behind(&mut dropped, &old, 0).expect("a clear command");
    assert_eq!(start, first as u64, "the clear's first command");
    drop(dropped);

    let a = warm::tenure_a_over(Rc::clone(&store), OBJECTS, content);
    let records = warm::shard_store(a.named, false);
    let removed = a
        .entries
        .iter()
        .find(|entry| entry.key == warm::object_key(REMOVED));
    let removal = [warm::removal_of(
        removed.expect("the checkpoint holds the object"),
    )];
    let appended =
        warm::append_suffix_to(&records, (0, BlockWrite::Atomic), &removal, Some(certified));
    assert!(appended.unreserved.is_none(), "the suffix reserves");
    let [(0, block)] = &appended.blocks[..] else {
        panic!("the suffix seals LSN 0");
    };
    store.borrow_mut()[first..first + UNIT as usize].copy_from_slice(block);
    if lands {
        old.release(late);
        old.tick(64);
        let unit = &store.borrow()[first..first + UNIT as usize];
        assert!(unit.iter().all(|&byte| byte == 0), "the held clear landed");
    }

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let (storage, buffers) = (warm::storage(1), super::gate_fixture::arena_with(4, 9));
    let (mut volume, control, _) =
        warm::attach_successor(&storage, &buffers, &store, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        warm::tick(&mut volume, &control);
    }
    PARK.with(|park| park.set(false));
    let report = volume.recovery_report().warm;
    let refused = match volume.metadata_outcome() {
        MetadataOutcome::Open => false,
        MetadataOutcome::Unloadable(_) => true,
        outcome => panic!("the warm load ended {outcome:?}: {}", volume.open_reason()),
    };
    let removed = (!refused).then(|| {
        let live = match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
        assert!(live, "the warm volume reaches Live");
        let mut reader = storage.register().expect("a registration");
        lookup(&mut reader, &warm::object_key(REMOVED), 4).map(drop)
    });
    Loaded {
        refused,
        tails: report.suffix_tails,
        damage: report.suffix_damage,
        removed,
    }
}

#[test]
fn a_held_clear_command_that_lands_behind_the_next_tenure_s_first_suffix_block_leaves_a_hole_at_its_lsn()
 {
    let applied = Loaded {
        refused: false,
        tails: 0,
        damage: 0,
        removed: Some(Err(LookupError::Missing)),
    };
    assert_eq!(loaded_behind_a_held_clear(1, false), applied, "certified");
    assert_eq!(loaded_behind_a_held_clear(0, false), applied, "uncertified");
    let damaged = Loaded {
        refused: true,
        tails: 0,
        damage: 1,
        removed: None,
    };
    assert_eq!(loaded_behind_a_held_clear(1, true), damaged);
    let dropped = Loaded {
        refused: false,
        tails: 1,
        damage: 0,
        removed: Some(Ok(())),
    };
    assert_eq!(loaded_behind_a_held_clear(0, true), dropped);
}
