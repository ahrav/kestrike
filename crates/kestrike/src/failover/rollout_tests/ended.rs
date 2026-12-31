use super::gate::solo;
use super::rules::handoff;
use super::*;
use crate::failover::report::{Ended, EndedExit, Phase, Restart};

pub(super) fn admitted() -> (World, Gate, Action) {
    let mut world = World::new();
    for hosted in world.hosts.values_mut() {
        hosted.schema = 10;
    }
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    (world, gate, action)
}

pub(super) fn kept(action: &Action, status: ExitStatus, above: u32) -> EndedExit {
    let (_, generation, attempts) = action.shard;
    EndedExit {
        exit: Exit {
            operation: action.id,
            status,
        },
        tenure: (
            generation,
            ActivatedEpoch::new((attempts + above) * 2).unwrap(),
        ),
        withdrawal: Some(Withdrawal::Planned),
    }
}

pub(super) fn waiting(world: &World, ended: Option<EndedExit>) -> VolumeEntry {
    let owned = world.entries[&shard(1)];
    VolumeEntry {
        role: Some(RecordedRole::Unrecorded),
        phase: Some(Phase::Standby),
        ended_exit: ended,
        ..VolumeEntry::unobserved(owned.volume, owned.shard)
    }
}

pub(super) fn leave(world: &mut World, entry: VolumeEntry) {
    assert_eq!(
        entry
            .encode_as::<{ crate::failover::report::ENTRY_LEN }>()
            .err(),
        None
    );
    world.departed.retain(|(at, _)| *at != host(1));
    world.departed.push((host(1), entry));
}

pub(super) fn serve(world: &mut World, admitted: u32, ended: Option<Ended>) {
    serve_at(world, admitted + 2, RecoveryKind::Lineage, ended);
}

pub(super) fn serve_at(world: &mut World, attempts: u32, kind: RecoveryKind, ended: Option<Ended>) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts = attempts;
    record.standby = Some(host(2));
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(kind);
    entry.ended = ended;
    world.entries.insert(shard(1), entry);
    world.states.insert(shard(1), (ShardState::Protected, None));
    world.renew(host(3));
}

fn read(gate: &mut Gate, world: &mut World) -> (Option<Reason>, usize) {
    tick(gate, world, Vec::new());
    (gate.halt(), gate.unreleased().count())
}

