//! Histories in which an owner host takes a copy of a request after the gate accepted the action's `Abandon`.

use super::rules::handoff;
use super::*;

/// Shard 6 uses host 5 as its owner and host 3 as its standby.
fn zone() -> World {
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        digest: Some(OLD),
        boot: 1,
        sequence: 1,
        fresh: true,
        reported: true,
        recovery: Gauge::known(0, 1),
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
    world
}

fn flying(gate: &Gate, world: &mut World) -> (Vec<u64>, usize) {
    let flight = gate.flight(&world.observation());
    let hosts = flight.hosts.iter().map(|host| host.get()).collect();
    (hosts, flight.transfers)
}

fn both_in_flight(gate: &Gate, world: &mut World) -> Vec<u32> {
    let (hosts, _) = flying(gate, world);
    let flies = |host: Host| hosts.contains(&host.get());
    (world.records.values())
        .filter(|record| flies(record.owner) && record.standby.is_some_and(flies))
        .map(|record| record.shard.get())
        .collect()
}

/// `wave_to` completes earlier admissions before advancing to the next tick. It returns on the tick that admits
/// the restart of `shard_number` on `host_number`, with that restart unreleased.
fn wave_to(host_number: u64, shard_number: u32) -> (Gate, World, Action) {
    wave_on(gate(), host_number, shard_number)
}

fn wave_on(mut gate: Gate, host_number: u64, shard_number: u32) -> (Gate, World, Action) {
    let mut world = zone();
    let mut commands = vec![start(A, release(1, NEW))];
    for _ in 0..12 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        for action in &outcome.admitted {
            if (action.host.get(), action.shard.0.get()) == (host_number, shard_number) {
                return (gate, world, *action);
            }
            world.complete(action);
        }
    }
    panic!("the wave admitted no restart of host {host_number} and shard {shard_number}");
}

fn restarted(world: &mut World, action: &Action, digest: [u8; 32]) {
    world.complete(action);
    world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
}

fn step(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    tick(gate, world, commands)
}

#[test]
fn an_abandoned_restart_that_its_owner_then_runs_leaves_the_flight_one_host_short_and_restarts_the_shard_twice()
 {
    let (mut gate, mut world, abandoned) = wave_to(2, 2);
    assert_eq!(flying(&gate, &mut world), (vec![2], 0));
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    assert_eq!(freed.decisions, [Decision::Accepted]);
    assert_eq!(
        admitted_pairs(&freed),
        [(5, 6)],
        "the tick that takes the abandon admits the next host of the color"
    );
    assert_eq!(flying(&gate, &mut world), (vec![5], 0));
    let ahead = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        flying(&gate, &mut world),
        (vec![5], 0),
        "host 2 can take its copy from the abandon's tick on, and the flight holds host 5 alone"
    );
    assert_eq!((ahead.state, ahead.reason), (State::Verifying, None));
    for status in [ExitStatus::Draining, ExitStatus::Withdrawn] {
        world.entry(2).exit = exit(abandoned.id, status);
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(
            flying(&gate, &mut world),
            (vec![2, 5], 0),
            "{status:?}: two hosts in flight under a host cap of one"
        );
        assert_eq!(
            (read.state, read.reason, read.hold_alarm, gate.halt()),
            (State::Verifying, None, false, None),
            "{status:?}: the published pair is the one of the tick ahead of the report"
        );
    }
    restarted(&mut world, &abandoned, NEW);
    step(&mut gate, &mut world, Vec::new());
    assert_eq!(flying(&gate, &mut world), (vec![5], 0));
    let partner: Vec<Action> = gate.unreleased().copied().collect();
    assert_eq!(partner.len(), 1);
    world.complete(&partner[0]);
    let again = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&again),
        [(2, 2)],
        "host 2 serves shard 2 on the target build at the new tenure, and the wave restarts it again"
    );
    assert_eq!(again.admitted[0].shard.2, abandoned.shard.2 + 1);
    assert_ne!(again.admitted[0].id, abandoned.id);
}

