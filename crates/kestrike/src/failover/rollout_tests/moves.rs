//! Cases for [`Command::HostMove`] and [`Command::HostMoved`] in the rebuild wait.

use super::host_move::ownerless;
use super::rules::{gate_with, handoff};
use super::*;

fn id(byte: u8) -> MoveId {
    MoveId::new([byte; 16])
}

fn host_move(number: u64, byte: u8) -> Command {
    Command::HostMove {
        host: host(number),
        id: id(byte),
    }
}

fn host_moved(number: u64, byte: u8) -> Command {
    Command::HostMoved {
        host: host(number),
        id: id(byte),
    }
}

fn listed(gate: &Gate) -> Vec<(u64, Option<u64>, bool, Option<Reason>)> {
    (gate.host_moves())
        .map(|held| (held.host.get(), held.read_us, held.current, held.refusal))
        .collect()
}

/// After a refused rebuild, the gate retains the move's identity for retries and completion.
#[test]
fn a_gate_in_its_rebuild_wait_hides_a_move_s_time_refuses_each_new_move_and_ends_the_move_it_holds()
{
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let recorded = tick(&mut gate, &mut world, vec![host_move(4, 4)]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    assert_eq!(listed(&gate), [(4, Some(1_000), true, None)]);
    let twice = [(host(3), id(1)), (host(3), id(2))];
    let refused = gate.rebuild([], twice, [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Move(host(3))));
    assert_eq!(listed(&gate), [(4, None, false, None)]);
    world.later(1);
    let rebuilding = Decision::Refused(Reason::Rebuilding);
    let commands = vec![
        host_move(4, 4),
        host_move(4, 9),
        host_moved(4, 9),
        host_move(2, 2),
        handoff(&world, 5, 7),
    ];
    let waiting = tick(&mut gate, &mut world, commands);
    let held = (State::Held, Some(Reason::Rebuilding));
    assert_eq!((waiting.state, waiting.reason), held);
    assert_eq!(
        waiting.decisions,
        [
            Decision::Accepted,
            Decision::Refused(Reason::HostMove),
            Decision::Refused(Reason::Unknown),
            rebuilding,
            rebuilding,
        ]
    );
    assert_eq!(listed(&gate), [(4, None, false, None)]);
    world.later(1);
    let commands = vec![host_moved(4, 4), host_moved(4, 4), host_move(4, 4)];
    let ended = tick(&mut gate, &mut world, commands);
    assert_eq!((ended.state, ended.reason), held);
    assert_eq!(
        ended.decisions,
        [
            Decision::Accepted,
            Decision::Accepted,
            Decision::Refused(Reason::Unknown),
        ]
    );
    assert_eq!(listed(&gate), []);
}

/// The `refusal` of a current move is the reason a first `HostMove` of its host would read on that tick.
#[test]
fn the_list_shows_a_warm_up_a_standing_halt_input_a_full_flight_and_a_latched_halt_as_a_move_s_refusal()
 {
    type Spoil = fn(&mut World);
    let held: Spoil = |world| {
        let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
        world.states.insert(shard(2), state);
    };
    let exiting: Spoil = |world| world.entry(3).exit = exit(operation(9), ExitStatus::Draining);
    let rows: [(&str, u32, Spoil, Reason); 3] = [
        (
            "warm-up",
            2,
            |world| world.inputs.warming = true,
            Reason::Rebuilding,
        ),
        ("a held replacement", 2, held, Reason::ReplacementHeld),
        (
            "host 3 exits under a cap of one host",
            1,
            exiting,
            Reason::HostCap,
        ),
    ];
    for (name, hosts, spoil, reason) in rows {
        let mut world = ownerless();
        let mut gate = gate_with(hosts, 2);
        let recorded = tick(&mut gate, &mut world, vec![host_move(4, 4)]);
        assert_eq!(recorded.decisions, [Decision::Accepted], "{name}");
        world.later(1);
        spoil(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            listed(&gate),
            [(4, Some(1_001), true, Some(reason))],
            "{name}"
        );
        let mut other = gate_with(hosts, 2);
        let first = tick(&mut other, &mut world, vec![host_move(4, 4)]);
        assert_eq!(first.decisions, [Decision::Refused(reason)], "{name}");
    }
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let commands = vec![host_move(4, 4), handoff(&world, 3, 7)];
    let admitted = tick(&mut gate, &mut world, commands);
    assert!(matches!(
        admitted.decisions[..],
        [Decision::Accepted, Decision::Admitted(_)]
    ));
    assert_eq!(listed(&gate), [(4, Some(1_000), true, None)]);
    world.later(10_001);
    let halted = tick(&mut gate, &mut world, Vec::new());
    let halt = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!((halted.state, halted.reason), halt);
    assert_eq!(
        listed(&gate),
        [(4, Some(11_001), true, Some(Reason::Halted))]
    );
    world.later(1);
    let ended = tick(&mut gate, &mut world, vec![host_moved(4, 4)]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    assert_eq!((ended.state, ended.reason), halt);
    assert_eq!(listed(&gate), []);
}

/// `Resume` clears the carried halt. If the gate is engaged and the cause persists, the same tick reinstates the
/// halt.
#[test]
fn a_resume_on_the_gate_of_a_reopen_clears_the_carried_halt_and_only_an_engaged_gate_halts_again() {
    type Spoil = fn(&mut World);
    let causes: [(Spoil, Reason); 2] = [
        (
            |world| world.inputs.store_alarm = true,
            Reason::StoreRegression,
        ),
        (|world| world.later(10_000), Reason::ProgressUnverified),
    ];
    for (spoil, reason) in causes {
        let halt = (State::Halted, Some(reason));
        let idle = (State::Idle, Some(Reason::NoWave));
        let mut world = World::new();
        let mut earlier = gate();
        let started = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&started), [(1, 1)], "{reason:?}");
        let row = started.admitted[0];
        world.later(1);
        spoil(&mut world);
        let halted = tick(&mut earlier, &mut world, Vec::new());
        assert_eq!((halted.state, halted.reason), halt);

        let mut bare = Gate::succeeding(bounds(), &earlier);
        assert_eq!(bare.rebuild([], [], [], None, world.now_us), Ok(()));
        world.later(1);
        let carried = tick(&mut bare, &mut world, Vec::new());
        assert_eq!((carried.state, carried.reason), halt);
        world.later(1);
        let resumed = tick(&mut bare, &mut world, vec![Command::Resume]);
        assert_eq!(resumed.decisions, [Decision::Accepted], "{reason:?}");
        assert_eq!((resumed.state, resumed.reason), idle, "{reason:?}");
        assert_eq!(bare.halt(), None, "{reason:?}");

        let mut engaged = Gate::succeeding(bounds(), &earlier);
        assert_eq!(engaged.rebuild([row], [], [], None, world.now_us), Ok(()));
        world.later(1);
        let again = tick(&mut engaged, &mut world, vec![Command::Resume]);
        assert_eq!(again.decisions, [Decision::Accepted], "{reason:?}");
        assert_eq!((again.state, again.reason), halt, "{reason:?}");
        assert_eq!(engaged.halt(), Some(reason), "{reason:?}");

        world.later(1);
        let installed = tick(&mut bare, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{reason:?}");
        let caught = reason == Reason::StoreRegression;
        assert_eq!(installed.state == State::Halted, caught, "{reason:?}");
        assert_eq!(installed.admitted.is_empty(), caught, "{reason:?}");
    }
}

/// Host 1 owns both shards of its color (1 and 5). Each restart takes 6,000 µs, so the two serial restarts
/// together exceed the 10,000 µs progress bound.
#[test]
fn a_host_move_reads_host_cap_for_longer_than_the_progress_bound_while_one_host_restarts_two_shards()
 {
    let mut world = World::new();
    world.records.remove(&shard(2));
    let mut gate = gate();
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&started), [(1, 1)]);
    let mut pending = started
        .admitted
        .first()
        .map(|action| (*action, world.now_us));
    let mut admitted = vec![(1, 1)];
    let mut refused = Vec::new();
    let mut accepted_us = None;
    for _ in 0..60 {
        world.later(500);
        if let Some((action, _)) = pending.filter(|&(_, at)| world.now_us >= at + 6_000) {
            world.complete(&action);
            pending = None;
        }
        let outcome = tick(&mut gate, &mut world, vec![host_move(2, 2)]);
        assert_ne!(outcome.state, State::Halted);
        if let Some(action) = outcome.admitted.first() {
            pending = Some((*action, world.now_us));
        }
        admitted.extend(admitted_pairs(&outcome));
        match outcome.decisions[..] {
            [Decision::Refused(reason)] => refused.push((world.now_us, reason)),
            _ => {
                assert_eq!(outcome.decisions, [Decision::Accepted]);
                accepted_us = Some(world.now_us);
                break;
            }
        }
    }
    assert_eq!(admitted, [(1, 1), (1, 5)]);
    assert!(refused.iter().all(|&(_, reason)| reason == Reason::HostCap));
    let first_us = refused[0].0;
    assert_eq!((first_us, accepted_us), (1_500, Some(13_000)));
}

