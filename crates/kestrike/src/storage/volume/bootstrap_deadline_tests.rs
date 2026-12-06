//! Each bootstrap metadata command's deadline starts at the platform's monotonic sample for its accepted submission.
//! A check whose valid sample exceeds that stamp by more than [`BOOTSTRAP_COMMAND_BOUND_US`](super::metadata::BOOTSTRAP_COMMAND_BOUND_US) ends the open held.
//! Timeout cases script the platform's clock samples and hold the selected command's completion in the simulated device.

use super::super::device::sim::{Captured, Fault, Media, SimControl, media};
use super::super::device::{BlockWrite, CommandToken, DeviceStatus, Disk, Operation};
use super::super::owner::Storage;
use super::super::readiness::State;
use super::super::recovery::{MetadataOutcome, Slot};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{MEDIA, OneBlock, fixture_format};
use super::Volume;
use super::bootstrap_tests::{arena, attach, over, read_starts};
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::metadata::{BOOTSTRAP_COMMAND_BOUND_NS as BOUND, Phase};
use super::sealed_sim_tests::{CANDIDATES, constructed};
use super::volume_tests::storage as plain;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of,
};
use crate::storage::store_tests::client;
use crate::storage::warm_sim::{
    Successor, append_suffix_as, attach_successor, block_unit, object_key, removal_of, shard_store,
    storage as warm_storage, storage_reading, tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, ServingAuthority};

const T0: u64 = 7_000_000_000;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;
const COUNT: u8 = 4;
const REMOVED: u8 = 2;
const ROUNDS: usize = 512;

type Tested<'s, 'a, D> = Volume<'s, 'a, TestPlatform, D>;

fn at(storage: &Storage<TestPlatform>, sample: Option<u64>) {
    storage.platform.ticks(&[sample]);
}

#[derive(Debug, Clone, Copy)]
struct Submitted {
    token: CommandToken,
    reads: bool,
    start: u64,
}

fn submissions(control: &SimControl) -> Vec<Submitted> {
    (control.capture().events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation,
                device,
                ..
            } => Some(Submitted {
                token,
                reads: operation == Operation::Read,
                start: device.start(),
            }),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Ended {
    outcome: MetadataOutcome,
    readiness: State,
    closed: bool,
    cold_root: bool,
    unread_units: u32,
    suffix_missed: u64,
    suffix_unread: u64,
}

fn ended<D: Disk>(storage: &Storage<TestPlatform>, volume: &Tested<'_, '_, D>) -> Ended {
    let warm = volume.recovery_report().warm;
    Ended {
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        closed: storage.is_closed(),
        cold_root: warm.cold_root,
        unread_units: warm.unread_units,
        suffix_missed: warm.suffix_missed,
        suffix_unread: warm.suffix_unread,
    }
}

fn outstanding<D: Disk>(volume: &Tested<'_, '_, D>) -> usize {
    (volume.metadata.commands.iter().flatten())
        .filter(|command| command.buffer.is_none())
        .count()
}

fn ticks<D: Disk>(volume: &mut Tested<'_, '_, D>, control: &SimControl, count: usize) {
    for _ in 0..count {
        tick(volume, control);
    }
}

fn hold_first<D: Disk>(
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
    pick: impl Fn(&Tested<'_, '_, D>, &[Submitted], Submitted) -> bool,
) -> CommandToken {
    let mut seen = 0;
    for _ in 0..ROUNDS {
        let all = submissions(control);
        for (n, &submitted) in all.iter().enumerate().skip(seen) {
            if pick(volume, &all[..n], submitted) {
                control.hold(submitted.token);
                return submitted.token;
            }
        }
        seen = all.len();
        assert!(
            volume.readiness().initializing(),
            "premise: the bootstrap ended {:?} before the picked command: {:?} (block 0 at {})",
            volume.metadata_outcome(),
            submissions(control),
            u64::from(block_unit(0)) * IO_UNIT as u64
        );
        tick(volume, control);
    }
    panic!(
        "premise: the picked command never reached the device\n{}",
        control.describe()
    );
}

fn root_reads(before: &[Submitted]) -> usize {
    (before.iter())
        .filter(|submitted| submitted.reads && submitted.start < ROOT_BYTES)
        .count()
}

fn held_past<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
    pick: impl Fn(&Tested<'_, '_, D>, &[Submitted], Submitted) -> bool,
) -> [Ended; 3] {
    at(storage, Some(T0));
    let token = hold_first(volume, control, pick);
    assert!(
        outstanding(volume) > 0,
        "premise: the held command is outstanding"
    );
    at(storage, Some(T0 + BOUND));
    ticks(volume, control, 4);
    let at_bound = ended(storage, volume);
    at(storage, Some(T0 + BOUND + 1));
    tick(volume, control);
    let expired = ended(storage, volume);
    control.release(token);
    ticks(volume, control, 4);
    assert_eq!(
        control.pending(),
        0,
        "premise: the late completion was delivered"
    );
    [at_bound, expired, ended(storage, volume)]
}

