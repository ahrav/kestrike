//! A first format and a cold RESET over valid roots read the delta region and zero the units a later tenure could take for its own, on the simulated device.

use std::rc::Rc;

use super::super::device::sim::{
    Attempt, Captured, Fault, Media, Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm,
    media, sim_attached,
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
use super::metadata::Phase;
use super::volume_tests::storage_changed;
use crate::failover::records::{Layout, Suffix, UNIT_ENTRIES};
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::net::ownership::Shard;
use crate::storage::device::CommandToken;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{self, Block};
use crate::storage::recovery::suffix_tests::widest;
use crate::storage::recovery::{next_session, session_at};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::store_tests::format_fixture;
use crate::storage::upcoming_session;
use crate::storage::volume_fixture::{MEDIA, arena_with, attach_under, bootstrap, read_back};
use crate::storage::warm_sim as warm;
use crate::storage::{
    LoadCause, LoadRefusal, OpenReason, ReadStatus, Readiness, ServingAuthority, Session,
};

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
    storage_with(layout, 1)
}

fn storage_with(layout: Layout, metadata_commands: u32) -> Storage<TestPlatform> {
    let grown = layout.units - 16;
    storage_changed(2, |volume| {
        volume.metadata_units += grown;
        volume.raw_bytes += grown as usize * UNIT as usize;
        volume.metadata_commands = metadata_commands;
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
        let ended = volume.storage().is_closed();
        if ended || volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        tick(volume, control);
    }
    volume.metadata_outcome()
}

fn accepted(control: &SimControl) -> Vec<(CommandToken, (Operation, u64, u32))> {
    let events = control.capture().events;
    let ranged = |event: &Captured| match *event {
        Captured::Submitted {
            token,
            operation,
            device,
            ..
        } => Some((token, (operation, device.start(), device.byte_len()))),
        Captured::Delivered { .. } => None,
    };
    events.iter().filter_map(ranged).collect()
}

fn commands(control: &SimControl) -> Vec<(Operation, u64, u32)> {
    let ranges = accepted(control).into_iter();
    ranges.map(|(_, command)| command).collect()
}

fn sent(control: &SimControl, sought: Operation) -> Vec<(u64, u32)> {
    let ranges = |(operation, start, len)| (operation == sought).then_some((start, len));
    commands(control).into_iter().filter_map(ranges).collect()
}

fn written(control: &SimControl) -> Vec<(u64, u32)> {
    sent(control, Operation::Write)
}

fn read(control: &SimControl) -> Vec<(u64, u32)> {
    sent(control, Operation::Read)
}

fn block(form: BlockWrite, shard: Shard, session: u64) -> Box<[u8; 4096]> {
    let crc = Crc32c::detect();
    let named = Block {
        shard,
        session,
        lsn: 0,
    };
    let mut unit = Box::new([0; 4096]);
    delta::seal_under(crc, form, named, &[], &mut unit);
    assert!(
        delta::verifies(crc, form, named, session, &unit[..]),
        "premise: a reader of session {session:#x} takes the {form:?} block for its own"
    );
    unit
}

fn put(store: &Media, unit: u64, bytes: &[u8; 4096]) {
    let at = (unit * UNIT) as usize;
    store.borrow_mut()[at..at + 4096].copy_from_slice(bytes);
}

fn unit_of(store: &Media, unit: u64) -> Vec<u8> {
    let at = (unit * UNIT) as usize;
    store.borrow()[at..at + 4096].to_vec()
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

fn one_at_a_time(control: &SimControl, from: usize) {
    let events = control.capture().events;
    let accepted = |event: &Captured| match *event {
        Captured::Submitted { token, .. } => Some(token),
        Captured::Delivered { .. } => None,
    };
    let tokens: Vec<CommandToken> = events.iter().filter_map(accepted).collect();
    for pair in tokens[from..].windows(2) {
        let delivered = super::bootstrap_tests::positions(control, pair[0]).1;
        let next = super::bootstrap_tests::positions(control, pair[1]).0;
        assert!(
            delivered.is_some_and(|at| at < next),
            "one command at a time"
        );
    }
}

#[test]
fn a_first_format_over_media_that_hold_no_block_reads_the_delta_region_in_runs_of_the_largest_buffer_and_writes_its_two_roots_alone()
 {
    let shapes = [
        ((16_384, 16_384), (7, (16_384, 4_096))),
        ((4_096, 16_384), (25, (4_096, 4_096))),
        ((16_384, 8_192), (13, (8_192, 4_096))),
    ];
    let rows = shapes
        .into_iter()
        .flat_map(|shape| [(shape, USED), (shape, 0)]);
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (((buffer, transfer), (count, lens)), fill) in rows.clone() {
            let case = format!("{write:?} {buffer} {transfer} over {fill:#x}");
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, buffer));
            let store = media(1 << 22);
            store.borrow_mut().fill(fill);
            let before = store.borrow().clone();
            let (disk, control) = device(&store, transfer);
            let mut volume = attach(&storage, &arena, disk, SMALL);
            let outcome = run(&mut volume, &control, 64);
            assert_eq!(outcome, MetadataOutcome::Unformatted, "{case}");
            let probes = read(&control).len();
            assert_eq!(written(&control), [], "{case}: the probe writes nothing");
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            let outcome = run(&mut volume, &control, 64);
            assert_eq!(outcome, MetadataOutcome::Open, "{case}");
            let surveyed = read(&control).split_off(probes);
            let once = runs(SMALL_AT, count, lens);
            assert_eq!(surveyed, [&once[..], &once[..]].concat(), "{case}");
            assert_eq!(written(&control), ROOTS, "{case}: the roots alone");
            one_at_a_time(&control, probes);
            assert!(
                store.borrow()[2 * 4096..] == before[2 * 4096..],
                "{case}: a byte outside the two root blocks changed"
            );
            assert_eq!(generations(&store), [Some(volume.session()); 2], "{case}");
        }
    }
}

