//! [`Gate::host_moves`] tracks moves outside the gate that the gate accepts through [`Command::HostMove`].

use super::complete::removal;
use super::gate::{admitted_pairs, tick};
use super::handover::canary_on_basic;
use super::rules::{gate_with, handoff, logged, retried};
use super::*;

pub(super) fn ownerless() -> World {
    let mut world = World::new();
    world.records.remove(&shard(4));
    let owned = |number| (world.records.values()).any(|record| record.owner == host(number));
    assert!(!owned(4) && owned(1) && owned(2) && owned(3));
    world
}

fn moves(gate: &Gate) -> Vec<(u64, Option<u64>)> {
    (evidence(gate).into_iter())
        .map(|(host, read_us, _)| (host, read_us))
        .collect()
}

/// Each standing move's host, stamp and `current` flag. A move reads `current` only beside a stamp.
fn evidence(gate: &Gate) -> Vec<(u64, Option<u64>, bool)> {
    (gate.host_moves())
        .map(|held| {
            assert!(!held.current || held.read_us.is_some(), "{held:?}");
            assert!(held.refusal.is_none() || held.current, "{held:?}");
            (held.host.get(), held.read_us, held.current)
        })
        .collect()
}

fn starts(gate: &Gate) -> Vec<(u64, bool, Option<Reason>)> {
    (gate.host_moves())
        .map(|held| (held.host.get(), held.current, held.refusal))
        .collect()
}

/// The identity the cases give the one move of host `number` they record.
fn first(number: u64) -> MoveId {
    MoveId::new([number as u8; 16])
}

pub(super) fn host_move(number: u64) -> Command {
    host_move_as(number, first(number))
}

fn host_moved(number: u64) -> Command {
    host_moved_as(number, first(number))
}

fn host_move_as(number: u64, id: MoveId) -> Command {
    let host = host(number);
    Command::HostMove { host, id }
}

fn host_moved_as(number: u64, id: MoveId) -> Command {
    let host = host(number);
    Command::HostMoved { host, id }
}

/// The gate refuses the shard 5 handoff with `Reason::HostMove` while host 4's move stands, and admits it on the
/// tick that processes `HostMoved` for host 4.
#[test]
fn a_handoff_onto_a_host_under_a_move_outside_the_gate_is_refused_until_the_move_ends() {
    let mut world = ownerless();
    assert_eq!(world.records[&shard(5)].standby, Some(host(4)));
    let mut gate = gate();
    let first = handoff(&world, 5, 7);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4), first]);
    let refused = Decision::Refused(Reason::HostMove);
    assert_eq!(recorded.decisions, [Decision::Accepted, refused]);
    assert_eq!(recorded.admitted, []);
    assert_eq!(moves(&gate), [(4, Some(1_000))]);
    world.later(1);
    let second = handoff(&world, 5, 8);
    let standing = tick(&mut gate, &mut world, vec![second]);
    assert_eq!(standing.decisions, [refused]);
    assert_eq!(standing.admitted, []);
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    let third = handoff(&world, 5, 9);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4), third]);
    assert!(matches!(
        ended.decisions[..],
        [Decision::Accepted, Decision::Admitted(_)]
    ));
    assert_eq!(admitted_pairs(&ended), [(1, 5)]);
    assert_eq!(moves(&gate), []);
}

#[test]
fn a_host_move_is_refused_for_an_owner_and_for_a_host_the_view_does_not_list() {
    let mut world = ownerless();
    let mut gate = gate();
    let commands = vec![host_move(1), host_move(9), host_move(4)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(
        outcome.decisions,
        [
            Decision::Refused(Reason::Owns),
            Decision::Refused(Reason::Unknown),
            Decision::Accepted
        ]
    );
    assert_eq!(moves(&gate), [(4, Some(1_000))]);
}

/// A view without an inventory of the zone's shard records lists the directory's shards alone. The gate refuses a
/// move on it `Inventory`, behind `Owns` for a host a listed record names owner, and leaves a standing move's stamp
/// at its last tick with the inventory. A listed record that names the host owner lapses the move on such a view.
#[test]
fn a_host_move_is_refused_and_a_standing_move_keeps_its_stamp_on_a_view_without_an_inventory() {
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    world.inputs.inventory = false;
    let commands = vec![host_move(4), host_move(1)];
    let unseen = tick(&mut gate, &mut world, commands);
    let (inventory, owns) = (Reason::Inventory, Reason::Owns);
    assert_eq!(
        unseen.decisions,
        [Decision::Refused(inventory), Decision::Refused(owns)]
    );
    assert_eq!(evidence(&gate), []);
    world.later(1);
    world.inputs.inventory = true;
    let recorded = tick(&mut gate, &mut world, vec![host_move(4), host_move(3)]);
    assert_eq!(recorded.decisions, [Decision::Accepted, Decision::Accepted]);
    let both = [(3, Some(1_001), true), (4, Some(1_001), true)];
    let neither = [(3, Some(1_001), false), (4, Some(1_001), false)];
    assert_eq!(evidence(&gate), both);
    assert_eq!(starts(&gate), [(3, true, None), (4, true, None)]);
    world.inputs.inventory = false;
    let repeated = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(repeated.decisions, [Decision::Accepted]);
    assert_eq!(world.now_us, 1_001);
    assert_eq!(evidence(&gate), neither);
    world.inputs.inventory = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), both);
    gate.unobserved(world.now_us);
    assert_eq!(evidence(&gate), neither);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), both);
    world.later(1);
    world.inputs.inventory = false;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), neither);
    world.later(1);
    gate.unobserved(world.now_us);
    assert_eq!(evidence(&gate), neither);
    world.put(shard_record(2, 4, Some(2)));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), [(3, Some(1_001), false), (4, None, false)]);
    world.later(1);
    world.inputs.inventory = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), [(3, Some(1_004), true), (4, None, false)]);
}

#[test]
fn a_host_move_is_refused_while_a_transfer_onto_its_host_is_unreleased() {
    let mut world = ownerless();
    let mut gate = gate();
    let command = handoff(&world, 5, 7);
    let batch = tick(&mut gate, &mut world, vec![command, host_move(4)]);
    let busy = Decision::Refused(Reason::Busy);
    assert!(matches!(batch.decisions[..], [Decision::Admitted(_), refused] if refused == busy));
    assert_eq!(admitted_pairs(&batch), [(1, 5)]);
    world.later(1);
    let later = tick(&mut gate, &mut world, vec![host_move(4), host_move(3)]);
    assert_eq!(later.decisions, [busy, Decision::Refused(Reason::Owns)]);
    assert_eq!(moves(&gate), []);
    world.later(1);
    let held = *gate.unreleased().next().unwrap();
    let id = held.id;
    resumed_in_place(&mut world, &held, id);
    let freed = tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id }, host_move(4)],
    );
    assert_eq!(freed.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(moves(&gate), [(4, Some(1_002))]);
}

#[test]
fn a_host_move_is_refused_while_a_restored_action_holds_its_host() {
    let row = logged(&World::new(), 3, 4);
    assert_eq!(row.host, host(4));
    let mut world = ownerless();
    let mut gate = Gate::new(bounds());
    gate.rebuild([row], [], None, world.now_us).unwrap();
    let held = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(held.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(moves(&gate), []);
    world.later(1);
    resumed_in_place(&mut world, &row, row.id);
    let freed = tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: row.id }, host_move(4)],
    );
    assert_eq!(freed.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(moves(&gate), [(4, Some(1_001))]);
}

#[test]
fn a_host_move_is_refused_while_an_owner_it_stands_by_for_is_in_flight_or_its_own_report_shows_an_exit_or_roll()
 {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Decision); 6] = [
        (
            "an exit in progress on shard 5, which names host 4 standby",
            |world| world.entry(5).exit = exit(operation(9), ExitStatus::Draining),
            Decision::Refused(Reason::OwnerInFlight),
        ),
        (
            "an exit that has ended on shard 5",
            |world| world.entry(5).exit = exit(operation(9), ExitStatus::Exited),
            Decision::Accepted,
        ),
        (
            "an exit in progress on shard 3, whose owner holds no shard that names host 4 standby",
            |world| world.entry(3).exit = exit(operation(9), ExitStatus::Draining),
            Decision::Accepted,
        ),
        (
            "an exit in progress in host 4's own report",
            |world| {
                let mut left = world.entries[&shard(4)];
                left.exit = exit(operation(9), ExitStatus::Draining);
                world.departed.push((host(4), left));
            },
            Decision::Refused(Reason::Busy),
        ),
        (
            "an active roll in host 4's own report",
            |world| {
                let mut left = world.entries[&shard(4)];
                left.roll_active = Some(true);
                world.departed.push((host(4), left));
            },
            Decision::Refused(Reason::Busy),
        ),
        (
            "an entry of host 4's own report with neither",
            |world| {
                let left = world.entries[&shard(4)];
                world.departed.push((host(4), left));
            },
            Decision::Accepted,
        ),
    ];
    for (name, spoil, decision) in cases {
        let mut world = ownerless();
        let mut gate = gate_with(2, 2);
        spoil(&mut world);
        let outcome = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(outcome.decisions, [decision], "{name}");
        let standing = decision == Decision::Accepted;
        assert_eq!(moves(&gate).len(), usize::from(standing), "{name}");
    }
}

