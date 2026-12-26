//! The progress bound of a row counts the time each gate that held the row read behind the row's first copy.

use super::complete::{DONE, read, run};
use super::rules::handoff;
use super::*;

const HOSTS: Read = (State::Held, Some(Reason::Hosts));
const CANARY: Read = (State::Verifying, Some(Reason::Canary));
const UNVERIFIED: Read = (State::Halted, Some(Reason::ProgressUnverified));

type Read = (State, Option<Reason>);

fn successor(earlier: &Gate, world: &World) -> Gate {
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    gate
}

fn held_three_bounds() -> (Gate, World, Action) {
    let mut world = solo();
    let mut gate = gate();
    let first = gate.tick(&world.observation(), vec![start(A, release(1, NEW))]);
    let restart = first.admitted[0];
    world.inputs.hosts = true;
    for held in 1..=30 {
        world.later(1_000);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&outcome),
            HOSTS,
            "{held},000 us behind the admission: a bound counted from the admission halts here"
        );
    }
    world.inputs.hosts = false;
    world.later(1);
    let cleared = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&cleared), CANARY);
    (gate, world, restart)
}

#[test]
fn a_hold_ahead_of_an_action_s_first_copy_spends_none_of_its_progress_bound() {
    let (mut gate, mut world, restart) = held_three_bounds();
    let (reads, order) = run(&mut gate, &mut world, vec![restart], 12);
    assert_eq!(reads.last(), Some(&DONE), "{reads:?}");
    assert_eq!(order, [(1, 5)], "the wave goes on to host 1's other shard");
    assert_eq!(gate.halt(), None);

    let (mut gate, mut world, _) = held_three_bounds();
    world.later(10_000);
    let within = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&within),
        CANARY,
        "10,000 us behind the first copy, and 40,001 behind the admission"
    );
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&past), UNVERIFIED, "10,001 us behind the first copy");
}

fn halted_behind_the_first_copy(lost_every: Option<usize>) -> u64 {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(first.admitted.len(), 1);
    let mut passed_us = 0;
    for at in 1..=400 {
        if lost_every.is_some_and(|every| at % every == 0) {
            world.later(60);
            for clock_us in [77, world.now_us + 5_000_000] {
                world.now_us = clock_us;
                gate = successor(&gate, &world);
            }
            passed_us += 60;
        }
        world.later(100);
        passed_us += 100;
        let outcome = tick(&mut gate, &mut world, Vec::new());
        if outcome.state == State::Halted {
            assert_eq!(read(&outcome), UNVERIFIED, "tick {at}");
            return passed_us;
        }
    }
    panic!(
        "no halt in 400 ticks, four progress bounds, lost every {lost_every:?}: a bound that each rebuild \
         starts anew ends so"
    );
}

#[test]
fn a_row_handed_on_inside_its_bound_halts_once_its_gates_have_counted_the_bound() {
    let lost = [None, Some(30), Some(50), Some(70), Some(120)];
    assert_eq!(
        lost.map(halted_behind_the_first_copy),
        [10_100, 10_280, 10_220, 10_160, 10_100],
        "each run halts on its tick 101, the first past the bound of 10,000, and each loss ahead of it adds its \
         60 us: three losses, two, one and none; a bound that adds the difference of two clocks halts on the \
         first tick of a successor that reads ahead"
    );
}

fn handed_past_the_bound(held: Option<Reason>) -> (Gate, World) {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    tick(&mut earlier, &mut world, vec![command]);
    world.inputs.store_alarm = held == Some(Reason::StoreRegression);
    world.later(5_000);
    tick(&mut earlier, &mut world, Vec::new());
    world.later(7_000);
    let last = match held {
        Some(_) => tick(&mut earlier, &mut world, Vec::new()),
        None => earlier.unobserved(world.now_us),
    };
    let expected = match held {
        Some(reason) => (State::Halted, Some(reason)),
        None => (State::Held, Some(Reason::Store)),
    };
    assert_eq!(read(&last), expected);
    world.inputs.store_alarm = false;
    let gate = successor(&earlier, &world);
    assert_eq!(gate.halt(), held);
    (gate, world)
}