#[test]
fn a_cold_open_over_1027_delta_blocks_reads_them_twice_in_257_commands_of_its_16384_byte_buffer_each_and_writes_its_two_roots_alone()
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
                run(&mut volume, &control, 1_200),
                MetadataOutcome::Open,
                "{write:?}"
            );
            let region = |&(start, _): &(u64, u32)| start >= 872_448;
            let surveyed: Vec<_> = read(&control).into_iter().filter(region).collect();
            (surveyed, written(&control))
        };
        let once = runs(872_448, 257, (16_384, 12_288));
        let bytes: u64 = once.iter().map(|&(_, len)| u64::from(len)).sum();
        assert_eq!(bytes, 4_206_592);
        let expected = [&once[..], &once[..]].concat();
        let first = cold_open(true);
        assert_eq!(first.0, expected, "{write:?}: the first format");
        assert_eq!(first.1, ROOTS, "{write:?}: the first format");
        let reset = cold_open(false);
        assert_eq!(reset.0, expected, "{write:?}: the cold RESET");
        assert_eq!(reset.1, ROOTS, "{write:?}: the cold RESET");
        holds_zeros_in(&store, 872_448..872_448);
    }
}

const SURVEY: (u64, (u32, u32)) = (7, (16_384, 4_096));

fn region(command: &(Operation, u64, u32)) -> bool {
    command.1 >= SMALL_AT
}

fn seeded(store: &Media, shard: Shard, own: u64) -> [(u64, bool); 8] {
    let other = Shard::new(shard.get() + 1).expect("a shard above zero");
    let (lower, later, raised) = (own - 2, own + 2, own + (1 << 32));
    let rows = [
        (15, BlockWrite::Atomic, shard, own, true),
        (16, BlockWrite::Sealed, shard, own, true),
        (18, BlockWrite::Atomic, shard, lower, false),
        (19, BlockWrite::Sealed, shard, lower, false),
        (22, BlockWrite::Atomic, other, own, false),
        (23, BlockWrite::Sealed, other, raised, false),
        (26, BlockWrite::Atomic, shard, raised, true),
        (39, BlockWrite::Sealed, shard, later, true),
    ];
    rows.map(|(unit, form, shard, session, zeroed)| {
        put(store, unit, &block(form, shard, session));
        (unit, zeroed)
    })
}

#[test]
fn a_cold_open_zeros_each_unit_that_holds_a_block_of_its_shard_at_or_above_its_session_and_ends_ahead_of_its_roots_and_the_next_start_writes_its_roots_alone()
 {
    let _burnt = [next_session(), next_session()];
    let rows = [BlockWrite::Atomic, BlockWrite::Sealed];
    for (write, formats) in rows.into_iter().flat_map(|w| [(w, true), (w, false)]) {
        let case = format!("{write:?}, a first format {formats}");
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let store = used_media(1 << 22);
        let start = |seeds: bool| {
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 16_384);
            let mut volume = attach(&storage, &arena, disk, SMALL);
            let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
            let seeds = seeds.then(|| seeded(&store, shard, own));
            let before = store.borrow().clone();
            let mut outcome = run(&mut volume, &control, 96);
            if outcome == MetadataOutcome::Unformatted {
                volume
                    .format_from(fixture_format)
                    .expect("two invalid roots");
                outcome = run(&mut volume, &control, 96);
            }
            for _ in 0..8 {
                tick(&mut volume, &control);
            }
            let sent: Vec<_> = commands(&control).into_iter().filter(region).collect();
            let roots = written(&control)
                .into_iter()
                .filter(|&(at, _)| at < SMALL_AT);
            let ended = (outcome, storage.is_closed(), volume.session());
            (ended, sent, roots.collect::<Vec<_>>(), seeds, before)
        };
        if !formats {
            assert_eq!(start(false).0.0, MetadataOutcome::Open, "{case}");
        }
        let roots = generations(&store);
        let (ended, sent, root_writes, seeds, before) = start(true);
        assert_eq!(
            (ended.0, ended.1),
            (MetadataOutcome::Bootstrapping, true),
            "{case}: the start that zeroed a unit opens no volume"
        );
        let reads = runs(SMALL_AT, SURVEY.0, SURVEY.1);
        let reads = reads.iter().map(|&(at, len)| (Operation::Read, at, len));
        let zeros = [(15 * UNIT, 8_192), (26 * UNIT, 4_096), (39 * UNIT, 4_096)];
        let zeros = zeros.map(|(at, len)| (Operation::Write, at, len));
        let expected: Vec<_> = reads.clone().chain(zeros).chain(reads.clone()).collect();
        assert_eq!(sent, expected, "{case}");
        assert_eq!(root_writes, [], "{case}: a root write");
        assert_eq!(generations(&store), roots, "{case}: a root changed");
        let mut left = before;
        for (unit, zeroed) in seeds.expect("seeded") {
            if zeroed {
                left[(unit * UNIT) as usize..][..4096].fill(0);
            }
        }
        assert!(*store.borrow() == left, "{case}: the units left and zeroed");

        let (ended, sent, root_writes, ..) = start(false);
        assert_eq!(ended.0, MetadataOutcome::Open, "{case}: the next start");
        let twice: Vec<_> = reads.clone().chain(reads).collect();
        assert_eq!(sent, twice, "{case}: the next start");
        assert_eq!(root_writes, ROOTS, "{case}: the next start");
        assert!(
            store.borrow()[2 * 4096..] == left[2 * 4096..],
            "{case}: the next start changed a byte outside the two root blocks"
        );
        assert_eq!(generations(&store), [Some(ended.2); 2], "{case}");
    }
}

