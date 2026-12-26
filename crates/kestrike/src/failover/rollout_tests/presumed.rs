//! `Gate::presume` latches a halt ahead of the first rebuild, and the halt refuses a `Start`, a `Handoff` and a `HostMove`.

use super::baseline::rollback_of;
use super::complete::take_over;
use super::host_move::ownerless;
use super::rules::{handoff, logged_transfer};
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

#[test]
fn a_resume_ahead_of_the_first_rebuild_leaves_the_presumed_halt_over_a_restored_action() {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    gate.presume();
    let early = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(early.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(gate.halt(), Some(Reason::Halted));
    gate.rebuild([row], [], None, world.now_us).unwrap();
    world.later(1);
    let held = tick(&mut gate, &mut world, Vec::new());
    let halted = (State::Halted, Some(Reason::Halted));
    assert_eq!((held.state, held.reason), halted);
    let withheld = gate.deliverable(row.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Halted));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(gate.deliverable(row.id, &world.observation()), Ok(()));
}

#[test]
fn a_reopen_over_a_presumed_gate_with_no_rebuild_gives_a_new_gate_that_holds_the_halt() {
    let mut world = World::new();
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut first = Gate::new(wide);
    first.presume();
    tick(&mut first, &mut world, Vec::new());
    assert!(first.kept().count() > 0);
    assert_eq!(first.fits(&bounds()), Ok(()));
    let reopened = Gate::succeeding(bounds(), &first);
    let read = (reopened.halt(), reopened.kept().count());
    assert_eq!(read, (Some(Reason::Halted), 0));
    first.rebuild([], [], None, world.now_us).unwrap();
    assert_eq!(first.fits(&bounds()), Err(Reason::HostCap));
    assert!(Gate::succeeding(wide, &first).kept().count() > 0);
}

fn halt_behind_a_change_read_ahead_of_the_first_rebuild(logged: bool) -> Option<Reason> {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    gate.presume();
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.push(shard(3));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.clear();
    take_over(&mut world, 3, 1);
    tick(&mut gate, &mut world, Vec::new());
    let log = match logged {
        true => vec![row],
        false => Vec::new(),
    };
    gate.rebuild(log, [], None, world.now_us).unwrap();
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted], "logged {logged}");
    gate.halt()
}

#[test]
fn a_presumed_gate_notes_no_owner_change_ahead_of_its_first_rebuild() {
    let explained = halt_behind_a_change_read_ahead_of_the_first_rebuild(true);
    assert_eq!(explained, None);
    let unexplained = halt_behind_a_change_read_ahead_of_the_first_rebuild(false);
    assert_eq!(unexplained, Some(Reason::Takeover));
}