#[test]
fn a_handoff_admitted_on_the_abandon_s_tick_leaves_two_shards_with_owner_and_standby_in_flight() {
    let (mut gate, mut world, abandoned) = wave_to(2, 2);
    let onto_host_2 = handoff(&world, 4, 7);
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }, onto_host_2],
    );
    assert_eq!(freed.decisions[0], Decision::Accepted);
    let Decision::Admitted(transfer) = freed.decisions[1] else {
        panic!("{:?}", freed.decisions[1]);
    };
    assert_eq!(
        (transfer.host, transfer.kind),
        (host(4), ActionKind::Transfer { target: host(2) })
    );
    assert_eq!(flying(&gate, &mut world), (vec![4], 1));
    assert_eq!(both_in_flight(&gate, &mut world), Vec::<u32>::new());
    world.entry(2).exit = exit(abandoned.id, ExitStatus::Draining);
    step(&mut gate, &mut world, Vec::new());
    assert_eq!(flying(&gate, &mut world), (vec![2, 4], 1));
    assert_eq!(
        both_in_flight(&gate, &mut world),
        [2, 4],
        "shard 2 on host 2 with standby 4, and shard 4 on host 4 with standby 2"
    );
}

#[test]
fn an_abandoned_restart_on_a_host_that_holds_a_verified_action_keeps_the_host_in_flight() {
    let (mut gate, mut world, abandoned) = wave_to(1, 5);
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    assert_eq!(freed.decisions, [Decision::Accepted]);
    for exit_shown in [false, true] {
        if exit_shown {
            world.entry(5).exit = exit(abandoned.id, ExitStatus::Draining);
        }
        let held = step(&mut gate, &mut world, Vec::new());
        assert_eq!(flying(&gate, &mut world), (vec![1], 0), "{exit_shown}");
        assert_eq!(
            (held.state, held.reason, admitted_pairs(&held)),
            (State::Verifying, Some(Reason::HostCap), vec![]),
            "{exit_shown}"
        );
    }
    restarted(&mut world, &abandoned, NEW);
    let again = step(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&again), [(1, 5)]);
    assert_eq!(again.admitted[0].shard.2, abandoned.shard.2 + 1);
}

fn rollback(id: u64) -> Command {
    Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: 1_000_000_000,
        },
        release: release(id, OLD),
    }
}

fn halted_past_the_bound(gate: &mut Gate, world: &mut World, action: &Action) {
    world.later(11_000);
    let late = tick(gate, world, Vec::new());
    let halt = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!((late.state, late.reason), halt);
    let resumed = step(gate, world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(
        (resumed.state, resumed.reason),
        halt,
        "the resume's own tick latches the halt again"
    );
    assert!(gate.unreleased().any(|held| held.id == action.id));
    let observation = world.observation();
    assert_eq!(
        gate.deliverable(action.id, &observation),
        Err(Reason::Halted)
    );
}

#[test]
fn a_rollback_behind_an_abandon_binds_the_abandoned_tenure_and_the_abandoned_copy_decides_its_canary()
 {
    let (mut gate, mut world, abandoned) = wave_to(1, 1);
    let both = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }, rollback(2)],
    );
    assert_eq!(both.decisions, [Decision::Accepted, Decision::Accepted]);
    let second = both.admitted[0];
    assert_eq!(
        (second.host, second.shard),
        (abandoned.host, abandoned.shard)
    );
    assert_ne!(second.id, abandoned.id);
    world.entry(1).exit = exit(abandoned.id, ExitStatus::Draining);
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read.state, read.reason),
        (State::Verifying, Some(Reason::Canary))
    );

    let (mut onto_old, mut old_world) = (gate.clone(), world.clone());
    restarted(&mut old_world, &abandoned, OLD);
    let verified = step(&mut onto_old, &mut old_world, Vec::new());
    assert!(
        onto_old.unreleased().all(|held| held.id != second.id),
        "the restart the abandoned copy started releases the rollback's canary"
    );
    assert_eq!(admitted_pairs(&verified), [(1, 5)]);

    let (mut onto_new, mut new_world) = (gate.clone(), world.clone());
    restarted(&mut new_world, &abandoned, NEW);
    step(&mut onto_new, &mut new_world, Vec::new());
    let observation = new_world.observation();
    assert_eq!(
        onto_new.deliverable(second.id, &observation),
        Err(Reason::Moved),
        "the record left the tenure the rollback's canary binds"
    );
    halted_past_the_bound(&mut onto_new, &mut new_world, &second);

    let (mut in_place, mut same_world) = (gate, world);
    same_world.entry(1).exit = exit(abandoned.id, resumed());
    step(&mut in_place, &mut same_world, Vec::new());
    let observation = same_world.observation();
    assert_eq!(in_place.deliverable(second.id, &observation), Ok(()));
    halted_past_the_bound(&mut in_place, &mut same_world, &second);
}