fn crashed(store: &Media, landed: usize) -> Option<(Operation, u64, u32)> {
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    let mut seen = 0;
    for _ in 0..128 {
        let waits = volume.metadata_outcome() == MetadataOutcome::Unformatted;
        if waits && !storage.is_closed() {
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
        }
        if let [(token, command)] = accepted(&control)[seen..] {
            control.hold(token);
            if seen == landed {
                return Some(command);
            }
            control.release(token);
            seen += 1;
        }
        tick(&mut volume, &control);
        if storage.is_closed() || volume.metadata_outcome() == MetadataOutcome::Open {
            return None;
        }
    }
    None
}

fn opened(store: &Media) -> (usize, u64) {
    for starts in 1..=3 {
        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        let mut outcome = run(&mut volume, &control, 96);
        if outcome == MetadataOutcome::Unformatted {
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            outcome = run(&mut volume, &control, 96);
        }
        if outcome == MetadataOutcome::Open {
            return (starts, volume.session());
        }
        let ended = (outcome, storage.is_closed());
        assert_eq!(ended, (MetadataOutcome::Bootstrapping, true), "{starts}");
        let roots = written(&control).into_iter().any(|(at, _)| at < SMALL_AT);
        assert!(
            !roots,
            "start {starts} ended short of open and wrote a root"
        );
    }
    panic!("no start of three opened the volume");
}

#[test]
fn a_crash_at_each_command_of_a_cold_open_leaves_a_volume_that_a_later_start_opens_cold_with_each_block_at_or_above_its_session_zeroed()
 {
    let _burnt = [next_session(), next_session()];
    let shard = session_at(1, 0).shard();
    let rows = [(true, false), (true, true), (false, false), (false, true)];
    for (formats, seeds) in rows {
        let second_reads = if formats { 2 } else { 0 };
        let (count, zeroing) = if seeds {
            (18 + second_reads, 11 + second_reads)
        } else {
            (18 + second_reads, 0)
        };
        for landed in 0..=count {
            let case = format!("a first format {formats}, blocks {seeds}, command {landed}");
            let store = used_media(1 << 22);
            if !formats {
                assert_eq!(opened(&store).0, 1, "{case}: the format");
            }
            let (raised, lower) = (upcoming_session() + (1 << 32), upcoming_session() - 2);
            if seeds {
                put(&store, 15, &block(BlockWrite::Atomic, shard, raised));
                put(&store, 18, &block(BlockWrite::Atomic, shard, lower));
                put(&store, 26, &block(BlockWrite::Sealed, shard, raised));
            }
            let mut left = store.borrow().clone();
            let outstanding = crashed(&store, landed);
            assert_eq!(outstanding.is_some(), landed < count, "{case}");
            let (starts, session) = opened(&store);
            let twice = outstanding.is_some() && landed < zeroing;
            assert_eq!(starts, if twice { 2 } else { 1 }, "{case}");
            if seeds {
                for unit in [15, 26] {
                    left[(unit * UNIT) as usize..][..4096].fill(0);
                }
            }
            assert!(
                store.borrow()[2 * 4096..] == left[2 * 4096..],
                "{case}: the units left and zeroed"
            );
            assert_eq!(generations(&store), [Some(session); 2], "{case}");
        }
    }
}

