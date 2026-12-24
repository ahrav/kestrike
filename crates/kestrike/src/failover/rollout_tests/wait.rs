//! During the rebuild wait, a seeded gate latches a fault of a watched row, and each tick of the wait that fits
//! compares each recorded owner with its view and records the listed one, as a tick of a rebuilt gate does.

use super::complete::{TAKEOVER, crowd, gone, read, removal, run, take_over};
use super::handed::{canary_alone, checkpoint_shard_1};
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

/// The successor holds a restored member and the canary on basic evidence. Host 4 takes shard 2 over inside the
/// rebuild wait. The first tick of the wait compares shard 2's recorded owner, latches the takeover and records
/// host 4. The halt stands behind the rebuild that succeeds, which takes no handed owner a second time.
#[test]
fn a_seeded_gate_in_its_rebuild_wait_compares_each_recorded_owner_and_records_the_listed_one() {
    let (earlier, mut world, _) = canary_on_basic();
    let mut gate = successor(&earlier, &world);
    refuse_a_rebuild(&mut gate, &world);
    take_over(&mut world, 2, 4);
    let (waiting, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(waiting, [WAITING; 2]);
    assert_eq!(gate.halt(), Some(Reason::Takeover));
    let recorded = gate.kept().find(|kept| kept.shard == shard(2));
    let owner = recorded.map(|kept| (kept.owner, kept.marked));
    assert_eq!(owner, Some((host(4), false)));
    let saved = earlier.kept();
    assert_eq!(gate.rebuild([], [], saved, None, world.now_us), Ok(()));
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(gate.halt(), Some(Reason::Takeover));
}

/// The successor takes the canary alone, on basic evidence, so the canary is its one engagement. Host 4 takes
/// shard 2 over inside the rebuild wait, and the canary's checkpoint is written inside the wait behind it. A tick
/// of the wait that fits compares shard 2's recorded owner and latches the takeover. A tick refused at the bound
/// compares shard 2's recorded owner and latches the takeover. The gate reads halted after the rebuild succeeds.
#[test]
fn a_seeded_gate_in_its_rebuild_wait_latches_a_takeover_ahead_of_its_canary_s_full_evidence() {
    for refused in [false, true] {
        let mut world = solo();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let (earlier, mut world, canary) = canary_on_basic_in(world);
        let handed = canary_alone(canary, false);
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], earlier.kept(), Some(handed), world.now_us)
            .unwrap();
        refuse_a_rebuild(&mut gate, &world);
        take_over(&mut world, 2, 4);
        if refused {
            world.omitted.clone_from(&extra);
        }
        world.later(20);
        let taken = tick(&mut gate, &mut world, Vec::new());
        let shown = if refused { TAKEOVER } else { WAITING };
        assert_eq!(read(&taken), shown, "refused {refused}");
        assert_eq!(gate.halt(), Some(Reason::Takeover), "refused {refused}");
        world.omitted.clear();
        checkpoint_shard_1(&mut world);
        world.later(20);
        let completed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&completed), WAITING, "refused {refused}");
        assert_eq!(gate.members(), None, "the canary holds full evidence");
        assert_eq!(gate.halt(), Some(Reason::Takeover), "refused {refused}");
        gate.rebuild([], [], [], None, world.now_us).unwrap();
        let (behind, _) = run(&mut gate, &mut world, Vec::new(), 1);
        assert_eq!(behind, [TAKEOVER], "refused {refused}");
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "refused {refused}");
    }
}