fn held_as_it_stood(row: &str, [at_bound, expired, released]: [Ended; 3]) {
    assert_eq!(
        (at_bound.outcome, at_bound.readiness, at_bound.closed),
        (MetadataOutcome::Bootstrapping, State::Loading, false),
        "{row}: the open loads at the stamp plus the bound"
    );
    assert_eq!(
        (expired.outcome, expired.readiness, expired.closed),
        (MetadataOutcome::Bootstrapping, State::Withheld, true),
        "{row}: past the bound the open ends held"
    );
    assert_eq!(
        (
            expired.cold_root,
            expired.unread_units,
            expired.suffix_missed,
            expired.suffix_unread
        ),
        (at_bound.cold_root, 0, 0, 0),
        "{row}: the expiry stores no answer and counts nothing unread"
    );
    assert_eq!(
        released, expired,
        "{row}: the late completion changes nothing"
    );
}

fn cold<R>(
    store: &Media,
    body: impl for<'s, 'a> FnOnce(
        &'s Storage<TestPlatform>,
        &mut super::super::volume_fixture::TestVolume<'s, 'a>,
        &SimControl,
    ) -> R,
) -> R {
    let storage = plain(2);
    let arena = arena();
    let (disk, control) = over(store);
    at(&storage, Some(T0));
    let mut volume = attach(&storage, &arena, disk);
    body(&storage, &mut volume, &control)
}

fn unformatted<D: Disk>(volume: &mut Tested<'_, '_, D>, control: &SimControl) {
    for _ in 0..ROUNDS {
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            volume
                .format_from(fixture_format)
                .expect("premise: the format is accepted");
            return;
        }
        tick(volume, control);
    }
    panic!(
        "premise: the bootstrap never waited unformatted\n{}",
        control.describe()
    );
}

fn wide_slot_a(unit: u32) -> Media {
    let store = media(MEDIA);
    let records = |block: &mut [u8]| block[12..16].copy_from_slice(&unit.to_le_bytes());
    constructed(&store, Slot::A, records, false);
    constructed(&store, Slot::B, |_| {}, false);
    store
}

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