#[test]
fn an_unreleased_restart_whose_owner_shows_no_exit_halts_at_the_bound_and_a_resume_latches_again() {
    let (mut gate, mut world, action) = wave_to(2, 2);
    let waiting = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (waiting.state, waiting.reason),
        (State::Verifying, Some(Reason::HostCap))
    );
    halted_past_the_bound(&mut gate, &mut world, &action);
}

#[test]
fn an_abandoned_handoff_that_its_owner_then_runs_counts_from_the_tick_that_reads_its_exit() {
    let mut world = zone();
    let mut gate = gate();
    let first = handoff(&world, 2, 7);
    let admitted = step(&mut gate, &mut world, vec![first]);
    let abandoned = admitted.admitted[0];
    assert_eq!(flying(&gate, &mut world), (vec![2], 1));
    let second = handoff(&world, 3, 8);
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }, second],
    );
    assert_eq!(freed.decisions[0], Decision::Accepted);
    assert!(matches!(freed.decisions[1], Decision::Admitted(_)));
    assert_eq!(flying(&gate, &mut world), (vec![3], 1));
    world.entry(2).exit = exit(abandoned.id, ExitStatus::Draining);
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        flying(&gate, &mut world),
        (vec![2, 3], 2),
        "two hosts and two transfers in flight under caps of one"
    );
    assert_eq!(
        (read.state, read.hold_alarm, gate.halt()),
        (State::Verifying, false, None)
    );
}

#[test]
fn the_spacing_counts_from_the_abandoned_row_s_admission_and_holds_no_time_of_the_copy_s_restart() {
    let spacing_us = 200;
    let mut spaced = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, spacing_us).unwrap());
    spaced.rebuild([], [], [], None, 0).unwrap();
    let (mut gate, mut world, abandoned) = wave_on(spaced, 1, 5);
    step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    world.later(spacing_us);
    world.entry(5).exit = exit(abandoned.id, ExitStatus::Withdrawn);
    step(&mut gate, &mut world, Vec::new());
    restarted(&mut world, &abandoned, NEW);
    let returned_us = world.now_us;
    let again = step(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&again), [(1, 5)]);
    assert!(
        again.now_us - returned_us < spacing_us,
        "the second restart of host 1 is admitted {} after the first ended, under a spacing of {spacing_us}",
        again.now_us - returned_us
    );
}

