//! The gate's reading of a zone host whose report names no build ([`Gate::unknown_build`]): such a host holds the
//! wave's next admission, a retry and every other restart's delivery `Stale`, unless it holds an unreleased restart
//! other than the one a delivery names. The cases run a live gate over the fixture zone and a rebuilt gate over a
//! restored log.

use super::gate::{admitted_pairs, tick};
use super::rules::{gate_with, handoff, logged};
use super::*;

/// What a tick left: its state and reason, the pairs it admitted, the latched halt and the hold alarm.
type Left = (State, Option<Reason>, Vec<(u64, u32)>, Option<Reason>, bool);

fn left(gate: &Gate, outcome: &TickOutcome) -> Left {
    let admitted = admitted_pairs(outcome);
    let (state, reason) = (outcome.state, outcome.reason);
    (state, reason, admitted, gate.halt(), outcome.hold_alarm)
}

/// Another process reports for `number` and names no build: a new boot whose read of its executable failed.
fn replaced_without_a_build(world: &mut World, number: u64) {
    let hosted = world.hosts.get_mut(&host(number)).unwrap();
    hosted.digest = None;
    hosted.boot += 1;
    hosted.sequence += 1;
}

/// A gate with a host cap of two whose canary, host 1's restart of shard 1, read full evidence, and which then
/// admitted host 1's restart of shard 5 and, one tick later, host 2's restart of shard 2: the two restarts, both
/// unreleased, host 1's first.
fn two_hosts_in_flight() -> (World, Gate, [Action; 2]) {
    let mut world = World::new();
    let mut gate = gate_with(2, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(1);
    let third = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&third), [(2, 2)]);
    (world, gate, [second.admitted[0], third.admitted[0]])
}

/// Host 1's restart resumed in place, and the process that reports for host 1 from then on names no build. Host 2's
/// restart was admitted on the tick before that report and its request has not left. Host 1's unreleased restart
/// exempts host 1, so host 2's restart is deliverable on that tick and verifies; host 1's own restart is not. The
/// resumed restart stands outside the progress bound, so no halt latches past both bounds while its retry waits
/// `Stale` on its own host's build. Once a later process of host 1 names a build the retry is admitted, delivered
/// and verified, and the color reads done.
#[test]
fn a_restart_admitted_ahead_of_a_report_with_no_build_on_a_resumed_host_is_delivered_and_the_wave_finishes()
 {
    let (mut world, mut gate, [resumed_in_place, other]) = two_hosts_in_flight();
    world.later(1);
    world.entry(5).exit = exit(resumed_in_place.id, resumed());
    replaced_without_a_build(&mut world, 1);
    let backoff = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &backoff),
        (State::Held, Some(Reason::Resumed), vec![], None, false)
    );
    assert_eq!(gate.deliverable(other.id, &world.observation()), Ok(()));
    assert_eq!(
        gate.deliverable(resumed_in_place.id, &world.observation()),
        Err(Reason::Stale)
    );
    world.complete(&other);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let unreleased: Vec<Action> = gate.unreleased().copied().collect();
    assert_eq!(unreleased, [resumed_in_place]);
    world.later(10_001);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &waiting),
        (State::Held, Some(Reason::Stale), vec![], None, true)
    );
    world.later(1);
    world.renew(host(1));
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &retried),
        (State::Admitting, None, vec![(1, 5)], None, false)
    );
    let retry = retried.admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, resumed_in_place.shard));
    world.later(1);
    assert_eq!(gate.deliverable(retry.id, &world.observation()), Ok(()));
    world.complete(&retry);
    world.later(20);
    let done = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(left(&gate, &done), (State::Done, None, vec![], None, false));
    assert_eq!(gate.unreleased().count(), 0);
}