/// Host 4 stands by for shard 2 of host 2 and shard 5 of host 1. Its move is refused while either owner's report
/// is stale, either owner's entry is not serving, or either owner reports a roll due, as the gate's restart of a
/// standby host is, and records no move. An entry whose phase is parked or held is not serving, whatever serving
/// state the tenure's last turn left in it. A move that stands answers its repeat `Accepted` beside such an owner.
#[test]
fn a_host_move_is_refused_while_an_owner_it_stands_by_for_is_stale_not_serving_or_due_to_roll() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 8] = [
        (
            "the report of shard 2's owner is stale",
            |world| world.hosts.get_mut(&host(2)).unwrap().fresh = false,
            Reason::Stale,
        ),
        (
            "the report of shard 5's owner is stale",
            |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false,
            Reason::Stale,
        ),
        (
            "shard 2's owner entry reads withdrawn",
            |world| world.entry(2).serving = Some(Serving::Withdrawn),
            Reason::OwnerNotServing,
        ),
        (
            "shard 5's owner entry withholds",
            |world| world.entry(5).withheld = true,
            Reason::OwnerNotServing,
        ),
        (
            "shard 2's owner entry reads serving under the phase parked",
            |world| world.entry(2).phase = Some(Phase::Parked),
            Reason::OwnerNotServing,
        ),
        (
            "shard 5's owner entry reads serving under the phase held",
            |world| world.entry(5).phase = Some(Phase::Held),
            Reason::OwnerNotServing,
        ),
        (
            "shard 2's owner reports a roll due and none active",
            |world| world.entry(2).roll_due = Some(true),
            Reason::Roll,
        ),
        (
            "shard 5's owner reports a roll due and none active",
            |world| world.entry(5).roll_due = Some(true),
            Reason::Roll,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = ownerless();
        let mut gate = gate_with(2, 2);
        spoil(&mut world);
        assert_eq!(world.entry(2).roll_active, None, "{name}");
        let refused = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(refused.decisions, [Decision::Refused(reason)], "{name}");
        assert_eq!(moves(&gate), [], "{name}");
        let mut healthy = ownerless();
        healthy.now_us = world.now_us + 1;
        let recorded = tick(&mut gate, &mut healthy, vec![host_move(4)]);
        assert_eq!(recorded.decisions, [Decision::Accepted], "{name}");
        world.now_us = healthy.now_us + 1;
        let repeated = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(repeated.decisions, [Decision::Accepted], "{name}");
        assert_eq!(moves(&gate).len(), 1, "{name}");
    }
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    world.entry(3).roll_due = Some(true);
    let other = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(other.decisions, [Decision::Accepted]);
}

#[test]
fn a_host_move_is_refused_while_an_unreleased_restart_holds_an_owner_it_stands_by_for() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&started), [(1, 1)]);
    world.later(1);
    let commands = vec![host_move(4), host_move(3)];
    let refused = tick(&mut gate, &mut world, commands);
    assert_eq!(
        refused.decisions,
        [
            Decision::Refused(Reason::OwnerInFlight),
            Decision::Refused(Reason::Owns)
        ]
    );
    assert_eq!(moves(&gate), []);
    world.complete(&started.admitted[0]);
    world.later(10);
    let between = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(
        between.decisions,
        [Decision::Refused(Reason::OwnerInFlight)]
    );
    assert_eq!(admitted_pairs(&between), [(1, 5)]);
    world.complete(&between.admitted[0]);
    world.later(10);
    let released = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(released.decisions, [Decision::Accepted]);
    assert_eq!(
        (released.state, released.reason),
        (State::Held, Some(Reason::StandbyInFlight))
    );
    assert_eq!(released.admitted, []);
    assert_eq!(moves(&gate), [(4, Some(world.now_us))]);
}

#[test]
fn a_host_under_a_move_counts_in_the_flight_and_a_full_host_cap_refuses_a_move() {
    let mut world = ownerless();
    let mut gate = gate();
    let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.transfers), (vec![host(4)], 0));
    tick(&mut gate, &mut world, vec![host_moved(4)]);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.transfers), (Vec::new(), 0));
    world.entry(3).exit = exit(operation(9), ExitStatus::Draining);
    let second = host_move_as(4, MoveId::new([9; 16]));
    let full = tick(&mut gate, &mut world, vec![second]);
    assert_eq!(full.decisions, [Decision::Refused(Reason::HostCap)]);
    assert_eq!(moves(&gate), []);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.transfers), (vec![host(3)], 1));
}

#[test]
fn the_wave_admits_no_restart_of_an_owner_whose_standby_is_under_a_move() {
    let mut world = ownerless();
    let standbys = |number| world.records[&shard(number)].standby;
    assert_eq!((standbys(2), standbys(5)), (Some(host(4)), Some(host(4))));
    let mut gate = gate_with(2, 2);
    let commands = vec![host_move(4), start(A, release(1, NEW))];
    let held = tick(&mut gate, &mut world, commands);
    assert_eq!(held.decisions, [Decision::Accepted, Decision::Accepted]);
    let partner = (State::Held, Some(Reason::StandbyInFlight));
    assert_eq!((held.state, held.reason), partner);
    assert_eq!(held.admitted, []);
    world.later(1);
    let still = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((still.state, still.reason), partner);
    assert_eq!(still.admitted, []);
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!((ended.state, ended.reason), (State::Admitting, None));
    assert_eq!(admitted_pairs(&ended), [(1, 1)]);
}

#[test]
fn a_host_under_a_move_takes_a_place_under_the_host_cap_until_its_move_ends() {
    let mut world = ownerless();
    assert_eq!(world.records[&shard(3)].standby, Some(host(1)));
    let mut gate = gate();
    let first = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let commands = vec![host_move(4), start(B, first)];
    let waiting = tick(&mut gate, &mut world, commands);
    assert_eq!(waiting.decisions, [Decision::Accepted, Decision::Accepted]);
    let capped = (State::Verifying, Some(Reason::HostCap));
    assert_eq!((waiting.state, waiting.reason), capped);
    assert_eq!(waiting.admitted, []);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!((ended.state, ended.reason), (State::Admitting, None));
    assert_eq!(admitted_pairs(&ended), [(3, 3)]);
}

#[test]
fn a_tick_beside_a_standing_move_reads_no_reason_of_the_move() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let first = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let mut read: Vec<(State, Option<Reason>)> = Vec::new();
    let mut decided: Vec<Decision> = Vec::new();
    let started = tick(&mut gate, &mut world, vec![start(B, first)]);
    assert_eq!(admitted_pairs(&started), [(3, 3)]);
    read.push((started.state, started.reason));
    world.later(1);
    let command = handoff(&world, 5, 7);
    let commands = vec![host_move(4), host_move(1), command];
    let moved = tick(&mut gate, &mut world, commands);
    assert_eq!(moves(&gate), [(4, Some(world.now_us))]);
    read.push((moved.state, moved.reason));
    decided.extend(moved.decisions);
    world.entry(3).exit = exit(started.admitted[0].id, resumed());
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    read.push((resumed_in_place.state, resumed_in_place.reason));
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(3, 3)]);
    read.push((retried.state, retried.reason));
    world.later(1);
    world.inputs.store = false;
    let held = tick(&mut gate, &mut world, Vec::new());
    read.push((held.state, held.reason));
    let unobserved = gate.unobserved(world.now_us);
    read.push((unobserved.state, unobserved.reason));
    assert_eq!(
        read,
        [
            (State::Admitting, None),
            (State::Verifying, None),
            (State::Held, Some(Reason::Resumed)),
            (State::Admitting, None),
            (State::Held, Some(Reason::Store)),
            (State::Held, Some(Reason::Store)),
        ]
    );
    assert_eq!(
        decided,
        [
            Decision::Accepted,
            Decision::Refused(Reason::Owns),
            Decision::Refused(Reason::HostMove),
        ]
    );
    assert_eq!(moves(&gate).len(), 1);
}

#[test]
fn a_retry_waits_busy_while_its_host_or_its_transfer_s_target_stands_under_a_move() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let wave = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let started = tick(&mut gate, &mut world, vec![start(B, wave)]);
    assert_eq!(admitted_pairs(&started), [(3, 3)]);
    world.entry(3).exit = exit(started.admitted[0].id, resumed());
    let listed = [(host(3), first(3))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(waiting.admitted, []);
    assert_eq!(waiting.reason, Some(Reason::Busy));
    world.later(1);
    let retried = tick(&mut gate, &mut world, vec![host_moved(3)]);
    assert_eq!(admitted_pairs(&retried), [(3, 3)]);

    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 5, 7);
    let handed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&handed), [(1, 5)]);
    world.entry(5).exit = exit(handed.admitted[0].id, resumed());
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(waiting.admitted, []);
    assert_eq!(waiting.reason, Some(Reason::Busy));
    world.later(1);
    let retried = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(admitted_pairs(&retried), [(1, 5)]);
}

