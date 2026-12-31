use super::super::checkpoint::tests::tenure_of;
use super::super::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use super::super::device::identify_fixture::{EBS, HDD_8061, HDD_CD02, NVME_CD01};
use super::super::device::sim::SimControl;
use super::super::device::{
    BlockWrite, BufferArena, CommandToken, DeviceAcceptance, Operation, PoolKind, Refusal,
};
use super::super::owner::Storage;
use super::super::record::Crc32c;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{TestVolume, facts_modelled, step};
use super::WriteSet;
use super::bootstrap_tests::arena_maintaining;
use super::placement_tests::default_prefix_layout;
use super::volume_tests::{
    BUFFER, CAPACITY, CHUNK, SESSION, TICK, arena_with, attach_over, device_reporting,
    last_submitted, place, record, storage_changed, storage_shared, write, write_set,
};
use super::{ReadEvent, ReadStatus};
use crate::bind::DeviceKind;
use crate::storage::{EngineBudget, IO_UNIT};

const READS: u32 = 3;

const SAMPLE: u64 = 5_000_000_000;

type Row = (DeviceKind, (u16, u16));

const ROTATING: Row = (DeviceKind::Hdd, (0x1d0f, 0xcd02));

const ATTACHED: Row = (DeviceKind::Hdd, (0x1d0f, 0x8061));

const HELD: Result<u32, Refusal> = Err(Refusal::TableFull { abandoned: 0 });

const SENT: Result<u32, Refusal> = Ok(IO_UNIT as u32);

fn attach_row<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    (kind, pci): Row,
    authority: crate::storage::ServingAuthority,
) -> (TestVolume<'s, 'a>, SimControl) {
    let model = match (kind, pci) {
        (DeviceKind::Ebs, _) => EBS.model,
        (DeviceKind::Nvme, _) => NVME_CD01.model,
        (DeviceKind::Hdd, (0x1d0f, 0x8061)) => HDD_8061.model,
        (DeviceKind::Hdd, _) => HDD_CD02.model,
    };
    let facts = facts_modelled(model, CAPACITY, BUFFER);
    let (facts, _) =
        DeviceAcceptance::form_over(kind, String::new(), String::new(), pci, facts, true);
    attach_over(storage, arena, TICK, authority, device_reporting(7, facts))
}

fn attach_rotating<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let authority = crate::storage::ServingAuthority::fixture();
    attach_row(storage, arena, ROTATING, authority)
}

fn read_held(
    storage: &Storage<TestPlatform>,
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    n: u64,
) -> CommandToken {
    let record = record(3 * n, 0, CHUNK, SESSION, 1 + n);
    place(storage, control, &record);
    let submitted = volume.report().reads_submitted;
    volume.read_raw(&record.read, u64::MAX).expect("admitted");
    assert_eq!(
        volume.report().reads_submitted,
        submitted + 1,
        "one command"
    );
    let token = last_submitted(control);
    control.hold(token);
    token
}

fn end_read<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    token: CommandToken,
    out: &mut Vec<ReadEvent<'a>>,
) {
    let done = volume.report().reads_done;
    control.release(token);
    let ended = (0..16).any(|_| {
        step(volume, control, out);
        let ended = (out.iter()).any(|event| {
            matches!(
                event,
                ReadEvent::Done {
                    status: ReadStatus::Complete,
                    ..
                }
            )
        });
        out.clear();
        ended
    });
    assert!(ended, "the released read ends complete");
    assert_eq!(
        volume.report().reads_done,
        done + 1,
        "one read command ended"
    );
}

fn attempt<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a BufferArena<TestPlatform>,
    set: WriteSet,
) -> Result<u32, Refusal> {
    let before = volume.write_progress(set);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let outcome = write(volume, set, buffer, 0).map_err(|(buffer, refusal)| {
        drop(buffer);
        refusal
    });
    if outcome.is_err() {
        assert_eq!(
            volume.write_progress(set),
            before,
            "a held set is unchanged"
        );
        assert_eq!(arena.report(PoolKind::ReceiveWrite).application, 0);
    }
    outcome
}

