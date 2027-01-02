//! `metadata_step` uses samples at or above `sample_floor` for deadline checks and command stamps.
//! Timeout cases script the platform's clock samples and hold the selected command's completion in the simulated device.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::sim::{Captured, Fault, Media, SimControl, media};
use super::super::device::{BlockWrite, CommandToken, DeviceStatus, Disk, Operation};
use super::super::owner::Storage;
use super::super::readiness::State;
use super::super::recovery::{Labeled, MetadataOutcome, Slot, StoreLabel};
use super::super::test_platform::{IN_SAMPLE, TestPlatform};
use super::super::volume_fixture::{MEDIA, OneBlock, fixture_format};
use super::Volume;
use super::attach::Owner;
use super::authority::AuthorityRefusal;
use super::authority_tests::Clock;
use super::bootstrap_tests::{arena, attach, attach_with, over, read_starts, run};
use super::gate_fixture::{arena as gate_arena, attach_reserving};
use super::metadata::{BOOTSTRAP_COMMAND_BOUND_NS as BOUND, Phase};
use super::sealed_sim_tests::{CANDIDATES, torn_wide_beside_valid};
use super::volume_tests::{
    TICK, arena_with as open_arena, attach_laid_out, last_submitted, storage as plain,
};
use crate::failover::restart::tests::shard_now;
use crate::failover::takeover::tests::{Card, a_holds_c_registered, c_host, c_pair, stored_c};
use crate::storage::warm_sim::{
    Successor, append_suffix_as, block_unit, inline, object_key, removal_of, shard_store,
    takeover_with, tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, ServingAuthority};

const T0: u64 = 7_000_000_000;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;
const SLOTS_AT: u64 = crate::failover::records::FIRST_SLOT_UNIT * IO_UNIT as u64;
pub(crate) const COUNT: u8 = 4;
pub(crate) const REMOVED: u8 = 2;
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
    len: u32,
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
                len: device.byte_len(),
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

/// The fixture requires the first tick after submission to produce an empty, drained pick while the command remains outstanding.
fn first_check<D: Disk>(volume: &mut Tested<'_, '_, D>, control: &SimControl) {
    tick(volume, control);
    assert!(
        volume.pick_drained.get(),
        "premise: the first tick behind the submit made an empty, drained pick"
    );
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

fn mapped<D: Disk>(volume: &Tested<'_, '_, D>, token: CommandToken) -> bool {
    (volume.tokens.iter().flatten()).any(|mapped| mapped.token == token)
}

fn held_past<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
    late: Option<Fault>,
    pick: impl Fn(&Tested<'_, '_, D>, &[Submitted], Submitted) -> bool,
) -> [Ended; 3] {
    at(storage, Some(T0));
    let token = hold_first(volume, control, pick);
    assert!(
        outstanding(volume) > 0,
        "premise: the held command is outstanding"
    );
    first_check(volume, control);
    at(storage, Some(T0 + BOUND));
    ticks(volume, control, 4);
    let at_bound = ended(storage, volume);
    at(storage, Some(T0 + BOUND + 1));
    let ((), picks) = super::gate_fixture::traced(|| tick(volume, control));
    if volume.table.reservation_limits().is_some() {
        assert!(
            behind_the_reading(&picks).is_some_and(|(_, raw, word)| raw == 0 && word),
            "over the reserving driver the expiring tick makes one more pick behind its overdue reading, empty and drained: {picks:?}"
        );
    } else {
        assert!(
            picks.is_empty(),
            "the simulated disk records no pick: {picks:?}"
        );
    }
    let expired = ended(storage, volume);
    assert!(
        volume.metadata.commands.iter().all(Option::is_none) && mapped(volume, token),
        "the expiry empties the cells and the table keeps the held command"
    );
    let (stale, failed, done) = (
        volume.report().stale,
        volume.report().metadata_failed,
        volume.report().metadata_done,
    );
    if let Some(fault) = late {
        control.fault(token, fault);
    }
    control.release(token);
    ticks(volume, control, 4);
    assert!(
        !mapped(volume, token) && volume.report().stale == stale && control.pending() == 0,
        "premise: the owner applied the held command's late terminal"
    );
    assert_eq!(
        volume.report().metadata_failed - failed,
        u64::from(late.is_some()),
        "premise: the late terminal ended as released"
    );
    assert_eq!(
        volume.report().metadata_done - done,
        u64::from(late.is_none()),
        "the owner counts a successful late terminal after the expiry cleared its cell"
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
    cold_under(store, ServingAuthority::fixture(), body)
}

const LAID: crate::failover::records::Layout = crate::failover::records::Layout {
    units: 16,
    slots: 3,
    slot_units: 2,
    entries: crate::failover::records::UNIT_ENTRIES as u32,
};

fn cold_under<R>(
    store: &Media,
    authority: ServingAuthority,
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
    let mut volume = attach_with(&storage, &arena, disk, authority);
    body(&storage, &mut volume, &control)
}

fn unformatted(
    volume: &mut super::super::volume_fixture::TestVolume<'_, '_>,
    control: &SimControl,
) {
    assert_eq!(
        run(volume, control),
        MetadataOutcome::Unformatted,
        "premise: the bootstrap waits unformatted"
    );
    volume
        .format_from(fixture_format)
        .expect("premise: the format is accepted");
}

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

/// Tenure A writes a checkpoint of [`COUNT`] objects while holding `area`'s facts, and one suffix block sealed under
/// `write` removes object [`REMOVED`]; the shard store's record names both.
pub(crate) fn removal_tenure(
    area: BlockWrite,
    write: BlockWrite,
) -> (Media, crate::storage::store::sim::Shared) {
    removal_tenure_of(COUNT, area, write)
}

fn removal_tenure_of(
    count: u8,
    area: BlockWrite,
    write: BlockWrite,
) -> (Media, crate::storage::store::sim::Shared) {
    let held = facts(area);
    let a = tenure_a_with(count, content);
    drop(held);
    let records = shard_store(a.named, false);
    let entry = (a.entries.iter())
        .find(|entry| entry.key == object_key(REMOVED))
        .expect("premise: the checkpoint holds the removed object");
    let appended = append_suffix_as(&records, (0, write), &[removal_of(entry)], false);
    assert!(
        appended.unreserved.is_none(),
        "premise: the suffix reserves"
    );
    for (lsn, bytes) in &appended.blocks {
        let at = block_unit(*lsn) as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
    }
    (a.media, records)
}

fn warm<R>(
    area: BlockWrite,
    other_encoding: bool,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> R {
    let (seen, kept) = warm_on(area, other_encoding, 1, body);
    assert!(
        kept,
        "no record version between the endpoints clears the checkpoint and the cold fallback's decision over the ended volume is a hold"
    );
    seen
}

fn warm_on<R>(
    area: BlockWrite,
    other_encoding: bool,
    commands: u32,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> (R, bool) {
    warm_ticked(area, other_encoding, (commands, TICK), body)
}

fn warm_ticked<R>(
    area: BlockWrite,
    other_encoding: bool,
    shape: (u32, super::TickConfig),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> (R, bool) {
    let write = match (other_encoding, area) {
        (false, _) => area,
        (true, BlockWrite::Atomic) => BlockWrite::Sealed,
        (true, BlockWrite::Sealed) => BlockWrite::Atomic,
    };
    warm_over(removal_tenure(area, write), area, shape, body)
}

fn warm_over<R>(
    (media, records): (Media, crate::storage::store::sim::Shared),
    area: BlockWrite,
    shape: (u32, super::TickConfig),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> (R, bool) {
    let _facts = facts(area);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
    let (mut named, mut versions, mut drops) = (None, 0, false);
    let result = inline(|| {
        takeover_with(
            shape,
            &records,
            &media,
            (c_host(), &mut card, &stored_c()),
            |storage, volume, control| {
                let record = shard_now(&records);
                versions = records.0.borrow().versions(&key).len();
                at(storage, Some(T0));
                let result = body(storage, volume, control);
                drops = fallback_drops(volume, &record);
                named = Some(record);
                result
            },
        )
    });
    let checkpoint = named.map(|record| record.checkpoint);
    let uncleared = records.0.borrow().versions(&key)[versions..]
        .iter()
        .all(|item| {
            use crate::failover::records::Record;
            Some(
                crate::failover::records::ShardRecord::decode(&item.value)
                    .unwrap()
                    .checkpoint,
            ) == checkpoint
        });
    (
        result,
        named == Some(shard_now(&records)) && uncleared && !drops,
    )
}

fn fallback_drops(
    volume: &Successor<'_, '_>,
    record: &crate::failover::records::ShardRecord,
) -> bool {
    use crate::host::fallback::{Account, Verdict, decide, identity};
    let warm = volume.recovery_report().warm;
    let account = Account {
        outcome: volume.metadata_outcome(),
        cause: warm.cause,
        unread_units: warm.unread_units,
        failed_read: warm.failed_reads.any,
        unread_blocks: warm.suffix_missed,
        authority: volume.authority_state(),
        identity: identity(record, volume.format_id()),
        covered: true,
        cold_root: warm.cold_root,
        spent: false,
    };
    decide(&account) == Verdict::Drop
}

fn slot_read(submitted: Submitted) -> bool {
    submitted.reads
        && submitted.start >= SLOTS_AT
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

const LATE: [Option<Fault>; 2] = [None, Some(Fault::Status(DeviceStatus::Kernel(-5)))];

fn wider_piece<D: Disk>(
    volume: &Tested<'_, '_, D>,
    before: &[Submitted],
    submitted: Submitted,
) -> bool {
    submitted.reads
        && !before.is_empty()
        && volume.metadata.wider.is_some()
        && matches!(volume.metadata.phase, Phase::ProbeA)
}

fn later_write(before: &[Submitted], submitted: Submitted) -> bool {
    !submitted.reads && before.iter().any(|earlier| !earlier.reads)
}

#[test]
fn each_kind_of_bootstrap_command_held_past_the_bound_ends_the_open_held_and_decides_nothing() {
    for area in AREAS {
        let held = facts(area);
        for late in LATE {
            let seen = cold(&media(MEDIA), |storage, volume, control| {
                assert!(
                    matches!(volume.metadata.phase, Phase::Gate { .. })
                        && volume.metadata.commands.iter().all(Option::is_none),
                    "{area:?}: no cell holds a command before the gate passes"
                );
                held_past(storage, volume, control, late, |_, _, submitted| {
                    submitted.reads && submitted.start == 0
                })
            });
            held_as_it_stood(&format!("{area:?} root probe, late {late:?}"), seen);
            let seen = cold(&media(MEDIA), |storage, volume, control| {
                unformatted(volume, control);
                held_past(storage, volume, control, late, |_, _, submitted| {
                    !submitted.reads
                })
            });
            held_as_it_stood(&format!("{area:?} RESET root write, late {late:?}"), seen);
            let laid = ServingAuthority::fixture().laid_out(LAID);
            let seen = cold_under(&media(MEDIA), laid, |storage, volume, control| {
                unformatted(volume, control);
                held_past(storage, volume, control, late, |volume, _, submitted| {
                    let surveys = matches!(volume.metadata.phase, Phase::Survey { .. });
                    submitted.reads && submitted.start == 15 * 4096 && surveys
                })
            });
            held_as_it_stood(&format!("{area:?} survey read, late {late:?}"), seen);
            let seen = cold(&media(MEDIA), |storage, volume, control| {
                volume.authority.store_label = StoreLabel::Nothing;
                volume.guard_first_format();
                let seen = held_past(storage, volume, control, late, |volume, _, submitted| {
                    submitted.reads && matches!(volume.metadata.phase, Phase::Look { .. })
                });
                assert_eq!(control.accepted(Operation::Write), 0, "{area:?}");
                assert!(
                    volume.first_format_held().is_some(),
                    "{area:?}: an unended look"
                );
                seen
            });
            held_as_it_stood(&format!("{area:?} look read, late {late:?}"), seen);
        }
        drop(held);
        let warm_rows: &[WarmRow] = match area {
            BlockWrite::Atomic => &[(false, "slot", slot_read), (false, "suffix", suffix_read)],
            BlockWrite::Sealed => &[
                (false, "slot", slot_read),
                (false, "suffix", suffix_read),
                (true, "slot", slot_read),
            ],
        };
        for &(other_encoding, name, read) in warm_rows {
            let seen = warm(area, other_encoding, |storage, volume, control| {
                assert!(
                    volume.table.reservation_limits().is_some(),
                    "premise: the successor's driver states reservation limits"
                );
                held_past(storage, volume, control, None, |_, _, submitted| {
                    read(submitted)
                })
            });
            if area == BlockWrite::Atomic {
                assert!(
                    seen[0].cold_root,
                    "premise: the atomic warm probe stored an answer"
                );
            }
            held_as_it_stood(
                &format!(
                    "{area:?} warm {name} read, suffix in the other encoding {other_encoding}"
                ),
                seen,
            );
        }
    }
    let held = facts(BlockWrite::Sealed);
    let seen = cold(
        &torn_wide_beside_valid(12_288),
        |storage, volume, control| held_past(storage, volume, control, None, wider_piece),
    );
    held_as_it_stood("a piece of the wider slot A read", seen);
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        held_past(storage, volume, control, None, |volume, _, submitted| {
            submitted.reads
                && submitted.start == CANDIDATES[0]
                && matches!(volume.metadata.phase, Phase::Scan { .. })
        })
    });
    held_as_it_stood("a slot B candidate read", seen);
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        held_past(storage, volume, control, None, |volume, _, submitted| {
            submitted.reads && matches!(volume.metadata.phase, Phase::Again { .. })
        })
    });
    held_as_it_stood("a second read of a block", seen);
    drop(held);
    let seen = warm(BlockWrite::Sealed, true, |storage, volume, control| {
        held_past(
            storage,
            volume,
            control,
            None,
            |volume, before, submitted| {
                submitted.reads
                    && submitted.start < ROOT_BYTES
                    && root_reads(before) == 2
                    && volume.metadata.cold_reads
            },
        )
    });
    held_as_it_stood("a delayed cold-root read behind a refused load", seen);
    let unreadable = Fault::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1)));
    let atomic = BlockWrite::Atomic;
    let reads_of = |units: usize, room: usize| {
        use crate::storage::volume_fixture::{MAINTENANCE_LEN, RECOVERY_ROOM};
        MAINTENANCE_LEN.set((units * IO_UNIT) as u32);
        RECOVERY_ROOM.set(room);
    };
    for (row, earlier_alone, line) in [
        (
            "a read of one slot unit alone behind its failed read",
            0,
            "MetadataOutcome::Bootstrapping",
        ),
        (
            "the confirming read of one slot unit behind its window's reads alone",
            1,
            "MetadataOutcome::Bootstrapping failed_reads=1 failed_read_units=0",
        ),
    ] {
        reads_of(4, 16);
        let (seen, kept) = warm_over(
            removal_tenure_of(48, atomic, atomic),
            atomic,
            (1, TICK),
            |storage, volume, control| {
                let source = volume.metadata.warm_source.as_mut();
                (source.expect("premise: the warm source").0).capturing(Some(u64::MAX));
                let seen = held_past(storage, volume, control, None, |_, before, submitted| {
                    let one = IO_UNIT as u32;
                    let wide = |read: &Submitted| slot_read(*read) && read.len > one;
                    if wide(&submitted) {
                        control.fault(submitted.token, unreadable);
                        return false;
                    }
                    let Some(failed) = before.iter().find(|read| wide(read)) else {
                        return false;
                    };
                    let last = failed.start + u64::from(failed.len - one);
                    if !slot_read(submitted) || submitted.start != last {
                        return false;
                    }
                    assert_eq!(submitted.len, one, "premise: {row}");
                    let again = |read: &&Submitted| read.start == last && read.len == one;
                    let held = before.iter().filter(again).count() == earlier_alone;
                    if !held {
                        control.fault(submitted.token, Fault::CorruptSuccess);
                    }
                    held
                });
                assert_eq!(volume.open_reason().to_string(), line, "{row}");
                seen
            },
        );
        reads_of(0, 1);
        assert!(
            kept,
            "the record keeps its checkpoint, and the fallback's decision is a hold"
        );
        held_as_it_stood(row, seen);
    }
    let seen = warm(BlockWrite::Sealed, true, |storage, volume, control| {
        held_past(
            storage,
            volume,
            control,
            None,
            |volume, before, submitted| {
                submitted.reads
                    && submitted.start == 0
                    && root_reads(before) == 10
                    && volume.metadata.confirming
            },
        )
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
) -> (Ended, u64, usize) {
    let (mut seen, mut held, mut checked, mut stamped) = (0, Vec::new(), 0, false);
    for k in 0..ROUNDS as u64 {
        at(storage, Some(T0 + k * step));
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            volume
                .format_from(fixture_format)
                .expect("premise: the format is accepted");
        } else if !volume.readiness().initializing() {
            return (ended(storage, volume), k * step, checked);
        }
        if !held.is_empty() {
            tick(volume, control);
            if outstanding(volume) > 0
                && volume.readiness().initializing()
                && stamped
                && volume.pick_drained.get()
            {
                checked += 1;
            }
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
        if !held.is_empty() {
            tick(volume, control);
            stamped = volume.pick_drained.get();
        }
    }
    panic!("premise: the open never ended\n{}", control.describe());
}

fn opened_across_bounds(case: &str, (seen, spent, checked): (Ended, u64, usize)) {
    assert_eq!(
        (seen.outcome, seen.closed),
        (MetadataOutcome::Open, false),
        "{case}: {seen:?}"
    );
    assert!(
        spent >= 4 * BOUND,
        "{case}: premise: the open spans bounds, {spent}"
    );
    assert!(
        checked > 0,
        "{case}: premise: a check in a drained tick read a held command at a count of the bound, behind a drained tick that filled its stamp"
    );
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
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            stepped(storage, volume, control, BOUND)
        });
        opened_across_bounds(&format!("{area:?} cold"), seen);
        drop(held);
        let seen = warm(area, false, |storage, volume, control| {
            stepped(storage, volume, control, BOUND)
        });
        opened_across_bounds(&format!("{area:?} warm"), seen);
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
        first_check(volume, control);
        body(storage, volume, control, token)
    })
}

