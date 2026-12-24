//! A rebuilt gate retains its predecessor's membership record before `Start` installs the release named in that
//! record: it watches the restored canary, follows each restored member, and refuses a `Start` whose color list
//! omits a restored color.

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
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "refused {refused}");
        let (reads, order) = run(&mut gate, &mut world, Vec::new(), 4);
        assert_eq!(reads, [LOAD_DAMAGE; 4], "refused {refused}");
        assert_eq!(order, []);
        assert_eq!(gate.halt(), Some(Reason::LoadDamage));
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
    gate.rebuild([row], [], [], None, world.now_us).unwrap();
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
    let commands = vec![Command::Resume, start(A, release(1, NEW))];
    let installed = tick(&mut gate, &mut world, commands);
    assert_eq!(installed.decisions, [Decision::Accepted; 2]);
    let (reads, _) = run(&mut gate, &mut world, installed.admitted, 14);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    assert_eq!(owing(&gate, 5), Some((host(2), false)));
}

/// The successor takes shard 5 as a member under host 2 and as a kept baseline under host 1. The view omits
/// the shard on the successor, whose install records host 2, the restored member's host.
#[test]
fn a_successor_s_install_takes_a_restored_member_s_host_over_its_baseline_s() {
    let (mut earlier, mut world, pending, extra) = color_a_admitting((2, 2));
    taken_by(&mut world, 5, 2);
    world.omitted.clone_from(&extra);
    run(&mut earlier, &mut world, Vec::new(), 1);
    world.omitted = vec![shard(5)];
    world.later(20);
    tick(&mut earlier, &mut world, vec![Command::Resume]);
    run(&mut earlier, &mut world, pending, 1);
    assert_eq!(owing(&earlier, 5), Some((host(2), false)));
    let kept = earlier.kept().map(|kept| match kept.shard == shard(5) {
        true => Kept {
            owner: host(1),
            ..kept
        },
        false => kept,
    });
    let mut gate = Gate::new(bounds());
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], kept, earlier.members(), world.now_us)
        .unwrap();
    world.later(20);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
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
    let other = Action {
        admitted_us: canary.admitted_us + 1,
        ..canary
    };
    let conflict = Err(RebuildError::Conflict(canary.id));
    for (logged, expected) in [(canary, Ok(())), (other, conflict)] {
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild([logged], [], [], Some(handed.clone()), world.now_us);
        assert_eq!(rebuilt, expected);
        assert_eq!(gate.rebuilt(), expected.is_ok());
    }
}

/// The handed retry replaces its logged parent. If their volumes differ, `Gate::rebuild` returns
/// `RebuildError::Volume(retry.id)`.
#[test]
fn a_rebuild_reads_a_handed_canary_as_the_retry_of_its_logged_parent() {
    let (world, parent, retry) = retried();
    let canary = |action: Action| Members {
        release: 1,
        target: NEW,
        colors: Vec::new(),
        canary: Some(Canary {
            action,
            abandoned: false,
        }),
    };
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([parent], [], [], Some(canary(retry)), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(gate.unreleased().count(), 0, "the parent is replaced");
    assert_eq!(gate.members(), Some(canary(retry)));
    let moved = Action {
        volume: volume("vol-0f"),
        ..retry
    };
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([parent], [], [], Some(canary(moved)), world.now_us);
    assert_eq!(rebuilt, Err(RebuildError::Volume(retry.id)));
    assert!(!gate.rebuilt());
}

/// The attempt bound is inclusive for both logged actions and handed canaries.
#[test]
fn a_rebuild_holds_a_logged_action_and_a_handed_canary_to_the_attempt_bound() {
    let world = solo();
    let row = logged(&world, 7, 1);
    let at = |attempts: u32| Action {
        shard: (row.shard.0, row.shard.1, attempts),
        ..row
    };
    let canary = |action: Action| Members {
        release: 1,
        target: NEW,
        colors: Vec::new(),
        canary: Some(Canary {
            action,
            abandoned: false,
        }),
    };
    let over = at(ATTEMPTS_MAX + 1);
    let malformed = Err(RebuildError::Malformed(row.id));
    for (action, expected) in [(over, malformed), (at(ATTEMPTS_MAX), Ok(()))] {
        let mut gate = Gate::new(bounds());
        assert_eq!(gate.rebuild([action], [], [], None, world.now_us), expected);
        let mut gate = Gate::new(bounds());
        let handed = Some(canary(action));
        assert_eq!(gate.rebuild([], [], [], handed, world.now_us), expected);
    }
}

/// Restored membership constrains authorization for both `Start` and `Rollback`: the release must cover every
/// restored color.
#[test]
fn a_start_of_the_restored_release_is_refused_where_its_colors_omit_a_restored_color() {
    let mut world = World::new();
    let handed = owed(B, &[(7, 3)]);
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], [], Some(handed.clone()), world.now_us)
        .unwrap();
    let mut only = release(1, NEW);
    only.colors = vec![A];
    for rollback in [false, true] {
        let command = match rollback {
            true => self::rollback(A, only.clone()),
            false => start(A, only.clone()),
        };
        world.later(20);
        let refused = tick(&mut gate, &mut world, vec![command]);
        let authorization = Decision::Refused(Reason::Authorization);
        assert_eq!(refused.decisions, [authorization], "rollback {rollback}");
        assert_eq!(gate.members(), Some(handed.clone()));
    }
    world.later(20);
    let whole = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(whole.decisions, [Decision::Accepted]);
}

