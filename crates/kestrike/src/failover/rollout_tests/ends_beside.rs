use super::owner_ends::{FAULT, HALTED, Rise, restarted, starts_again, step, wave};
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
