//! What a successor gate takes from the controller beside the action log: every recorded owner with its mark, and
//! the whole record of members, which holds every member, complete or owed, with the host that owes its restart,
//! and any canary.

use super::complete::{
    DONE, HELD, MOVED, TAKEOVER, apart, gone, kept_shards, membership, owed, read, removal, run,
    take_over,
};
use super::handed::checkpoint_shard_1;
use super::rules::{gate_with, handoff, logged, logged_transfer};
use super::*;
use crate::failover::report::Restart;
use crate::failover::rollout::{Canary, Handover, MAX_KEPT, Member, Members};
use crate::failover::zone_loop::directory::MAX_HOSTS;

pub(super) fn successor(earlier: &Gate, world: &World) -> Gate {
    let mut gate = Gate::new(bounds());
    gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us)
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
    assert_eq!(world.records[&shard(3)].standby, Some(host(1)));
    assert_eq!(retired, [(State::Held, Some(Reason::Stale)); 3]);
    assert_eq!(gate.members(), Some(members));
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

/// A successor reads a canary it took as its predecessor does. A canary verified short of full evidence whose
/// shard stands on its host reaches full evidence on the successor, which then reads the color done. A canary
/// that an `Abandon` ended stays abandoned on the successor. After `world.complete(&first.admitted[0])`, both
/// gates hold the color on the canary.
#[test]
fn a_successor_grades_a_canary_it_took_and_holds_on_an_abandoned_one() {
    let (earlier, mut world, _) = canary_on_basic();
    let mut taken = successor(&earlier, &world);
    world.later(20);
    let installed = tick(&mut taken, &mut world, vec![renewal(A, release(1, NEW), 1)]);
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
        let again = tick(held, &mut world, vec![renewal(A, release(1, NEW), 1)]);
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
    let installed = tick(&mut taken, &mut world, vec![renewal(A, release(1, NEW), 1)]);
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
        taken.rebuild([canary], [], None, world.now_us),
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
    let installed = tick(&mut taken, &mut world, vec![renewal(A, release(1, NEW), 1)]);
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

#[test]
fn a_rebuilt_gate_keeps_its_kept_baseline_through_a_later_rebuild() {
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
    gate.rebuild([older], [], None, world.now_us).unwrap();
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
                saved: record.checkpoint.is_some(),
            }
        })
        .collect();
    let mut gate = gate_with(2, 2);
    assert_eq!(gate.rebuild(log, [], None, world.now_us), Ok(()));
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let command = handoff(&world, 2, 7);
    let full = gate.tick(&world.observation(), vec![command]);
    assert_eq!(full.decisions, [Decision::Refused(Reason::HostCap)]);
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let mut taken = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    let log = gate.unreleased().copied();
    let rebuilt = taken.rebuild(log, [], gate.handover(), world.now_us);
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
    let refused = gate.rebuild([further], [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Length));
    assert_eq!(gate.unreleased().count(), 0);
    let mut fresh = Gate::new(bounds());
    assert_eq!(fresh.rebuild([further], [], None, world.now_us), Ok(()));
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
    assert_eq!(earlier.handover().abandoned(), [action]);
    let mut gate = Gate::new(bounds());
    let handed = earlier.handover();
    let rebuilt = gate.rebuild([action], [], handed, world.now_us);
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
    assert_eq!(gate.handover().abandoned(), [action]);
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
    let waiting = (State::Verifying, Some(Reason::HostCap));
    assert_eq!(read(&installed), waiting, "the wave is renewed");
    let (_, later) = run(&mut gate, &mut world, installed.admitted.clone(), 6);
    let admitted = [admitted_pairs(&installed), later].concat();
    assert_eq!(admitted, [], "shard 5 holds host 1's slot, abandoned");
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
    let lists = |gate: &Gate| (gate.handover().abandoned(), gate.handover().replaced());
    assert_eq!(lists(&earlier), (vec![retry], vec![restart]));
    world.entry(5).exit = None;
    for log in [vec![], vec![restart, retry]] {
        let mut world = world.clone();
        let held = log.len();
        let mut gate = Gate::new(bounds());
        let handed = earlier.handover();
        let rebuilt = gate.rebuild(log, [], handed, world.now_us);
        assert_eq!(rebuilt, Ok(()), "the log holds {held} rows");
        assert_eq!(gate.unreleased().count(), 0);
        world.later(20);
        let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(installed.decisions, [Decision::Accepted]);
        let waiting = (State::Verifying, Some(Reason::HostCap));
        assert_eq!(read(&installed), waiting, "the wave is renewed");
        let (_, later) = run(&mut gate, &mut world, installed.admitted.clone(), 6);
        let admitted = [admitted_pairs(&installed), later].concat();
        assert_eq!(admitted, [], "the log holds {held} rows");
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
    assert_eq!(earlier.handover().replaced(), [parent]);
    let mut gate = successor(&earlier, &world);
    let rebuilt_us = world.now_us;
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|held| held.id).collect();
    assert_eq!(unreleased, [retry.id]);
    assert_eq!(
        gate.handover().replaced(),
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
    let restored = gate.rebuild(rows.clone(), [], None, world.now_us);
    assert_eq!(restored, Ok(()));
    short_of_full(&mut world, &mut gate, &rows[..1]);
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
    let rebuilt = heir.rebuild(log, [], gate.handover(), world.now_us);
    assert_eq!(
        rebuilt,
        Ok(()),
        "the successor takes the record and the log"
    );
}