#[test]
fn a_payload_write_waits_while_a_read_command_stands_on_a_rotating_disk() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    storage.platform.ticks(&[Some(SAMPLE)]);
    let (_extent, set) = write_set(&storage, &mut volume, 1);
    let standing = read_held(&storage, &mut volume, &control, 0);
    assert!(volume.write_room() > 0, "premise: the table has room");
    let refused = volume.report().writes_refused;
    let accepted = control.accepted(Operation::Write);
    assert_eq!(attempt(&mut volume, &arena, set), HELD);
    assert_eq!(attempt(&mut volume, &arena, set), HELD);
    let report = volume.report();
    assert_eq!(
        (
            report.writes_kept_back,
            report.writes_submitted,
            report.writes_refused
        ),
        (2, 0, refused),
        "a held write reaches neither the table nor the device"
    );
    assert_eq!(control.accepted(Operation::Write), accepted);
    let mut out = Vec::with_capacity(16);
    end_read(&mut volume, &control, standing, &mut out);
    assert_eq!(attempt(&mut volume, &arena, set), SENT);
    assert_eq!(volume.report().writes_kept_back, 2);
}

#[test]
fn eight_ended_read_commands_send_one_held_write_and_the_count_starts_again() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    storage.platform.ticks(&[Some(SAMPLE)]);
    let (_first_extent, first) = write_set(&storage, &mut volume, 1);
    let (_second_extent, second) = write_set(&storage, &mut volume, 1);
    let _standing = read_held(&storage, &mut volume, &control, 0);
    let mut out = Vec::with_capacity(16);
    let mut next = 1;
    for (set, other) in [(first, Some(second)), (second, None)] {
        assert_eq!(attempt(&mut volume, &arena, set), HELD);
        for ended in 1..=8 {
            let token = read_held(&storage, &mut volume, &control, next);
            next += 1;
            end_read(&mut volume, &control, token, &mut out);
            assert_eq!(volume.read_free, READS - 1, "a read command stands");
            if ended < 8 {
                assert_eq!(attempt(&mut volume, &arena, set), HELD, "{ended} ended");
            }
        }
        assert_eq!(attempt(&mut volume, &arena, set), SENT, "8 ended");
        if let Some(other) = other {
            assert_eq!(
                attempt(&mut volume, &arena, other),
                HELD,
                "one write a round"
            );
        }
    }
    assert_eq!(volume.report().writes_submitted, 2);
}

#[test]
fn a_held_write_goes_one_second_behind_a_read_command_that_does_not_end() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    let (_first_extent, first) = write_set(&storage, &mut volume, 1);
    let (_second_extent, second) = write_set(&storage, &mut volume, 1);
    let (_third_extent, third) = write_set(&storage, &mut volume, 1);
    let _standing = read_held(&storage, &mut volume, &control, 0);
    for (at, outcome) in [(0, HELD), (999_999_999, HELD), (1_000_000_000, SENT)] {
        storage.platform.ticks(&[Some(SAMPLE + at)]);
        assert_eq!(attempt(&mut volume, &arena, first), outcome, "{at} ns");
    }
    assert_eq!(
        attempt(&mut volume, &arena, second),
        SENT,
        "the round stays open behind its second"
    );
    assert_eq!(
        (volume.read_free, volume.report().reads_done),
        (READS - 1, 0),
        "the read command stands through both writes"
    );
    let mut out = Vec::with_capacity(16);
    for n in 1..=8 {
        let token = read_held(&storage, &mut volume, &control, n);
        end_read(&mut volume, &control, token, &mut out);
    }
    let (_fourth_extent, fourth) = write_set(&storage, &mut volume, 1);
    assert_eq!(attempt(&mut volume, &arena, third), SENT, "8 ended");
    assert_eq!(
        attempt(&mut volume, &arena, fourth),
        HELD,
        "the write behind 8 ended read commands ends the round, and the next write opens one"
    );
}

#[test]
fn a_volume_whose_platform_gives_no_sample_sends_the_write() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    let (_first_extent, first) = write_set(&storage, &mut volume, 1);
    let (_second_extent, second) = write_set(&storage, &mut volume, 1);
    let _standing = read_held(&storage, &mut volume, &control, 0);
    storage.platform.ticks(&[Some(SAMPLE)]);
    assert_eq!(attempt(&mut volume, &arena, first), HELD);
    storage.platform.ticks(&[None]);
    assert_eq!(attempt(&mut volume, &arena, first), SENT);
    storage.platform.ticks(&[Some(SAMPLE + 1_000_000_000)]);
    assert_eq!(
        attempt(&mut volume, &arena, second),
        HELD,
        "the missing sample ended the round, and this write opens one at its own sample"
    );
}