fn warm<R>(
    area: BlockWrite,
    refused: bool,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> R {
    warm_on(area, refused, 1, body).0
}

fn warm_on<R>(
    area: BlockWrite,
    refused: bool,
    commands: u32,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> (R, bool) {
    let held = facts(area);
    let a = tenure_a_with(COUNT, content);
    drop(held);
    let records = shard_store(a.named, false);
    let entry = (a.entries.iter())
        .find(|entry| entry.key == object_key(REMOVED))
        .expect("premise: the checkpoint holds the removed object");
    let write = match (refused, area) {
        (false, _) => area,
        (true, BlockWrite::Atomic) => BlockWrite::Sealed,
        (true, BlockWrite::Sealed) => BlockWrite::Atomic,
    };
    let appended = append_suffix_as(&records, (0, write), &[removal_of(entry)], false);
    assert!(
        appended.unreserved.is_none(),
        "premise: the suffix reserves"
    );
    for (lsn, bytes) in &appended.blocks {
        let at = block_unit(*lsn) as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
    }
    let _facts = facts(area);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let named = shard_record(&records);
    let (storage, buffers) = match commands {
        1 => (warm_storage(1), arena_with(4, 9)),
        _ => (storage_reading(commands, 2), successor_arena(commands)),
    };
    at(&storage, Some(T0));
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    let result = body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    (result, shard_record(&records) == named)
}

fn shard_record(
    records: &crate::storage::store::sim::Shared,
) -> crate::failover::records::ShardRecord {
    let read = client(records).read::<crate::failover::records::ShardRecord>(
        crate::storage::store::Key::Shard(crate::storage::store_tests::shard()),
    );
    *read.expect("the shard record").value()
}

fn successor_arena(maintenance: u32) -> super::super::device::BufferArena<TestPlatform> {
    use super::super::device::{BufferConfig, PoolKind, PoolSpec};
    use super::super::volume_fixture::BUFFER;
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let pools = [
        pool(PoolKind::ReadResponse, 4, BUFFER),
        pool(PoolKind::ReceiveWrite, 9, BUFFER),
        pool(PoolKind::Maintenance, maintenance, 4096),
        pool(PoolKind::Reservation, 2, 4096),
    ];
    let validated = BufferConfig {
        hugepage: super::super::os::HugepageSize::TwoMiB,
        nodes: super::super::placement::NodeMask::from_nodes(&[0]).expect("node 0"),
        pools: &pools,
    }
    .validate()
    .expect("valid");
    super::super::device::BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut super::super::ledger::EngineBudget::new(usize::MAX),
    )
    .expect("arena")
}

fn slot_read(submitted: Submitted) -> bool {
    submitted.reads
        && submitted.start >= ROOT_BYTES
        && submitted.start < u64::from(block_unit(0)) * IO_UNIT as u64
}

fn suffix_read(submitted: Submitted) -> bool {
    submitted.reads && submitted.start == u64::from(block_unit(0)) * IO_UNIT as u64
}

type WarmRow = (bool, &'static str, fn(Submitted) -> bool);

const AREAS: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

fn facts(area: BlockWrite) -> Option<OneBlock> {
    (area == BlockWrite::Sealed).then(|| OneBlock::hold(area))
}

#[test]
fn each_kind_of_bootstrap_command_held_past_the_bound_ends_the_open_held_and_decides_nothing() {
    for area in AREAS {
        let held = facts(area);
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            assert!(
                matches!(volume.metadata.phase, Phase::Gate { .. })
                    && volume.metadata.commands.iter().all(Option::is_none),
                "{area:?}: no cell holds a command before the gate passes"
            );
            held_past(storage, volume, control, |_, _, submitted| {
                submitted.reads && submitted.start == 0
            })
        });
        held_as_it_stood(&format!("{area:?} root probe"), seen);
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            unformatted(volume, control);
            held_past(storage, volume, control, |_, _, submitted| !submitted.reads)
        });
        held_as_it_stood(&format!("{area:?} RESET root write"), seen);
        drop(held);
        let warm_rows: &[WarmRow] = match area {
            BlockWrite::Atomic => &[(false, "slot", slot_read), (false, "suffix", suffix_read)],
            BlockWrite::Sealed => &[
                (false, "slot", slot_read),
                (false, "suffix", suffix_read),
                (true, "slot", slot_read),
            ],
        };
        for &(refused, name, read) in warm_rows {
            let seen = warm(area, refused, |storage, volume, control| {
                assert!(
                    volume.table.reservation_limits().is_some(),
                    "premise: the successor's driver states reservation limits"
                );
                held_past(storage, volume, control, |_, _, submitted| read(submitted))
            });
            if area == BlockWrite::Atomic {
                assert!(
                    seen[0].cold_root,
                    "premise: the atomic warm probe stored an answer"
                );
            }
            held_as_it_stood(
                &format!("{area:?} warm {name} read, refused {refused}"),
                seen,
            );
        }
    }
    let held = facts(BlockWrite::Sealed);
    let seen = cold(&wide_slot_a(12_288), |storage, volume, control| {
        held_past(storage, volume, control, |volume, before, submitted| {
            submitted.reads
                && !before.is_empty()
                && volume.metadata.wider.is_some()
                && matches!(volume.metadata.phase, Phase::ProbeA)
        })
    });
    held_as_it_stood("a piece of the wider slot A read", seen);
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        held_past(storage, volume, control, |volume, _, submitted| {
            submitted.reads
                && submitted.start == CANDIDATES[0]
                && matches!(volume.metadata.phase, Phase::Scan { .. })
        })
    });
    held_as_it_stood("a slot B candidate read", seen);
    drop(held);
    let seen = warm(BlockWrite::Sealed, true, |storage, volume, control| {
        held_past(storage, volume, control, |volume, before, submitted| {
            submitted.reads
                && submitted.start < ROOT_BYTES
                && root_reads(before) == 2
                && volume.metadata.cold_reads
        })
    });
    held_as_it_stood("a delayed cold-root read behind a refused load", seen);
    let seen = warm(BlockWrite::Sealed, true, |storage, volume, control| {
        held_past(storage, volume, control, |volume, before, submitted| {
            submitted.reads
                && submitted.start == 0
                && root_reads(before) == 7
                && volume.metadata.confirming
        })
    });
    held_as_it_stood("the confirming read", seen);
}

#[test]
fn the_phase_tables_control_row_a_completion_inside_the_bound_proceeds() {
    let proceeded = cold(&media(MEDIA), |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        at(storage, Some(T0 + BOUND / 2));
        tick(volume, control);
        control.release(token);
        settled(storage, volume, control)
    });
    assert_eq!(
        end(proceeded),
        WAITING,
        "a completion inside the bound proceeds: {proceeded:?}"
    );
}

