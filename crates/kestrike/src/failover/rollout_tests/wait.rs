//! During the rebuild wait, a seeded gate latches detected load damage and preserves recorded shard owners for
//! comparison after rebuild.

use super::complete::{TAKEOVER, crowd, read, run, take_over};
use super::handed::checkpoint_shard_1;
use super::handover::{canary_on_basic, canary_on_basic_in, successor};
use super::*;

const WAITING: (State, Option<Reason>) = (State::Held, Some(Reason::Rebuilding));
const LOAD_DAMAGE: (State, Option<Reason>) = (State::Halted, Some(Reason::LoadDamage));

/// A refused rebuild puts a previously seeded gate back into the rebuild wait.
fn refuse_a_rebuild(gate: &mut Gate, world: &World) {
    let moves = [1, 2].map(|id| (host(1), MoveId::new([id; 16])));
    let refused = gate.rebuild([], moves, [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Move(host(1))));
    assert!(!gate.rebuilt());
}

/// The gate latches `LoadDamage` on the canary's entry even when the tick reports `Held` with `Rebuilding`.
#[test]
fn a_seeded_gate_in_its_rebuild_wait_latches_a_fault_of_a_watched_row() {
    for refused in [false, true] {
        let mut world = solo();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let (earlier, mut world, _) = canary_on_basic_in(world);
        let mut gate = successor(&earlier, &world);
        refuse_a_rebuild(&mut gate, &world);
        world.later(20);
        world.entry(1).retention = damaged();
        if refused {
            world.omitted.clone_from(&extra);
        }
        let faulted = tick(&mut gate, &mut world, Vec::new());
        let shown = if refused { LOAD_DAMAGE } else { WAITING };
        assert_eq!(read(&faulted), shown, "refused {refused}");
        assert_eq!(gate.halt(), Some(Reason::LoadDamage), "refused {refused}");
        world.entry(1).retention = None;
        world.omitted.clear();
        checkpoint_shard_1(&mut world);
        gate.rebuild([], [], [], None, world.now_us).unwrap();
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "refused {refused}");
        assert_eq!(read(&started), LOAD_DAMAGE, "refused {refused}");
        let (reads, order) = run(&mut gate, &mut world, Vec::new(), 3);
        assert_eq!(reads, [LOAD_DAMAGE; 3], "refused {refused}");
        assert_eq!(order, [], "refused {refused}");
    }
}

#[test]
fn a_seeded_gate_in_its_rebuild_wait_keeps_each_recorded_owner_for_the_next_comparison() {
    let (earlier, mut world, _) = canary_on_basic();
    let mut gate = successor(&earlier, &world);
    refuse_a_rebuild(&mut gate, &world);
    take_over(&mut world, 2, 4);
    let (waiting, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(waiting, [WAITING; 2]);
    let recorded = gate.kept().find(|kept| kept.shard == shard(2));
    let owner = recorded.map(|kept| (kept.owner, kept.marked));
    assert_eq!(owner, Some((host(2), false)));
    let saved = earlier.kept();
    assert_eq!(gate.rebuild([], [], saved, None, world.now_us), Ok(()));
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(gate.halt(), Some(Reason::Takeover));
}