#[test]
fn a_host_move_waits_out_the_rebuild_the_zone_holds_a_standing_halt_input_and_a_latched_halt() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 8] = [
        (
            "warm-up",
            |world| world.inputs.warming = true,
            Reason::Rebuilding,
        ),
        ("store", |world| world.inputs.store = false, Reason::Store),
        (
            "the store alarm",
            |world| world.inputs.store_alarm = true,
            Reason::StoreRegression,
        ),
        (
            "listings",
            |world| world.inputs.control_plane = false,
            Reason::ControlPlane,
        ),
        (
            "the operator's hold",
            |world| world.inputs.operator = true,
            Reason::OperatorHold,
        ),
        ("hosts", |world| world.inputs.hosts = true, Reason::Hosts),
        (
            "designation",
            |world| world.inputs.designating = true,
            Reason::Enrolling,
        ),
        (
            "held replacement",
            |world| {
                let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
            Reason::ReplacementHeld,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = ownerless();
        let mut gate = gate();
        spoil(&mut world);
        let outcome = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(outcome.decisions, [Decision::Refused(reason)], "{name}");
        assert_eq!(evidence(&gate), [], "{name}");
        assert_eq!(gate.flight(&world.observation()).hosts, [], "{name}");
        let mut clear = ownerless();
        clear.now_us = world.now_us + 1;
        let outcome = tick(&mut gate, &mut clear, vec![host_move(4)]);
        assert_eq!(outcome.decisions, [Decision::Accepted], "{name}");
        assert_eq!(evidence(&gate), [(4, Some(1_001), true)], "{name}");
    }
    let mut world = ownerless();
    let mut unrebuilt = Gate::new(bounds());
    let outcome = tick(&mut unrebuilt, &mut world, vec![host_move(4)]);
    assert_eq!(
        outcome.decisions,
        [Decision::Refused(Reason::Rebuilding)],
        "no rebuild"
    );
    assert_eq!(moves(&unrebuilt), []);
    let row = logged(&world, 3, 1);
    let mut halted = Gate::new(bounds());
    halted.rebuild([row], [], None, world.now_us).unwrap();
    world.later(10_001);
    let latched = tick(&mut halted, &mut world, Vec::new());
    assert_eq!(
        (latched.state, latched.reason),
        (State::Halted, Some(Reason::ProgressUnverified))
    );
    world.later(1);
    let outcome = tick(&mut halted, &mut world, vec![host_move(4)]);
    assert_eq!(
        outcome.decisions,
        [Decision::Refused(Reason::Halted)],
        "latched halt"
    );
    assert_eq!(moves(&halted), []);
}

#[test]
fn a_repeated_host_move_and_every_host_moved_answer_accepted() {
    let mut world = ownerless();
    let mut gate = gate();
    let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    world.later(7);
    world.inputs.store = false;
    let repeated = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(repeated.decisions, [Decision::Accepted]);
    assert_eq!(moves(&gate), [(4, Some(1_000))]);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4), host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(moves(&gate), []);
    let second = MoveId::new([9; 16]);
    let again = tick(&mut gate, &mut world, vec![host_move_as(4, second)]);
    assert_eq!(again.decisions, [Decision::Refused(Reason::Store)]);
    assert_eq!(moves(&gate), []);
}

/// Host 4 moves twice, under the identities `a` and then `b`. A copy of the first move's `HostMove` that follows its
/// `HostMoved` records no move. A copy of the first move's `HostMoved` beside the second move leaves that move
/// standing, so the shard 5 handoff, whose record names host 4 standby, stays refused until the `HostMoved` of `b`.
#[test]
fn a_copy_of_an_ended_move_s_commands_neither_records_nor_ends_a_move_of_its_host() {
    let mut world = ownerless();
    let mut gate = gate();
    let (a, b) = (MoveId::new([1; 16]), MoveId::new([2; 16]));
    let listed = |gate: &Gate| -> Vec<(u64, MoveId)> {
        (gate.host_moves())
            .map(|held| (held.host.get(), held.id))
            .collect()
    };
    let unknown = Decision::Refused(Reason::Unknown);
    let commands = vec![host_move_as(4, a), host_move_as(4, a), host_move_as(4, b)];
    let recorded = tick(&mut gate, &mut world, commands);
    let other = Decision::Refused(Reason::HostMove);
    assert_eq!(
        recorded.decisions,
        [Decision::Accepted, Decision::Accepted, other]
    );
    assert_eq!(listed(&gate), [(4, a)]);
    world.later(1);
    let commands = vec![host_moved_as(4, b), host_moved_as(4, a), host_move_as(4, a)];
    let ended = tick(&mut gate, &mut world, commands);
    assert_eq!(ended.decisions, [unknown, Decision::Accepted, unknown]);
    assert_eq!(listed(&gate), []);
    world.later(1);
    let late = tick(&mut gate, &mut world, vec![host_move_as(4, a)]);
    assert_eq!(late.decisions, [unknown]);
    assert_eq!(listed(&gate), []);
    world.later(1);
    let command = handoff(&world, 5, 7);
    let commands = vec![host_move_as(4, b), host_moved_as(4, a), command];
    let replayed = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::HostMove);
    assert_eq!(replayed.decisions, [Decision::Accepted, unknown, refused]);
    assert_eq!(replayed.admitted, []);
    assert_eq!(listed(&gate), [(4, b)]);
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    let command = handoff(&world, 5, 8);
    let commands = vec![
        host_moved_as(4, b),
        host_moved_as(4, b),
        host_move_as(4, a),
        command,
    ];
    let freed = tick(&mut gate, &mut world, commands);
    assert_eq!(
        freed.decisions[..3],
        [Decision::Accepted, Decision::Accepted, unknown]
    );
    assert!(matches!(freed.decisions[3..], [Decision::Admitted(_)]));
    assert_eq!(admitted_pairs(&freed), [(1, 5)]);
    assert_eq!(listed(&gate), []);
    world.later(1);
    let commands = vec![host_move_as(4, a), host_move_as(4, b)];
    let stale = tick(&mut gate, &mut world, commands);
    assert_eq!(stale.decisions, [unknown, unknown]);
    assert_eq!(listed(&gate), []);
}

#[test]
fn a_tick_stamps_a_standing_move_only_when_its_store_reads_are_whole() {
    let mut world = ownerless();
    let mut gate = gate();
    tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(evidence(&gate), [(4, Some(1_000), true)]);
    assert_eq!(starts(&gate), [(4, true, None)]);
    world.later(5);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), [(4, Some(1_005), true)]);
    assert_eq!(starts(&gate), [(4, true, None)]);
    world.later(5);
    world.inputs.store = false;
    world.unread.push(shard(2));
    let partial = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(partial.reason, Some(Reason::Store));
    assert_eq!(evidence(&gate), [(4, Some(1_005), false)]);
    world.later(5);
    let unobserved = gate.unobserved(world.now_us);
    assert_eq!(unobserved.reason, Some(Reason::Store));
    assert_eq!(evidence(&gate), [(4, Some(1_005), false)]);
    world.later(5);
    world.inputs.store = true;
    world.unread.clear();
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), [(4, Some(1_020), true)]);
}

/// The test holds `now_us` at `1_000` to isolate changes in `current`: `read_us` cannot tell two ticks at one
/// time apart. Incomplete evidence clears `current` even when `read_us` equals `now_us`, also on a tick whose
/// repeated `HostMove` answers `Accepted`, and a whole tick at that time sets `current` again.
#[test]
fn a_tick_short_of_whole_evidence_at_the_stamp_s_own_time_clears_current_under_a_repeated_host_move()
 {
    type Spoil = fn(&mut Gate, &mut World) -> Vec<Decision>;
    let cases: [(&str, Spoil, &[Decision]); 4] = [
        (
            "no inventory",
            |gate, world| {
                world.inputs.inventory = false;
                tick(gate, world, vec![host_move(4)]).decisions
            },
            &[Decision::Accepted],
        ),
        (
            "an unread record",
            |gate, world| {
                world.inputs.store = false;
                world.unread.push(shard(2));
                tick(gate, world, vec![host_move(4)]).decisions
            },
            &[Decision::Accepted],
        ),
        (
            "the store alarm",
            |gate, world| {
                world.inputs.store_alarm = true;
                tick(gate, world, vec![host_move(4)]).decisions
            },
            &[Decision::Accepted],
        ),
        (
            "no observation",
            |gate, world| gate.unobserved(world.now_us).decisions,
            &[],
        ),
    ];
    for (name, spoil, decisions) in cases {
        let mut world = ownerless();
        let mut gate = gate();
        let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(recorded.decisions, [Decision::Accepted], "{name}");
        assert_eq!(evidence(&gate), [(4, Some(1_000), true)], "{name}");
        let whole = world.clone();
        let repeated = spoil(&mut gate, &mut world);
        assert_eq!(repeated, decisions, "{name}");
        assert_eq!(world.now_us, 1_000, "{name}");
        assert_eq!(evidence(&gate), [(4, Some(1_000), false)], "{name}");
        let mut world = whole;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(evidence(&gate), [(4, Some(1_000), true)], "{name}");
    }
}

/// A tick with `store_alarm` set keeps `read_us` at the earlier tick's time and sets `current` false. An idle
/// gate stays idle; a gate with an installed wave latches `StoreRegression`.
/// The next tick with the alarm clear stamps its own time.
#[test]
fn a_tick_with_the_store_alarm_stamps_no_move() {
    for engaged in [false, true] {
        let mut world = ownerless();
        let mut gate = gate_with(2, 2);
        let mut commands = vec![host_move(4)];
        if engaged {
            let wave = Release {
                colors: vec![B, A],
                ..release(1, NEW)
            };
            commands.push(start(B, wave));
        }
        let recorded = tick(&mut gate, &mut world, commands);
        assert_eq!(recorded.decisions[0], Decision::Accepted, "{engaged}");
        assert_eq!(evidence(&gate), [(4, Some(1_000), true)], "{engaged}");
        world.later(5);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut gate, &mut world, Vec::new());
        let halt = engaged.then_some(Reason::StoreRegression);
        assert_eq!(gate.halt(), halt, "{engaged}");
        assert_eq!(alarmed.admitted, [], "{engaged}");
        assert_eq!(evidence(&gate), [(4, Some(1_000), false)], "{engaged}");
        world.later(5);
        world.inputs.store_alarm = false;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(evidence(&gate), [(4, Some(1_010), true)], "{engaged}");
    }
}

/// `Gate::deliverable` reads `inputs.store_alarm` from the observation supplied at delivery time. The alarm rises
/// after the gate's last tick, so `gate.halt()` stays `None`.
#[test]
fn a_delivery_on_a_view_no_tick_read_is_refused_for_the_store_alarm_beside_a_standing_move() {
    let mut world = ownerless();
    world.records.remove(&shard(5));
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4), command]);
    assert!(
        matches!(
            recorded.decisions[..],
            [Decision::Accepted, Decision::Admitted(_)]
        ),
        "{:?}",
        recorded.decisions
    );
    let transfer = recorded.admitted[0].id;
    assert_eq!(evidence(&gate), [(4, Some(1_000), true)]);
    assert!(world.inputs.inventory);
    assert_eq!(gate.deliverable(transfer, &world.observation()), Ok(()));
    world.inputs.store_alarm = true;
    let alarmed = gate.deliverable(transfer, &world.observation());
    assert_eq!(alarmed, Err(Reason::StoreRegression));
    assert_eq!(gate.halt(), None);
    world.inputs.store_alarm = false;
    assert_eq!(gate.deliverable(transfer, &world.observation()), Ok(()));
}