#[test]
fn the_order_holds_on_the_hdd_disk_of_the_instance_s_own_controller_and_on_no_other_device() {
    let rows = [
        ((DeviceKind::Ebs, (0x1d0f, 0x8061)), SENT, 0),
        ((DeviceKind::Nvme, (0x1d0f, 0xcd01)), SENT, 0),
        (ATTACHED, SENT, 0),
        (ROTATING, HELD, 1),
    ];
    for (row, outcome, kept) in rows {
        let storage = storage_shared(READS, READS);
        let arena = arena_with(4, 9);
        let authority = crate::storage::ServingAuthority::fixture();
        let (mut volume, control) = attach_row(&storage, &arena, row, authority);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let (_extent, set) = write_set(&storage, &mut volume, 1);
        let _standing = read_held(&storage, &mut volume, &control, 0);
        assert_eq!(attempt(&mut volume, &arena, set), outcome, "{row:?}");
        assert_eq!(volume.report().writes_kept_back, kept, "{row:?}");
    }
}

#[test]
fn an_hdd_volume_of_the_ebs_controller_holds_back_no_write_beside_a_standing_read_at_a_join_of_one_buffer_and_at_none()
 {
    for join in [0, BUFFER] {
        let storage = storage_changed(READS, |config| config.write_join = join).expect("valid");
        let arena = arena_with(4, 9);
        let authority = crate::storage::ServingAuthority::fixture();
        let (mut volume, control) = attach_row(&storage, &arena, ATTACHED, authority);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let (_extent, set) = write_set(&storage, &mut volume, 1);
        let _standing = read_held(&storage, &mut volume, &control, 0);
        let accepted = control.accepted(Operation::Write);
        assert_eq!(attempt(&mut volume, &arena, set), SENT, "join {join}");
        volume.flush_writes();
        assert_eq!(
            (
                volume.waiting_runs(),
                control.accepted(Operation::Write) - accepted,
                volume.report().writes_kept_back
            ),
            (0, 1, 0),
            "join {join}: the write stands at the device beside the read"
        );
    }
}

#[test]
fn a_checkpoint_unit_write_submits_while_the_order_holds_a_payload_write() {
    let storage = storage_changed(READS, |config| config.metadata_commands = 2).expect("valid");
    let arena = arena_maintaining(2, 4096);
    let layout = default_prefix_layout();
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    let (mut volume, control) = attach_row(&storage, &arena, ROTATING, authority);
    storage.platform.ticks(&[Some(SAMPLE)]);
    let (_extent, set) = write_set(&storage, &mut volume, 1);
    let _standing = read_held(&storage, &mut volume, &control, 0);
    assert_eq!(attempt(&mut volume, &arena, set), HELD);
    let tenure = (volume.tenure().shard(), volume.tenure().get());
    let mut possible = PossiblyNamed::new(tenure, layout, None);
    let (shard, session) = tenure_of(&possible);
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: 2,
    };
    let entries = [crate::storage::recovery::capture_tests::entry(0, 2, 0)];
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .expect("the stage reserves a slot");
    let before = (
        volume.report().metadata_submitted,
        control.accepted(Operation::Write),
    );
    volume
        .stage_unit_write(&possible, &mut stage, 0)
        .expect("the journal cell takes the unit");
    let mut out = Vec::with_capacity(16);
    step(&mut volume, &control, &mut out);
    assert_eq!(
        (
            volume.report().metadata_submitted,
            control.accepted(Operation::Write)
        ),
        (before.0 + 1, before.1 + 1),
        "the unit's write reaches the device in the tick behind its staging"
    );
    assert_eq!(volume.read_free, READS - 1, "the read command stands");
    assert_eq!(attempt(&mut volume, &arena, set), HELD);
}

