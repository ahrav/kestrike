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
//! shares of a short queue, a fill run that the shares give no place waits unpresented, and the same poll submits
//! the staged unit read (FILL-WAITS, the `write` module). A run that is presented and refused, by the device queue
//! or by the table, ends the poll's submits.
//!
//! `a_run_refused_ahead_of_a_longer_segment_goes_out_once_at_the_next_poll_in_the_order_of_its_place`:
//! A run that the device queue refuses in the flush ahead of a segment longer than the join stays sealed with its
//! bytes, and the next poll's flush sends its sealed runs in the order of their places, each once.
//!
//! `a_fill_that_finds_no_place_waits_at_most_for_the_reads_that_the_shares_count`:
//! On a queue whose shared commands the counted reads can hold whole, a fill that finds no place waits, unpresented
//! and with no submit refused, while a read takes again the entries that an ended read freed. Once as many reads
//! have ended, since the flush that first found it no place, as the shares count, no read is submitted until a
//! flush has sent the run (FILL-ROUND, the `write` module), and the staged unit read leaves through the wait. On a
//! queue that shares more than the counted reads can hold, the run has its place at once and no read yields.
//!
//! The history copies what it saw into plain values and lets the volume, the arena and the storage go
//! before the test asserts. A history whose staged-phase write is admitted ends there, because the later
//! phases would write the same unit of the same set again.

use super::super::ExtentReservation;
use super::super::checkpoint::PossiblyNamed;
use super::super::device::sim::{Captured, SimControl};
use super::super::device::{BufferArena, IO_UNIT, Operation, PoolKind, Refusal};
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
    /// Each command that the device accepted, in the order of the submits: its operation, its first device byte
    /// and its bytes.
    commands: Vec<(Operation, u64, u32)>,
}

