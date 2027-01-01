//! A restart whose next incarnation holds short of its bump, and an owner that held ahead of a wave. An owner that
//! holds can leave its host's report with no entry of the shard, and no other reading of the gate then names the hold.

use super::gate::{admitted_pairs, tick};
use super::refused::taken_by;
use super::rules::{gate_with, handoff};
use super::*;
use crate::failover::report::HeldShape;
use crate::failover::restart::{Check, Failed};
use crate::host::agent::tests::refused_final;

/// What an owner's hold leaves in its host's fresh report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    /// The final entry of an incarnation whose restart was refused at its first Report, as the host builds it.
    Entry,
    /// No entry of the shard.
    Absent,
    /// The control: nothing holds, and the serving owner's entry stands.
    Serves,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Accepted,
    Admitted(u64, u32),
    Refused(Reason),
}

/// One tick: its state and reason, the pairs it admitted, its answers, the gate's halt, the hold alarm and the pairs
/// of the unreleased actions.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    state: (State, Option<Reason>),
    admitted: Vec<(u64, u32)>,
    answers: Vec<Answer>,
    halt: Option<Reason>,
    alarm: bool,
    unreleased: Vec<(u64, u32)>,
}

fn pair(action: &Action) -> (u64, u32) {
    (action.host.get(), action.shard.0.get())
}