fn settled<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Tested<'_, '_, D>,
    control: &SimControl,
) -> Ended {
    for _ in 0..ROUNDS {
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
    const THIRTY_SECONDS_NS: u64 = 30_000_000_000;
    let seen = probe_held(|storage, volume, control, _token| {
        at(storage, Some(T0 + THIRTY_SECONDS_NS));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(T0 + THIRTY_SECONDS_NS + 1));
        tick(volume, control);
        [at_bound, end(ended(storage, volume))]
    });
    assert_eq!(seen, [LOADING, HELD], "the bound is thirty seconds");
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
        first_check(volume, control);
        at(storage, Some(T0 + BOUND + 1));
        tick(volume, control);
        let expired = ended(storage, volume);
        assert!(mapped(volume, token), "premise: the table keeps the probe");
        control.release(token);
        tick(volume, control);
        assert!(
            !mapped(volume, token) && control.pending() == 0,
            "premise: the owner applied the probe's terminal a step after the expiry"
        );
        ticks(volume, control, 8);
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
fn failed_check_samples_start_no_count_and_the_first_valid_sample_of_a_later_check_starts_it() {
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
                later_write(before, submitted)
            });
            first_check(volume, control);
            at(storage, Some(T0 + BOUND + 1));
            control.release(token);
            settled(storage, volume, control)
        });
        assert_eq!(
            (seen.outcome, seen.closed),
            (MetadataOutcome::Open, false),
            "{area:?}: {seen:?}"
        );
    }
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
fn a_reset_write_staged_again_counts_from_the_first_drained_check_behind_its_own_submit() {
    const RESUBMIT: u64 = T0 + BOUND - 10;
    const CHECK: u64 = T0 + BOUND + 1;
    for area in AREAS {
        let _held = facts(area);
        for resubmit in [Some(RESUBMIT), None] {
            let seen = cold(&media(MEDIA), |storage, volume, control| {
                unformatted(volume, control);
                let first = hold_first(volume, control, |_, _, submitted| !submitted.reads);
                first_check(volume, control);
                at(storage, resubmit);
                control.fault(first, Fault::Status(DeviceStatus::Kernel(-5)));
                control.release(first);
                let _again = hold_first(volume, control, |_, before, submitted| {
                    later_write(before, submitted)
                });
                assert_eq!(
                    volume.report().metadata_failed,
                    1,
                    "premise: the first write failed and the retry is the resubmission"
                );
                waits_a_bound_from(storage, volume, control, CHECK)
            });
            assert_eq!(
                seen,
                [LOADING, LOADING, HELD],
                "{area:?}, the clock reads {resubmit:?} at the resubmit: the retry counts from {CHECK}, the sample of the first drained check behind its own submit, and from no sample of the first attempt"
            );
        }
    }
}

#[test]
fn a_second_wider_piece_counts_from_the_first_drained_check_behind_its_own_submit() {
    const SECOND: u64 = T0 + BOUND - 10;
    const CHECK: u64 = T0 + BOUND + 1;
    let _held = facts(BlockWrite::Sealed);
    let seen = cold(
        &torn_wide_beside_valid(12_288),
        |storage, volume, control| {
            let first = hold_first(volume, control, wider_piece);
            first_check(volume, control);
            let pieces = submissions(control).len();
            at(storage, Some(SECOND));
            control.release(first);
            let _second = hold_first(volume, control, |volume, before, submitted| {
                before.len() >= pieces && wider_piece(volume, before, submitted)
            });
            waits_a_bound_from(storage, volume, control, CHECK)
        },
    );
    assert_eq!(
        seen,
        [LOADING, LOADING, HELD],
        "the second piece counts from {CHECK}, the sample of the first drained check behind its own submit"
    );
}

#[test]
fn a_command_staged_past_the_bound_counts_from_the_first_drained_check_behind_its_accepted_submit()
{
    use super::super::device::{RefusalReason, SubmitRefusal};
    const ACCEPTED: u64 = T0 + 3 * BOUND;
    const CHECK: u64 = ACCEPTED + BOUND + 5;
    let (first, seen) = cold(&media(MEDIA), |storage, volume, control| {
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
        assert!(
            volume.pick_drained.get(),
            "premise: the tick that accepted the submit made an empty, drained pick ahead of it"
        );
        at(storage, Some(CHECK));
        first_check(volume, control);
        (
            end(ended(storage, volume)),
            waits_a_bound_from(storage, volume, control, CHECK),
        )
    });
    assert_eq!(
        first, LOADING,
        "the first drained check behind the submit stands more than a bound past {ACCEPTED}, the platform clock's reading through the accepting tick, and ends nothing: the accepting tick, though drained, filled no stamp"
    );
    assert_eq!(
        seen,
        [LOADING, LOADING, HELD],
        "the command counts from {CHECK}, the sample of that first drained check"
    );
}

#[test]
fn the_tick_that_accepts_a_submit_takes_no_sample_of_the_platforms_clock() {
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        at(storage, Some(T0));
        let accepting = (0..ROUNDS)
            .find_map(|_| {
                let taken = storage.platform.samples_taken();
                tick(volume, control);
                let probe = submissions(control).first().copied()?;
                Some((probe.token, storage.platform.samples_taken() - taken))
            })
            .expect("premise: the root probe is accepted");
        control.hold(accepting.0);
        let taken = storage.platform.samples_taken();
        first_check(volume, control);
        (
            accepting.1,
            storage.platform.samples_taken() - taken,
            outstanding(volume),
        )
    });
    assert_eq!(
        seen,
        (0, 1, 1),
        "the tick that accepts the root probe's submit reads no sample of the platform's clock, and the first drained check behind it reads one, with the probe outstanding"
    );
}

#[test]
fn a_driver_that_states_no_reservation_limits_expires_alike() {
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        assert!(
            volume.table.reservation_limits().is_none(),
            "premise: the simulated driver states no reservation limits"
        );
        held_past(storage, volume, control, None, |_, _, submitted| {
            submitted.reads
        })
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
        first_check(volume, control);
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
fn a_valid_sample_the_readiness_check_took_stands_when_the_steps_own_sample_fails() {
    let stamped = probe_held(|storage, volume, control, _token| {
        let taken = storage.platform.samples_taken();
        storage.platform.ticks(&[Some(T0 + BOUND + 1), None]);
        tick(volume, control);
        (
            end(ended(storage, volume)),
            storage.platform.samples_taken() - taken,
        )
    });
    assert_eq!(
        stamped,
        (HELD, 1),
        "the step checks with the overdue sample the readiness check took"
    );
    const T1: u64 = T0 + 2 * BOUND;
    let unstamped = cold(&media(MEDIA), |storage, volume, control| {
        at(storage, None);
        let _token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        ticks(volume, control, 4);
        storage.platform.ticks(&[Some(T1), None]);
        tick(volume, control);
        at(storage, Some(T1 + BOUND));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(T1 + BOUND + 1));
        tick(volume, control);
        [at_bound, end(ended(storage, volume))]
    });
    assert_eq!(
        unstamped,
        [LOADING, HELD],
        "the count runs from the sample the readiness check took"
    );
    let later = cold(&media(MEDIA), |storage, volume, control| {
        at(storage, None);
        let _token = hold_first(volume, control, |_, _, submitted| submitted.reads);
        ticks(volume, control, 4);
        storage.platform.ticks(&[Some(T1), Some(T1 + BOUND / 2)]);
        tick(volume, control);
        at(storage, Some(T1 + BOUND + 1));
        tick(volume, control);
        end(ended(storage, volume))
    });
    assert_eq!(
        later, HELD,
        "the step stamps with the readiness check's sample, not a later one"
    );
}

#[test]
fn a_sample_below_an_earlier_valid_sample_starts_no_count() {
    const HIGHER: u64 = T0 + BOUND / 2;
    let seen = cold(&media(MEDIA), |storage, volume, control| {
        let first = hold_first(volume, control, |_, _, submitted| submitted.reads);
        at(storage, Some(HIGHER));
        first_check(volume, control);
        at(storage, Some(T0));
        control.release(first);
        let _second = hold_first(volume, control, |_, _, submitted| {
            submitted.reads && submitted.token != first
        });
        assert_eq!(
            outstanding(volume),
            1,
            "premise: the second probe is outstanding"
        );
        ticks(volume, control, 4);
        waits_a_bound_from(storage, volume, control, T0 + BOUND + 1)
    });
    assert_eq!(
        seen,
        [LOADING, LOADING, HELD],
        "the count starts at the first sample at or above {HIGHER}"
    );
}

#[test]
fn a_command_held_while_an_unreadable_report_closes_the_staging_window_still_expires() {
    const START: u64 = 10;
    let arena = gate_arena();
    let storage = plain(2);
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let time = Rc::new(Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    at(&storage, Some(T0));
    let _token = hold_first(&mut volume, &control, |_, _, submitted| {
        submitted.reads && submitted.start == 0
    });
    first_check(&mut volume, &control);
    let period = volume.authority.bounds.report_period();
    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x6 << 1));
    time.set(START + period);
    ticks(&mut volume, &control, 4);
    assert_eq!(
        (
            volume.authority_report().refusal,
            volume.metadata_staging_admitted(),
            volume.readiness(),
            outstanding(&volume)
        ),
        (
            Some(AuthorityRefusal::ReportMalformed),
            false,
            State::Loading,
            1
        ),
        "premise: an unreadable Report closed the staging window while the probe is outstanding"
    );
    at(&storage, Some(T0 + BOUND));
    ticks(&mut volume, &control, 4);
    let at_bound = end(ended(&storage, &volume));
    at(&storage, Some(T0 + BOUND + 1));
    tick(&mut volume, &control);
    assert_eq!([at_bound, end(ended(&storage, &volume))], [LOADING, HELD]);
}

