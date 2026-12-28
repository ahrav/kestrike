use super::baseline::rollback_of;
use super::rules::handoff;
use super::*;

/// A refused handoff, the tick's reason and the delivery check each read `OperatorHold` while both inputs stand.
/// When one input clears, all three report the reason for the remaining input.
#[test]
fn the_gate_names_the_operator_s_hold_ahead_of_the_hosts_input_and_the_other_once_one_clears() {
    type Set = fn(&mut World, bool);
    let operator: Set = |world, held| world.inputs.operator = held;
    let hosts: Set = |world, held| world.inputs.hosts = held;
    let orders = [
        (operator, Reason::Hosts, "the operator's hold clears first"),
        (hosts, Reason::OperatorHold, "the hosts input clears first"),
    ];
    for (clear, left, name) in orders {
        let mut world = World::new();
        let mut gate = gate();
        let first = handoff(&world, 1, 7);
        let admitted = gate.tick(&world.observation(), vec![first]).admitted[0];
        let mut read = |world: &mut World| {
            world.later(1);
            let second = handoff(world, 2, 8);
            let outcome = gate.tick(&world.observation(), vec![second]);
            let delivery = gate.deliverable(admitted.id, &world.observation());
            (outcome.decisions, outcome.state, outcome.reason, delivery)
        };
        let held = |reason: Reason| {
            let refused = vec![Decision::Refused(reason)];
            (refused, State::Held, Some(reason), Err(reason))
        };
        operator(&mut world, true);
        hosts(&mut world, true);
        assert_eq!(read(&mut world), held(Reason::OperatorHold), "{name}");
        clear(&mut world, false);
        assert_eq!(read(&mut world), held(left), "{name}");
        operator(&mut world, false);
        hosts(&mut world, false);
        let (.., delivery) = read(&mut world);
        assert_eq!(delivery, Ok(()), "{name}");
    }
}

/// A `Rollback` under the operator's hold reads `Accepted`, and its tick and the next admit no restart.
/// The first tick that reads the hold clear admits the release's first restart with no further command.
#[test]
fn a_rollback_under_the_operator_s_hold_restarts_nothing_until_a_tick_reads_the_hold_clear() {
    let mut world = solo();
    let mut gate = gate();
    world.inputs.operator = true;
    let held = (State::Held, Some(Reason::OperatorHold), vec![]);
    let installed = tick(&mut gate, &mut world, vec![rollback_of(release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    let read = |outcome: &TickOutcome| (outcome.state, outcome.reason, admitted_pairs(outcome));
    assert_eq!(read(&installed), held);
    let members = gate.members().expect("an installed release");
    assert_eq!((members.release, members.target), (1, NEW));
    world.later(20);
    assert_eq!(read(&tick(&mut gate, &mut world, Vec::new())), held);
    world.later(20);
    world.inputs.operator = false;
    let cleared = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&cleared), (State::Admitting, None, vec![(1, 1)]));
}

#[test]
fn a_due_retry_waits_under_the_operator_s_hold_and_is_admitted_once_a_tick_reads_it_clear() {
    for transfer in [false, true] {
        let mut world = solo();
        let mut gate = gate();
        let first = match transfer {
            true => handoff(&world, 1, 7),
            false => start(A, release(1, NEW)),
        };
        let action = tick(&mut gate, &mut world, vec![first]).admitted[0];
        world.later(1);
        world.entry(1).exit = exit(action.id, resumed());
        let read = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read.reason, Some(Reason::Resumed), "transfer: {transfer}");
        world.inputs.operator = true;
        world.later(100);
        let held = tick(&mut gate, &mut world, Vec::new());
        let unreleased =
            |gate: &Gate| -> Vec<ExitOperation> { gate.unreleased().map(|row| row.id).collect() };
        assert_eq!(
            (held.state, held.reason, held.admitted.len()),
            (State::Held, Some(Reason::OperatorHold), 0),
            "transfer: {transfer}"
        );
        assert_eq!(unreleased(&gate), [action.id], "transfer: {transfer}");
        world.later(1);
        world.inputs.operator = false;
        let cleared = tick(&mut gate, &mut world, Vec::new());
        let [retry] = cleared.admitted[..] else {
            panic!("one retry behind the clear: {cleared:?}");
        };
        assert_eq!(
            (retry.retry, retry.shard, retry.host),
            (1, action.shard, action.host),
            "transfer: {transfer}"
        );
        assert_eq!(unreleased(&gate), [retry.id], "transfer: {transfer}");
    }
}

#[test]
fn the_hold_alarm_runs_under_the_operator_s_hold_on_a_gate_with_no_wave() {
    let mut world = World::new();
    let mut gate = gate();
    world.inputs.operator = true;
    let read = |outcome: TickOutcome| (outcome.state, outcome.reason, outcome.hold_alarm);
    let held = |alarm: bool| (State::Held, Some(Reason::OperatorHold), alarm);
    assert_eq!(read(tick(&mut gate, &mut world, Vec::new())), held(false));
    world.later(4_999);
    assert_eq!(read(tick(&mut gate, &mut world, Vec::new())), held(false));
    world.later(1);
    assert_eq!(read(tick(&mut gate, &mut world, Vec::new())), held(true));
    world.later(1);
    world.inputs.operator = false;
    let cleared = (State::Idle, Some(Reason::NoWave), false);
    assert_eq!(read(tick(&mut gate, &mut world, Vec::new())), cleared);
}

#[test]
fn a_tick_refused_whole_under_the_operator_s_hold_reads_inventory_and_leaves_the_progress_halt_to_the_tick_that_grades()
 {
    use super::complete::{HELD, crowded, read};
    let (mut gate, mut world, extra) = crowded();
    let canary = gate.unreleased().next().copied().unwrap();
    world.inputs.operator = true;
    let fitting = tick(&mut gate, &mut world, Vec::new());
    let under_hold = (State::Held, Some(Reason::OperatorHold));
    assert_eq!(read(&fitting), under_hold);
    assert_eq!(fitting.admitted, []);
    world.omitted.clone_from(&extra);
    world.later(20_000);
    let refused = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&refused), HELD);
    assert_eq!(refused.admitted, []);
    assert_eq!(gate.halt(), None);
    let delivery = gate.deliverable(canary.id, &world.observation());
    assert_eq!(delivery, Err(Reason::Inventory));
    world.omitted.clear();
    world.later(20);
    let graded = tick(&mut gate, &mut world, Vec::new());
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!(read(&graded), halted);
    assert_eq!(graded.admitted, []);
}
