use super::handed::rollback;
use super::owner_ends::{FAULT, HALTED, Rise, restarted, starts_again, step, wave};
use super::pairs_onset::Shape;
use super::*;
use crate::failover::report::Ended;
use crate::net::ownership::ShardGeneration;

const RERUN: Option<Ended> = Some(Ended::Rerun);

/// Hosts 1 and 2 take the first color. Shards 3 and 7 stand beside host 1 under owners 3 and 4, shards 6 and 4 beside
/// host 2 under the same two, and shard 8 beside host 3.
fn zone() -> (Gate, World, Vec<Command>) {
    let (gate, mut world, commands) = wave();
    for (number, owner, standby) in [(6, 3, 2), (7, 4, 1), (8, 4, 3)] {
        world.put(shard_record(number, owner, Some(standby)));
    }
    (gate, world, commands)
}

#[test]
fn ends_of_neighbours_whose_owners_sit_on_two_hosts_halt_the_wave() {
    let histories: [(&str, &[Rise], bool); 9] = [
        ("one owner twice", &[(3, FAULT), (3, FAULT)], false),
        ("two owners of one host", &[(3, FAULT), (6, FAULT)], false),
        ("beside two hosts", &[(3, FAULT), (4, FAULT)], true),
        ("beside one host", &[(3, FAULT), (7, FAULT)], true),
        ("one planned", &[(3, FAULT), (4, RERUN)], false),
        ("all planned", &[(3, RERUN), (4, RERUN), (3, RERUN)], false),
        ("new supervisors", &[(3, None), (4, None)], false),
        ("one of the build's own", &[(3, FAULT), (1, FAULT)], false),
        ("one beside no restart", &[(3, FAULT), (8, FAULT)], false),
    ];
    for (name, history, halts) in histories {
        let (mut gate, mut world, commands) = zone();
        restarted(&mut gate, &mut world, commands, 3);
        let last = history.len() - 1;
        for (at, &(number, ended)) in history.iter().enumerate() {
            starts_again(&mut world, number, ended);
            for reading in 0..2 {
                let read = step(&mut gate, &mut world, Vec::new());
                let halted = (read.state, read.reason) == HALTED;
                assert_eq!(
                    halted,
                    halts && at == last,
                    "{name}: rise {at}, reading {reading}"
                );
            }
        }
    }
}

#[test]
fn an_end_ahead_of_the_restart_beside_it_and_a_later_generation_count_nothing() {
    let (mut gate, mut world, commands) = zone();
    let mut other =
        [3, 4].map(|number| (world.records[&shard(number)], world.entries[&shard(number)]));
    for number in [3, 4] {
        starts_again(&mut world, number, FAULT);
    }
    restarted(&mut gate, &mut world, commands, 3);
    assert_eq!(gate.halt(), None, "ahead of the restarts");
    for view in ["older", "present"] {
        for (record, entry) in &mut other {
            let at = record.shard;
            std::mem::swap(record, world.records.get_mut(&at).unwrap());
            std::mem::swap(entry, world.entries.get_mut(&at).unwrap());
        }
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "the {view} view");
    }
    for number in [3, 4] {
        let record = world.records.get_mut(&shard(number)).unwrap();
        record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
        starts_again(&mut world, number, FAULT);
    }
    step(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), None, "a later generation");
    for (number, halt) in [(3, None), (4, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, number, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "shard {number} behind both");
    }
}

#[test]
fn a_neighbour_that_the_release_restarted_counts_as_the_build_s_own_alone() {
    let (mut gate, mut world, commands) = zone();
    restarted(&mut gate, &mut world, commands, 3);
    let second = vec![start(B, release(1, NEW))];
    let admitted = step(&mut gate, &mut world, second).admitted;
    assert_eq!(admitted[0].shard.0, shard(3));
    world.complete(&admitted[0]);
    starts_again(&mut world, 4, FAULT);
    step(&mut gate, &mut world, Vec::new());
    for halt in [None, Some(Reason::OwnerEnded)] {
        starts_again(&mut world, 3, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt);
    }
}

#[test]
fn the_ends_beside_the_canary_halt_under_a_zone_hold() {
    let (mut gate, mut world, commands) = zone();
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    assert_eq!(canary.host, host(1));
    world.complete(&canary);
    world.inputs.operator = true;
    let mut read = step(&mut gate, &mut world, Vec::new());
    for number in [3, 7] {
        assert_eq!(read.reason, Some(Reason::OperatorHold), "ahead of {number}");
        starts_again(&mut world, number, FAULT);
        read = step(&mut gate, &mut world, Vec::new());
    }
    assert_eq!((read.state, read.reason), HALTED);
}

#[test]
fn two_ends_between_a_restart_s_request_and_the_next_tick_halt_the_wave() {
    let (mut gate, mut world, commands) = zone();
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    assert_eq!(canary.host, host(1));
    world.complete(&canary);
    for number in [3, 7] {
        starts_again(&mut world, number, FAULT);
    }
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!((read.state, read.reason), HALTED);
}

#[test]
fn an_end_between_a_restart_s_admission_and_its_request_counts_nothing() {
    let (mut gate, mut world, commands) = zone();
    world.later(20);
    let canary = gate.tick(&world.observation(), commands).admitted[0];
    assert_eq!(canary.host, host(1));
    starts_again(&mut world, 3, FAULT);
    world.later(20);
    gate.tick(&world.observation(), Vec::new());
    gate.sent(canary.id);
    world.complete(&canary);
    for (number, halt) in [(7, None), (3, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, number, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "shard {number} behind the request");
    }
}