#[test]
fn a_restored_replaced_restart_spaces_no_copy_of_its_own_retry() {
    let spaced = Bounds::new(1, 1, 10, 10_000, 5_000, 100, 20_000, u64::MAX).unwrap();
    let mut fixture = solo();
    let mut earlier = Gate::new(spaced);
    earlier.rebuild([], [], None, 0).unwrap();
    fixture.later(20_000);
    let parent = tick(&mut earlier, &mut fixture, vec![start(A, release(1, NEW))]).admitted[0];
    fixture.later(1);
    fixture.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut fixture, Vec::new());
    fixture.later(19_998);
    let inside = tick(&mut earlier, &mut fixture, Vec::new());
    assert_eq!(
        (inside.state, inside.reason, inside.admitted.len()),
        (State::Verifying, Some(Reason::Spacing), 0),
        "behind the retry's backoff, the retry waits out the last 1 us of host 1's spacing"
    );
    fixture.later(2);
    let retry = tick(&mut earlier, &mut fixture, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    assert_eq!(earlier.handover().replaced(), [parent]);
    let handed = (earlier.logged(), earlier.handover());
    let logged = (vec![parent, retry], Handover::default());
    for (name, (log, record)) in [("a handover", handed), ("a log of both rows", logged)] {
        let mut world = fixture.clone();
        let mut gate = Gate::new(spaced);
        let rebuilt = gate.rebuild(log, [], record, world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        world.later(1);
        let started = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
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
fn a_gate_hands_on_no_abandoned_action_whose_tenure_a_tick_read_over_and_its_heir_refuses_a_log_that_names_it()
 {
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
    assert_eq!(gate.handover().abandoned(), [action]);
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.handover().abandoned(), [action], "a kept baseline");
    world.omitted.clear();
    take_over(&mut world, 1, 3);
    world.later(1);
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&moved), TAKEOVER);
    assert_eq!(gate.handover().abandoned(), [], "a moved tenure");
    let mut taken = Gate::new(bounds());
    let rebuilt = taken.rebuild([action], [], gate.handover(), world.now_us);
    assert_eq!(
        rebuilt,
        Err(RebuildError::Conflict(action.id)),
        "the record holds no row under the logged identity"
    );
    let rebuilt = taken.rebuild([], [], gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    assert_eq!(taken.unreleased().count(), 0);
    world.later(20);
    let other = tick(&mut taken, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(
        (other.decisions, taken.halt()),
        (
            vec![Decision::Refused(Reason::Halted)],
            Some(Reason::Takeover)
        ),
        "the successor holds the halt its predecessor latched"
    );
}

fn abandoned_rows(world: &mut World, bounds: Bounds, rows: usize) -> Gate {
    let row = |n: usize| Action {
        id: wide(n),
        kind: ActionKind::Restart {
            release: 9,
            digest: NEW,
        },
        ..logged(world, 1, 3)
    };
    let log: Vec<Action> = (0..rows).map(row).collect();
    let mut gate = Gate::new(bounds);
    assert_eq!(gate.rebuild(log.clone(), [], None, world.now_us), Ok(()));
    let abandons = (log.iter().map(|action| Command::Abandon { id: action.id })).collect();
    let ended = tick(&mut gate, world, abandons);
    assert_eq!(ended.decisions, vec![Decision::Accepted; rows]);
    world.retired.push(host(3));
    gate
}

#[test]
fn a_gate_holds_its_abandoned_rows_to_the_bound_of_the_record_it_hands_on() {
    let mut world = World::new();
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut gate = abandoned_rows(&mut world, wide, MAX_HOSTS - 1);
    world.later(1);
    let command = handoff(&world, 4, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    let further = handoff(&world, 1, 8);
    let full = tick(&mut gate, &mut world, vec![further.clone()]);
    assert_eq!(full.decisions, [Decision::Refused(Reason::Receipts)]);
    let abandon = Command::Abandon { id: action.id };
    let ended = tick(&mut gate, &mut world, vec![abandon, further]);
    let receipts = Decision::Refused(Reason::Receipts);
    assert_eq!(ended.decisions, [Decision::Accepted, receipts]);
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.handover().abandoned().len(), MAX_HOSTS);
    let mut heir = Gate::new(bounds());
    let rebuilt = heir.rebuild([], [], gate.handover(), world.now_us);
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
    assert_eq!(earlier.handover().abandoned(), [abandoned]);
    let mut reopened = Gate::succeeding(bounds(), &earlier);
    let log = earlier.unreleased().copied();
    let rebuilt = reopened.rebuild(log, [], earlier.handover(), world.now_us);
    assert_eq!(
        rebuilt,
        Ok(()),
        "the record names a row the kept gate holds, and the gate takes no row of the record"
    );
    assert_eq!(reopened.halt(), Some(Reason::StoreRegression));
    assert_eq!(
        (reopened.handover().abandoned(), reopened.installed()),
        (earlier.handover().abandoned(), earlier.installed()),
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
    let beside = reopened.rebuild([foreign], [], None, world.now_us);
    assert_eq!(
        (
            beside,
            reopened.unreleased().any(|row| row.id == foreign.id)
        ),
        (Ok(()), true),
        "a logged restart of the earlier release is restored beside the wave's rows"
    );
    assert_eq!(
        reopened.handover().abandoned(),
        [abandoned],
        "and the abandoned restart stays abandoned"
    );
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
    assert_eq!(gate.rebuild(log, [], None, world.now_us), Ok(()));
    assert_eq!(gate.unreleased().count(), MAX_HOSTS);
    let mut over = Gate::new(bounds());
    let live = (6..7 + MAX_HOSTS as u32).map(|at| Action {
        id: wide(at as usize),
        ..logged(&world, 1, 1)
    });
    let refused = over.rebuild(live, [], None, world.now_us);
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
        replaced.rebuild(log.clone(), [], None, world.now_us),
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
        reopened.rebuild(long, [], None, world.now_us),
        Ok(()),
        "the log holds a replaced action beside its retry and each row twice, past one row a host"
    );
    let held = |gate: &Gate, id: ExitOperation| gate.unreleased().any(|row| row.id == id);
    assert_eq!(
        (
            reopened.unreleased().count(),
            held(&reopened, last.id),
            held(&reopened, omitted.id),
            reopened.handover().abandoned()
        ),
        (MAX_HOSTS - 1, true, false, vec![omitted]),
        "the row at the log's end stays in flight, and the one row the log leaves out ends abandoned"
    );
    let mut heir = Gate::new(bounds());
    let taken = heir.rebuild(log, [], reopened.handover(), world.now_us);
    assert_eq!(
        (taken, held(&heir, omitted.id), heir.handover().abandoned()),
        (Ok(()), false, vec![omitted]),
        "a successor whose log still holds the ended row restores it abandoned"
    );
    let over = (0..=4 * MAX_HOSTS).map(|_| last);
    let mut refused = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (
            refused.rebuild(over, [], None, world.now_us),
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

#[test]
fn a_successor_counts_a_row_s_progress_bound_from_the_length_its_record_holds_and_holds_the_wave_until_a_start_renews_it()
 {
    let mut world = solo();
    let mut earlier = gate();
    let restart = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(2_000);
    tick(&mut earlier, &mut world, Vec::new());
    world.later(500);
    let mut gate = successor(&earlier, &world);
    let unrenewed = gate.deliverable(restart.id, &world.observation());
    assert_eq!(unrenewed, Err(Reason::Authorization));
    world.later(1);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&waiting), waiting.admitted.len()),
        ((State::Held, Some(Reason::Authorization)), 0),
        "the wave stands and admits nothing"
    );
    let renewed = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(gate.deliverable(restart.id, &world.observation()), Ok(()));
    world.later(7_999);
    let within = tick(&mut gate, &mut world, Vec::new());
    let replaced = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(
        (within.state, gate.halt(), replaced.reason),
        (State::Verifying, None, Some(Reason::ProgressUnverified)),
        "8,000 microseconds behind the rebuild and the 2,000 that the first gate counted, 10,500 behind the \
         first copy: the 500 with no gate are in no length"
    );
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        gate.halt(),
        Some(Reason::ProgressUnverified),
        "a bound counted from the rebuild halts 2,000 microseconds later"
    );
}