fn root_starts(control: &SimControl) -> Vec<u64> {
    (read_starts(control).into_iter())
        .filter(|start| *start < ROOT_BYTES)
        .collect()
}

fn stepped<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
    step: u64,
) -> (Ended, u64) {
    let (mut seen, mut held) = (0, Vec::new());
    for k in 0..ROUNDS as u64 {
        at(storage, Some(T0 + k * step));
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            volume
                .format_from(fixture_format)
                .expect("premise: the format is accepted");
        } else if !volume.readiness().initializing() {
            return (ended(storage, volume), k * step);
        }
        for token in held.drain(..) {
            control.release(token);
        }
        tick(volume, control);
        let all = submissions(control);
        for submitted in &all[seen..] {
            if control.try_hold(submitted.token).is_ok() {
                held.push(submitted.token);
            }
        }
        seen = all.len();
    }
    panic!("premise: the open never ended\n{}", control.describe());
}

#[test]
fn a_warm_open_whose_commands_complete_opens_with_the_gates_two_root_reads() {
    for area in AREAS {
        let (seen, roots) = warm(area, false, |storage, volume, control| {
            (stepped(storage, volume, control, 0).0, root_starts(control))
        });
        assert_eq!(
            (seen.outcome, seen.closed),
            (MetadataOutcome::Open, false),
            "{area:?}: {seen:?}"
        );
        assert_eq!(
            roots,
            [0, IO_UNIT as u64],
            "{area:?}: the gate's two root reads"
        );
    }
}

#[test]
fn an_open_several_bounds_long_whose_commands_each_complete_inside_the_bound_opens() {
    for area in AREAS {
        let held = facts(area);
        let (seen, spent) = cold(&media(MEDIA), |storage, volume, control| {
            stepped(storage, volume, control, BOUND)
        });
        assert_eq!(
            (seen.outcome, seen.closed),
            (MetadataOutcome::Open, false),
            "{area:?}"
        );
        assert!(
            spent >= 4 * BOUND,
            "{area:?}: premise: the open spans bounds, {spent}"
        );
        drop(held);
        let (seen, spent) = warm(area, false, |storage, volume, control| {
            stepped(storage, volume, control, BOUND)
        });
        assert_eq!(
            (seen.outcome, seen.closed),
            (MetadataOutcome::Open, false),
            "{area:?}"
        );
        assert!(
            spent >= 4 * BOUND,
            "{area:?}: premise: the open spans bounds, {spent}"
        );
    }
}

fn probe_held<R>(
    body: impl for<'s, 'a> FnOnce(
        &'s Storage<TestPlatform>,
        &mut super::super::volume_fixture::TestVolume<'s, 'a>,
        &SimControl,
        CommandToken,
    ) -> R,
) -> R {
    cold(&media(MEDIA), |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        body(storage, volume, control, token)
    })
}

fn settled<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
) -> Ended {
    for _ in 0..64 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping
            || !volume.readiness().initializing()
        {
            break;
        }
        tick(volume, control);
    }
    ended(storage, volume)
}

const WAITING: (MetadataOutcome, State, bool) =
    (MetadataOutcome::Unformatted, State::Loading, false);
const HELD: (MetadataOutcome, State, bool) =
    (MetadataOutcome::Bootstrapping, State::Withheld, true);
const LOADING: (MetadataOutcome, State, bool) =
    (MetadataOutcome::Bootstrapping, State::Loading, false);

fn end(seen: Ended) -> (MetadataOutcome, State, bool) {
    (seen.outcome, seen.readiness, seen.closed)
}

#[test]
fn a_count_equal_to_the_bound_keeps_the_open_loading() {
    let (at_bound, seen) = probe_held(|storage, volume, control, token| {
        at(storage, Some(T0 + BOUND));
        ticks(volume, control, 16);
        let at_bound = ended(storage, volume);
        control.release(token);
        (at_bound, settled(storage, volume, control))
    });
    assert_eq!(end(at_bound), LOADING, "{at_bound:?}");
    assert_eq!(end(seen), WAITING, "{seen:?}");
}

#[test]
fn a_terminal_delivered_in_the_expiring_step_wins() {
    let seen = probe_held(|storage, volume, control, token| {
        at(storage, Some(T0 + BOUND + 1));
        control.release(token);
        settled(storage, volume, control)
    });
    assert_eq!(end(seen), WAITING, "{seen:?}");
}