#[test]
fn a_cold_reset_over_a_lower_root_of_another_format_id_reads_the_delta_region_ahead_of_slot_a_and_a_stop_at_each_command_leaves_roots_that_a_later_start_resets_under_the_higher_id()
 {
    let reads = runs(SMALL_AT, SURVEY.0, SURVEY.1);
    let reads = reads.iter().map(|&(at, len)| (Operation::Read, at, len));
    let probes = ROOTS.map(|(at, len)| (Operation::Read, at, len));
    let roots = ROOTS.map(|(at, len)| (Operation::Write, at, len));
    let zero = (Operation::Write, 26 * UNIT, 4_096);
    for seeds in [false, true] {
        let behind: Vec<_> = match seeds {
            true => std::iter::once(zero).chain(reads.clone()).collect(),
            false => reads.clone().chain(roots).collect(),
        };
        let order: Vec<_> = (probes.into_iter().chain(reads.clone()))
            .chain(behind)
            .collect();
        for landed in 0..=order.len() {
            let case = format!("a block at or above the session {seeds}, command {landed}");
            let store = used_media(1 << 22);
            let earlier = next_session();
            let (low, high) = (earlier.get(), next_session().get());
            let slots = super::super::recovery::Layout {
                unit: 4096,
                metadata_units: SMALL.units,
            };
            place(&store, slots, STALE, &reset_at(low), Slot::A);
            place(&store, slots, FORMAT, &reset_at(high), Slot::B);
            put(&store, 15, &block(BlockWrite::Atomic, earlier.shard(), low));
            let stopped = upcoming_session();
            if seeds {
                let raised = stopped + (1 << 32);
                put(
                    &store,
                    26,
                    &block(BlockWrite::Sealed, earlier.shard(), raised),
                );
            }
            let mut left = store.borrow().clone();

            assert_eq!(
                crashed(&store, landed),
                order.get(landed).copied(),
                "{case}: the held command"
            );
            let behind_the_stop = match (seeds, landed) {
                (false, 18) => [Some((FORMAT, stopped)); 2],
                (false, 17) => [Some((FORMAT, stopped)), Some((FORMAT, high))],
                _ => [Some((STALE, low)), Some((FORMAT, high))],
            };
            assert_eq!(formats(&store), behind_the_stop, "{case}: the roots");
            let (starts, session) = opened(&store);
            let twice = seeds && landed <= 9;
            assert_eq!(starts, if twice { 2 } else { 1 }, "{case}");
            assert_eq!(formats(&store), [Some((FORMAT, session)); 2], "{case}");
            if seeds {
                left[(26 * UNIT) as usize..][..4096].fill(0);
            }
            assert!(
                store.borrow()[2 * 4096..] == left[2 * 4096..],
                "{case}: the units left and zeroed"
            );
        }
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
fn a_format_and_an_adoption_under_an_authority_that_binds_no_layout_read_no_unit_past_the_root_area_and_write_their_two_roots_alone()
 {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let under = |attempts| {
            ServingAuthority::fixture_under(session_at(1, attempts))
                .store_labeled(StoreLabel::Unrecorded)
        };
        let store = used_media(1 << 22);
        let later = block(write, session_at(1, 3).shard(), session_at(1, 3).get() + 2);
        put(&store, 20, &later);
        let before = store.borrow().clone();
        let unread = |control: &SimControl| {
            let past = |&(at, len): &(u64, u32)| at + u64::from(len) > 32_768;
            assert_eq!(read(control).into_iter().find(past), None, "{write:?}");
            assert_eq!(written(control), ROOTS, "{write:?}");
            assert!(
                store.borrow()[2 * 4096..] == before[2 * 4096..],
                "{write:?}: a byte outside the two root blocks changed"
            );
        };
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
            unread(&control);
        }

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
        unread(&control);
        assert_eq!(generations(&store), [Some(volume.session()); 2]);
    }
}

fn format_faulting(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    faulted: impl FnMut(usize, (Operation, u64, u32)) -> bool,
) -> Vec<((u64, u32), Vec<u8>)> {
    format_reporting(volume, control, (DeviceStatus::Kernel(-5), false), faulted)
}

/// `format_reporting` formats `volume`, has the device answer each command that `faulted` picks with `status` and no byte moved, and drives the start to its end. It returns the range and the bytes of each write.
///
/// The planted turn: if `turned` is true, it turns `checks` off in the survey behind the clear. A start that zeroed then reads the region once more, which writes nothing, writes its roots and opens, so one start writes the zeros, the roots and the suffix.
fn format_reporting(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    (status, turned): (DeviceStatus, bool),
    mut faulted: impl FnMut(usize, (Operation, u64, u32)) -> bool,
) -> Vec<((u64, u32), Vec<u8>)> {
    volume
        .format_from(fixture_format)
        .expect("two invalid roots");
    let from = accepted(control).len();
    let (mut seen, mut sent) = (from, Vec::new());
    for _ in 0..128 {
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        for (token, command) in accepted(control).split_off(seen) {
            if faulted(seen - from, command) {
                control.fault(token, Fault::Status(status));
            }
            if command.0 == Operation::Write {
                let bytes = control.submitted(token).expect("pending");
                sent.push(((command.1, command.2), bytes));
            }
            seen += 1;
        }
        if turned && let Phase::Survey { checks, .. } = &mut volume.metadata.phase {
            *checks = false;
        }
        control.tick(64);
        let ended = volume.storage().is_closed();
        if ended || volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
    }
    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    sent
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
        format_fixture(&mut volume).expect("the look passed two invalid roots");
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        let surveyed = read(&control).split_off(reads.len());
        let once = runs(SMALL_AT, SURVEY.0, SURVEY.1);
        assert_eq!(surveyed, [&once[..], &once[..]].concat(), "{write:?}");
        assert_eq!(written(&control), ROOTS, "{write:?}");
        assert_eq!(generations(&store), [Some(volume.session()); 2]);
    }
}

fn survey_reads() -> Vec<(Operation, u64, u32)> {
    let reads = runs(SMALL_AT, SURVEY.0, SURVEY.1).into_iter();
    reads.map(|(at, len)| (Operation::Read, at, len)).collect()
}