/// The handed canary takes precedence over an earlier log entry in `Gate::unreleased`, and after the `Start`
/// the other restart waits on the canary.
#[test]
fn a_logged_row_that_repeats_the_handed_canary_stands_first_among_the_rows() {
    let (earlier, mut world, canary) = canary_on_basic();
    let other = logged(&world, 9, 2);
    let mut gate = Gate::new(bounds());
    let log = [other, canary];
    gate.rebuild(log, [], earlier.kept(), earlier.members(), world.now_us)
        .unwrap();
    let ids: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [canary.id, other.id]);
    world.later(20);
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    let observation = world.observation();
    assert_eq!(
        gate.deliverable(other.id, &observation),
        Err(Reason::Canary)
    );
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
    gate.rebuild([older], [], [], None, world.now_us).unwrap();
    let kept = gate.kept().find(|kept| kept.shard == shard(2));
    let baseline = kept.map(|kept| (kept.owner, kept.marked));
    assert_eq!(baseline, Some((host(4), true)));
    take_over(&mut world, 2, 2);
    let (back, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(back, [TAKEOVER]);
}

/// The gate keeps restored membership lists at exact capacity across rebuild and removal.
#[test]
fn a_gate_retains_no_spare_capacity_in_its_restored_members() {
    let member = |at: u32| Member {
        shard: shard(at),
        owner: host(1),
        complete: false,
    };
    let mut members = Vec::with_capacity(64);
    members.extend([member(7), member(8)]);
    let mut colors = Vec::with_capacity(16);
    colors.push((A, members));
    colors.push((B, Vec::with_capacity(8)));
    let handed = Members {
        release: 1,
        target: NEW,
        colors,
        canary: None,
    };
    let mut world = solo();
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], [], Some(handed), world.now_us)
        .unwrap();
    assert_eq!(gate.spare(), 0);
    assert_eq!(gate.members(), Some(owed(A, &[(7, 1), (8, 1)])));
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    world.later(20);
    let command = removal(&world, 8);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(gate.members(), Some(owed(A, &[(7, 1)])));
    assert_eq!(gate.spare(), 0);
}