type Row = (&'static str, fn(&Action) -> EndedExit, u16, usize);

#[test]
fn a_transfer_s_exit_is_read_from_the_ended_exit_of_the_admitted_tenure_and_operation() {
    let other = ExitOperation::new([9; 16]).unwrap();
    let rows: [Row; 10] = [
        (
            "exited at the admitted tenure",
            |a| kept(a, ExitStatus::Exited, 0),
            10,
            0,
        ),
        ("withdrawn", |a| kept(a, ExitStatus::Withdrawn, 0), 10, 0),
        ("waiting", |a| kept(a, ExitStatus::Waiting, 0), 10, 0),
        (
            "one attempt above",
            |a| kept(a, ExitStatus::Exited, 1),
            10,
            1,
        ),
        (
            "the next generation at the admitted attempts",
            |a| {
                let kept = kept(a, ExitStatus::Exited, 0);
                let (generation, epoch) = kept.tenure;
                let next = crate::net::ownership::ShardGeneration::new(generation.get() + 1);
                EndedExit {
                    tenure: (next.unwrap(), epoch),
                    ..kept
                }
            },
            10,
            1,
        ),
        (
            "another operation",
            |a| EndedExit {
                exit: Exit {
                    operation: ExitOperation::new([9; 16]).unwrap(),
                    status: ExitStatus::Exited,
                },
                ..kept(a, ExitStatus::Exited, 0)
            },
            10,
            1,
        ),
        (
            "no cause",
            |a| EndedExit {
                withdrawal: None,
                ..kept(a, ExitStatus::Exited, 0)
            },
            10,
            1,
        ),
        (
            "another cause",
            |a| EndedExit {
                withdrawal: Some(Withdrawal::Flipped),
                ..kept(a, ExitStatus::Exited, 0)
            },
            10,
            1,
        ),
        (
            "a planned restart",
            |a| kept(a, ExitStatus::Restarting(Restart::Planned), 0),
            10,
            1,
        ),
        (
            "a target of schema 9",
            |a| kept(a, ExitStatus::Exited, 0),
            9,
            1,
        ),
    ];
    assert_ne!(operation(7), other);
    for (name, ended, target, unreleased) in rows {
        let (mut world, mut gate, action) = admitted();
        world.hosts.get_mut(&host(3)).unwrap().schema = target;
        let entry = waiting(&world, Some(ended(&action)));
        leave(&mut world, entry);
        world.later(20);
        let label = (target == 10).then_some(Ended::RoleChanged);
        serve(&mut world, action.shard.2, label);
        assert_eq!(read(&mut gate, &mut world), (None, unreleased), "{name}");
    }
}

#[test]
fn a_completed_lineage_recovery_counts_for_a_transfer_beside_role_changed_alone_in_schema_10() {
    let halted = Some(Reason::Takeover);
    let rows = [
        (10, Some(Ended::RoleChanged), (None, 0)),
        (10, Some(Ended::Takeover), (halted, 1)),
        (10, Some(Ended::Rerun), (None, 1)),
        (10, Some(Ended::Held), (None, 1)),
        (10, Some(Ended::Stopped), (None, 1)),
        (10, None, (None, 1)),
        (9, Some(Ended::Rerun), (None, 0)),
        (9, Some(Ended::Held), (None, 0)),
        (9, None, (None, 0)),
    ];
    for (schema, label, expected) in rows {
        let (mut world, mut gate, action) = admitted();
        world.hosts.get_mut(&host(3)).unwrap().schema = schema;
        let mut left = world.entries[&shard(1)];
        left.role = None;
        left.serving = Some(Serving::Withdrawn);
        left.withdrawal = Some(Withdrawal::Planned);
        left.exit = exit(action.id, ExitStatus::Exited);
        left.recovery = Recovery::UNAVAILABLE;
        leave(&mut world, left);
        world.later(20);
        serve(&mut world, action.shard.2, label);
        assert_eq!(read(&mut gate, &mut world), expected, "{schema} {label:?}");
        world.later(1);
        assert_eq!(read(&mut gate, &mut world), expected, "{schema} {label:?}");
    }
}

#[test]
fn a_held_report_between_two_takeover_reports_releases_nothing_and_the_takeover_halt_stands() {
    let halted = Some(Reason::Takeover);
    let labels = [Ended::Takeover, Ended::Held, Ended::Takeover];
    let (seen, missed) = ([(halted, 1); 3], [(None, 1), (halted, 1)]);
    for (first, expected) in [(0, &seen[..]), (1, &missed[..])] {
        let (mut world, mut gate, action) = admitted();
        let mut left = world.entries[&shard(1)];
        left.role = None;
        left.serving = Some(Serving::Withdrawn);
        left.withdrawal = Some(Withdrawal::Planned);
        left.exit = exit(action.id, ExitStatus::Exited);
        left.recovery = Recovery::UNAVAILABLE;
        leave(&mut world, left);
        world.later(20);
        for (label, expected) in labels[first..].iter().zip(expected) {
            serve(&mut world, action.shard.2, Some(*label));
            let read = read(&mut gate, &mut world);
            assert_eq!(read, *expected, "from {first}: {label:?}");
            world.later(1);
        }
    }
}

fn displaced(by_owner: bool, late: bool) -> (World, Gate, Action) {
    let (mut world, mut gate, action) = admitted();
    let withdrawn = waiting(&world, Some(kept(&action, ExitStatus::Withdrawn, 0)));
    let overtaken = waiting(&world, Some(kept(&action, ExitStatus::Overtaken, 0)));
    leave(&mut world, withdrawn);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
    world.later(20);
    if late {
        serve(&mut world, action.shard.2, Some(Ended::Rerun));
        assert_eq!(read(&mut gate, &mut world), (None, 1));
        world.later(1);
    }
    let label = match by_owner {
        true => Ended::RoleChanged,
        false => Ended::Takeover,
    };
    serve(&mut world, action.shard.2, Some(label));
    if by_owner {
        leave(&mut world, overtaken);
    }
    (world, gate, action)
}

#[test]
fn a_gate_that_reads_no_displacement_releases_the_displaced_transfer() {
    for by_owner in [true, false] {
        let (world, gate, _) = displaced(by_owner, false);
        let run = |mut world: World, mut gate: Gate| read(&mut gate, &mut world);
        let unplanted = run(world.clone(), gate.clone());
        let planted = with_plant(Plant::DisplacedUnread, || run(world, gate));
        assert_eq!(unplanted, (Some(Reason::Takeover), 1));
        assert!(changed(), "by the owner's label {by_owner}");
        let expected = match by_owner {
            true => (None, 0),
            false => (None, 1),
        };
        assert_eq!(planted, expected, "by the owner's label {by_owner}");
    }
}

#[test]
fn a_withdrawal_and_a_ready_target_behind_its_takeover_read_in_one_tick_release_nothing() {
    let (mut world, mut gate, action) = admitted();
    world.later(20);
    let withdrawn = waiting(&world, Some(kept(&action, ExitStatus::Withdrawn, 0)));
    leave(&mut world, withdrawn);
    serve(&mut world, action.shard.2, Some(Ended::Takeover));
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));
    let (mut world, mut gate, action) = admitted();
    world.later(20);
    let withdrawn = waiting(&world, Some(kept(&action, ExitStatus::Withdrawn, 0)));
    leave(&mut world, withdrawn);
    serve(&mut world, action.shard.2, None);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
}

