//! The progress bound of a row counts the time each gate that held the row read behind the row's first copy.

use super::complete::{DONE, HELD, Read, crowd, read, run};
use super::handover::successor;
use super::rules::handoff;
use super::wait::refuse_a_rebuild;
use super::*;
use crate::failover::sim::on_threads;

const CANARY: Read = (State::Verifying, Some(Reason::Canary));
const UNVERIFIED: Read = (State::Halted, Some(Reason::ProgressUnverified));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Withheld {
    Hosts,
    Store,
    ControlPlane,
    Operator,
    WarmUp,
    Designation,
    Halt,
    HaltInput,
    RebuildWait,
    KeptBound,
}

const WITHHELD: [Withheld; 10] = [
    Withheld::Hosts,
    Withheld::Store,
    Withheld::ControlPlane,
    Withheld::Operator,
    Withheld::WarmUp,
    Withheld::Designation,
    Withheld::Halt,
    Withheld::HaltInput,
    Withheld::RebuildWait,
    Withheld::KeptBound,
];

fn withheld_three_bounds(cause: Withheld) -> (Gate, World, Action) {
    let mut world = solo();
    let extra = crowd(&mut world);
    let mut gate = gate();
    let first = gate.tick(&world.observation(), vec![start(A, release(1, NEW))]);
    let restart = first.admitted[0];
    let reads = match cause {
        Withheld::Hosts => {
            world.inputs.hosts = true;
            (State::Held, Some(Reason::Hosts))
        }
        Withheld::Store => {
            world.inputs.store = false;
            (State::Held, Some(Reason::Store))
        }
        Withheld::ControlPlane => {
            world.inputs.control_plane = false;
            (State::Held, Some(Reason::ControlPlane))
        }
        Withheld::Operator => {
            world.inputs.operator = true;
            (State::Held, Some(Reason::OperatorHold))
        }
        Withheld::WarmUp => {
            world.inputs.warming = true;
            (State::Held, Some(Reason::Rebuilding))
        }
        Withheld::Designation => {
            world.inputs.designating = true;
            (State::Held, Some(Reason::Enrolling))
        }
        Withheld::Halt | Withheld::HaltInput => {
            world.inputs.store_alarm = true;
            (State::Halted, Some(Reason::StoreRegression))
        }
        Withheld::RebuildWait => {
            refuse_a_rebuild(&mut gate, &world);
            (State::Held, Some(Reason::Rebuilding))
        }
        Withheld::KeptBound => {
            world.omitted.clone_from(&extra);
            HELD
        }
    };
    for held in 1..=30 {
        world.later(1_000);
        if cause == Withheld::HaltInput {
            assert_eq!(
                gate.deliverable(restart.id, &world.observation()),
                Err(Reason::StoreRegression),
                "{held},000 us behind the admission, on a view that no tick read"
            );
            continue;
        }
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&outcome),
            reads,
            "{cause:?}, {held},000 us behind the admission: a bound counted from the admission halts here"
        );
    }
    let ends = match cause {
        Withheld::Halt => vec![resumption()],
        _ => Vec::new(),
    };
    world.inputs = World::new().inputs;
    world.omitted.clear();
    if cause == Withheld::RebuildWait {
        gate.rebuild([], [], None, world.now_us).unwrap();
    }
    world.later(1);
    let cleared = tick(&mut gate, &mut world, ends);
    assert_eq!(read(&cleared), CANARY, "{cause:?}");
    (gate, world, restart)
}