#[test]
fn a_successor_takes_no_word_of_an_abandoned_restart_and_admits_it_again_under_its_id() {
    let (mut earlier, mut world, abandoned) = wave_to(2, 2);
    step(
        &mut earlier,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    let log: Vec<Action> = earlier.unreleased().copied().collect();
    let logged: Vec<(u64, u32)> = (log.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect();
    assert_eq!(logged, [(5, 6)], "the log holds the unverified actions");
    let members = earlier.members().unwrap();
    let owed: Vec<(u32, u64, bool)> = (members.colors[0].1.iter())
        .map(|member| (member.shard.get(), member.owner.get(), member.complete))
        .collect();
    assert_eq!(
        (owed, members.canary),
        (
            vec![(1, 1, true), (2, 2, false), (5, 1, true), (6, 5, false)],
            None
        ),
        "shard 2 reads as a member that owes its restart, as one the wave has yet to reach does"
    );
    let mut gate = Gate::succeeding(bounds(), &earlier);
    let rebuilt = gate.rebuild(log.clone(), [], earlier.kept(), Some(members), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(flying(&gate, &mut world), (vec![5], 0));

    let (mut running, mut shown) = (gate.clone(), world.clone());
    shown.entry(2).exit = exit(abandoned.id, ExitStatus::Draining);
    step(&mut running, &mut shown, Vec::new());
    assert_eq!(
        flying(&running, &mut shown),
        (vec![2, 5], 1),
        "the successor holds no row of the operation and charges its exit as a transfer"
    );

    let started = step(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    world.complete(&log[0]);
    let mut again = Vec::new();
    for _ in 0..4 {
        let outcome = step(&mut gate, &mut world, Vec::new());
        for action in &outcome.admitted {
            again.push(*action);
            world.complete(action);
        }
    }
    let second = (again.iter())
        .find(|action| action.shard.0 == abandoned.shard.0)
        .expect("the successor's wave reaches shard 2");
    assert_eq!(
        (second.id, second.shard, second.host),
        (abandoned.id, abandoned.shard, abandoned.host),
        "the abandoned identity is admitted a second time, at the tenure it was abandoned at"
    );
}

#[test]
fn an_exit_no_action_stands_behind_counts_a_host_and_a_transfer_while_it_reads_received() {
    let (mut gate, mut world, abandoned) = wave_to(2, 2);
    step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    assert_eq!(flying(&gate, &mut world), (vec![5], 0));
    let unheld = operation(0x5e);
    world.entry(2).exit = exit(unheld, ExitStatus::Received);
    for tick in 0..3 {
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(
            flying(&gate, &mut world),
            (vec![2, 5], 1),
            "tick {tick}: the report names no kind, and the gate charges the exit as a transfer"
        );
    }
    world.entry(2).exit = exit(unheld, resumed());
    step(&mut gate, &mut world, Vec::new());
    assert_eq!(flying(&gate, &mut world), (vec![5], 0));
}

#[test]
fn a_copy_its_owner_refused_under_a_roll_verifies_by_the_roll_s_restart_or_strands_its_action() {
    let waiting = (State::Verifying, Some(Reason::HostCap));
    let (mut gate, mut world, action) = wave_to(2, 2);
    world.entry(2).roll_active = Some(true);
    let rolling = step(&mut gate, &mut world, Vec::new());
    assert_eq!((rolling.state, rolling.reason), waiting);
    let observation = world.observation();
    assert_eq!(gate.deliverable(action.id, &observation), Err(Reason::Busy));

    let (mut onto_target, mut target_world) = (gate.clone(), world.clone());
    restarted(&mut target_world, &action, NEW);
    target_world.entry(2).roll_active = None;
    let released = step(&mut onto_target, &mut target_world, Vec::new());
    assert_eq!(
        admitted_pairs(&released),
        [(5, 6)],
        "the roll's restart onto the target build releases the restart whose copy the owner refused"
    );

    let (mut onto_old, mut old_world) = (gate.clone(), world.clone());
    restarted(&mut old_world, &action, OLD);
    old_world.entry(2).roll_active = None;
    step(&mut onto_old, &mut old_world, Vec::new());
    let observation = old_world.observation();
    assert_eq!(
        onto_old.deliverable(action.id, &observation),
        Err(Reason::Moved)
    );
    assert!(onto_old.unreleased().any(|held| held.id == action.id));

    world.entry(2).roll_active = None;
    let resumed = step(&mut gate, &mut world, Vec::new());
    assert_eq!((resumed.state, resumed.reason), waiting);
    let observation = world.observation();
    assert_eq!(
        gate.deliverable(action.id, &observation),
        Ok(()),
        "the roll resumed in place, and the gate judges a copy deliverable"
    );
    halted_past_the_bound(&mut gate, &mut world, &action);
    let back = step(&mut gate, &mut world, vec![rollback(2)]);
    assert_eq!(back.decisions, [Decision::Refused(Reason::Busy)]);
}

#[test]
fn an_owner_that_reads_recovering_holds_the_delivery_and_shows_the_wave_as_waiting() {
    let (mut gate, mut world, action) = wave_to(2, 2);
    world.entry(2).serving = Some(Serving::Recovering);
    let recovering = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (recovering.state, recovering.reason, recovering.hold_alarm),
        (State::Verifying, Some(Reason::HostCap), false)
    );
    let observation = world.observation();
    assert_eq!(
        gate.deliverable(action.id, &observation),
        Err(Reason::OwnerNotServing)
    );
    world.entry(2).serving = Some(Serving::Serving);
    step(&mut gate, &mut world, Vec::new());
    let observation = world.observation();
    assert_eq!(gate.deliverable(action.id, &observation), Ok(()));
    halted_past_the_bound(&mut gate, &mut world, &action);
}