#[test]
fn an_empty_record_and_a_checkpoint_unit_go_out_while_each_other_upload_s_run_waits_behind_one_read()
 {
    for bounded in [false, true] {
        let storage = storage_changed(READS, |config| {
            config.metadata_commands = 2;
            config.write_join = IO_UNIT as u32;
        })
        .expect("valid");
        let arena = arena_maintaining(2, 4096);
        let layout = default_prefix_layout();
        let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
        let (mut volume, control) = attach_row(&storage, &arena, ROTATING, authority);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let _standing = read_held(&storage, &mut volume, &control, 0);
        let room = volume.write_room();
        assert_eq!(
            room, 5,
            "premise: three write slots and two metadata slots beside the standing read"
        );
        let others = room - 2;
        if bounded {
            volume.bound_open_writes(others);
        }
        let accepted = control.accepted(Operation::Write);
        let mut extents = Vec::new();
        for _ in 0..others {
            let (extent, set) = write_set(&storage, &mut volume, 1);
            assert_eq!(attempt(&mut volume, &arena, set), SENT, "a run opens");
            volume.flush_writes();
            extents.push(extent);
        }
        assert_eq!(
            (volume.waiting_runs(), control.accepted(Operation::Write)),
            (others, accepted),
            "each other upload's run waits, sealed, behind the read"
        );
        let (_extent, empty) = write_set(&storage, &mut volume, 1);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        let sent = volume
            .write_empty_record(empty, buffer)
            .map_err(|(buffer, refusal)| {
                drop(buffer);
                refusal
            });
        if bounded {
            assert_eq!(
                sent,
                Err(Refusal::TableFull { abandoned: 0 }),
                "a room of as many writes as the other uploads leaves the empty record no command"
            );
            continue;
        }
        assert_eq!(sent, Ok(()), "the empty record's command goes out");
        assert_eq!(control.accepted(Operation::Write), accepted + 1);
        let tenure = (volume.tenure().shard(), volume.tenure().get());
        let mut possible = PossiblyNamed::new(tenure, layout, None);
        let (shard, session) = tenure_of(&possible);
        let checkpoint = Checkpoint {
            shard,
            session,
            capture: 2,
        };
        let entries = [crate::storage::recovery::capture_tests::entry(0, 2, 0)];
        let mut stage = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut possible,
            (checkpoint, &entries),
            &EngineBudget::unlimited(),
        )
        .expect("the stage reserves a slot");
        let submitted = volume.report().metadata_submitted;
        volume
            .stage_unit_write(&possible, &mut stage, 0)
            .expect("the journal cell takes the unit");
        let mut out = Vec::with_capacity(16);
        step(&mut volume, &control, &mut out);
        assert_eq!(
            (
                volume.report().metadata_submitted,
                control.accepted(Operation::Write),
                volume.waiting_runs()
            ),
            (submitted + 1, accepted + 2, others),
            "the unit's write reaches the device beside the waiting runs"
        );
        assert_eq!(volume.read_free, READS - 1, "the read command stands");
    }
}

#[test]
fn a_joined_run_waits_sealed_while_a_read_command_stands() {
    let storage =
        storage_changed(READS, |config| config.write_join = IO_UNIT as u32).expect("valid");
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    storage.platform.ticks(&[Some(SAMPLE)]);
    let (_extent, set) = write_set(&storage, &mut volume, 1);
    let standing = read_held(&storage, &mut volume, &control, 0);
    let accepted = control.accepted(Operation::Write);
    assert_eq!(attempt(&mut volume, &arena, set), SENT, "the segment joins");
    volume.flush_writes();
    assert_eq!(
        (
            volume.waiting_runs(),
            control.accepted(Operation::Write),
            volume.report().writes_kept_back
        ),
        (1, accepted, 1)
    );
    let mut out = Vec::with_capacity(16);
    end_read(&mut volume, &control, standing, &mut out);
    step(&mut volume, &control, &mut out);
    assert_eq!(
        (volume.waiting_runs(), control.accepted(Operation::Write)),
        (0, accepted + 1)
    );
}

