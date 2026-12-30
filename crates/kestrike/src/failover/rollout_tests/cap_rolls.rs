use super::abandoned::cancel_resumed;
use super::gate::solo;
use super::handover::successor;
use super::host_move::{host_move, ownerless};
use super::rules::{gate_with, handoff};
use super::*;
use crate::failover::report::{EndedExit, Restart};

const FREE: (State, Option<Reason>) = (State::Admitting, None);
const FULL: (State, Option<Reason>) = (State::Verifying, Some(Reason::HostCap));

fn roll(world: &mut World, at: u32) {
    world.entry(at).roll_active = Some(true);
}

fn started(gate: &mut Gate, world: &mut World) -> (State, Option<Reason>) {
    let outcome = tick(gate, world, vec![start(A, release(1, NEW))]);
    let admitted = match outcome.state {
        State::Admitting => vec![(1, 1)],
        _ => Vec::new(),
    };
    assert_eq!(admitted_pairs(&outcome), admitted);
    (outcome.state, outcome.reason)
}

fn unsent() -> (Gate, World, Action) {
    let (mut gate, mut world) = (gate(), World::new());
    let commands = vec![start(A, release(1, NEW))];
    let first = gate.tick(&world.observation(), commands);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (gate, world, first.admitted[0])
}

#[test]
fn a_wave_at_a_cap_of_one_ends_in_a_zone_whose_rolls_leave_no_tick_free() {
    let (mut gate, mut world) = (gate(), World::new());
    let mut commands = vec![start(A, release(1, NEW))];
    let (mut order, mut done) = (Vec::new(), 0);
    let mut waiting: Vec<Action> = Vec::new();
    for round in 0..80 {
        world.later(20);
        let rolling = [2, 3, 1, 4][round % 4];
        for at in 1..=5 {
            world.entry(at).roll_active = Some(at == rolling);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        order.extend(admitted_pairs(&outcome));
        if outcome.state == State::Done && done < 2 {
            done += 1;
            commands.extend((done == 1).then(|| start(B, release(1, NEW))));
        }
        let view = world.observation();
        let (taken, left): (Vec<Action>, Vec<Action>) =
            (waiting.into_iter()).partition(|action| gate.deliverable(action.id, &view).is_ok());
        taken.iter().for_each(|action| world.complete(action));
        waiting = [left, outcome.admitted].concat();
    }
    assert_eq!(done, 2, "{order:?}");
    assert_eq!(order, [(1, 1), (1, 5), (2, 2), (3, 3), (4, 4)]);
}

#[test]
fn a_restart_admitted_on_the_one_free_tick_leaves_beside_a_roll_on_each_later_one() {
    let (mut gate, mut world, action) = unsent();
    roll(&mut world, 2);
    for _ in 0..3 {
        world.later(20);
        gate.tick(&world.observation(), Vec::new());
        assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));
    }
}

#[test]
fn a_rolling_partner_refuses_an_admission_and_a_delivery_at_a_cap_of_one() {
    for (standby, reason) in [(3, Reason::StandbyInFlight), (4, Reason::OwnerInFlight)] {
        let mut world = solo();
        world.put(shard_record(1, 1, Some(standby)));
        let (mut late, mut later) = (gate(), world.clone());
        let commands = vec![start(A, release(1, NEW))];
        let first = late.tick(&later.observation(), commands);
        roll(&mut later, 3);
        let delivery = late.deliverable(first.admitted[0].id, &later.observation());
        assert_eq!(delivery, Err(reason));
        roll(&mut world, 3);
        let refused = started(&mut gate(), &mut world);
        assert_eq!(refused, (State::Held, Some(reason)));
    }
}