#[test]
fn a_successor_counts_a_row_s_window_from_its_rebuild() {
    let mut world = solo();
    let mut earlier = gate();
    let restart = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(50);
    world.complete(&restart);
    let mut gate = successor(&earlier, &world);
    let unverified = |gate: &Gate| gate.unreleased().any(|row| row.id == restart.id);
    world.later(9);
    tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert!(
        unverified(&gate),
        "nine microseconds behind the rebuild, and 59 behind the admission"
    );
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    assert!(!unverified(&gate));
}

#[test]
fn a_successor_counts_a_resume_s_backoff_from_its_rebuild() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let parent = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(150);
    let mut gate = successor(&earlier, &world);
    world.later(99);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&held), held.admitted.len()),
        ((State::Held, Some(Reason::Resumed)), 0),
        "99 microseconds behind the rebuild, and 249 behind the resume"
    );
    world.later(1);
    let retried = tick(&mut gate, &mut world, Vec::new());
    let retries: Vec<u8> = retried.admitted.iter().map(|row| row.retry).collect();
    assert_eq!(retries, [1]);
}

#[test]
fn a_successor_answers_a_handoff_under_a_replaced_restart_s_id_from_the_row_it_took() {
    let mut world = solo();
    world.put(sixth(2, 4));
    let mut earlier = gate();
    let parent = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut earlier, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.entry(1).exit = None;
    world.later(20);
    world.complete(&retry);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(
        earlier.unreleased().count(),
        0,
        "the retry holds basic evidence"
    );
    assert_eq!(earlier.handover().replaced(), [parent]);
    let mut gate = successor(&earlier, &world);
    assert_eq!(
        gate.handover().replaced(),
        [parent],
        "the retry's parent travels with it"
    );
    let sixth = world.records[&shard(6)];
    let under_its_id = Command::Handoff {
        id: parent.id,
        shard: sixth.shard,
        generation: sixth.generation,
        attempts: sixth.attempts,
    };
    world.later(20);
    let renewal = start(A, release(1, NEW));
    let decided = tick(&mut gate, &mut world, vec![renewal, under_its_id]);
    assert_eq!(
        (decided.decisions[1], decided.admitted.len()),
        (Decision::Refused(Reason::Unknown), 0),
        "the id names the replaced restart's row"
    );
    let mut heir = Gate::new(bounds());
    let rebuilt = heir.rebuild(gate.logged(), [], gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
}

#[test]
fn a_copy_of_the_installed_rollback_installs_nothing_on_a_successor_and_leaves_its_halt() {
    let rollback = |until_us: u64| Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us,
        },
        release: release(1, NEW),
    };
    let mut world = solo();
    let mut earlier = gate();
    let held = rollback(1_000_000_000);
    let installed = tick(&mut earlier, &mut world, vec![held.clone()]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(1);
    take_over(&mut world, 2, 4);
    let halted = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    for (name, mut gate) in [
        ("the gate itself", earlier.clone()),
        ("its successor", successor(&earlier, &world)),
    ] {
        let mut world = world.clone();
        world.later(1);
        let copy = tick(&mut gate, &mut world, vec![held.clone()]);
        assert_eq!(
            (copy.decisions, gate.halt()),
            (vec![Decision::Accepted], Some(Reason::Takeover)),
            "{name}: a copy of the installed command"
        );
        world.later(1);
        let renewed = tick(&mut gate, &mut world, vec![rollback(1_000_000_000)]);
        assert_eq!(
            (renewed.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "{name}: the same rollback under a new order installs and ends the halt"
        );
    }
}

#[test]
fn a_successor_delivers_a_row_it_took_beside_a_verified_row_of_its_host() {
    let spaced = Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap();
    let mut world = solo();
    let mut earlier = Gate::new(spaced);
    earlier.rebuild([], [], None, 0).unwrap();
    let canary = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    world.complete(&canary);
    tick(&mut earlier, &mut world, Vec::new());
    world.later(1_000);
    let second = tick(&mut earlier, &mut world, Vec::new()).admitted;
    assert_eq!(admitted_pairs_of(&second), [(1, 5)]);
    let observation = world.observation();
    assert_eq!(earlier.deliverable(second[0].id, &observation), Ok(()));
    let mut gate = Gate::new(spaced);
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(
        gate.deliverable(second[0].id, &world.observation()),
        Ok(()),
        "the verified restart of shard 1, stamped at the same rebuild, spaces no copy of shard 5's"
    );
}

fn admitted_pairs_of(admitted: &[Action]) -> Vec<(u64, u32)> {
    (admitted.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect()
}

const ALARMED: (State, Option<Reason>) = (State::Halted, Some(Reason::StoreRegression));

type Change = fn(&mut World);

fn ended_handoff(window_us: u64, latched: bool) -> (Gate, World, Action) {
    ended_handoff_behind(window_us, latched, None)
}

fn ended_handoff_behind(
    window_us: u64,
    latched: bool,
    ahead: Option<Change>,
) -> (Gate, World, Action) {
    let bounds = || Bounds::new(1, 1, window_us, 10_000, 10_000, 100, 0, u64::MAX).unwrap();
    let mut world = World::new();
    let mut earlier = Gate::new(bounds());
    earlier.rebuild([], [], None, 0).unwrap();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.inputs.store_alarm = true;
    let halted = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.omitted.push(shard(1));
    tick(&mut earlier, &mut world, Vec::new());
    world.omitted.clear();
    if latched {
        world.complete(&action);
        world.records.get_mut(&shard(1)).unwrap().standby = None;
        world.later(1);
        tick(&mut earlier, &mut world, Vec::new());
        assert_eq!(earlier.unreleased().count(), 1, "no standby is enrolled");
    }
    if let Some(ahead) = ahead {
        ahead(&mut world);
        world.later(1);
        tick(&mut earlier, &mut world, Vec::new());
        assert_eq!(earlier.unreleased().count(), 1);
    }
    assert_eq!(kept_shards(&earlier), [1]);
    let mut reopened = Gate::succeeding(bounds(), &earlier);
    let ended = reopened.rebuild([], [], None, world.now_us);
    assert_eq!((ended, reopened.unreleased().count()), (Ok(()), 0));
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([], [], reopened.handover(), world.now_us);
    assert_eq!((rebuilt, gate.unreleased().count()), (Ok(()), 0));
    (gate, world, action)
}

#[test]
fn a_successor_reads_a_handoff_that_a_reopen_ended_complete_inside_the_row_s_window() {
    for window_us in [5_000, 1_021, 10] {
        for cleared in [false, true] {
            let (mut gate, mut world, action) = ended_handoff(window_us, false);
            world.complete(&action);
            if cleared {
                world.records.get_mut(&shard(1)).unwrap().standby = None;
            }
            world.later(1);
            assert_eq!(world.now_us, 1_021);
            let first = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&first), kept_shards(&gate)),
                (ALARMED, Vec::new()),
                "a window of {window_us}, cleared {cleared}: one microsecond behind the rebuild, at a clock \
                 of 1,021, the tick records the handoff's target as the owner"
            );
            world.later(1);
            let resumed = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(
                (resumed.decisions, gate.halt()),
                (vec![Decision::Accepted], None),
                "a window of {window_us}, cleared {cleared}: the completed handoff reads as no takeover"
            );
        }
    }
}