/// `Stalled` records a bootstrap whose owner stalls for longer than `BOUND` between a root probe's accepted submit and the pick that rings its doorbell.
#[derive(Debug)]
struct Stalled {
    ring_tick_applied: u64,
    ring_tick_drained: bool,
    unrung_at_the_rings_sample: Option<bool>,
    unrung_after_the_ring: bool,
    end_after_the_ring: (MetadataOutcome, State, bool),
    refusal_after_the_ring: Option<AuthorityRefusal>,
    staging_admitted_after_the_ring: bool,
    probe_mapped_after_the_ring: bool,
    end_at_the_bound_and_past_it: [(MetadataOutcome, State, bool); 2],
    end_after_a_format: Ended,
}

fn stalled_ahead_of_the_ring(room_before_the_stall: bool, completes: bool) -> Stalled {
    stalled_under(u64::MAX, room_before_the_stall, completes)
}

fn stalled_under(window: u64, room_before_the_stall: bool, completes: bool) -> Stalled {
    use super::gate_fixture::{ZeroClock, bounds_with, limits, own};
    const START: u64 = 10;
    const RING: u64 = T0 + BOUND + 1;
    let arena = gate_arena();
    let storage = plain(2);
    let bounds = bounds_with(limits(), window, 0);
    let session = crate::storage::next_session();
    let machine = crate::failover::serving::Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(ZeroClock), session);
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    registry.borrow_mut().unrung = true;
    let time = Rc::new(Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    at(&storage, Some(T0));
    let probe = (0..ROUNDS)
        .find_map(|_| {
            let probe = (submissions(&control).into_iter())
                .find(|submitted| submitted.reads && submitted.start == 0);
            if probe.is_none() {
                tick(&mut volume, &control);
            }
            probe
        })
        .expect("premise: the root probe is accepted")
        .token;
    let unrung = || control.unrung().contains(&probe);
    assert!(
        unrung() && outstanding(&volume) == 1,
        "premise: the probe is outstanding and no pick ran behind its submit"
    );
    if !room_before_the_stall {
        let mut no_room = Vec::with_capacity(1);
        let _ = volume.poll_storage(0, &mut no_room);
        assert!(
            unrung() && !volume.pick_drained.get(),
            "premise: the tick with no room made no pick, so the probe stays unrung"
        );
    }
    at(&storage, Some(RING));
    time.set(START + BOUND / 1_000 + 1);
    let done = volume.report().metadata_done;
    let at_the_sample = Rc::new(Cell::new(None));
    let (device, seen_at_the_sample) = (control.clone(), Rc::clone(&at_the_sample));
    IN_SAMPLE.with(|slot| {
        slot.set(Some(Box::new(move || {
            seen_at_the_sample.set(Some(device.unrung().contains(&probe)));
        })))
    });
    tick(&mut volume, &control);
    let unrung_at_the_rings_sample = at_the_sample.get();
    let ring_tick_applied = volume.report().metadata_done - done;
    let ring_tick_drained = volume.pick_drained.get();
    let unrung_after_the_ring = unrung();
    let end_after_the_ring = end(ended(&storage, &volume));
    let refusal_after_the_ring = volume.authority.refusal;
    let staging_admitted_after_the_ring = volume.metadata_staging_admitted();
    let probe_mapped_after_the_ring = mapped(&volume, probe);
    if !completes {
        control.hold(probe);
    }
    at(&storage, Some(RING + BOUND));
    ticks(&mut volume, &control, 4);
    let at_bound = end(ended(&storage, &volume));
    at(&storage, Some(RING + BOUND + 1));
    tick(&mut volume, &control);
    let end_at_the_bound_and_past_it = [at_bound, end(ended(&storage, &volume))];
    if settled(&storage, &mut volume, &control).outcome == MetadataOutcome::Unformatted {
        volume
            .format_from(fixture_format)
            .expect("premise: the format is accepted");
    }
    let end_after_a_format = settled(&storage, &mut volume, &control);
    Stalled {
        ring_tick_applied,
        ring_tick_drained,
        unrung_at_the_rings_sample,
        unrung_after_the_ring,
        end_after_the_ring,
        refusal_after_the_ring,
        staging_admitted_after_the_ring,
        probe_mapped_after_the_ring,
        end_at_the_bound_and_past_it,
        end_after_a_format,
    }
}

fn rang_behind_the_stall(case: &str, seen: &Stalled) {
    rang_under(case, seen, true);
}

fn rang_under(case: &str, seen: &Stalled, window_stands: bool) {
    assert_eq!(
        (
            seen.ring_tick_applied,
            seen.ring_tick_drained,
            seen.unrung_at_the_rings_sample,
            seen.unrung_after_the_ring
        ),
        (0, true, Some(false), false),
        "{case}: premise: the stall's first tick made an empty, drained pick, which rang the probe's doorbell, and read its one clock sample, the stamp's, behind that ring: {seen:?}"
    );
    assert_eq!(
        (
            seen.end_after_the_ring,
            seen.refusal_after_the_ring,
            seen.staging_admitted_after_the_ring,
            seen.probe_mapped_after_the_ring
        ),
        (LOADING, None, window_stands, true),
        "{case}: behind the ring the bootstrap loads with the probe outstanding, and the authority admits staging only while its window stands ({window_stands}): {seen:?}"
    );
}

#[test]
fn an_owner_stall_past_the_bound_ahead_of_the_doorbells_ring_spends_none_of_the_bound_and_the_bootstrap_opens()
 {
    let seen = stalled_ahead_of_the_ring(true, true);
    rang_behind_the_stall("stall", &seen);
    assert_eq!(
        (
            seen.end_after_a_format.outcome,
            seen.end_after_a_format.closed
        ),
        (MetadataOutcome::Open, false),
        "the probe the ring sent completes and the bootstrap goes on to open: {seen:?}"
    );
}

#[test]
fn an_owner_stall_under_a_serving_window_that_ends_spends_none_of_the_bound_and_the_bootstrap_opens_once_staging_is_admitted_again()
 {
    const WINDOW: u64 = 10_000;
    const {
        assert!(
            WINDOW < BOUND / 1_000,
            "the stall, one bound of the serving clock's microseconds, outlasts the window"
        )
    };
    let seen = stalled_under(WINDOW, true, true);
    rang_under("stall past the window's end", &seen, false);
    assert_eq!(
        (
            seen.end_after_a_format.outcome,
            seen.end_after_a_format.closed
        ),
        (MetadataOutcome::Open, false),
        "the deadline holds nothing for the stall, and the bootstrap goes on to open once the authority admits staging again: {seen:?}"
    );
    let held = stalled_under(WINDOW, true, false);
    rang_under("stall past the window's end, no completion", &held, false);
    assert_eq!(
        held.end_at_the_bound_and_past_it,
        [LOADING, HELD],
        "the ring's tick filled the probe's stamp though its window admitted no staging: the count runs from that check, loads at the bound and ends held one nanosecond past it: {held:?}"
    );
}

#[test]
fn a_last_reset_write_taken_behind_a_stall_past_the_windows_end_opens_the_volume_with_its_window_closed_until_a_renewal()
 {
    use super::gate_fixture::{ZeroClock, bounds_with, limits, own};
    use crate::failover::serving::{self, Denial, Operation};
    const START: u64 = 10;
    const WINDOW: u64 = 10_000;
    const {
        assert!(
            WINDOW < BOUND / 1_000,
            "the stall, one bound of the serving clock's microseconds, outlasts the window"
        )
    };
    let arena = gate_arena();
    let storage = plain(2);
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let machine = crate::failover::serving::Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(ZeroClock), session);
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    at(&storage, Some(T0));
    assert_eq!(
        settled(&storage, &mut volume, &control).outcome,
        MetadataOutcome::Unformatted,
        "premise: the bootstrap waits unformatted"
    );
    volume
        .format_from(fixture_format)
        .expect("premise: the format is accepted");
    let last = hold_first(&mut volume, &control, |_, before, submitted| {
        later_write(before, submitted)
    });
    first_check(&mut volume, &control);
    assert!(
        volume.metadata_staging_admitted(),
        "premise: the window stands at the check that stamps the last RESET write"
    );
    at(&storage, Some(T0 + BOUND + 1));
    let (device, clock) = (control.clone(), Rc::clone(&time));
    IN_SAMPLE.with(|slot| {
        slot.set(Some(Box::new(move || {
            clock.set(START + BOUND / 1_000 + 1);
            device.release(last);
            device.tick(64);
        })))
    });
    let picked = decisive(&mut volume, 16);
    assert_eq!(
        (
            picked.picks,
            picked.eligible,
            volume.holds_terminals(),
            end(ended(&storage, &volume))
        ),
        (2, true, true, LOADING),
        "premise: the stall falls between the tick's empty, drained pick and its overdue reading, and the pick behind the reading takes the last RESET write's terminal: {picked:?}"
    );
    let reports = registry.borrow().reports();
    let token = volume.serving_token();
    let asked = || registry.borrow().reports() - reports;
    let admits = |volume: &Successor<'_, '_>| {
        [Operation::Get, Operation::Read, Operation::Fill]
            .map(|operation| volume.admit_authority(operation, token).map(|_| ()))
    };
    tick(&mut volume, &control);
    assert_eq!(
        (
            volume.metadata_outcome(),
            storage.is_closed(),
            volume.is_lost(),
            volume.metadata_staging_admitted()
        ),
        (MetadataOutcome::Open, false, false, false),
        "the next tick applies the write's terminal and the volume opens, while the window that ended across the stall admits no staging"
    );
    let live = volume.begin_replay(storage.feed_contract(), 0);
    assert!(
        live == Ok(State::Live) && volume.authority.machine.state() == serving::State::Serving,
        "premise: replay brings the open volume live and its tenure serving, so an admission reaches the window's check: {live:?}"
    );
    let expired = [Err(Denial::WindowExpired); 3];
    assert_eq!(
        (asked(), admits(&volume)),
        (1, expired),
        "WINDOW-IS-AVAILABILITY: the tick that finds the window closed asks its renewal, one Report, and the live volume refuses a GET, a read and a fill for its expired window"
    );
    let renewed = (0..ROUNDS).any(|_| {
        let closed = admits(&volume);
        tick(&mut volume, &control);
        assert_eq!(
            closed, expired,
            "WINDOW-IS-AVAILABILITY: nothing is served between the open and the renewal"
        );
        volume.metadata_staging_admitted()
    });
    assert!(
        renewed
            && asked() == 1
            && volume.metadata_outcome() == MetadataOutcome::Open
            && !storage.is_closed(),
        "the Report asked in the closed window renews it, and the open volume admits staging again"
    );
    assert_eq!(
        admits(&volume),
        [Ok(()); 3],
        "behind the renewal the live volume admits a GET, a read and a fill"
    );
}

#[test]
fn a_tick_with_no_room_for_its_poll_between_the_submit_and_the_stall_starts_no_count() {
    let seen = stalled_ahead_of_the_ring(false, true);
    rang_behind_the_stall("no room, then the stall", &seen);
    assert_eq!(
        (
            seen.end_after_a_format.outcome,
            seen.end_after_a_format.closed
        ),
        (MetadataOutcome::Open, false),
        "the tick that made no pick filled no stamp, so the bootstrap goes on to open: {seen:?}"
    );
}

#[test]
fn a_probe_the_device_never_completes_behind_a_stall_ends_held_one_bound_past_the_rings_check() {
    let seen = stalled_ahead_of_the_ring(true, false);
    rang_behind_the_stall("stall, no completion", &seen);
    assert_eq!(
        seen.end_at_the_bound_and_past_it,
        [LOADING, HELD],
        "the count runs from the ring's check: equal to the bound it loads, one nanosecond past it the open ends held"
    );
}

/// The owner's turn polls the driver twice: its terminals call ahead of the received packets and its tick behind them.
/// The terminals call's poll rings the root probe's doorbell and takes no completion, and the owner then stands still for longer than `BOUND` ahead of the turn's tick.
/// The tick's pick is the first empty, drained pick of a tick behind the submit, so the probe's stamp is the tick's sample: the tick reads the open loading, and the open ends held one bound past that sample.
#[test]
fn a_stall_between_the_terminals_call_that_rang_the_doorbell_and_the_turns_tick_spends_none_of_the_bound()
 {
    use super::gate_fixture::{ZeroClock, bounds_with, limits, own};
    const START: u64 = 10;
    const TICK_AT: u64 = T0 + BOUND + 1;
    let arena = gate_arena();
    let storage = plain(2);
    let bounds = bounds_with(limits(), u64::MAX, 0);
    let session = crate::storage::next_session();
    let machine = crate::failover::serving::Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(ZeroClock), session);
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    registry.borrow_mut().unrung = true;
    let time = Rc::new(Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    at(&storage, Some(T0));
    let probe = (0..ROUNDS)
        .find_map(|_| {
            let probe = (submissions(&control).into_iter())
                .find(|submitted| submitted.reads && submitted.start == 0);
            if probe.is_none() {
                tick(&mut volume, &control);
            }
            probe
        })
        .expect("premise: the root probe is accepted")
        .token;
    let unrung = || control.unrung().contains(&probe);
    assert!(
        unrung() && outstanding(&volume) == 1,
        "premise: the probe is outstanding and no pick ran behind its submit"
    );
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    assert!(
        !unrung() && mapped(&volume, probe) && out.is_empty(),
        "premise: the terminals call's poll rang the probe's doorbell and took no completion"
    );
    control.hold(probe);
    at(&storage, Some(TICK_AT));
    time.set(START + BOUND / 1_000 + 1);
    let _ = volume.poll_storage_prepared(0, &mut out);
    assert!(
        volume.pick_drained.get() && out.is_empty(),
        "premise: the tick's own pick is empty and drained"
    );
    let at_the_tick = end(ended(&storage, &volume));
    at(&storage, Some(TICK_AT + BOUND));
    ticks(&mut volume, &control, 4);
    let at_bound = end(ended(&storage, &volume));
    at(&storage, Some(TICK_AT + BOUND + 1));
    tick(&mut volume, &control);
    assert_eq!(
        [at_the_tick, at_bound, end(ended(&storage, &volume))],
        [LOADING, LOADING, HELD],
        "the count runs from the tick behind the stall: that tick and the one a bound later read the open loading, and one nanosecond past that bound the open ends held"
    );
}

