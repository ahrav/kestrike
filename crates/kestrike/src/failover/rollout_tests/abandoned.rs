//! An abandoned action holds its host in the gate's flight, and its transfer in the count, until a tick reads an
//! end of its request.

use super::rules::{gate_with, handoff, make_readable, reporting};
use super::*;
use crate::failover::report::Restart;
use crate::net::ownership::ShardGeneration;

type Written = fn(&mut World, &Action);

fn flying(gate: &Gate, world: &mut World) -> (Vec<u64>, usize) {
    let flight = gate.flight(&world.observation());
    let hosts = flight.hosts.iter().map(|host| host.get()).collect();
    (hosts, flight.transfers)
}

pub(super) fn cancel_resumed(world: &mut World, action: &Action) {
    resumed_in_place(world, action, cancel_identity(action.id));
}

fn operation_resumed(world: &mut World, action: &Action) {
    resumed_in_place(world, action, action.id);
}

pub(super) fn record_past_the_tenure(world: &mut World, action: &Action) {
    let record = world.records.get_mut(&action.shard.0).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(record.shard, serving_entry(&record));
}

fn record_under_another_owner(world: &mut World, action: &Action) {
    let record = world.records.get_mut(&action.shard.0).unwrap();
    record.attempts += 1;
    record.owner = host(3);
    let record = *record;
    world.entries.insert(record.shard, serving_entry(&record));
}

pub(super) fn owner_recovering_past_the_tenure(world: &mut World, action: &Action) {
    record_past_the_tenure(world, action);
    world.entry(action.shard.0.get()).serving = Some(Serving::Recovering);
}

fn stale_report_past_the_tenure(world: &mut World, action: &Action) {
    record_past_the_tenure(world, action);
    world.hosts.get_mut(&action.host).unwrap().fresh = false;
}

fn entry_behind_the_record(world: &mut World, action: &Action) {
    world.records.get_mut(&action.shard.0).unwrap().attempts += 1;
}

fn host_retired(world: &mut World, action: &Action) {
    world.retired.push(action.host);
}

fn host_missing_from_the_view(world: &mut World, action: &Action) {
    world.hosts.remove(&action.host);
}

fn cancel_received(world: &mut World, action: &Action) {
    let received = exit(cancel_identity(action.id), ExitStatus::Received);
    world.entry(action.shard.0.get()).exit = received;
}

fn resumed_in_a_stale_report(world: &mut World, action: &Action) {
    cancel_resumed(world, action);
    world.hosts.get_mut(&action.host).unwrap().fresh = false;
}

fn resumed_at_another_tenure(world: &mut World, action: &Action) {
    cancel_resumed(world, action);
    let (_, generation, attempts) = action.shard;
    let later = ActivatedEpoch::new((attempts + 1) * 2).unwrap();
    world.entry(action.shard.0.get()).tenure = Some((generation, later));
}

fn another_operation_resumed(world: &mut World, action: &Action) {
    resumed_in_place(world, action, operation(0x55));
}

fn operation_draining(world: &mut World, action: &Action) {
    world.entry(action.shard.0.get()).exit = exit(action.id, ExitStatus::Draining);
}

fn record_unread(world: &mut World, action: &Action) {
    world.unread.push(action.shard.0);
}

pub(super) fn abandoned_handoff() -> (Gate, World, Action) {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    let abandon = Command::Abandon { id: action.id };
    let abandoned = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(abandoned.abandoned, [action]);
    assert_eq!(gate.unreleased().count(), 0);
    (gate, world, action)
}

#[test]
fn an_abandoned_action_stays_in_the_flight_until_a_tick_reads_an_end_of_its_request() {
    let ends: [(&str, Written); 5] = [
        ("the cancel request resumed", cancel_resumed),
        ("the abandoned operation resumed", operation_resumed),
        ("the record past the tenure", record_past_the_tenure),
        ("another owner past the tenure", record_under_another_owner),
        ("the host retired", host_retired),
    ];
    for (name, end) in ends {
        let (mut gate, mut world, action) = abandoned_handoff();
        for _ in 0..3 {
            world.later(20);
            let held = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(flying(&gate, &mut world), (vec![1], 1), "{name}");
            assert_eq!(held.abandoned, [action], "{name}");
        }
        assert_eq!(gate.unobserved(world.now_us).abandoned, [action], "{name}");
        end(&mut world, &action);
        world.later(20);
        let freed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![], 0), "{name}");
        assert_eq!(freed.abandoned, [], "{name}");
        world.later(20);
        world.entry(1).exit = None;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![], 0), "{name}");
    }
}