/// Host 1's restart was delivered and its owner restarted, and the process that reports for host 1 since then names
/// no build, so the restart never verifies. While it is unreleased it exempts host 1 and the wave goes on inside
/// the host cap: under a cap of two the gate admits host 2's restart, which is deliverable and verifies; under a
/// cap of one host 2 gets no slot. On those ticks the wave's first candidate is host 1's own, shard 5 at its new
/// tenure: host 1 is exempt while it names no build, and the candidate is refused `Busy` for the host's unreleased
/// restart. Under either cap the flight holds at most the cap's hosts on every tick, no halt latches at the bound
/// of host 1's restart, and the first tick past it halts `ProgressUnverified`, after which nothing is deliverable.
#[test]
fn a_restart_whose_host_never_names_a_build_lets_the_wave_go_on_within_the_host_cap_until_its_progress_halt()
 {
    for cap in [1, 2] {
        let mut world = World::new();
        let mut gate = gate_with(cap, 1);
        let judged = |gate: &Gate, world: &mut World| {
            let flight = gate.flight(&world.observation());
            assert!(flight.hosts.len() <= cap as usize, "cap {cap}: {flight:?}");
        };
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(20);
        world.complete(&first.admitted[0]);
        let second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&second), [(1, 5)], "cap {cap}");
        let unverified = second.admitted[0];
        world.later(1);
        world.complete(&unverified);
        world.hosts.get_mut(&host(1)).unwrap().digest = None;
        let next = tick(&mut gate, &mut world, Vec::new());
        judged(&gate, &mut world);
        let waiting = (State::Verifying, Some(Reason::Busy), vec![], None, false);
        if cap == 1 {
            assert_eq!(left(&gate, &next), waiting, "cap {cap}");
        } else {
            assert_eq!(
                left(&gate, &next),
                (State::Admitting, None, vec![(2, 2)], None, false),
                "cap {cap}"
            );
            let other = next.admitted[0];
            world.later(1);
            assert_eq!(gate.deliverable(other.id, &world.observation()), Ok(()));
            world.complete(&other);
            world.later(20);
            let verified = tick(&mut gate, &mut world, Vec::new());
            judged(&gate, &mut world);
            assert_eq!(left(&gate, &verified), waiting, "cap {cap}");
        }
        let unreleased: Vec<Action> = gate.unreleased().copied().collect();
        assert_eq!(unreleased, [unverified], "cap {cap}");
        world.later(unverified.admitted_us + 10_000 - world.now_us);
        let at_bound = tick(&mut gate, &mut world, Vec::new());
        judged(&gate, &mut world);
        assert_eq!(left(&gate, &at_bound), waiting, "cap {cap}");
        world.later(1);
        let past = tick(&mut gate, &mut world, Vec::new());
        judged(&gate, &mut world);
        let halted = Some(Reason::ProgressUnverified);
        assert_eq!(
            left(&gate, &past),
            (State::Halted, halted, vec![], halted, false),
            "cap {cap}"
        );
        assert_eq!(
            gate.deliverable(unverified.id, &world.observation()),
            Err(Reason::Halted),
            "cap {cap}"
        );
    }
}

/// While host 1 holds an unreleased restart and its report names no build, the retry of host 2's resumed restart is
/// admitted: host 1 is exempt for a retry as it is for the wave's next admission. The retry replaces its parent for
/// the check, so host 2 holds no unreleased restart then and its own report must name a build: while it names none
/// the retry waits `Stale`.
#[test]
fn the_retry_of_a_resumed_restart_reads_its_own_host_s_build_and_not_that_of_another_host_under_restart()
 {
    let (mut world, mut gate, [unverified, resumed_in_place]) = two_hosts_in_flight();
    world.later(1);
    world.entry(2).exit = exit(resumed_in_place.id, resumed());
    replaced_without_a_build(&mut world, 1);
    let backoff = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &backoff),
        (State::Held, Some(Reason::Resumed), vec![], None, false)
    );
    world.later(100);
    world.hosts.get_mut(&host(2)).unwrap().digest = None;
    let own = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &own),
        (State::Held, Some(Reason::Stale), vec![], None, false)
    );
    world.later(1);
    world.hosts.get_mut(&host(2)).unwrap().digest = Some(OLD);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &retried),
        (State::Admitting, None, vec![(2, 2)], None, false)
    );
    let retry = retried.admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, resumed_in_place.shard));
    let unreleased: Vec<Action> = gate.unreleased().copied().collect();
    assert_eq!(unreleased, [unverified, retry]);
}

/// The count of unreleased restarts each host holds.
fn restarts(gate: &Gate) -> BTreeMap<u64, usize> {
    let mut held = BTreeMap::new();
    for action in gate
        .unreleased()
        .filter(|action| action.release().is_some())
    {
        *held.entry(action.host.get()).or_default() += 1;
    }
    held
}