/// Host 4 takes over shard 2 beside its standing move. The move lapses and stands: the host stays in the flight
/// and the shard 5 handoff, whose record names host 4 standby, is refused on the tick after, also once shard 2
/// reads its first owner again. The `HostMoved` ends the move and the same tick admits the handoff.
#[test]
fn a_tick_that_reads_the_host_as_an_owner_lapses_its_move_and_keeps_the_host_out_of_every_handoff()
{
    for whole in [true, false] {
        let mut world = ownerless();
        let mut gate = gate();
        tick(&mut gate, &mut world, vec![host_move(4), host_move(3)]);
        assert_eq!(moves(&gate), [(4, Some(1_000))], "{whole}");
        world.later(1);
        let taken = world.records[&shard(2)];
        world.records.get_mut(&shard(2)).unwrap().owner = host(4);
        world.records.get_mut(&shard(2)).unwrap().standby = Some(host(2));
        world.inputs.store = whole;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(moves(&gate), [(4, None)], "{whole}");
        world.later(1);
        world.inputs.store = true;
        let refused = Decision::Refused(Reason::HostMove);
        let command = handoff(&world, 5, 7);
        let lapsed = tick(&mut gate, &mut world, vec![host_move(4), command]);
        assert_eq!(lapsed.decisions, [Decision::Accepted, refused], "{whole}");
        assert_eq!(lapsed.admitted, [], "{whole}");
        assert_eq!(gate.flight(&world.observation()).hosts, [host(4)]);
        world.later(1);
        world.records.insert(shard(2), taken);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let command = handoff(&world, 5, 8);
        let ownerless_again = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(ownerless_again.decisions, [refused], "{whole}");
        assert_eq!(moves(&gate), [(4, None)], "{whole}");
        assert_eq!(gate.unreleased().count(), 0, "{whole}");
        world.later(1);
        let command = handoff(&world, 5, 9);
        let ended = tick(&mut gate, &mut world, vec![host_moved(4), command]);
        assert!(
            matches!(
                ended.decisions[..],
                [Decision::Accepted, Decision::Admitted(_)]
            ),
            "{whole}: {:?}",
            ended.decisions
        );
        assert_eq!(admitted_pairs(&ended), [(1, 5)], "{whole}");
        assert_eq!(moves(&gate), [], "{whole}");
    }
}

/// Host 4 owns shard 2 beside its lapsed move and is the one host of color B that owns a shard. The wave of that
/// color waits `Busy` and admits no restart of host 4 until the `HostMoved`.
#[test]
fn the_wave_admits_no_restart_of_a_host_under_a_lapsed_move_until_the_move_ends() {
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    tick(&mut gate, &mut world, vec![host_move(4)]);
    world.later(1);
    world.put(shard_record(2, 4, Some(2)));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(moves(&gate), [(4, None)]);
    world.later(1);
    let first = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let waiting = tick(&mut gate, &mut world, vec![start(B, first)]);
    assert_eq!(waiting.decisions, [Decision::Accepted]);
    let busy = (State::Verifying, Some(Reason::Busy));
    assert_eq!((waiting.state, waiting.reason), busy);
    assert_eq!(waiting.admitted, []);
    world.later(1);
    let still = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((still.state, still.reason), busy);
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!((ended.state, ended.reason), (State::Admitting, None));
    assert_eq!(admitted_pairs(&ended), [(4, 2)]);
}

/// Host 4 leaves the view beside its standing move and returns. The move lapses on the tick that does not list
/// the host and stays lapsed and standing once the view lists it again.
#[test]
fn a_tick_whose_view_no_longer_lists_the_host_lapses_its_move() {
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    let recorded = tick(&mut gate, &mut world, vec![host_move(3), host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(moves(&gate), [(3, Some(1_000)), (4, Some(1_000))]);
    world.later(1);
    let left = world.hosts.remove(&host(4)).unwrap();
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(moves(&gate), [(3, Some(1_001)), (4, None)]);
    world.later(1);
    world.hosts.insert(host(4), left);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(moves(&gate), [(3, Some(1_002)), (4, None)]);
    let flight = gate.flight(&world.observation());
    assert_eq!(flight.hosts, [host(3), host(4)]);
}

/// A rebuild restores a row beside two standing moves. The move of each host the row holds or targets lapses and
/// stands, and the gate delivers the row only after the `HostMoved` of each such move.
#[test]
fn a_rebuild_that_restores_a_row_or_a_move_lapses_each_move_the_gate_held_and_holds_the_row() {
    let full = World::new();
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(4) },
        ..logged(&world, 8, 5)
    };
    let restart = logged(&full, 6, 3);
    assert_eq!((transfer.host, restart.host), (host(1), host(3)));
    let stamp = Some(1_000);
    type Case<'a> = (&'a str, Vec<Action>, [(u64, Option<u64>); 2]);
    let owner = logged(&world, 7, 5);
    assert_eq!(owner.host, host(1));
    assert_eq!(world.records[&shard(5)].standby, Some(host(4)));
    let cases: [Case<'_>; 5] = [
        ("no row", Vec::new(), [(3, stamp), (4, stamp)]),
        (
            "a transfer onto host 4",
            vec![transfer],
            [(3, None), (4, None)],
        ),
        ("a restart of host 3", vec![restart], [(3, None), (4, None)]),
        (
            "a restart of the owner host 4 stands by for",
            vec![owner],
            [(3, None), (4, None)],
        ),
        ("both rows", vec![transfer, restart], [(3, None), (4, None)]),
    ];
    for (name, log, left) in cases {
        let mut gate = gate_with(2, 2);
        tick(&mut gate, &mut world, vec![host_move(3), host_move(4)]);
        assert_eq!(moves(&gate), [(3, stamp), (4, stamp)], "{name}");
        assert_eq!(
            gate.rebuild(log.clone(), [], None, world.now_us),
            Ok(()),
            "{name}"
        );
        assert_eq!(moves(&gate), left, "{name}");
        let again = tick(&mut gate, &mut world, vec![host_move(3), host_move(4)]);
        assert_eq!(again.decisions, [Decision::Accepted; 2], "{name}");
        assert_eq!(moves(&gate), left, "{name}");
        assert_eq!(
            gate.rebuild(log.clone(), [], None, world.now_us),
            Ok(()),
            "{name}"
        );
        assert_eq!(moves(&gate), left, "{name}");
        assert_eq!(gate.unreleased().count(), log.len(), "{name}");
    }
    for moved in [transfer.host.get(), 4] {
        let mut gate = gate_with(2, 2);
        let listed = [(host(moved), first(moved))];
        assert_eq!(gate.rebuild([transfer], listed, None, world.now_us), Ok(()));
        let view = world.observation();
        assert_eq!(
            gate.deliverable(transfer.id, &view),
            Err(Reason::Busy),
            "{moved}"
        );
        tick(&mut gate, &mut world, vec![host_moved(moved)]);
        let view = world.observation();
        assert_eq!(gate.deliverable(transfer.id, &view), Ok(()), "{moved}");
    }
    let mut gate = gate_with(2, 2);
    assert_eq!(gate.rebuild([restart], [], None, world.now_us), Ok(()));
    let beside = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(beside.decisions, [Decision::Accepted]);
    let stamped = [(4, Some(world.now_us))];
    assert_eq!(moves(&gate), stamped);
    assert_eq!(gate.rebuild([restart], [], None, world.now_us), Ok(()));
    assert_eq!(moves(&gate), stamped);
}

/// Host 4's move stands stamped. A rebuild that lists a move of host 1, whose shard 5 names host 4 standby, lapses
/// host 4's move at the rebuild, and later whole ticks leave both moves lapsed.
#[test]
fn a_rebuild_that_restores_another_move_lapses_the_move_the_gate_held() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(moves(&gate), [(4, Some(1_000))]);
    assert_eq!(world.records[&shard(5)].owner, host(1));
    assert_eq!(
        gate.rebuild([], [(host(1), first(1))], None, world.now_us),
        Ok(())
    );
    assert_eq!(moves(&gate), [(1, None), (4, None)]);
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1), host(4)]);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(moves(&gate), [(1, None), (4, None)]);
}

/// A first gate accepts host 4's move, and a successor rebuilds from an empty action log and the controller's
/// moves. The successor decides nothing before its rebuild and holds the move from it, lapsed: the shard 5
/// handoff, whose record names host 4 standby, is refused on the successor's first tick, the host counts in its
/// flight, and whole reads leave the move without a stamp. The `HostMoved` ends the move and admits the handoff.
#[test]
fn a_rebuilt_gate_holds_the_controller_s_standing_moves_before_it_decides_a_command() {
    let mut world = ownerless();
    let mut earlier = gate();
    let recorded = tick(&mut earlier, &mut world, vec![host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    let logged: Vec<(Host, MoveId)> = (earlier.host_moves())
        .map(|held| (held.host, held.id))
        .collect();
    assert_eq!(logged, [(host(4), first(4))]);
    world.later(1);
    let mut gate = Gate::new(bounds());
    let command = handoff(&world, 5, 7);
    let waiting = tick(&mut gate, &mut world, vec![host_moved(4), command]);
    let rebuilding = Decision::Refused(Reason::Rebuilding);
    assert_eq!(waiting.decisions, [rebuilding, rebuilding]);
    assert_eq!(gate.rebuild([], logged.clone(), None, world.now_us), Ok(()));
    assert_eq!(moves(&gate), [(4, None)]);
    world.later(1);
    let command = handoff(&world, 5, 8);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::HostMove)]);
    assert_eq!(refused.admitted, []);
    assert_eq!(gate.flight(&world.observation()).hosts, [host(4)]);
    assert_eq!(moves(&gate), [(4, None)]);
    assert_eq!(gate.rebuild([], logged, None, world.now_us), Ok(()));
    world.later(1);
    let command = handoff(&world, 5, 9);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4), command]);
    assert!(matches!(
        ended.decisions[..],
        [Decision::Accepted, Decision::Admitted(_)]
    ));
    assert_eq!(admitted_pairs(&ended), [(1, 5)]);
    assert_eq!(moves(&gate), []);
}

