//! The write room of a volume while a metadata command claims its slot.
//!
//! The write commands the volume admits now are the write share and each metadata slot
//! that no staged or outstanding metadata command claims, less the commands the writes hold. A metadata
//! cell claims its slot from staging to its command's end, so the room falls as soon as a command is
//! staged. A command submitted with no `write_room` refuses `TableFull` before its right is installed.
//! When reads and metadata cells are idle, the room also counts the free read slots beyond the first.
//!
//! The volume has a command table of eight slots: two for reads, one for the metadata command, and a write
//! share of five. Every write is held at the simulated device, so it keeps its slot.
//!
//! `writes_holding_the_write_share_leave_no_room_while_a_metadata_command_claims_its_slot`:
//! Staging the unit read reduces write room from `SHARE + METADATA + READS - 1` to `SHARE` before the first poll. The volume then admits `SHARE` writes.
//! With zero write room, a sixth `write_at` on its own set returns its buffer with `TableFull`, the set
//! unchanged and three table slots free: the command is staged and not yet at the device. One poll
//! submits the command, which is held at the device; the same `write_at` is refused the same way with
//! the read share's two slots free. When the command ends, write room returns to `METADATA + READS - 1` and the volume admits the write.
//!
//! With nothing staged the writes take the metadata slot too:
//! `volume_tests::a_full_write_room_refuses_a_write_with_its_buffer_back` holds that case.
//!
//! `a_fill_held_back_by_the_shares_of_a_short_queue_leaves_the_staged_metadata_command_its_place`:
//! A staged command keeps its place in a tick as well as its slot. On an `hdd` volume whose attach facts hold the
//! shares of a short queue, a fill run that the driver holds back ends the flush alone, and the same poll submits
//! the staged unit read (SHARE-HELD, the `write` module).
//!
//! The history copies what it saw into plain values and lets the volume, the arena and the storage go
//! before the test asserts. A history whose staged-phase write is admitted ends there, because the later
//! phases would write the same unit of the same set again.

use super::super::ExtentReservation;
use super::super::checkpoint::PossiblyNamed;
use super::super::device::sim::SimControl;
use super::super::device::{BufferArena, IO_UNIT, PoolKind, Refusal};
use super::super::owner::Storage;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::step;
use super::WriteSet;
use super::checkpoint::UnitDone;
use super::placement_tests::default_prefix_layout;
use super::volume_tests::{
    BUFFER, DEPTH, TICK, TestVolume, arena_with, attach_laid_out, last_submitted, storage, write,
    write_set,
};

/// Table slots of the read share: the storage's read commands.
const READS: u32 = 2;
/// Table slots the metadata commands may claim.
const METADATA: u32 = 1;
/// The write share of a table of [`DEPTH`] slots.
const SHARE: u32 = DEPTH as u32 - READS - METADATA;
/// Units of the first write set, which takes three whole-buffer commands and leaves its last unit unwritten.
const FIRST_UNITS: u32 = 13;
/// Units one whole buffer writes.
const BUFFER_UNITS: u32 = BUFFER / IO_UNIT as u32;

/// One `write_at` of a fresh receive buffer and what the volume showed around it.
#[derive(Debug, PartialEq, Eq)]
struct Attempt {
    /// `write_room()` before the call.
    room: u32,
    /// The bytes the admitted command carries, or the refusal that came back with the buffer.
    outcome: Result<u32, Refusal>,
    /// The set's progress after the call equals its progress before.
    set_unchanged: bool,
    /// Receive buffers in the caller's hands when the call returned.
    in_hand: u32,
    /// Free slots of the command table after the call.
    free_slots: u32,
}

fn attempt<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a BufferArena<TestPlatform>,
    set: WriteSet,
    offset: u32,
) -> Attempt {
    let room = volume.write_room();
    let before = volume.write_progress(set);
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free receive buffer");
    let result = write(volume, set, buffer, offset);
    let in_hand = arena.report(PoolKind::ReceiveWrite).application;
    let outcome = result.map_err(|(buffer, refusal)| {
        drop(buffer);
        refusal
    });
    Attempt {
        room,
        outcome,
        set_unchanged: volume.write_progress(set) == before,
        in_hand,
        free_slots: volume.table_report().free_slots,
    }
}

