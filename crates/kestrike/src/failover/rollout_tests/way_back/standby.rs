use super::*;

const UNCOVERED: Read = (State::Held, Some(Reason::NoStandby));

fn stood_by(world: &World, at: u64) -> Vec<Shard> {
    let named = |record: &&ShardRecord| record.standby == Some(host(at));
    let records = world.records.values().filter(named);
    records.map(|record| record.shard).collect()
}

pub(super) fn sickens(world: &mut World, at: u64) {
    world.unhealthy.push(host(at));
    for at in stood_by(world, at) {
        let row = (ShardState::StandbyUnhealthy, Some(Blocker::StandbySilent));
        world.states.insert(at, row);
    }
}

fn recovers(world: &mut World, at: u64) {
    world.unhealthy.retain(|number| *number != host(at));
    for at in stood_by(world, at) {
        world.states.insert(at, (ShardState::Protected, None));
    }
}

struct Zone {
    hosts: u64,
    shards_a_host: u64,
    cap: u32,
    built: u64,
}

impl Zone {
    fn with_an_owner_out_beside_each_host_of_the_build(self) -> Return {
        let mut run = Return::new(self.hosts, self.cap, self.built);
        for further in 1..self.shards_a_host {
            for number in 1..=self.hosts {
                let standby = run.world.records[&shard(number as u32)].standby;
                let at = (further * self.hosts + number) as u32;
                let record = shard_record(at, number, standby.map(Host::get));
                run.world.put(record);
            }
        }
        for number in 1..=self.built {
            let beside = number + self.hosts / 2;
            Shape::Starting.leaves(&mut run.world, shard(beside as u32));
            sickens(&mut run.world, beside);
        }
        run
    }
}

fn struck(shards_a_host: u64, built: u64) -> Return {
    let zone = Zone {
        hosts: 8,
        shards_a_host,
        cap: 1,
        built,
    };
    zone.with_an_owner_out_beside_each_host_of_the_build()
}

fn order(run: &Return) -> Vec<u64> {
    run.admitted.iter().map(|(_, number)| *number).collect()
}

#[test]
fn a_rollback_takes_each_host_off_the_build_where_each_standby_waits_on_an_unhealthy_host() {
    let rows = [(8, 1), (8, 3), (96, 1), (96, 3)];
    crate::failover::sim::on_threads(rows.len(), |at| {
        let (hosts, shards_a_host) = rows[at];
        for (cap, built) in [(1, hosts / 2), (3, hosts / 2)] {
            let name = format!("{hosts} hosts of {shards_a_host}, cap {cap}, {built} on the build");
            let zone = Zone {
                hosts,
                shards_a_host,
                cap,
                built,
            };
            let mut run = zone.with_an_owner_out_beside_each_host_of_the_build();
            run.back();
            run.until(BOUND_TICKS);
            let read = (&run.admitted[..], run.last);
            assert_eq!(read, (&[][..], UNCOVERED), "{name}");
            run.tick(Vec::new());
            assert_eq!(run.admitted, [(1 + BOUND_TICKS, 1)], "{name}");
            let restarts = (hosts / 2 * shards_a_host) as usize;
            run.until(BOUND_TICKS + 2 * restarts * WINDOW_TICKS);
            let end = (run.last, run.on_the_build(), run.admitted.len());
            assert_eq!(end, ((State::Done, None), 0, restarts), "{name}");
        }
    });
}

#[test]
fn the_copy_leaves_where_the_host_s_report_names_the_target_ahead_of_it() {
    let mut run = struck(1, 1);
    run.back();
    run.until(1 + BOUND_TICKS);
    let landing = std::mem::take(&mut run.landing);
    assert_eq!(landing[0].host, host(1));
    run.world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
    run.tick(Vec::new());
    let view = run.world.observation();
    assert_eq!(run.gate.deliverable(landing[0].id, &view), Ok(()));
}

fn half_returned() -> Return {
    let mut run = struck(3, 4);
    run.back();
    run.until(2 + BOUND_TICKS);
    assert_eq!((run.admitted.len(), run.on_the_build()), (1, 3));
    Shape::Starting.returns(&mut run.world, shard(5));
    run
}