/// A rebuild restores no move over a conflict: a host listed under two identities, or under another identity than
/// its standing move, refuses the rebuild and leaves the gate unrebuilt with the moves it held. A listed move that
/// stands in the gate keeps its stamp, one whose `HostMoved` the gate decided stays ended, and a list past
/// `MAX_HOSTS` rows is refused.
#[test]
fn a_rebuild_refuses_conflicting_moves_and_restores_each_listed_move_once() {
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    let (a, b) = (first(4), MoveId::new([9; 16]));
    tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(evidence(&gate), [(4, Some(1_000), true)]);
    let now_us = world.now_us;
    let twice = [(host(3), a), (host(3), b)];
    assert_eq!(
        gate.rebuild([], twice, None, now_us),
        Err(RebuildError::Move(host(3)))
    );
    let other = [(host(4), b)];
    assert_eq!(
        gate.rebuild([], other, None, now_us),
        Err(RebuildError::Move(host(4)))
    );
    assert_eq!(moves(&gate), [(4, None)]);
    world.later(1);
    let unrebuilt = tick(&mut gate, &mut world, vec![host_move(3), host_move(4)]);
    let rebuilding = Decision::Refused(Reason::Rebuilding);
    assert_eq!(unrebuilt.decisions, [rebuilding, Decision::Accepted]);
    assert_eq!(moves(&gate), [(4, None)]);
    let now_us = world.now_us;
    let listed = [(host(4), a), (host(3), b), (host(3), b)];
    assert_eq!(gate.rebuild([], [(host(4), a)], None, now_us), Ok(()));
    assert_eq!(evidence(&gate), [(4, Some(1_000), false)]);
    assert_eq!(gate.rebuild([], listed, None, now_us), Ok(()));
    assert_eq!(moves(&gate), [(3, None), (4, None)]);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved_as(3, b)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    assert_eq!(moves(&gate), [(4, None)]);
    let later = MoveId::new([10; 16]);
    world.later(1);
    let commands = vec![host_move_as(3, later), host_moved_as(3, later)];
    let again = tick(&mut gate, &mut world, commands);
    assert_eq!(again.decisions, [Decision::Accepted; 2]);
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    assert_eq!(moves(&gate), [(4, None)]);
    let newer = MoveId::new([11; 16]);
    for rows in [
        [(host(3), later), (host(3), newer)],
        [(host(3), newer), (host(3), later)],
    ] {
        assert_eq!(
            gate.rebuild([], rows, None, world.now_us),
            Err(RebuildError::Move(host(3)))
        );
        assert_eq!(moves(&gate), [(4, None)]);
    }
    assert_eq!(
        gate.rebuild([], [(host(3), newer)], None, world.now_us),
        Ok(())
    );
    assert_eq!(moves(&gate), [(3, None), (4, None)]);
    let long = (0..=crate::failover::zone_loop::directory::MAX_HOSTS).map(|_| (host(4), a));
    assert_eq!(
        gate.rebuild([], long, None, world.now_us),
        Err(RebuildError::Length)
    );
}

/// Host 4 holds a receipt and the controller's list fills the gate to `MAX_HOSTS` hosts with a standing move or a
/// receipt. A rebuild that lists one host more is refused `Length`, the `HostMove` of host 3 reads `Receipts`,
/// and the next move of host 4 passes the bound and reads the host cap.
#[test]
fn a_gate_at_its_bound_of_moved_hosts_refuses_a_further_host_and_passes_a_host_with_a_receipt() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    let ended = tick(&mut gate, &mut world, vec![host_move(4), host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted; 2]);
    let left = world.hosts.remove(&host(4)).unwrap();
    world.later(1);
    let unlisted = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(unlisted.decisions, [Decision::Accepted]);
    world.later(1);
    let copy = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(copy.decisions, [Decision::Accepted]);
    world.hosts.insert(host(4), left);
    let far = |at: usize| (host(1_000 + at as u64), first(1));
    let filled = || (1..MAX_HOSTS).map(far);
    assert_eq!(gate.rebuild([], filled(), None, world.now_us), Ok(()));
    assert_eq!(gate.host_moves().count(), MAX_HOSTS - 1);
    assert_eq!(
        gate.rebuild([], [far(MAX_HOSTS)], None, world.now_us),
        Err(RebuildError::Length)
    );
    assert_eq!(gate.host_moves().count(), MAX_HOSTS - 1);
    assert_eq!(gate.rebuild([], filled(), None, world.now_us), Ok(()));
    world.later(1);
    let next = MoveId::new([9; 16]);
    let commands = vec![host_move(3), host_move_as(4, next), host_move(4)];
    let full = tick(&mut gate, &mut world, commands);
    assert_eq!(
        full.decisions,
        [
            Decision::Refused(Reason::Receipts),
            Decision::Refused(Reason::HostCap),
            Decision::Refused(Reason::Unknown)
        ]
    );
    assert_eq!(gate.host_moves().count(), MAX_HOSTS - 1);
    let both = filled().chain([(host(4), next)]);
    assert_eq!(gate.rebuild([], both, None, world.now_us), Ok(()));
    assert_eq!(gate.host_moves().count(), MAX_HOSTS);
    world.later(1);
    let still = tick(&mut gate, &mut world, vec![host_move(3)]);
    assert_eq!(still.decisions, [Decision::Refused(Reason::Receipts)]);
    let mut gate = gate_with(2, 2);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_move(4), host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted; 2]);
    let short = (2..MAX_HOSTS).map(far).chain([(host(4), next)]);
    assert_eq!(gate.rebuild([], short, None, world.now_us), Ok(()));
    assert_eq!(gate.host_moves().count(), MAX_HOSTS - 1);
    world.later(1);
    let room = tick(&mut gate, &mut world, vec![host_move(3)]);
    assert_eq!(room.decisions, [Decision::Refused(Reason::HostCap)]);
}

/// Identities order as their bytes do, the first byte most significant: behind an ended move under a high last
/// byte, an identity with a higher first byte is a later move and one with a lower last byte is refused. A host
/// whose ended identity is the greatest one reads `Receipts` for every later `HostMove`.
#[test]
fn move_identities_order_by_their_bytes_and_the_greatest_one_ends_its_host_s_moves() {
    let mut world = ownerless();
    let mut gate = gate();
    let last_byte = |value: u8| {
        let mut bytes = [0; 16];
        bytes[15] = value;
        MoveId::new(bytes)
    };
    let mut bytes = [0; 16];
    bytes[0] = 1;
    let high = MoveId::new(bytes);
    let unknown = Decision::Refused(Reason::Unknown);
    let low = last_byte(9);
    let commands = vec![host_move_as(4, low), host_moved_as(4, low)];
    let ended = tick(&mut gate, &mut world, commands);
    assert_eq!(ended.decisions, [Decision::Accepted; 2]);
    world.later(1);
    let commands = vec![
        host_move_as(4, last_byte(8)),
        host_move_as(4, high),
        host_moved_as(4, high),
        host_move_as(4, last_byte(200)),
    ];
    let ordered = tick(&mut gate, &mut world, commands);
    assert_eq!(
        ordered.decisions,
        [unknown, Decision::Accepted, Decision::Accepted, unknown]
    );
    world.later(1);
    let commands = vec![
        host_move_as(4, MoveId::MAX),
        host_moved_as(4, MoveId::MAX),
        host_move_as(4, MoveId::MAX),
        host_move_as(4, high),
    ];
    let spent = tick(&mut gate, &mut world, commands);
    let receipts = Decision::Refused(Reason::Receipts);
    assert_eq!(
        spent.decisions,
        [Decision::Accepted, Decision::Accepted, receipts, receipts]
    );
    assert_eq!(moves(&gate), []);
    let mut successor = Gate::new(bounds());
    let taken = successor.rebuild(gate.logged(), [], gate.handover(), world.now_us);
    assert_eq!(taken, Ok(()));
    world.later(1);
    let again = tick(&mut successor, &mut world, vec![host_move_as(4, low)]);
    assert_eq!(
        (again.decisions, moves(&successor)),
        (vec![Decision::Accepted], vec![(4, Some(world.now_us))]),
        "a successor takes no ended identity, so it is the way on past the last one"
    );
}

#[test]
fn a_rebuild_that_restores_a_row_its_released_retry_replaced_keeps_the_move_of_its_host() {
    let (mut world, parent, retry) = retried();
    assert_eq!((parent.host, retry.host), (host(1), host(1)));
    let mut gate = gate_with(2, 2);
    gate.rebuild([retry], [], None, world.now_us).unwrap();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    world.later(1);
    resumed_in_place(&mut world, &retry, cancel_identity(retry.id));
    let commands = vec![Command::Abandon { id: retry.id }, host_move(1)];
    let recorded = tick(&mut gate, &mut world, commands);
    assert_eq!(recorded.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(moves(&gate), [(1, Some(world.now_us))]);
    assert_eq!(gate.rebuild([parent], [], None, world.now_us), Ok(()));
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(moves(&gate), [(1, Some(world.now_us))]);
    world.later(1);
    assert_eq!(world.records[&shard(3)].standby, Some(host(1)));
    let command = handoff(&world, 3, 7);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::HostMove)]);
    assert_eq!(refused.admitted, []);
}