#[test]
fn a_handoff_that_a_reopen_ended_completes_on_the_ended_exit_and_the_role_change_label_of_schema_10()
 {
    use super::ended::{kept, leave, serve, waiting};
    use crate::failover::report::Ended;
    let rows = [
        (
            "host 3's entry carries the end label of a role change",
            Some(Ended::RoleChanged),
            true,
        ),
        ("host 3's entry carries no end label", None, false),
    ];
    for (name, label, completes) in rows {
        let (mut gate, mut world, action) = ended_handoff(10, false);
        for hosted in world.hosts.values_mut() {
            hosted.schema = 10;
        }
        let left = waiting(&world, Some(kept(&action, ExitStatus::Exited, 0)));
        leave(&mut world, left);
        serve(&mut world, action.shard.2, label);
        world.later(1);
        let first = tick(&mut gate, &mut world, Vec::new());
        let marks = match completes {
            true => vec![],
            false => vec![1],
        };
        assert_eq!(
            (read(&first), kept_shards(&gate)),
            (ALARMED, marks),
            "{name}: host 1's report shows no exit in progress and keeps the ended exit of the admitted \
             tenure, and the first fitting tick behind the rebuild reads both"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (
                vec![Decision::Accepted],
                (!completes).then_some(Reason::Takeover)
            ),
            "{name}: the ended exit releases the handoff beside the end label alone"
        );
    }
}

#[test]
fn an_ended_handoff_completes_on_the_readings_its_row_latched_while_it_stood_unverified() {
    for above in [0, 1] {
        let (mut gate, mut world, _) = ended_handoff(10, true);
        world.departed.clear();
        world.records.get_mut(&shard(1)).unwrap().attempts += above;
        world.later(1);
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&first), kept_shards(&gate)),
            (ALARMED, Vec::new()),
            "{above} above host 3's bump: no report shows host 1's exit, and the row holds both readings"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "{above} above host 3's bump"
        );
    }
}

#[test]
fn an_ended_handoff_is_read_on_its_first_fitting_tick_alone() {
    let (mut gate, mut world, action) = ended_handoff(10, false);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    world.later(1);
    let stale = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&stale), kept_shards(&gate)),
        (ALARMED, vec![1]),
        "the first fitting tick holds no fresh report of host 3"
    );
    assert_eq!(
        gate.deliverable(action.id, &world.observation()),
        Err(Reason::Unknown),
        "the row stays ended"
    );
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    world.later(1);
    let fresh = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&fresh), kept_shards(&gate)),
        (ALARMED, vec![1]),
        "the second fitting tick reads host 3's recovery and records no owner"
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], Some(Reason::Takeover)),
        "the `Resume` compares host 3 with the kept owner"
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (again.decisions, gate.halt(), kept_shards(&gate)),
        (vec![Decision::Accepted], None, Vec::new()),
        "one further `Resume` ends that halt"
    );
}

#[test]
fn an_ended_handoff_short_of_one_completion_fact_keeps_its_mark_and_halts_takeover_behind_the_resume()
 {
    let rows: [(&str, bool, Option<Change>, Change); 8] = [
        ("host 1 reports no exit", false, None, |world| {
            world.departed.clear()
        }),
        ("host 3 recovered by a restart", false, None, |world| {
            world.entry(1).recovery.kind = Some(RecoveryKind::Restart)
        }),
        ("host 3 reports load damage", false, None, |world| {
            world.entry(1).retention = damaged()
        }),
        ("host 4 took the shard over", true, None, |world| {
            take_over(world, 1, 4)
        }),
        (
            "the record reads one attempt below host 3's bump",
            true,
            None,
            |world| world.records.get_mut(&shard(1)).unwrap().attempts -= 1,
        ),
        ("host 1 reports a resume in place", true, None, |world| {
            world.departed.last_mut().unwrap().1.exit = exit(operation(7), resumed())
        }),
        (
            "host 1 reported a resume in place ahead of the rebuild, and reports its exit again",
            true,
            Some(|world| world.departed.last_mut().unwrap().1.exit = exit(operation(7), resumed())),
            |world| {
                world.departed.last_mut().unwrap().1.exit = exit(operation(7), ExitStatus::Exited)
            },
        ),
        ("host 1 reports the transfer refused", true, None, |world| {
            let refused = ExitStatus::Restarting(Restart::TransferRefused);
            world.departed.last_mut().unwrap().1.exit = exit(operation(7), refused)
        }),
    ];
    for (name, latched, ahead, short) in rows {
        let (mut gate, mut world, action) = ended_handoff_behind(10, latched, ahead);
        if !latched {
            world.complete(&action);
        }
        short(&mut world);
        world.later(1);
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&first), kept_shards(&gate)),
            (ALARMED, vec![1]),
            "{name}"
        );
        let ended: Vec<ExitOperation> = (gate.handover().abandoned().iter())
            .map(|row| row.id)
            .collect();
        assert_eq!(ended, [action.id], "{name}: the row stays abandoned");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (vec![Decision::Accepted], Some(Reason::Takeover)),
            "{name}"
        );
    }
}

#[test]
pub(super) fn a_successor_by_the_record_is_the_way_past_the_name_bound() {
    let mut world = super::gate::naming(MAX_HOSTS + 1);
    let mut earlier = gate_with(2, 2);
    let past = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (past.decisions, past.reason, past.admitted.len()),
        (vec![Decision::Accepted], Some(Reason::Inventory), 0),
        "one name past the bound"
    );
    world.departed.clear();
    world.later(1);
    let still = tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(
        (still.reason, still.admitted.len()),
        (Some(Reason::Inventory), 0),
        "the names left the reports, and the refusal stands for the gate's life"
    );
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(
        admitted_pairs(&renewed),
        [(1, 1)],
        "the successor took the wave and no name, and its next `Start` admits the first restart"
    );
}

#[test]
fn a_successor_renews_its_lapsed_wave_beside_a_handoff_in_flight() {
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut earlier = gate_with(2, 2);
    let restart = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    let command = handoff(&world, 2, 9);
    let moved = tick(&mut earlier, &mut world, vec![command]);
    assert_eq!(moved.admitted.len(), 1, "{:?}", moved.decisions);
    let observation = world.observation();
    assert_eq!(earlier.deliverable(restart.id, &observation), Ok(()));
    let mut gate = Gate::new(wide);
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
    assert_eq!(
        renewed.decisions,
        [Decision::Accepted],
        "the renewal changes no wave, so the handoff in flight holds it no more than it held the wave"
    );
    assert_eq!(gate.deliverable(restart.id, &world.observation()), Ok(()));
    let foreign = Action {
        kind: ActionKind::Restart {
            release: 2,
            digest: NEW,
        },
        ..logged(&world, 99, 4)
    };
    assert_eq!(earlier.rebuild([foreign], [], None, world.now_us), Ok(()));
    let mut beside = Gate::new(wide);
    let rebuilt = beside.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    let refused = tick(
        &mut beside,
        &mut world,
        vec![renewal(A, release(1, NEW), 2)],
    );
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Busy)],
        "a restart of release 2 in flight holds the renewal as it holds an install"
    );
}