/// Every command that the device accepted since its capture was last emptied, in the order of the submits: its
/// operation, its first device byte and its bytes.
fn accepted_commands(control: &SimControl) -> Vec<(Operation, u64, u32)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation, device, ..
            } => Some((*operation, device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

/// A serving clock at time zero, as the fixture's own, that scripts the device where the volume reads it. A flush
/// reads the serving clock ahead of each run's submit, so the reading that finds `writes` writes accepted at the
/// device arms the refusals for the submits behind them.
struct RefusingBehind {
    control: SimControl,
    /// The device's count of accepted writes from which the refusals are armed.
    writes: usize,
    /// The refusals of `QueueFull` still to arm.
    refusals: std::cell::Cell<usize>,
}

impl super::authority::ServingClock for RefusingBehind {
    fn now_us(&self) -> Option<u64> {
        if self.control.accepted(Operation::Write) >= self.writes {
            for _ in 0..self.refusals.take() {
                (self.control).refuse_next(super::volume_tests::queue_full());
            }
        }
        Some(0)
    }
}

/// The commands of the queue that the fixture's shares were formed for.
const SHARED_QUEUE: u32 = 48;

/// An `hdd` volume whose attach facts hold the shares of a queue of `commands` commands, polled under a tick
/// configuration and over a command table of so many slots, over a device whose queue has `entries` entries. The
/// device applies the shares to its own queue as the driver does (SHARES-APPLIED of the simulated device).
fn attach_with_shares<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    table: (super::TickConfig, u16),
    (commands, entries): (u32, u32),
) -> (TestVolume<'s, 'a>, SimControl) {
    use super::super::device::DeviceAcceptance;
    use super::super::device::identify_fixture::HDD_8061;
    use super::super::volume_fixture::facts_modelled;
    use super::volume_tests::{CAPACITY, attach_over_at, device_queued};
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
    let shares = crate::storage::AttachShape::shares(DeviceKind::Hdd, commands);
    (facts.identify).share(shares);
    assert_eq!(
        shares.map(|shares| (commands - shares.shared, shares.gets)),
        Some((12, 8)),
        "premise: a queue of {commands} commands is short for the kind, so the attach facts hold shares: 12 \
         commands kept for the journal and a pass, and 8 reads counted"
    );
    let layout = default_prefix_layout();
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    attach_over_at(
        storage,
        arena,
        table,
        authority,
        device_queued(7, facts, entries),
    )
}

/// Two polls of an `hdd` volume whose attach facts hold the shares of a queue of 48 commands, over a queue of that
/// length, with two fill runs open and one unit read staged, under a submit burst of `burst`. The shares give each
/// run a place: the table's eight commands leave 40 entries free. The device accepts `behind` writes of the polls
/// and then answers its next `refusals` submits with `QueueFull`, the word of a queue that has no entry for a
/// command. Returns what each poll did, and whether each run's unit holds its own bytes once every command has
/// ended.
fn held_back_polls(burst: u32, (behind, refusals): (usize, usize)) -> ([Polled; 2], bool) {
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::{queue_full, storage_changed};
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    let storage = storage_changed(READS, |config| config.write_join = BUFFER).expect("valid");
    let arena = arena_with(2, 9);
    let tick = super::TickConfig {
        submit_burst: burst,
        ..TICK
    };
    let (mut volume, control) = attach_with_shares(
        &storage,
        &arena,
        (tick, DEPTH),
        (SHARED_QUEUE, SHARED_QUEUE),
    );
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
    if behind == 0 {
        for _ in 0..refusals {
            control.refuse_next(queue_full());
        }
    } else {
        volume.set_serving_clock(Box::new(RefusingBehind {
            control: control.clone(),
            writes: control.accepted(Operation::Write) + behind,
            refusals: std::cell::Cell::new(refusals),
        }));
    }
    control.clear_capture();
    let mut out = Vec::with_capacity(16);
    let polls = [(); 2].map(|()| {
        let refused = super::volume_tests::refused(&control);
        let writes = accepted_writes(&control).len();
        let commands = accepted_commands(&control).len();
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
            commands: accepted_commands(&control).split_off(commands),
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

/// Two polls of the volume of [`held_back_polls`], two fill runs open and one unit read staged, while the command
/// table and not the device queue refuses the flush. Eight reads of one unit that the case submits through the
/// table itself hold every table slot, where the volume counts none of them; the device ends three of them ahead
/// of the first poll, so the first poll's flush finds the table full and its pick behind the flush frees three
/// slots. Returns, for each poll, the runs that its flush kept behind a refusal and what the poll did at the
/// device, and whether each run's unit holds its own bytes once every command has ended.
fn table_refused_polls() -> ([(u64, Polled); 2], bool) {
    use super::super::device::DeviceRange;
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::storage_changed;
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    let storage = storage_changed(READS, |config| config.write_join = BUFFER).expect("valid");
    let arena = arena_with(2, 17);
    let (mut volume, control) = attach_with_shares(
        &storage,
        &arena,
        (TICK, DEPTH),
        (SHARED_QUEUE, SHARED_QUEUE),
    );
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
    for slot in 0..u64::from(DEPTH) {
        let buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("a free receive buffer");
        let range = DeviceRange::new(slot * IO_UNIT as u64, IO_UNIT as u32).expect("one unit");
        assert!(
            volume.table.submit_read(buffer, range).is_ok(),
            "premise: the table takes read {slot}"
        );
    }
    assert_eq!(
        volume.table_report().free_slots,
        0,
        "premise: the eight reads hold every slot of the table"
    );
    control.tick(3);
    control.clear_capture();
    let start = |index: usize| device_byte(&storage, sets[index].0.locator());
    let mut out = Vec::with_capacity(16);
    let polls = [(); 2].map(|()| {
        let refused = super::volume_tests::refused(&control);
        let kept = volume.report().writes_refused;
        let unit_reads = volume.report().metadata_submitted;
        let commands = accepted_commands(&control).len();
        let writes = accepted_writes(&control).len();
        let _ = volume.poll_storage(0, &mut out);
        let fills = accepted_writes(&control)[writes..]
            .iter()
            .map(|&(at, _)| {
                (runs.iter().position(|&index| start(index) as u64 == at))
                    .expect("each write the device accepted is one of the two runs")
            })
            .collect();
        let polled = Polled {
            refused: super::volume_tests::refused(&control) - refused,
            fills,
            unit_reads: volume.report().metadata_submitted - unit_reads,
            commands: accepted_commands(&control).split_off(commands),
        };
        (volume.report().writes_refused - kept, polled)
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

/// Four polls of an `hdd` volume whose attach facts hold the shares of a queue of 48 commands, over a queue of 21
/// entries: one more than the 12 that the shares keep and the 8 reads that they count, so an idle queue gives a
/// fill a place and a queue that holds one write gives it none. Two fill runs are open and one unit read is staged.
/// The device ends every command that it holds between the second poll and the third. Returns what each poll did,
/// and whether each run's unit holds its own bytes once every command has ended.
fn waiting_polls() -> ([Polled; 4], bool) {
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::storage_changed;
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    let storage = storage_changed(READS, |config| config.write_join = BUFFER).expect("valid");
    let arena = arena_with(2, 9);
    let (mut volume, control) =
        attach_with_shares(&storage, &arena, (TICK, DEPTH), (SHARED_QUEUE, 21));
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
    control.clear_capture();
    let mut out = Vec::with_capacity(16);
    let mut polled = 0;
    let polls = [(); 4].map(|()| {
        if polled == 2 {
            control.tick(64);
        }
        polled += 1;
        let refused = super::volume_tests::refused(&control);
        let writes = accepted_writes(&control).len();
        let commands = accepted_commands(&control).len();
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
            commands: accepted_commands(&control).split_off(commands),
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

/// A fill that the shares of a short queue give no place leaves the tick's other commands their places, and no
/// submit is refused for it. The shares keep commands free for the journal and a checkpoint pass and count the
/// reads that may come, and the flush asks them ahead of each run's submit. Over a queue of 21 entries the first
/// run leaves, the second finds no place behind it and is not presented, and the same poll submits the staged unit
/// read, which leaves by the metadata step as a journal write and a pass's command do. The run waits through the
/// next poll, and through the poll that picks the ends of the write and the read behind its flush, and leaves at
/// the poll after that one.
///
/// A run that is presented and refused ends the poll's submits, whichever volume it is. The rows below run over a
/// queue of 48 entries, where the shares give every run a place, and the device answers a presented run with
/// `QueueFull`. With no refusal, the control, one poll submits both runs and the unit read. With one, the poll
/// submits nothing more and the next poll submits the runs in the order of their places and the unit read. With
/// two, the second refusal meets the next poll's first run, and that poll submits nothing either. The runs a flush
/// sends are not counted against the submit burst: under a burst of one, a poll whose first run leaves and whose
/// second is refused submits no unit read, and the next poll sends the run and the unit read.
/// Where the command table refuses the run, the second control, the poll submits nothing more, though table
/// slots come free behind its flush.
#[test]
fn a_fill_held_back_by_the_shares_of_a_short_queue_leaves_the_staged_metadata_command_its_place() {
    let unit = IO_UNIT as u32;
    // The first device byte of each run's unit: the payload follows the 16 units of the prefix, and the runs are
    // the one-unit sets at payload units 0 and 2.
    let run_at = [16 * 4096, 18 * 4096];
    // The first device byte of the staged read: unit 0 of slot 0 is unit 9 of the prefix, behind the eight units
    // of the root area and the unit of the activation record.
    let unit_read_at = 9 * 4096;
    // A poll that sends its fills first, each run's one unit, and the unit read behind them.
    let sent = |refused, fills: &[usize], unit_reads: u64| Polled {
        refused,
        fills: fills.to_vec(),
        unit_reads,
        commands: (fills
            .iter()
            .map(|&run| (Operation::Write, run_at[run], unit)))
        .chain((0..unit_reads).map(|_| (Operation::Read, unit_read_at, unit)))
        .collect(),
    };
    // The tick's submit burst, the writes that the device accepts ahead of its refusals, the refusals, and what
    // the first and the second poll do.
    let rows = [
        (8, (0, 0), [sent(0, &[0, 1], 1), sent(0, &[], 0)]),
        (8, (0, 1), [sent(1, &[], 0), sent(0, &[0, 1], 1)]),
        (8, (0, 2), [sent(1, &[], 0), sent(1, &[], 0)]),
        (1, (1, 1), [sent(1, &[0], 0), sent(0, &[1], 1)]),
    ];
    for (burst, (behind, refusals), polls) in rows {
        assert_eq!(
            held_back_polls(burst, (behind, refusals)),
            (polls, true),
            "a burst of {burst}, {refusals} refusals behind {behind} accepted writes: the polls, and each run's \
             unit whole at the end"
        );
    }
    assert_eq!(
        waiting_polls(),
        (
            [
                sent(0, &[0], 1),
                sent(0, &[], 0),
                sent(0, &[], 0),
                sent(0, &[1], 0)
            ],
            true
        ),
        "the second run finds no place: the four polls with no submit refused, the unit read in the first, and \
         each run's unit whole at the end"
    );
    assert_eq!(
        table_refused_polls(),
        ([(1, sent(0, &[], 0)), (0, sent(0, &[0, 1], 1))], true),
        "the table refuses the first poll's flush: the runs that each poll's flush kept, the polls, and each \
         run's unit whole at the end"
    );
}

/// The parts of the reads that the device holds and has posted no end for, in the order of their submits.
fn standing_reads(control: &SimControl) -> Vec<super::super::device::CommandToken> {
    let held = control.held();
    let reads = held
        .iter()
        .filter(|command| command.operation == Operation::Read && !command.posted);
    reads.map(|command| command.token).collect()
}

/// What one poll of the history of a round of reads saw: the runs that its flush presented and kept behind a
/// refusal with the submits that the device refused, whether the waiting run left at it, the unit reads that it
/// submitted, and the read commands of GETs that it submitted with the parts that the device cut them into.
type Yielded = ((u64, usize), bool, u64, (u64, usize));

/// The parts of the read commands of GETs that the device holds and has posted no end for, in the order of their
/// submits: a read of four units leaves through the device's long path, so each of its parts carries a part token,
/// and a unit read carries the table's own.
fn get_parts(control: &SimControl) -> Vec<super::super::device::CommandToken> {
    let parts = standing_reads(control).into_iter();
    parts.filter(|token| token.raw() >> 63 == 1).collect()
}

/// A run of one unit and sixteen GETs of one read command of four units each, on an `hdd` volume whose attach
/// facts hold the shares of `commands` commands over a queue of that length, with a read share of seven commands.
/// Seven GETs' reads stand at the device ahead of the run, and the others wait for the read share. Ten polls: ahead
/// of each of the second to the ninth the device ends the oldest read; ahead of every second poll from the first
/// a unit read is staged, which leaves by the metadata step as a journal write does, and the device ends it ahead
/// of the poll behind. Returns the parts of the seven reads, what each poll saw, and whether the run's unit holds
/// its own bytes, ready, once every command has ended.
fn round_of_reads(commands: u32, entries: u32) -> (Vec<usize>, Vec<Yielded>, bool) {
    use super::super::volume_fixture::{device_byte, settle};
    use super::volume_tests::{CHUNK, SESSION, place, record, storage_changed};
    use super::write_join_tests::{accepted_writes, adjacent, paint, segment};
    const GETS: u32 = 16;
    let storage = storage_changed(GETS, |config| {
        config.write_join = BUFFER;
        config.read_commands = 7;
    })
    .expect("valid");
    let arena = arena_with(2 * GETS, 8);
    let (mut volume, control) =
        attach_with_shares(&storage, &arena, (TICK, 9), (commands, entries));
    // A part of one unit gives a queue of `entries` commands four entries each, and a read of four units up to
    // four parts.
    control.set_part(IO_UNIT as u32);
    let mut out = Vec::with_capacity(32);
    let mut reads = std::collections::VecDeque::new();
    for index in 0..u64::from(GETS) {
        let placed = record(index * 4, 0, 3 * CHUNK / 2, SESSION, 50 + index);
        assert_eq!(
            placed.bytes.len(),
            BUFFER as usize,
            "premise: the record holds four units, one read command"
        );
        place(&storage, &control, &placed);
        let parts = get_parts(&control).len();
        let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        volume.grant_read(op).expect("live");
        if index < 7 {
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
            reads.push_back(get_parts(&control).len() - parts);
        }
    }
    let first: Vec<usize> = reads.iter().copied().collect();
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        default_prefix_layout(),
        None,
    );
    let sets = adjacent(&storage, &mut volume, &[1]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    assert_eq!(volume.waiting_runs(), 1, "premise: one run waits");
    let mut polls = Vec::new();
    for poll in 0..10 {
        if (1..9).contains(&poll) {
            let parts = reads.pop_front().expect("a read stands");
            for token in get_parts(&control).into_iter().take(parts) {
                control.post(token);
            }
        }
        if poll % 2 == 1 {
            let unit = standing_reads(&control).into_iter();
            let unit = unit.filter(|token| token.raw() >> 63 == 0);
            unit.for_each(|token| control.post(token));
        }
        if poll % 2 == 0 {
            assert!(
                volume.stage_unit_read(&possible, (0, 0)).is_ok(),
                "premise: poll {poll}: a unit read stages"
            );
        }
        let refused = (
            volume.report().writes_refused,
            super::volume_tests::refused(&control),
        );
        let writes = accepted_writes(&control).len();
        let submitted = (
            volume.report().metadata_submitted,
            volume.report().reads_submitted,
            get_parts(&control).len(),
        );
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
        if poll % 2 == 1 {
            assert!(
                matches!(volume.take_unit(), Some(UnitDone::Read { .. })),
                "premise: poll {poll}: the unit read of the poll before has ended"
            );
        }
        let gets = volume.report().reads_submitted - submitted.1;
        let parts = get_parts(&control).len() - submitted.2;
        if gets == 1 {
            reads.push_back(parts);
        }
        polls.push((
            (
                volume.report().writes_refused - refused.0,
                super::volume_tests::refused(&control) - refused.1,
            ),
            accepted_writes(&control).len() > writes,
            volume.report().metadata_submitted - submitted.0,
            (gets, parts),
        ));
    }
    settle(&mut volume, &control);
    let start = device_byte(&storage, sets[0].0.locator());
    let whole = (control.device(start, IO_UNIT).iter()).all(|&byte| byte == paint(0))
        && (volume.write_progress(sets[0].1)).is_some_and(|progress| progress.is_ready());
    drop(out);
    drop(volume);
    drop(sets);
    (first, polls, whole)
}

/// A fill that finds no place waits at most for the reads that the shares count (FILL-ROUND of the `write`
/// module). The shares of a queue of 36 commands keep 12 and count 8 reads of up to four parts, more than the 24
/// commands that they share. Seven reads of four units take 4, 4, 4, 4, 4, 2 and 1 parts, and a run of one unit
/// finds no place: the round of the reads begins at its first flush. At each of the next seven polls the oldest
/// read has ended and a GET that waited takes its entries again, four parts five times, then two and one, and the
/// run waits. The eighth end is the last of the round: in that poll no read is submitted, though two GETs wait
/// and the read share has a slot, and the flush of the poll behind it sends the run, with the four entries that
/// the eighth read freed. A read is submitted again in that same poll. The staged unit read, which leaves by the
/// metadata step as a journal write does, leaves in every second poll of the wait, the first and the last among
/// them: the volume has one cell for it, which the read of the poll before holds until its end is applied. No
/// submit is refused in any poll.
///
/// The control: a queue of 48 commands shares 36, more than the 32 that the counted reads can hold. The run has a
/// place at its first flush, and a read is submitted behind each of the eight ends: no read yields.
#[test]
fn a_fill_that_finds_no_place_waits_at_most_for_the_reads_that_the_shares_count() {
    let none = (0, 0);
    let waits = |unit, reads| (none, false, unit, reads);
    assert_eq!(
        round_of_reads(36, 9),
        (
            vec![4, 4, 4, 4, 4, 2, 1],
            vec![
                waits(1, (0, 0)),
                waits(0, (1, 4)),
                waits(1, (1, 4)),
                waits(0, (1, 4)),
                waits(1, (1, 4)),
                waits(0, (1, 4)),
                waits(1, (1, 2)),
                waits(0, (1, 1)),
                waits(1, (0, 0)),
                (none, true, 0, (1, 2)),
            ],
            true
        ),
        "a queue of 36 commands: the parts of the seven reads, what each of the ten polls saw, and the run's unit \
         whole at the end"
    );
    let mut polls = vec![(none, true, 1, (0, 0))];
    polls.extend((1..9).map(|poll| waits((poll + 1) % 2, (1, 4))));
    polls.push(waits(0, (0, 0)));
    assert_eq!(
        round_of_reads(48, 12),
        (vec![4; 7], polls, true),
        "a queue of 48 commands: the run leaves at its first flush and a read follows each read that ends"
    );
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
    let (mut volume, control) = attach_with_shares(
        &storage,
        &arena,
        (TICK, DEPTH),
        (SHARED_QUEUE, SHARED_QUEUE),
    );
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