/// The bound of `MAX_KEPT` members holds over the colors together. A rebuild refuses two colors that pass it
/// in sum, and an install counts the restored members of the other color beside its own membership.
#[test]
fn the_member_bound_counts_every_color_together() {
    let fill = |from: u32, count: usize| -> Vec<(u32, u64)> {
        (from..from + count as u32).map(|at| (at, 1)).collect()
    };
    let both = |first: usize, second: usize| Members {
        colors: vec![
            owed(A, &fill(100, first)).colors.remove(0),
            owed(B, &fill(20_000, second)).colors.remove(0),
        ],
        ..owed(A, &[])
    };
    let mut gate = Gate::new(bounds());
    let over = gate.rebuild([], [], [], Some(both(MAX_KEPT - 1, 2)), 0);
    assert_eq!(over, Err(RebuildError::Length));
    assert!(!gate.rebuilt());
    for (later, expected) in [
        (2, Decision::Refused(Reason::Inventory)),
        (1, Decision::Accepted),
    ] {
        let mut world = solo();
        let handed = both(MAX_KEPT - 3, later);
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], [], Some(handed.clone()), world.now_us)
            .unwrap();
        world.later(20);
        let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(
            installed.decisions,
            [expected],
            "{later} members of color B"
        );
        let carried = gate.members().unwrap();
        let total: usize = carried.colors.iter().map(|(_, owed)| owed.len()).sum();
        let listed = usize::from(expected == Decision::Accepted) * 2;
        assert_eq!(total, MAX_KEPT - 3 + later + listed);
    }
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
        let held =
            read(&decided).0 != State::Done && reads.iter().all(|read| read.0 != State::Done);
        let accepted = expected == Decision::Accepted;
        assert_eq!(
            (done, held),
            (accepted, !accepted),
            "{command:?}: {reads:?}"
        );
    }
}

#[test]
fn a_rebuild_holds_the_rows_of_the_restored_release_to_the_record_s_target() {
    let world = solo();
    let row = logged(&world, 7, 1);
    let record = |target: [u8; 32], canary: Option<Action>| Members {
        target,
        canary: canary.map(|action| Canary {
            action,
            abandoned: false,
        }),
        ..membership(A, &[(7, 1, true)])
    };
    let refused = Err(RebuildError::Release(1));
    for (log, handed, expected) in [
        (vec![], record(OTHER, Some(row)), refused),
        (vec![row], record(OTHER, None), refused),
        (vec![row], record(NEW, None), Ok(())),
        (vec![], record(NEW, Some(row)), Ok(())),
    ] {
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild(log, [], [], Some(handed.clone()), world.now_us);
        assert_eq!(rebuilt, expected, "{handed:?}");
        assert_eq!(gate.rebuilt(), expected.is_ok());
    }
    let mut gate = Gate::new(bounds());
    let handed = record(OTHER, None);
    gate.rebuild([], [], [], Some(handed.clone()), world.now_us)
        .unwrap();
    assert_eq!(gate.rebuild([row], [], [], None, world.now_us), refused);
    assert!(!gate.rebuilt());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.members(), Some(handed));
    let mut seeded = super::gate();
    let unmatched = Some(record(OTHER, Some(row)));
    assert_eq!(seeded.rebuild([], [], [], unmatched, world.now_us), refused);
}

const RESTART_REFUSED: (State, Option<Reason>) = (State::Halted, Some(Reason::RestartRefused));

pub(super) fn canary_alone(action: Action, abandoned: bool) -> Members {
    Members {
        release: 1,
        target: NEW,
        colors: Vec::new(),
        canary: Some(Canary { action, abandoned }),
    }
}

#[test]
fn a_tick_reads_a_blocker_and_a_takeover_against_the_canary_its_grading_completes() {
    for (blocked, expected) in [(false, TAKEOVER), (true, RESTART_REFUSED)] {
        let (earlier, mut world, canary) = canary_on_basic();
        let handed = canary_alone(canary, false);
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], earlier.kept(), Some(handed), world.now_us)
            .unwrap();
        world.later(20);
        let watching = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&watching), (State::Idle, Some(Reason::NoWave)));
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
        assert_eq!(gate.members(), None, "the canary holds full evidence");
        world.states.insert(shard(1), (ShardState::Protected, None));
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let halted = Decision::Refused(Reason::Halted);
        assert_eq!(started.decisions, [halted], "blocked {blocked}");
    }
}