#[test]
fn a_gate_that_took_the_record_of_another_zone_installs_no_wave_of_its_own() {
    let mut world = World::new();
    let mut earlier = gate();
    run_color_a(&mut earlier, &mut world, Vec::new());
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild([], [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(20);
    let other = Zone(ZONE.0 + 1);
    let mut observation = world.observation();
    observation.zone = other;
    let authorization = Authorization {
        wave: Wave {
            zone: other,
            color: B,
        },
        target: NEW,
        until_us: 2_000_000_000,
    };
    let release = release(1, NEW);
    let command = Command::Start {
        order: mint(),
        authorization,
        release,
    };
    let outcome = gate.tick(&observation, vec![command]);
    let commanded = read(&outcome);
    assert_eq!(
        (outcome.decisions, outcome.admitted.len()),
        (vec![Decision::Refused(Reason::Authorization)], 0),
        "the record's color A read done in its own zone, and it stands for no color of this one"
    );
    let idle = gate.tick(&observation, Vec::new());
    let held = (State::Held, Some(Reason::Authorization));
    assert_eq!(
        (commanded, read(&idle)),
        (held, held),
        "the gate publishes no `Done` for a wave of another zone, with a command and with none"
    );
}

#[test]
fn a_gate_whose_held_wave_names_another_zone_than_its_view_delivers_no_handoff_of_the_record_it_took()
 {
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut earlier = gate_with(2, 2);
    run_color_a(&mut earlier, &mut world, Vec::new());
    world.later(20);
    let command = handoff(&world, 1, 9);
    let moved = tick(&mut earlier, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    let row = moved.admitted[0];
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(wide);
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(20);
    let second = handoff(&world, 4, 11);
    let mut observation = world.observation();
    let own = gate.tick(&observation, Vec::new());
    assert_ne!(read(&own), (State::Held, Some(Reason::Authorization)));
    assert_eq!(gate.deliverable(row.id, &observation), Ok(()));
    let mut admitting = gate.clone();
    let admitted = admitting.tick(&observation, vec![second.clone()]);
    assert_eq!(
        admitted_pairs(&admitted),
        [(4, 4)],
        "the zone of the held wave"
    );
    observation.zone = Zone(ZONE.0 + 1);
    let other = gate.tick(&observation, vec![second]);
    assert_eq!(read(&other), (State::Held, Some(Reason::Authorization)));
    assert_eq!(
        (other.decisions, other.admitted),
        (vec![Decision::Refused(Reason::Authorization)], vec![]),
        "a handoff sent under the hold is admitted no more than a held one is delivered"
    );
    assert_eq!(
        gate.deliverable(row.id, &observation),
        Err(Reason::Authorization),
        "the handoff's copy waits while the tick reads the hold"
    );
}

#[test]
fn a_gate_s_first_rebuild_spaces_each_host_s_next_admission_and_no_row_it_took() {
    let spaced = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap();
    let mut world = World::new();
    let mut earlier = Gate::new(spaced);
    earlier.rebuild([], [], None, 0).unwrap();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    world.later(21);
    world.complete(&action);
    tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(earlier.unreleased().count(), 0, "the handoff verified");
    let (mut by_record, mut by_log) = (Gate::new(spaced), Gate::new(spaced));
    let taken = by_record.rebuild([], [], earlier.handover(), world.now_us);
    let alone = by_log.rebuild([], [], None, world.now_us);
    assert_eq!((taken, alone), (Ok(()), Ok(())));
    let next = handoff(&world, 5, 8);
    let spacing = [Decision::Refused(Reason::Spacing)];
    for (name, gate, wait_us) in [
        (
            "the gate that verified the handoff of host 1",
            &mut earlier,
            978,
        ),
        ("its successor", &mut by_record, 999),
        ("a gate rebuilt from an empty log", &mut by_log, 999),
    ] {
        let mut world = world.clone();
        world.later(wait_us);
        let early = tick(gate, &mut world, vec![next.clone()]);
        assert_eq!(early.decisions, spacing, "{name}, {wait_us} us on");
        world.later(1);
        let spaced_out = tick(gate, &mut world, vec![next.clone()]);
        assert_eq!(
            spaced_out.admitted.len(),
            1,
            "{name}: {:?}",
            spaced_out.decisions
        );
    }
}

#[test]
fn a_row_that_a_later_rebuild_restores_waits_out_the_spacing_of_a_live_admission_at_its_clock_reading()
 {
    let spaced = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap();
    for apart_us in [0, 1] {
        let mut world = World::new();
        let mut gate = Gate::new(spaced);
        gate.rebuild([], [], None, 0).unwrap();
        let command = handoff(&world, 1, 7);
        let live = tick(&mut gate, &mut world, vec![command]).admitted[0];
        resumed_in_place(&mut world, &live, live.id);
        let abandon = Command::Abandon { id: live.id };
        let ended = gate.tick(&world.observation(), vec![abandon]);
        assert_eq!(ended.decisions, [Decision::Accepted]);
        assert_eq!(ended.abandoned, []);
        world.now_us += apart_us;
        let restored = logged_transfer(&world, 9, 5);
        assert_eq!(gate.rebuild([restored], [], None, world.now_us), Ok(()));
        assert_eq!(
            gate.deliverable(restored.id, &world.observation()),
            Err(Reason::Spacing),
            "the rebuild comes {apart_us} us behind the live admission on host 1"
        );
    }
}

#[test]
fn a_row_that_a_second_rebuild_restores_waits_out_the_spacing_of_a_row_of_the_first_at_its_clock_reading()
 {
    let spaced = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap();
    for (apart_us, owing) in [(0, true), (1, true), (0, false), (1, false)] {
        let mut world = World::new();
        let first_us = world.now_us;
        let mut gate = Gate::new(spaced);
        let first = logged_transfer(&world, 7, 1);
        assert_eq!(gate.rebuild([first], [], None, first_us), Ok(()));
        world.now_us += apart_us;
        let second = logged_transfer(&world, 9, 5);
        assert_eq!(gate.rebuild([second], [], None, world.now_us), Ok(()));
        let (ended, read, from_us) = match owing {
            true => (first, second, first_us),
            false => (second, first, first_us + apart_us),
        };
        resumed_in_place(&mut world, &ended, ended.id);
        let abandon = Command::Abandon { id: ended.id };
        let decided = gate.tick(&world.observation(), vec![abandon]);
        assert_eq!(decided.decisions, [Decision::Accepted]);
        assert_eq!(decided.abandoned, []);
        for (behind_us, expected) in [
            (apart_us + 1, Err(Reason::Spacing)),
            (999, Err(Reason::Spacing)),
            (1_000, Ok(())),
        ] {
            world.now_us = from_us + behind_us;
            assert_eq!(
                gate.deliverable(read.id, &world.observation()),
                expected,
                "{behind_us} us behind the other row, the second rebuild {apart_us} us behind the first, \
                 the owing row read {owing}"
            );
        }
    }
}

#[test]
fn a_successor_withholds_a_restored_row_that_the_earlier_gate_withheld_inside_its_host_s_spacing() {
    let spaced = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap();
    for verified in [false, true] {
        let mut world = World::new();
        let mut earlier = Gate::new(spaced);
        earlier.rebuild([], [], None, 0).unwrap();
        let command = handoff(&world, 1, 7);
        let live = tick(&mut earlier, &mut world, vec![command]).admitted[0];
        if verified {
            world.later(21);
            world.complete(&live);
            tick(&mut earlier, &mut world, Vec::new());
        } else {
            resumed_in_place(&mut world, &live, live.id);
            let abandon = Command::Abandon { id: live.id };
            let ended = earlier.tick(&world.observation(), vec![abandon]);
            assert_eq!(ended.decisions, [Decision::Accepted]);
        }
        assert_eq!(earlier.unreleased().count(), 0, "verified {verified}");
        let restored = logged_transfer(&world, 9, 5);
        assert_eq!(earlier.rebuild([restored], [], None, world.now_us), Ok(()));
        let withheld = earlier.deliverable(restored.id, &world.observation());
        assert_eq!(withheld, Err(Reason::Spacing), "verified {verified}");
        let taken_us = world.now_us;
        let mut successor = Gate::new(spaced);
        let taken = successor.rebuild(earlier.logged(), [], earlier.handover(), taken_us);
        assert_eq!(taken, Ok(()));
        for (behind_us, expected) in [
            (0, Err(Reason::Spacing)),
            (999, Err(Reason::Spacing)),
            (1_000, Ok(())),
        ] {
            world.now_us = taken_us + behind_us;
            assert_eq!(
                successor.deliverable(restored.id, &world.observation()),
                expected,
                "verified {verified}: {behind_us} us behind the successor's rebuild"
            );
        }
    }
}

fn two_ticks(record: Handover, log: &[Action], row: &Action, now_us: u64) -> (Gate, Gate) {
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(wide);
    let untouched = format!("{gate:?}");
    let refused = gate.rebuild(log.to_vec(), [], record.clone(), now_us);
    assert_eq!(refused, Err(RebuildError::Conflict(row.id)));
    assert_eq!(format!("{gate:?}"), untouched, "a refused rebuild");
    let (mut by_record, mut by_log) = (Gate::new(wide), Gate::new(wide));
    assert_eq!(by_record.rebuild([], [], record, now_us), Ok(()));
    assert_eq!(by_log.rebuild(log.to_vec(), [], None, now_us), Ok(()));
    (by_record, by_log)
}

/// `record` is the handover at the canary's admission. `log` is the action log one tick later, after the canary
/// verified: it holds the wave's next restart, or a handoff of the canary's shard at its later tenure.
#[test]
fn a_log_one_tick_ahead_of_its_record_refuses_the_rebuild_and_each_alone_is_taken() {
    for handed_off in [false, true] {
        let mut world = World::new();
        if handed_off {
            world.records.remove(&shard(5));
        }
        let mut earlier = gate_with(2, 2);
        let canary = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        let record = earlier.handover();
        world.later(20);
        world.complete(&canary);
        let commands = match handed_off {
            true => vec![handoff(&world, 1, 9)],
            false => Vec::new(),
        };
        let next = tick(&mut earlier, &mut world, commands).admitted;
        let expected = if handed_off { 1 } else { 5 };
        assert_eq!(next[0].shard.0, shard(expected), "the canary verified");
        let log = earlier.logged();
        let (mut by_record, by_log) = two_ticks(record, &log, &next[0], world.now_us);
        let held =
            |gate: &Gate| -> Vec<ExitOperation> { gate.unreleased().map(|row| row.id).collect() };
        assert_eq!(
            (
                held(&by_record),
                held(&by_log)[0],
                by_log.installed().is_some()
            ),
            (vec![canary.id], next[0].id, false),
            "handed off {handed_off}: the record holds its row, and the log its own with no wave"
        );
        world.later(20);
        let renewal = renewal(A, release(1, NEW), 1);
        let renewed = tick(&mut by_record, &mut world, vec![renewal]);
        assert_eq!(
            (renewed.decisions, by_record.handover().abandoned()),
            (vec![Decision::Accepted], Vec::new()),
            "handed off {handed_off}: the canary's evidence stands in the reports"
        );
        assert!(!held(&by_record).contains(&canary.id));
        if !handed_off {
            let named: Vec<ExitOperation> = renewed.admitted.iter().map(|row| row.id).collect();
            assert_eq!(
                named,
                [next[0].id],
                "the wave names host 1's next restart under the identity the log held"
            );
        }
    }
}

/// `log` is the action log at a handoff's admission, and the record is the handover after the handoff verified.
/// The earlier `log` retains the handoff row; the later handover contains no unreleased rows.
#[test]
fn a_log_one_tick_behind_its_record_refuses_the_rebuild_and_each_alone_is_taken() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    let log = earlier.logged();
    world.later(20);
    world.complete(&action);
    tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(earlier.unreleased().count(), 0, "the handoff verified");
    let (by_record, mut by_log) = two_ticks(earlier.handover(), &log, &action, world.now_us);
    assert_eq!(by_record.unreleased().count(), 0);
    assert_eq!(by_log.unreleased().count(), 1);
    world.later(20);
    tick(&mut by_log, &mut world, Vec::new());
    assert_eq!(
        (by_log.unreleased().count(), by_log.halt()),
        (0, None),
        "the log alone restores the handoff, and the reports verify it again"
    );
}

#[test]
fn a_successor_takes_no_receipt_of_a_verified_handoff() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command.clone()]).admitted[0];
    world.later(20);
    world.complete(&action);
    world.later(20);
    let held = tick(&mut earlier, &mut world, vec![command.clone()]);
    assert_eq!(
        (held.decisions, earlier.unreleased().count()),
        (vec![Decision::Admitted(action)], 0),
        "the gate that verified the handoff answers a copy from its receipt"
    );
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let copy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        copy.decisions,
        [Decision::Refused(Reason::Moved)],
        "the receipt stays with the gate that verified the handoff, and the record names a later tenure"
    );
}