#[test]
fn a_refused_transfer_is_read_from_the_ended_exit_of_the_admitted_tenure() {
    for (above, halt) in [(0, Some(Reason::Takeover)), (1, None)] {
        let (mut world, mut gate, action) = admitted();
        let refused = ExitStatus::Restarting(Restart::TransferRefused);
        let mut owned = world.entries[&shard(1)];
        owned.ended_exit = Some(kept(&action, refused, above));
        world.entries.insert(shard(1), owned);
        assert_eq!(read(&mut gate, &mut world), (None, 1));
        world.later(20);
        serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
        assert_eq!(read(&mut gate, &mut world), (halt, 1), "{above}");
    }
}

#[test]
fn a_refused_handoff_whose_target_reports_a_takeover_halts_takeover_behind_each_resume() {
    let (mut world, mut gate, action) = admitted();
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    let mut owned = world.entries[&shard(1)];
    owned.ended_exit = Some(kept(&action, refused, 0));
    world.entries.insert(shard(1), owned);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
    world.later(20);
    serve_at(&mut world, action.shard.2 + 1, RecoveryKind::Takeover, None);
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));
    for (later, bound) in [(1, "inside the progress bound"), (10_001, "past it")] {
        world.later(later);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt(), gate.unreleased().count()),
            (vec![Decision::Accepted], Some(Reason::Takeover), 1),
            "{bound}: the grade is read ahead of the age"
        );
    }
}

#[test]
fn an_unknown_omitted_count_grades_the_load_damaged_and_a_count_of_zero_does_not() {
    let rows = [
        (Some(0), None),
        (Some(1), Some(Reason::LoadDamage)),
        (None, Some(Reason::LoadDamage)),
    ];
    for (omitted, halt) in rows {
        let mut world = solo();
        for hosted in world.hosts.values_mut() {
            hosted.schema = 10;
        }
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        world.later(20);
        world.complete(&action);
        let mut kept = damaged().unwrap();
        kept.first_damage = None;
        kept.omitted = omitted;
        world.entry(1).retention = Some(kept);
        let read = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "{omitted:?}");
        assert_eq!(read.state == State::Halted, halt.is_some(), "{omitted:?}");
    }
}

fn resumed_reads_none(gate: &mut Gate, world: &mut World, name: &str) {
    world.later(1);
    let resumed = tick(gate, world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted], "{name}");
    for _ in 0..3 {
        world.later(1);
        assert_eq!(read(gate, world), (None, 1), "{name}");
    }
}

#[test]
fn an_ended_exit_and_a_lineage_read_under_schema_9_release_nothing_in_either_order() {
    let (mut world, mut gate, action) = admitted();
    let entry = waiting(&world, Some(kept(&action, ExitStatus::Exited, 0)));
    leave(&mut world, entry);
    world.hosts.get_mut(&host(3)).unwrap().schema = 9;
    world.later(20);
    serve(&mut world, action.shard.2, None);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
    world.hosts.get_mut(&host(3)).unwrap().schema = 10;
    world.later(1);
    let above = action.shard.2 + 3;
    serve_at(&mut world, above, RecoveryKind::Restart, Some(Ended::Rerun));
    assert_eq!(read(&mut gate, &mut world), (None, 1), "lineage first");

    let (mut world, mut gate, action) = admitted();
    let entry = waiting(&world, Some(kept(&action, ExitStatus::Exited, 0)));
    leave(&mut world, entry);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
    world.hosts.get_mut(&host(3)).unwrap().schema = 9;
    world.later(20);
    serve(&mut world, action.shard.2, None);
    assert_eq!(read(&mut gate, &mut world), (None, 1), "ended exit first");
}