#[test]
fn the_further_shards_of_a_host_return_once_its_report_names_the_target_and_no_owner_is_out() {
    for handed in [false, true] {
        let mut run = half_returned();
        if handed {
            run.succeed();
            run.tick(vec![rollback(A, release(2, OLD))]);
        }
        run.until(3 * BOUND_TICKS);
        assert_eq!(order(&run)[..4], [1, 1, 1, 2], "handed on: {handed}");
        run.until(8 * BOUND_TICKS);
        assert_eq!(run.last, (State::Done, None), "handed on: {handed}");
    }
}

#[test]
fn a_gate_that_opens_from_its_log_halts_on_the_restart_until_the_standby_s_host_is_healthy() {
    let mut run = half_returned();
    let mut anew = Gate::new(run.bounds);
    let now_us = run.world.now_us + TICK_US;
    anew.rebuild(run.gate.logged(), [], None, now_us).unwrap();
    run.gate = anew;
    run.tick(vec![rollback(A, release(2, OLD))]);
    run.until(3 * BOUND_TICKS);
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!((run.last, order(&run)), (halted, vec![1]));
    recovers(&mut run.world, 5);
    run.tick(vec![resumption()]);
    run.until(8 * BOUND_TICKS);
    assert_eq!(run.last, (State::Done, None));
}

#[test]
fn a_rollback_of_another_release_id_asks_a_half_returned_host_for_each_standby_again() {
    let mut run = half_returned();
    run.world.inputs.operator = true;
    run.until(2 + BOUND_TICKS + WINDOW_TICKS);
    assert_eq!(run.gate.unreleased().count(), 0);
    run.world.inputs.operator = false;
    run.tick(vec![rollback(A, release(3, OLD))]);
    run.until(6 * BOUND_TICKS);
    assert_eq!(run.last, UNCOVERED);
    assert!(!order(&run)[1..].contains(&1), "{:?}", run.admitted);
}

#[test]
fn a_restart_stays_unreleased_while_the_standby_s_wait_entry_is_out_of_its_host_s_report() {
    let mut run = struck(1, 4);
    run.back();
    run.until(1 + BOUND_TICKS);
    run.world.unlisted.push(shard(1));
    run.until(1 + BOUND_TICKS + 2 * WINDOW_TICKS);
    assert_eq!(run.gate.unreleased().count(), 1);
    assert_eq!(order(&run), [1]);
    run.world.unlisted.clear();
    run.tick(Vec::new());
    assert_eq!(order(&run), [1, 2]);
}

#[test]
fn the_wave_halts_and_names_each_restarted_owner_that_does_not_come_back_ahead_of_the_next_host() {
    for (cap, lands, stopped) in [(1, 0, 1), (3, 0, 1), (1, 1, 2), (3, 1, 4)] {
        let zone = Zone {
            hosts: 16,
            shards_a_host: 1,
            cap,
            built: 8,
        };
        let mut run = zone.with_an_owner_out_beside_each_host_of_the_build();
        run.back();
        while run.ticks < 3 * BOUND_TICKS {
            run.landing.retain(|action| action.host.get() <= lands);
            run.tick(Vec::new());
        }
        let name = format!("cap {cap}, {lands} came back");
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        assert_eq!(run.last, halted, "{name}");
        assert_eq!(order(&run), (1..=stopped).collect::<Vec<u64>>(), "{name}");
        let unreleased = run.gate.unreleased();
        let named: Vec<(Host, Shard)> = unreleased.map(|row| (row.host, row.shard.0)).collect();
        let gone = (lands + 1..=stopped).map(|number| (host(number), shard(number as u32)));
        assert_eq!(named, gone.collect::<Vec<_>>(), "{name}");
    }
}