#[test]
fn a_successor_takes_no_row_and_no_sent_mark_of_a_handoff_that_verified_through_its_retry() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let parent = tick(&mut earlier, &mut world, vec![command.clone()]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut earlier, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut earlier, &mut world, Vec::new()).admitted[0];
    let moved = ActionKind::Transfer { target: host(3) };
    assert_eq!((retry.retry, retry.kind), (1, moved));
    world.entry(1).exit = None;
    world.later(20);
    world.complete(&retry);
    tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(earlier.unreleased().count(), 0, "the retry verified");
    assert_eq!(earlier.handover().replaced(), [parent]);
    let mut gate = successor(&earlier, &world);
    assert_eq!(
        gate.handover().replaced(),
        [],
        "the replaced handoff leaves with its verified retry"
    );
    world.later(20);
    let under_its_id = handoff(&world, 2, 7);
    let decided = gate.tick(&world.observation(), vec![command, under_its_id]);
    assert_eq!(
        (decided.decisions[0], admitted_pairs(&decided)),
        (Decision::Refused(Reason::Moved), vec![(2, 2)]),
        "the successor decides each handoff under the replaced handoff's id as new"
    );
    take_over(&mut world, 2, 4);
    world.later(1);
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&taken),
        TAKEOVER,
        "the unsent handoff of shard 2 explains no owner: the replaced handoff's sent mark left with its row"
    );
}