#[test]
fn a_record_that_names_another_shard_than_the_fact_that_holds_it_ends_no_abandoned_action() {
    let (mut gate, mut world, action) = abandoned_handoff();
    record_under_another_owner(&mut world, &action);
    world.later(20);
    let foreign = ShardRecord {
        shard: shard(4),
        ..world.records[&action.shard.0]
    };
    let again = handoff(&world, 1, 8);
    let mut observation = world.observation();
    let fact = (observation.shards.iter_mut()).find(|fact| fact.shard == action.shard.0);
    fact.unwrap().record = Some(&foreign);
    let held = gate.tick(&observation, vec![again]);
    let flight = gate.flight(&observation);
    let hosts: Vec<u64> = flight.hosts.iter().map(|host| host.get()).collect();
    assert_eq!(held.abandoned, [action]);
    assert_eq!((hosts, flight.transfers), (vec![1], 1));
    assert_eq!(held.decisions, [Decision::Refused(Reason::Moved)]);
    assert_eq!(gate.halt(), None);

    world.later(20);
    let freed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(freed.abandoned, []);
    assert_eq!(flying(&gate, &mut world), (vec![], 0));
}

#[test]
fn a_reading_short_of_an_end_keeps_an_abandoned_action_in_the_flight() {
    let short: [(&str, Written); 12] = [
        ("the owner recovering", owner_recovering_past_the_tenure),
        (
            "the owner's entry behind the record",
            entry_behind_the_record,
        ),
        ("the owner's report stale", stale_report_past_the_tenure),
        ("the cancel request received", cancel_received),
        ("a resume in a stale report", resumed_in_a_stale_report),
        ("a resume at another tenure", resumed_at_another_tenure),
        ("another operation resumed", another_operation_resumed),
        ("the record unread", record_unread),
        ("the host missing from the view", host_missing_from_the_view),
        ("the abandoned operation draining", operation_draining),
        (
            "the instance terminated, the shard listed",
            instance_terminated,
        ),
        (
            "the instance terminated, the listed shard's record unread",
            instance_terminated_beside_an_unread_record,
        ),
    ];
    for (name, write) in short {
        let (mut gate, mut world, action) = abandoned_handoff();
        write(&mut world, &action);
        world.later(20);
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![1], 1), "{name}");
        assert_eq!(held.abandoned, [action], "{name}");
    }
}

#[test]
fn a_host_held_by_an_abandoned_action_takes_no_action_and_is_no_transfer_s_target() {
    let mut world = solo();
    let mut gate = gate_with(3, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let action = first.admitted[0];
    world.later(20);
    let abandon = Command::Abandon { id: action.id };
    tick(&mut gate, &mut world, vec![abandon]);
    world.later(20);
    let commands = vec![handoff(&world, 5, 8), handoff(&world, 3, 9)];
    let refused = tick(&mut gate, &mut world, commands);
    let busy = Decision::Refused(Reason::Busy);
    assert_eq!(refused.decisions, [busy, busy]);
    let held = Detail::Unreleased {
        host: host(1),
        id: action.id,
    };
    assert_eq!(refused.details, [Some(held), Some(held)]);
    cancel_resumed(&mut world, &action);
    world.later(20);
    let command = handoff(&world, 5, 8);
    let freed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&freed), [(1, 5)]);
}

fn three_hosts_of_color_a() -> World {
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        digest: Some(OLD),
        boot: 1,
        sequence: 1,
        fresh: true,
        reported: true,
        recovery: Gauge::known(0, 1),
        schema: crate::failover::report::SCHEMA,
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
    world
}

fn step(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    let outcome = tick(gate, world, commands);
    let (hosts, _) = flying(gate, world);
    assert!(
        hosts.len() <= 1,
        "{hosts:?} in flight under a host cap of one"
    );
    outcome
}