/// The owner and standby reports limit the gate's `Inventory` checks to the volumes of the remaining shards.
fn omit_fifth(world: &mut World) {
    world.inputs.inventory = false;
    world.omitted = vec![shard(5)];
    world.unreported = vec![shard(5)];
    world.unlisted = vec![shard(5)];
}

/// Host 1 owns shard 5. Its standby, host 4, is in flight on a restored move. The handoff of shard 1 from
/// host 1 to host 3 would put host 1 in flight beside host 4.
/// `check_in_place` returns `Store` when the partial view leaves the host pair unresolved.
/// The view that lists shard 5 returns `StandbyInFlight`.
/// The partial view admits the handoff once `HostMoved` ends the move.
#[test]
fn a_handoff_beside_a_restored_move_is_refused_store_on_a_view_that_omits_a_pair() {
    let mut world = ownerless();
    let hidden = world.records[&shard(5)];
    assert_eq!((hidden.owner, hidden.standby), (host(1), Some(host(4))));
    let moved = world.records[&shard(1)];
    assert_eq!((moved.owner, moved.standby), (host(1), Some(host(3))));
    omit_fifth(&mut world);
    let mut gate = gate_with(2, 1);
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Store)]);
    assert_eq!(refused.admitted, []);
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.flight(&world.observation()).hosts, [host(4)]);
    world.later(1);
    world.inputs.inventory = true;
    world.omitted.clear();
    world.unreported.clear();
    world.unlisted.clear();
    let command = handoff(&world, 1, 8);
    let paired = tick(&mut gate, &mut world, vec![command]);
    let partner = Decision::Refused(Reason::StandbyInFlight);
    assert_eq!(paired.decisions, [partner]);
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    omit_fifth(&mut world);
    let command = handoff(&world, 1, 9);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4), command]);
    assert!(
        matches!(
            ended.decisions[..],
            [Decision::Accepted, Decision::Admitted(_)]
        ),
        "{:?}",
        ended.decisions
    );
    assert_eq!(admitted_pairs(&ended), [(1, 1)]);
}

/// Host 3's restart passes every pair check during host 4's restored move. While `inputs.inventory` is false
/// the wave candidate holds the zone `Held` with `Store`, `deliverable` returns `Store` for the admitted
/// restart, and its retry holds `Store`. With the inventory, or once `HostMoved` ends the move, the gate admits
/// each of the three.
#[test]
fn a_wave_restart_a_delivery_and_a_retry_beside_a_standing_move_read_store_on_a_view_without_the_inventory()
 {
    let mut world = ownerless();
    world.records.remove(&shard(5));
    world.inputs.inventory = false;
    let mut gate = gate_with(2, 2);
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    let wave = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let store = (State::Held, Some(Reason::Store));
    let held = tick(&mut gate, &mut world, vec![start(B, wave)]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!((held.state, held.reason), store);
    assert_eq!(held.admitted, []);
    world.later(1);
    world.inputs.inventory = true;
    let admitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&admitted), [(3, 3)]);
    let restart = admitted.admitted[0].id;
    assert_eq!(gate.deliverable(restart, &world.observation()), Ok(()));
    world.inputs.inventory = false;
    let unseen = gate.deliverable(restart, &world.observation());
    assert_eq!(unseen, Err(Reason::Store));
    world.entry(3).exit = exit(restart, resumed());
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((waiting.state, waiting.reason), store);
    assert_eq!(waiting.admitted, []);
    assert_eq!(gate.unreleased().count(), 1);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&ended), [(3, 3)]);
    let retry = ended.admitted[0].id;
    assert_ne!(retry, restart);
    world.entry(3).exit = None;
    assert_eq!(gate.deliverable(retry, &world.observation()), Ok(()));
}

/// Host 4 stands by for shard 2 of host 2 and shard 5 of host 1. The gate records host 4's move on a healthy view.
/// On the next whole tick, the repeated `HostMove` returns `Accepted`, `current` stays set, and `refusal` matches
/// the reason a new gate returns for its first `HostMove` on the same view.
#[test]
fn a_standing_move_lists_the_refusal_that_a_first_host_move_reads_on_the_latest_tick() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 9] = [
        (
            "shard 2's owner reports an active roll, which puts its host in flight",
            |world| world.entry(2).roll_active = Some(true),
            Reason::OwnerInFlight,
        ),
        (
            "shard 5's owner reports a roll due",
            |world| world.entry(5).roll_due = Some(true),
            Reason::Roll,
        ),
        (
            "the report of shard 2's owner is stale",
            |world| world.hosts.get_mut(&host(2)).unwrap().fresh = false,
            Reason::Stale,
        ),
        (
            "shard 5's owner entry withholds",
            |world| world.entry(5).withheld = true,
            Reason::OwnerNotServing,
        ),
        (
            "an exit in progress on shard 5",
            |world| world.entry(5).exit = exit(operation(9), ExitStatus::Draining),
            Reason::OwnerInFlight,
        ),
        (
            "an active roll in host 4's own report",
            |world| {
                let mut left = world.entries[&shard(4)];
                left.roll_active = Some(true);
                world.departed.push((host(4), left));
            },
            Reason::Busy,
        ),
        (
            "a failed listing",
            |world| world.inputs.control_plane = false,
            Reason::ControlPlane,
        ),
        (
            "the operator's zone hold",
            |world| world.inputs.operator = true,
            Reason::OperatorHold,
        ),
        (
            "a designation of this tick",
            |world| world.inputs.designating = true,
            Reason::Enrolling,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = ownerless();
        let mut gate = gate_with(2, 2);
        let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(recorded.decisions, [Decision::Accepted], "{name}");
        assert_eq!(starts(&gate), [(4, true, None)], "{name}");
        let healthy = world.clone();
        world.later(1);
        spoil(&mut world);
        let repeated = tick(&mut gate, &mut world, vec![host_move(4)]);
        assert_eq!(repeated.decisions, [Decision::Accepted], "{name}");
        assert_eq!(evidence(&gate), [(4, Some(1_001), true)], "{name}");
        assert_eq!(starts(&gate), [(4, true, Some(reason))], "{name}");
        let mut other = gate_with(2, 2);
        let first = tick(&mut other, &mut world, vec![host_move(4)]);
        assert_eq!(first.decisions, [Decision::Refused(reason)], "{name}");
        let mut world = healthy;
        world.later(2);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(starts(&gate), [(4, true, None)], "{name}");
        gate.unobserved(world.now_us);
        assert_eq!(starts(&gate), [(4, false, None)], "{name}");
    }
}

#[test]
fn a_delivery_withheld_beside_a_standing_move_holds_the_zone_store_and_halts_at_the_progress_bound()
{
    let mut world = ownerless();
    world.records.remove(&shard(5));
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(3) },
        ..logged(&world, 8, 1)
    };
    let mut gate = gate_with(2, 2);
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([transfer], listed, None, world.now_us), Ok(()));
    assert_eq!(gate.deliverable(transfer.id, &world.observation()), Ok(()));
    world.inputs.inventory = false;
    world.later(1);
    let held = tick(&mut gate, &mut world, Vec::new());
    let store = (State::Held, Some(Reason::Store));
    assert_eq!(
        (held.state, held.reason, held.hold_alarm),
        (store.0, store.1, false)
    );
    assert_eq!(held.admitted, []);
    let withheld = gate.deliverable(transfer.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Store));
    world.later(5_000);
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (alarmed.state, alarmed.reason, alarmed.hold_alarm),
        (store.0, store.1, true)
    );
    assert_eq!(gate.unreleased().count(), 1);
    world.later(5_000);
    let halted = tick(&mut gate, &mut world, Vec::new());
    let unverified = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!((halted.state, halted.reason), unverified);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!((ended.state, ended.reason), unverified);
    assert_eq!(gate.unreleased().count(), 1);
}

/// A successor takes release 1's canary verified short of full evidence and installs color A, which holds no host:
/// hosts 1 and 2 stand in a third color, so the wave waits on the canary alone. A later rebuild restores a transfer
/// of shard 2 and host 3's move. On a view with the inventory the wait reads `Verifying` with `Canary` and the
/// transfer is deliverable. On a view without it the gate withholds the transfer's delivery beside the move, and
/// the same wait reads `Held` with `Store`.
#[test]
fn a_wave_that_waits_on_its_canary_holds_store_beside_a_delivery_a_standing_move_withholds() {
    const C: Color = Color(3);
    let (_, mut world, canary) = canary_on_basic();
    world.records.remove(&shard(3));
    for number in [1, 2] {
        world.hosts.get_mut(&host(number)).unwrap().placement = placed(number as u32, C);
    }
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    assert_eq!(gate.rebuild([canary], [], None, world.now_us), Ok(()));
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        gate.unreleased().count(),
        0,
        "the canary holds basic evidence"
    );
    world.later(20);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    let canary_wait = (State::Verifying, Some(Reason::Canary));
    assert_eq!((installed.state, installed.reason), canary_wait);
    world.later(20);
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(4) },
        ..logged(&world, 8, 2)
    };
    let listed = [(host(3), first(3))];
    assert_eq!(gate.rebuild([transfer], listed, None, world.now_us), Ok(()));
    let (mut paired, mut whole) = (gate.clone(), world.clone());
    let waiting = tick(&mut paired, &mut whole, Vec::new());
    assert_eq!((waiting.state, waiting.reason), canary_wait);
    assert_eq!(
        paired.deliverable(transfer.id, &whole.observation()),
        Ok(())
    );
    world.inputs.inventory = false;
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(held.admitted, []);
    let store = (State::Held, Some(Reason::Store));
    assert_eq!((held.state, held.reason), store);
    let withheld = gate.deliverable(transfer.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Store));
}