/// The reservations of `commands` writes held at the device, with each write's outcome:
/// three whole buffers on a set of [`FIRST_UNITS`] units, then one unit on a set of its own each.
fn held_writes<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, 'a>,
    arena: &'a BufferArena<TestPlatform>,
    control: &SimControl,
    commands: u32,
) -> (
    Vec<ExtentReservation<'s, TestPlatform>>,
    Vec<Result<u32, Refusal>>,
) {
    let (first, set) = write_set(storage, volume, FIRST_UNITS);
    let mut reservations = vec![first];
    let mut outcomes = Vec::new();
    for command in 0..commands {
        let (set, offset) = if command < 3 {
            (set, command * BUFFER_UNITS)
        } else {
            let (reservation, other) = write_set(storage, volume, 1);
            reservations.push(reservation);
            (other, 0)
        };
        let outcome = attempt(volume, arena, set, offset).outcome;
        if outcome.is_ok() {
            control.hold(last_submitted(control));
        }
        outcomes.push(outcome);
    }
    (reservations, outcomes)
}

/// The outcomes of `commands` admitted writes: three whole buffers, then single units.
fn admitted(commands: u32) -> Vec<Result<u32, Refusal>> {
    (0..commands)
        .map(|command| Ok(if command < 3 { BUFFER } else { IO_UNIT as u32 }))
        .collect()
}

/// A `write_at` the volume refused for want of room: no room before it, the buffer back in the caller's
/// hands, the set unchanged and `free_slots` table slots free.
fn refused(free_slots: u32) -> Attempt {
    Attempt {
        room: 0,
        outcome: Err(Refusal::TableFull { abandoned: 0 }),
        set_unchanged: true,
        in_hand: 1,
        free_slots,
    }
}

/// What the history with a staged metadata command saw.
#[derive(Debug)]
struct Staged {
    /// The write share and the write room of the idle volume.
    idle: (u32, u32),
    /// The unit read staged.
    staged: bool,
    /// The write room after staging, before any poll and any write.
    staged_room: u32,
    writes: Vec<Result<u32, Refusal>>,
    /// Metadata commands submitted to the device before staging, after the writes, and after the one poll.
    submitted: (u64, u64, Option<u64>),
    /// The late write while the command is staged and not submitted.
    waiting: Attempt,
    /// The unit result one more poll after the command was held at the device, and the late write then.
    outstanding: Option<(Option<UnitDone>, Attempt)>,
    /// The command's result once it was released, and the late write and the room after it.
    ended: Option<(Option<UnitDone>, Attempt, u32)>,
}

fn staged_history() -> Staged {
    let storage = storage(READS);
    let arena = arena_with(2, 9);
    let (mut volume, control) = attach_laid_out(&storage, &arena, TICK);
    let idle = (volume.write_share(), volume.write_room());
    let at_idle = volume.report().metadata_submitted;
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        default_prefix_layout(),
        None,
    );
    let staged = volume.stage_unit_read(&possible, (0, 0)).is_ok();
    let staged_room = volume.write_room();
    let (mut reservations, writes) = held_writes(&storage, &mut volume, &arena, &control, SHARE);
    let (reservation, late) = write_set(&storage, &mut volume, 1);
    reservations.push(reservation);
    let after_writes = volume.report().metadata_submitted;
    let waiting = attempt(&mut volume, &arena, late, 0);
    let mut seen = Staged {
        idle,
        staged,
        staged_room,
        writes,
        submitted: (at_idle, after_writes, None),
        waiting,
        outstanding: None,
        ended: None,
    };
    let mut out = Vec::with_capacity(16);
    if seen.waiting.outcome.is_err() {
        // The poll runs alone, with no device tick beside it in a round, so the command it submits is
        // pending when the hold below names it.
        let _ = volume.poll_storage(0, &mut out);
        let after_poll = volume.report().metadata_submitted;
        seen.submitted.2 = Some(after_poll);
        if after_poll == after_writes + 1 {
            let command = last_submitted(&control);
            control.hold(command);
            step(&mut volume, &control, &mut out);
            let unit = volume.take_unit();
            seen.outstanding = Some((unit, attempt(&mut volume, &arena, late, 0)));
            control.release(command);
            let done = (0..100).find_map(|_| {
                step(&mut volume, &control, &mut out);
                volume.take_unit()
            });
            let write = attempt(&mut volume, &arena, late, 0);
            seen.ended = Some((done, write, volume.write_room()));
        }
    }
    drop(out);
    drop(volume);
    drop(reservations);
    seen
}