/// A gate that holds no wave, no unreleased action and no restored record compares the kept baselines alone
/// (KEPT), in its rebuild wait as behind it. Host 4 takes shard 2 over inside the wait, whose ticks record the
/// listed owner. A `Start` behind the rebuild that succeeds then reads the same on the first tick behind the
/// rebuild and on the tick behind that one: it installs the wave and admits the canary.
#[test]
fn a_gate_that_watches_nothing_records_each_listed_owner_in_its_rebuild_wait() {
    for between in [0, 1] {
        let mut world = solo();
        let mut gate = gate();
        let (idle, _) = run(&mut gate, &mut world, Vec::new(), 1);
        assert_eq!(idle, [(State::Idle, Some(Reason::NoWave))]);
        refuse_a_rebuild(&mut gate, &world);
        take_over(&mut world, 2, 4);
        let (waiting, _) = run(&mut gate, &mut world, Vec::new(), 2);
        assert_eq!(waiting, [WAITING; 2]);
        assert_eq!(gate.halt(), None);
        let recorded = gate.kept().find(|kept| kept.shard == shard(2));
        let owner = recorded.map(|kept| (kept.owner, kept.marked));
        gate.rebuild([], [], [], None, world.now_us).unwrap();
        run(&mut gate, &mut world, Vec::new(), between);
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted]);
        let admitting = (State::Admitting, None);
        assert_eq!(read(&started), admitting, "{between} ticks between");
        assert_eq!(admitted_pairs(&started), [(1, 1)]);
        assert_eq!(owner, Some((host(4), false)), "as the wait's ticks left it");
    }
}

/// The gate holds an unreleased restart through a rebuild wait that outlasts the progress bound. A tick of the
/// wait reads the restart's grade alone and latches nothing, and the first tick behind the rebuild that succeeds
/// reads the bound and halts.
#[test]
fn a_seeded_gate_reads_the_progress_bound_behind_its_rebuild_wait() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    refuse_a_rebuild(&mut gate, &world);
    world.later(10_001);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&waiting), WAITING);
    assert_eq!(gate.halt(), None);
    world.later(1);
    let commanded = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(
        (commanded.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "a resume of the wait that ends no halt is followed by a latch that reads the grades alone"
    );
    gate.rebuild([], [], [], None, world.now_us).unwrap();
    world.later(1);
    let behind = tick(&mut gate, &mut world, Vec::new());
    let unverified = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!(read(&behind), unverified);
}

#[test]
fn a_gate_that_has_not_rebuilt_answers_an_abandon_of_an_action_it_does_not_hold_rebuilding() {
    let mut world = solo();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let canary = first.admitted[0];
    let abandon = Command::Abandon { id: canary.id };
    let rebuilding = [Decision::Refused(Reason::Rebuilding)];
    let mut gate = Gate::succeeding(bounds(), &earlier);
    world.later(1);
    let queued = tick(&mut gate, &mut world, vec![abandon.clone()]);
    assert_eq!(queued.decisions, rebuilding, "ahead of the first rebuild");
    let log = earlier.unreleased().copied();
    let rebuilt = gate.rebuild(log, [], earlier.kept(), earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(
        gate.unreleased().count(),
        1,
        "the rebuild restores the action"
    );
    let unheld = Command::Abandon { id: operation(9) };
    world.later(1);
    let known = tick(&mut gate, &mut world, vec![unheld.clone()]);
    assert_eq!(known.decisions, [Decision::Refused(Reason::Unknown)]);
    refuse_a_rebuild(&mut gate, &world);
    world.later(1);
    let waiting = tick(&mut gate, &mut world, vec![unheld, abandon]);
    let ended = [Decision::Refused(Reason::Rebuilding), Decision::Accepted];
    assert_eq!(
        waiting.decisions, ended,
        "in the wait behind a refused rebuild"
    );
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_gate_that_ticked_before_a_rebuild_wait_decides_a_removal_on_the_tick_behind_the_wait() {
    let mut world = solo();
    world.omitted.push(shard(5));
    gone(&mut world, 5);
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    refuse_a_rebuild(&mut gate, &world);
    world.later(20);
    let command = removal(&world, 5);
    let waiting = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(waiting.decisions, [Decision::Refused(Reason::Rebuilding)]);
    gate.rebuild([], [], [], None, world.now_us).unwrap();
    world.later(20);
    let decided = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(decided.decisions, [Decision::Accepted]);
}
