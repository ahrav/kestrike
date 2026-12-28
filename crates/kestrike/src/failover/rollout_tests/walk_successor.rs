use super::baseline::rollback_of;
use super::complete::read;
use super::*;

const UNSENT: (State, Option<Reason>) = (State::Verifying, None);
const UNVERIFIED: (State, Option<Reason>) = (State::Halted, Some(Reason::ProgressUnverified));
const HOLD: (State, Option<Reason>) = (State::Held, Some(Reason::OperatorHold));

fn log_of_a_wave_lost_behind_an_admission(color: Color) -> (Vec<Action>, World) {
    let (mut gate, mut world) = (gate(), World::new());
    let mut log = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    if color == A {
        return (log, world);
    }
    loop {
        let last = *log.last().unwrap();
        if world.records[&last.shard.0].attempts == last.shard.2 {
            world.complete(&last);
        }
        world.later(20);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        log.extend(outcome.admitted);
        if outcome.state == State::Done {
            world.later(20);
            log.extend(tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]).admitted);
            return (log, world);
        }
    }
}

fn rebuilt_from_the_log(log: &[Action], world: &mut World) -> Gate {
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    gate.rebuild(log.iter().copied(), [], None, world.now_us)
        .unwrap();
    world.later(20);
    let halted = tick(&mut gate, world, Vec::new());
    assert_eq!(read(&halted), (State::Halted, Some(Reason::Halted)));
    gate
}

fn delivery(gate: &mut Gate, world: &mut World, action: &Action) -> Result<(), Reason> {
    gate.deliverable(action.id, &world.observation())
}

fn rebuilt_and_resumed(log: &[Action], world: &mut World) -> Gate {
    let mut gate = rebuilt_from_the_log(log, world);
    world.later(20);
    let outcome = tick(&mut gate, world, vec![resumption()]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    assert_eq!((read(&outcome), gate.unreleased().count()), (UNSENT, 1));
    let last = log.last().unwrap();
    assert_eq!(delivery(&mut gate, world, last), Err(Reason::Authorization));
    gate
}

fn sends_behind_a_start_of(started: Color, lost: Color) {
    let (log, mut world) = log_of_a_wave_lost_behind_an_admission(lost);
    let mut gate = rebuilt_and_resumed(&log, &mut world);
    world.later(20);
    let command = vec![start(started, release(1, NEW))];
    let outcome = tick(&mut gate, &mut world, command);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    let last = log.last().unwrap();
    assert_eq!(delivery(&mut gate, &mut world, last), Ok(()));
}

#[test]
fn a_gate_from_the_log_alone_sends_the_first_color_s_restart_behind_a_start_of_that_color() {
    sends_behind_a_start_of(A, A);
}

#[test]
fn a_gate_from_the_log_alone_sends_a_later_color_s_restart_behind_a_start_of_that_color() {
    sends_behind_a_start_of(B, B);
}

#[test]
fn a_start_of_the_finished_first_color_sends_the_later_color_s_restart() {
    sends_behind_a_start_of(A, B);
}

#[test]
fn past_the_bound_an_abandon_alone_frees_a_gate_from_the_log_alone() {
    for color in [A, B] {
        let (log, mut world) = log_of_a_wave_lost_behind_an_admission(color);
        let mut gate = rebuilt_and_resumed(&log, &mut world);
        let last = *log.last().unwrap();
        world.later(10_001);
        assert_eq!(read(&tick(&mut gate, &mut world, Vec::new())), UNVERIFIED);
        let (accepted, refused) = (Decision::Accepted, Decision::Refused);
        let wave = |color| start(color, release(1, NEW));
        let back = || rollback_of(release(2, OLD));
        let sends = [
            (vec![resumption()], vec![accepted]),
            (vec![wave(color)], vec![refused(Reason::Halted)]),
            (vec![back()], vec![refused(Reason::Busy)]),
            (vec![resumption(), wave(A)], vec![accepted, accepted]),
        ];
        for (commands, decisions) in sends {
            world.later(20);
            let outcome = tick(&mut gate, &mut world, commands);
            let answer = (outcome.decisions, outcome.state);
            assert_eq!(answer, (decisions, State::Halted), "{color:?}");
            assert_eq!(delivery(&mut gate, &mut world, &last), Err(Reason::Halted));
        }
        world.later(20);
        let commands = vec![Command::Abandon { id: last.id }, back()];
        let outcome = tick(&mut gate, &mut world, commands);
        assert_eq!(outcome.decisions, [accepted, accepted]);
        assert_ne!(outcome.state, State::Halted);
    }
}

#[test]
fn the_zone_hold_spends_none_of_the_bound_of_an_unsent_restart_that_a_gate_took_from_the_log() {
    let (log, mut world) = log_of_a_wave_lost_behind_an_admission(A);
    world.inputs.operator = true;
    let mut gate = rebuilt_from_the_log(&log, &mut world);
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), HOLD);
    world.later(10_001);
    assert_eq!(read(&tick(&mut gate, &mut world, Vec::new())), HOLD);
}

#[test]
fn the_zone_hold_spends_none_of_that_bound_on_the_gate_that_admitted_the_restart() {
    let (mut gate, mut world) = (gate(), World::new());
    let command = vec![start(A, release(1, NEW))];
    let admitted = gate.tick(&world.observation(), command).admitted;
    assert_eq!(admitted.len(), 1);
    world.inputs.operator = true;
    world.later(30_000);
    assert_eq!(read(&tick(&mut gate, &mut world, Vec::new())), HOLD);
}
