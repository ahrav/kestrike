//! What a successor gate takes from the controller beside the action log: every recorded owner with its mark, and
//! the whole record of members, which holds every member, complete or owed, with the host that owes its restart,
//! and any canary.

use super::complete::{
    DONE, HELD, MOVED, TAKEOVER, apart, gone, membership, owed, read, removal, run, take_over,
};
use super::handed::checkpoint_shard_1;
use super::rules::{gate_with, handoff, logged, logged_transfer};
use super::*;
use crate::failover::report::Restart;
use crate::failover::rollout::{Canary, Handover, MAX_KEPT, Member, Members};
use crate::failover::zone_loop::directory::MAX_HOSTS;

pub(super) fn successor(earlier: &Gate, world: &World) -> Gate {
    let mut gate = Gate::new(bounds());
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], earlier.kept(), earlier.handover(), world.now_us)
        .unwrap();
    gate
}

/// Runs color A's wave of release 1 on `gate` until it reads done, completing `restored`, the actions the gate
/// took from its log, with the ones it admits.
fn run_color_a(gate: &mut Gate, world: &mut World, restored: Vec<Action>) {
    world.later(20);
    let first = tick(gate, world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    let pending = [restored, first.admitted].concat();
    let (reads, order) = run(gate, world, pending, 12);
    assert_eq!(reads.last(), Some(&DONE), "{reads:?} {order:?}");
}

/// Shard 1, on a volume of its own, holds a restart of release 1 with full evidence on host 1, of color A, and a
/// handoff then moved it to host 3, of color B. The view omits it, and color B is installed over every other
/// shard done: the wave holds on shard 1, which host 3 owes.
fn held_by_a_member_restarted_in_an_earlier_color() -> (Gate, World) {
    let mut world = World::new();
    apart(&mut world, 1);
    let mut gate = gate();
    run_color_a(&mut gate, &mut world, Vec::new());
    world.later(20);
    let command = handoff(&world, 1, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    run(&mut gate, &mut world, moved.admitted, 4);
    assert_eq!(world.records[&shard(1)].owner, host(3));
    world.omitted.push(shard(1));
    gone(&mut world, 1);
    run(&mut gate, &mut world, Vec::new(), 1);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    let installed = admitted_pairs(&later);
    let (reads, order) = run(&mut gate, &mut world, later.admitted, 10);
    let restarted = [installed, order].concat();
    assert_eq!(restarted, [(3, 3), (4, 4)], "color B's listed shards");
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    (gate, world)
}

/// The restart on host 1 completes no member that host 3 owes, also once the directory retires host 3, and the
/// owed members the gate hands a successor name the shard under host 3.
#[test]
fn an_omitted_member_s_restart_on_a_host_of_another_color_leaves_it_owed() {
    let (mut gate, mut world) = held_by_a_member_restarted_in_an_earlier_color();
    let members = membership(B, &[(1, 3, false), (3, 3, true), (4, 4, true)]);
    assert_eq!(gate.members(), Some(members.clone()));
    world.retired.push(host(3));
    let (retired, _) = run(&mut gate, &mut world, Vec::new(), 3);
    assert_eq!(retired, [HELD; 3]);
    assert_eq!(gate.members(), Some(members));
}

/// A first gate holds color B on shard 1, which host 3 owes, and the directory retires host 3, so no later gate
/// knows the member but from the records handed to it. A second gate opened from the first's records runs color
/// A again, and a third is opened from the second's records while color A is unfinished there. The second gate's
/// records still carry color B's owed member, and the third holds color B on it until its removal.
#[test]
fn a_second_reopen_keeps_the_owed_members_of_a_later_color() {
    let (mut first, mut world) = held_by_a_member_restarted_in_an_earlier_color();
    world.departed.clear();
    world.retired.push(host(3));
    world.records.remove(&shard(3));
    let (retired, _) = run(&mut first, &mut world, Vec::new(), 1);
    assert_eq!(retired, [HELD]);
    let mut second = successor(&first, &world);
    world.later(20);
    let again = tick(&mut second, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(again.decisions, [Decision::Accepted]);
    let handed = second.members().unwrap();
    let colors: Vec<Color> = handed.colors.iter().map(|(color, _)| *color).collect();
    assert_eq!(colors, [B, A]);
    let later = membership(B, &[(1, 3, false), (3, 3, true), (4, 4, true)]);
    assert_eq!(handed.colors[0], later.colors[0]);
    let mut third = Gate::new(bounds());
    let log: Vec<Action> = second.unreleased().copied().collect();
    third
        .rebuild(log.clone(), [], second.kept(), Some(handed), world.now_us)
        .unwrap();
    run_color_a(&mut third, &mut world, log);
    world.later(20);
    let later = tick(&mut third, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    let (reads, _) = run(&mut third, &mut world, later.admitted, 8);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    world.later(20);
    let command = removal(&world, 1);
    let removed = tick(&mut third, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(read(&removed), DONE);
}

/// The gate holds `MAX_KEPT` owed members of color A from its rebuild, and a restored restart under a latched
/// halt. An install whose membership would pass that count is refused and changes nothing: the owed members
/// stand, and a `Rollback` leaves the halt. Where the listed shards of the color are among the owed members the
/// count stands at the bound, the install is accepted, and a gate opened anew takes the members it hands on.
#[test]
fn an_install_is_refused_where_its_membership_would_pass_the_bound_of_a_rebuild() {
    let fill = |from: u32, count: usize| -> Vec<(u32, u64)> {
        (from..from + count as u32).map(|at| (at, 1)).collect()
    };
    let apart_from_listed = owed(A, &fill(100, MAX_KEPT));
    let over_listed = owed(A, &[vec![(1, 1), (5, 1)], fill(100, MAX_KEPT - 2)].concat());
    let refused = Decision::Refused(Reason::Inventory);
    for (handed, expected) in [
        (apart_from_listed, refused),
        (over_listed, Decision::Accepted),
    ] {
        let mut world = solo();
        let mut gate = Gate::new(bounds());
        let restored = logged(&world, 7, 1);
        gate.rebuild([restored], [], [], Some(handed.clone()), world.now_us)
            .unwrap();
        world.inputs.store_alarm = true;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), Some(Reason::StoreRegression));
        world.inputs.store_alarm = false;
        world.later(20);
        let rollback = Command::Rollback {
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: 1_000_000_000,
            },
            release: release(1, NEW),
        };
        let installed = tick(&mut gate, &mut world, vec![rollback]);
        assert_eq!(installed.decisions, [expected]);
        let accepted = expected == Decision::Accepted;
        assert_eq!(gate.halt().is_none(), accepted);
        let carried = gate.members().unwrap();
        assert_eq!(carried, handed);
        let total: usize = carried.colors.iter().map(|(_, owed)| owed.len()).sum();
        assert_eq!(total, MAX_KEPT);
        let mut anew = Gate::new(bounds());
        let taken = anew.rebuild([], [], [], Some(carried), world.now_us);
        assert_eq!(taken, Ok(()));
    }
}

/// The last tick of a first gate lists shard 2 under host 2 with no action on it. The view first omits the shard
/// on the successor, which took host 2 as its recorded owner. Listed again under host 4 the shard halts the
/// successor on the takeover, and listed again under host 2 it halts nothing.
#[test]
fn a_successor_compares_a_shard_its_predecessor_listed_and_it_first_omits() {
    for taken in [true, false] {
        let mut world = World::new();
        let mut earlier = gate();
        let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        let listed = earlier.kept().find(|kept| kept.shard == shard(2));
        assert_eq!(
            listed.map(|kept| (kept.owner, kept.marked)),
            Some((host(2), false))
        );
        let mut gate = successor(&earlier, &world);
        let taken_row = gate.kept().find(|kept| kept.shard == shard(2));
        assert_eq!(taken_row.map(|kept| kept.marked), Some(false));
        world.omitted.push(shard(2));
        let (omitting, _) = run(&mut gate, &mut world, Vec::new(), 1);
        assert_ne!(omitting, [TAKEOVER]);
        let marked = gate.kept().find(|kept| kept.shard == shard(2));
        assert_eq!(
            marked.map(|kept| (kept.owner, kept.marked)),
            Some((host(2), true))
        );
        if taken {
            take_over(&mut world, 2, 4);
        }
        world.omitted.clear();
        let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
        assert_eq!(listed == [TAKEOVER], taken, "{listed:?}");
    }
}

/// The solo zone with release 1's canary, host 1's restart of shard 1, verified short of full evidence: the gate,
/// the world and the canary.
pub(super) fn canary_on_basic() -> (Gate, World, Action) {
    let mut world = solo();
    world.records.remove(&shard(5));
    canary_on_basic_in(world)
}

/// [`canary_on_basic`] over `world`, whose host 1 owns shard 1 alone.
pub(super) fn canary_on_basic_in(mut world: World) -> (Gate, World, Action) {
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&basic), (State::Verifying, None));
    (gate, world, first.admitted[0])
}