#[test]
fn a_record_in_flight_is_taken_only_under_bounds_it_fits() {
    let mut world = World::new();
    let mut earlier = gate_with(2, 2);
    let restart = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    let log = || earlier.unreleased().copied();
    let mut gate = Gate::new(bounds());
    let refused = gate.rebuild(log(), [], earlier.handover(), world.now_us);
    assert_eq!(
        (refused, gate.seeded()),
        (Err(RebuildError::Unfit(Reason::HostCap)), false),
        "a restart in flight under a host cap of two, taken under a cap of one"
    );
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut fitting = Gate::new(wide);
    let taken = fitting.rebuild(log(), [], earlier.handover(), world.now_us);
    let held = fitting.unreleased().map(|action| action.id);
    assert_eq!((taken, held.collect()), (Ok(()), vec![restart.id]));
    let idle = gate_with(2, 2);
    let record = idle.handover();
    let mut flying = idle.clone();
    world.records.remove(&shard(5));
    let commands = vec![handoff(&world, 1, 7), handoff(&world, 2, 8)];
    let flight = tick(&mut flying, &mut world, commands).admitted;
    assert_eq!(flight.len(), 2, "two handoffs of disjoint hosts");
    let mut tighter = Gate::new(bounds());
    let ahead = tighter.rebuild(flight.clone(), [], record.clone(), world.now_us);
    assert_eq!(
        ahead,
        Err(RebuildError::Conflict(flight[0].id)),
        "the log brings no flight of its own, so the record is the whole state that the bounds are held to"
    );
    let settled = tighter.rebuild([], [], record, world.now_us);
    assert_eq!(
        settled,
        Ok(()),
        "a record with no halt, no unreleased action and no color in flight fits tighter bounds"
    );
}

#[test]
fn a_copy_of_the_held_start_renews_no_lapsed_wave_on_a_successor_and_the_start_under_a_new_order_does()
 {
    let start = |until_us: u64| Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us,
        },
        release: release(1, NEW),
    };
    let mut world = solo();
    let mut earlier = gate();
    let held = start(u64::MAX);
    let restart = tick(&mut earlier, &mut world, vec![held.clone()]).admitted[0];
    let mut gate = successor(&earlier, &world);
    world.later(1);
    let copy = tick(&mut gate, &mut world, vec![held]);
    assert_eq!(
        (
            read(&copy),
            copy.decisions,
            gate.deliverable(restart.id, &world.observation())
        ),
        (
            (State::Held, Some(Reason::Authorization)),
            vec![Decision::Accepted],
            Err(Reason::Authorization)
        ),
        "the copy reads its first answer, and the wave that lapsed at the rebuild stays lapsed"
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![start(u64::MAX)]);
    assert_eq!(
        (
            read(&again),
            again.decisions,
            gate.deliverable(restart.id, &world.observation())
        ),
        (
            (State::Verifying, Some(Reason::Canary)),
            vec![Decision::Accepted],
            Ok(())
        ),
        "the successor's clock is its own, and the fixtures' one expiry is still ahead of it"
    );
}

#[test]
fn a_new_gate_that_takes_the_record_of_a_reopen_s_rebuild_wait_ends_each_row_its_log_leaves_out() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut earlier, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut earlier, &mut world, Vec::new());
    assert_eq!(earlier.halt(), Some(Reason::StoreRegression));
    let reopened = Gate::succeeding(bounds(), &earlier);
    assert!(!reopened.rebuilt());
    for (log, unreleased, abandoned) in [(vec![action], 1, vec![]), (vec![], 0, vec![action])] {
        let mut gate = Gate::new(bounds());
        let rebuilt = gate.rebuild(log, [], reopened.handover(), world.now_us);
        assert_eq!(
            (
                rebuilt,
                gate.unreleased().count(),
                gate.handover().abandoned(),
                gate.halt()
            ),
            (Ok(()), unreleased, abandoned, Some(Reason::StoreRegression)),
            "the record carries the rule of the reopen's first rebuild"
        );
    }
}

fn logged_color_a(gate: &mut Gate, world: &mut World) -> Vec<Action> {
    world.later(20);
    let first = tick(gate, world, vec![start(A, release(1, NEW))]);
    let mut log = first.admitted.clone();
    let mut pending = first.admitted;
    for _ in 0..12 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(gate, world, Vec::new());
        log.extend(&outcome.admitted);
        pending.extend(outcome.admitted.iter().copied());
        if read(&outcome) == DONE {
            return log;
        }
    }
    panic!("color A reads no `Done` in 12 ticks");
}