#[test]
fn a_host_of_the_build_keeps_each_other_refusal_of_a_restart() {
    type Row = (&'static str, fn(&mut World), Read);
    let held = |reason| (State::Held, Some(reason));
    let rows: [Row; 13] = [
        (
            "the owner beside it serves",
            |world| Shape::Starting.returns(world, shard(5)),
            UNCOVERED,
        ),
        (
            "the owner beside it asks for a flip",
            |world| world.entry(5).flip = true,
            UNCOVERED,
        ),
        (
            "the owner beside it states a withdrawal",
            |world| world.entry(5).withdrawal = Some(Withdrawal::Conflict),
            (State::Halted, Some(Reason::Withdrawal)),
        ),
        (
            "no wait entry",
            |world| world.unlisted.push(shard(1)),
            UNCOVERED,
        ),
        (
            "no enrolled attach",
            |world| world.unenrolled.push(shard(1)),
            UNCOVERED,
        ),
        (
            "no standby named",
            |world| world.records.get_mut(&shard(1)).unwrap().standby = None,
            UNCOVERED,
        ),
        (
            "a record that no host can complete on",
            |world| {
                world.completable.insert(shard(1), Some(false));
            },
            UNCOVERED,
        ),
        (
            "a silent standby",
            |world| {
                let row = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
                world.states.insert(shard(1), row);
            },
            UNCOVERED,
        ),
        (
            "another standby enrolls",
            |world| {
                world.states.insert(shard(1), (enrolling(6), None));
            },
            held(Reason::Enrolling),
        ),
        (
            "a stale report of the standby's host",
            |world| {
                world.records.get_mut(&shard(1)).unwrap().standby = Some(host(6));
                world.hosts.get_mut(&host(6)).unwrap().fresh = false;
            },
            held(Reason::Stale),
        ),
        (
            "its own health",
            |world| world.unhealthy.push(host(1)),
            held(Reason::HostUnhealthy),
        ),
        (
            "no recovery slot",
            |world| world.hosts.get_mut(&host(5)).unwrap().recovery = Gauge::known(1, 1),
            held(Reason::Headroom),
        ),
        (
            "one partition",
            |world| world.hosts.get_mut(&host(5)).unwrap().placement = placed(1, B),
            held(Reason::Placement),
        ),
    ];
    for (name, arrange, last) in rows {
        let mut run = struck(1, 1);
        arrange(&mut run.world);
        run.back();
        run.until(4 * BOUND_TICKS);
        assert_eq!(run.last, last, "{name}");
        assert!(!order(&run).contains(&1), "{name}: {:?}", run.admitted);
    }
}

#[test]
fn a_start_and_a_host_on_the_target_ask_for_a_healthy_standby_past_the_bound() {
    for command in [start(A, release(1, NEW)), rollback(A, release(2, OLD))] {
        let mut run = struck(1, 1);
        run.world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
        run.tick(vec![command]);
        run.until(4 * BOUND_TICKS);
        assert_eq!((run.last, order(&run)), (UNCOVERED, vec![2, 3, 4]));
    }
}

#[test]
fn a_restart_of_a_host_on_the_target_asks_for_a_healthy_standby_at_its_release_and_at_the_next_one()
{
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    for (released, last) in [(false, halted), (true, UNCOVERED)] {
        let mut run = struck(2, 0);
        run.back();
        run.until(WINDOW_TICKS);
        run.world.inputs.operator = released;
        run.until(WINDOW_TICKS + usize::from(released));
        run.world.inputs.operator = false;
        assert_eq!(run.gate.unreleased().count(), usize::from(!released));
        for number in 5..=8 {
            sickens(&mut run.world, number);
        }
        run.until(4 * BOUND_TICKS);
        assert_eq!((run.last, order(&run)), (last, vec![1]), "{released}");
    }
}

#[test]
fn a_handoff_off_a_host_of_the_build_leaves_its_restarts_with_each_refusal() {
    let mut run = struck(2, 0);
    run.world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
    let record = run.world.records[&shard(1)];
    let handoff = Command::Handoff {
        id: operation(0x77),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    let now_us = run.world.now_us;
    let moved = tick(
        &mut run.gate,
        &mut run.world,
        vec![rollback(A, release(2, OLD)), handoff],
    );
    assert_eq!(
        (moved.now_us, admitted_pairs(&moved)),
        (now_us, vec![(1, 1)])
    );
    run.world.later(TICK_US);
    run.world.complete(&moved.admitted[0]);
    let mut record = run.world.records[&shard(1)];
    record.standby = Some(host(1));
    run.world.records.insert(shard(1), record);
    sickens(&mut run.world, 5);
    run.until(4 * BOUND_TICKS);
    assert_eq!((run.last, run.on_the_build()), (UNCOVERED, 1));
    assert_eq!(run.gate.unreleased().count(), 0);
}