#[test]
fn an_owner_out_ahead_of_a_restart_s_request_counts_from_its_first_end_behind_its_return() {
    let (mut gate, mut world, commands) = zone();
    let struck = [3, 7];
    world.later(20);
    let canary = gate.tick(&world.observation(), commands).admitted[0];
    assert_eq!(canary.host, host(1));
    for number in struck {
        Shape::Starting.leaves(&mut world, shard(number));
    }
    world.later(20);
    gate.tick(&world.observation(), Vec::new());
    gate.sent(canary.id);
    world.complete(&canary);
    for serving in [Serving::Recovering, Serving::Serving] {
        for number in struck {
            starts_again(&mut world, number, FAULT);
            let entry = world.entries.get_mut(&shard(number)).unwrap();
            entry.serving = Some(serving);
        }
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{serving:?}");
    }
    for (number, halt) in [(3, None), (7, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, number, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "shard {number} behind its return");
    }
}

#[test]
fn an_unsent_restart_on_a_host_that_restarted_already_leaves_the_count_beside_that_host_running() {
    let (mut gate, mut world, commands) = zone();
    let canary = step(&mut gate, &mut world, commands).admitted[0];
    world.complete(&canary);
    world.later(20);
    let second = gate.tick(&world.observation(), Vec::new()).admitted;
    assert_eq!(second.len(), 1);
    assert_eq!((second[0].host, second[0].shard.0), (host(1), shard(5)));
    starts_again(&mut world, 3, FAULT);
    world.unreported.push(shard(3));
    world.later(20);
    gate.tick(&world.observation(), Vec::new());
    world.unreported.clear();
    starts_again(&mut world, 7, FAULT);
    let read = step(&mut gate, &mut world, Vec::new());
    assert_eq!((read.state, read.reason), HALTED);
}

#[test]
fn a_gate_that_takes_the_record_keeps_a_neighbour_s_end_and_one_over_the_log_reads_the_next_two() {
    for handed in [true, false] {
        let (mut gate, mut world, commands) = zone();
        let log = restarted(&mut gate, &mut world, commands, 3);
        starts_again(&mut world, 3, FAULT);
        step(&mut gate, &mut world, Vec::new());
        let mut next = Gate::new(bounds());
        let record = handed.then(|| gate.handover());
        next.rebuild(log, [], record, world.now_us).unwrap();
        let renewed = renewal(A, release(1, NEW), 1);
        let taken = step(&mut next, &mut world, vec![renewed]);
        assert_eq!(taken.decisions, [Decision::Accepted], "handed {handed}");
        step(&mut next, &mut world, Vec::new());
        assert_eq!(next.halt(), None, "handed {handed}");
        for (number, halts) in [(4, handed), (3, true)] {
            starts_again(&mut world, number, FAULT);
            step(&mut next, &mut world, Vec::new());
            let halt = halts.then_some(Reason::OwnerEnded);
            assert_eq!(next.halt(), halt, "handed {handed}: shard {number}");
        }
    }
}

#[test]
fn a_resume_sets_the_ends_beside_back_and_counts_none_of_them_again() {
    let (mut gate, mut world, commands) = zone();
    restarted(&mut gate, &mut world, commands, 3);
    for (number, halt) in [(3, None), (4, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, number, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "shard {number}");
    }
    for commands in [vec![resumption()], Vec::new()] {
        step(&mut gate, &mut world, commands);
        assert_eq!(gate.halt(), None);
    }
    for (number, halt) in [(4, None), (3, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, number, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "shard {number} behind the resume");
    }
}

/// Every host starts on the build that `command` leaves, and hosts 1 and 2 have returned to its target.
fn returned(command: Command) -> (Gate, World) {
    let (mut gate, mut world, _) = zone();
    for hosted in world.hosts.values_mut() {
        hosted.digest = Some(NEW);
    }
    let mut commands = vec![command];
    for _ in 0..3 {
        let admitted = step(&mut gate, &mut world, std::mem::take(&mut commands)).admitted;
        world.complete(&admitted[0]);
        world.hosts.get_mut(&admitted[0].host).unwrap().digest = Some(OLD);
    }
    step(&mut gate, &mut world, commands);
    (gate, world)
}

#[test]
fn under_a_rollback_an_end_counts_only_where_the_owner_and_its_standby_both_run_the_target() {
    let (own, beside) = ([1, 2], [3, 4]);
    let back = || rollback(A, release(2, OLD));
    type History<'a> = (&'a str, Command, &'a [u64], [u32; 2], bool);
    let histories: [History; 6] = [
        ("own, beside the build", back(), &[], own, false),
        ("own, beside one of each", back(), &[3], own, false),
        ("own, beside the target", back(), &[3, 4], own, true),
        ("owners on the build", back(), &[], beside, false),
        ("owners on the target", back(), &[3, 4], beside, true),
        ("a start", start(A, release(2, OLD)), &[], own, true),
    ];
    for (name, command, back, ends, halts) in histories {
        let (mut gate, mut world) = returned(command);
        for &number in back {
            world.hosts.get_mut(&host(number)).unwrap().digest = Some(OLD);
        }
        for number in ends {
            assert_eq!(gate.halt(), None, "{name}: ahead of shard {number}");
            starts_again(&mut world, number, FAULT);
            step(&mut gate, &mut world, Vec::new());
        }
        let halt = halts.then_some(Reason::OwnerEnded);
        assert_eq!(gate.halt(), halt, "{name}");
        if halts {
            continue;
        }
        for number in [3, 4] {
            world.hosts.get_mut(&host(number)).unwrap().digest = Some(OLD);
        }
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{name}: the same ends once all returned");
        for number in ends {
            starts_again(&mut world, number, FAULT);
            step(&mut gate, &mut world, Vec::new());
        }
        assert_eq!(
            gate.halt(),
            Some(Reason::OwnerEnded),
            "{name}: the next ends"
        );
    }
}