#[test]
fn a_terminal_first_delivered_a_step_after_the_expiry_meets_a_held_open_and_the_next_start_opens() {
    let store = media(MEDIA);
    let (expired, late) = cold(&store, |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        at(storage, Some(T0 + BOUND + 1));
        tick(volume, control);
        let expired = ended(storage, volume);
        control.release(token);
        ticks(volume, control, 8);
        assert_eq!(
            control.pending(),
            0,
            "premise: the late completion was delivered"
        );
        (expired, ended(storage, volume))
    });
    assert_eq!(end(expired), HELD, "{expired:?}");
    assert_eq!(
        (late.outcome, late.readiness, late.cold_root),
        (expired.outcome, expired.readiness, expired.cold_root),
        "the late terminal changes no decision and no readiness"
    );
    let next = cold(&store, |storage, volume, control| {
        stepped(storage, volume, control, 0).0
    });
    assert_eq!(
        (next.outcome, next.closed),
        (MetadataOutcome::Open, false),
        "the next start opens with no operator act: {next:?}"
    );
}

#[test]
fn a_command_whose_completion_never_arrives_ends_the_open_held_and_stays_in_the_tables_custody() {
    let (seen, pending) = probe_held(|storage, volume, control, _token| {
        at(storage, Some(T0 + BOUND + 1));
        ticks(volume, control, 16);
        (ended(storage, volume), volume.table.report().pending)
    });
    assert_eq!(end(seen), HELD, "{seen:?}");
    assert_eq!(
        pending, 1,
        "the device command stays in the table's custody"
    );
}

fn checks<D: Disk>(volume: &mut Tested<'_, '_, D>, control: &SimControl, count: usize) {
    for _ in 0..count {
        tick(volume, control);
        let _ = volume.metadata_step(0);
    }
}

#[test]
fn failed_submit_and_check_samples_count_from_the_first_valid_sample_of_a_later_check() {
    const T1: u64 = T0 + 5 * BOUND;
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        at(storage, None);
        let _token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        checks(volume, control, 4);
        let failing = ended(storage, volume);
        at(storage, Some(T1));
        checks(volume, control, 1);
        at(storage, Some(T1 + BOUND));
        checks(volume, control, 4);
        let at_bound = ended(storage, volume);
        at(storage, Some(T1 + BOUND + 1));
        checks(volume, control, 1);
        [failing, at_bound, ended(storage, volume)]
    });
    assert_eq!(
        end(seen[0]),
        LOADING,
        "failed samples are no evidence of expiry"
    );
    assert_eq!(
        end(seen[1]),
        LOADING,
        "the count starts at the first valid sample"
    );
    assert_eq!(end(seen[2]), HELD, "{:?}", seen[2]);
}

#[test]
fn repeated_and_backward_samples_between_valid_advances_neither_expire_nor_rebase_the_count() {
    let samples = [
        T0,
        T0,
        T0 - 1_000,
        T0 + BOUND / 2,
        T0 + BOUND / 2 - 1,
        T0 + BOUND,
        T0 + BOUND - 7,
        T0 + BOUND,
    ];
    let seen = probe_held(|storage, volume, control, _token| {
        let mut loading = Vec::new();
        for sample in samples {
            at(storage, Some(sample));
            checks(volume, control, 1);
            loading.push(end(ended(storage, volume)));
        }
        at(storage, Some(T0 + BOUND + 1));
        checks(volume, control, 1);
        (loading, ended(storage, volume))
    });
    assert_eq!(seen.0, [LOADING; 8], "{samples:?}");
    assert_eq!(
        end(seen.1),
        HELD,
        "the count runs from the stamp: {:?}",
        seen.1
    );
}

#[test]
fn awake_time_on_both_sides_of_a_suspend_adds_to_the_count() {
    let seen = probe_held(|storage, volume, control, _token| {
        at(storage, Some(T0 + BOUND / 2));
        checks(volume, control, 1);
        checks(volume, control, 8);
        at(storage, Some(T0 + BOUND));
        checks(volume, control, 1);
        let at_bound = ended(storage, volume);
        at(storage, Some(T0 + BOUND + 1));
        checks(volume, control, 1);
        (at_bound, ended(storage, volume))
    });
    assert_eq!(end(seen.0), LOADING, "{:?}", seen.0);
    assert_eq!(end(seen.1), HELD, "{:?}", seen.1);
}

#[test]
fn a_successful_reset_write_delivered_at_the_boundary_opens() {
    for area in AREAS {
        let _held = facts(area);
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            unformatted(volume, control);
            let token = hold_first(volume, control, |_, before, submitted| {
                !submitted.reads && before.iter().any(|earlier| !earlier.reads)
            });
            at(storage, Some(T0 + BOUND + 1));
            control.release(token);
            stepped_from(storage, volume, control, T0 + BOUND + 1)
        });
        assert_eq!(
            (seen.outcome, seen.closed),
            (MetadataOutcome::Open, false),
            "{area:?}: {seen:?}"
        );
    }
}