#[test]
fn an_abandoned_restart_that_its_owner_then_runs_keeps_the_flight_within_a_host_cap_of_one() {
    let mut world = three_hosts_of_color_a();
    let mut gate = gate();
    let mut commands = vec![start(A, release(1, NEW))];
    let abandoned = loop {
        let outcome = step(&mut gate, &mut world, std::mem::take(&mut commands));
        let [action] = outcome.admitted[..] else {
            panic!("{outcome:?}");
        };
        if admitted_pairs(&outcome) == [(2, 2)] {
            break action;
        }
        world.complete(&action);
    };
    let abandon = Command::Abandon { id: abandoned.id };
    let held = step(&mut gate, &mut world, vec![abandon]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&held), []);
    assert_eq!(flying(&gate, &mut world), (vec![2], 0));
    let waiting = (State::Verifying, Some(Reason::HostCap));
    for status in [
        None,
        Some(ExitStatus::Draining),
        Some(ExitStatus::Withdrawn),
    ] {
        if let Some(status) = status {
            world.entry(2).exit = exit(abandoned.id, status);
        }
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!((read.state, read.reason), waiting, "{status:?}");
        assert_eq!(flying(&gate, &mut world), (vec![2], 0), "{status:?}");
        assert_eq!(read.abandoned, [abandoned], "{status:?}");
    }
    world.complete(&abandoned);
    world.entry(2).serving = Some(Serving::Recovering);
    let held = (State::Verifying, Some(Reason::Busy));
    for _ in 0..2 {
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!((read.state, read.reason), held, "recovering");
        assert_eq!(admitted_pairs(&read), [], "recovering");
        assert_eq!(flying(&gate, &mut world), (vec![2], 0), "recovering");
        assert_eq!(read.abandoned, [abandoned], "recovering");
    }
    world.entry(2).serving = Some(Serving::Serving);
    let returned = step(&mut gate, &mut world, Vec::new());
    assert_eq!(returned.abandoned, []);
    assert_eq!(admitted_pairs(&returned), [(2, 2)]);
    assert_eq!(returned.admitted[0].shard.2, abandoned.shard.2 + 1);
}

#[test]
fn a_rollback_behind_an_abandon_is_installed_and_restarts_the_held_host_only_behind_the_end() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let action = first.admitted[0];
    world.later(20);
    let rollback = Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: 1_000_000_000,
        },
        release: release(2, OLD),
    };
    let abandon = Command::Abandon { id: action.id };
    let both = tick(&mut gate, &mut world, vec![abandon, rollback]);
    assert_eq!(both.decisions, [Decision::Accepted, Decision::Accepted]);
    let waiting = (State::Verifying, Some(Reason::Busy), Vec::new());
    assert_eq!((both.state, both.reason, admitted_pairs(&both)), waiting);
    for _ in 0..3 {
        world.later(20);
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((held.state, held.reason, admitted_pairs(&held)), waiting);
        assert_eq!(held.abandoned, [action]);
    }
    cancel_resumed(&mut world, &action);
    world.later(20);
    let freed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&freed), [(1, 1)]);
    assert_eq!(freed.admitted[0].release(), Some(2));
    assert_eq!(freed.admitted[0].shard, action.shard);
    assert_ne!(freed.admitted[0].id, action.id);
    assert_eq!(freed.abandoned, []);
}

#[test]
fn an_exit_at_another_tenure_than_a_row_s_own_is_no_exit_of_that_row_or_of_its_cancel_request() {
    let mut world = solo();
    let mut gate = gate_with(2, 2);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let restart = first.admitted[0];
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&restart);
    tick(&mut gate, &mut world, Vec::new());
    assert!(gate.unreleased().all(|action| action.id != restart.id));
    let (_, before) = flying(&gate, &mut world);
    world.entry(1).exit = exit(restart.id, ExitStatus::Draining);
    let (_, later) = flying(&gate, &mut world);
    assert_eq!(later, before + 1);
    let (_, generation, attempts) = restart.shard;
    let admitted = ActivatedEpoch::new(attempts * 2).unwrap();
    world.entry(1).tenure = Some((generation, admitted));
    assert_eq!(flying(&gate, &mut world).1, before);

    let (mut gate, mut world, handoff) = abandoned_handoff();
    cancel_resumed(&mut world, &handoff);
    world.later(20);
    let ended = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(ended.abandoned, []);
    assert_eq!(flying(&gate, &mut world).1, 0);
    cancel_received(&mut world, &handoff);
    assert_eq!(flying(&gate, &mut world).1, 0);
    world.entry(handoff.shard.0.get()).tenure = tenure(&handoff, 0, 1);
    assert_eq!(gate.handover().abandoned(), [handoff]);
    assert_eq!(flying(&gate, &mut world).1, 1);
}

/// The admitted tenure of `action`, moved by `generations` and by `attempts`.
fn tenure(
    action: &Action,
    generations: i64,
    attempts: i32,
) -> Option<(ShardGeneration, ActivatedEpoch)> {
    let (_, generation, admitted) = action.shard;
    let generation = generation.get().checked_add_signed(generations);
    let count = admitted.checked_add_signed(attempts);
    Some((
        ShardGeneration::new(generation.unwrap()).unwrap(),
        ActivatedEpoch::new(count.unwrap() * 2).unwrap(),
    ))
}

