use super::rules::{gate_with, handoff};
use super::*;
use crate::failover::report::Ended;

const BOUND: u64 = 5_000;

type Read = (State, Option<Reason>, bool);

fn read(gate: &mut Gate, world: &mut World, later_us: u64, commands: Vec<Command>) -> Read {
    world.later(later_us);
    let outcome = tick(gate, world, commands);
    (outcome.state, outcome.reason, outcome.hold_alarm)
}

fn canary(gate: &mut Gate, world: &mut World) -> Action {
    let first = tick(gate, world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.admitted.len(), 1);
    first.admitted[0]
}

#[test]
fn a_wave_that_stands_still_raises_the_hold_alarm_whatever_it_waits_for() {
    let (mut gate, mut world) = (gate_with(2, 1), World::new());
    world.records.remove(&shard(5));
    let action = canary(&mut gate, &mut world);
    world.later(20);
    world.complete(&action);
    let named = world.records[&shard(1)].checkpoint;
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let short = |alarm| (State::Verifying, Some(Reason::Canary), alarm);
    assert_eq!(read(&mut gate, &mut world, 0, vec![]), short(false));
    let quarter = BOUND / 4;
    for (tick, alarm) in [(1, false), (2, false), (3, false), (4, true), (5, true)] {
        world.inputs.hosts = tick == 2;
        let wanted = match tick {
            2 => (State::Held, Some(Reason::Hosts), alarm),
            _ => short(alarm),
        };
        assert_eq!(
            read(&mut gate, &mut world, quarter, vec![]),
            wanted,
            "tick {tick}"
        );
    }
    let renewed = vec![renewal(A, release(1, NEW), 1)];
    assert_eq!(read(&mut gate, &mut world, 1, renewed), short(true));
    let (mut beside, mut at) = (gate.clone(), world.clone());
    let moved = tick(&mut beside, &mut at, vec![handoff(&world, 4, 7)]);
    assert_eq!((moved.admitted.len(), moved.hold_alarm), (1, true));
    world.records.get_mut(&shard(1)).unwrap().checkpoint = named;
    let steps = (State::Admitting, None, false);
    assert_eq!(read(&mut gate, &mut world, 1, vec![]), steps);
}

#[test]
fn a_step_of_the_wave_starts_the_count_and_a_handoff_or_a_host_that_rolls_does_not() {
    let (mut gate, mut world) = (gate_with(2, 1), World::new());
    let action = canary(&mut gate, &mut world);
    world.later(20);
    world.complete(&action);
    let next = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    world.complete(&next);
    for number in [3, 4] {
        world.entry(number).roll_active = Some(true);
        world.entry(number).exit = exit(operation(9), ExitStatus::Exited);
    }
    let waits = |alarm| (State::Verifying, Some(Reason::HostCap), alarm);
    assert_eq!(read(&mut gate, &mut world, 20, vec![]), waits(false));
    let held = read(&mut gate, &mut world, BOUND - 1, vec![]);
    assert_eq!(held, waits(false), "one microsecond short of the bound");
    assert_eq!(read(&mut gate, &mut world, 1, vec![]), waits(true));
    let (mut beside, mut at) = (gate.clone(), world.clone());
    let another = vec![start(A, release(2, NEW))];
    assert_eq!(read(&mut beside, &mut at, 1, another), waits(false));
    for number in [3, 4] {
        world.entry(number).roll_active = None;
    }
    let steps = (State::Admitting, None, false);
    assert_eq!(read(&mut gate, &mut world, 1, vec![]), steps);
    let last = gate.unreleased().next().copied().unwrap();
    world.complete(&last);
    world.inputs.operator = true;
    let operator = |alarm| (State::Held, Some(Reason::OperatorHold), alarm);
    assert_eq!(read(&mut gate, &mut world, 20, vec![]), operator(false));
    assert_eq!(read(&mut gate, &mut world, BOUND, vec![]), operator(true));
    world.inputs.operator = false;
    let another = vec![start(A, release(2, NEW))];
    assert_eq!(read(&mut gate, &mut world, 1, another), steps);
}