#[test]
fn a_cause_outside_the_action_that_withholds_its_first_copy_spends_none_of_its_progress_bound() {
    let _memory = crate::host::plan::tests::holding_mib(270);
    on_threads(WITHHELD.len(), |at| {
        let cause = WITHHELD[at];
        let (mut gate, mut world, restart) = withheld_three_bounds(cause);
        let (reads, order) = run(&mut gate, &mut world, vec![restart], 12);
        assert_eq!(reads.last(), Some(&DONE), "{cause:?}: {reads:?}");
        assert_eq!(
            order,
            [(1, 5)],
            "{cause:?}: the wave goes on to host 1's other shard"
        );
        assert_eq!(gate.halt(), None, "{cause:?}");

        let (mut gate, mut world, _) = withheld_three_bounds(cause);
        world.later(10_000);
        let within = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&within),
            CANARY,
            "{cause:?}: 10,000 us behind the first copy, and 40,001 behind the admission"
        );
        world.later(1);
        let past = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&past),
            UNVERIFIED,
            "{cause:?}: 10,001 us behind the first copy"
        );
    });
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
        match asked {
            true => assert_eq!(
                gate.deliverable(id, &world.observation()),
                Err(Reason::Stale),
                "wave {wave}: 500 us behind the admission, with host 3's report stale"
            ),
            false => assert_eq!(
                read(&gate.tick(&world.observation(), Vec::new())),
                waiting,
                "wave {wave}: 500 us behind the admission, with host 3's report stale"
            ),
        }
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

#[test]
fn a_view_older_than_the_admission_starts_the_bound_at_the_admission() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let mut earlier = world.clone();
    earlier.now_us -= 900;
    let admitted = gate.tick(&world.observation(), vec![command]).admitted;
    assert_eq!(
        gate.deliverable(admitted[0].id, &earlier.observation()),
        Ok(())
    );
    world.later(10_000);
    let within = gate.tick(&world.observation(), Vec::new());
    assert_eq!(
        read(&within),
        (State::Verifying, None),
        "10,000 us behind the admission, and 10,900 behind the view that passed the copy"
    );
    world.later(1);
    let past = gate.tick(&world.observation(), Vec::new());
    assert_eq!(read(&past), UNVERIFIED);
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

#[test]
fn a_successor_reads_a_handed_length_against_its_own_progress_bound() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    tick(&mut earlier, &mut world, vec![command]);
    world.later(7_000);
    let counted = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(read(&counted), (State::Verifying, None));
    let mut tighter = Gate::new(Bounds::new(1, 1, 10, 5_000, 5_000, 100, 0, u64::MAX).unwrap());
    tighter
        .rebuild(earlier.logged(), [], earlier.handover(), world.now_us)
        .unwrap();
    world.later(10);
    let opened = tick(&mut tighter, &mut world, Vec::new());
    assert_eq!(
        read(&opened),
        UNVERIFIED,
        "the handoff stood 7,000 us under a bound of 10,000 and its successor's bound is 5,000; a successor that \
         reads the length against the earlier gate's bound reads `Verifying` here"
    );
}

#[test]
fn a_row_with_no_copy_out_starts_its_bound_on_the_successor_whose_tick_first_reads_no_hold() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let admitted = earlier.tick(&world.observation(), vec![command]).admitted;
    assert_eq!(admitted.len(), 1);
    world.inputs.hosts = true;
    world.later(1_000);
    let held = (State::Held, Some(Reason::Hosts));
    assert_eq!(read(&tick(&mut earlier, &mut world, Vec::new())), held);
    let mut gate = successor(&earlier, &world);
    for behind in 1..=30 {
        world.later(1_000);
        assert_eq!(
            read(&tick(&mut gate, &mut world, Vec::new())),
            held,
            "{behind},000 us behind the rebuild: a successor that starts each handed row at its rebuild halts \
             past 10,000 us, with no copy sent by either gate"
        );
    }
    world.inputs.hosts = false;
    world.later(1);
    let cleared = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&cleared), (State::Verifying, None));
    world.later(10_000);
    let within = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&within), (State::Verifying, None));
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&past),
        UNVERIFIED,
        "10,001 us behind the first tick that read no hold"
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
fn a_length_past_the_bound_stays_past_it_whatever_halt_the_earlier_gate_held() {
    let halts = [
        Some(Reason::ProgressUnverified),
        Some(Reason::StoreRegression),
        None,
    ];
    for held in halts {
        let (mut gate, mut world) = handed_past_the_bound(held);
        world.later(9);
        let inside = tick(&mut gate, &mut world, vec![resumption()]);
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