fn stepped_from<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
    sample: u64,
) -> Ended {
    at(storage, Some(sample));
    for _ in 0..ROUNDS {
        if !volume.readiness().initializing() {
            break;
        }
        tick(volume, control);
    }
    ended(storage, volume)
}

fn waits_a_bound_from(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::volume_fixture::TestVolume<'_, '_>,
    control: &SimControl,
    stamp: u64,
) -> [(MetadataOutcome, State, bool); 3] {
    at(storage, Some(T0 + BOUND + 1));
    ticks(volume, control, 4);
    let past_the_first = end(ended(storage, volume));
    at(storage, Some(stamp + BOUND));
    ticks(volume, control, 4);
    let at_bound = end(ended(storage, volume));
    at(storage, Some(stamp + BOUND + 1));
    tick(volume, control);
    [past_the_first, at_bound, end(ended(storage, volume))]
}

#[test]
fn a_resubmitted_reset_write_waits_a_whole_bound_from_its_own_sample() {
    const RESUBMIT: u64 = T0 + BOUND - 10;
    for area in AREAS {
        let _held = facts(area);
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            unformatted(volume, control);
            let first = hold_first(volume, control, |_, _, submitted| !submitted.reads);
            at(storage, Some(RESUBMIT));
            control.fault(first, Fault::Status(DeviceStatus::Kernel(-5)));
            control.release(first);
            let _again = hold_first(volume, control, |_, before, submitted| {
                !submitted.reads && before.iter().any(|earlier| !earlier.reads)
            });
            assert_eq!(
                volume.report().metadata_failed,
                1,
                "premise: the first write failed and the retry is the resubmission"
            );
            waits_a_bound_from(storage, volume, control, RESUBMIT)
        });
        assert_eq!(seen, [LOADING, LOADING, HELD], "{area:?}");
    }
}

#[test]
fn a_second_wider_piece_waits_a_whole_bound_from_its_own_sample() {
    const SECOND: u64 = T0 + BOUND - 10;
    let _held = facts(BlockWrite::Sealed);
    let seen = cold(&wide_slot_a(12_288), |storage, volume, control| {
        let piece = |volume: &super::super::volume_fixture::TestVolume<'_, '_>,
                     before: &[Submitted],
                     submitted: Submitted| {
            submitted.reads
                && !before.is_empty()
                && volume.metadata.wider.is_some()
                && matches!(volume.metadata.phase, Phase::ProbeA)
        };
        let first = hold_first(volume, control, piece);
        let pieces = submissions(control).len();
        at(storage, Some(SECOND));
        control.release(first);
        let _second = hold_first(volume, control, |volume, before, submitted| {
            before.len() >= pieces && piece(volume, before, submitted)
        });
        waits_a_bound_from(storage, volume, control, SECOND)
    });
    assert_eq!(seen, [LOADING, LOADING, HELD]);
}

#[test]
fn a_command_staged_past_the_bound_counts_from_its_accepted_submit() {
    use super::super::device::{RefusalReason, SubmitRefusal};
    const ACCEPTED: u64 = T0 + 3 * BOUND;
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        let full = SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        };
        for refused in 0..3 {
            control.refuse_next(full);
            at(storage, Some(T0 + refused * BOUND));
            tick(volume, control);
        }
        assert_eq!(
            (
                volume.report().metadata_refused,
                volume.report().metadata_submitted
            ),
            (3, 0),
            "premise: the probe stayed staged through three bounds"
        );
        at(storage, Some(ACCEPTED));
        let _token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        waits_a_bound_from(storage, volume, control, ACCEPTED)
    });
    assert_eq!(seen, [LOADING, LOADING, HELD]);
}

#[test]
fn a_driver_that_states_no_reservation_limits_expires_alike() {
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        assert!(
            volume.table.reservation_limits().is_none(),
            "premise: the simulated driver states no reservation limits"
        );
        held_past(storage, volume, control, |_, _, submitted| submitted.reads)
    });
    held_as_it_stood("no reservation limits", seen);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Loss,
    Close,
    Withdrawal,
}

