//! Counts the rounds a lost host's shards stand with no serving owner, and those of a lost partition, by the zone's
//! hosts, partitions and shards, over the owners' fleet with one zone loop.

use super::faults::{Action, Episode, Trigger};
use super::host_tests::{played_rerunning, taken};
use super::topology::Placing;
use super::*;

const CRASHED: u64 = 131;

/// A settling fleet of the drawn layout, which puts host `j` in partition `j % partitions`; `None` where the
/// fixture refuses the shape.
fn settling(root: u64, partitions: u32, hosts: u32, shards: u32) -> Option<Config> {
    let mut config = Config::settle(root);
    config.shape = Shape {
        placing: Placing::Drawn,
        partitions,
        hosts,
        shards,
        cap: shards as u16,
        ..config.shape
    };
    let admitted = config.shape.check().is_ok() && config.scenario.admits(&config.shape).is_ok();
    admitted.then_some(config)
}

/// The run of `config` in which the hosts `lost` crash together, and the shards those hosts own at its start.
fn crashed(config: &Config, lost: &[usize]) -> (Report, usize) {
    struck(config, lost, Action::Crash)
}

/// [`crashed`] with another fault in the place of the crash.
fn struck(config: &Config, lost: &[usize], action: Action) -> (Report, usize) {
    let crash = Episode {
        trigger: Trigger::AtTime(CRASHED),
        scope: lost.to_vec(),
        action,
        heal: None,
    };
    let report = played_rerunning(config, vec![crash], None).expect("a run inside the limits");
    let gone = |record: &ShardRecord| {
        (lost.iter()).any(|&at| config.shape.host_of(at) == Some(record.owner))
    };
    let first = report.evidence.histories.iter();
    let owned = first.filter(|(_, history)| history.first().is_some_and(gone));
    let owned = owned.count();
    (report, owned)
}

fn line(config: &Config, lost: &[usize]) -> String {
    line_under(config, lost, Action::Crash)
}

fn line_under(config: &Config, lost: &[usize], action: Action) -> String {
    let (report, owned) = struck(config, lost, action);
    let taken = taken(&report);
    let mut waits: Vec<u64> = Vec::new();
    for (shard, _) in &taken {
        let sweeps = report.hosts.sweeps.iter();
        let first = sweeps.filter(|(of, from, _)| of == shard && *from > CRASHED);
        waits.extend(first.map(|(_, from, _)| from - CRASHED).min());
    }
    waits.sort_unstable();
    let acquired = report.hosts.takeovers.iter();
    let acquired = acquired.filter(|attempt| attempt.refused.is_none());
    let mut acquired: Vec<u64> = acquired
        .map(|attempt| attempt.round.saturating_sub(CRASHED))
        .collect();
    acquired.sort_unstable();
    let failures: Vec<String> = report
        .failures()
        .map(|failed| format!("{failed:?}"))
        .collect();
    let mut blockers: Vec<String> = (report.recon.blockers.iter())
        .map(|(_, shard, blocker, _)| format!("{shard} {blocker:?}"))
        .collect();
    blockers.sort_unstable();
    blockers.dedup();
    let shape = config.shape;
    format!(
        "FLEET\troot {}\tpartitions {}\thosts {}\tshards {}\tlost {}\towned {owned}\ttaken {}\tacquired {acquired:?}\tfirst get {waits:?}\tof {} rounds\tnominations {}\tblockers {blockers:?}\tfailures {failures:?}",
        config.root,
        shape.partitions,
        shape.hosts,
        shape.shards,
        lost.len(),
        taken.len(),
        report.rounds,
        report.hosts.nominations,
    )
}

/// The members of partition 0 in the drawn layout.
fn first_partition(partitions: u32, hosts: u32) -> Vec<usize> {
    (0..hosts as usize).step_by(partitions as usize).collect()
}

#[test]
fn outside_rounds_with_no_owner_of_one_lost_host_by_size() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let shapes = [
        (4, 8, 8),
        (4, 8, 16),
        (4, 12, 12),
        (4, 12, 24),
        (6, 12, 12),
        (6, 12, 24),
        (4, 13, 13),
        (4, 16, 16),
    ];
    for root in 1..=3 {
        for (partitions, hosts, shards) in shapes {
            match settling(root, partitions, hosts, shards) {
                Some(config) => eprintln!("{}", line(&config, &[0])),
                None => eprintln!("FLEET\tpartitions {partitions}\thosts {hosts}\trefused"),
            }
        }
    }
}

#[test]
fn outside_rounds_with_no_owner_of_one_lost_partition_by_size() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for root in 1..=3 {
        for (partitions, hosts) in [(4, 8), (6, 12), (4, 12), (4, 11)] {
            let config = settling(root, partitions, hosts, hosts).expect("a shape of the fixture");
            eprintln!("{}", line(&config, &first_partition(partitions, hosts)));
        }
    }
}

fn each_shard_of_a_lost_partition_is_taken_over(partitions: u32, hosts: u32) {
    for root in 1..=3 {
        let config = settling(root, partitions, hosts, hosts).expect("a shape of the fixture");
        let lost = first_partition(partitions, hosts);
        let (report, owned) = crashed(&config, &lost);
        assert_eq!(owned, lost.len(), "each host owns a shard");
        assert_eq!(taken(&report).len(), owned, "{}", report.summary());
    }
}

#[test]
fn outside_the_fleet_takes_over_each_shard_of_a_lost_partition_of_two() {
    each_shard_of_a_lost_partition_is_taken_over(4, 8);
}

#[test]
fn outside_the_fleet_takes_over_each_shard_of_a_lost_partition_of_three() {
    each_shard_of_a_lost_partition_is_taken_over(4, 12);
}

/// The lost partitions again, with the self-suspicion count of each trial in every agent of the fleet.
#[test]
fn outside_rounds_with_no_owner_of_one_lost_partition_by_trial() {
    use crate::failover::detect::tests::{Suspects, Trial, set_trial};
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for suspects in [Suspects::Count(3), Suspects::Largest, Suspects::Capped(2)] {
        let brake = Some(3);
        for root in 1..=3 {
            for (partitions, hosts) in [(4, 8), (4, 11), (4, 12)] {
                set_trial(Some(Trial { suspects, brake }));
                let config = settling(root, partitions, hosts, hosts).expect("a shape");
                let read = line(&config, &first_partition(partitions, hosts));
                set_trial(None);
                eprintln!("{suspects:?}\t{read}");
            }
        }
    }
}

/// A partition whose hosts run and reach the store, with no datagram to or from any other host, under each trial.
#[test]
fn outside_owners_moved_by_a_cut_partition_by_trial() {
    use crate::failover::detect::tests::{Suspects, Trial, set_trial};
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for suspects in [Suspects::Count(3), Suspects::Largest, Suspects::Capped(2)] {
        let brake = Some(3);
        for root in 1..=3 {
            for (partitions, hosts) in [(4, 8), (4, 12)] {
                set_trial(Some(Trial { suspects, brake }));
                let config = settling(root, partitions, hosts, hosts).expect("a shape");
                let cut = first_partition(partitions, hosts);
                let read = line_under(&config, &cut, Action::Partition);
                set_trial(None);
                eprintln!("{suspects:?}\t{read}");
            }
        }
    }
}