#[test]
fn a_run_that_the_count_holds_stays_open_where_a_read_command_stands_and_goes_out_behind_a_terminal()
 {
    use super::pace::HOLD_WRITES;
    use super::write::RunState;
    for reading in [false, true] {
        let storage = storage_changed(2, |config| {
            config.write_join = BUFFER;
            config.slot_count = 2 * HOLD_WRITES as usize + 4;
        })
        .expect("valid");
        let arena = arena_with(4, HOLD_WRITES + 6);
        let (mut volume, control) = attach_rotating(&storage, &arena);
        storage.platform.ticks(&[Some(SAMPLE)]);
        let sets: Vec<_> = (0..2 * HOLD_WRITES + 1)
            .map(|_| write_set(&storage, &mut volume, 1))
            .collect();
        assert!(
            volume.write_room() > HOLD_WRITES,
            "premise: the writes' room holds the count and a run"
        );
        let accepted = control.accepted(Operation::Write);
        for at in 0..HOLD_WRITES as usize {
            assert_eq!(attempt(&mut volume, &arena, sets[2 * at].1), SENT);
            volume.flush_writes();
            control.hold(last_submitted(&control));
        }
        assert_eq!(
            (
                control.accepted(Operation::Write) - accepted,
                volume.waiting_runs()
            ),
            (HOLD_WRITES as usize, 0),
            "premise: the count of writes stands at the device"
        );
        let standing = reading.then(|| read_held(&storage, &mut volume, &control, 0));
        let last = sets[2 * HOLD_WRITES as usize].1;
        assert_eq!(
            attempt(&mut volume, &arena, last),
            SENT,
            "the segment opens a run"
        );
        volume.flush_writes();
        let newest = volume.runs[*volume.open_runs.back().expect("a run waits") as usize].state;
        assert_eq!(
            (
                newest,
                control.accepted(Operation::Write) - accepted,
                volume.report().writes_kept_back
            ),
            (RunState::Open, HOLD_WRITES as usize, 0),
            "reading {reading}: the count holds the run open, so the round is asked nothing"
        );
        let mut out = Vec::with_capacity(16);
        if let Some(standing) = standing {
            end_read(&mut volume, &control, standing, &mut out);
            assert_eq!(
                volume.waiting_runs(),
                1,
                "the read's end leaves the count at the device"
            );
        }
        let first = control.held()[0].token;
        control.release(first);
        step(&mut volume, &control, &mut out);
        step(&mut volume, &control, &mut out);
        assert_eq!(
            (
                volume.waiting_runs(),
                control.accepted(Operation::Write) - accepted
            ),
            (0, HOLD_WRITES as usize + 1),
            "reading {reading}: the run goes out behind the terminal that takes the device below the count"
        );
    }
}

#[test]
fn a_flush_that_a_read_command_stops_at_an_older_run_leaves_the_newest_run_open() {
    use super::pace::HOLD_WRITES;
    use super::write::RunState;
    let storage = storage_changed(2, |config| {
        config.write_join = BUFFER;
        config.slot_count = 2 * HOLD_WRITES as usize + 6;
    })
    .expect("valid");
    let arena = arena_with(4, HOLD_WRITES + 6);
    let (mut volume, control) = attach_rotating(&storage, &arena);
    storage.platform.ticks(&[Some(SAMPLE)]);
    let sets: Vec<_> = (0..2 * HOLD_WRITES + 3)
        .map(|_| write_set(&storage, &mut volume, 1))
        .collect();
    assert!(
        volume.write_room() > HOLD_WRITES + 1,
        "premise: the writes' room holds the count and two runs"
    );
    let accepted = control.accepted(Operation::Write);
    let below = HOLD_WRITES as usize - 1;
    for at in 0..below {
        assert_eq!(attempt(&mut volume, &arena, sets[2 * at].1), SENT);
        volume.flush_writes();
        control.hold(last_submitted(&control));
    }
    let standing = read_held(&storage, &mut volume, &control, 0);
    let (older, newer) = (2 * HOLD_WRITES as usize, 2 * HOLD_WRITES as usize + 2);
    assert_eq!(attempt(&mut volume, &arena, sets[older].1), SENT);
    volume.flush_writes();
    assert_eq!(attempt(&mut volume, &arena, sets[newer].1), SENT);
    let states = |volume: &TestVolume<'_, '_>| -> Vec<RunState> {
        (volume.open_runs.iter())
            .map(|index| volume.runs[*index as usize].state)
            .collect()
    };
    assert_eq!(
        states(&volume),
        [RunState::Sealed, RunState::Open],
        "premise: the round sealed the first run, and the second opened behind it"
    );
    volume.flush_writes();
    assert_eq!(
        (
            states(&volume),
            control.accepted(Operation::Write) - accepted
        ),
        (vec![RunState::Sealed, RunState::Open], below),
        "the flush stops at the older run and leaves the newest as it stood"
    );
    let mut out = Vec::with_capacity(16);
    end_read(&mut volume, &control, standing, &mut out);
    step(&mut volume, &control, &mut out);
    assert_eq!(
        (
            states(&volume),
            control.accepted(Operation::Write) - accepted
        ),
        (vec![RunState::Open], below + 1),
        "behind the read the older run goes out, and the count at the device holds the newest open"
    );
}