#[test]
fn a_delivery_withheld_beside_a_standing_move_holds_a_settled_wave_store_until_the_move_ends() {
    const C: Color = Color(3);
    let mut world = ownerless();
    world.records.remove(&shard(5));
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, C);
    world.unenrolled.push(shard(2));
    let mut gate = gate_with(2, 2);
    let mut release = release(1, NEW);
    release.colors = vec![C];
    let installed = tick(&mut gate, &mut world, vec![start(C, release)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    assert_ne!(installed.state, State::Done);
    world.later(1);
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(3) },
        ..logged(&world, 8, 1)
    };
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([transfer], listed, None, world.now_us), Ok(()));
    world.records.remove(&shard(2));
    world.inputs.inventory = false;
    let store = (State::Held, Some(Reason::Store));
    let command = removal(&world, 2);
    let recorded = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    assert_eq!(
        (recorded.state, recorded.reason, recorded.hold_alarm),
        (store.0, store.1, false),
        "the tick that accepts the removal"
    );
    assert_eq!(recorded.admitted, []);
    world.later(1);
    let settled = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (settled.state, settled.reason, settled.hold_alarm),
        (store.0, store.1, false),
        "a tick on the settled wave"
    );
    let withheld = gate.deliverable(transfer.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Store));
    world.later(5_000);
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (alarmed.state, alarmed.reason, alarmed.hold_alarm),
        (store.0, store.1, true)
    );
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(
        (ended.state, ended.reason, ended.hold_alarm),
        (State::Done, Some(Reason::HitsUnread), false)
    );
    assert_eq!(gate.deliverable(transfer.id, &world.observation()), Ok(()));
    assert_eq!(gate.unreleased().count(), 1);
}

/// During a host move, a store hold takes precedence over the wave's earlier `Done` result when inventory becomes
/// unverified and a transfer remains unreleased.
#[test]
fn a_wave_that_read_done_is_held_store_by_a_later_move_beside_a_withheld_delivery() {
    const C: Color = Color(3);
    let mut world = ownerless();
    world.records.remove(&shard(5));
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, C);
    world.unenrolled.push(shard(2));
    let mut gate = gate_with(2, 2);
    let mut release = release(1, NEW);
    release.colors = vec![C];
    let installed = tick(&mut gate, &mut world, vec![start(C, release)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(1);
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(3) },
        ..logged(&world, 8, 1)
    };
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([transfer], listed, None, world.now_us), Ok(()));
    world.records.remove(&shard(2));
    world.inputs.inventory = false;
    let store = (State::Held, Some(Reason::Store));
    let done = (State::Done, Some(Reason::HitsUnread));
    let command = removal(&world, 2);
    let recorded = tick(&mut gate, &mut world, vec![command]);
    assert_eq!((recorded.state, recorded.reason), store, "premise");
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(
        (ended.state, ended.reason),
        done,
        "premise: the color reads Done once the first move ends"
    );
    assert_eq!(gate.unreleased().count(), 1, "premise");
    world.later(1);
    let second = MoveId::new([0x44; 16]);
    world.inputs.inventory = true;
    let moving = tick(&mut gate, &mut world, vec![host_move_as(4, second)]);
    assert_eq!(moving.decisions, [Decision::Accepted]);
    assert_eq!(
        (moving.state, moving.reason),
        done,
        "premise: a move beside a verified inventory holds nothing"
    );
    world.later(1);
    world.inputs.inventory = false;
    let unverified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (unverified.state, unverified.reason),
        store,
        "the wrong form is a settled wave that answers Done from its record alone while a store hold stands"
    );
    let withheld = gate.deliverable(transfer.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Store));
    world.later(1);
    let freed = tick(&mut gate, &mut world, vec![host_moved_as(4, second)]);
    assert_eq!(freed.decisions, [Decision::Accepted]);
    assert_eq!((freed.state, freed.reason), done);
}

#[test]
fn a_shard_that_returns_inside_a_store_hold_is_restarted_before_its_color_reads_done() {
    const C: Color = Color(3);
    let mut world = ownerless();
    world.records.remove(&shard(5));
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, C);
    world.unenrolled.push(shard(2));
    let mut gate = gate_with(2, 2);
    let mut release = release(1, NEW);
    release.colors = vec![C];
    let installed = tick(&mut gate, &mut world, vec![start(C, release)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    world.later(1);
    let transfer = Action {
        kind: ActionKind::Transfer { target: host(3) },
        ..logged(&world, 8, 1)
    };
    let listed = [(host(4), first(4))];
    let rebuilt = gate.rebuild([transfer], listed, None, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    let returning = world.records.remove(&shard(2)).unwrap();
    world.inputs.inventory = false;
    let store = (State::Held, Some(Reason::Store));
    let command = removal(&world, 2);
    let left = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(left.decisions, [Decision::Accepted]);
    assert_eq!((left.state, left.reason), store, "shard 2 left the zone");
    world.put(returning);
    world.unenrolled.clear();
    world.later(1);
    let back = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((back.state, back.reason), store, "shard 2 is back");
    assert_eq!(back.admitted, []);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(
        (ended.state, admitted_pairs(&ended)),
        (State::Admitting, vec![(2, 2)]),
        "the tick of the HostMoved reads the returned shard"
    );
    world.later(20);
    world.complete(&ended.admitted[0]);
    let done = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((done.state, done.reason), (State::Done, None));
}

#[test]
fn a_later_color_sent_inside_a_hold_leaves_the_installed_color_to_the_tick_that_publishes_done() {
    const C: Color = Color(3);
    let held = (State::Held, Some(Reason::Hosts));
    for rollback in [false, true] {
        let mut world = ownerless();
        world.records.remove(&shard(5));
        world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, C);
        world.unenrolled.push(shard(2));
        let mut gate = gate_with(2, 2);
        let wave = Release {
            colors: vec![C, A],
            ..release(1, NEW)
        };
        let command = |color: Color| {
            let authorization = Authorization {
                wave: Wave { zone: ZONE, color },
                target: NEW,
                until_us: u64::MAX,
            };
            let release = wave.clone();
            match rollback {
                true => Command::Rollback {
                    order: mint(),
                    release,
                    authorization,
                },
                false => Command::Start {
                    order: mint(),
                    release,
                    authorization,
                },
            }
        };
        let installed = tick(&mut gate, &mut world, vec![command(C)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{rollback}");
        assert_eq!(installed.admitted, [], "{rollback}");
        world.later(1);
        let returning = world.records.remove(&shard(2)).unwrap();
        world.inputs.hosts = true;
        let removed = removal(&world, 2);
        let left = tick(&mut gate, &mut world, vec![removed]);
        assert_eq!(left.decisions, [Decision::Accepted], "{rollback}");
        assert_eq!(
            (left.state, left.reason),
            held,
            "{rollback}: shard 2, the one member of color C, left the zone inside a hold"
        );
        world.later(1);
        let later = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(
            ((later.state, later.reason), later.decisions),
            (held, vec![Decision::Refused(Reason::Order)]),
            "{rollback}: no tick has published Done for color C, so the later color installs nothing"
        );
        world.put(returning);
        world.unenrolled.clear();
        world.later(1);
        let back = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (back.state, back.reason),
            held,
            "{rollback}: shard 2 is back"
        );
        world.inputs.hosts = false;
        world.later(1);
        let freed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (freed.state, admitted_pairs(&freed)),
            (State::Admitting, vec![(2, 2)]),
            "{rollback}: the tick behind the hold reads the returned shard"
        );
        world.later(20);
        world.complete(&freed.admitted[0]);
        let done = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((done.state, done.reason), (State::Done, None), "{rollback}");
        world.later(1);
        let next = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(
            next.decisions,
            [Decision::Accepted],
            "{rollback}: behind the Done of color C the later color installs"
        );
    }
}

#[test]
fn a_later_color_of_the_installed_release_waits_for_the_published_done_of_a_color_never_installed()
{
    const C: Color = Color(3);
    const D: Color = Color(4);
    let order = Decision::Refused(Reason::Order);
    for rollback in [false, true] {
        let mut world = ownerless();
        world.records.remove(&shard(5));
        world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, C);
        world.hosts.get_mut(&host(4)).unwrap().placement = placed(4, D);
        let mut gate = gate_with(2, 2);
        let wave = Release {
            colors: vec![C, D, A],
            ..release(1, NEW)
        };
        let command = |color: Color| {
            let authorization = Authorization {
                wave: Wave { zone: ZONE, color },
                target: NEW,
                until_us: u64::MAX,
            };
            let release = wave.clone();
            match rollback {
                true => Command::Rollback {
                    order: mint(),
                    release,
                    authorization,
                },
                false => Command::Start {
                    order: mint(),
                    release,
                    authorization,
                },
            }
        };
        let installed = tick(&mut gate, &mut world, vec![command(C)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{rollback}");
        assert_eq!(admitted_pairs(&installed), [(2, 2)], "{rollback}");
        world.later(20);
        world.complete(&installed.admitted[0]);
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((first.state, first.reason), (State::Done, None));
        world.later(1);
        world.inputs.hosts = true;
        let skipped = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(
            (skipped.state, skipped.reason, skipped.decisions),
            (State::Held, Some(Reason::Hosts), vec![order]),
            "{rollback}: inside a hold, with color D never installed"
        );
        world.put(shard_record(4, 4, Some(2)));
        world.inputs.hosts = false;
        world.later(1);
        let early = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(
            (early.state, early.decisions),
            (State::Done, vec![order]),
            "{rollback}: behind the hold, where host 4 of color D owns shard 4"
        );
        world.later(1);
        let middle = tick(&mut gate, &mut world, vec![command(D)]);
        assert_eq!(middle.decisions, [Decision::Accepted], "{rollback}");
        assert_eq!(admitted_pairs(&middle), [(4, 4)], "{rollback}");
        world.later(1);
        let unfinished = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(
            unfinished.decisions,
            [order],
            "{rollback}: color D installed"
        );
        world.later(20);
        world.complete(&middle.admitted[0]);
        let second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((second.state, second.reason), (State::Done, None));
        world.later(1);
        let last = tick(&mut gate, &mut world, vec![command(A)]);
        assert_eq!(last.decisions, [Decision::Accepted], "{rollback}");
        let color = gate.installed().map(|(_, granted)| granted.wave.color);
        assert_eq!(
            color,
            Some(A),
            "{rollback}: each earlier color is published done"
        );
    }
}

#[test]
fn a_wave_beside_a_standing_move_publishes_store_behind_a_first_candidate_that_waits() {
    let wave = || Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let mut world = World::new();
    world.inputs.inventory = false;
    let mut gate = gate_with(2, 2);
    let listed = [(host(3), first(3))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    let held = tick(&mut gate, &mut world, vec![start(B, wave())]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Store))
    );
    assert_eq!(held.admitted, []);
    world.later(1);
    let freed = tick(&mut gate, &mut world, vec![host_moved(3)]);
    assert_eq!(freed.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&freed), [(3, 3)]);

    let mut world = World::new();
    world.inputs.inventory = false;
    world.records.get_mut(&shard(3)).unwrap().standby = None;
    let mut gate = gate_with(2, 2);
    let listed = [(host(4), first(4))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    let own = tick(&mut gate, &mut world, vec![start(B, wave())]);
    assert_eq!(own.decisions, [Decision::Accepted]);
    assert_eq!(
        (own.state, own.reason),
        (State::Held, Some(Reason::NoStandby))
    );
    assert_eq!(own.admitted, []);
}

#[test]
fn a_handoff_beside_an_unreleased_action_is_admitted_on_a_view_that_omits_a_pair_no_report_names() {
    for partial in [false, true] {
        let mut world = World::new();
        let hidden = world.records[&shard(5)];
        assert_eq!((hidden.owner, hidden.standby), (host(1), Some(host(4))));
        let mut gate = gate_with(2, 2);
        if partial {
            omit_fifth(&mut world);
        }
        let command = handoff(&world, 4, 7);
        let flying = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&flying), [(4, 4)], "{partial}");
        assert_eq!(gate.host_moves().count(), 0, "{partial}");
        world.later(1);
        let command = handoff(&world, 1, 8);
        let second = tick(&mut gate, &mut world, vec![command]);
        let flight = gate.flight(&world.observation()).hosts;
        match partial {
            true => {
                assert_eq!(admitted_pairs(&second), [(1, 1)]);
                assert_eq!(flight, [host(1), host(4)]);
            }
            false => {
                let partner = Decision::Refused(Reason::StandbyInFlight);
                assert_eq!(second.decisions, [partner]);
                assert_eq!(flight, [host(4)]);
            }
        }
    }
}