fn older_read_in_the_later_cell(
    storage: &Storage<TestPlatform>,
    volume: &mut Successor<'_, '_>,
    control: &SimControl,
) -> [CommandToken; 2] {
    let first = hold_first(volume, control, |_, _, submitted| {
        slot_read(submitted) || suffix_read(submitted)
    });
    let older = hold_first(volume, control, |_, _, submitted| {
        submitted.token != first && (slot_read(submitted) || suffix_read(submitted))
    });
    first_check(volume, control);
    let cell_of = |volume: &Successor<'_, '_>, token: CommandToken| {
        (volume.tokens.iter().flatten())
            .find(|mapped| mapped.token == token)
            .map(|mapped| mapped.owner)
    };
    let older_cell = cell_of(volume, older);
    at(storage, None);
    control.release(first);
    let younger = hold_first(volume, control, |_, _, submitted| {
        submitted.token != first
            && submitted.token != older
            && (slot_read(submitted) || suffix_read(submitted))
    });
    let (Some(Owner::Metadata(older_cell)), Some(Owner::Metadata(younger_cell))) =
        (older_cell, cell_of(volume, younger))
    else {
        panic!("premise: both reads hold metadata cells");
    };
    assert!(
        outstanding(volume) == 2 && younger_cell < older_cell,
        "premise: two reads are outstanding, the older in the later cell, and every check since the younger's submit read a failed sample"
    );
    [older, younger]
}

#[test]
fn an_older_command_in_a_later_cell_expires_at_its_own_stamp_beside_a_younger_one() {
    const YOUNGER: u64 = T0 + BOUND / 2;
    let seen = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        older_read_in_the_later_cell(storage, volume, control);
        at(storage, Some(YOUNGER));
        ticks(volume, control, 4);
        at(storage, Some(T0 + BOUND));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(T0 + BOUND + 1));
        tick(volume, control);
        [at_bound, end(ended(storage, volume))]
    });
    assert_eq!(
        seen,
        ([LOADING, HELD], true),
        "the older read expires while the younger is inside its bound"
    );
}

#[test]
fn an_overdue_command_in_a_later_cell_ends_the_open_held_in_the_tick_that_finds_an_earlier_cell_without_a_stamp()
 {
    let seen = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        older_read_in_the_later_cell(storage, volume, control);
        at(storage, Some(T0 + BOUND + 1));
        let picked = decisive(volume, 16);
        (
            (
                picked.picks,
                picked.delivered,
                picked.stale,
                picked.eligible,
                picked.behind,
            ),
            end(ended(storage, volume)),
        )
    });
    assert_eq!(
        seen,
        (((2, 0, 0, true, Some((0, true))), HELD), true),
        "one drained tick reads the younger read, in the earlier cell, without a stamp and the older read past its bound: the overdue read comes first, so the tick makes its second pick, which returns nothing and reads the driver's word true, and ends the open held"
    );
}

#[test]
fn a_deferred_hold_fills_no_stamp_and_the_younger_command_counts_from_the_next_drained_check_that_reads_none_overdue()
 {
    const OVERDUE: u64 = T0 + BOUND + 1;
    const LATER: u64 = OVERDUE + BOUND / 2;
    let seen = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        let [older, younger] = older_read_in_the_later_cell(storage, volume, control);
        at(storage, Some(OVERDUE));
        IN_SAMPLE.with(|slot| slot.set(Some(Box::new(|| spend_picks(1)))));
        let deferring = decisive(volume, 16);
        spend_picks(0);
        let deferred = (
            (deferring.picks, deferring.eligible),
            end(ended(storage, volume)),
        );
        control.release(older);
        control.tick(64);
        let applied = applied_tick(volume, 16);
        assert!(
            applied == (1, false) && !mapped(volume, older) && mapped(volume, younger),
            "premise: the next tick's pick delivers the older read, which applies, and the younger read is still held: {applied:?}"
        );
        at(storage, Some(LATER));
        let drained = (0..ROUNDS).any(|_| {
            tick(volume, control);
            volume.pick_drained.get()
        });
        assert!(
            drained && mapped(volume, younger),
            "premise: a tick behind the older read's end made an empty, drained pick with the younger read outstanding"
        );
        at(storage, Some(OVERDUE + BOUND + 1));
        tick(volume, control);
        let past_the_deferring_check = end(ended(storage, volume));
        at(storage, Some(LATER + BOUND));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(LATER + BOUND + 1));
        tick(volume, control);
        (
            deferred,
            [
                past_the_deferring_check,
                at_bound,
                end(ended(storage, volume)),
            ],
        )
    });
    assert_eq!(
        seen.0.0,
        ((2, true), LOADING),
        "premise: the tick that reads the older read overdue makes its second pick, whose driver states nothing, and defers the hold"
    );
    assert_eq!(
        seen.0.1,
        [LOADING, LOADING, HELD],
        "the deferring check filled no stamp: one bound past it the younger read loads, and it counts from {LATER}, the sample of the first drained check that read no command overdue"
    );
    assert!(seen.1, "the record keeps its checkpoint named");
}

#[test]
fn a_loss_latched_behind_the_expirys_check_ends_lost_with_the_outcome_bootstrapping() {
    let seen = probe_held(|storage, volume, control, _token| {
        let fired = Rc::new(Cell::new(false));
        let (gone, hook) = (control.clone(), Rc::clone(&fired));
        at(storage, Some(T0 + BOUND + 1));
        IN_SAMPLE.with(|slot| {
            slot.set(Some(Box::new(move || {
                gone.set_gone();
                hook.set(true);
            })))
        });
        tick(volume, control);
        (end(ended(storage, volume)), volume.lost, fired.get())
    });
    assert_eq!(
        seen,
        (HELD, true, true),
        "the pick behind the overdue sample records the loss the sample's hook latched, and the bootstrap ends lost in the same tick"
    );
}

/// `Reread` records the tick whose deadline reading finds a stamped probe overdue, with an act between that tick's pick and the reading.
#[derive(Debug)]
struct Reread {
    act_ran: bool,
    picks: Vec<super::gate_fixture::PickEvent>,
    end_after_the_tick: (MetadataOutcome, State, bool),
    lost_after_the_tick: bool,
    pending_after_the_tick: u32,
    stale_in_the_tick: u64,
    applied_by_the_next_tick: u64,
    end_after_the_next_tick: (MetadataOutcome, State, bool),
    settled: (MetadataOutcome, State, bool),
}

fn overdue_at_the_reading(
    between: impl FnOnce(&SimControl, &super::gate_fixture::Control, CommandToken) + 'static,
) -> Reread {
    let ((act_ran, picks, stale_in_the_tick), behind) =
        at_the_overdue_reading(between, |storage, volume, control| {
            let end_after_the_tick = end(ended(storage, volume));
            let lost_after_the_tick = volume.lost;
            let pending_after_the_tick = volume.table.report().pending;
            let done = volume.report().metadata_done;
            tick(volume, control);
            let applied_by_the_next_tick = volume.report().metadata_done - done;
            let end_after_the_next_tick = end(ended(storage, volume));
            let settled = end(settled(storage, volume, control));
            (
                (
                    end_after_the_tick,
                    lost_after_the_tick,
                    pending_after_the_tick,
                ),
                (applied_by_the_next_tick, end_after_the_next_tick, settled),
            )
        });
    let (
        (end_after_the_tick, lost_after_the_tick, pending_after_the_tick),
        (applied_by_the_next_tick, end_after_the_next_tick, settled),
    ) = behind;
    Reread {
        act_ran,
        picks,
        end_after_the_tick,
        lost_after_the_tick,
        pending_after_the_tick,
        stale_in_the_tick,
        applied_by_the_next_tick,
        end_after_the_next_tick,
        settled,
    }
}

fn at_the_overdue_reading<R>(
    between: impl FnOnce(&SimControl, &super::gate_fixture::Control, CommandToken) + 'static,
    behind: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> ((bool, Vec<super::gate_fixture::PickEvent>, u64), R) {
    use super::gate_fixture::traced;
    let arena = gate_arena();
    let storage = plain(2);
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    at(&storage, Some(T0));
    let probe = hold_first(&mut volume, &control, |_, _, submitted| {
        submitted.reads && submitted.start == 0
    });
    first_check(&mut volume, &control);
    at(&storage, Some(T0 + BOUND + 1));
    let ran = Rc::new(Cell::new(false));
    let (act_ran, device, table) = (Rc::clone(&ran), control.clone(), Rc::clone(&registry));
    IN_SAMPLE.with(|slot| {
        slot.set(Some(Box::new(move || {
            between(&device, &table, probe);
            act_ran.set(true);
        })))
    });
    let stale = volume.report().stale;
    let ((), picks) = traced(|| tick(&mut volume, &control));
    spend_picks(0);
    let stale_in_the_tick = volume.report().stale - stale;
    let seen = behind(&storage, &mut volume, &control);
    ((ran.get(), picks, stale_in_the_tick), seen)
}

fn behind_the_reading(events: &[super::gate_fixture::PickEvent]) -> Option<(usize, usize, bool)> {
    use super::gate_fixture::PickEvent;
    match *events {
        [
            PickEvent::Pick { limit, raw: 0 },
            PickEvent::Drained(true),
            PickEvent::Pick { limit: behind, raw },
            PickEvent::Drained(word),
        ] if limit > 0 && behind > 0 => Some((limit, raw, word)),
        _ => None,
    }
}

fn second_pick(seen: &Reread) -> (usize, bool) {
    assert!(
        seen.act_ran,
        "premise: the act ran inside the tick's deadline reading: {seen:?}"
    );
    let Some((_, raw, word)) = behind_the_reading(&seen.picks) else {
        panic!(
            "the tick makes an empty, drained pick ahead of its reading and one more pick behind the overdue reading: {seen:?}"
        )
    };
    (raw, word)
}

#[test]
fn a_completion_ready_between_the_ticks_pick_and_its_overdue_reading_applies_and_the_bootstrap_goes_on()
 {
    let seen = overdue_at_the_reading(|device, _, probe| {
        device.release(probe);
        device.tick(64);
        assert_eq!(
            device.deliverable(),
            1,
            "premise: the probe's completion is with the driver behind the tick's pick"
        );
    });
    assert_eq!(
        second_pick(&seen).0,
        1,
        "the pick behind the overdue reading takes the probe's completion: {seen:?}"
    );
    assert_eq!(
        (seen.end_after_the_tick, seen.lost_after_the_tick),
        (LOADING, false),
        "a completion that pick took defers the hold: {seen:?}"
    );
    assert_eq!(
        (
            seen.applied_by_the_next_tick,
            seen.end_after_the_next_tick,
            seen.settled
        ),
        (1, LOADING, WAITING),
        "the next tick applies the probe's terminal and the bootstrap goes on: {seen:?}"
    );
}

#[test]
fn a_terminal_the_pick_behind_the_overdue_reading_took_waits_out_a_tick_with_no_output_room_and_the_owners_terminals_call_applies_it()
 {
    let ((act_ran, picks, _), seen) = at_the_overdue_reading(
        |device, _, probe| {
            device.release(probe);
            device.tick(64);
        },
        |storage, volume, control| {
            use super::gate_fixture::{PickEvent, traced};
            let done = volume.report().metadata_done;
            let taken = storage.platform.samples_taken();
            let (_, without_room) = traced(|| volume.poll_storage(0, &mut Vec::with_capacity(1)));
            let no_room = (
                volume.report().metadata_done - done,
                volume.holds_terminals(),
                storage.platform.samples_taken() - taken,
                without_room.len(),
                end(ended(storage, volume)),
            );
            let (_, with_room) = traced(|| volume.poll_terminals(0, &Vec::with_capacity(16)));
            let picked = matches!(
                with_room[..],
                [PickEvent::Pick { raw: 0, .. }, PickEvent::Drained(_)]
            );
            let terminals_call = (
                volume.report().metadata_done - done,
                volume.holds_terminals(),
                storage.platform.samples_taken() - taken,
                picked,
                end(ended(storage, volume)),
            );
            (
                no_room,
                terminals_call,
                end(settled(storage, volume, control)),
            )
        },
    );
    assert!(
        act_ran && behind_the_reading(&picks).is_some_and(|(_, raw, _)| raw == 1),
        "premise: the pick behind the overdue reading took the probe's completion: {picks:?}"
    );
    assert_eq!(
        seen.0,
        (0, true, 0, 0, LOADING),
        "a tick with no room in its output makes no pick, applies nothing, reads no sample of the platform's clock and leaves the terminal waiting"
    );
    assert_eq!(
        seen.1,
        (1, false, 0, true, LOADING),
        "the owner's terminals call, with room in its output, makes its own pick, applies the waiting terminal and reads no bound"
    );
    assert_eq!(seen.2, WAITING, "the bootstrap goes on behind it");
}

#[test]
fn a_command_with_no_completion_behind_the_overdue_reading_ends_held_in_that_tick() {
    let seen = overdue_at_the_reading(|_, _, _| {});
    assert_eq!(
        second_pick(&seen),
        (0, true),
        "the pick behind the overdue reading is empty and drained: {seen:?}"
    );
    assert_eq!(
        (
            seen.end_after_the_tick,
            seen.lost_after_the_tick,
            seen.pending_after_the_tick
        ),
        (HELD, false, 1),
        "the same tick ends the open held with the command in the table's custody: {seen:?}"
    );
    assert_eq!(seen.settled, HELD, "{seen:?}");
}

#[test]
fn a_pick_behind_the_overdue_reading_that_proves_nothing_defers_the_hold_to_the_next_drained_tick()
{
    let seen = overdue_at_the_reading(|_, _, _| spend_picks(1));
    assert_eq!(
        second_pick(&seen),
        (0, false),
        "premise: the pick behind the overdue reading moved nothing and its driver's word read false: {seen:?}"
    );
    assert_eq!(
        (seen.end_after_the_tick, seen.lost_after_the_tick),
        (LOADING, false),
        "a driver that states nothing behind the reading defers the hold: {seen:?}"
    );
    assert_eq!(
        (seen.applied_by_the_next_tick, seen.end_after_the_next_tick),
        (0, HELD),
        "the next tick, whose two picks are empty and drained, ends the open held: {seen:?}"
    );
    let no_room = probe_held(|storage, volume, control, _token| {
        at(storage, Some(T0 + BOUND + 1));
        volume.scratch = Vec::new();
        let stepped = volume.metadata_step(1);
        let deferred = (stepped, end(ended(storage, volume)), volume.scratch.len());
        volume.scratch = Vec::with_capacity(16);
        tick(volume, control);
        (deferred, end(ended(storage, volume)))
    });
    assert_eq!(
        no_room,
        ((0, LOADING, 0), HELD),
        "a pick behind the overdue reading with no room for a terminal defers the hold, and the next drained tick ends the open held"
    );
}

#[test]
fn a_loss_the_pick_behind_the_overdue_reading_reads_ends_the_bootstrap_lost() {
    let seen = overdue_at_the_reading(|device, table, _| {
        table.borrow_mut().gone_at_pick = Some((device.clone(), true));
    });
    assert_eq!(
        second_pick(&seen),
        (0, false),
        "premise: the pick behind the overdue reading took the latched loss and returned at its failure: {seen:?}"
    );
    assert_eq!(
        (
            seen.end_after_the_tick.0,
            seen.end_after_the_tick.2,
            seen.lost_after_the_tick
        ),
        (MetadataOutcome::Bootstrapping, true, true),
        "the loss ends the bootstrap lost with the outcome it had: {seen:?}"
    );
}

#[test]
fn a_loss_behind_the_overdue_reading_of_an_atomic_scan_leaves_slot_b_unreadable() {
    let [held, lost] = [false, true].map(|loss| {
        let (storage, arena) = (plain(2), arena());
        let (disk, control) = over(&media(MEDIA));
        at(&storage, Some(T0));
        let authority = ServingAuthority::fixture().labeled(Labeled::Unlabeled);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let _held = hold_first(&mut volume, &control, |volume, _, submitted| {
            submitted.reads && matches!(volume.metadata.phase, Phase::Scan { .. })
        });
        assert_eq!(
            volume.metadata.area.block_write(),
            BlockWrite::Atomic,
            "premise: the held read stands in the scan of an area admitted atomic"
        );
        first_check(&mut volume, &control);
        at(&storage, Some(T0 + BOUND + 1));
        let fired = Rc::new(Cell::new(false));
        let (gone, hook) = (control.clone(), Rc::clone(&fired));
        IN_SAMPLE.with(|slot| {
            slot.set(Some(Box::new(move || {
                if loss {
                    gone.set_gone();
                }
                hook.set(true);
            })))
        });
        tick(&mut volume, &control);
        (end(ended(&storage, &volume)), volume.lost, fired.get())
    });
    assert_eq!(
        held,
        (HELD, false, true),
        "premise: with no loss the pick behind the overdue reading has room, returns nothing and reads the device drained, so the same tick ends the open held"
    );
    assert_eq!(
        lost,
        (
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                State::Withheld,
                true
            ),
            true,
            true
        ),
        "the loss stops the scan with its read position unverified; a hold taken first would write back `Bootstrapping`"
    );
}