#[test]
fn a_lineage_read_under_schema_9_beside_a_present_exit_releases_on_a_later_tick_under_schema_10() {
    for (first, slots) in [(9, 0), (10, 1)] {
        let (mut world, mut gate, action) = admitted();
        let present = departed(world.entries[&shard(1)], action.id);
        world.departed.push((host(1), present));
        world.hosts.get_mut(&host(3)).unwrap().schema = first;
        world.later(20);
        serve(&mut world, action.shard.2, None);
        world.unenrolled.push(shard(1));
        assert_eq!(read(&mut gate, &mut world), (None, 1), "schema {first}");
        world.unenrolled.clear();
        world.hosts.get_mut(&host(3)).unwrap().schema = 10;
        world.later(1);
        let above = action.shard.2 + 3;
        serve_at(&mut world, above, RecoveryKind::Restart, Some(Ended::Rerun));
        assert_eq!(read(&mut gate, &mut world), (None, slots), "schema {first}");
    }
}

#[test]
fn an_ended_exit_read_beside_a_stale_target_counts_once_the_target_reads_role_changed() {
    let (mut world, mut gate, action) = admitted();
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let entry = waiting(&world, Some(kept(&action, ExitStatus::Exited, 0)));
    leave(&mut world, entry);
    assert_eq!(read(&mut gate, &mut world), (None, 1));
    let entry = waiting(&world, None);
    leave(&mut world, entry);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    world.later(20);
    serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
    assert_eq!(read(&mut gate, &mut world), (None, 0));
}

#[test]
fn a_view_that_shows_a_displacement_delivers_nothing_ahead_of_its_tick() {
    for by_owner in [true, false] {
        let (mut world, mut gate, action) = displaced(by_owner, true);
        let read = gate.deliverable(action.id, &world.observation());
        assert_eq!(read, Err(Reason::Takeover), "{by_owner}");
    }
}

#[test]
fn an_overtaken_exit_halts_takeover_beside_an_unread_record_and_once_for_its_owner_change() {
    let (mut world, mut gate, action) = admitted();
    let overtaken = waiting(&world, Some(kept(&action, ExitStatus::Overtaken, 0)));
    leave(&mut world, overtaken);
    world.unread.push(shard(1));
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    world.unread.clear();
    world.later(20);
    serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
    for _ in 0..3 {
        world.later(1);
        assert_eq!(read(&mut gate, &mut world), (None, 1));
    }
}

#[test]
fn a_lineage_recovery_above_the_target_s_first_bump_reads_takeover_by_its_label_alone() {
    let rows = [
        (Some(Ended::Takeover), Some(Reason::Takeover)),
        (Some(Ended::RoleChanged), None),
        (Some(Ended::Rerun), None),
    ];
    for (label, halt) in rows {
        let (mut world, mut gate, action) = admitted();
        let entry = waiting(&world, Some(kept(&action, ExitStatus::Exited, 0)));
        leave(&mut world, entry);
        world.later(20);
        serve_at(&mut world, action.shard.2 + 3, RecoveryKind::Lineage, label);
        assert_eq!(read(&mut gate, &mut world), (halt, 1), "{label:?}");
    }
}

#[test]
fn a_takeover_grade_read_under_another_halt_owes_its_halt_behind_that_halt_s_resume() {
    let (mut world, mut gate, action) = admitted();
    world.inputs.store_alarm = true;
    assert_eq!(
        read(&mut gate, &mut world),
        (Some(Reason::StoreRegression), 1)
    );
    world.later(20);
    let taken = action.shard.2 + 2;
    serve_at(&mut world, taken, RecoveryKind::Takeover, None);
    assert_eq!(
        read(&mut gate, &mut world),
        (Some(Reason::StoreRegression), 1)
    );
    world.later(1);
    serve_at(
        &mut world,
        taken + 1,
        RecoveryKind::Restart,
        Some(Ended::Rerun),
    );
    assert_eq!(
        read(&mut gate, &mut world),
        (Some(Reason::StoreRegression), 1)
    );
    world.inputs.store_alarm = false;
    world.later(1);
    tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (gate.halt(), gate.unreleased().count()),
        (Some(Reason::Takeover), 1)
    );
    resumed_reads_none(&mut gate, &mut world, "taken under the store's halt");
}

#[test]
fn an_owner_s_present_exit_that_reads_overtaken_halts_takeover_and_keeps_the_slot() {
    let (mut world, mut gate, action) = admitted();
    let mut left = world.entries[&shard(1)];
    left.role = None;
    left.serving = Some(Serving::Withdrawn);
    left.withdrawal = Some(Withdrawal::Planned);
    left.exit = exit(action.id, ExitStatus::Overtaken);
    left.recovery = Recovery::UNAVAILABLE;
    leave(&mut world, left);
    world.later(20);
    serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));
    resumed_reads_none(&mut gate, &mut world, "the owner's present exit");
}