/// The moves of [`tenure`] to a tenure beside the admitted one: one attempt above it, one attempt below it, and one
/// generation below it at the admitted attempts.
const BESIDE: [(i64, i32); 3] = [(0, 1), (0, -1), (-1, 0)];

#[test]
fn a_withdrawal_on_an_entry_at_another_tenure_is_no_handling_of_a_transfer() {
    let rows = [SCHEMA, 9].map(|schema| BESIDE.map(|at| (schema, at)));
    for (schema, at @ (generations, attempts)) in rows.into_iter().flatten() {
        let mut world = reporting(schema);
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        make_readable(&mut world);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        world.complete(&action);
        world.departed[0].1.tenure = tenure(&action, generations, attempts);
        make_readable(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        let kept = (gate.unreleased().count(), gate.halt());
        assert_eq!(kept, (1, None), "schema {schema}, {at:?}");
        world.departed[0].1.tenure = tenure(&action, 0, 0);
        world.later(20);
        make_readable(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.unreleased().count(), 0, "schema {schema}, {at:?}");
    }
}

#[test]
fn a_refusal_on_an_entry_at_another_tenure_is_no_refusal_of_a_transfer() {
    let rows = BESIDE.map(|at| (at, (0, None)));
    let admitted = ((0, 0), (1, Some(Reason::Takeover)));
    let rows = || rows.into_iter().chain([admitted]);
    let rows = [SCHEMA, 9].map(|schema| rows().map(move |row| (schema, row)));
    for (schema, (at @ (generations, attempts), completed)) in rows.into_iter().flatten() {
        let mut world = reporting(schema);
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        make_readable(&mut world);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        let owned = world.entries[&action.shard.0];
        let refused = VolumeEntry {
            tenure: tenure(&action, generations, attempts),
            exit: exit(action.id, ExitStatus::Restarting(Restart::TransferRefused)),
            ..owned
        };
        world.entries.insert(action.shard.0, refused);
        world.later(20);
        make_readable(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        let reported = (gate.unreleased().count(), gate.halt());
        assert_eq!(reported, (1, None), "schema {schema}, {at:?}");
        world.entries.insert(action.shard.0, owned);
        world.later(20);
        world.complete(&action);
        make_readable(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        let read = (gate.unreleased().count(), gate.halt());
        assert_eq!(read, completed, "schema {schema}, {at:?}");
    }
}

#[test]
fn a_resume_on_an_entry_at_another_tenure_is_no_resume_of_a_restart() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let restart = first.admitted[0];
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.entry(1).exit = exit(restart.id, resumed());
    world.entry(1).tenure = tenure(&restart, 0, 1);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert!(!gate.resumed(restart.id));
    world.entry(1).tenure = tenure(&restart, 0, 0);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert!(gate.resumed(restart.id));
}

#[test]
fn a_successor_holds_no_slot_for_an_abandoned_action_whose_end_its_predecessor_read() {
    let (mut gate, mut world, action) = abandoned_handoff();
    cancel_resumed(&mut world, &action);
    world.later(20);
    let read = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read.abandoned, []);
    world.entry(1).exit = None;
    let mut successor = Gate::new(bounds());
    let rebuilt = successor.rebuild([], [], gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(successor.handover().abandoned(), [action]);
    world.later(20);
    let first = tick(&mut successor, &mut world, Vec::new());
    assert_eq!(first.abandoned, []);
    assert_eq!(flying(&successor, &mut world), (vec![], 0));
}

#[test]
fn a_host_move_of_an_abandoned_transfer_s_target_is_refused_busy_until_the_end_is_read() {
    let mut world = World::new();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 1);
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    assert_eq!(action.kind, ActionKind::Transfer { target: host(3) });
    world.later(20);
    let abandon = Command::Abandon { id: action.id };
    tick(&mut gate, &mut world, vec![abandon]);
    let moved = Command::HostMove {
        host: host(3),
        id: MoveId::new([7; 16]),
    };
    world.later(20);
    let held = tick(&mut gate, &mut world, vec![moved.clone()]);
    assert_eq!(held.decisions, [Decision::Refused(Reason::Busy)]);
    cancel_resumed(&mut world, &action);
    world.later(20);
    let freed = tick(&mut gate, &mut world, vec![moved]);
    assert_eq!(freed.decisions, [Decision::Accepted]);
}

const SPACING: u64 = 500;

fn instance_terminated(world: &mut World, action: &Action) {
    world.terminated.push(action.host);
}

fn another_instance_terminated(world: &mut World, action: &Action) {
    world.terminated.push(host(action.host.get() + 1));
}

fn instance_terminated_beside_an_unread_record(world: &mut World, action: &Action) {
    instance_terminated(world, action);
    record_unread(world, action);
}

fn abandoned_rows(gate: &Gate, world: &mut World, outcome: &TickOutcome) -> usize {
    let pair = (outcome.state, outcome.reason);
    let reading = gate.reading(pair, outcome.hold_alarm, Some(&world.observation()));
    reading.abandoned_rows
}

fn removed_ahead_of_any_end() -> (Gate, World, Action) {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, SPACING, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    world.later(SPACING);
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    let abandon = Command::Abandon { id: action.id };
    tick(&mut gate, &mut world, vec![abandon]);
    world.records.remove(&shard(1));
    world.entries.remove(&shard(1));
    world.directory += 1;
    world.later(20);
    let removal = Command::Removed {
        shard: shard(1),
        directory: world.directory,
    };
    let removed = tick(&mut gate, &mut world, vec![removal]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(removed.abandoned, [action]);
    (gate, world, action)
}

#[test]
fn an_abandoned_action_of_a_removed_shard_leaves_the_flight_by_a_terminated_instance_or_a_resumed_operation()
 {
    let ends: [(&str, Written); 3] = [
        ("the host's instance terminated", instance_terminated),
        ("the cancel request resumed", cancel_resumed),
        ("the abandoned operation resumed", operation_resumed),
    ];
    for (name, end) in ends {
        let (mut gate, mut world, action) = removed_ahead_of_any_end();
        while world.now_us <= action.admitted_us + 2 * SPACING {
            world.later(100);
            let held = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(flying(&gate, &mut world), (vec![1], 1), "{name}");
            assert_eq!(held.abandoned, [action], "{name}");
            assert_eq!(abandoned_rows(&gate, &mut world, &held), 1, "{name}");
        }
        world.later(2 * bounds().progress_us());
        let late = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![1], 1), "{name}");
        assert_eq!(late.abandoned, [action], "{name}");
        assert_eq!(abandoned_rows(&gate, &mut world, &late), 1, "{name}");
        end(&mut world, &action);
        world.later(20);
        let freed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![], 0), "{name}");
        assert_eq!(freed.abandoned, [], "{name}");
        assert_eq!(abandoned_rows(&gate, &mut world, &freed), 0, "{name}");
    }
}