/// The gate checks even a shardless host's fresh build report against release 1 after the color B wave reaches
/// `Done`.
#[test]
fn a_first_host_move_reads_each_fresh_host_s_build_against_the_installed_release_and_no_stale_report()
 {
    const THIRD: [u8; 32] = [0x33; 32];
    type Spoil = fn(&mut World);
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let mut families = Family::ALL.map(|each| current.versions(each));
    families[Family::Frame.position()] = Versions::one(frame + 1);
    let narrow = FormatSet::new(families).unwrap();
    let stale: Spoil = |world| world.hosts.get_mut(&host(4)).unwrap().fresh = false;
    let fourth: Spoil = |world| world.hosts.get_mut(&host(4)).unwrap().digest = Some(THIRD);
    let second: Spoil = |world| world.hosts.get_mut(&host(2)).unwrap().digest = Some(THIRD);
    let both: Spoil = |world| {
        let hosted = world.hosts.get_mut(&host(4)).unwrap();
        hosted.digest = Some(THIRD);
        hosted.fresh = false;
    };
    let digest = Decision::Refused(Reason::Digest);
    let rows: [(&str, Spoil, bool, Decision); 6] = [
        ("a healthy view", |_| {}, false, Decision::Accepted),
        ("host 4's report is stale", stale, false, Decision::Accepted),
        (
            "host 4 reports a build with no listed set",
            fourth,
            false,
            digest,
        ),
        (
            "host 4 reports that build on a stale report",
            both,
            false,
            Decision::Accepted,
        ),
        (
            "host 2 reports a build with no listed set",
            second,
            false,
            digest,
        ),
        (
            "host 2 reports a build whose listed set the target cannot read",
            second,
            true,
            Decision::Refused(Reason::Incompatible),
        ),
    ];
    for (name, spoil, listed, decision) in rows {
        let mut world = ownerless();
        let mut formats = vec![(OLD, current), (NEW, current)];
        if listed {
            formats.push((THIRD, narrow));
        }
        let wave = Release {
            colors: vec![B],
            formats,
            ..release(1, NEW)
        };
        let mut gate = gate();
        let started = tick(&mut gate, &mut world, vec![start(B, wave)]);
        assert_eq!(admitted_pairs(&started), [(3, 3)], "{name}");
        world.later(20);
        world.complete(&started.admitted[0]);
        let mut done = tick(&mut gate, &mut world, Vec::new());
        for _ in 0..3 {
            if done.state == State::Done {
                break;
            }
            world.later(20);
            done = tick(&mut gate, &mut world, Vec::new());
        }
        assert_eq!(done.state, State::Done, "{name}");
        world.later(1);
        spoil(&mut world);
        let moved = tick(&mut gate, &mut world, vec![host_move(4, 4)]);
        assert_eq!(moved.decisions, [decision], "{name}");
    }
    let mut world = ownerless();
    fourth(&mut world);
    let mut idle = gate();
    let moved = tick(&mut idle, &mut world, vec![host_move(4, 4)]);
    assert_eq!(moved.decisions, [Decision::Accepted]);
}