/// A live gate leaves each host at most one unreleased restart, the bound on what one exemption covers: the wave
/// admits no second shard of a host whose restart is unreleased (`Busy`), and a retry replaces its parent. A gate
/// rebuilt from the controller's log of that flight, the replaced parent beside its retry, restores the same count.
#[test]
fn admissions_a_retry_and_a_rebuild_of_the_gate_s_own_log_leave_one_unreleased_restart_a_host() {
    let (mut world, mut gate, [parent, other]) = two_hosts_in_flight();
    let one_each = BTreeMap::from([(1, 1), (2, 1)]);
    assert_eq!(restarts(&gate), one_each);
    world.put(shard_record(6, 1, Some(3)));
    world.later(1);
    let busy = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &busy),
        (State::Verifying, Some(Reason::Busy), vec![], None, false)
    );
    assert_eq!(restarts(&gate), one_each);
    world.entry(5).exit = exit(parent.id, resumed());
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 5)]);
    let retry = retried.admitted[0];
    assert_eq!(retry.retry, 1);
    assert_eq!(restarts(&gate), one_each);
    let unreleased: Vec<Action> = gate.unreleased().copied().collect();
    assert_eq!(unreleased, [other, retry]);
    let mut rebuilt = gate_with(2, 1);
    rebuilt
        .rebuild([parent, other, retry], [], None, world.now_us)
        .unwrap();
    assert_eq!(restarts(&rebuilt), one_each);
    let restored: Vec<Action> = rebuilt.unreleased().copied().collect();
    let at_rebuild = [other, retry].map(|row| Action {
        admitted_us: world.now_us,
        ..row
    });
    assert_eq!(restored, at_rebuild);
}

/// A log that holds two unreleased restarts of one host restores both, and each exempts the host for the other's
/// delivery, so neither delivery reads the host's build. Each is refused `Busy` for the other instead, whatever
/// the host's report reads, so the exemption hands no request to a host whose build is unknown. Once one of the
/// two is abandoned the other's delivery reads its own host's build again.
#[test]
fn two_restored_restarts_of_one_host_are_each_refused_for_the_other_and_neither_reaches_a_host_with_no_build()
 {
    for digest in [None, Some(NEW)] {
        let mut world = World::new();
        let mut gate = gate_with(2, 1);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(20);
        world.complete(&first.admitted[0]);
        let second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&second), [(1, 5)]);
        let live = second.admitted[0];
        world.put(shard_record(6, 1, Some(3)));
        let restored = logged(&world, 9, 6);
        gate.rebuild([restored], [], None, world.now_us).unwrap();
        assert_eq!(restarts(&gate), BTreeMap::from([(1, 2)]));
        world.hosts.get_mut(&host(1)).unwrap().digest = digest;
        for id in [live.id, restored.id] {
            assert_eq!(
                gate.deliverable(id, &world.observation()),
                Err(Reason::Busy),
                "{digest:?}"
            );
        }
        resumed_in_place(&mut world, &restored, restored.id);
        let abandoned = tick(
            &mut gate,
            &mut world,
            vec![Command::Abandon { id: restored.id }],
        );
        assert_eq!(abandoned.decisions, [Decision::Accepted]);
        let alone = match digest {
            Some(_) => Ok(()),
            None => Err(Reason::Stale),
        };
        assert_eq!(
            gate.deliverable(live.id, &world.observation()),
            alone,
            "{digest:?}"
        );
    }
}