#[test]
fn a_log_that_lets_a_restart_go_at_a_later_admission_of_its_shard_rebuilds_alone_behind_a_transfer_in_flight()
 {
    let mut world = solo();
    let mut earlier = gate();
    let restarts = logged_color_a(&mut earlier, &mut world);
    assert_eq!(super::rules::pairs(&restarts), [(1, 1), (1, 5)]);
    world.later(20);
    let command = handoff(&world, 1, 9);
    let moved = tick(&mut earlier, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    let transfer = moved.admitted[0];
    let kept: Vec<Action> = restarts.iter().copied().chain([transfer]).collect();
    let ruled: Vec<Action> = (kept.iter().copied())
        .filter(|row| row.id == transfer.id || row.shard.0 != transfer.shard.0)
        .collect();
    assert_eq!(super::rules::pairs(&ruled), [(1, 5), (1, 1)]);
    world.later(20);
    let mut alone = Gate::new(bounds());
    assert_eq!(
        alone.rebuild(kept, [], None, world.now_us),
        Err(RebuildError::Predecessor(shard(1))),
        "a log that keeps shard 1's verified restart beside the handoff of that shard names the shard under \
         the tenure ahead of the restart and under the one behind it"
    );
    let mut alone = Gate::new(bounds());
    assert_eq!(alone.rebuild(ruled, [], None, world.now_us), Ok(()));
    let unreleased: Vec<ExitOperation> = alone.unreleased().map(|action| action.id).collect();
    assert_eq!(
        unreleased,
        [restarts[1].id, transfer.id],
        "the log by the rule holds one tenure a shard: shard 5's restart and the handoff in flight"
    );
}

#[test]
fn a_successor_takes_a_logged_restart_whose_shard_a_released_handoff_moved_as_its_record_holds_it()
{
    let mut world = solo();
    let mut earlier = gate();
    let log = logged_color_a(&mut earlier, &mut world);
    assert_eq!(super::rules::pairs(&log), [(1, 1), (1, 5)]);
    world.later(20);
    let command = handoff(&world, 1, 9);
    let moved = tick(&mut earlier, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(1));
    run(&mut earlier, &mut world, Vec::new(), 3);
    let record = &world.records[&shard(1)];
    assert_eq!(
        (record.owner, earlier.unreleased().count(), earlier.halt()),
        (host(3), 0, None),
        "shard 1's restart left the controller's log at the handoff's admission and the handoff at its \
         release; shard 5's restart stays in it"
    );
    let log: Vec<Action> = (log.into_iter())
        .filter(|row| row.shard.0 != shard(1))
        .collect();
    assert_eq!(super::rules::pairs(&log), [(1, 5)]);
    world.later(60);
    let mut gate = Gate::new(bounds());
    let rebuilt = gate.rebuild(log, [], earlier.handover(), world.now_us);
    assert_eq!(
        (rebuilt, gate.unreleased().count()),
        (Ok(()), 0),
        "the logged restart repeats a row that the record holds verified, and shard 1's restart stands as \
         the record holds it; a rebuild that adds a logged row beside the held one restores it unverified"
    );
    for at in 1..=3 {
        world.later(20);
        let commands = match at {
            1 => vec![renewal(A, release(1, NEW), 1)],
            _ => Vec::new(),
        };
        let outcome = tick(&mut gate, &mut world, commands);
        assert_eq!(
            (read(&outcome), admitted_pairs(&outcome), gate.halt()),
            (DONE, Vec::new(), None),
            "tick {at}: host 3 owns shard 1 by the released handoff, so the successor compares the owner its \
             record holds, latches no takeover from the restart's tenure and restarts neither shard again"
        );
    }
}

#[test]
fn an_ended_handoff_whose_target_shows_no_present_service_completes_nothing_and_ends_its_wait() {
    use crate::failover::report::Phase;
    let park: Change = |world| world.entry(1).phase = Some(Phase::Parked);
    let stale: Change = |world| world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let rows: [(&str, usize, &[Change]); 5] = [
        (
            "host 3's report is stale on the first fitting tick",
            1,
            &[stale],
        ),
        (
            "host 3 reads parked, and then its report is stale",
            2,
            &[park, stale],
        ),
        (
            "host 3 reads parked beside a resume in place of host 1, and then serves",
            1,
            &[
                |world| {
                    world.entry(1).phase = Some(Phase::Parked);
                    world.departed.last_mut().unwrap().1.exit = exit(operation(7), resumed())
                },
                |world| {
                    world.entry(1).phase = None;
                    world.departed.last_mut().unwrap().1.exit =
                        exit(operation(7), ExitStatus::Exited)
                },
            ],
        ),
        (
            "host 3 reads parked, then parked beside a resume in place of host 1, and then serves",
            2,
            &[
                park,
                |world| world.departed.last_mut().unwrap().1.exit = exit(operation(7), resumed()),
                |world| {
                    world.entry(1).phase = None;
                    world.departed.last_mut().unwrap().1.exit =
                        exit(operation(7), ExitStatus::Exited)
                },
            ],
        ),
        (
            "host 3 reads parked, and then host 4 owns the shard while host 3 still reports its parked entry",
            2,
            &[park, |world| {
                let parked = world.entries[&shard(1)];
                world.departed.push((host(3), parked));
                take_over(world, 1, 4);
                let owned = serving_entry(&world.records[&shard(1)]);
                world.entries.insert(shard(1), owned);
            }],
        ),
    ];
    for (name, reads, ticks) in rows {
        let (mut gate, mut world, action) = ended_handoff(10, true);
        let stands = |gate: &Gate| {
            let abandoned = gate.handover().abandoned();
            abandoned.iter().any(|row| row.id == action.id)
        };
        for (at, change) in ticks.iter().enumerate() {
            change(&mut world);
            world.later(1);
            let outcome = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(read(&outcome), ALARMED, "{name}");
            assert_eq!(
                (stands(&gate), kept_shards(&gate)),
                (at < reads, vec![1]),
                "{name}, tick {}: the row stands abandoned through the {reads} ticks that read it for a \
                 completion and leaves on the tick behind them, and the mark stands",
                at + 1
            );
            if at + 1 < reads {
                let owner = gate.kept().find(|kept| kept.shard == shard(1));
                assert_eq!(
                    owner.map(|kept| kept.owner),
                    Some(host(3)),
                    "{name}, tick {}: the tick on which the handoff waits records its target as the owner",
                    at + 1
                );
            }
        }
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt(), stands(&gate)),
            (vec![Decision::Accepted], Some(Reason::Takeover), false),
            "{name}: the `Resume` leaves the takeover latched, and the row has left"
        );
    }
}

#[test]
fn an_unsent_handoff_that_a_rebuild_ended_waits_for_no_parked_target() {
    use crate::failover::report::Phase;
    let bounds = || Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut world = World::new();
    let mut earlier = Gate::new(bounds());
    earlier.rebuild([], [], None, 0).unwrap();
    let command = handoff(&world, 1, 7);
    let action = earlier.tick(&world.observation(), vec![command]).admitted[0];
    world.later(20);
    world.inputs.store_alarm = true;
    let halted = earlier.tick(&world.observation(), Vec::new());
    assert_eq!((halted.state, halted.reason), ALARMED);
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(bounds(), &earlier);
    let ended = gate.rebuild([], [], None, world.now_us);
    assert_eq!((ended, gate.unreleased().count()), (Ok(()), 0));
    world.complete(&action);
    world.departed.clear();
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.entry(1).phase = Some(Phase::Parked);
    world.later(1);
    let parked = gate.tick(&world.observation(), Vec::new());
    assert_eq!((parked.state, parked.reason), ALARMED);
    world.entry(1).phase = None;
    world.later(1);
    let served = gate.tick(&world.observation(), Vec::new());
    assert_eq!((served.state, served.reason), ALARMED);
    world.later(1);
    let resumed = gate.tick(&world.observation(), vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], Some(Reason::Takeover)),
        "no copy of the handoff left the gate, so host 3's ownership is a takeover from the first fitting \
         tick, parked or serving"
    );
}