/// The reading of one tick over reports and records that the product reads, and the actions it admitted.
fn ticked(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> (Reading, Vec<Action>) {
    world.assert_readable();
    let outcome = tick(gate, world, commands);
    let answers = outcome.decisions.iter().map(|decision| match decision {
        Decision::Accepted => Answer::Accepted,
        Decision::Admitted(action) => {
            assert!(outcome.admitted.contains(action), "{action:?}");
            let (host, shard) = pair(action);
            Answer::Admitted(host, shard)
        }
        Decision::Refused(reason) => Answer::Refused(*reason),
    });
    let reading = Reading {
        state: (outcome.state, outcome.reason),
        admitted: admitted_pairs(&outcome),
        answers: answers.collect(),
        halt: gate.halt(),
        alarm: outcome.hold_alarm,
        unreleased: gate.unreleased().map(pair).collect(),
    };
    (reading, outcome.admitted)
}

/// A tick at `state` that admitted and answered nothing, with no halt, no alarm and nothing unreleased.
fn quiet(state: State, reason: Option<Reason>) -> Reading {
    Reading {
        state: (state, reason),
        admitted: vec![],
        answers: vec![],
        halt: None,
        alarm: false,
        unreleased: vec![],
    }
}

/// A tick that halted for `reason` with host 1's restart of shard 5 unreleased.
fn halted(reason: Reason) -> Reading {
    Reading {
        halt: Some(reason),
        unreleased: vec![(1, 5)],
        ..quiet(State::Halted, Some(reason))
    }
}

fn hold(world: &mut World, hold: Hold, at: u32) {
    match hold {
        Hold::Entry => {
            let record = world.records[&shard(at)];
            let run = crate::host::link::tests::run(7);
            let last = refused_final(&record, run, Check::FirstReport(Failed(None)));
            let held = last.entry.expect("the refusal's final entry");
            assert_eq!(held.held_shape(), Some(HeldShape::Refusal));
            world.entries.insert(shard(at), held);
        }
        Hold::Absent => world.unreported.push(shard(at)),
        Hold::Serves => {}
    }
}

/// Color A's wave under a cap of `cap` hosts. The canary, host 1's restart of shard 1, completes, and the gate admits
/// host 1's restart of shard 5, whose next incarnation holds as `held` states. The tick that starts the wave reads as
/// [`canary`] states in every history. The readings are of the tick of that admission, the tick behind the hold, the
/// tick past the observation window and the tick past the progress bound. Every restart admitted beside the held one
/// completes, and so does the control's. With `taken`, host 4, the standby of shard 5, takes the shard over ahead of
/// the third tick, whose survey then reads no enrolled pair of the shard. A restart that holds with no entry and no
/// takeover has two ticks more: an `Abandon` of it with a `Resume`, and one hold-alarm bound behind them.
fn held_behind_the_canary(cap: u32, held: Hold, taken: bool) -> Vec<Reading> {
    let mut world = World::new().current();
    let mut gate = gate_with(cap, 1);
    let (first, admitted) = ticked(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first, canary());
    world.later(20);
    world.complete(&admitted[0]);
    let (admission, restart) = ticked(&mut gate, &mut world, vec![]);
    let mut readings = vec![admission];
    hold(&mut world, held, 5);
    world.later(1);
    let (behind, beside) = ticked(&mut gate, &mut world, vec![]);
    readings.push(behind);
    world.later(20);
    for action in &beside {
        world.complete(action);
    }
    if held == Hold::Serves {
        world.complete(&restart[0]);
    }
    if taken {
        world.unreported.clear();
        taken_by(&mut world, 5, 4);
        let survey = world.observation();
        let fact = survey.shard(shard(5)).expect("the view lists shard 5");
        assert!(!fact.enrolled, "no named standby, so no enrolled pair");
    }
    readings.push(ticked(&mut gate, &mut world, vec![]).0);
    world.later(10_001);
    readings.push(ticked(&mut gate, &mut world, vec![]).0);
    if held == Hold::Absent && !taken {
        world.later(1);
        let abandon = Command::Abandon { id: restart[0].id };
        let commands = vec![abandon, resumption()];
        readings.push(ticked(&mut gate, &mut world, commands).0);
        world.later(5_000);
        readings.push(ticked(&mut gate, &mut world, vec![]).0);
    }
    readings
}

/// A tick that admitted `host`'s restart of shard `at` with nothing else unreleased.
fn admits(host: u64, at: u32) -> Reading {
    Reading {
        admitted: vec![(host, at)],
        unreleased: vec![(host, at)],
        ..quiet(State::Admitting, None)
    }
}

/// The tick that installs color A's wave and admits its canary.
fn canary() -> Reading {
    Reading {
        answers: vec![Answer::Accepted],
        ..admits(1, 1)
    }
}

/// The tick that admits host 1's restart of shard 5 behind the canary.
fn admitted() -> Reading {
    admits(1, 5)
}

/// The tick behind that admission, where a cap of two takes host 2 in beside host 1.
fn beside() -> Reading {
    Reading {
        admitted: vec![(2, 2)],
        unreleased: vec![(1, 5), (2, 2)],
        ..quiet(State::Admitting, None)
    }
}

/// The tick that decides the `Abandon` and the `Resume`, then the tick one hold-alarm bound behind it, of an unfinished
/// wave that took no step between them, which raises the alarm.
fn behind_the_resume(waiting: Reading) -> [Reading; 2] {
    let resumed = Reading {
        answers: vec![Answer::Accepted, Answer::Accepted],
        ..waiting.clone()
    };
    let alarmed = Reading {
        alarm: true,
        ..waiting
    };
    [resumed, alarmed]
}

#[test]
fn a_restart_held_short_of_its_bump_halts_on_its_entry_and_waits_out_the_progress_bound_with_none_under_a_cap_of_two()
 {
    let refused = halted(Reason::RestartRefused);
    let entry = held_behind_the_canary(2, Hold::Entry, false);
    assert_eq!(
        entry,
        [admitted(), refused.clone(), refused.clone(), refused]
    );

    let verifying = Reading {
        unreleased: vec![(1, 5)],
        ..quiet(State::Verifying, None)
    };
    let [resumed, alarmed] = behind_the_resume(quiet(State::Verifying, None));
    let absent = held_behind_the_canary(2, Hold::Absent, false);
    assert_eq!(
        absent,
        [
            admitted(),
            beside(),
            verifying,
            halted(Reason::ProgressUnverified),
            resumed,
            alarmed
        ]
    );

    let taken = halted(Reason::Takeover);
    let absent = held_behind_the_canary(2, Hold::Absent, true);
    assert_eq!(absent, [admitted(), beside(), taken.clone(), taken]);

    let done = quiet(State::Done, None);
    let serves = held_behind_the_canary(2, Hold::Serves, false);
    assert_eq!(serves, [admitted(), beside(), done.clone(), done]);
}

/// The `Resume` leaves host 1 in the flight: the last two ticks admit nothing and read `HostCap`. Two readings of the
/// gate hold it there, the abandoned restart and the slot of its verified canary (`Gate::slotted`), and this case does
/// not tell them apart.
#[test]
fn under_a_cap_of_one_a_held_restart_with_no_entry_keeps_its_host_s_slot_behind_an_abandon() {
    let refused = halted(Reason::RestartRefused);
    let entry = held_behind_the_canary(1, Hold::Entry, false);
    assert_eq!(
        entry,
        [admitted(), refused.clone(), refused.clone(), refused]
    );

    let capped = quiet(State::Verifying, Some(Reason::HostCap));
    let waiting = Reading {
        unreleased: vec![(1, 5)],
        ..capped.clone()
    };
    let [resumed, alarmed] = behind_the_resume(capped);
    let absent = held_behind_the_canary(1, Hold::Absent, false);
    assert_eq!(
        absent,
        [
            admitted(),
            waiting.clone(),
            waiting,
            halted(Reason::ProgressUnverified),
            resumed,
            alarmed
        ]
    );
}

/// Host 1's owner of shard 5 holds as `held` states ahead of color A's wave, under a cap of `cap` hosts. The readings
/// are of the five first ticks of the wave, each past the window of the one before it with every restart admitted
/// there completed, and of a tick one hold-alarm bound behind them.
fn held_ahead_of_the_wave(cap: u32, held: Hold) -> Vec<Reading> {
    let mut world = World::new().current();
    let mut gate = gate_with(cap, 1);
    hold(&mut world, held, 5);
    let mut commands = vec![start(A, release(1, NEW))];
    let mut pending: Vec<Action> = vec![];
    let mut readings = vec![];
    for later_us in [20, 20, 20, 20, 20, 5_000] {
        world.later(later_us);
        for action in std::mem::take(&mut pending) {
            world.complete(&action);
        }
        let commands = std::mem::take(&mut commands);
        let (reading, admitted) = ticked(&mut gate, &mut world, commands);
        readings.push(reading);
        pending = admitted;
    }
    readings
}

#[test]
fn an_owner_that_held_ahead_of_a_wave_holds_the_zone_on_owner_not_serving() {
    let held = quiet(State::Held, Some(Reason::OwnerNotServing));
    let alarmed = Reading {
        alarm: true,
        ..held.clone()
    };
    let done = quiet(State::Done, None);
    let two = [
        canary(),
        admits(2, 2),
        held.clone(),
        held.clone(),
        held.clone(),
        alarmed.clone(),
    ];
    assert_eq!(held_ahead_of_the_wave(2, Hold::Absent), two);
    assert_eq!(held_ahead_of_the_wave(2, Hold::Entry), two);
    let one = [
        canary(),
        held.clone(),
        held.clone(),
        held.clone(),
        held,
        alarmed,
    ];
    assert_eq!(held_ahead_of_the_wave(1, Hold::Absent), one);
    let serves = [
        canary(),
        admits(1, 5),
        admits(2, 2),
        done.clone(),
        done.clone(),
        done,
    ];
    assert_eq!(held_ahead_of_the_wave(2, Hold::Serves), serves);
}

/// With no wave, one tick takes three handoffs beside host 1's owner of shard 5: of that shard, of shard 4, whose
/// owner stands by for it, and of shard 3, whose standby is host 1. The admitted action is the transfer that its
/// command named, onto the standby that the shard's record names.
#[test]
fn a_holding_owner_s_handoff_and_its_standby_s_are_refused_and_one_onto_its_host_is_admitted() {
    let refused = Answer::Refused(Reason::OwnerNotServing);
    let busy = Answer::Refused(Reason::Busy);
    let onto_its_host = [refused, refused, Answer::Admitted(3, 3)];
    let rows = [
        (Hold::Absent, onto_its_host, (3, 3), (11, 1)),
        (Hold::Entry, onto_its_host, (3, 3), (11, 1)),
        (
            Hold::Serves,
            [Answer::Admitted(1, 5), busy, busy],
            (1, 5),
            (9, 4),
        ),
    ];
    for (held, answers, admitted, (id, target)) in rows {
        let mut world = World::new().current();
        let mut gate = gate_with(2, 1);
        hold(&mut world, held, 5);
        world.later(20);
        let commands = [(5, 9), (4, 10), (3, 11)].map(|(at, id)| handoff(&world, at, id));
        let (read, actions) = ticked(&mut gate, &mut world, commands.into());
        let expected = Reading {
            admitted: vec![admitted],
            answers: answers.into(),
            unreleased: vec![admitted],
            ..quiet(State::Verifying, None)
        };
        assert_eq!(read, expected, "{held:?}");
        let target = host(target);
        let named = (operation(id), ActionKind::Transfer { target });
        assert_eq!((actions[0].id, actions[0].kind), named, "{held:?}");
    }
}
