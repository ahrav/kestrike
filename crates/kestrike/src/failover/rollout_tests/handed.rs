//! The controller passes the predecessor's complete `Gate::handover` record to the successor gate.

use super::complete::{
    DONE, HELD, TAKEOVER, crowd, gone, held_by_shard_5, membership, owed, read, removal, run,
    take_over,
};
use super::handover::{canary_on_basic, canary_on_basic_in, successor};
use super::refused::{color_a_admitting, owing, taken_by};
use super::rules::{logged, retried};
use super::*;
use crate::failover::records::{ATTEMPTS_MAX, NamedCheckpoint};
use crate::failover::rollout::{Canary, MAX_KEPT, Member, Members};

const LOAD_DAMAGE: (State, Option<Reason>) = (State::Halted, Some(Reason::LoadDamage));
const OTHER: [u8; 32] = [0x33; 32];

fn rollback(color: Color, release: Release) -> Command {
    let Command::Start {
        release,
        authorization,
    } = start(color, release)
    else {
        unreachable!("`start` builds a `Start`");
    };
    Command::Rollback {
        release,
        authorization,
    }
}

/// A checkpoint matching shard 1's current tenure provides full evidence for its restart.
pub(super) fn checkpoint_shard_1(world: &mut World) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    let session = session_of(record.generation.get() as u32, record.attempts * 2);
    record.checkpoint = Some(NamedCheckpoint {
        session,
        ..NamedCheckpoint::default()
    });
}

/// A successor takes a canary verified on basic evidence. One tick's report shows load damage on the canary's
/// entry, on a fitting tick or on a tick refused at the bound. The successor halts on that tick, refuses the
/// `Start` behind it, and stays halted once the entry is sound and the checkpoint written.
#[test]
fn a_successor_halts_on_a_fault_of_its_restored_canary_ahead_of_the_start() {
    for refused in [false, true] {
        let mut world = solo();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let (earlier, mut world, _) = canary_on_basic_in(world);
        let mut gate = successor(&earlier, &world);
        world.later(20);
        world.entry(1).retention = damaged();
        if refused {
            world.omitted.clone_from(&extra);
        }
        let faulted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&faulted), LOAD_DAMAGE, "refused {refused}");
        world.entry(1).retention = None;
        world.omitted.clear();
        checkpoint_shard_1(&mut world);
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "refused {refused}");
        let (reads, order) = run(&mut gate, &mut world, Vec::new(), 4);
        assert_eq!(reads, [LOAD_DAMAGE; 4], "refused {refused}");
        assert_eq!(order, []);
        assert_eq!(gate.halt(), Some(Reason::LoadDamage));
    }
}

#[test]
fn a_successor_decides_the_held_start_as_a_new_command_and_the_held_rollback_as_a_copy() {
    let held = || start(A, release(1, NEW));
    let mut world = solo();
    world.records.remove(&shard(5));
    let extra = crowd(&mut world);
    let (earlier, world, _) = canary_on_basic_in(world);
    let live = tick(&mut earlier.clone(), &mut world.clone(), vec![held()]);
    assert_eq!(
        live.decisions,
        [Decision::Accepted],
        "the gate that installed the wave answers a copy of its `Start`"
    );
    type Enter = fn(&mut Gate, &mut World, &[Shard]);
    let rows: [(&str, Reason, Enter); 3] = [
        ("a latched halt", Reason::Halted, |gate, world, _| {
            world.entry(1).retention = damaged();
            let faulted = tick(gate, world, Vec::new());
            assert_eq!(read(&faulted), LOAD_DAMAGE);
            world.later(20);
        }),
        (
            "a tick refused at the bound",
            Reason::Inventory,
            |_, world, extra| world.omitted = extra.to_vec(),
        ),
        ("the rebuild wait", Reason::Rebuilding, |gate, world, _| {
            let moves = [1, 2].map(|id| (host(1), MoveId::new([id; 16])));
            let refused = gate.rebuild([], moves, None, world.now_us);
            assert_eq!(refused, Err(RebuildError::Move(host(1))));
        }),
    ];
    for (name, reason, enter) in rows {
        let mut world = world.clone();
        let mut gate = successor(&earlier, &world);
        world.later(20);
        enter(&mut gate, &mut world, &extra);
        let halt = gate.halt();
        for _ in 0..2 {
            let commands = vec![held(), rollback(A, release(1, NEW))];
            let decided = tick(&mut gate, &mut world, commands);
            assert_eq!(
                (decided.decisions, gate.halt()),
                (vec![Decision::Refused(reason), Decision::Accepted], halt),
                "{name}: the `Start` installs nothing and the wave stays lapsed"
            );
            world.later(20);
        }
    }
}