fn acted(act: Act, sample: u64) -> (Ended, bool, Option<Phase>) {
    probe_held(|storage, volume, control, _token| {
        at(storage, Some(sample));
        match act {
            Act::Loss => control.set_gone(),
            Act::Close => {
                let _ = volume.close();
            }
            Act::Withdrawal => {
                let _ = storage.withdraw();
            }
        }
        ticks(volume, control, 4);
        let phase = (!volume.metadata.running()).then(|| volume.metadata.phase.clone());
        (ended(storage, volume), volume.is_lost(), phase)
    })
}

#[test]
fn a_loss_a_close_and_a_withdrawal_behind_a_command_held_past_the_bound_each_leave_their_own_end() {
    for act in [Act::Loss, Act::Close, Act::Withdrawal] {
        let past = acted(act, T0 + BOUND + 1);
        let inside = acted(act, T0 + BOUND / 2);
        assert_eq!(past, inside, "{act:?}: the end is the act's own");
        assert_eq!(past.0.outcome, MetadataOutcome::Bootstrapping, "{act:?}");
        assert_eq!(past.1, act == Act::Loss, "{act:?}: {past:?}");
    }
    let held = acted(Act::Withdrawal, T0 + BOUND + 1);
    assert_eq!(
        (held.0.readiness, held.0.closed, held.2),
        (State::Withheld, false, None),
        "a withdrawn readiness stops the metadata step ahead of the check"
    );
    let warm_withdrawn = warm(BlockWrite::Atomic, false, |storage, volume, control| {
        let _token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        at(storage, Some(T0 + BOUND + 1));
        let _ = storage.withdraw();
        checks(volume, control, 4);
        (ended(storage, volume), volume.metadata.running())
    });
    assert_eq!(
        (
            warm_withdrawn.0.readiness,
            warm_withdrawn.0.closed,
            warm_withdrawn.1
        ),
        (State::Withheld, false, true),
        "a step behind a withdrawn readiness returns ahead of the check: {warm_withdrawn:?}"
    );
}

#[test]
fn a_terminal_picked_and_not_yet_applied_wins_over_the_bound() {
    let (unapplied, seen) = probe_held(|storage, volume, control, token| {
        at(storage, Some(T0 + BOUND + 1));
        control.release(token);
        control.tick(64);
        let _ = volume.table.poll(&mut volume.scratch);
        assert_eq!(
            volume.scratch.len(),
            1,
            "premise: the probe's terminal is picked"
        );
        let stepped = volume.metadata_step(1);
        let unapplied = (stepped, end(ended(storage, volume)));
        (unapplied, settled(storage, volume, control))
    });
    assert_eq!(
        unapplied,
        (0, LOADING),
        "the step returns while a picked terminal is unapplied"
    );
    assert_eq!(end(seen), WAITING, "the picked terminal wins: {seen:?}");
}

#[test]
fn a_loss_latched_at_the_expirys_tick_ends_lost_with_the_outcome_bootstrapping() {
    let seen = probe_held(|storage, volume, control, token| {
        at(storage, Some(T0 + BOUND + 1));
        control.latch_gone_at_pick();
        control.release(token);
        tick(volume, control);
        (ended(storage, volume), volume.is_lost())
    });
    assert!(seen.1, "the volume reads the latched loss: {seen:?}");
    assert_eq!(seen.0.outcome, MetadataOutcome::Bootstrapping, "{seen:?}");
    assert!(seen.0.closed, "{seen:?}");
}