#[test]
fn writes_holding_the_write_share_leave_no_room_while_a_metadata_command_claims_its_slot() {
    let seen = staged_history();
    assert_eq!(
        seen.idle,
        (SHARE, SHARE + METADATA + READS - 1),
        "the idle volume admits the write share, the unclaimed metadata slot and the read slots it lends: {seen:?}"
    );
    assert!(seen.staged, "the unit read stages: {seen:?}");
    assert_eq!(
        seen.writes,
        admitted(SHARE),
        "writes take every slot of the write share: {seen:?}"
    );
    assert_eq!(
        seen.submitted.1, seen.submitted.0,
        "no poll ran, so the staged command is not at the device: {seen:?}"
    );
    assert_eq!(
        seen.staged_room, SHARE,
        "staging the command takes its slot out of the write room at once: {seen:?}"
    );
    assert_eq!(
        seen.waiting,
        refused(READS + METADATA),
        "with the command staged, the write share held leaves no room and the next write is refused: {seen:?}"
    );
    assert_eq!(
        seen.submitted.2,
        Some(seen.submitted.1 + 1),
        "one poll submits the staged command into its own slot: {seen:?}"
    );
    assert_eq!(
        seen.outstanding,
        Some((None, refused(READS))),
        "with the command at the device and not ended, the next write is refused the same way: {seen:?}"
    );
    assert_eq!(
        seen.ended,
        Some((
            Some(UnitDone::Read {
                slot: 0,
                unit: 0,
                count: 1
            }),
            Attempt {
                room: METADATA + READS - 1,
                outcome: Ok(IO_UNIT as u32),
                set_unchanged: false,
                in_hand: 0,
                free_slots: READS,
            },
            READS - 1
        )),
        "the ended command returns its slot to the writes, the read share lends again and the write is admitted: {seen:?}"
    );
}

#[test]
fn each_cell_staged_dropped_or_ended_between_two_readings_moves_the_write_room() {
    let storage = storage(READS);
    let arena = arena_with(2, 9);
    let (mut volume, control) = attach_laid_out(&storage, &arena, TICK);
    let idle = volume.write_room();
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        default_prefix_layout(),
        None,
    );
    for round in 0..2 {
        volume.stage_unit_read(&possible, (0, 0)).unwrap();
        assert_eq!(volume.write_room(), SHARE, "round {round}: staged");
        volume.fail_unmapped_unit();
        assert_eq!(volume.write_room(), idle, "round {round}: dropped");
        assert!(matches!(volume.take_unit(), Some(UnitDone::Failed { .. })));
    }
    volume.stage_unit_read(&possible, (0, 0)).unwrap();
    assert_eq!(volume.write_room(), SHARE, "staged again");
    let mut out = Vec::with_capacity(16);
    let ended = (0..100).find_map(|_| {
        assert_eq!(volume.write_room(), SHARE, "the command has not ended");
        step(&mut volume, &control, &mut out);
        volume.take_unit()
    });
    assert!(matches!(ended, Some(UnitDone::Read { .. })), "{ended:?}");
    assert_eq!(volume.write_room(), idle, "ended");
}

/// What one poll of the held-back volume did at the device.
#[derive(Debug, PartialEq, Eq)]
struct Polled {
    /// Submits that the device refused.
    refused: usize,
    /// The fill runs that the device accepted, by the place of each among the volume's two, in the order of the submits.
    fills: Vec<usize>,
    /// Unit reads submitted.
    unit_reads: u64,
}

/// An `hdd` volume whose attach facts hold the shares of a queue of 48 commands, polled under `tick`.
fn attach_with_shares<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    tick: super::TickConfig,
) -> (TestVolume<'s, 'a>, SimControl) {
    use super::super::device::DeviceAcceptance;
    use super::super::device::identify_fixture::HDD_8061;
    use super::super::volume_fixture::facts_modelled;
    use super::volume_tests::{CAPACITY, attach_over, device_reporting};
    use crate::bind::DeviceKind;
    let facts = facts_modelled(HDD_8061.model, CAPACITY, BUFFER);
    let (address, model) = (String::new(), String::new());
    let (mut facts, _) = DeviceAcceptance::form_over(
        DeviceKind::Hdd,
        address,
        model,
        (0x1d0f, 0x8061),
        facts,
        true,
    );
    (facts.identify).share(crate::storage::AttachShape::shares(DeviceKind::Hdd, 48));
    assert!(
        facts.identify.shares().is_some(),
        "premise: a queue of 48 commands is short for the kind, so the attach facts hold shares"
    );
    let layout = default_prefix_layout();
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    attach_over(storage, arena, tick, authority, device_reporting(7, facts))
}