fn most_outstanding(control: &SimControl, from: usize) -> usize {
    let events = control.capture().events;
    let behind: Vec<CommandToken> = accepted(control)
        .split_off(from)
        .into_iter()
        .map(|(token, _)| token)
        .collect();
    let (mut outstanding, mut most) = (0_usize, 0);
    for event in events {
        match event {
            Captured::Submitted { token, .. } if behind.contains(&token) => outstanding += 1,
            Captured::Delivered { token, .. } if behind.contains(&token) => outstanding -= 1,
            _ => {}
        }
        most = most.max(outstanding);
    }
    most
}

#[test]
fn as_many_survey_reads_are_outstanding_at_once_as_the_read_and_metadata_shares_and_the_maintenance_buffers_hold_and_each_marks_its_own_units()
 {
    let rows = [
        (1, 1, 1),
        (1, 2, 2),
        (1, 3, 3),
        (1, 4, 3),
        (2, 2, 2),
        (3, 3, 3),
        (3, 6, 5),
    ];
    for (metadata_commands, buffers, at_once) in rows {
        let case = format!(
            "two read commands, a share of {metadata_commands} and {buffers} maintenance buffers"
        );
        let store = used_media(1 << 22);
        let (storage, arena) = (
            storage_with(SMALL, metadata_commands),
            arena_maintaining(buffers, 16_384),
        );
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
        put(&store, 15, &block(BlockWrite::Atomic, shard, own));
        put(&store, 39, &block(BlockWrite::Sealed, shard, own));
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
        let probes = commands(&control).len();
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        assert_eq!(
            run(&mut volume, &control, 96),
            MetadataOutcome::Bootstrapping
        );
        let mut expected = survey_reads();
        expected.extend([15, 39].map(|unit| (Operation::Write, unit * UNIT, 4_096)));
        expected.extend(survey_reads());
        assert_eq!(commands(&control).split_off(probes), expected, "{case}");
        assert_eq!(most_outstanding(&control, probes), at_once, "{case}");
        let bootstrapping = MetadataOutcome::Bootstrapping;
        ended_ahead_of_its_roots(&mut volume, &control, (&store, bootstrapping));
        for unit in [15, 39] {
            assert!(
                unit_of(&store, unit).iter().all(|&byte| byte == 0),
                "{case}"
            );
        }
    }
}

fn ended_ahead_of_its_roots(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    (store, outcome): (&Media, MetadataOutcome),
) {
    let writes = written(control).len();
    assert_eq!(volume.metadata_outcome(), outcome);
    assert!(volume.storage().is_closed());
    assert_eq!(volume.format(), Err(outcome));
    for _ in 0..4 {
        tick(volume, control);
    }
    assert_eq!(written(control).len(), writes, "the ended start writes on");
    assert_eq!(generations(store), [None; 2]);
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
        format_fixture(&mut volume).expect("the second look passed");
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        assert_eq!(written(&control), ROOTS, "{write:?}");
        let surveyed: Vec<_> = commands(&control).into_iter().filter(region).collect();
        let twice = [survey_reads(), survey_reads()].concat();
        let looks = surveyed.len() - twice.len();
        assert_eq!(surveyed[looks..], twice, "{write:?}");
    }
}

#[test]
fn a_survey_read_that_fails_has_its_units_zeroed_and_the_region_read_again_and_the_next_start_writes_its_roots_alone()
 {
    a_survey_read_reports(DeviceStatus::Kernel(-5), 1);
}

/// The survey retries once when a read reports its full length but leaves the buffer unchanged. When the retry also
/// leaves the buffer unchanged, the survey zeroes the units of that range. The survey reads a unit that matches the
/// first read's fill twice and preserves its bytes.
#[test]
fn a_survey_read_that_moves_no_byte_twice_has_its_units_zeroed_and_a_unit_that_holds_the_first_fill_is_kept()
 {
    a_survey_read_reports(DeviceStatus::Kernel(16_384), 2);
    a_surveyed_unit_that_holds_the_first_read_s_fill_is_kept();
}

fn a_survey_read_reports(status: DeviceStatus, reads: usize) {
    let store = used_media(1 << 22);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let probes = commands(&control).len();
    let failed = (SMALL_AT + 2 * 16_384, 16_384);
    let fails = |n, command| n < 6 + reads && command == (Operation::Read, failed.0, failed.1);
    let sent = format_reporting(&mut volume, &control, (status, false), fails);
    assert_eq!(sent, [(failed, vec![0; 16_384])], "{status:?}");
    let mut expected = survey_reads();
    expected.splice(3..3, vec![expected[2]; reads - 1]);
    expected.push((Operation::Write, failed.0, failed.1));
    expected.extend(survey_reads());
    assert_eq!(commands(&control).split_off(probes), expected);
    let bootstrapping = MetadataOutcome::Bootstrapping;
    ended_ahead_of_its_roots(&mut volume, &control, (&store, bootstrapping));
    assert!(volume.zeroed(), "{status:?}");
    let zeroed = failed.0 as usize..failed.0 as usize + 16_384;
    holds_zeros_in(&store, zeroed.clone());
    drop(volume);

    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let probes = commands(&control).len();
    let sent = format_faulting(&mut volume, &control, |_, _| false);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let roots: Vec<_> = sent.iter().map(|&(range, _)| range).collect();
    assert_eq!(roots, ROOTS);
    let surveyed = commands(&control).split_off(probes);
    assert_eq!(surveyed[..14], [survey_reads(), survey_reads()].concat());
    holds_zeros_in(&store, zeroed);
}