#[test]
fn a_hold_counts_from_its_first_tick_and_no_step_under_it_sets_the_count_back() {
    for installed in [true, false] {
        let (mut gate, mut world) = (gate_with(2, 1), World::new());
        let action = canary(&mut gate, &mut world);
        if !installed {
            let log = gate.logged();
            gate = Gate::new(bounds());
            gate.rebuild(log, [], None, world.now_us).unwrap();
        }
        world.inputs.operator = true;
        let held = |alarm| (State::Held, Some(Reason::OperatorHold), alarm);
        assert_eq!(read(&mut gate, &mut world, 20, vec![]), held(false));
        world.complete(&action);
        let short = read(&mut gate, &mut world, BOUND - 1, vec![]);
        assert_eq!(short, held(false), "installed {installed}");
        assert_eq!(gate.unreleased().count(), 0, "installed {installed}");
        let due = read(&mut gate, &mut world, 1, vec![]);
        assert_eq!(due, held(true), "installed {installed}");
        let another = vec![start(A, release(2, NEW))];
        let taken = read(&mut gate, &mut world, 1, another);
        assert_eq!(taken, held(true), "installed {installed}");
    }
}

#[test]
fn a_halt_a_done_color_and_a_gate_with_no_wave_run_no_count_but_under_a_hold() {
    let (mut gate, mut world) = (gate(), World::new());
    let command = handoff(&world, 1, 7);
    let moving = (State::Verifying, None, false);
    assert_eq!(read(&mut gate, &mut world, 1, vec![command]), moving);
    assert_eq!(read(&mut gate, &mut world, BOUND + 1, vec![]), moving);
    let late = (State::Halted, Some(Reason::ProgressUnverified), false);
    for later_us in [BOUND + 1, BOUND] {
        assert_eq!(read(&mut gate, &mut world, later_us, vec![]), late);
    }

    let (mut gate, mut world) = (gate_with(1, 1), World::new());
    let mut commands = vec![start(A, release(1, NEW))];
    for _ in 0..3 {
        world.later(20);
        let admitted = tick(&mut gate, &mut world, std::mem::take(&mut commands)).admitted;
        world.complete(&admitted[0]);
    }
    let done = (State::Done, None, false);
    for later_us in [20, BOUND, BOUND] {
        assert_eq!(read(&mut gate, &mut world, later_us, vec![]), done);
    }
    world.inputs.operator = true;
    let held = |alarm| (State::Held, Some(Reason::OperatorHold), alarm);
    assert_eq!(read(&mut gate, &mut world, BOUND, vec![]), held(false));
    assert_eq!(read(&mut gate, &mut world, BOUND, vec![]), held(true));
}

#[test]
fn an_admission_in_the_place_of_a_restart_that_its_owner_outran_is_no_step_of_the_wave() {
    for sent in [false, true] {
        let (mut gate, mut world) = (gate_with(2, 1), solo());
        let first = world.observation();
        let mut last = gate.tick(&first, vec![start(A, release(1, NEW))]).admitted[0];
        for (tick, alarm) in [(1, false), (2, false), (3, false), (4, true), (5, true)] {
            if sent {
                gate.sent(last.id);
            }
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.attempts += 1;
            let entry = VolumeEntry {
                ended: Some(Ended::Fault),
                ..serving_entry(record)
            };
            world.entries.insert(shard(1), entry);
            world.later(BOUND / 4);
            let read = gate.tick(&world.observation(), Vec::new());
            assert_eq!(admitted_pairs(&read), [(1, 1)], "sent {sent}, tick {tick}");
            assert_eq!(read.hold_alarm, alarm, "sent {sent}, tick {tick}");
            last = read.admitted[0];
        }
        world.complete(&last);
        let steps = (State::Admitting, None, false);
        assert_eq!(
            read(&mut gate, &mut world, 20, vec![]),
            steps,
            "sent {sent}"
        );
        let next = gate.unreleased().next().copied().unwrap();
        assert_eq!(next.shard.0, shard(5), "sent {sent}");
    }
}