/// The canary's shard left the zone and its removal is accepted, so the first gate holds color A at `moved` with
/// no member, no kept baseline and no action in flight. The records it hands on carry the canary. A successor
/// holds color A the same way and refuses color B `order`, and another release id is installed under a canary of
/// its own. The successor here is the second gate opened in a row with no install between, so the canary passes
/// through a gate that holds no wave.
#[test]
fn a_successor_takes_a_canary_short_of_full_evidence() {
    let (mut earlier, mut world, canary) = canary_on_basic();
    world.omitted.push(shard(1));
    gone(&mut world, 1);
    run(&mut earlier, &mut world, Vec::new(), 1);
    world.later(20);
    let command = removal(&world, 1);
    let removed = tick(&mut earlier, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(read(&removed), MOVED);
    assert_eq!(earlier.unreleased().count(), 0);
    let handed = earlier.members().unwrap();
    let short = Canary {
        action: canary,
        abandoned: false,
    };
    assert_eq!(handed.canary, Some(short));
    assert_eq!(handed.colors, [(A, Vec::new())]);
    let other = Action {
        host: host(2),
        shard: (shard(2), canary.shard.1, canary.shard.2),
        ..canary
    };
    for (logged, taken) in [
        (other, Err(RebuildError::Conflict(canary.id))),
        (canary, Ok(())),
    ] {
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild([logged], [], [], Some(handed.clone()), world.now_us);
        assert_eq!(rebuilt, taken);
        assert_eq!(gate.rebuilt(), taken.is_ok());
        let unreleased: Vec<Action> = gate.unreleased().copied().collect();
        let expected = if taken.is_ok() {
            vec![Action {
                admitted_us: world.now_us,
                ..canary
            }]
        } else {
            Vec::new()
        };
        assert_eq!(
            unreleased, expected,
            "the log's row stands in the canary's place"
        );
    }
    for (command, decision, expected) in [
        (start(A, release(1, NEW)), Decision::Accepted, Some(MOVED)),
        (
            start(B, release(1, NEW)),
            Decision::Refused(Reason::Order),
            None,
        ),
        (start(A, release(2, NEW)), Decision::Accepted, Some(DONE)),
    ] {
        let second = successor(&earlier, &world);
        let again = second.members().unwrap();
        assert_eq!((again.canary, again.colors.len()), (Some(short), 0));
        let mut gate = successor(&second, &world);
        assert_eq!(gate.members().unwrap().canary, Some(short));
        assert_eq!(gate.unreleased().count(), 0);
        assert_eq!(
            gate.deliverable(canary.id, &world.observation()),
            Err(Reason::Unknown)
        );
        let mut world = world.clone();
        world.later(20);
        let installed = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(installed.decisions, [decision]);
        assert_eq!(installed.admitted, []);
        if let Some(expected) = expected {
            assert_eq!(read(&installed), expected);
        }
    }
}

/// A successor reads a canary it took as its predecessor does. A canary verified short of full evidence whose
/// shard stands on its host reaches full evidence on the successor, which then reads the color done. A canary
/// that an `Abandon` ended stays abandoned on the successor. After `world.complete(&first.admitted[0])`, both
/// gates hold the color on the canary.
#[test]
fn a_successor_grades_a_canary_it_took_and_holds_on_an_abandoned_one() {
    let (earlier, mut world, _) = canary_on_basic();
    let mut taken = successor(&earlier, &world);
    world.later(20);
    let installed = tick(&mut taken, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    assert_eq!(read(&installed), (State::Verifying, None));
    let record = world.records.get_mut(&shard(1)).unwrap();
    let session = session_of(record.generation.get() as u32, record.attempts * 2);
    record.checkpoint = Some(crate::failover::records::NamedCheckpoint {
        session,
        ..Default::default()
    });
    let (full, _) = run(&mut taken, &mut world, Vec::new(), 2);
    assert_eq!(full.last(), Some(&DONE));
    assert_eq!(taken.members(), None);

    let mut world = solo();
    world.records.remove(&shard(5));
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let id = first.admitted[0].id;
    world.later(20);
    let abandoned = tick(&mut earlier, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    let ended = Canary {
        action: first.admitted[0],
        abandoned: true,
    };
    assert_eq!(earlier.members().unwrap().canary, Some(ended));
    let mut after = successor(&earlier, &world);
    assert_eq!(after.unreleased().count(), 0);
    assert_eq!(after.members().unwrap().canary, Some(ended));
    world.complete(&first.admitted[0]);
    for held in [&mut earlier, &mut after] {
        let mut world = world.clone();
        world.later(20);
        let again = tick(held, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(again.decisions, [Decision::Accepted]);
        assert_eq!(again.admitted, []);
        let waiting = (State::Verifying, Some(Reason::Canary));
        assert_eq!(read(&again), waiting);
        let (reads, order) = run(held, &mut world, Vec::new(), 3);
        assert_eq!(reads, [waiting; 3]);
        assert_eq!(order, []);
        assert_eq!(held.members().unwrap().canary, Some(ended));
    }
}

#[test]
fn a_successor_on_a_clock_below_its_canary_s_admission_grades_the_canary_from_the_rebuild() {
    let (earlier, mut world, canary) = canary_on_basic();
    world.now_us = canary.admitted_us - 500;
    let mut taken = successor(&earlier, &world);
    world.later(5);
    let installed = tick(&mut taken, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    assert_eq!(read(&installed), (State::Verifying, None));
    let record = world.records.get_mut(&shard(1)).unwrap();
    let session = session_of(record.generation.get() as u32, record.attempts * 2);
    record.checkpoint = Some(crate::failover::records::NamedCheckpoint {
        session,
        ..Default::default()
    });
    world.later(4);
    let inside = tick(&mut taken, &mut world, Vec::new());
    assert_eq!(
        read(&inside),
        (State::Verifying, None),
        "9 us after the rebuild, inside the window of 10"
    );
    assert_eq!(
        taken.rebuild([canary], [], [], None, world.now_us),
        Ok(()),
        "the canary logged under the time it was handed with"
    );
    assert_eq!(taken.unreleased().count(), 0);
    world.later(1);
    let passed = tick(&mut taken, &mut world, Vec::new());
    assert_eq!(read(&passed), DONE, "10 us after the rebuild");
    assert_eq!(taken.members(), None);
}

#[test]
fn a_successor_on_a_clock_ahead_of_a_handed_admission_grades_the_row_over_a_window_of_its_own() {
    let (earlier, mut world, canary) = canary_on_basic();
    world.now_us = canary.admitted_us + 50_000;
    let mut taken = successor(&earlier, &world);
    checkpoint_shard_1(&mut world);
    world.later(5);
    let installed = tick(&mut taken, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(
        read(&installed),
        (State::Verifying, None),
        "the canary, 5 us after the rebuild, inside the window of 10"
    );
    world.later(5);
    let passed = tick(&mut taken, &mut world, Vec::new());
    assert_eq!(read(&passed), DONE, "the canary, 10 us after the rebuild");

    let mut world = solo();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let logged = first.admitted[0];
    world.now_us += 50_000;
    let mut taken = successor(&earlier, &world);
    world.complete(&logged);
    world.later(5);
    tick(&mut taken, &mut world, Vec::new());
    assert_eq!(
        taken.unreleased().count(),
        1,
        "a logged row, 5 us after the rebuild, inside the window of 10"
    );
    world.later(5);
    tick(&mut taken, &mut world, Vec::new());
    assert_eq!(taken.unreleased().count(), 0, "10 us after the rebuild");
}

#[test]
fn a_first_rebuild_refuses_a_canary_beside_a_logged_restart_of_its_release_under_another_digest() {
    let (earlier, world, canary) = canary_on_basic();
    let handed = earlier.members().unwrap();
    let same = logged(&world, 9, 2);
    assert_eq!((same.kind, same.release()), (canary.kind, Some(1)));
    let other = Action {
        kind: ActionKind::Restart {
            release: 1,
            digest: [0x33; 32],
        },
        ..same
    };
    let mut gate = Gate::new(bounds());
    assert_eq!(
        gate.rebuild([other], [], [], Some(handed.clone()), world.now_us),
        Err(RebuildError::Release(1))
    );
    assert!(!gate.rebuilt());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(
        gate.rebuild([same], [], [], Some(handed.clone()), world.now_us),
        Ok(())
    );
    assert_eq!(gate.unreleased().copied().collect::<Vec<_>>(), [same]);
    assert_eq!(gate.members().unwrap().canary, handed.canary);
    let mut rebuilt = super::gate();
    assert_eq!(
        rebuilt.rebuild([other], [], [], Some(handed), world.now_us),
        Ok(()),
        "a gate that has rebuilt takes no canary"
    );
    assert_eq!(rebuilt.unreleased().copied().collect::<Vec<_>>(), [other]);
    assert_eq!(rebuilt.members(), None);
}

/// Shard 1 holds a restart of release 1 with full evidence on host 1, of color A, and a handoff moved it to host
/// 3, of color B. Color B is installed with the shard listed, and a second handoff moves it back to host 1 ahead
/// of its restart on host 3. The wave holds `moved`: host 3 owes the member's restart, and the restart under
/// color A completes nothing.
#[test]
fn a_listed_member_handed_out_of_its_color_ahead_of_its_restart_holds_the_wave() {
    let mut world = World::new();
    let mut gate = gate();
    run_color_a(&mut gate, &mut world, Vec::new());
    world.later(20);
    let command = handoff(&world, 1, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    run(&mut gate, &mut world, moved.admitted, 4);
    let mut record = world.records[&shard(1)];
    assert_eq!(record.owner, host(3));
    record.standby = Some(host(1));
    world.put(record);
    world.departed.clear();
    world.later(20);
    let commands = vec![start(B, release(1, NEW)), handoff(&world, 1, 10)];
    let back = tick(&mut gate, &mut world, commands);
    assert_eq!(back.decisions[0], Decision::Accepted);
    assert_eq!(admitted_pairs(&back), [(3, 1)], "the handoff alone");
    assert!(matches!(back.admitted[0].kind, ActionKind::Transfer { .. }));
    assert_eq!(gate.members(), Some(owed(B, &[(1, 3), (3, 3), (4, 4)])));
    let (reads, order) = run(&mut gate, &mut world, back.admitted, 12);
    assert_eq!(world.records[&shard(1)].owner, host(1));
    assert_eq!(order, [(3, 3), (4, 4)]);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&MOVED));
    let members = membership(B, &[(1, 3, false), (3, 3, true), (4, 4, true)]);
    assert_eq!(gate.members(), Some(members));
}

/// A gate that has rebuilt keeps the owed members of its first rebuild through a later one, whatever that names.
/// Its own kept baseline of a shard stands over an action row a later rebuild restores for that shard: the view
/// omitted shard 2 under host 4, the later rebuild restores a restart admitted under host 2, and the shard
/// listed again under host 2 halts on the takeover.
#[test]
fn a_rebuilt_gate_keeps_its_members_and_its_kept_baseline_through_a_later_rebuild() {
    let first = owed(A, &[(7, 1)]);
    let mut seeded = Gate::new(bounds());
    seeded.rebuild([], [], [], Some(first.clone()), 0).unwrap();
    seeded.rebuild([], [], [], None, 0).unwrap();
    assert_eq!(seeded.members(), Some(first.clone()));
    let other = owed(B, &[(8, 3)]);
    seeded.rebuild([], [], [], Some(other), 0).unwrap();
    assert_eq!(seeded.members(), Some(first));

    let mut world = World::new();
    let older = logged(&world, 7, 2);
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    take_over(&mut world, 2, 4);
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(2));
    run(&mut gate, &mut world, Vec::new(), 1);
    let kept = |gate: &Gate| -> Vec<(u32, Host)> {
        let marked = gate.kept().filter(|kept| kept.marked);
        marked.map(|kept| (kept.shard.get(), kept.owner)).collect()
    };
    assert_eq!(kept(&gate), [(2, host(4))]);
    gate.rebuild([older], [], [], None, world.now_us).unwrap();
    assert_eq!(kept(&gate), [(2, host(4))]);
    assert_eq!(gate.unreleased().count(), 1);
    let record = world.records.get_mut(&shard(2)).unwrap();
    record.owner = host(2);
    record.attempts += 1;
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

fn wide(n: usize) -> ExitOperation {
    let mut bytes = [0xA0; 16];
    bytes[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
    ExitOperation::new(bytes).unwrap()
}

#[test]
fn an_admission_holds_the_unreleased_rows_to_the_bound_a_successor_s_rebuild_takes() {
    let mut world = World::new();
    let crowd = 6..6 + MAX_HOSTS as u32;
    for at in crowd.clone() {
        world.put(shard_record(at, 3, None));
        world.unreported.push(shard(at));
    }
    let log: Vec<Action> = crowd
        .map(|at| {
            let record = &world.records[&shard(at)];
            Action {
                id: wide(at as usize),
                host: record.owner,
                shard: (record.shard, record.generation, record.attempts),
                volume: record.active,
                kind: ActionKind::Restart {
                    release: 1,
                    digest: NEW,
                },
                seen: Some(([1; 16], 1)),
                admitted_us: world.now_us,
                retry: 0,
            }
        })
        .collect();
    let mut gate = gate_with(2, 2);
    assert_eq!(gate.rebuild(log, [], [], None, world.now_us), Ok(()));
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let command = handoff(&world, 2, 7);
    let full = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(full.decisions, [Decision::Refused(Reason::HostCap)]);
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let mut taken = Gate::new(bounds());
    let log = gate.unreleased().copied();
    let rebuilt = taken.rebuild(log, [], gate.kept(), gate.members(), world.now_us);
    assert_eq!(rebuilt, Ok(()), "the successor takes the log it is owed");
}

#[test]
fn a_rebuild_holds_the_handoff_receipts_to_their_bound() {
    let mut world = World::new();
    let mut gate = gate();
    let record = world.records[&shard(1)];
    for n in 0..MAX_HOSTS {
        let command = Command::Handoff {
            id: wide(n),
            shard: shard(1),
            generation: record.generation,
            attempts: record.attempts,
        };
        let abandon = Command::Abandon { id: wide(n) };
        let outcome = tick(&mut gate, &mut world, vec![command, abandon]);
        assert!(
            matches!(outcome.decisions[0], Decision::Admitted(_)),
            "handoff {n}"
        );
    }
    let further = logged_transfer(&world, 9, 2);
    let refused = gate.rebuild([further], [], [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Length));
    assert_eq!(gate.unreleased().count(), 0);
    let mut fresh = Gate::new(bounds());
    assert_eq!(fresh.rebuild([further], [], [], None, world.now_us), Ok(()));
}

fn replaced_handoffs(world: &World, rows: usize) -> Handover {
    let row = |n: usize| Action {
        id: wide(n),
        ..logged_transfer(world, 7, 1)
    };
    Handover {
        replaced: (0..rows).map(row).collect(),
        ..Handover::default()
    }
}

#[test]
fn a_handed_replaced_handoff_is_a_receipt_for_a_rebuild_and_for_a_handoff_command() {
    let mut world = World::new();
    let handoff_9 = logged_transfer(&world, 9, 2);
    let orphan = Action {
        retry: 1,
        ..handoff_9
    };
    for (further, name) in [(handoff_9, "a handoff"), (orphan, "a retry with no parent")] {
        let mut over = Gate::new(bounds());
        let handed = replaced_handoffs(&world, MAX_HOSTS);
        let refused = over.rebuild([further], [], [], handed, world.now_us);
        assert_eq!(
            (refused, over.rebuilt()),
            (Err(RebuildError::Length), false),
            "the record brings every receipt of the bound, and the log {name} more"
        );
        let mut short = Gate::new(bounds());
        let handed = replaced_handoffs(&world, MAX_HOSTS - 1);
        let taken = short.rebuild([further], [], [], handed, world.now_us);
        assert_eq!((taken, short.unreleased().count()), (Ok(()), 1), "{name}");
    }
    let mut full = Gate::new(bounds());
    let handed = replaced_handoffs(&world, MAX_HOSTS);
    let taken = full.rebuild([], [], [], handed, world.now_us);
    assert_eq!((taken, full.unreleased().count()), (Ok(()), 0));
    world.later(1);
    let command = handoff(&world, 4, 9);
    let new = tick(&mut full, &mut world, vec![command]);
    assert_eq!(
        new.decisions,
        [Decision::Refused(Reason::Receipts)],
        "no row of the gate stands unreleased or abandoned, and its receipts are at their bound"
    );
}

fn colored(colors: usize) -> Members {
    let member = |n: usize| Member {
        shard: shard(100 + n as u32),
        owner: host(1),
        complete: false,
    };
    Members {
        release: 1,
        target: NEW,
        colors: (0..colors)
            .map(|n| (Color(10 + n as u16), vec![member(n)]))
            .collect(),
        canary: None,
    }
}

#[test]
fn a_rebuild_holds_a_record_s_colors_to_the_bound_of_a_queued_release() {
    let mut over = Gate::new(bounds());
    let refused = over.rebuild([], [], [], Some(colored(MAX_HOSTS + 1)), 0);
    assert_eq!(refused, Err(RebuildError::Length));
    let mut within = Gate::new(bounds());
    let taken = within.rebuild([], [], [], Some(colored(MAX_HOSTS)), 0);
    assert_eq!(taken, Ok(()));
}

#[test]
fn an_install_holds_a_release_s_colors_to_the_bound_of_a_queued_release() {
    let mut world = World::new();
    let mut gate = gate();
    let mut wide = release(1, NEW);
    wide.colors = (0..=MAX_HOSTS as u16).map(|n| Color(1 + n)).collect();
    let installed = tick(&mut gate, &mut world, vec![start(A, wide)]);
    let authorization = Decision::Refused(Reason::Authorization);
    assert_eq!(installed.decisions, [authorization]);
    assert!(gate.installed().is_none());
}

#[test]
fn a_successor_admits_no_abandoned_handoff_again_where_the_log_still_holds_it() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command.clone()]).admitted[0];
    world.later(1);
    let abandon = Command::Abandon { id: action.id };
    let ended = tick(&mut earlier, &mut world, vec![abandon.clone()]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!(earlier.handover().abandoned, [action]);
    let mut gate = Gate::new(bounds());
    let handed = earlier.handover();
    let rebuilt = gate.rebuild([action], [], earlier.kept(), handed, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(
        gate.unreleased().count(),
        0,
        "the logged row stands abandoned"
    );
    world.later(1);
    let copies = tick(&mut gate, &mut world, vec![abandon, command]);
    assert_eq!(copies.decisions[0], Decision::Accepted);
    assert_eq!(copies.details[1], Some(Detail::Receipt));
    assert_eq!(copies.admitted, []);
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.handover().abandoned, [action]);
}

#[test]
fn a_successor_admits_no_abandoned_restart_again_under_its_id() {
    let mut world = World::new();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let (_, order) = run(&mut earlier, &mut world, first.admitted, 1);
    assert_eq!(order, [(1, 5)]);
    let restart = *earlier.unreleased().next().unwrap();
    world.later(1);
    let abandon = Command::Abandon { id: restart.id };
    let ended = tick(&mut earlier, &mut world, vec![abandon.clone()]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    let (_, later) = run(&mut gate, &mut world, installed.admitted.clone(), 6);
    let admitted = [admitted_pairs(&installed), later].concat();
    assert_eq!(admitted, [(1, 1)], "shard 5 holds host 1's slot, abandoned");
    let copy = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(copy.decisions, [Decision::Accepted]);
}

#[test]
fn a_successor_admits_no_restart_again_whose_retry_was_abandoned() {
    let mut world = World::new();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let (_, order) = run(&mut earlier, &mut world, first.admitted, 1);
    assert_eq!(order, [(1, 5)]);
    let restart = *earlier.unreleased().next().unwrap();
    world.later(1);
    world.entry(5).exit = exit(restart.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut earlier, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, restart.shard));
    world.later(1);
    let abandon = Command::Abandon { id: restart.id };
    let ended = tick(&mut earlier, &mut world, vec![abandon.clone()]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    let lists = |gate: &Gate| (gate.handover().abandoned, gate.handover().replaced);
    assert_eq!(lists(&earlier), (vec![retry], vec![restart]));
    world.entry(5).exit = None;
    for log in [vec![], vec![restart, retry]] {
        let mut world = world.clone();
        let held = log.len();
        let mut gate = Gate::new(bounds());
        let handed = earlier.handover();
        let rebuilt = gate.rebuild(log, [], earlier.kept(), handed, world.now_us);
        assert_eq!(rebuilt, Ok(()), "the log holds {held} rows");
        assert_eq!(gate.unreleased().count(), 0);
        world.later(20);
        let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(installed.decisions, [Decision::Accepted]);
        let (_, later) = run(&mut gate, &mut world, installed.admitted.clone(), 6);
        let admitted = [admitted_pairs(&installed), later].concat();
        assert_eq!(admitted, [(1, 1)], "the log holds {held} rows");
        let copy = tick(&mut gate, &mut world, vec![abandon.clone()]);
        assert_eq!(copy.decisions, [Decision::Accepted]);
        assert_eq!(lists(&gate), (vec![retry], vec![restart]));
    }
}

#[test]
fn a_successor_that_opens_between_a_retry_and_its_abandon_keeps_the_replaced_action() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let parent = tick(&mut earlier, &mut world, vec![command.clone()]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut earlier, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    assert_eq!(earlier.handover().replaced, [parent]);
    let mut gate = successor(&earlier, &world);
    let rebuilt_us = world.now_us;
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|held| held.id).collect();
    assert_eq!(unreleased, [retry.id]);
    assert_eq!(
        gate.handover().replaced,
        [parent],
        "the successor hands the replaced handoff on while its retry stands unreleased"
    );
    world.entry(1).exit = None;
    world.later(20);
    let commands = vec![Command::Abandon { id: parent.id }, command];
    let decided = tick(&mut gate, &mut world, commands);
    assert_eq!(decided.decisions[0], Decision::Accepted);
    let receipt = Action {
        admitted_us: rebuilt_us,
        ..parent
    };
    assert_eq!(
        (decided.decisions[1], decided.details[1]),
        (Decision::Admitted(receipt), Some(Detail::Receipt)),
        "the copy of the handoff is answered with the replaced handoff's own row"
    );
    assert_ne!(parent.id, retry.id);
    assert_eq!(decided.admitted, []);
    assert_eq!(gate.unreleased().count(), 0, "the abandon ends the retry");
}

fn replaced_restarts(world: &World, rows: usize) -> Handover {
    let row = |n: usize| Action {
        id: wide(n),
        kind: ActionKind::Restart {
            release: 100 + n as u64,
            digest: NEW,
        },
        ..logged(world, 1, 3)
    };
    Handover {
        replaced: (0..rows).map(row).collect(),
        ..Handover::default()
    }
}

#[test]
fn a_rebuild_counts_no_release_whose_replaced_restart_stands_for_no_canary() {
    let world = World::new();
    let mut gate = Gate::new(bounds());
    let handed = replaced_restarts(&world, MAX_HOSTS);
    let restart = logged(&world, 7, 1);
    let taken = gate.rebuild([restart], [], [], handed, world.now_us);
    assert_eq!(
        (taken, gate.unreleased().count()),
        (Ok(()), 1),
        "each replaced restart's retry is gone, so its release has no canary to hand on"
    );
    let mut heir = Gate::new(bounds());
    let log = gate.logged();
    let rebuilt = heir.rebuild(log, [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
}

#[test]
fn an_admission_holds_the_releases_with_a_canary_to_the_count_a_rebuild_takes() {
    let mut world = solo();
    let mut gate = gate();
    world.inputs.hosts = true;
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    let rows: Vec<Action> = (0..MAX_HOSTS)
        .map(|n| Action {
            id: wide(n),
            kind: ActionKind::Restart {
                release: 100 + n as u64,
                digest: NEW,
            },
            ..logged(&world, 7, 2)
        })
        .collect();
    let restored = gate.rebuild(rows.clone(), [], [], None, world.now_us);
    assert_eq!(restored, Ok(()));
    short_of_full(&mut world, &mut gate, &rows[..1]);
    assert_eq!(gate.handover().canaries.len(), MAX_HOSTS);
    world.inputs.hosts = false;
    world.later(1);
    let full = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (full.state, full.reason, full.admitted.len()),
        (State::Held, Some(Reason::Receipts), 0),
        "the first restart of the installed release would be the canary of one release more"
    );
    let mut heir = Gate::new(bounds());
    let log = gate.logged();
    let rebuilt = heir.rebuild(log, [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(
        rebuilt,
        Ok(()),
        "the successor takes the record and the log"
    );
}

#[test]
fn a_restored_replaced_restart_spaces_no_copy_of_its_own_retry() {
    let spaced = Bounds::new(1, 1, 10, 10_000, 5_000, 100, 20_000).unwrap();
    let mut fixture = solo();
    let mut earlier = Gate::new(spaced);
    earlier.rebuild([], [], [], None, 0).unwrap();
    let parent = tick(&mut earlier, &mut fixture, vec![start(A, release(1, NEW))]).admitted[0];
    fixture.later(1);
    fixture.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut fixture, Vec::new());
    fixture.later(20_000);
    let retry = tick(&mut earlier, &mut fixture, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    assert_eq!(earlier.handover().replaced, [parent]);
    let handed = (earlier.logged(), earlier.handover());
    let logged = (vec![parent, retry], Handover::default());
    for (name, (log, record)) in [("a handover", handed), ("a log of both rows", logged)] {
        let mut world = fixture.clone();
        let mut gate = Gate::new(spaced);
        let rebuilt = gate.rebuild(log, [], earlier.kept(), record, world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        world.later(1);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted], "{name}");
        assert_eq!(
            gate.deliverable(retry.id, &world.observation()),
            Ok(()),
            "{name}: the retry waited out its host's spacing on the earlier gate, ahead of its admission"
        );
        world.later(20);
        world.complete(&retry);
        let next = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (next.state, next.reason, next.admitted.len()),
            (State::Verifying, Some(Reason::Spacing), 0),
            "{name}: host 1's next restart waits out the spacing behind the restored rows"
        );
        world.later(20_000);
        let spaced_out = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&spaced_out), [(1, 5)], "{name}");
    }
}

#[test]
fn an_abandon_of_a_replaced_action_ends_no_row_that_is_not_its_retry() {
    let (mut world, parent, retry) = super::rules::retried();
    let other = Action {
        id: retry.id,
        ..logged_transfer(&world, 9, 2)
    };
    let handed = Handover {
        replaced: vec![parent],
        ..Handover::default()
    };
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([other], [], [], handed, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(
        gate.handover().replaced,
        [],
        "the row under the retry identity is a handoff of another shard, and the gate holds no retry"
    );
    world.later(1);
    let abandon = Command::Abandon { id: parent.id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|held| held.id).collect();
    assert_eq!(
        unreleased,
        [other.id],
        "the handoff of shard 2 stays in flight"
    );
}

#[test]
fn a_rebuild_reads_no_conflict_in_a_first_attempt_under_an_abandoned_handoff_s_retry_identity() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let parent = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut earlier, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    let first_attempt = Action {
        id: retry.id,
        ..parent
    };
    let unrelated = Action {
        retry: 1,
        ..logged(&world, 8, 3)
    };
    for log in [vec![], vec![unrelated]] {
        let held = log.len();
        let handed = Handover {
            abandoned: vec![parent, first_attempt],
            ..Handover::default()
        };
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild(log, [], [], handed.clone(), world.now_us);
        assert_eq!(
            (rebuilt, gate.handover().abandoned),
            (Ok(()), handed.abandoned),
            "a log of {held} rows: both abandoned handoffs are first attempts"
        );
    }
}

#[test]
fn a_gate_hands_on_an_abandoned_action_whose_tenure_moved_and_the_log_restores_none_of_it() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: action.id }],
    );
    assert_eq!(gate.handover().abandoned, [action]);
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.handover().abandoned, [action], "a kept baseline");
    world.omitted.clear();
    take_over(&mut world, 1, 3);
    world.later(1);
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&moved), TAKEOVER);
    assert_eq!(gate.handover().abandoned, [action], "a moved tenure");
    let mut taken = Gate::new(bounds());
    let rebuilt = taken.rebuild([action], [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(
        taken.unreleased().count(),
        0,
        "the logged row stays abandoned"
    );
    world.later(20);
    let other = tick(&mut taken, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(other.decisions, [Decision::Accepted]);
}

fn abandoned_rows(world: &World, rows: usize) -> Handover {
    let row = |n: usize| Action {
        id: wide(n),
        kind: ActionKind::Restart {
            release: 9,
            digest: NEW,
        },
        ..logged(world, 1, 3)
    };
    Handover {
        abandoned: (0..rows).map(row).collect(),
        ..Handover::default()
    }
}

#[test]
fn a_rebuild_holds_a_record_s_abandoned_actions_to_their_bound() {
    let world = World::new();
    let mut over = Gate::new(bounds());
    let handed = abandoned_rows(&world, MAX_HOSTS + 1);
    let refused = over.rebuild([], [], [], handed, world.now_us);
    assert_eq!(refused, Err(RebuildError::Length));
    assert!(!over.rebuilt());
    let mut full = Gate::new(bounds());
    let handed = abandoned_rows(&world, MAX_HOSTS);
    let beside = full.rebuild([logged(&world, 7, 1)], [], [], handed, world.now_us);
    assert_eq!(
        beside,
        Err(RebuildError::Length),
        "one live row past the budget"
    );
}

#[test]
fn a_gate_holds_its_abandoned_rows_to_the_bound_of_the_record_it_hands_on() {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0).unwrap());
    let handed = abandoned_rows(&world, MAX_HOSTS - 1);
    let taken = gate.rebuild([], [], [], handed, world.now_us);
    assert_eq!(taken, Ok(()));
    let command = handoff(&world, 4, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    let further = handoff(&world, 3, 8);
    let full = tick(&mut gate, &mut world, vec![further.clone()]);
    assert_eq!(full.decisions, [Decision::Refused(Reason::Receipts)]);
    let abandon = Command::Abandon { id: action.id };
    let ended = tick(&mut gate, &mut world, vec![abandon, further]);
    let receipts = Decision::Refused(Reason::Receipts);
    assert_eq!(ended.decisions, [Decision::Accepted, receipts]);
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.handover().abandoned.len(), MAX_HOSTS);
    let mut heir = Gate::new(bounds());
    let rebuilt = heir.rebuild([], [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
}

#[test]
fn a_successor_takes_the_readings_against_a_handoff_and_halts_on_the_owner_change_it_explains_no_more()
 {
    let refusal = ExitStatus::Restarting(Restart::TransferRefused);
    for status in [Some(resumed()), Some(refusal), None] {
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
        world.later(1);
        world.entry(1).exit = status.and_then(|status| exit(action.id, status));
        tick(&mut earlier, &mut world, Vec::new());
        assert_eq!(
            earlier.handover().readings.len(),
            usize::from(status.is_some())
        );
        let mut gate = successor(&earlier, &world);
        world.entry(1).exit = None;
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        let listed = tick(&mut gate, &mut world, Vec::new());
        let halted = read(&listed) == TAKEOVER;
        assert_eq!(halted, status.is_some(), "{status:?}: {listed:?}");
        assert_eq!(gate.unreleased().count(), 1, "{status:?}");
    }
}

fn short_of_full(world: &mut World, gate: &mut Gate, rows: &[Action]) {
    world.later(20);
    for row in rows {
        world.complete(row);
        world.records.get_mut(&row.shard.0).unwrap().checkpoint = None;
    }
    tick(gate, world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_gate_hands_on_the_canary_it_verified_beside_a_restored_record_of_another_release() {
    for emptied in [false, true] {
        let mut world = solo();
        world.records.remove(&shard(5));
        let row = logged(&world, 7, 1);
        let mut other = owed(B, &[(3, 3)]);
        other.release = 2;
        if emptied {
            other.colors[0].1.clear();
        }
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild([row], [], [], Some(other.clone()), world.now_us);
        assert_eq!(rebuilt, Ok(()));
        short_of_full(&mut world, &mut gate, &[row]);
        let canary = Canary {
            action: row,
            abandoned: false,
        };
        let handed = gate.handover();
        let (release, own) = match emptied {
            true => (1, Some(canary)),
            false => (2, None),
        };
        let members = handed.members.as_ref().unwrap();
        assert_eq!((members.release, members.canary), (release, own));
        let others = if emptied { vec![] } else { vec![canary] };
        assert_eq!(handed.canaries, others, "emptied {emptied}");
        let taken = successor(&gate, &world);
        assert_eq!(taken.watchable().collect::<Vec<_>>(), [shard(1)]);
        assert_eq!(taken.handover(), handed, "emptied {emptied}");
    }
}

#[test]
fn a_gate_hands_on_the_canary_of_each_release_short_of_full_evidence() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let first = logged(&world, 7, 1);
    let second = Action {
        kind: ActionKind::Restart {
            release: 2,
            digest: NEW,
        },
        ..logged(&world, 8, 2)
    };
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([first, second], [], [], None, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    short_of_full(&mut world, &mut gate, &[first, second]);
    let short = |action: Action| Canary {
        action,
        abandoned: false,
    };
    let handed = gate.handover();
    let own = handed.members.as_ref().and_then(|owed| owed.canary);
    assert_eq!(own, Some(short(first)));
    assert_eq!(handed.canaries, [short(second)]);
    let taken = successor(&gate, &world);
    assert_eq!(
        taken.watchable().collect::<Vec<_>>(),
        [shard(1), shard(2)],
        "the successor watches both canaries"
    );
    assert_eq!(taken.handover(), handed);
    let mut twice = handed.clone();
    twice.canaries.push(short(first));
    let refused = Gate::new(bounds()).rebuild([], [], [], twice, world.now_us);
    assert_eq!(refused, Err(RebuildError::Conflict(first.id)));
}

#[test]
fn a_halted_reopen_keeps_its_abandoned_restart_of_an_earlier_release_beside_the_record_that_names_it()
 {
    let mut world = World::new();
    let mut earlier = gate();
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let abandoned = first.admitted[0];
    world.later(1);
    let commands = vec![
        Command::Abandon { id: abandoned.id },
        start(A, release(2, NEW)),
    ];
    let second = tick(&mut earlier, &mut world, commands);
    assert_eq!(second.decisions, [Decision::Accepted; 2]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(halted.state, State::Halted);
    world.inputs.store_alarm = false;
    assert_eq!(earlier.handover().abandoned, [abandoned]);
    let mut reopened = Gate::succeeding(bounds(), &earlier);
    let log = earlier.unreleased().copied();
    let rebuilt = reopened.rebuild(log, [], earlier.kept(), earlier.handover(), world.now_us);
    assert_eq!(
        rebuilt,
        Ok(()),
        "the record names a row the kept gate holds, and the gate takes no row of the record"
    );
    assert_eq!(reopened.halt(), Some(Reason::StoreRegression));
    assert_eq!(
        (reopened.handover(), reopened.installed()),
        (earlier.handover(), earlier.installed()),
        "the gate of the reopen hands on what the gate it replaces held, under the same wave"
    );
    world.later(1);
    let copy = Command::Abandon { id: abandoned.id };
    let answered = tick(&mut reopened, &mut world, vec![copy]);
    assert_eq!(answered.decisions, [Decision::Accepted]);
    let foreign = Action {
        id: wide(1),
        ..abandoned
    };
    let beside = reopened.rebuild([foreign], [], [], None, world.now_us);
    assert_eq!(
        (
            beside,
            reopened.unreleased().any(|row| row.id == foreign.id)
        ),
        (Ok(()), true),
        "a logged restart of the earlier release is restored beside the wave's rows"
    );
    assert_eq!(
        reopened.handover().abandoned,
        [abandoned],
        "and the abandoned restart stays abandoned"
    );
}

#[test]
fn a_rebuild_holds_the_releases_with_a_canary_to_come_to_the_bound_of_a_handover() {
    let world = World::new();
    let short = |n: usize| Canary {
        action: Action {
            id: wide(n),
            kind: ActionKind::Restart {
                release: 100 + n as u64,
                digest: NEW,
            },
            ..logged(&world, 1, 3)
        },
        abandoned: false,
    };
    let handed = |canaries: usize| Handover {
        canaries: (0..canaries).map(short).collect(),
        ..Handover::default()
    };
    let mut gate = Gate::new(bounds());
    let taken = gate.rebuild([], [], [], handed(MAX_HOSTS), world.now_us);
    assert_eq!(taken, Ok(()));
    assert_eq!(gate.handover().canaries.len(), MAX_HOSTS - 1);
    let further = gate.rebuild([short(MAX_HOSTS).action], [], [], None, world.now_us);
    assert_eq!(further, Err(RebuildError::Length));
    let mut heir = Gate::new(bounds());
    let rebuilt = heir.rebuild([], [], gate.kept(), gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
}

#[test]
fn a_rebuild_takes_a_log_that_holds_a_replaced_action_beside_its_retry_at_the_bound() {
    let (mut world, action, retry) = super::rules::retried();
    let crowd = 6..5 + MAX_HOSTS as u32;
    for at in crowd.clone() {
        world.put(shard_record(at, 3, None));
    }
    let rows = crowd.map(|at| Action {
        id: wide(at as usize),
        ..logged(&world, 1, at)
    });
    let log: Vec<Action> = [action, retry].into_iter().chain(rows).collect();
    assert_eq!(log.len(), MAX_HOSTS + 1);
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild(log, [], [], None, world.now_us), Ok(()));
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let mut over = Gate::new(bounds());
    let live = (6..7 + MAX_HOSTS as u32).map(|at| Action {
        id: wide(at as usize),
        ..logged(&world, 1, 1)
    });
    let refused = over.rebuild(live, [], [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Length));
}

#[test]
fn the_first_rebuild_behind_a_reopen_reads_its_whole_log_ahead_and_ends_only_the_rows_it_leaves_out()
 {
    let (mut world, action, retry) = super::rules::retried();
    let crowd = 6..5 + MAX_HOSTS as u32;
    for at in crowd.clone() {
        world.put(shard_record(at, 3, None));
    }
    let rows: Vec<Action> = (crowd.clone())
        .map(|at| Action {
            id: wide(at as usize),
            ..logged(&world, 1, at)
        })
        .collect();
    let log: Vec<Action> = [action, retry].into_iter().chain(rows.clone()).collect();
    let mut replaced = Gate::new(bounds());
    assert_eq!(
        replaced.rebuild(log.clone(), [], [], None, world.now_us),
        Ok(())
    );
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(replaced.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    let (omitted, last) = (rows[0], rows[rows.len() - 1]);
    let listed = |row: &&Action| row.id != omitted.id && row.id != last.id;
    let long: Vec<Action> = (log.iter().filter(listed))
        .chain(log.iter().filter(listed))
        .chain([&last])
        .copied()
        .collect();
    assert!(long.len() > MAX_HOSTS + 1);
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        reopened.rebuild(long, [], [], None, world.now_us),
        Ok(()),
        "the log holds a replaced action beside its retry and each row twice, past one row a host"
    );
    let held = |gate: &Gate, id: ExitOperation| gate.unreleased().any(|row| row.id == id);
    assert_eq!(
        (
            reopened.unreleased().count(),
            held(&reopened, last.id),
            held(&reopened, omitted.id),
            reopened.handover().abandoned
        ),
        (MAX_HOSTS - 1, true, false, vec![omitted]),
        "the row at the log's end stays in flight, and the one row the log leaves out ends abandoned"
    );
    let mut heir = Gate::new(bounds());
    let taken = heir.rebuild(log, [], reopened.kept(), reopened.handover(), world.now_us);
    assert_eq!(
        (taken, held(&heir, omitted.id), heir.handover().abandoned),
        (Ok(()), false, vec![omitted]),
        "a successor whose log still holds the ended row restores it abandoned"
    );
    let over = (0..=4 * MAX_HOSTS).map(|_| last);
    let mut refused = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (
            refused.rebuild(over, [], [], None, world.now_us),
            refused.unreleased().count()
        ),
        (Err(RebuildError::Length), MAX_HOSTS),
        "a log past four rows a host is refused, and the refused rebuild ends no row"
    );
}

#[test]
fn a_successor_reads_a_transfer_its_predecessor_never_sent_as_explaining_no_owner_change() {
    for sent in [false, true] {
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let admitted = match sent {
            true => tick(&mut earlier, &mut world, vec![command]),
            false => earlier.tick(&world.observation(), vec![command]),
        };
        let action = admitted.admitted[0];
        let unsent: Vec<bool> = (earlier.handover().readings.iter())
            .map(|reading| reading.unsent)
            .collect();
        assert_eq!(unsent, if sent { vec![] } else { vec![true] });
        let mut gate = successor(&earlier, &world);
        world.hosts.get_mut(&host(3)).unwrap().fresh = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        let listed = tick(&mut gate, &mut world, Vec::new());
        let halted = read(&listed) == TAKEOVER;
        assert_eq!(halted, !sent, "sent {sent}: {listed:?}");
        assert_eq!(
            gate.unreleased().map(|held| held.id).next(),
            Some(action.id)
        );
    }
}
