use super::rules::handoff;
use super::*;

fn rollback(color: Color, release: Release) -> Command {
    match start(color, release) {
        Command::Start {
            release,
            authorization,
            order,
        } => Command::Rollback {
            release,
            authorization,
            order,
        },
        other => other,
    }
}

/// Host 1 owns shards 1 and 5, both serving, and states its health bit unhealthy in a fresh report ahead of the
/// wave. A `Start` and a `Rollback` each install the wave, and the gate holds `HostUnhealthy` with no restart of
/// host 1 admitted. A handoff of shard 5 off host 1 is admitted on the same reports.
#[test]
fn a_host_that_states_itself_unhealthy_takes_no_restart_and_hands_a_shard_off() {
    let installs: [fn(Color, Release) -> Command; 2] = [start, rollback];
    for install in installs {
        let mut world = solo();
        world.unhealthy.push(host(1));
        let mut gate = gate();
        let held = tick(&mut gate, &mut world, vec![install(A, release(1, NEW))]);
        assert_eq!(held.decisions, [Decision::Accepted]);
        let unhealthy = (State::Held, Some(Reason::HostUnhealthy));
        assert_eq!((held.state, held.reason), unhealthy);
        assert_eq!(held.admitted, []);
        world.later(20);
        let command = handoff(&world, 5, 9);
        let moved = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&moved), [(1, 5)]);
        assert_eq!(moved.decisions, [Decision::Admitted(moved.admitted[0])]);
    }
}

#[test]
fn a_rollback_restarts_no_owner_that_does_not_serve_as_a_start_restarts_none() {
    let installs: [fn(Color, Release) -> Command; 2] = [start, rollback];
    let dark: [fn(&mut World); 2] = [
        |world| world.entry(1).serving = Some(Serving::Recovering),
        |world| world.entry(1).phase = Some(Phase::Parked),
    ];
    let not_serving = (State::Held, Some(Reason::OwnerNotServing));
    for install in installs {
        for spoil in dark {
            let mut world = solo();
            spoil(&mut world);
            let mut gate = gate();
            let held = tick(&mut gate, &mut world, vec![install(A, release(1, NEW))]);
            assert_eq!(held.decisions, [Decision::Accepted]);
            assert_eq!((held.state, held.reason), not_serving);
            assert_eq!(held.admitted, []);
            world.later(20);
            let still = tick(&mut gate, &mut world, Vec::new());
            assert_eq!((still.state, still.reason), not_serving);
            assert_eq!(still.admitted, []);
            let mut serving = solo();
            serving.now_us = world.now_us + 20;
            let cleared = tick(&mut gate, &mut serving, Vec::new());
            assert_eq!(admitted_pairs(&cleared), [(1, 1)]);
        }
    }
}

#[test]
fn a_rollback_restarts_no_owner_whose_report_shows_a_roll_as_a_start_restarts_none() {
    let installs: [fn(Color, Release) -> Command; 2] = [start, rollback];
    let rolling = (State::Verifying, Some(Reason::Busy));
    for install in installs {
        let mut world = solo();
        world.entry(1).roll_active = Some(true);
        let mut gate = gate();
        let waits = tick(&mut gate, &mut world, vec![install(A, release(1, NEW))]);
        assert_eq!(waits.decisions, [Decision::Accepted]);
        assert_eq!((waits.state, waits.reason), rolling);
        assert_eq!(waits.admitted, []);
        world.later(20);
        let still = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((still.state, still.reason), rolling);
        assert_eq!(still.admitted, []);
        let mut ended = solo();
        ended.now_us = world.now_us + 20;
        let cleared = tick(&mut gate, &mut ended, Vec::new());
        assert_eq!(admitted_pairs(&cleared), [(1, 1)]);
    }
}

#[test]
fn a_rollback_restarts_no_owner_beside_another_host_s_roll_as_a_start_restarts_none() {
    let installs: [fn(Color, Release) -> Command; 2] = [start, rollback];
    let capped = (State::Verifying, Some(Reason::HostCap));
    for install in installs {
        let mut world = solo();
        world.entry(2).roll_active = Some(true);
        let mut gate = gate();
        let waits = tick(&mut gate, &mut world, vec![install(A, release(1, NEW))]);
        assert_eq!(waits.decisions, [Decision::Accepted]);
        assert_eq!((waits.state, waits.reason), capped);
        assert_eq!(waits.admitted, []);
    }
}

/// The gate admits the restart of shard 1 on host 1, and host 1 states itself unhealthy ahead of the delivery:
/// the restart is undeliverable `HostUnhealthy` on that view and deliverable again on the first view whose report
/// of host 1 states no unhealthy bit.
#[test]
fn a_restart_admitted_ahead_of_the_host_s_statement_is_delivered_once_the_host_reads_healthy() {
    let mut world = solo();
    let mut gate = gate();
    let admitted = gate.tick(&world.observation(), vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
    let id = admitted.admitted[0].id;
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
    world.later(1);
    world.unhealthy.push(host(1));
    let refused = gate.deliverable(id, &world.observation());
    assert_eq!(refused, Err(Reason::HostUnhealthy));
    world.later(1);
    world.unhealthy.clear();
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
}

/// Shard 5 of host 1 stalls and host 1 states itself unhealthy, so the wave holds the restart of shard 1. Shard
/// 5's standby, host 4, takes it over, and the gate halts `Takeover` on that owner change as on any other outside
/// its transfers. Host 1 then states no unhealthy bit, and the tick of the `Resume` admits the restart of shard 1.
#[test]
fn the_wave_goes_on_behind_the_stalled_shard_s_takeover_once_the_host_reads_healthy() {
    let mut world = solo();
    world.entry(5).serving = Some(Serving::Recovering);
    world.unhealthy.push(host(1));
    let mut gate = gate();
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let unhealthy = (State::Held, Some(Reason::HostUnhealthy));
    assert_eq!((held.state, held.reason), unhealthy);
    assert_eq!(held.admitted, []);
    world.later(20);
    let record = world.records.get_mut(&shard(5)).unwrap();
    record.owner = host(4);
    record.standby = None;
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(5), serving_entry(&record));
    world.states.insert(shard(5), (enrolling(2), None));
    world.unhealthy.clear();
    let halted = tick(&mut gate, &mut world, Vec::new());
    let takeover = (State::Halted, Some(Reason::Takeover));
    assert_eq!((halted.state, halted.reason), takeover);
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(admitted_pairs(&resumed), [(1, 1)]);
}

/// Host 1's report states the unhealthy bit and is no longer fresh: the gate holds `Stale`, as it does for a
/// stale report of a healthy host.
#[test]
fn a_stale_report_of_an_unhealthy_host_holds_stale() {
    let mut world = solo();
    world.unhealthy.push(host(1));
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let mut gate = gate();
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let stale = (State::Held, Some(Reason::Stale));
    assert_eq!((held.state, held.reason), stale);
    assert_eq!(held.admitted, []);
}