#[test]
fn a_handoff_beside_an_accepted_move_is_refused_store_once_the_view_omits_a_pair() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 1);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    assert_eq!(evidence(&gate), [(4, Some(1_000), true)]);
    world.later(1);
    omit_fifth(&mut world);
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Store)]);
    assert_eq!(refused.admitted, []);
    assert_eq!(evidence(&gate), [(4, Some(1_000), false)]);
}

#[test]
fn each_earlier_refusal_of_a_handoff_stands_ahead_of_store_beside_a_standing_move() {
    type Spoil = fn(&mut World);
    let cases: [(&str, u32, Spoil, Reason); 4] = [
        (
            "the listed pair of the owner and the moving standby",
            2,
            |world| world.inputs.inventory = false,
            Reason::StandbyInFlight,
        ),
        ("the host cap", 1, omit_fifth, Reason::HostCap),
        (
            "the owner's report of the omitted shard's volume",
            2,
            |world| {
                world.inputs.inventory = false;
                world.omitted = vec![shard(5)];
            },
            Reason::Inventory,
        ),
        ("every earlier check passes", 2, omit_fifth, Reason::Store),
    ];
    for (name, hosts, spoil, reason) in cases {
        let mut world = ownerless();
        spoil(&mut world);
        assert!(!world.inputs.inventory, "{name}");
        let mut gate = gate_with(hosts, 1);
        let listed = [(host(4), first(4))];
        assert_eq!(
            gate.rebuild([], listed, None, world.now_us),
            Ok(()),
            "{name}"
        );
        let command = handoff(&world, 1, 7);
        let refused = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(refused.decisions, [Decision::Refused(reason)], "{name}");
        assert_eq!(refused.admitted, [], "{name}");
    }
}

#[test]
fn each_current_move_lists_its_own_refusal_whichever_host_the_refusal_stands_on() {
    for (owned, refused) in [(1_u32, 3_u64), (2, 4)] {
        let mut world = ownerless();
        world.records.remove(&shard(3));
        let mut gate = gate_with(2, 2);
        let commands = vec![host_move(3), host_move(4)];
        let recorded = tick(&mut gate, &mut world, commands);
        assert_eq!(recorded.decisions, [Decision::Accepted; 2], "{owned}");
        assert_eq!(starts(&gate), [(3, true, None), (4, true, None)]);
        world.later(1);
        world.entry(owned).roll_due = Some(true);
        tick(&mut gate, &mut world, Vec::new());
        let roll = |host: u64| (host == refused).then_some(Reason::Roll);
        let listed = [(3, true, roll(3)), (4, true, roll(4))];
        assert_eq!(starts(&gate), listed, "a roll due on shard {owned}");
    }
}

#[test]
fn the_list_shows_the_hold_on_the_shard_of_a_restart_that_the_same_tick_admits() {
    let mut world = ownerless();
    world.records.remove(&shard(5));
    let held = (ShardState::Protected, Some(Blocker::RecordedHolderHold));
    world.states.insert(shard(3), held);
    let mut gate = gate_with(2, 2);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    assert_eq!(starts(&gate), [(4, true, None)]);
    world.later(1);
    let wave = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let admitted = tick(&mut gate, &mut world, vec![start(B, wave)]);
    assert_eq!(admitted_pairs(&admitted), [(3, 3)]);
    assert_eq!((admitted.state, gate.halt()), (State::Admitting, None));
    let refused = Reason::RestartRefused;
    assert_eq!(starts(&gate), [(4, true, Some(refused))]);
    world.later(1);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(refused))
    );
    assert_eq!(starts(&gate), [(4, true, Some(Reason::Halted))]);
}

#[test]
fn an_unobserved_tick_behind_a_current_move_s_stamp_keeps_the_stamp_and_clears_current() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(evidence(&gate), [(4, Some(1_000), true)]);
    world.later(7);
    gate.unobserved(world.now_us);
    assert_eq!(evidence(&gate), [(4, Some(1_000), false)]);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(evidence(&gate), [(4, Some(1_007), true)]);
}

#[test]
fn a_tick_without_the_inventory_holds_store_behind_a_waiting_retry_and_beside_a_withheld_delivery()
{
    let wave = || Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let store = (State::Held, Some(Reason::Store));
    let read = |gate: &Gate, world: &World, inventory: bool| {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        world.inputs.inventory = inventory;
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(outcome.admitted, [], "{inventory}");
        (outcome.state, outcome.reason)
    };

    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let started = tick(&mut gate, &mut world, vec![start(B, wave())]);
    assert_eq!(admitted_pairs(&started), [(3, 3)]);
    world.entry(3).exit = exit(started.admitted[0].id, resumed());
    let listed = [(host(3), first(3))];
    assert_eq!(gate.rebuild([], listed, None, world.now_us), Ok(()));
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let busy = (State::Verifying, Some(Reason::Busy));
    assert_eq!(read(&gate, &world, true), busy, "a retry that waits");
    assert_eq!(read(&gate, &world, false), store, "a retry that waits");

    let mut world = ownerless();
    world.records.remove(&shard(5));
    let mut gate = gate_with(2, 2);
    let commands = vec![host_move(4), start(B, wave())];
    let started = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&started), [(3, 3)]);
    let restart = started.admitted[0].id;
    world.later(1);
    let verifying = (State::Verifying, None);
    assert_eq!(read(&gate, &world, true), verifying, "no candidate");
    assert_eq!(read(&gate, &world, false), store, "no candidate");
    world.inputs.inventory = false;
    let withheld = gate.deliverable(restart, &world.observation());
    assert_eq!(withheld, Err(Reason::Store));
    world.entry(3).exit = exit(restart, ExitStatus::Draining);
    let taken = gate.deliverable(restart, &world.observation());
    assert_eq!(taken, Err(Reason::Busy));
    assert_eq!(read(&gate, &world, false), verifying, "the exit runs");
}

#[test]
fn a_transfer_s_retry_beside_another_host_s_move_holds_store_on_a_view_without_the_inventory() {
    let mut world = ownerless();
    world.records.remove(&shard(5));
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4), command]);
    assert_eq!(admitted_pairs(&recorded), [(1, 1)]);
    let transfer = recorded.admitted[0];
    assert_eq!(transfer.kind, ActionKind::Transfer { target: host(3) });
    world.entry(1).exit = exit(transfer.id, resumed());
    world.later(1);
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    world.inputs.inventory = false;
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Store))
    );
    assert_eq!(held.admitted, []);
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&ended), [(1, 1)]);
    assert_eq!(ended.admitted[0].retry, 1);
}