#[test]
fn a_loss_latched_behind_a_pick_that_filled_scratch_is_read_ahead_of_the_waiting_terminal() {
    for terminals_call in [false, true] {
        let seen = cold(&media(MEDIA), |storage, volume, control| {
            unformatted(volume, control);
            let last = hold_first(volume, control, |_, before, submitted| {
                later_write(before, submitted)
            });
            first_check(volume, control);
            volume.tick.terminal_burst = 1;
            volume.scratch = Vec::with_capacity(1);
            at(storage, Some(T0 + BOUND + 1));
            let device = control.clone();
            IN_SAMPLE.with(|slot| {
                slot.set(Some(Box::new(move || {
                    device.release(last);
                    device.tick(64);
                })))
            });
            let mut out = Vec::with_capacity(16);
            let _ = volume.poll_storage(0, &mut out);
            let parked = (
                volume.scratch.len(),
                volume.scratch.capacity(),
                end(ended(storage, volume)),
            );
            control.set_gone();
            if terminals_call {
                volume.poll_terminals(0, &out);
            } else {
                let _ = volume.poll_storage(0, &mut out);
            }
            (parked, volume.lost, end(ended(storage, volume)))
        });
        assert_eq!(
            seen.0,
            (1, 1, LOADING),
            "terminals call {terminals_call}: premise: the pick behind the overdue reading took the last RESET write's terminal and left scratch with no spare slot"
        );
        assert_eq!(
            (seen.1, seen.2),
            (
                true,
                (MetadataOutcome::Bootstrapping, State::Withheld, true)
            ),
            "terminals call {terminals_call}: the next call reads the loss latched behind that pick ahead of the waiting terminal, so the write's terminal opens no lost volume"
        );
    }
}

#[test]
fn a_stale_entry_alone_in_the_pick_behind_the_overdue_reading_defers_the_hold() {
    let seen = overdue_at_the_reading(|device, _, _| {
        device.inject(
            crate::storage::device::Completion {
                token: CommandToken::from_raw(u64::MAX - 1),
                status: DeviceStatus::Kernel(0),
            },
            super::super::device::sim::Injection::Foreign,
        );
    });
    assert_eq!(
        (second_pick(&seen), seen.stale_in_the_tick),
        ((1, true), 1),
        "premise: the pick behind the overdue reading took one stale entry alone and its driver's word read true: {seen:?}"
    );
    assert_eq!(
        (seen.end_after_the_tick, seen.lost_after_the_tick),
        (LOADING, false),
        "a stale entry alone defers the hold: {seen:?}"
    );
    assert_eq!(
        (seen.applied_by_the_next_tick, seen.end_after_the_next_tick),
        (0, HELD),
        "the next tick, whose two picks are empty and drained, ends the open held: {seen:?}"
    );
}

/// `Acting` lets the test simulate a stall between the readiness sample and the step that reuses it.
struct Acting {
    now: Rc<Cell<u64>>,
    act: Armed,
}

type Armed = Rc<Cell<Option<Box<dyn FnOnce()>>>>;

impl super::authority::ServingClock for Acting {
    fn now_us(&self) -> Option<u64> {
        if let Some(act) = self.act.take() {
            act();
        }
        Some(self.now.get())
    }
}

#[test]
fn a_stall_between_the_readiness_checks_sample_and_the_step_is_judged_by_the_pick_behind_it() {
    use super::gate_fixture::traced;
    const START: u64 = 10;
    for completes in [true, false] {
        let arena = gate_arena();
        let storage = plain(2);
        let (mut volume, control, registry) =
            attach_reserving(&storage, &arena, ServingAuthority::fixture());
        let time = Rc::new(Cell::new(START));
        let act: Armed = Rc::new(Cell::new(None));
        volume.set_serving_clock(Box::new(Acting {
            now: Rc::clone(&time),
            act: Rc::clone(&act),
        }));
        at(&storage, Some(T0));
        let probe = hold_first(&mut volume, &control, |_, _, submitted| {
            submitted.reads && submitted.start == 0
        });
        first_check(&mut volume, &control);
        registry.borrow_mut().budget = Some(0);
        time.set(START + volume.authority.bounds.report_period());
        at(&storage, Some(T0 + BOUND + 1));
        let stalled = Rc::new(Cell::new(false));
        let (armed, device, ran) = (Rc::clone(&act), control.clone(), Rc::clone(&stalled));
        IN_SAMPLE.with(|slot| {
            slot.set(Some(Box::new(move || {
                armed.set(Some(Box::new(move || {
                    if completes {
                        device.release(probe);
                        device.tick(64);
                    }
                    ran.set(true);
                })));
            })))
        });
        let taken = storage.platform.samples_taken();
        let ((), picks) = traced(|| tick(&mut volume, &control));
        let samples = storage.platform.samples_taken() - taken;
        let after = end(ended(&storage, &volume));
        assert!(
            stalled.get() && samples == 1,
            "completes {completes}: premise: the tick took one platform sample, in its readiness check, and the serving clock was read behind it, ahead of the step that reused that sample: {samples} samples"
        );
        let Some((_, raw, word)) = behind_the_reading(&picks) else {
            panic!(
                "completes {completes}: the tick picks once ahead of its sample and once behind the overdue sample: {picks:?}"
            )
        };
        if completes {
            assert_eq!(
                (raw, after),
                (1, LOADING),
                "the pick behind the reused sample takes the completion made ready in the stall, and the open keeps loading"
            );
            let done = volume.report().metadata_done;
            tick(&mut volume, &control);
            assert_eq!(
                (
                    volume.report().metadata_done - done,
                    end(ended(&storage, &volume))
                ),
                (1, LOADING),
                "the next tick applies the probe's terminal and the bootstrap goes on"
            );
        } else {
            assert_eq!(
                (raw, word, after),
                (0, true, HELD),
                "with no completion the pick behind the reused sample is empty and drained, and the same tick ends the open held"
            );
        }
    }
}

#[test]
fn terminals_the_pick_behind_the_overdue_reading_took_keep_every_check_off_the_bound_until_they_apply()
 {
    let burst = super::TickConfig {
        terminal_burst: 2,
        ..TICK
    };
    let by = (3, burst);
    let (seen, kept) = warm_ticked(BlockWrite::Atomic, false, by, |storage, volume, control| {
        let warm_read = |submitted: Submitted| slot_read(submitted) || suffix_read(submitted);
        let first = hold_first(volume, control, |_, _, submitted| warm_read(submitted));
        let second = hold_first(volume, control, |_, _, submitted| {
            submitted.token != first && warm_read(submitted)
        });
        let wanted = hold_first(volume, control, |_, _, submitted| {
            submitted.token != first && submitted.token != second && warm_read(submitted)
        });
        assert_eq!(
            (outstanding(volume), volume.scratch.capacity()),
            (3, 2),
            "premise: three reads are outstanding and the scratch holds the attach's burst of two"
        );
        first_check(volume, control);
        at(storage, Some(T0 + BOUND + 1));
        let device = control.clone();
        IN_SAMPLE.with(|slot| {
            slot.set(Some(Box::new(move || {
                device.release(first);
                device.release(second);
                device.tick(64);
            })))
        });
        let done = volume.report().metadata_done;
        let mut out = Vec::with_capacity(16);
        let _ = volume.poll_storage(0, &mut out);
        let took = (volume.scratch.len(), end(ended(storage, volume)));
        let taken = storage.platform.samples_taken();
        let _ = volume.poll_storage(0, &mut out);
        let waits = (
            volume.report().metadata_done - done,
            volume.scratch.len(),
            volume.pick_drained.get(),
            mapped(volume, wanted),
            storage.platform.samples_taken() - taken,
            end(ended(storage, volume)),
        );
        let _ = volume.poll_storage(0, &mut out);
        let applied = (
            volume.report().metadata_done - done,
            volume.scratch.len(),
            end(ended(storage, volume)),
        );
        (took, waits, applied)
    });
    assert_eq!(
        seen.0,
        (2, LOADING),
        "the pick behind the overdue reading takes the two completions made ready behind the tick's pick, and the open keeps loading"
    );
    assert_eq!(
        seen.1,
        (2, 0, false, true, 1, LOADING),
        "the next tick's pick has no spare slot of the scratch and is not drained; the tick applies both terminals, and its check takes one sample of the platform's clock and reads no bound, though the third read is overdue"
    );
    assert_eq!(
        seen.2,
        (2, 0, HELD),
        "once the last terminal applied, the overdue read ends the open held"
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn an_open_volumes_metadata_command_takes_no_sample_and_never_expires() {
    use super::super::checkpoint::PossiblyNamed;
    let storage = plain(2);
    let arena = open_arena(4, 1);
    let (mut volume, control) = attach_laid_out(&storage, &arena, TICK);
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        super::placement_tests::default_prefix_layout(),
        None,
    );
    volume
        .stage_unit_read(&possible, (0, 0))
        .expect("premise: the unit read is staged");
    at(&storage, Some(T0));
    let taken = storage.platform.samples_taken();
    assert_eq!(
        volume.metadata_step(1),
        1,
        "premise: the step submits the unit read"
    );
    let sampled = storage.platform.samples_taken() - taken;
    control.hold(last_submitted(&control));
    let held = storage.platform.samples_taken();
    for sample in [T0, T0 + BOUND + 1, T0 + 3 * BOUND] {
        at(&storage, Some(sample));
        let _ = volume.metadata_step(1);
    }
    assert_eq!(
        (
            sampled + storage.platform.samples_taken() - held,
            outstanding(&volume),
            volume.metadata.is_open(),
            storage.is_closed(),
            volume.readiness()
        ),
        (0, 1, true, false, State::Live),
        "an open volume's command takes no sample and stays outstanding"
    );
}

#[test]
fn a_completion_with_the_driver_waits_out_a_tick_with_no_room_for_its_poll() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        at(storage, Some(T0 + BOUND - 1));
        control.release(token);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            1,
            "premise: the completion is with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        let skipped = decisive(volume, 1);
        let waited = (end(ended(storage, volume)), outstanding(volume));
        let applied = decisive(volume, 16);
        let state = (control.deliverable(), end(ended(storage, volume)));
        let opened = {
            at(storage, Some(T0 + BOUND + 1));
            settled(storage, volume, control)
        };
        (
            skipped,
            waited,
            applied,
            state,
            opened,
            root_starts(control),
        )
    });
    assert_eq!(
        seen.0, SKIPPED,
        "premise: the tick had no room and skipped its poll"
    );
    assert_eq!(
        seen.1,
        (LOADING, 1),
        "a tick with no room for its poll holds no end"
    );
    assert_eq!(seen.2.delivered, 1, "the next pick delivers the terminal");
    assert_eq!(
        seen.3,
        (0, LOADING),
        "the terminal applies once room returns"
    );
    verified_warm("no room", seen.4, &seen.5, kept);
}