/// A gate rebuilt from one logged restart alone verifies the restart on basic evidence before any `Start`. The
/// restart is release 1's canary and has left the action log, so the gate's record of members carries it. On
/// that gate and on a successor built from the record, the `Start` of color A waits on the canary.
#[test]
fn a_gate_hands_on_the_canary_it_verified_from_its_log_ahead_of_a_start() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let row = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    gate.rebuild([row], [], None, world.now_us).unwrap();
    assert_eq!((gate.unreleased().count(), gate.members()), (1, None));
    world.later(20);
    world.complete(&row);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&basic), (State::Idle, Some(Reason::NoWave)));
    assert_eq!(gate.unreleased().count(), 0);
    let short = Canary {
        action: row,
        abandoned: false,
    };
    let handed = Members {
        release: 1,
        target: NEW,
        colors: Vec::new(),
        canary: Some(short),
    };
    assert_eq!(gate.members(), Some(handed));
    let mut next = successor(&gate, &world);
    for held in [&mut gate, &mut next] {
        let mut world = world.clone();
        world.later(20);
        let started = tick(held, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted]);
        assert_eq!(started.admitted, []);
        assert_eq!(read(&started), (State::Verifying, None));
    }
}

/// The successor inherits shard 5 while host 1's restart is pending. The restart completes, a refused tick lists
/// shard 5 under host 2, of the same color, and the view omits the shard at the `Start` of color A. The refused
/// tick records host 2's takeover, so host 2 owes the restart and color A remains held.
#[test]
fn a_successor_follows_a_restored_member_ahead_of_its_color_s_install() {
    let (earlier, mut world, pending, extra) = color_a_admitting((1, 5));
    let mut gate = successor(&earlier, &world);
    assert_eq!(owing(&gate, 5), Some((host(1), false)));
    world.later(20);
    for action in &pending {
        world.complete(action);
    }
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    taken_by(&mut world, 5, 2);
    world.omitted.clone_from(&extra);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(over, [TAKEOVER]);
    assert_eq!(owing(&gate, 5), Some((host(2), false)));
    world.omitted = vec![shard(5)];
    world.later(20);
    let commands = vec![Command::Resume, renewal(A, release(1, NEW), 1)];
    let installed = tick(&mut gate, &mut world, commands);
    assert_eq!(installed.decisions, [Decision::Accepted; 2]);
    let (reads, _) = run(&mut gate, &mut world, installed.admitted, 14);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    assert_eq!(owing(&gate, 5), Some((host(2), false)));
}

/// The successor takes shard 5 as complete on host 1, which the directory then retires. A refused tick lists the
/// shard under host 2, of the same color, and later views omit it: host 2 owes the member and the color holds.
#[test]
fn a_successor_takes_a_complete_member_and_owes_it_again_once_another_host_takes_it_over() {
    let (earlier, mut world, pending, extra) = color_a_admitting((2, 2));
    let mut gate = successor(&earlier, &world);
    world.retired.push(host(1));
    world.later(20);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(owing(&gate, 5), Some((host(1), true)));
    taken_by(&mut world, 5, 2);
    world.omitted.clone_from(&extra);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(over, [TAKEOVER]);
    world.omitted = vec![shard(5)];
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    let (reads, _) = run(&mut gate, &mut world, pending, 6);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    assert_eq!(owing(&gate, 5), Some((host(2), false)));
}