#[test]
fn a_length_past_the_bound_counts_as_the_bound_s_end_whatever_halt_the_earlier_gate_held() {
    let halts = [
        Some(Reason::ProgressUnverified),
        Some(Reason::StoreRegression),
        None,
    ];
    for held in halts {
        let (mut gate, mut world) = handed_past_the_bound(held);
        world.later(9);
        let inside = tick(&mut gate, &mut world, vec![Command::Resume]);
        assert_eq!(
            (read(&inside), inside.decisions),
            ((State::Verifying, None), vec![Decision::Accepted]),
            "{held:?}: 9 us behind the rebuild, inside the successor's window of 10 us"
        );
        world.later(1);
        let opened = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&opened),
            UNVERIFIED,
            "{held:?}: the handoff stood 12,000 us on the first gate, which held {held:?} and on its last tick \
             read no halt for the bound unless that was its halt; the successor halts for the bound where its \
             window opens, as the first gate would at its next reading. A successor that counts such a length \
             as absent gives the handoff a second whole bound"
        );
    }
}

#[test]
fn a_copy_that_the_action_s_own_checks_withhold_spends_its_progress_bound() {
    for (wave, asked) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut world = solo();
        let mut gate = gate();
        let command = match wave {
            true => start(A, release(1, NEW)),
            false => handoff(&world, 1, 7),
        };
        let first = gate.tick(&world.observation(), vec![command]);
        let id = first.admitted[0].id;
        world.hosts.get_mut(&host(3)).unwrap().fresh = false;
        world.later(500);
        let waiting = match wave {
            true => (State::Held, Some(Reason::Stale)),
            false => (State::Verifying, None),
        };
        let answered = match asked {
            true => gate.deliverable(id, &world.observation()),
            false => read_answer(&gate.tick(&world.observation(), Vec::new()), waiting),
        };
        assert_eq!(
            answered,
            Err(Reason::Stale),
            "wave {wave}, asked {asked}: 500 us behind the admission, with host 3's report stale"
        );
        world.later(10_000);
        let within = gate.tick(&world.observation(), Vec::new());
        assert_eq!(
            (read(&within), gate.halt()),
            (waiting, None),
            "wave {wave}, asked {asked}: 10,000 us behind the first refusal of the copy"
        );
        world.later(1);
        let past = gate.tick(&world.observation(), Vec::new());
        assert_eq!(
            read(&past),
            UNVERIFIED,
            "wave {wave}, asked {asked}: 10,001 us behind that refusal; a clock that starts at the first \
             `Ok` alone never halts for this action"
        );
    }
}

fn read_answer(outcome: &TickOutcome, waiting: Read) -> Result<(), Reason> {
    assert_eq!(read(outcome), waiting);
    Err(Reason::Stale)
}

#[test]
fn a_successor_halts_a_handed_row_for_its_bound_only_behind_its_own_window() {
    for completes in [true, false] {
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
        world.later(9_995);
        let counted = tick(&mut earlier, &mut world, Vec::new());
        assert_eq!(read(&counted), (State::Verifying, None));
        if completes {
            world.complete(&action);
        }
        world.later(1);
        let mut gate = successor(&earlier, &world);
        world.later(6);
        let inside = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&inside), gate.unreleased().count()),
            ((State::Verifying, None), 1),
            "completes {completes}: 6 us behind the rebuild the row has stood 10,001 us and the successor's \
             window of 10 us still withholds its grade; a halt for the length alone stops a transfer that ran \
             to its end"
        );
        world.later(4);
        let opened = tick(&mut gate, &mut world, Vec::new());
        let expected = match completes {
            true => ((State::Idle, Some(Reason::NoWave)), 0),
            false => (UNVERIFIED, 1),
        };
        assert_eq!(
            (read(&opened), gate.unreleased().count()),
            expected,
            "completes {completes}: 10 us behind the rebuild, where the successor's window opens"
        );
    }
}