#[test]
fn a_full_pick_of_another_terminal_leaves_the_wanted_one_with_the_driver_and_the_bound_waits() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        volume.tick.terminal_burst = 1;
        volume.scratch = Vec::with_capacity(1);
        let [other, wanted] = two_held_reads(volume, control);
        at(storage, Some(T0 + BOUND - 1));
        control.release(other);
        control.tick(64);
        control.release(wanted);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            2,
            "premise: both completions are with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        let full = decisive(volume, 16);
        let waited = (
            end(ended(storage, volume)),
            (mapped(volume, other), mapped(volume, wanted)),
            control.deliverable(),
        );
        let applied = decisive(volume, 16);
        let opened = {
            at(storage, Some(T0 + BOUND + 1));
            settled(storage, volume, control)
        };
        (full, waited, applied, opened, root_starts(control))
    });
    assert_eq!(
        seen.0,
        Pick {
            picks: 1,
            limit: 1,
            delivered: 1,
            stale: 0,
            drained: false,
            eligible: false,
            behind: None,
        },
        "premise: the pick filled its one slot"
    );
    assert_eq!(
        seen.1,
        (LOADING, (false, true), 1),
        "the full pick leaves the wanted completion queued and holds no end"
    );
    assert_eq!(
        seen.2.delivered, 1,
        "the next pick delivers the wanted terminal"
    );
    verified_warm("full pick", seen.3, &seen.4, kept);
}

#[test]
fn a_left_out_completion_behind_a_skipped_or_full_pick_ends_held_at_the_next_eligible_check() {
    let (no_room, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let _token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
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
        (no_room.0, no_room.1),
        (LOADING, HELD),
        "the skipped tick holds no end and the next eligible check ends the open held"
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
        assert_eq!(
            outstanding(volume),
            2,
            "premise: two slot reads are outstanding"
        );
        first_check(volume, control);
        control.release(other);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            1,
            "premise: one completion is with the driver"
        );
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
    assert_eq!(
        (full.0, full.1),
        (LOADING, HELD),
        "the full tick holds no end and the next eligible check ends the open held"
    );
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
        at(storage, Some(HIGH + 5));
        checks(volume, control, 1);
        at(storage, Some(HIGH + 5 + BOUND));
        checks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(HIGH + 5 + BOUND + 1));
        checks(volume, control, 1);
        [below, at_bound, end(ended(storage, volume))]
    });
    assert_eq!(
        seen,
        [LOADING, LOADING, HELD],
        "a check sample below the highest one observed starts no count, and the count starts at the first check sample above it"
    );
}

#[test]
fn a_healthy_sealed_warm_load_whose_checks_read_failed_samples_goes_on_warm() {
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
            (delivered, {
                at(storage, Some(T0 + 5 * BOUND));
                settled(storage, volume, control)
            })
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

const UNDRAINED: u64 = T0 + BOUND + 5;
const DRAINED: u64 = UNDRAINED + BOUND / 2 + 7;

type Ends = [(MetadataOutcome, State, bool); 4];

fn sibling_behind_an_undrained_tick<R>(
    undrained: impl FnOnce(&mut Successor<'_, '_>, &SimControl) -> R,
) -> ((R, Ends), bool) {
    warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        let warm_read = |submitted: Submitted| slot_read(submitted) || suffix_read(submitted);
        let first = hold_first(volume, control, |_, _, submitted| warm_read(submitted));
        let older = hold_first(volume, control, |_, _, submitted| {
            submitted.token != first && warm_read(submitted)
        });
        first_check(volume, control);
        at(storage, None);
        control.release(first);
        let younger = hold_first(volume, control, |_, _, submitted| {
            submitted.token != first && submitted.token != older && warm_read(submitted)
        });
        assert_eq!(
            outstanding(volume),
            2,
            "premise: both reads are outstanding"
        );
        at(storage, Some(UNDRAINED));
        let ticked = undrained(volume, control);
        let deferred = end(ended(storage, volume));
        at(storage, Some(UNDRAINED + BOUND / 2));
        control.release(older);
        tick(volume, control);
        assert!(
            mapped(volume, younger) && !mapped(volume, older) && !volume.pick_drained.get(),
            "premise: the pick that delivered the older read applied it and the younger is still held"
        );
        at(storage, Some(DRAINED));
        let drained = (0..ROUNDS).any(|_| {
            tick(volume, control);
            volume.pick_drained.get()
        });
        assert!(
            drained && mapped(volume, younger),
            "premise: a tick behind the younger read's submit made an empty, drained pick"
        );
        at(storage, Some(UNDRAINED + BOUND + 1));
        tick(volume, control);
        let past_the_undrained = end(ended(storage, volume));
        at(storage, Some(DRAINED + BOUND));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(DRAINED + BOUND + 1));
        tick(volume, control);
        let ends = [
            deferred,
            past_the_undrained,
            at_bound,
            end(ended(storage, volume)),
        ];
        (ticked, ends)
    })
}

#[test]
fn a_tick_with_no_room_for_its_poll_fills_no_stamp_and_the_sibling_counts_from_the_next_drained_check()
 {
    let (((), seen), kept) = sibling_behind_an_undrained_tick(|volume, _| {
        let mut no_room = Vec::with_capacity(1);
        let _ = volume.poll_storage(0, &mut no_room);
    });
    assert_eq!(
        seen,
        [LOADING, LOADING, LOADING, HELD],
        "the younger read counts from {DRAINED}, the sample of the first drained check behind its submit, and from no sample of the tick that made no pick"
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn a_spent_pick_fills_no_stamp_and_the_sibling_counts_from_the_next_drained_check() {
    let ((spent, seen), kept) = sibling_behind_an_undrained_tick(|volume, _| {
        spend_picks(1);
        decisive(volume, 16)
    });
    spend_picks(0);
    assert_eq!(
        (
            spent.picks,
            spent.limit > 0,
            spent.delivered,
            spent.stale,
            spent.drained,
            spent.eligible
        ),
        (1, true, 0, 0, false, false),
        "premise: the deferring tick's pick ran with room, returned nothing and read the driver's word false: {spent:?}"
    );
    assert_eq!(
        seen,
        [LOADING, LOADING, LOADING, HELD],
        "the younger read counts from {DRAINED}, the sample of the first drained check behind its submit, and from no sample of the tick whose pick proved nothing"
    );
    assert!(kept, "the record keeps its checkpoint named");
}

fn two_held_reads(volume: &mut Successor<'_, '_>, control: &SimControl) -> [CommandToken; 2] {
    let other = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
    let wanted = hold_first(volume, control, |_, before, submitted| {
        slot_read(submitted) && before.iter().any(|earlier| earlier.token == other)
    });
    assert_eq!(
        outstanding(volume),
        2,
        "premise: two slot reads are outstanding"
    );
    first_check(volume, control);
    [other, wanted]
}

#[test]
fn a_pick_of_the_last_other_terminal_defers_the_expiry_and_the_wanted_one_released_behind_it_applies_next()
 {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        let [other, wanted] = two_held_reads(volume, control);
        at(storage, Some(T0 + BOUND - 1));
        control.release(other);
        control.tick(64);
        at(storage, Some(T0 + BOUND + 1));
        let picked = decisive(volume, 16);
        let deferred = (
            picked,
            end(ended(storage, volume)),
            mapped(volume, other),
            mapped(volume, wanted),
        );
        control.release(wanted);
        control.tick(64);
        let done = volume.report().metadata_done;
        let applied = decisive(volume, 16);
        let delivered = (
            volume.report().metadata_done - done,
            end(ended(storage, volume)),
            mapped(volume, wanted),
        );
        let opened = settled(storage, volume, control);
        (deferred, applied, delivered, opened, root_starts(control))
    });
    let (picked, ended_as, other_mapped, wanted_mapped) = seen.0;
    assert!(
        picked.limit > 1,
        "premise: the pick ran with room: {picked:?}"
    );
    assert_eq!(
        (
            picked.picks,
            picked.delivered,
            picked.stale,
            picked.drained,
            picked.eligible
        ),
        (1, 1, 0, true, false),
        "the pick delivered the last other terminal and its driver read drained, and the tick stays ineligible"
    );
    assert_eq!(
        (ended_as, other_mapped, wanted_mapped),
        (LOADING, false, true),
        "a pick that returned one completion holds no end"
    );
    assert_eq!(
        (seen.1.picks, seen.1.delivered, seen.1.stale, seen.2),
        (1, 1, 0, (1, LOADING, false)),
        "the next pick delivers the wanted read's terminal alone and the owner applies it as one more metadata command: {:?}",
        seen.1
    );
    verified_warm("last other", seen.3, &seen.4, kept);
}

#[test]
fn a_wanted_terminal_never_queued_ends_held_at_the_first_empty_pick() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        let [other, _wanted] = two_held_reads(volume, control);
        at(storage, Some(T0 + BOUND - 1));
        control.release(other);
        control.tick(64);
        at(storage, Some(T0 + BOUND + 1));
        let mut room = Vec::with_capacity(16);
        let _ = volume.poll_storage(0, &mut room);
        let deferred = end(ended(storage, volume));
        let _ = volume.poll_storage(0, &mut room);
        (
            deferred,
            end(ended(storage, volume)),
            volume.table.report().pending,
        )
    });
    assert_eq!(seen, (LOADING, HELD, 1), "held at the first empty pick");
    assert!(kept, "the record keeps its checkpoint named");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pick {
    picks: usize,
    limit: usize,
    delivered: usize,
    stale: usize,
    drained: bool,
    eligible: bool,
    behind: Option<(usize, bool)>,
}

const SKIPPED: Pick = Pick {
    picks: 0,
    limit: 0,
    delivered: 0,
    stale: 0,
    drained: false,
    eligible: false,
    behind: None,
};

fn decisive(volume: &mut Successor<'_, '_>, out: usize) -> Pick {
    use super::gate_fixture::{PickEvent, traced};
    let mut events = Vec::with_capacity(out);
    let stale = volume.report().stale;
    let (_, recorded) = traced(|| volume.poll_storage(0, &mut events));
    let stale = usize::try_from(volume.report().stale - stale).unwrap();
    let eligible = volume.pick_drained.get();
    let pick = match recorded[..] {
        [] => Pick {
            stale,
            eligible,
            ..SKIPPED
        },
        [PickEvent::Pick { limit, raw }, PickEvent::Drained(word)] => Pick {
            picks: 1,
            limit,
            delivered: raw
                .checked_sub(stale)
                .expect("a stale completion is one the pick pushed"),
            stale,
            drained: word,
            eligible,
            behind: None,
        },
        _ => match behind_the_reading(&recorded) {
            Some((limit, raw, word)) => Pick {
                picks: 2,
                limit,
                delivered: 0,
                stale,
                drained: true,
                eligible,
                behind: Some((raw, word)),
            },
            None => panic!(
                "a tick makes one pick, and one more only behind an overdue reading that follows an empty, drained pick: {recorded:?}"
            ),
        },
    };
    if pick.picks == 0 {
        assert_eq!(pick, SKIPPED, "a tick that made no pick stays ineligible");
    }
    let ahead = if pick.picks == 2 { 0 } else { pick.stale };
    assert_eq!(
        pick.eligible,
        pick.limit > 0 && pick.delivered + ahead == 0 && pick.drained,
        "the tick's eligibility is the conjunction over the poll report of its pick ahead of the reading, which pushed nothing where a second pick followed: {pick:?}"
    );
    pick
}

fn applied_tick<D: Disk>(volume: &mut Tested<'_, '_, D>, out: usize) -> (u64, bool) {
    let mut events = Vec::with_capacity(out);
    let done = volume.report().metadata_done;
    let _ = volume.poll_storage(0, &mut events);
    (
        volume.report().metadata_done - done,
        volume.pick_drained.get(),
    )
}

fn spend_picks(count: usize) {
    super::gate_fixture::SPENT_PICKS.with(|picks| picks.set(count));
}

fn cap_picks(cap: Option<usize>) {
    super::gate_fixture::PICK_CAP.with(|picks| picks.set(cap));
}

fn verified_warm(case: &str, seen: Ended, roots: &[u64], kept: bool) {
    assert_eq!(
        (seen.outcome, seen.closed),
        (MetadataOutcome::Open, false),
        "{case}: the warm open goes on: {seen:?}"
    );
    assert_eq!(
        roots,
        [0, IO_UNIT as u64],
        "{case}: the gate's two root reads"
    );
    assert!(
        kept,
        "{case}: every shard record version since the start keeps the checkpoint named"
    );
}

#[test]
fn an_overdue_read_whose_success_waits_behind_a_pick_that_proved_nothing_opens_warm() {
    let (seen, kept) = warm_on(BlockWrite::Sealed, false, 1, |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        control.release(token);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            1,
            "premise: the read's success is with the driver before the pick"
        );
        at(storage, Some(T0 + BOUND + 1));
        spend_picks(1);
        let spent = decisive(volume, 16);
        let waited = (end(ended(storage, volume)), mapped(volume, token));
        let done = volume.report().metadata_done;
        let applied = decisive(volume, 16);
        let delivered = (volume.report().metadata_done - done, mapped(volume, token));
        let opened = {
            at(storage, Some(T0 + BOUND + 1));
            settled(storage, volume, control)
        };
        (
            spent,
            waited,
            applied,
            delivered,
            opened,
            root_starts(control),
        )
    });
    spend_picks(0);
    assert!(
        seen.0.limit > 0,
        "premise: the pick ran with room: {:?}",
        seen.0
    );
    assert_eq!(
        (
            seen.0.picks,
            seen.0.delivered,
            seen.0.stale,
            seen.0.drained,
            seen.0.eligible
        ),
        (1, 0, 0, false, false),
        "the pick moved nothing, its driver's word read false and the tick stayed ineligible"
    );
    assert_eq!(
        seen.1,
        (LOADING, true),
        "the overdue read waits behind the unproved pick"
    );
    assert_eq!(
        (seen.2.delivered, seen.3),
        (1, (1, false)),
        "the next pick delivers the read's success and the owner applies it"
    );
    verified_warm("witness", seen.4, &seen.5, kept);
    let (twin, _) = warm_on(BlockWrite::Sealed, false, 1, |storage, volume, control| {
        let _token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        at(storage, Some(T0 + BOUND + 1));
        spend_picks(1);
        let spent = decisive(volume, 16);
        let waited = end(ended(storage, volume));
        let proved = decisive(volume, 16);
        (spent, waited, proved, end(ended(storage, volume)))
    });
    spend_picks(0);
    assert_eq!(
        (
            twin.0.picks,
            twin.0.delivered,
            twin.0.stale,
            twin.0.drained,
            twin.0.eligible,
            twin.1
        ),
        (1, 0, 0, false, false, LOADING),
        "premise: the twin's read, never released, waits behind the same spent pick"
    );
    assert_eq!(
        (
            twin.2.picks,
            twin.2.delivered,
            twin.2.stale,
            twin.2.drained,
            twin.2.eligible,
            twin.2.behind,
            twin.3
        ),
        (2, 0, 0, true, true, Some((0, true)), HELD),
        "premise: the arrangement stamps its read at or before T0 and the spent pick gives it no later stamp, so a proved empty pick at the same clock reading, with one more empty pick behind the overdue reading, ends the open held"
    );
}