/// The canary's admission time belongs to the original admission, even when the successor's clock lags.
/// `Gate::rebuild` accepts the matching row and returns `RebuildError::Conflict(canary.id)` if only
/// `admitted_us` differs.
#[test]
fn a_canary_is_handed_on_under_its_logged_time_and_a_row_logged_at_another_time_conflicts() {
    let (earlier, mut world, canary) = canary_on_basic();
    world.now_us = canary.admitted_us - 500;
    let taken = successor(&earlier, &world);
    let handed = taken.members().unwrap();
    assert_eq!(handed.canary.map(|canary| canary.action), Some(canary));
    let handed = taken.handover();
    let other = Action {
        admitted_us: canary.admitted_us + 1,
        ..canary
    };
    let conflict = Err(RebuildError::Conflict(canary.id));
    for (logged, expected) in [(canary, Ok(())), (other, conflict)] {
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild([logged], [], handed.clone(), world.now_us);
        assert_eq!(rebuilt, expected);
        assert_eq!(gate.rebuilt(), expected.is_ok());
    }
}

#[test]
fn a_rebuild_holds_a_logged_action_to_the_attempt_bound() {
    let world = solo();
    let row = logged(&world, 7, 1);
    let at = |attempts: u32| Action {
        shard: (row.shard.0, row.shard.1, attempts),
        ..row
    };
    let over = at(ATTEMPTS_MAX + 1);
    let malformed = Err(RebuildError::Malformed(row.id));
    for (action, expected) in [(over, malformed), (at(ATTEMPTS_MAX), Ok(()))] {
        let mut gate = Gate::new(bounds());
        assert_eq!(gate.rebuild([action], [], None, world.now_us), expected);
    }
}

/// A later rebuild preserves the owner recorded by ticks even when the restored restart names an older owner,
/// so the gate reports `TAKEOVER` when the older owner returns.
#[test]
fn a_later_rebuild_keeps_the_owner_the_gate_s_ticks_recorded() {
    let mut world = World::new();
    let older = logged(&world, 7, 2);
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    take_over(&mut world, 2, 4);
    run(&mut gate, &mut world, Vec::new(), 1);
    gate.rebuild([older], [], None, world.now_us).unwrap();
    let kept = gate.kept().find(|kept| kept.shard == shard(2));
    let baseline = kept.map(|kept| (kept.owner, kept.marked));
    assert_eq!(baseline, Some((host(4), true)));
    take_over(&mut world, 2, 2);
    let (back, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(back, [TAKEOVER]);
}

/// The first gate hands on shard 1 complete and shard 5 owed under target `NEW`. The successor's view omits
/// both shards, and the successor uses the restored target `NEW` to authorize release 1. It refuses both
/// `Start` and `Rollback` under `OLD` with `Reason::Authorization`. The successor accepts `Start` under `NEW`,
/// and color A reads `DONE`.
#[test]
fn a_successor_refuses_the_restored_release_under_another_target_than_its_record_names() {
    let (earlier, mut world, _) = held_by_shard_5();
    let handed = membership(A, &[(1, 1, true), (5, 1, false)]);
    assert_eq!(earlier.members(), Some(handed));
    assert_eq!(earlier.unreleased().count(), 0);
    gone(&mut world, 5);
    world.omitted.push(shard(1));
    let authorization = Decision::Refused(Reason::Authorization);
    for (command, expected) in [
        (start(A, release(1, OLD)), authorization),
        (rollback(A, release(1, OLD)), authorization),
        (start(A, release(1, NEW)), Decision::Accepted),
    ] {
        let mut world = world.clone();
        let mut gate = successor(&earlier, &world);
        world.later(20);
        tick(&mut gate, &mut world, Vec::new());
        world.later(20);
        let commands = vec![removal(&world, 5), command.clone()];
        let decided = tick(&mut gate, &mut world, commands);
        assert_eq!(decided.decisions, [Decision::Accepted, expected]);
        assert_eq!(decided.admitted, []);
        let (reads, _) = run(&mut gate, &mut world, Vec::new(), 3);
        let done = read(&decided) == DONE && reads == [DONE; 3];
        assert!(done, "{command:?}: {reads:?}");
    }
}

const RESTART_REFUSED: (State, Option<Reason>) = (State::Halted, Some(Reason::RestartRefused));

#[test]
fn a_tick_reads_a_blocker_and_a_takeover_against_the_canary_its_grading_completes() {
    for (blocked, expected) in [(false, TAKEOVER), (true, RESTART_REFUSED)] {
        let (earlier, mut world, _) = canary_on_basic();
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], earlier.handover(), world.now_us)
            .unwrap();
        world.later(20);
        let watching = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&watching), (State::Held, Some(Reason::Authorization)));
        checkpoint_shard_1(&mut world);
        if blocked {
            let held = (ShardState::Protected, Some(Blocker::RestartHeld));
            world.states.insert(shard(1), held);
        } else {
            take_over(&mut world, 2, 4);
        }
        world.later(20);
        let completed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&completed), expected, "blocked {blocked}");
        let canary = gate.members().and_then(|owed| owed.canary);
        assert_eq!(canary, None, "the canary holds full evidence");
        world.states.insert(shard(1), (ShardState::Protected, None));
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "blocked {blocked}");
    }
}