#[test]
fn a_completion_with_the_driver_waits_out_a_tick_with_no_room_for_its_poll() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        at(storage, Some(T0 + BOUND - 1));
        control.release(token);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            1,
            "premise: the completion is with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        let mut no_room = Vec::with_capacity(1);
        let _ = volume.poll_storage(0, &mut no_room);
        let waited = (end(ended(storage, volume)), outstanding(volume));
        let mut room = Vec::with_capacity(16);
        let _ = volume.poll_storage(0, &mut room);
        let applied = (control.deliverable(), end(ended(storage, volume)));
        let opened = stepped_from(storage, volume, control, T0 + BOUND + 1);
        (waited, applied, opened)
    });
    assert_eq!(
        seen.0,
        (LOADING, 1),
        "a tick with no room for its poll holds no end"
    );
    assert_eq!(
        seen.1,
        (0, LOADING),
        "the terminal applies once room returns"
    );
    assert_eq!(
        (seen.2.outcome, seen.2.closed),
        (MetadataOutcome::Open, false),
        "the warm open goes on: {:?}",
        seen.2
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn a_full_pick_of_another_terminal_leaves_the_wanted_one_with_the_driver_and_the_bound_waits() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        volume.tick.terminal_burst = 1;
        volume.scratch = Vec::with_capacity(1);
        let other = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        let wanted = hold_first(volume, control, |_, before, submitted| {
            slot_read(submitted) && before.iter().any(|earlier| earlier.token == other)
        });
        assert_eq!(
            outstanding(volume),
            2,
            "premise: two slot reads are outstanding"
        );
        at(storage, Some(T0 + BOUND - 1));
        control.release(other);
        control.release(wanted);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            2,
            "premise: both completions are with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        let mut room = Vec::with_capacity(16);
        let _ = volume.poll_storage(0, &mut room);
        let waited = (end(ended(storage, volume)), control.deliverable());
        (
            waited,
            stepped_from(storage, volume, control, T0 + BOUND + 1),
        )
    });
    assert_eq!(
        seen.0,
        (LOADING, 1),
        "the full pick leaves the wanted completion queued and holds no end"
    );
    assert_eq!(
        (seen.1.outcome, seen.1.closed),
        (MetadataOutcome::Open, false),
        "the warm open goes on: {:?}",
        seen.1
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn a_left_out_completion_behind_a_skipped_or_full_pick_ends_held_at_the_next_eligible_check() {
    let (no_room, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let _token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        at(storage, Some(T0 + BOUND + 1));
        let mut no_room = Vec::with_capacity(1);
        let _ = volume.poll_storage(0, &mut no_room);
        let waited = end(ended(storage, volume));
        tick(volume, control);
        (
            waited,
            end(ended(storage, volume)),
            volume.table.report().pending,
        )
    });
    assert_eq!(
        no_room.1, HELD,
        "the next eligible check ends the open held"
    );
    assert_eq!(
        no_room.2, 1,
        "the device command stays in the table's custody"
    );
    assert!(kept, "the record keeps its checkpoint named");
    let (full, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        volume.tick.terminal_burst = 1;
        volume.scratch = Vec::with_capacity(1);
        let other = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        let _wanted = hold_first(volume, control, |_, before, submitted| {
            slot_read(submitted) && before.iter().any(|earlier| earlier.token == other)
        });
        at(storage, Some(T0 + BOUND - 1));
        control.release(other);
        control.tick(64);
        at(storage, Some(T0 + BOUND + 1));
        let mut room = Vec::with_capacity(16);
        let _ = volume.poll_storage(0, &mut room);
        let waited = end(ended(storage, volume));
        let _ = volume.poll_storage(0, &mut room);
        (
            waited,
            end(ended(storage, volume)),
            volume.table.report().pending,
        )
    });
    assert_eq!(full.1, HELD, "the next eligible check ends the open held");
    assert_eq!(full.2, 1, "the device command stays in the table's custody");
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn a_late_stamp_waits_for_a_sample_at_or_above_the_highest_one_the_bootstrap_observed() {
    const HIGH: u64 = T0 + 3 * BOUND;
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        at(storage, Some(HIGH));
        let first = hold_first(volume, control, |_, _, submitted| submitted.reads);
        tick(volume, control);
        at(storage, None);
        control.release(first);
        let _second = hold_first(volume, control, |_, before, submitted| {
            submitted.reads && before.iter().any(|earlier| earlier.token == first)
        });
        at(storage, Some(T0));
        checks(volume, control, 2);
        at(storage, Some(T0 + BOUND + 1));
        checks(volume, control, 4);
        let below = end(ended(storage, volume));
        at(storage, Some(HIGH));
        checks(volume, control, 1);
        at(storage, Some(HIGH + BOUND));
        checks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(HIGH + BOUND + 1));
        checks(volume, control, 1);
        [below, at_bound, end(ended(storage, volume))]
    });
    assert_eq!(
        seen,
        [LOADING, LOADING, HELD],
        "a check sample below the highest one observed starts no count"
    );
}

#[test]
fn a_healthy_sealed_warm_load_with_a_failed_admission_sample_goes_on_warm() {
    for trusted in [false, true] {
        let seen = warm(BlockWrite::Sealed, false, |storage, volume, control| {
            at(storage, None);
            let token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
            checks(volume, control, 4);
            if trusted {
                at(storage, Some(T0 + 5 * BOUND));
            }
            let done = volume.report().metadata_done;
            control.release(token);
            tick(volume, control);
            let delivered = (control.deliverable(), volume.report().metadata_done > done);
            (
                delivered,
                stepped_from(storage, volume, control, T0 + 5 * BOUND),
            )
        });
        assert_eq!(seen.0, (0, true), "trusted {trusted}: the terminal applied");
        assert_eq!(
            (seen.1.outcome, seen.1.closed),
            (MetadataOutcome::Open, false),
            "trusted {trusted}: the load goes on warm: {:?}",
            seen.1
        );
    }
}