#[test]
fn a_terminated_instance_of_another_host_ends_no_abandoned_action_of_a_removed_shard() {
    let (mut gate, mut world, action) = removed_ahead_of_any_end();
    another_instance_terminated(&mut world, &action);
    world.later(SPACING);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(flying(&gate, &mut world), (vec![1], 1));
    assert_eq!(held.abandoned, [action]);
    assert_eq!(abandoned_rows(&gate, &mut world, &held), 1);
}

#[test]
fn a_request_that_ended_by_its_host_s_terminated_instance_leaves_the_flight_under_its_exit_in_a_held_report()
 {
    let (mut gate, mut world, action) = removed_ahead_of_any_end();
    let draining = VolumeEntry {
        volume: action.volume,
        shard: action.shard.0,
        tenure: tenure(&action, 0, 0),
        exit: exit(action.id, ExitStatus::Draining),
        volume_state: Some(crate::failover::records::VolumeState::Retired),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    world.departed.push((action.host, draining));
    world.hosts.get_mut(&action.host).unwrap().fresh = false;
    world.later(20);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(held.abandoned, [action]);
    assert_eq!(flying(&gate, &mut world), (vec![1], 1));
    instance_terminated(&mut world, &action);
    world.later(20);
    let freed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(freed.abandoned, []);
    assert_eq!(flying(&gate, &mut world), (vec![], 0));
    world.terminated.clear();
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(flying(&gate, &mut world), (vec![], 0));
    let heir = super::handover::successor(&gate, &world);
    assert_eq!(flying(&heir, &mut world), (vec![], 0));
    let other = VolumeEntry {
        exit: exit(operation(0x55), ExitStatus::Draining),
        ..draining
    };
    world.departed.push((action.host, other));
    assert_eq!(flying(&gate, &mut world), (vec![1], 1));
}