/// Two polls of an `hdd` volume whose attach facts hold the shares of a queue of 48 commands, with two fill runs
/// open and one unit read staged, while the device answers its next `refusals` submits with `QueueFull`: the
/// driver's word for a fill that the shares hold back and for a command that finds the queue full. Returns what
/// each poll did, and whether each run's unit holds its own bytes once every command has ended.
fn held_back_polls(refusals: usize) -> ([Polled; 2], bool) {
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::{queue_full, storage_changed};
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    let storage = storage_changed(READS, |config| config.write_join = BUFFER).expect("valid");
    let arena = arena_with(2, 9);
    let (mut volume, control) = attach_with_shares(&storage, &arena, TICK);
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        default_prefix_layout(),
        None,
    );
    assert!(
        volume.stage_unit_read(&possible, (0, 0)).is_ok(),
        "premise: a unit read stages"
    );
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
    let runs = [0, 2];
    for index in runs {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(volume.waiting_runs(), 2, "premise: two runs wait");
    let start = |index: usize| device_byte(&storage, sets[index].0.locator());
    for _ in 0..refusals {
        control.refuse_next(queue_full());
    }
    let mut out = Vec::with_capacity(16);
    let polls = [(); 2].map(|()| {
        let refused = super::volume_tests::refused(&control);
        let writes = accepted_writes(&control).len();
        let unit_reads = volume.report().metadata_submitted;
        let _ = volume.poll_storage(0, &mut out);
        let fills = accepted_writes(&control)[writes..]
            .iter()
            .map(|&(at, _)| {
                (runs.iter().position(|&index| start(index) as u64 == at))
                    .expect("each write the device accepted is one of the two runs")
            })
            .collect();
        Polled {
            refused: super::volume_tests::refused(&control) - refused,
            fills,
            unit_reads: volume.report().metadata_submitted - unit_reads,
        }
    });
    settle(&mut volume, &control);
    let whole = runs.iter().all(|&index| {
        let unit = control.device(start(index), IO_UNIT);
        unit.iter().all(|&byte| byte == paint(index))
            && (volume.write_progress(sets[index].1)).is_some_and(|progress| progress.is_ready())
    });
    drop(out);
    drop(volume);
    drop(sets);
    (polls, whole)
}

/// A fill that the shares of a short queue hold back leaves the tick's other commands their places. The driver
/// refuses such a fill with `QueueFull` while it keeps commands free for the journal and a checkpoint pass, so the
/// poll that meets one refusal at its first run still submits the staged unit read, which leaves by the metadata
/// step as a journal write and a pass's command do. The refused run stands first again with its bytes: the next
/// poll submits it ahead of the run behind it. With no refusal, the control, one poll submits both runs and the
/// unit read. Where the queue is full, the unit read's own submit is refused next and the poll submits nothing.
#[test]
fn a_fill_held_back_by_the_shares_of_a_short_queue_leaves_the_staged_metadata_command_its_place() {
    let sent = |refused, fills: &[usize], unit_reads| Polled {
        refused,
        fills: fills.to_vec(),
        unit_reads,
    };
    // The refusals the device holds, and what the first and the second poll do.
    let rows = [
        (0, [sent(0, &[0, 1], 1), sent(0, &[], 0)]),
        (1, [sent(1, &[], 1), sent(0, &[0, 1], 0)]),
        (2, [sent(2, &[], 0), sent(0, &[0, 1], 1)]),
    ];
    for (refusals, polls) in rows {
        assert_eq!(
            held_back_polls(refusals),
            (polls, true),
            "{refusals} refusals: the polls, and each run's unit whole at the end"
        );
    }
}

/// What one step of the refused-run history did at the device: the submits that the device refused, and the
/// sets whose commands it accepted, by their place among the volume's four sets, in the order of the submits.
type Step = (usize, Vec<usize>);