#[test]
fn a_roll_counts_where_the_report_shows_a_request_or_is_stale() {
    type Spoil = fn(&mut World);
    let alone: [(&str, Spoil); 2] = [
        ("a roll and no request", |_| {}),
        ("a roll behind a request that resumed in place", |world| {
            world.entry(2).exit = exit(operation(9), resumed());
        }),
    ];
    for (name, spoil) in alone {
        let mut world = World::new();
        roll(&mut world, 2);
        spoil(&mut world);
        assert_eq!(started(&mut gate(), &mut world), FREE, "{name}");
    }
    for status in [
        ExitStatus::Received,
        ExitStatus::Draining,
        ExitStatus::Withdrawn,
        ExitStatus::Waiting,
        ExitStatus::Restarting(Restart::Planned),
        ExitStatus::Exited,
        ExitStatus::Overtaken,
    ] {
        let mut world = World::new();
        roll(&mut world, 2);
        world.entry(2).exit = exit(operation(9), status);
        assert_eq!(started(&mut gate(), &mut world), FULL, "{status:?}");
    }
    let mut world = World::new();
    roll(&mut world, 2);
    world.put(shard_record(7, 2, Some(4)));
    world.entry(7).exit = exit(operation(9), ExitStatus::Draining);
    assert_eq!(started(&mut gate(), &mut world), FULL, "another entry");

    for (fresh, wanted) in [(true, None), (false, Some(Reason::HostCap))] {
        let mut world = World::new();
        roll(&mut world, 2);
        world.hosts.get_mut(&host(2)).unwrap().fresh = fresh;
        let command = handoff(&world, 1, 7);
        let answer = tick(&mut gate(), &mut world, vec![command]).decisions[0];
        let refusal = match answer {
            Decision::Refused(reason) => Some(reason),
            _ => None,
        };
        assert_eq!(refusal, wanted, "fresh {fresh}");
    }
}

#[test]
fn a_host_counts_from_the_tick_on_which_its_roll_ends_and_a_requested_exit_begins() {
    let (mut gate, mut world, action) = unsent();
    let mut read = |rolls: bool, status: Option<ExitStatus>| {
        world.later(20);
        world.entry(2).roll_active = Some(rolls);
        world.entry(2).exit = status.and_then(|status| exit(operation(9), status));
        gate.deliverable(action.id, &world.observation())
    };
    assert_eq!(read(true, None), Ok(()));
    let begun = read(false, Some(ExitStatus::Received));
    assert_eq!(begun, Err(Reason::HostCap));
    assert_eq!(read(true, Some(resumed())), Ok(()));
}

fn handed(gate: &mut Gate, world: &mut World) {
    let command = handoff(world, 2, 7);
    let outcome = tick(gate, world, vec![command]);
    assert_eq!(admitted_pairs(&outcome), [(2, 2)]);
}