#[test]
fn a_displacement_read_past_the_progress_bound_halts_takeover_ahead_of_the_bound_s_halt() {
    for by_owner in [true, false] {
        let (mut world, mut gate, _) = displaced(by_owner, true);
        world.later(20_000);
        let name = format!("by the owner's label {by_owner}");
        assert_eq!(
            read(&mut gate, &mut world),
            (Some(Reason::Takeover), 1),
            "{name}"
        );
        world.later(1);
        tick(&mut gate, &mut world, vec![resumption()]);
        let behind = (gate.halt(), gate.unreleased().count());
        assert_eq!(behind, (Some(Reason::ProgressUnverified), 1), "{name}");
    }
}

#[test]
fn a_displacement_read_under_another_halt_latches_takeover_once_behind_that_halt_s_resume() {
    for by_owner in [true, false] {
        let name = format!("by the owner's label {by_owner}");
        let (mut world, mut gate, action) = admitted();
        let withdrawn = waiting(&world, Some(kept(&action, ExitStatus::Withdrawn, 0)));
        leave(&mut world, withdrawn);
        assert_eq!(read(&mut gate, &mut world), (None, 1), "{name}");
        world.inputs.store_alarm = true;
        let standing = (Some(Reason::StoreRegression), 1);
        assert_eq!(read(&mut gate, &mut world), standing, "{name}");
        world.later(20);
        match by_owner {
            true => {
                serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
                let overtaken = waiting(&world, Some(kept(&action, ExitStatus::Overtaken, 0)));
                leave(&mut world, overtaken);
            }
            false => serve(&mut world, action.shard.2, Some(Ended::Takeover)),
        }
        for _ in 0..2 {
            assert_eq!(read(&mut gate, &mut world), standing, "{name}");
            world.later(1);
        }
        world.inputs.store_alarm = false;
        tick(&mut gate, &mut world, vec![resumption()]);
        let behind = (gate.halt(), gate.unreleased().count());
        assert_eq!(behind, (Some(Reason::Takeover), 1), "{name}");
        resumed_reads_none(&mut gate, &mut world, &name);
    }
}

#[test]
fn a_sealed_exit_that_lost_to_a_takeover_is_read_against_its_transfer() {
    use crate::host::agent::tests::sealed_of;
    let (mut world, mut gate, action) = admitted();
    let overtaken = exit(action.id, ExitStatus::Overtaken);
    let sealed = sealed_of(|entry| entry.exit = overtaken, None).unwrap();
    assert_eq!(sealed.exit, overtaken);
    let mut left = world.entries[&shard(1)];
    left.role = None;
    left.serving = Some(Serving::Withdrawn);
    left.withdrawal = Some(Withdrawal::Planned);
    left.exit = sealed.exit;
    left.recovery = Recovery::UNAVAILABLE;
    leave(&mut world, left);
    world.later(20);
    serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));

    let (mut world, mut gate, action) = admitted();
    let mut left = world.entries[&shard(1)];
    left.role = None;
    left.serving = Some(Serving::Withdrawn);
    left.withdrawal = Some(Withdrawal::Planned);
    left.exit = exit(action.id, ExitStatus::Exited);
    left.recovery = Recovery::UNAVAILABLE;
    leave(&mut world, left);
    world.later(20);
    serve(&mut world, action.shard.2, Some(Ended::Takeover));
    let served = world.entries[&shard(1)];
    let sealed = sealed_of(|entry| entry.recovery = served.recovery, served.ended).unwrap();
    assert_eq!(
        (sealed.ended, sealed.recovery),
        (served.ended, served.recovery)
    );
    let entry = world.entry(1);
    (entry.ended, entry.recovery) = (sealed.ended, sealed.recovery);
    assert_eq!(read(&mut gate, &mut world), (Some(Reason::Takeover), 1));
}

#[test]
fn a_role_changed_lineage_read_ahead_of_the_ended_exit_counts_once_the_exit_is_read() {
    for status in [ExitStatus::Exited, ExitStatus::Overtaken] {
        let (mut world, mut gate, action) = admitted();
        world.later(20);
        serve(&mut world, action.shard.2, Some(Ended::RoleChanged));
        assert_eq!(read(&mut gate, &mut world), (None, 1), "{status:?}");
        world.later(1);
        let above = action.shard.2 + 3;
        serve_at(&mut world, above, RecoveryKind::Restart, Some(Ended::Rerun));
        let entry = waiting(&world, Some(kept(&action, status, 0)));
        leave(&mut world, entry);
        let expected = match status {
            ExitStatus::Exited => (None, 0),
            _ => (Some(Reason::Takeover), 1),
        };
        assert_eq!(read(&mut gate, &mut world), expected, "{status:?}");
    }
}