/// Two runs of one unit wait on an `hdd` volume with shares: the run of set 2 opened first, the run of set 0
/// behind it and below it by place. A segment of three units, the whole of set 3 and longer than the join of two,
/// is offered while the device answers its next `refusals` submits with `QueueFull`; the volume is polled; the
/// segment, where its first offer came back, is offered again; the volume is polled again. Returns what the first
/// offer returned, what each of the four steps did at the device, and whether each of the three written sets
/// holds its own bytes, ready, once every command has ended.
fn refused_ahead_of_a_longer_segment(refusals: usize) -> (Result<(), Refusal>, [Step; 4], bool) {
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::{queue_full, storage_changed};
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    let unit = IO_UNIT as u32;
    let storage = storage_changed(READS, |config| config.write_join = 2 * unit).expect("valid");
    let arena = arena_with(2, 9);
    let (mut volume, control) = attach_with_shares(&storage, &arena, TICK);
    let units = [1, 1, 1, 3];
    let sets = adjacent(&storage, &mut volume, &units);
    for index in [2, 0] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(volume.waiting_runs(), 2, "premise: two runs wait");
    let start = |index: usize| device_byte(&storage, sets[index].0.locator()) as u64;
    let mut seen = (super::volume_tests::refused(&control), 0);
    let mut step = |control: &SimControl| {
        let (refused, writes) = seen;
        let accepted = accepted_writes(control);
        seen = (super::volume_tests::refused(control), accepted.len());
        let sent = accepted[writes..]
            .iter()
            .map(|&(at, len)| {
                let index = (0..sets.len())
                    .find(|&index| start(index) == at)
                    .expect("each write the device accepted starts one of the four sets");
                assert_eq!(len, units[index] * unit, "set {index} leaves whole");
                index
            })
            .collect();
        (seen.0 - refused, sent)
    };
    step(&control);
    for _ in 0..refusals {
        control.refuse_next(queue_full());
    }
    let offered = segment(&mut volume, &arena, sets[3].1, 3, 3);
    let first = step(&control);
    let mut out = Vec::with_capacity(16);
    let _ = volume.poll_storage(0, &mut out);
    let second = step(&control);
    if offered.is_err() {
        assert_eq!(
            segment(&mut volume, &arena, sets[3].1, 3, 3),
            Ok(()),
            "premise: with no run waiting the longer segment leaves as its own command"
        );
    }
    let third = step(&control);
    let _ = volume.poll_storage(0, &mut out);
    let fourth = step(&control);
    settle(&mut volume, &control);
    let whole = [0, 2, 3].into_iter().all(|index| {
        let bytes = control.device(start(index) as usize, (units[index] * unit) as usize);
        bytes.iter().all(|&byte| byte == paint(index))
            && (volume.write_progress(sets[index].1)).is_some_and(|progress| progress.is_ready())
    });
    drop(out);
    drop(volume);
    drop(sets);
    (offered, [first, second, third, fourth], whole)
}

/// A run that the device queue refuses in the flush ahead of a longer segment keeps its bytes and goes out once,
/// at the next poll, in the order of its place. That flush seals every waiting run and tries them as they opened:
/// with no refusal, the control, it sends the run of set 2, the run of set 0 and the segment. Where the queue
/// refuses the run of set 2, the segment comes back `TableFull`, and the poll's flush takes its sealed runs in
/// the order of their places, so the run of set 0 leaves ahead of the run of set 2. The segment then leaves as
/// its own command, and no step sends a run a second time.
#[test]
fn a_run_refused_ahead_of_a_longer_segment_goes_out_once_at_the_next_poll_in_the_order_of_its_place()
 {
    let full = Err(Refusal::TableFull { abandoned: 0 });
    // The refusals the device holds, what the first offer of the segment returns, and what the device takes at
    // that offer, at the poll behind it, at the second offer and at the second poll.
    let rows = [
        (
            0,
            Ok(()),
            [(0, vec![2, 0, 3]), (0, vec![]), (0, vec![]), (0, vec![])],
        ),
        (
            1,
            full,
            [(1, vec![]), (0, vec![0, 2]), (0, vec![3]), (0, vec![])],
        ),
    ];
    for (refusals, offered, steps) in rows {
        assert_eq!(
            refused_ahead_of_a_longer_segment(refusals),
            (offered, steps, true),
            "{refusals} refusals: the first offer, the four steps, and each written set whole at the end"
        );
    }
}