fn abandoned(gate: &mut Gate, world: &mut World) {
    handed(gate, world);
    let id = operation(7);
    let outcome = tick(gate, world, vec![Command::Abandon { id }]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
}

#[test]
fn a_rolling_host_that_the_gate_holds_counts_on_the_gate_and_on_each_gate_built_from_it() {
    type Road = fn(&Gate, &World) -> Gate;
    let roads: [(&str, Road); 3] = [
        ("the gate", |gate, _| gate.clone()),
        ("a gate rebuilt from the log", |gate, world| {
            let mut next = super::gate();
            next.rebuild(gate.logged(), [], None, world.now_us).unwrap();
            next
        }),
        ("a gate that takes the record", successor),
    ];
    type Hold = fn(&mut Gate, &mut World);
    let cases: [(&str, Hold, u32, usize); 4] = [
        ("nothing held", |_, _| {}, 2, 1),
        ("an unreleased handoff of the host", handed, 2, 0),
        ("an unreleased handoff onto the host", handed, 4, 0),
        (
            "an abandoned handoff that resumed",
            |gate, world| {
                abandoned(gate, world);
                let action = *gate.abandoned().next().unwrap();
                cancel_resumed(world, &action);
                tick(gate, world, Vec::new());
            },
            2,
            1,
        ),
    ];
    for (name, hold, rolling, rolls) in cases {
        let (mut first, mut world) = (gate(), World::new());
        hold(&mut first, &mut world);
        roll(&mut world, rolling);
        for (road, take) in roads {
            let gate = take(&first, &world);
            let flight = gate.flight(&world.observation());
            assert!(flight.hosts.contains(&host(u64::from(rolling))));
            assert_eq!(flight.rolls.len(), rolls, "{name}, {road}");
        }
    }
}

#[test]
fn a_rolling_host_with_an_abandoned_action_a_slot_or_a_move_counts() {
    let (mut first, mut world) = (gate(), World::new());
    abandoned(&mut first, &mut world);
    roll(&mut world, 2);
    for gate in [successor(&first, &world), first] {
        assert_eq!(gate.abandoned().count(), 1);
        let flight = gate.flight(&world.observation());
        assert_eq!((flight.hosts, flight.rolls.len()), (vec![host(2)], 0));
    }

    let (mut gate, mut world, action) = unsent();
    gate.sent(action.id);
    world.later(20);
    world.complete(&action);
    roll(&mut world, 5);
    let released = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(released.reason, Some(Reason::Busy));
    assert_eq!(gate.unreleased().count(), 0);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.rolls.len()), (vec![host(1)], 0));

    let (mut gate, mut world) = (gate_with(2, 1), ownerless());
    roll(&mut world, 3);
    let moved = tick(&mut gate, &mut world, vec![host_move(4)]);
    assert_eq!(moved.decisions, [Decision::Accepted]);
    let mut left = serving_entry(&shard_record(4, 4, Some(2)));
    left.roll_active = Some(true);
    world.departed.push((host(4), left));
    let flight = gate.flight(&world.observation());
    assert_eq!(
        (flight.hosts, flight.rolls.len()),
        (vec![host(3), host(4)], 1)
    );
}