#[test]
fn a_gate_hands_on_a_restored_member_as_complete_once_its_restart_holds_full_evidence() {
    let (first, mut world, _) = canary_on_basic();
    let mut middle = successor(&first, &world);
    assert_eq!(owing(&middle, 1), Some((host(1), false)));
    checkpoint_shard_1(&mut world);
    run(&mut middle, &mut world, Vec::new(), 2);
    assert_eq!(middle.members(), Some(membership(A, &[(1, 1, true)])));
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

#[test]
fn a_first_rebuild_refuses_a_handed_canary_beside_a_logged_retry_of_it() {
    let (world, parent, retry) = retried();
    let conflict = Err(RebuildError::Conflict(retry.id));
    for (abandoned, log, expected) in [
        (false, vec![retry], conflict),
        (true, vec![retry], conflict),
        (true, vec![parent, retry], conflict),
        (false, vec![parent, retry], Ok(())),
    ] {
        let handed = canary_alone(parent, abandoned);
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild(log.clone(), [], [], Some(handed), world.now_us);
        assert_eq!(
            rebuilt,
            expected,
            "abandoned {abandoned}, {} rows",
            log.len()
        );
        assert_eq!(gate.rebuilt(), expected.is_ok());
        let unreleased: Vec<ExitOperation> = gate.unreleased().map(|held| held.id).collect();
        let standing = if expected.is_ok() {
            vec![retry.id]
        } else {
            Vec::new()
        };
        assert_eq!(
            unreleased, standing,
            "the retry replaces the log's unverified parent"
        );
    }
}

#[test]
fn a_logged_row_that_repeats_an_abandoned_handed_canary_leaves_it_abandoned() {
    let (world, parent, _) = retried();
    let handed = canary_alone(parent, true);
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([parent], [], [], Some(handed.clone()), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.members(), Some(handed));
    let verified = canary_alone(parent, false);
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([parent], [], [], Some(verified), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    let restored = Action {
        admitted_us: world.now_us,
        ..parent
    };
    assert_eq!(gate.unreleased().copied().collect::<Vec<_>>(), [restored]);
}

/// A gate that has rebuilt holds the handed canary verified short of full evidence, or abandoned. A later
/// rebuild whose log holds the canary's retry is refused as a first one is, with the canary's own row in the log
/// or without it, and the gate keeps the canary as it stood. The same holds for a row the gate itself abandoned.
/// A retry replaces its unverified parent. The gate reports a conflict when a rebuild introduces a retry for a
/// verified or abandoned parent. A later rebuild accepts the row the gate already holds at the retry identity.
#[test]
fn a_later_rebuild_refuses_a_logged_retry_of_a_row_that_stands_verified_or_abandoned() {
    let (mut world, parent, retry) = retried();
    let conflict = Err(RebuildError::Conflict(retry.id));
    for abandoned in [false, true] {
        let handed = canary_alone(parent, abandoned);
        let mut gate = Gate::new(bounds());
        gate.rebuild([], [], [], Some(handed.clone()), world.now_us)
            .unwrap();
        for log in [vec![retry], vec![parent, retry]] {
            let rows = log.len();
            let later = gate.rebuild(log, [], [], None, world.now_us);
            assert_eq!(later, conflict, "abandoned {abandoned}, {rows} rows");
            assert!(!gate.rebuilt());
            assert_eq!(gate.unreleased().count(), 0);
            assert_eq!(gate.members(), Some(handed.clone()));
        }
    }
    let mut unverified = Gate::new(bounds());
    unverified
        .rebuild([parent], [], [], None, world.now_us)
        .unwrap();
    let mut ended = unverified.clone();
    assert_eq!(
        unverified.rebuild([retry], [], [], None, world.now_us),
        Ok(())
    );
    let standing: Vec<ExitOperation> = unverified.unreleased().map(|held| held.id).collect();
    assert_eq!(standing, [retry.id], "the retry replaces its parent");
    world.later(1);
    let id = parent.id;
    let abandoned = tick(&mut ended, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(ended.rebuild([retry], [], [], None, world.now_us), conflict);
    assert_eq!(ended.unreleased().count(), 0);
    let second = Action { retry: 2, ..retry };
    let mut held = Gate::new(bounds());
    held.rebuild([parent, second], [], [], None, world.now_us)
        .unwrap();
    let abandoned = tick(&mut held, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(held.rebuild([second], [], [], None, world.now_us), Ok(()));
    let standing: Vec<ExitOperation> = held.unreleased().map(|held| held.id).collect();
    assert_eq!(standing, [second.id]);
}