#[test]
fn a_short_pick_that_is_not_empty_leaves_the_wanted_terminal_queued_and_the_bound_waits() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 2, |storage, volume, control| {
        let [other, wanted] = two_held_reads(volume, control);
        control.release(other);
        control.tick(64);
        control.release(wanted);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            2,
            "premise: both completions are with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        cap_picks(Some(1));
        let short = decisive(volume, 16);
        cap_picks(None);
        let queued = (mapped(volume, other), mapped(volume, wanted));
        let waited = (end(ended(storage, volume)), queued, control.deliverable());
        let applied = decisive(volume, 16);
        let opened = {
            at(storage, Some(T0 + BOUND + 1));
            settled(storage, volume, control)
        };
        (short, waited, applied, opened, root_starts(control))
    });
    cap_picks(None);
    assert!(
        seen.0.limit > seen.0.delivered,
        "premise: the pick was short of its room: {:?}",
        seen.0
    );
    assert_eq!(
        (
            seen.0.picks,
            seen.0.delivered,
            seen.0.stale,
            seen.0.drained,
            seen.0.eligible
        ),
        (1, 1, 0, false, false),
        "premise: the pick delivered one completion and its driver left the wanted one queued"
    );
    assert_eq!(
        seen.1,
        (LOADING, (false, true), 1),
        "the wanted read's terminal stays queued and the open loads"
    );
    assert_eq!(
        seen.2.delivered, 1,
        "the next pick delivers the queued terminal"
    );
    verified_warm("short pick", seen.3, &seen.4, kept);
}

#[test]
fn a_pick_of_stale_work_alone_leaves_the_wanted_terminal_queued_and_the_bound_waits() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let wanted = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        volume.scratch = Vec::with_capacity(1);
        control.inject(
            crate::storage::device::Completion {
                token: CommandToken::from_raw(u64::MAX - 1),
                status: DeviceStatus::Kernel(0),
            },
            super::super::device::sim::Injection::Foreign,
        );
        control.release(wanted);
        control.tick(64);
        assert_eq!(
            control.deliverable(),
            2,
            "premise: the stale completion and the wanted one are with the driver"
        );
        at(storage, Some(T0 + BOUND + 1));
        let stale = decisive(volume, 16);
        let waited = (
            end(ended(storage, volume)),
            mapped(volume, wanted),
            control.deliverable(),
        );
        let applied = decisive(volume, 16);
        let opened = {
            at(storage, Some(T0 + BOUND + 1));
            settled(storage, volume, control)
        };
        (stale, waited, applied, opened, root_starts(control))
    });
    assert_eq!(
        seen.0,
        Pick {
            picks: 1,
            limit: 1,
            delivered: 0,
            stale: 1,
            drained: false,
            eligible: false,
            behind: None,
        },
        "premise: the pick took the stale completion alone"
    );
    assert_eq!(
        seen.1,
        (LOADING, true, 1),
        "the wanted terminal stays queued and the open loads"
    );
    assert_eq!(
        seen.2.delivered, 1,
        "the next pick delivers the wanted terminal"
    );
    verified_warm("stale pick", seen.3, &seen.4, kept);
}