#[test]
fn a_successor_records_its_color_done_and_its_own_successor_reads_it_done() {
    let (first, mut world, _) = canary_on_basic();
    let mut middle = successor(&first, &world);
    assert_eq!(owing(&middle, 1), Some((host(1), false)));
    checkpoint_shard_1(&mut world);
    run(&mut middle, &mut world, Vec::new(), 2);
    assert_eq!(middle.members(), None, "the successor records color A done");
    assert_eq!(middle.unreleased().count(), 0);
    world.omitted.push(shard(1));
    let mut third = successor(&middle, &world);
    for gate in [&mut middle, &mut third] {
        let mut world = world.clone();
        world.later(20);
        let started = tick(gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted]);
        assert_eq!(read(&started), DONE);
    }
}

/// A retry replaces its unverified parent. The gate reports a conflict when a rebuild introduces a retry for a
/// verified or abandoned parent. A later rebuild accepts the row the gate already holds at the retry identity.
#[test]
fn a_later_rebuild_refuses_a_logged_retry_of_a_row_that_stands_verified_or_abandoned() {
    let (mut world, parent, retry) = retried();
    let conflict = Err(RebuildError::Conflict(retry.id));
    let mut unverified = Gate::new(bounds());
    unverified
        .rebuild([parent], [], None, world.now_us)
        .unwrap();
    let mut ended = unverified.clone();
    assert_eq!(unverified.rebuild([retry], [], None, world.now_us), Ok(()));
    let standing: Vec<ExitOperation> = unverified.unreleased().map(|held| held.id).collect();
    assert_eq!(standing, [retry.id], "the retry replaces its parent");
    world.later(1);
    let id = parent.id;
    let abandoned = tick(&mut ended, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(ended.rebuild([retry], [], None, world.now_us), conflict);
    assert_eq!(ended.unreleased().count(), 0);
    let second = Action { retry: 2, ..retry };
    let mut held = Gate::new(bounds());
    held.rebuild([parent, second], [], None, world.now_us)
        .unwrap();
    let abandoned = tick(&mut held, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(held.rebuild([second], [], None, world.now_us), Ok(()));
    let standing: Vec<ExitOperation> = held.unreleased().map(|held| held.id).collect();
    assert_eq!(standing, [second.id]);
}