fn a_surveyed_unit_that_holds_the_first_read_s_fill_is_kept() {
    let store = used_media(1 << 22);
    let range = (SMALL_AT + 2 * 16_384, 16_384);
    let unit = range.0 as usize + 4096..range.0 as usize + 8192;
    let fill = b"\xA5NOBYTE\x5A".repeat(512);
    store.borrow_mut()[unit.clone()].copy_from_slice(&fill);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let probes = commands(&control).len();
    let sent = format_faulting(&mut volume, &control, |_, _| false);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let roots: Vec<_> = sent.iter().map(|&(range, _)| range).collect();
    assert_eq!(
        roots, ROOTS,
        "over a unit of the medium that holds the fill of a first survey read, the format clears no unit"
    );
    let mut expected = survey_reads();
    expected.insert(3, (Operation::Read, range.0, range.1));
    assert_eq!(
        commands(&control).split_off(probes)[..16],
        [&expected[..], &expected[..]].concat(),
        "each of the two readings reads the range of that unit twice"
    );
    assert!(store.borrow()[unit] == fill[..], "the unit keeps its bytes");
}

#[test]
fn a_start_whose_zeroed_unit_reads_back_as_a_block_or_fails_its_second_read_ends_metadata_failed_and_writes_no_root()
 {
    for fails in [false, true] {
        let store = used_media(1 << 22);
        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach(&storage, &arena, disk, SMALL);
        let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
        let taken = block(BlockWrite::Atomic, shard, own);
        put(&store, 20, &taken);
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
        let probes = commands(&control).len();
        let again = |n, _| {
            if n == 8 && !fails {
                put(&store, 20, &taken);
            }
            n == 9 && fails
        };
        let sent = format_faulting(&mut volume, &control, again);
        assert_eq!(sent, [((20 * UNIT, 4_096), vec![0; 4_096])], "{fails}");
        let mut expected = survey_reads();
        expected.push((Operation::Write, 20 * UNIT, 4_096));
        expected.extend(survey_reads());
        assert_eq!(commands(&control).split_off(probes), expected, "{fails}");
        let failed = MetadataOutcome::MetadataFailed;
        ended_ahead_of_its_roots(&mut volume, &control, (&store, failed));
        assert!(!volume.zeroed(), "{fails}");
        let stands = unit_of(&store, 20) == taken[..];
        assert_eq!(stands, !fails, "{fails}");
    }
}

#[test]
fn a_zero_write_that_fails_past_its_retries_ends_the_start_metadata_failed_and_writes_no_root() {
    let store = used_media(1 << 22);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
    let taken = block(BlockWrite::Atomic, shard, own);
    put(&store, 20, &taken);
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let probes = commands(&control).len();
    let writes = |_, command: (Operation, u64, u32)| command.0 == Operation::Write;
    let sent = format_faulting(&mut volume, &control, writes);
    // The three zero writes count the initial attempt and two retries.
    let zeros = ((20 * UNIT, 4_096), vec![0; 4_096]);
    assert_eq!(sent, [zeros.clone(), zeros.clone(), zeros]);
    assert_eq!(commands(&control).len(), probes + 7 + 3);
    let failed = MetadataOutcome::MetadataFailed;
    ended_ahead_of_its_roots(&mut volume, &control, (&store, failed));
    assert!(!volume.zeroed());
    assert!(unit_of(&store, 20) == taken[..], "no zero landed");
}

#[test]
fn a_zero_write_that_fails_once_is_written_again_over_its_own_range_and_the_start_ends_ahead_of_its_roots()
 {
    let store = used_media(1 << 22);
    let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
    let (disk, control) = device(&store, 16_384);
    let mut volume = attach(&storage, &arena, disk, SMALL);
    let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
    put(&store, 20, &block(BlockWrite::Atomic, shard, own));
    put(&store, 21, &block(BlockWrite::Sealed, shard, own));
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    let probes = commands(&control).len();
    let sent = format_faulting(&mut volume, &control, |n, _| n == 7);
    let zeros = ((20 * UNIT, 8_192), vec![0; 8_192]);
    assert_eq!(sent, [zeros.clone(), zeros]);
    let mut expected = survey_reads();
    expected.extend([(Operation::Write, 20 * UNIT, 8_192); 2]);
    expected.extend(survey_reads());
    assert_eq!(commands(&control).split_off(probes), expected);
    let bootstrapping = MetadataOutcome::Bootstrapping;
    ended_ahead_of_its_roots(&mut volume, &control, (&store, bootstrapping));
    holds_zeros_in(&store, 20 * 4096..22 * 4096);
}

const OBJECTS: u8 = 4;
const REMOVED: u8 = 2;

fn content(n: u8) -> Vec<u8> {
    [&warm::object_key(n)[..4], &[n; 40][..]].concat()
}

/// `Loaded` records a successor's recovery outcome for a tenure whose suffix holds one block. `refused` holds the refusal of the load with its cause. `found` holds the lookup of the key that the block's record names. A hit in it was read whole and gave the published bytes.
#[derive(Debug, PartialEq, Eq)]
struct Loaded {
    refused: Option<OpenReason>,
    tails: u32,
    damage: u32,
    found: Option<Result<(), LookupError>>,
}