#[test]
fn a_pick_of_stale_work_alone_with_room_and_a_true_word_defers_the_expiry() {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let wanted = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        control.inject(
            crate::storage::device::Completion {
                token: CommandToken::from_raw(u64::MAX - 1),
                status: DeviceStatus::Kernel(0),
            },
            super::super::device::sim::Injection::Foreign,
        );
        at(storage, Some(T0 + BOUND + 1));
        let stale = decisive(volume, 16);
        let waited = (end(ended(storage, volume)), mapped(volume, wanted));
        let proved = decisive(volume, 16);
        (stale, waited, proved, end(ended(storage, volume)))
    });
    assert!(
        seen.0.limit > 1,
        "premise: the pick ran with a limit above one: {:?}",
        seen.0
    );
    assert_eq!(
        (
            seen.0.picks,
            seen.0.delivered,
            seen.0.stale,
            seen.0.drained,
            seen.0.eligible
        ),
        (1, 0, 1, true, false),
        "the pick took the stale completion alone, its driver's word read true and the tick stays ineligible"
    );
    assert_eq!(
        seen.1,
        (LOADING, true),
        "the overdue read stays loading behind the stale pick"
    );
    assert_eq!(
        (
            seen.2.delivered,
            seen.2.stale,
            seen.2.drained,
            seen.2.eligible,
            seen.2.behind,
            seen.3
        ),
        (0, 0, true, true, Some((0, true)), HELD),
        "premise: the read is overdue, so the next proved empty pick, with one more empty, drained pick behind its reading, ends the open held"
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn an_omitted_terminal_waits_at_equality_and_behind_an_unproved_pick_and_ends_held_at_the_first_proved_empty_pick()
 {
    let (seen, kept) = warm_on(BlockWrite::Atomic, false, 1, |storage, volume, control| {
        let token = hold_first(volume, control, |_, _, submitted| slot_read(submitted));
        first_check(volume, control);
        at(storage, Some(T0 + BOUND));
        let equal = decisive(volume, 16);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(T0 + BOUND + 1));
        spend_picks(1);
        let unproved = decisive(volume, 16);
        let waited = end(ended(storage, volume));
        let proved = decisive(volume, 16);
        let held = ended(storage, volume);
        let custody = (volume.table.report().pending, mapped(volume, token));
        control.release(token);
        ticks(volume, control, 4);
        (
            [equal, unproved, proved],
            [at_bound, waited],
            held,
            custody,
            ended(storage, volume),
        )
    });
    spend_picks(0);
    let [equal, unproved, proved] = seen.0;
    for (pick, picks) in [(equal, 1), (unproved, 1), (proved, 2)] {
        assert!(
            pick.picks == picks && pick.limit > 0,
            "premise: each tick picked with room, once ahead of its reading and, in the tick that ends the open, once more behind the overdue reading: {pick:?}"
        );
    }
    assert_eq!(
        (
            equal.delivered,
            equal.stale,
            equal.drained,
            equal.eligible,
            seen.1[0]
        ),
        (0, 0, true, true, LOADING),
        "at equality with the bound an eligible empty pick keeps the open loading"
    );
    assert_eq!(
        (
            unproved.delivered,
            unproved.stale,
            unproved.drained,
            unproved.eligible,
            seen.1[1]
        ),
        (0, 0, false, false, LOADING),
        "past the bound an empty pick whose driver's word read false waits"
    );
    assert_eq!(
        (
            proved.delivered,
            proved.stale,
            proved.drained,
            proved.eligible,
            proved.behind,
            end(seen.2)
        ),
        (0, 0, true, true, Some((0, true)), HELD),
        "the first eligible empty pick past the bound, with one more empty, drained pick behind its reading, ends the open held"
    );
    assert_eq!(
        seen.3,
        (1, true),
        "the device command stays in the table's custody"
    );
    assert_eq!(seen.4, seen.2, "the late terminal changes nothing");
    assert!(kept, "the record keeps its checkpoint named");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Bracket {
    Direct(Option<u64>, Option<u64>),
    Staged(Option<u64>, Option<u64>),
}

fn cold_root_read_behind_a_recovery_reading(
    (bracket, floor, submit): (Bracket, u64, u64),
) -> ([(MetadataOutcome, State, bool); 3], bool) {
    warm(BlockWrite::Sealed, true, |storage, volume, control| {
        let staged = match bracket {
            Bracket::Staged(before, after) => [before, after],
            Bracket::Direct(..) => [Some(T0); 2],
        };
        let mut samples = Vec::new();
        for _ in 0..ROUNDS {
            if volume.metadata.cold_reads || !volume.readiness().initializing() {
                break;
            }
            storage.platform.ticks(&staged);
            let taken = storage.platform.samples_taken();
            tick(volume, control);
            samples.push(storage.platform.samples_taken() - taken);
        }
        assert!(
            volume.metadata.cold_reads && root_reads(&submissions(control)) == 2,
            "premise: the load refused and no delayed cold-root read is submitted yet"
        );
        let (stage, earlier) = samples.split_last().expect("premise: the load ran");
        assert!(
            *stage == 2 && earlier.iter().all(|&taken| taken <= 1),
            "premise: the tick that staged the load took the recovery bracket's two readings and no earlier tick took a second: {samples:?}"
        );
        if let Bracket::Direct(before, after) = bracket {
            storage.platform.ticks(&[before, after]);
            let taken = storage.platform.samples_taken();
            let _ = volume.recovery_sample();
            assert_eq!(
                storage.platform.samples_taken() - taken,
                2,
                "premise: the recovery bracket reads the monotonic clock twice"
            );
        }
        at(storage, Some(submit));
        let token = hold_first(volume, control, |volume, before, submitted| {
            submitted.reads
                && submitted.start < ROOT_BYTES
                && root_reads(before) == 2
                && volume.metadata.cold_reads
        });
        first_check(volume, control);
        let past_the_submit = submit + BOUND + 1;
        at(storage, Some(past_the_submit));
        ticks(volume, control, 4);
        let past = end(ended(storage, volume));
        let stamp = if past_the_submit >= floor {
            past_the_submit
        } else {
            floor + 5
        };
        at(storage, Some(stamp));
        ticks(volume, control, 4);
        at(storage, Some(stamp + BOUND));
        ticks(volume, control, 4);
        let at_bound = end(ended(storage, volume));
        at(storage, Some(stamp + BOUND + 1));
        tick(volume, control);
        (
            [past, at_bound, end(ended(storage, volume))],
            mapped(volume, token),
        )
    })
}

#[test]
fn a_recovery_reading_above_the_floor_keeps_a_lower_check_sample_from_stamping_the_cold_root_read()
{
    const HIGH: u64 = T0 + 3 * BOUND;
    const LOW: u64 = T0 + BOUND;
    let rows = [
        (Bracket::Direct(Some(HIGH), Some(HIGH)), HIGH, LOW),
        (Bracket::Direct(Some(T0), Some(HIGH)), HIGH, LOW),
        (Bracket::Direct(None, Some(HIGH)), HIGH, LOW),
        (Bracket::Direct(Some(HIGH), Some(T0)), HIGH, LOW),
        (Bracket::Direct(Some(HIGH), None), HIGH, LOW),
        (Bracket::Staged(Some(T0), Some(HIGH)), HIGH, LOW),
        (Bracket::Direct(Some(T0 - 2), Some(T0 - 1)), T0, T0 - 1),
        (Bracket::Direct(None, None), T0, T0 - 1),
    ];
    let seen = rows.map(|row| (row, cold_root_read_behind_a_recovery_reading(row)));
    let counted = rows.map(|row| (row, ([LOADING, LOADING, HELD], true)));
    assert_eq!(
        seen, counted,
        "in each row of a bracket, the floor behind it and a clock that reads below that floor from the submit on, the cold-root read counts from the first check sample at or above the floor, which reads above it, and stays in the table's custody"
    );
}

#[test]
fn a_full_pick_of_stale_work_fills_no_stamp_and_the_sibling_counts_from_the_next_drained_check() {
    let ((full, seen), kept) = sibling_behind_an_undrained_tick(|volume, control| {
        volume.scratch = Vec::with_capacity(1);
        control.inject(
            crate::storage::device::Completion {
                token: CommandToken::from_raw(u64::MAX - 1),
                status: DeviceStatus::Kernel(0),
            },
            super::super::device::sim::Injection::Foreign,
        );
        let full = decisive(volume, 16);
        volume.scratch = Vec::with_capacity(16);
        full
    });
    assert_eq!(
        full,
        Pick {
            picks: 1,
            limit: 1,
            delivered: 0,
            stale: 1,
            drained: true,
            eligible: false,
            behind: None,
        },
        "premise: a stale completion filled the deferring tick's one-slot pick"
    );
    assert_eq!(
        seen,
        [LOADING, LOADING, LOADING, HELD],
        "the younger read counts from {DRAINED}, the sample of the first drained check behind its submit, and from no sample of the tick whose pick took stale work"
    );
    assert!(kept, "the record keeps its checkpoint named");
}

#[test]
fn an_overdue_sample_below_the_floor_ends_no_stamped_command_and_the_floor_sample_ends_it_held() {
    const H: u64 = T0 + BOUND + 10;
    let seen = probe_held(|storage, volume, _, token| {
        at(storage, Some(H));
        let skipped = applied_tick(volume, 1);
        let high = end(ended(storage, volume));
        at(storage, Some(H - 1));
        let below = applied_tick(volume, 16);
        let regressed = end(ended(storage, volume));
        at(storage, Some(H));
        let again = applied_tick(volume, 16);
        (
            [skipped, below, again],
            [high, regressed, end(ended(storage, volume))],
            mapped(volume, token),
        )
    });
    let [skipped, below, again] = seen.0;
    assert_eq!(
        skipped,
        (0, false),
        "premise: the first tick had no room for its poll"
    );
    assert_eq!(
        (below, again),
        ((0, true), (0, true)),
        "premise: both later picks were empty and eligible"
    );
    assert_eq!(
        seen.1,
        [LOADING, LOADING, HELD],
        "an overdue sample below the floor shows no expiry and the floor's own sample ends the open held"
    );
    assert!(seen.2, "the device command stays in the table's custody");
}

#[test]
fn the_reserving_doubles_word_reads_false_behind_a_pick_that_fails_at_a_latched_loss() {
    use super::super::device::CompletionSink;
    use super::super::volume_fixture::{BUFFER, device_with};
    let (disk, control) = device_with(7, BUFFER);
    let (mut disk, registry) = super::gate_fixture::reserving(disk);
    let mut out = Vec::with_capacity(4);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    assert!(
        out.is_empty() && disk.drained(),
        "premise: an empty pick primes the word true"
    );
    registry.borrow_mut().gone_at_pick = Some((control.clone(), true));
    disk.pick_completions(&mut CompletionSink::new(&mut out, 4));
    assert!(
        registry.borrow().gone_at_pick.is_none() && disk.lost(),
        "premise: the pick took the latched loss and returned at its failure"
    );
    assert_eq!(
        (out.len(), disk.drained()),
        (0, false),
        "behind a true pick, a pick that fails at a latched loss reads the word false"
    );
}

#[test]
fn an_expiry_behind_a_refused_load_leaves_the_cold_fallbacks_decision_a_hold() {
    let (seen, kept) = warm_on(BlockWrite::Sealed, true, 1, |storage, volume, control| {
        let _token = hold_first(volume, control, |volume, before, submitted| {
            submitted.reads
                && submitted.start < ROOT_BYTES
                && root_reads(before) == 2
                && volume.metadata.cold_reads
        });
        first_check(volume, control);
        let account = |volume: &Successor<'_, '_>| {
            (
                volume.recovery_report().warm,
                volume.report().metadata_failed,
                volume.warm_decided(),
            )
        };
        let before = account(volume);
        assert_eq!(
            (before.0.cause, before.2),
            (Some(crate::storage::LoadCause::Limit), false),
            "premise: the refused load records the cause `Limit` and decides no warm load ahead of the held cold-root read: {before:?}"
        );
        at(storage, Some(T0 + BOUND + 1));
        spend_picks(1);
        let spent = decisive(volume, 16);
        assert_eq!(
            (
                spent.picks,
                spent.delivered,
                spent.stale,
                spent.drained,
                spent.eligible,
                end(ended(storage, volume))
            ),
            (1, 0, 0, false, false, LOADING),
            "premise: the overdue cold-root read waits behind a pick whose driver word reads false: {spent:?}"
        );
        assert_eq!(
            account(volume),
            before,
            "the deferring pick leaves the warm report, the failed count and the warm decision as the refused load left them"
        );
        tick(volume, control);
        assert_eq!(
            end(ended(storage, volume)),
            HELD,
            "the first tick behind the spent pick, at the same overdue clock reading, ends the open held"
        );
        assert_eq!(
            account(volume),
            before,
            "the expiry leaves the warm report, the failed count and the warm decision as the refused load left them"
        );
        assert!(
            !volume.is_lost(),
            "the expiry of a cold-root read on a healthy device leaves the volume with no device loss"
        );
        ticks(volume, control, 3);
        assert_eq!(
            account(volume),
            before,
            "later ticks of the held open leave the account as the expiry left it"
        );
        let warm = volume.recovery_report().warm;
        (end(ended(storage, volume)), warm.cause, warm.cold_root)
    });
    spend_picks(0);
    assert!(
        kept,
        "no record version clears the checkpoint and the cold fallback's decision over the ended volume is a hold: {seen:?}"
    );
    assert_eq!(
        seen,
        (HELD, Some(crate::storage::LoadCause::Limit), false),
        "the load refused with the cause `Limit` and the expiry ends the open held with no root answer"
    );
}

#[test]
fn a_deferral_and_an_expiry_behind_a_failed_reset_write_leave_the_failed_count_as_it_stood() {
    let arena = gate_arena();
    let storage = plain(2);
    let (mut volume, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    at(&storage, Some(T0));
    assert_eq!(
        settled(&storage, &mut volume, &control).outcome,
        MetadataOutcome::Unformatted,
        "premise: the bootstrap waits unformatted"
    );
    volume
        .format_from(fixture_format)
        .expect("premise: the format is accepted");
    let first = hold_first(&mut volume, &control, |_, _, submitted| !submitted.reads);
    first_check(&mut volume, &control);
    control.fault(first, Fault::Status(DeviceStatus::Kernel(-5)));
    control.release(first);
    let retry = hold_first(&mut volume, &control, |_, before, submitted| {
        later_write(before, submitted)
    });
    first_check(&mut volume, &control);
    let account = |volume: &Successor<'_, '_>| {
        let report = volume.report();
        (
            report.metadata_failed,
            report.metadata_done,
            report.stale,
            volume.recovery_report().warm,
            volume.warm_decided(),
        )
    };
    let before = account(&volume);
    assert_eq!(
        before.0, 1,
        "premise: the first RESET write failed, so the account holds one failed terminal ahead of the held retry: {before:?}"
    );
    at(&storage, Some(T0 + BOUND + 1));
    spend_picks(1);
    let spent = decisive(&mut volume, 16);
    spend_picks(0);
    assert_eq!(
        (
            spent.picks,
            spent.delivered,
            spent.stale,
            spent.drained,
            spent.eligible,
            end(ended(&storage, &volume))
        ),
        (1, 0, 0, false, false, LOADING),
        "premise: the overdue retry waits behind a pick whose driver word reads false: {spent:?}"
    );
    assert_eq!(
        account(&volume),
        before,
        "the deferring pick leaves the failed count, the done count, the stale count, the warm report and the warm decision as they stood"
    );
    tick(&mut volume, &control);
    assert_eq!(
        end(ended(&storage, &volume)),
        HELD,
        "the next tick, at the same overdue clock reading, ends the open held"
    );
    assert_eq!(
        account(&volume),
        before,
        "the expiry leaves the failed count at one and the rest of the account as it stood"
    );
    assert!(
        mapped(&volume, retry) && !volume.is_lost(),
        "the table keeps the overdue retry and the volume reads no device loss"
    );
}

#[test]
fn the_reserving_doubles_unrung_mode_rings_a_command_at_its_own_drivers_next_pick_and_leaves_a_cases_hold()
 {
    use super::super::device::{Completion, CompletionSink, DeviceRange, DmaRange};
    use super::super::volume_fixture::{BUFFER, device_with};
    use super::gate_fixture::{own, registry, reserving_as};
    let mut pages = [[0u8; 4096]; 4];
    let memory: [DmaRange; 4] = std::array::from_fn(|n| {
        DmaRange::new(std::ptr::NonNull::from(&mut pages[n]).cast(), 0, 4096)
    });
    let device = DeviceRange::new(0, 4096).unwrap();
    let shared = registry();
    let (disk, control) = device_with(7, BUFFER);
    let (other_disk, other_control) = device_with(8, BUFFER);
    let mut driver = reserving_as(disk, &shared, own(), 10);
    let mut other = reserving_as(other_disk, &shared, c_pair(), 11);
    driver.admit_medium(&crate::storage::Fenced::assumed_for(own()));
    other.admit_medium(&crate::storage::Fenced::assumed_for(c_pair()));
    shared.borrow_mut().unrung = true;
    let tokens = [1, 2, 3, 4].map(CommandToken::from_raw);
    let posted = |control: &SimControl| {
        control.tick(64);
        control.deliverable()
    };
    let picked = |driver: &mut super::gate_fixture::Reserving| {
        let mut out = Vec::with_capacity(4);
        driver.pick_completions(&mut CompletionSink::new(&mut out, 4));
        let mut tokens: Vec<CommandToken> = (out.iter())
            .map(|completion: &Completion| completion.token)
            .collect();
        tokens.sort_by_key(|token| token.raw());
        tokens
    };
    // SAFETY: `pages[0]` backs this read alone, no reference to `pages` is live, and the page outlives `driver`, whose pick below delivers the read's completion.
    unsafe { driver.submit_read(tokens[0], device, memory[0]) }
        .expect("premise: the driver accepts a read");
    // SAFETY: `pages[1]` backs this read alone, no reference to `pages` is live, and the page outlives `other`, whose pick below delivers the read's completion.
    unsafe { other.submit_read(tokens[1], device, memory[1]) }
        .expect("premise: the other driver accepts a read");
    assert_eq!(
        (
            control.unrung(),
            other_control.unrung(),
            posted(&control),
            posted(&other_control)
        ),
        (vec![tokens[0]], vec![tokens[1]], 0, 0),
        "each accepted read is unrung in its own driver's device, which posts nothing for it"
    );
    assert_eq!(
        (
            picked(&mut other),
            other_control.unrung(),
            control.unrung(),
            posted(&other_control),
            posted(&control)
        ),
        (Vec::new(), Vec::new(), vec![tokens[0]], 1, 0),
        "the other driver's pick returns nothing, rings its own device alone, and the read it rang posts"
    );
    assert_eq!(
        (picked(&mut driver), control.unrung(), posted(&control)),
        (Vec::new(), Vec::new(), 1),
        "the driver's own pick returns nothing, the read is rung by its return and posts behind it"
    );
    assert_eq!(
        (picked(&mut driver), picked(&mut other)),
        (vec![tokens[0]], vec![tokens[1]]),
        "the next pick of each driver delivers its read"
    );
    // SAFETY: `pages[2]` backs this read alone, no reference to `pages` is live, and the page outlives `driver`, whose last pick below delivers the read's completion.
    unsafe { driver.submit_read(tokens[2], device, memory[2]) }
        .expect("premise: the driver accepts a second read");
    // SAFETY: `pages[3]` backs this write alone, no reference to `pages` is live, and the page outlives `driver`, whose last pick below delivers the write's completion.
    unsafe { driver.submit_write(tokens[3], device, memory[3]) }
        .expect("premise: the driver accepts a write");
    control.hold(tokens[2]);
    control.release(tokens[2]);
    control.hold(tokens[3]);
    assert_eq!(
        (control.unrung(), posted(&control)),
        (vec![tokens[2], tokens[3]], 0),
        "a case's hold and its release of a command ahead of the pick ring nothing: the read and the write both stay unrung and neither posts"
    );
    shared.borrow_mut().unrung = false;
    assert_eq!(
        (picked(&mut driver), control.unrung(), posted(&control)),
        (Vec::new(), Vec::new(), 1),
        "with the mode switched off behind their submits, one pick still rings the read and the write; the released read posts and the case's own hold keeps the write back"
    );
    control.release(tokens[3]);
    assert_eq!(
        (posted(&control), picked(&mut driver)),
        (2, vec![tokens[2], tokens[3]]),
        "released by the case, the rung write posts as well and the next pick delivers both"
    );
}

#[test]
fn the_reserving_double_s_ring_sends_its_device_the_commands_its_unrung_mode_kept_and_counts_them()
{
    use super::super::device::{DeviceRange, DmaRange};
    use super::super::volume_fixture::{BUFFER, device_with};
    use super::gate_fixture::{own, registry, reserving_as};
    let mut pages = [[0u8; 4096]; 2];
    let memory: [DmaRange; 2] = std::array::from_fn(|n| {
        DmaRange::new(std::ptr::NonNull::from(&mut pages[n]).cast(), 0, 4096)
    });
    let device = DeviceRange::new(0, 4096).unwrap();
    let shared = registry();
    let (disk, control) = device_with(7, BUFFER);
    let mut driver = reserving_as(disk, &shared, own(), 10);
    driver.admit_medium(&crate::storage::Fenced::assumed_for(own()));
    shared.borrow_mut().unrung = true;
    let tokens = [1, 2].map(CommandToken::from_raw);
    // SAFETY: `pages[0]` backs this read alone, no reference to `pages` is live, and the page outlives `driver`.
    unsafe { driver.submit_read(tokens[0], device, memory[0]) }
        .expect("premise: the driver accepts a read");
    // SAFETY: `pages[1]` backs this write alone, no reference to `pages` is live, and the page outlives `driver`.
    unsafe { driver.submit_write(tokens[1], device, memory[1]) }
        .expect("premise: the driver accepts a write");
    assert_eq!(
        control.unrung(),
        tokens,
        "premise: both commands are unrung"
    );
    assert_eq!(
        (driver.ring(), control.unrung()),
        (2, Vec::new()),
        "the ring reaches the device, which holds no unrung command behind it"
    );
    assert_eq!(driver.ring(), 0, "a second ring finds nothing kept");
}

#[test]
fn the_reserving_double_keeps_a_pick_event_only_while_a_case_asks_for_its_trace() {
    use super::gate_fixture::{PICK_EVENTS, PickEvent, traced};
    let arena = gate_arena();
    let storage = plain(2);
    let (mut volume, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    at(&storage, Some(T0));
    let kept = || PICK_EVENTS.with_borrow(|events| events.as_ref().map(Vec::len));
    ticks(&mut volume, &control, 8);
    assert_eq!(kept(), None, "the events of eight ticks outside a trace");
    let ((), inside) = traced(|| {
        tick(&mut volume, &control);
        let ((), nested) = traced(|| tick(&mut volume, &control));
        assert_eq!(nested.len(), 2, "the inner trace's tick: {nested:?}");
    });
    let one_tick = [
        PickEvent::Pick { limit: 0, raw: 0 },
        PickEvent::Drained(true),
    ];
    let kinds =
        |events: &[PickEvent]| -> Vec<_> { events.iter().map(std::mem::discriminant).collect() };
    assert_eq!(
        kinds(&inside),
        kinds(&one_tick),
        "the outer trace holds its own tick's pick and word, and none of the inner trace's: {inside:?}"
    );
    ticks(&mut volume, &control, 8);
    assert_eq!(kept(), None, "the events of eight ticks behind the traces");

    let unwound = |act: &mut dyn FnMut()| {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            traced(|| {
                act();
                std::panic::resume_unwind(Box::new("an unwinding trace"));
            })
        }));
        assert!(caught.is_err(), "premise: the trace unwound");
    };
    unwound(&mut || tick(&mut volume, &control));
    tick(&mut volume, &control);
    assert_eq!(
        kept(),
        None,
        "a tick behind an outermost trace that unwound"
    );
    let ((), outer) = traced(|| {
        tick(&mut volume, &control);
        unwound(&mut || ticks(&mut volume, &control, 3));
        tick(&mut volume, &control);
    });
    assert_eq!(
        outer.len(),
        4,
        "the outer trace holds its ticks ahead of and behind an inner trace that unwound, and none of the inner's: {outer:?}"
    );
}