/// A gate at a cap of `cap` hosts whose actions have no progress bound.
fn patient(cap: u32) -> Gate {
    let bounds = Bounds::new(cap, 1, 10, u64::MAX, u64::MAX, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

#[test]
fn a_roll_counts_once_its_tenure_has_shown_it_past_its_longest_time() {
    let (mut gate, mut world) = (patient(1), World::new());
    let commands = vec![start(A, release(1, NEW))];
    let action = gate.tick(&world.observation(), commands).admitted[0];
    let capped = Err(Reason::HostCap);
    for _ in 0..2 {
        let record = world.records.get_mut(&shard(2)).unwrap();
        record.attempts += 1;
        let entry = serving_entry(record);
        world.entries.insert(shard(2), entry);
        roll(&mut world, 2);
        for (later_us, wanted) in [(20, Ok(())), (LONGEST_ROLL_US, Ok(())), (1, capped)] {
            world.later(later_us);
            gate.tick(&world.observation(), Vec::new());
            let read = gate.deliverable(action.id, &world.observation());
            assert_eq!(read, wanted, "{later_us}");
        }
        let mut over_the_log = super::gate();
        let log = over_the_log.rebuild(gate.logged(), [], None, world.now_us);
        assert_eq!(log, Ok(()));
        let next = [
            (gate.clone(), 0),
            (successor(&gate, &world), 0),
            (over_the_log, 1),
        ];
        for (mut anew, wanted) in next {
            anew.tick(&world.observation(), Vec::new());
            assert_eq!(anew.flight(&world.observation()).rolls.len(), wanted);
        }
    }
}

#[test]
fn a_rollback_restarts_each_owner_whose_roll_outlasted_its_longest_time() {
    let fix = [0x2F; 32];
    let command = |target| {
        let mut release = release(3, target);
        release.formats.push((fix, FormatSet::current()));
        let (release, authorization) = (
            release,
            Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target,
                until_us: u64::MAX,
            },
        );
        match target == OLD {
            true => Command::Rollback {
                release,
                authorization,
                order: mint(),
            },
            false => Command::Start {
                release,
                authorization,
                order: mint(),
            },
        }
    };
    let whole = [(1, 1), (1, 5), (2, 2)];
    for (name, target, stood_us, wanted) in [
        (
            "a rollback behind the bound",
            OLD,
            LONGEST_ROLL_US + 1,
            &whole[..],
        ),
        (
            "a rollback inside the bound",
            OLD,
            LONGEST_ROLL_US - 400,
            &[],
        ),
        ("a start behind the bound", fix, LONGEST_ROLL_US + 1, &[]),
    ] {
        let mut world = World::new();
        let mut gate = gate();
        let mut commands = vec![start(A, release(1, NEW))];
        for _ in 0..4 {
            world.later(20);
            let read = tick(&mut gate, &mut world, std::mem::take(&mut commands));
            read.admitted
                .iter()
                .for_each(|action| world.complete(action));
        }
        [1, 2].into_iter().for_each(|at| roll(&mut world, at));
        world.later(20);
        tick(&mut gate, &mut world, Vec::new());
        world.later(stood_us);
        let mut commands = vec![command(target)];
        let (mut order, mut waiting) = (Vec::new(), Vec::<Action>::new());
        let mut delivered: Vec<(u64, u32)> = Vec::new();
        for _ in 0..12 {
            let read = tick(&mut gate, &mut world, std::mem::take(&mut commands));
            let accepted = |decision: &Decision| *decision == Decision::Accepted;
            assert!(read.decisions.iter().all(accepted), "{name}");
            assert!(gate.unreleased().count() < 2, "{name}: {order:?}");
            order.extend(admitted_pairs(&read));
            let view = world.observation();
            let (taken, left): (Vec<Action>, Vec<Action>) = (waiting.into_iter())
                .partition(|action| gate.deliverable(action.id, &view).is_ok());
            for action in &taken {
                delivered.push((action.host.get(), action.shard.0.get()));
                world.complete(action);
                world.hosts.get_mut(&action.host).unwrap().digest = Some(target);
            }
            waiting = [left, read.admitted].concat();
            world.later(20);
        }
        assert_eq!((&order[..], &delivered[..]), (wanted, wanted), "{name}");
        assert_eq!(waiting, [], "{name}");
    }
}

#[test]
fn a_rollback_asks_an_owner_past_its_roll_once_the_reports_show_the_roll_past_its_time_with_no_gap()
{
    let (mut gate, mut world) = (patient(1), World::new());
    let back = vec![super::handed::rollback(A, release(2, OLD))];
    let action = gate.tick(&world.observation(), back).admitted[0];
    roll(&mut world, 1);
    let mut read = |later_us: u64, sealed: bool, reported: bool| {
        match sealed {
            true => world.later(later_us),
            false => world.now_us += later_us,
        }
        world.unreported = (!reported).then_some(shard(1)).into_iter().collect();
        gate.tick(&world.observation(), Vec::new());
        gate.deliverable(action.id, &world.observation())
    };
    let busy = Err(Reason::Busy);
    assert_eq!(read(20, true, true), busy);
    assert_eq!(read(LONGEST_ROLL_US + 1, false, true), busy, "read again");
    assert_eq!(read(1, true, true), Ok(()), "a report past the time");
    assert_ne!(read(20, true, false), Ok(()), "the gap");
    assert_eq!(read(20, true, true), busy, "behind the gap");
    assert_eq!(read(LONGEST_ROLL_US, true, true), busy);
    assert_eq!(read(1, true, true), Ok(()), "the time anew");
}

#[test]
fn a_rolling_host_counts_beside_an_owner_entry_that_states_no_roll() {
    let unread = |states: Option<bool>, first: bool| {
        let mut world = World::new();
        world.put(shard_record(7, 2, Some(4)));
        world.entry(2).roll_active = Some(first);
        world.entry(7).roll_active = states;
        started(&mut gate(), &mut world)
    };
    for (states, first, wanted) in [
        (None, true, FULL),
        (Some(false), true, FREE),
        (Some(true), true, FREE),
        (None, false, FREE),
    ] {
        assert_eq!(unread(states, first), wanted, "{states:?} beside {first}");
    }
}

#[test]
fn a_rolling_host_counts_unless_each_owner_that_the_records_name_on_it_serves_or_rolls() {
    type Row = (&'static str, fn(&mut World), (State, Option<Reason>));
    let rows: [Row; 7] = [
        ("each serves", |_| {}, FREE),
        ("the other rolls", |world| roll(world, 7), FREE),
        (
            "left out of the report",
            |world| world.unreported.push(shard(7)),
            FULL,
        ),
        (
            "recovering",
            |world| world.entry(7).serving = Some(Serving::Recovering),
            FULL,
        ),
        ("withheld", |world| world.entry(7).withheld = true, FULL),
        (
            "at an earlier tenure",
            |world| world.records.get_mut(&shard(7)).unwrap().attempts += 1,
            FULL,
        ),
        (
            "the roll itself at an earlier tenure",
            |world| world.records.get_mut(&shard(2)).unwrap().attempts += 1,
            FULL,
        ),
    ];
    for (name, spoil, wanted) in rows {
        let mut world = World::new();
        world.put(shard_record(7, 2, Some(4)));
        world.entry(7).roll_active = Some(false);
        roll(&mut world, 2);
        spoil(&mut world);
        assert_eq!(started(&mut gate(), &mut world), wanted, "{name}");
    }
}

#[test]
fn a_host_in_its_own_roll_takes_a_place_against_a_move_and_none_against_a_restart() {
    for (cap, wanted) in [
        (1, Decision::Refused(Reason::HostCap)),
        (2, Decision::Accepted),
    ] {
        let mut world = ownerless();
        roll(&mut world, 3);
        let answer = tick(&mut gate_with(cap, 1), &mut world, vec![host_move(4)]);
        assert_eq!(answer.decisions, [wanted], "a cap of {cap}");
    }
}

#[test]
fn a_waiting_entry_leaves_a_rolling_host_out_unless_it_shows_a_roll_itself() {
    for (role, rolls, wanted) in [
        (RecordedRole::Unrecorded, None, FREE),
        (RecordedRole::Unrecorded, Some(true), FULL),
        (RecordedRole::Standby, Some(true), FULL),
    ] {
        let mut world = World::new();
        roll(&mut world, 2);
        let mut waiting = standby_entry(&shard_record(3, 3, Some(2)));
        (waiting.role, waiting.roll_active) = (Some(role), rolls);
        world.departed.push((host(2), waiting));
        let read = started(&mut gate(), &mut world);
        assert_eq!(read, wanted, "{role:?} {rolls:?}");
    }
}

#[test]
fn a_standby_s_row_at_the_tenure_of_a_roll_past_its_time_charges_no_host_of_its_own() {
    let mut world = World::new();
    for (number, color) in [(5, B), (6, A)] {
        let mut hosted = world.hosts[&host(4)].clone();
        hosted.placement = placed(number as u32, color);
        world.hosts.insert(host(number), hosted);
    }
    world.put(shard_record(6, 5, Some(6)));
    let (mut gate, mut world) = returned_in(world, 2);
    let mut waiting = standby_entry(&world.records[&shard(2)]);
    waiting.tenure = world.entry(2).tenure;
    world.departed.push((host(5), waiting));
    roll(&mut world, 2);
    world.later(20);
    gate.tick(&world.observation(), Vec::new());
    world.later(LONGEST_ROLL_US + 1);
    roll(&mut world, 6);
    gate.tick(&world.observation(), Vec::new());
    let (_, decision) = asked(&gate, &mut world, 1);
    assert!(matches!(decision, Decision::Admitted(_)), "{decision:?}");
}

#[test]
fn a_report_that_leaves_a_rolling_owner_out_gives_its_roll_no_second_time() {
    let (mut gate, mut world) = (patient(1), World::new());
    roll(&mut world, 2);
    let mut waiting = standby_entry(&world.records[&shard(2)]);
    (waiting.role, waiting.tenure) = (Some(RecordedRole::Unrecorded), world.entry(2).tenure);
    world.departed.push((host(3), waiting));
    let mut read = |later_us: u64, reported: bool| {
        world.later(later_us);
        world.unreported = (!reported).then_some(shard(2)).into_iter().collect();
        gate.tick(&world.observation(), Vec::new());
        gate.flight(&world.observation()).rolls
    };
    assert_eq!(read(20, true), [host(2)]);
    assert_eq!(read(LONGEST_ROLL_US, false), []);
    assert_eq!(read(1, true), [], "the same roll behind the gap");
    let mut turn = |rolls: bool| {
        world.entry(2).roll_active = Some(rolls);
        world.later(20);
        gate.tick(&world.observation(), Vec::new());
        gate.flight(&world.observation()).rolls
    };
    assert_eq!(turn(false), []);
    assert_eq!(turn(true), [host(2)], "a roll behind a read of its end");
}

/// The first color has returned under a `Rollback`, which stays the gate's newest wave.
fn returned() -> (Gate, World) {
    returned_in(World::new(), 1)
}

fn returned_in(mut world: World, cap: u32) -> (Gate, World) {
    let mut gate = patient(cap);
    let mut commands = vec![super::handed::rollback(A, release(2, OLD))];
    let mut last = (State::Idle, None);
    for _ in 0..80 {
        let read = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        last = (read.state, read.reason);
        if last == (State::Done, None) {
            return (gate, world);
        }
        for action in &read.admitted {
            world.complete(action);
            world.hosts.get_mut(&action.host).unwrap().digest = Some(OLD);
        }
        world.later(20);
    }
    panic!("the rollback stands {last:?}");
}

fn asked(gate: &Gate, world: &mut World, at: u32) -> (Gate, Decision) {
    let mut gate = gate.clone();
    let command = handoff(world, at, 7);
    let decision = gate.tick(&world.observation(), vec![command]).decisions[0];
    (gate, decision)
}

#[test]
fn a_rollback_opens_an_owner_past_its_roll_to_its_own_restarts_and_to_no_handoff() {
    let (mut gate, mut world) = returned();
    let (mut late, admitted) = asked(&gate, &mut world, 2);
    let Decision::Admitted(action) = admitted else {
        panic!("{admitted:?}");
    };
    roll(&mut world, 2);
    for later_us in [20, LONGEST_ROLL_US + 1] {
        world.later(later_us);
        late.tick(&world.observation(), Vec::new());
        let copy = late.deliverable(action.id, &world.observation());
        assert_eq!(copy, Err(Reason::Busy), "the copy, {later_us} on");
        gate.tick(&world.observation(), Vec::new());
        let (_, decision) = asked(&gate, &mut world, 2);
        assert_eq!(
            decision,
            Decision::Refused(Reason::Busy),
            "the admission, {later_us} on"
        );
    }
}

#[test]
fn behind_a_rollback_a_roll_past_its_time_takes_a_place_against_a_handoff_of_another_host() {
    let (mut gate, mut world) = returned();
    roll(&mut world, 2);
    world.later(20);
    gate.tick(&world.observation(), Vec::new());
    let (_, inside) = asked(&gate, &mut world, 1);
    assert!(matches!(inside, Decision::Admitted(_)), "{inside:?}");
    world.later(LONGEST_ROLL_US + 1);
    gate.tick(&world.observation(), Vec::new());
    let (_, past) = asked(&gate, &mut world, 1);
    assert_eq!(past, Decision::Refused(Reason::HostCap));
}

#[test]
fn an_ended_exit_neither_counts_a_rolling_host_nor_leaves_it_out() {
    for (present, kept, wanted) in [
        (None, ExitStatus::Draining, FREE),
        (Some(ExitStatus::Draining), resumed(), FULL),
    ] {
        let mut world = World::new();
        roll(&mut world, 2);
        let entry = world.entry(2);
        entry.exit = present.and_then(|status| exit(operation(9), status));
        entry.ended_exit = Some(EndedExit {
            exit: exit(operation(8), kept).unwrap(),
            tenure: entry.tenure.unwrap(),
            withdrawal: None,
        });
        assert_eq!(
            started(&mut gate(), &mut world),
            wanted,
            "{present:?} over {kept:?}"
        );
    }
}