/// The device holds the first volume's clear command across the drop. The fixture copies the second tenure's suffix block, which records the removal of [`REMOVED`], to LSN 0, where the held clear writes zeros if `lands` is true. The store certifies `certified` suffix blocks.
fn loaded_behind_a_held_clear(certified: u64, lands: bool) -> Loaded {
    let store = media(MEDIA);
    let first = warm::block_unit(0) as usize * UNIT as usize;
    let parts: Parts = (warm::storage(1), arena_with(4, 9));
    let earlier = block(
        BlockWrite::Atomic,
        session_at(2, 1).shard(),
        session_at(2, 1).get(),
    );
    store.borrow_mut()[first..first + UNIT as usize].copy_from_slice(&earlier[..]);
    let (mut dropped, old) = unformatted(&parts, &store, session_at(2, 1));
    dropped
        .format_from(fixture_format)
        .expect("two invalid roots");
    let (late, start) = outstanding_behind(&mut dropped, &old, 0).expect("a clear command");
    assert_eq!(start, first as u64, "the clear's first command");
    drop(dropped);
    store.borrow_mut()[first..first + UNIT as usize].fill(0);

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
    loaded_by_a_successor(&records, &store, REMOVED)
}

/// `loaded_by_a_successor` takes the shard of `records` over on the standby, drives its warm load from `store` and looks up object `sought` where the load opens. A hit reads the object back and holds it to its [`content`].
fn loaded_by_a_successor(records: &Shared, store: &Media, sought: u8) -> Loaded {
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(records);
    let taken = takeover_of(records, c_host())
        .run(&mut client(records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let (storage, buffers) = (warm::storage(1), super::gate_fixture::arena_with(4, 9));
    let (mut volume, control, _) =
        warm::attach_successor(&storage, &buffers, store, authority, own);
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
        MetadataOutcome::Open => None,
        MetadataOutcome::Unloadable(_) => Some(volume.open_reason()),
        outcome => panic!("the warm load ended {outcome:?}: {}", volume.open_reason()),
    };
    let found = refused.is_none().then(|| {
        let live = match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
        assert!(live, "the warm volume reaches Live");
        let mut reader = storage.register().expect("a registration");
        lookup(&mut reader, &warm::object_key(sought), 4).map(|lease| {
            let read = read_back(&mut volume, &control, &lease);
            let whole = (ReadStatus::Complete, content(sought));
            assert_eq!(
                (read.status, read.bytes),
                whole,
                "object {sought} reads back"
            );
        })
    });
    Loaded {
        refused,
        tails: report.suffix_tails,
        damage: report.suffix_damage,
        found,
    }
}

#[test]
fn a_held_clear_command_that_lands_behind_the_next_tenure_s_first_suffix_block_leaves_a_hole_at_its_lsn()
 {
    let applied = Loaded {
        refused: None,
        tails: 0,
        damage: 0,
        found: Some(Err(LookupError::Missing)),
    };
    assert_eq!(loaded_behind_a_held_clear(1, false), applied, "certified");
    assert_eq!(loaded_behind_a_held_clear(0, false), applied, "uncertified");
    let damaged = Loaded {
        refused: Some(OpenReason::Caused(
            LoadRefusal::StaleWrite,
            LoadCause::Saved,
        )),
        tails: 0,
        damage: 1,
        found: None,
    };
    assert_eq!(loaded_behind_a_held_clear(1, true), damaged);
    let dropped = Loaded {
        refused: None,
        tails: 1,
        damage: 0,
        found: Some(Ok(())),
    };
    assert_eq!(loaded_behind_a_held_clear(0, true), dropped);
}

const PUBLISHED: u8 = 5;

/// The one suffix block of the tenure stands, and the lookup finds the object that it publishes. No tenure wrote the unit of the checkpoint that the record names, so the load restores from the suffix alone.
const WHOLE: Loaded = Loaded {
    refused: None,
    tails: 0,
    damage: 0,
    found: Some(Ok(())),
};

/// `Writer` names the start that writes a suffix block into the zeroed unit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writer {
    /// The start behind the one that zeroed. The failed attempt lands between the two.
    Next,
    /// The start that zeroed, sent on to its roots by a planted turn. The failed attempt lands behind the block if `lands` is true.
    Zeroed { lands: bool },
}

type Parts = (Storage<TestPlatform>, BufferArena<TestPlatform>);

fn unformatted<'p>(
    (storage, buffers): &'p Parts,
    store: &Media,
    session: Session,
) -> (TestVolume<'p, 'p>, SimControl) {
    let authority = ServingAuthority::fixture_under(session).laid_out(warm::layout());
    let (mut volume, control) =
        attach_under(storage, buffers, store, authority).expect("the cold attach admits");
    assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Unformatted);
    (volume, control)
}

