//! `Gate::presume` latches a halt ahead of the first rebuild, and the halt refuses a `Start`, a `Handoff` and a `HostMove`.

use super::baseline::rollback_of;
use super::host_move::ownerless;
use super::rules::handoff;
use super::*;

#[test]
fn a_presumed_halt_refuses_each_admission_until_a_resume_or_a_rollback_that_installs() {
    let halted = (State::Halted, Some(Reason::Halted));
    let refused = Decision::Refused(Reason::Halted);
    for rollback in [false, true] {
        let mut world = ownerless();
        let mut gate = Gate::new(bounds());
        gate.presume();
        let waiting = tick(&mut gate, &mut world, Vec::new());
        let wait = (State::Held, Some(Reason::Rebuilding));
        assert_eq!((waiting.state, waiting.reason), wait);
        let unread = gate.unobserved(world.now_us);
        assert_eq!((unread.state, unread.reason), halted);
        gate.rebuild([], [], None, world.now_us).unwrap();
        world.later(1);
        let moved = Command::HostMove {
            host: host(4),
            id: MoveId::new([4; 16]),
        };
        let commands = vec![start(A, release(1, NEW)), handoff(&world, 3, 7), moved];
        let held = tick(&mut gate, &mut world, commands);
        assert_eq!(held.decisions, [refused; 3], "rollback {rollback}");
        assert_eq!((held.state, held.reason), halted);
        assert_eq!(held.admitted, []);
        assert_eq!(gate.unreleased().count(), 0);
        world.later(1);
        let clearing = match rollback {
            true => rollback_of(release(1, NEW)),
            false => Command::Resume,
        };
        let cleared = tick(&mut gate, &mut world, vec![clearing]);
        assert_eq!(cleared.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), None, "rollback {rollback}");
        let started = match rollback {
            true => cleared,
            false => {
                let idle = (State::Idle, Some(Reason::NoWave));
                assert_eq!((cleared.state, cleared.reason), idle);
                world.later(1);
                tick(&mut gate, &mut world, vec![start(A, release(1, NEW))])
            }
        };
        assert_eq!(admitted_pairs(&started), [(1, 1)], "rollback {rollback}");
    }
}

#[test]
fn a_resume_of_a_presumed_halt_reads_no_standing_cause_ahead_of_the_next_install() {
    let mut world = World::new();
    world.inputs.store_alarm = true;
    let mut gate = Gate::new(bounds());
    gate.presume();
    gate.rebuild([], [], None, world.now_us).unwrap();
    assert_eq!(gate.halt(), Some(Reason::Halted));
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    let idle = (State::Idle, Some(Reason::NoWave));
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!((resumed.state, resumed.reason), idle);
    world.later(1);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let halted = (State::Halted, Some(Reason::StoreRegression));
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!((installed.state, installed.reason), halted);
    assert_eq!(installed.admitted, []);
}