/// A gate with a host cap of `hosts`, rebuilt from a log of host 2's restart and then host 1's while host 1's
/// report names no build, with release 1's color A started: the world, the gate and the two rows.
fn restored_beside_a_host_with_no_build(hosts: u32) -> (World, Gate, [Action; 2]) {
    let mut world = World::new();
    world.hosts.get_mut(&host(1)).unwrap().digest = None;
    let rows = [logged(&world, 8, 2), logged(&world, 7, 1)];
    let mut gate = Gate::new(Bounds::new(hosts, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild(rows, [], None, world.now_us).unwrap();
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    (world, gate, rows)
}

/// A rebuilt gate's restored rows stand under the bounds a live gate's actions do. Host 1's restored row exempts
/// host 1, whose report names no build, so under a host cap of two host 2's row is deliverable and verifies, while
/// host 1's own row is refused `Stale`; under a cap of one the two restored hosts already fill the flight past the
/// cap and host 2's row is refused `HostCap`. The progress bound of a restored row runs from its logged admission:
/// no halt latches at that bound and the first tick past it halts `ProgressUnverified`. The exemption lasts as
/// long as the row: once host 1's row is abandoned, host 2's row is refused `Stale` for host 1's build.
#[test]
fn a_rebuilt_gate_s_restored_rows_exempt_their_hosts_within_the_host_cap_and_the_progress_bound() {
    let (mut world, mut gate, [other, unverified]) = restored_beside_a_host_with_no_build(1);
    let answers = [other, unverified].map(|row| gate.deliverable(row.id, &world.observation()));
    assert_eq!(answers, [Err(Reason::HostCap), Err(Reason::Stale)]);

    let (mut world, mut gate, [other, unverified]) = restored_beside_a_host_with_no_build(2);
    let answers = [other, unverified].map(|row| gate.deliverable(row.id, &world.observation()));
    assert_eq!(answers, [Ok(()), Err(Reason::Stale)]);
    let mut abandoning = (world.clone(), gate.clone());
    world.complete(&other);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let unreleased: Vec<Action> = gate.unreleased().copied().collect();
    assert_eq!(unreleased, [unverified]);
    world.later(unverified.admitted_us + 10_000 - world.now_us);
    let at_bound = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((at_bound.state, gate.halt()), (State::Verifying, None));
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    let halted = Some(Reason::ProgressUnverified);
    assert_eq!(
        left(&gate, &past),
        (State::Halted, halted, vec![], halted, false)
    );

    let (world, gate) = (&mut abandoning.0, &mut abandoning.1);
    let abandon = Command::Abandon { id: unverified.id };
    let abandoned = tick(gate, world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(
        left(gate, &abandoned),
        (State::Held, Some(Reason::Stale), vec![], None, false)
    );
    assert_eq!(
        gate.deliverable(other.id, &world.observation()),
        Err(Reason::Stale)
    );
}

/// An unreleased transfer exempts neither of its hosts, since a transfer replaces no process on its outgoing owner
/// and the gate reads no report of its target for a build. With every host naming its build the wave's restart
/// beside the transfer is deliverable and the next candidate, the transfer's outgoing owner, waits `Busy`. With the
/// outgoing owner or the target naming none, the delivery is refused `Stale` and the wave holds `Stale`.
#[test]
fn an_unreleased_transfer_exempts_neither_its_outgoing_owner_nor_its_target() {
    for silent in [None, Some(2), Some(4)] {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let mut gate = gate_with(2, 1);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{silent:?}");
        world.later(1);
        let command = handoff(&world, 2, 9);
        let moved = tick(&mut gate, &mut world, vec![command]);
        assert!(
            matches!(moved.decisions[..], [Decision::Admitted(_)]),
            "{silent:?}: {:?}",
            moved.decisions
        );
        if let Some(number) = silent {
            world.hosts.get_mut(&host(number)).unwrap().digest = None;
        }
        let (delivery, wave) = match silent {
            None => (Ok(()), (State::Verifying, Some(Reason::Busy))),
            Some(_) => (Err(Reason::Stale), (State::Held, Some(Reason::Stale))),
        };
        let restart = first.admitted[0];
        assert_eq!(
            gate.deliverable(restart.id, &world.observation()),
            delivery,
            "{silent:?}"
        );
        world.later(20);
        world.complete(&restart);
        let next = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((next.state, next.reason), wave, "{silent:?}");
    }
}

/// What an operator reads while host 1's restart, resumed in place, waits on a host whose reporting process names no
/// build for its whole life. Every tick holds, `resumed` through the retry's backoff and `stale` from then on, with
/// nothing admitted. No halt latches past the progress bound, since a resumed restart stands outside it, so the
/// hold alarm is the one signal: it is clear one tick short of the hold-alarm bound and raised from the bound on.
/// The state ends with no command on the tick a later process of host 1 names a build, which admits the retry. An
/// `Abandon` of the restart frees its slot and leaves the hold and its alarm standing, since host 1 then holds no
/// restart and still names no build; the wave goes on with host 2 once host 1 names one.
#[test]
fn a_resumed_restart_on_a_host_that_never_names_a_build_holds_stale_under_the_hold_alarm_until_a_build_is_named()
 {
    let mut world = World::new();
    let mut gate = gate_with(2, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    let resumed_in_place = second.admitted[0];
    world.later(1);
    world.entry(5).exit = exit(resumed_in_place.id, resumed());
    replaced_without_a_build(&mut world, 1);
    let held =
        |reason: Reason, alarm: bool| -> Left { (State::Held, Some(reason), vec![], None, alarm) };
    let backoff = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(left(&gate, &backoff), held(Reason::Resumed, false));
    for (later_us, alarm) in [(100, false), (4_899, false), (1, true), (6_000, true)] {
        world.later(later_us);
        let waiting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(left(&gate, &waiting), held(Reason::Stale, alarm));
    }
    assert!(world.now_us > resumed_in_place.admitted_us + 10_000);

    let (mut named, mut retrying) = (world.clone(), gate.clone());
    named.later(1);
    named.renew(host(1));
    let retried = tick(&mut retrying, &mut named, Vec::new());
    assert_eq!(
        left(&retrying, &retried),
        (State::Admitting, None, vec![(1, 5)], None, false)
    );
    assert_eq!(retried.admitted[0].retry, 1);

    world.later(1);
    let abandon = Command::Abandon {
        id: resumed_in_place.id,
    };
    let abandoned = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(left(&gate, &abandoned), held(Reason::Stale, true));
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    world.renew(host(1));
    let onward = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        left(&gate, &onward),
        (State::Admitting, None, vec![(2, 2)], None, false)
    );
}