/// A cold open zeroes the unit of LSN 0 behind one attempt that the device answers with an error and moves no byte of. The tenure that `writer` names then publishes one object, whose suffix block takes that unit, and a successor loads the tenure's record. The store certifies `certified` blocks of the one.
fn loaded_behind_a_failed_zero_write(certified: u64, writer: Writer) -> Loaded {
    let store = media(MEDIA);
    let unit = u64::from(warm::block_unit(0));
    let reads_zero = || unit_of(&store, unit).iter().all(|&byte| byte == 0);
    let turned = writer != Writer::Next;
    let zeroing = || match writer {
        Writer::Next => session_at(3, 2),
        Writer::Zeroed { .. } => warm::predecessor_session(),
    };
    let (shard, own) = (zeroing().shard(), zeroing().get());
    put(&store, unit, &block(BlockWrite::Atomic, shard, own));
    let parts: [Parts; 2] = std::array::from_fn(|_| (warm::storage(1), arena_with(4, 9)));
    let suffix = |session, certified, end| Suffix {
        session,
        start: 0,
        certified,
        end,
    };
    let opens = |storage: &Storage<TestPlatform>, own| {
        let open = (warm::SUFFIX_LIMITS, &warm::layout());
        let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard), open, own, 0));
        assert_eq!(opened, Ok(true), "the suffix opens");
    };

    let (mut volume, mut control) = unformatted(&parts[0], &store, zeroing());
    let mut writes = 0;
    let first = |_, (operation, ..): (Operation, u64, u32)| {
        writes += u32::from(operation == Operation::Write);
        operation == Operation::Write && writes == 1
    };
    let report = (DeviceStatus::Kernel(-5), turned);
    let sent = format_reporting(&mut volume, &control, report, first);
    let zeros = (unit * UNIT, 4_096);
    assert_eq!(sent[0], (zeros, vec![0; 4_096]), "the failed attempt");
    let failed = Attempt {
        start: zeros.0,
        bytes: sent[0].1.clone(),
    };
    assert!(reads_zero(), "the retry of the failed zero write landed");
    if turned {
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        let order = [zeros, zeros, ROOTS[0], ROOTS[1]];
        assert_eq!(written(&control), order, "premise: the planted turn");
    } else {
        let storage = volume.storage();
        assert!(volume.zeroed() && storage.is_closed(), "the start ended");
        put(&store, unit, &[USED; 4_096]);
        control.land_attempt(&failed);
        assert!(reads_zero(), "the failed attempt's zeros landed");
        opens(storage, suffix(own, 0, 8));
        let appended = storage.with_suffix(|log| log.append(0, &widest()).is_ok());
        assert_eq!(
            appended,
            Ok(true),
            "premise: the ended start's log has blocks to write"
        );
        let bootstrapping = MetadataOutcome::Bootstrapping;
        ended_ahead_of_its_roots(&mut volume, &control, (&store, bootstrapping));
        assert_eq!(written(&control), [zeros; 2], "no root and no suffix block");
        drop(volume);
        (volume, control) = unformatted(&parts[1], &store, warm::predecessor_session());
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
        assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        assert_eq!(written(&control), ROOTS, "the next start's roots alone");
    }

    bootstrap(&mut volume, &control);
    let (storage, session) = (volume.storage(), warm::predecessor_session().get());
    opens(storage, suffix(session, 0, 1));
    let key = warm::object_key(PUBLISHED);
    let object = (&key, &[PUBLISHED; 40][..]);
    let (_, filled) = warm::fill_beside(storage, &mut volume, &control, &key, object);
    assert_eq!(filled, Ok(()), "the tenure publishes one object");
    for _ in 0..64 {
        tick(&mut volume, &control);
    }
    assert!(!reads_zero(), "the suffix block stands in the zeroed unit");
    if writer == (Writer::Zeroed { lands: true }) {
        control.land_attempt(&failed);
        assert!(reads_zero(), "the failed attempt's zeros landed");
    }
    drop(volume);
    let recorded = [suffix(session, certified, 1)];
    let records = warm::shard_store_with(warm::named(), false, 4, (0, &recorded));
    loaded_by_a_successor(&records, &store, PUBLISHED)
}

#[test]
fn a_failed_zero_write_that_lands_behind_its_start_s_end_meets_no_root_and_no_suffix_block_of_that_start_and_the_next_tenure_loads_whole()
 {
    let next = |certified| loaded_behind_a_failed_zero_write(certified, Writer::Next);
    assert_eq!(next(1), WHOLE, "below the certified end");
    assert_eq!(next(0), WHOLE, "above the certified end");
}

#[test]
#[should_panic(
    expected = "below the certified end the load of a start that zeroed and went on is whole\n  left: Loaded { refused: Some(Caused(StaleWrite, Saved)), tails: 0, damage: 1, found: None }"
)]
fn negative_control_a_start_that_goes_on_to_its_roots_behind_its_zero_write_leaves_a_certified_block_to_the_failed_attempt()
 {
    let went_on = |lands| loaded_behind_a_failed_zero_write(1, Writer::Zeroed { lands });
    assert_eq!(went_on(false), WHOLE, "premise: no attempt lands");
    assert_eq!(
        went_on(true),
        WHOLE,
        "below the certified end the load of a start that zeroed and went on is whole"
    );
}

#[test]
#[should_panic(
    expected = "above the certified end the load of a start that zeroed and went on is whole\n  left: Loaded { refused: None, tails: 1, damage: 0, found: Some(Err(Missing)) }"
)]
fn negative_control_a_start_that_goes_on_to_its_roots_behind_its_zero_write_leaves_its_last_object_to_the_failed_attempt()
 {
    let went_on = |lands| loaded_behind_a_failed_zero_write(0, Writer::Zeroed { lands });
    assert_eq!(went_on(false), WHOLE, "premise: no attempt lands");
    assert_eq!(
        went_on(true),
        WHOLE,
        "above the certified end the load of a start that zeroed and went on is whole"
    );
}

mod clear_depth;
mod survey_depth;
mod survey_misread;
