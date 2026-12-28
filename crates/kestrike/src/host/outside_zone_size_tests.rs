//! Counts, over real agents on the simulated network, the detector windows from a lost owner's last heartbeat to
//! each standby's first takeover witness, by the zone's hosts and partitions and by the peers that are down.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::agent::tests::record;
use super::agent_hosts_tests::{H, Hosts, Q, watch_bounds};
use crate::failover::arbiter::Partition;
use crate::failover::detect::host::WatchBounds;
use crate::failover::records::Host;
use crate::failover::sim::host;
use crate::storage::seeded::SplitMix64;

/// The time the earlier losses fall at, and the time the owner is lost at, before its phase.
const EARLY: u64 = 10 * H;
const LOST: u64 = 30 * H;
/// The windows a run waits for a witness behind the owner's loss, where its row names no other count.
const WAIT: u64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Named {
    /// Every host owns a shard, the down ones among them, so each agent tracks every host.
    All,
    /// No record names a down peer: the loop has moved its roles and the directory still lists it.
    Moved,
}

#[derive(Debug, Clone)]
pub(super) struct Run {
    pub(super) hosts: u64,
    pub(super) partitions: u64,
    pub(super) owner: u64,
    pub(super) down: Vec<u64>,
    /// Whether the peers go down with the owner and not 20 windows ahead of it.
    pub(super) together: bool,
    pub(super) named: Named,
    pub(super) phase: u64,
    /// The share of probe messages the network drops, in thousandths, drawn from `seed`.
    pub(super) dropped: u64,
    pub(super) seed: u64,
    pub(super) wait: u64,
}

fn bounds(hosts: u64) -> WatchBounds {
    let mut bounds = watch_bounds();
    bounds.detect.hosts = hosts as usize;
    bounds.shards = 4 * hosts as usize;
    bounds
}

pub(super) fn partition(run: &Run, h: u64) -> u64 {
    (h - 1) % run.partitions
}

/// The windows from the owner's last heartbeat to each live standby's first witness, rounded up; `None` for a
/// standby with no witness in `run.wait` windows.
pub(super) fn windows(run: &Run) -> Vec<(u64, Option<u64>)> {
    let placement: Vec<(Host, Partition)> = (1..=run.hosts)
        .map(|h| (host(h), Partition(partition(run, h) as u32)))
        .collect();
    let apart = |a: u64, b: u64| partition(run, a) != partition(run, b);
    let down = |h: u64| run.down.contains(&h);
    let standbys: Vec<u64> = (1..=run.hosts)
        .filter(|&h| apart(h, run.owner) && !down(h))
        .collect();
    let mut records = Vec::new();
    for &standby in &standbys {
        records.push(record(records.len() as u32 + 1, run.owner, Some(standby)));
    }
    for h in (1..=run.hosts).filter(|&h| h != run.owner) {
        if run.named == Named::Moved && down(h) {
            continue;
        }
        let live = |s: &u64| apart(*s, h) && *s != run.owner && !down(*s);
        let next = (1..run.hosts)
            .map(|by| (h - 1 + by) % run.hosts + 1)
            .find(live);
        records.push(record(records.len() as u32 + 1, h, next));
    }
    let mut hosts = Hosts::placed(&placement, records, bounds(run.hosts));
    let last = Rc::new(Cell::new(0u64));
    let (seen, owner) = (last.clone(), run.owner as usize - 1);
    let (mut draws, dropped) = (SplitMix64::new(run.seed), run.dropped);
    hosts.delivery_delays = Box::new(move |sent| {
        if !sent.probe && sent.from == owner {
            seen.set(sent.at);
        }
        match sent.probe && dropped > 0 && draws.below(1000) < dropped {
            true => Vec::new(),
            false => vec![0],
        }
    });
    let at = LOST + run.phase * Q;
    if !run.together {
        hosts.run_until(EARLY);
        run.down
            .iter()
            .for_each(|&h| hosts.nodes[h as usize - 1].stopped = true);
    }
    hosts.run_until(at);
    run.down
        .iter()
        .for_each(|&h| hosts.nodes[h as usize - 1].stopped = true);
    hosts.nodes[owner].stopped = true;
    let early = hosts
        .witnesses
        .iter()
        .filter(|w| w.owner == host(run.owner))
        .count();
    assert_eq!(early, 0, "a witness ahead of the loss: {run:?}");
    hosts.run_until(at + run.wait * H);
    let first = |standby: u64| {
        let mine = (hosts.witnesses.iter())
            .filter(|w| w.owner == host(run.owner) && w.observer == standby as usize - 1);
        mine.map(|w| (w.at - last.get()).div_ceil(H)).min()
    };
    standbys
        .iter()
        .map(|&standby| (standby, first(standby)))
        .collect()
}

/// The windows of a run set: a count for each number of windows, `None` for no witness.
pub(super) type Counts = BTreeMap<Option<u64>, u64>;

pub(super) fn sweep(runs: &[Run]) -> (Counts, Vec<(Run, u64, Option<u64>)>) {
    let next = AtomicUsize::new(0);
    let all = Mutex::new((Counts::new(), Vec::new()));
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(run) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let read = windows(run);
                    let mut all = all.lock().unwrap();
                    for (standby, count) in read {
                        *all.0.entry(count).or_default() += 1;
                        all.1.push((run.clone(), standby, count));
                    }
                }
            });
        }
    });
    all.into_inner().unwrap()
}

/// The best, the median and the worst count, `never` where some standby has no witness.
pub(super) fn line(counts: &Counts) -> String {
    let named: Vec<(u64, u64)> = counts
        .iter()
        .filter_map(|(k, n)| Some(((*k)?, *n)))
        .collect();
    let never = counts.get(&None).copied().unwrap_or(0);
    let total: u64 = named.iter().map(|(_, n)| n).sum::<u64>() + never;
    let at = |rank: u64| {
        let mut passed = 0;
        for (k, n) in &named {
            passed += n;
            if passed > rank {
                return k.to_string();
            }
        }
        "never".to_owned()
    };
    format!(
        "best {}\tmid {}\tworst {}\tstandbys {total}\tnever {never}\t{named:?}",
        at(0),
        at(total.saturating_sub(1) / 2),
        at(total.saturating_sub(1))
    )
}

pub(super) fn print(text: &str) {
    let mut out = std::io::stderr().lock();
    writeln!(out, "{text}").unwrap();
}

const HOSTS: [u64; 6] = [8, 12, 16, 24, 32, 48];
const PARTITIONS: [u64; 3] = [4, 6, 8];

fn base(hosts: u64, partitions: u64) -> Run {
    Run {
        hosts,
        partitions,
        owner: 1,
        down: Vec::new(),
        together: false,
        named: Named::All,
        phase: 0,
        dropped: 0,
        seed: 1,
        wait: WAIT,
    }
}

/// The hosts outside the owner's partition.
fn outside(run: &Run) -> Vec<u64> {
    let apart = |h: &u64| partition(run, *h) != partition(run, run.owner);
    (1..=run.hosts).filter(apart).collect()
}

/// Every owner at every phase of its window.
fn placed(hosts: u64, partitions: u64) -> Vec<Run> {
    let owners = (1..=hosts).flat_map(|owner| (0..4).map(move |phase| (owner, phase)));
    owners
        .map(|(owner, phase)| Run {
            owner,
            phase,
            seed: owner * 8 + phase + 1,
            ..base(hosts, partitions)
        })
        .collect()
}

/// `count` distinct members of `from`, drawn.
fn drawn(draws: &mut SplitMix64, from: &[u64], count: usize) -> Vec<u64> {
    let mut left = from.to_vec();
    let mut taken: Vec<u64> = (0..count)
        .map(|_| left.swap_remove(draws.below(left.len() as u64) as usize))
        .collect();
    taken.sort_unstable();
    taken
}

/// `lot` runs, each with an owner, a phase and `count` down peers outside the owner's partition drawn from `seed`.
fn by_lot(hosts: u64, partitions: u64, count: usize, lot: usize, seed: u64) -> Vec<Run> {
    let mut draws = SplitMix64::new(seed);
    (0..lot)
        .map(|_| {
            let mut run = base(hosts, partitions);
            run.owner = 1 + draws.below(hosts);
            run.phase = draws.below(4);
            run.down = drawn(&mut draws, &outside(&run), count);
            run.seed = draws.next_u64();
            run
        })
        .collect()
}

fn report(name: &str, runs: &[Run]) {
    let begun = std::time::Instant::now();
    let (counts, _) = sweep(runs);
    let (hosts, partitions) = (runs[0].hosts, runs[0].partitions);
    let took = begun.elapsed().as_millis();
    print(&format!(
        "ROW\t{name}\thosts {hosts}\tpartitions {partitions}\truns {}\t{}\t{took} ms",
        runs.len(),
        line(&counts)
    ));
}

#[test]
fn outside_votes_with_every_peer_up() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for partitions in PARTITIONS {
        for hosts in HOSTS {
            report("all up", &placed(hosts, partitions));
        }
    }
}

/// Every owner at every phase, with the other hosts of a partition down: its own where `own`, and each other
/// partition in turn where not.
fn partitioned(hosts: u64, partitions: u64, own: bool) -> Vec<Run> {
    let mut runs = Vec::new();
    for run in placed(hosts, partitions) {
        let mine = partition(&run, run.owner);
        for lost in (0..partitions).filter(|&lost| (lost == mine) == own) {
            let member = |h: &u64| partition(&run, *h) == lost && *h != run.owner;
            runs.push(Run {
                down: (1..=hosts).filter(member).collect(),
                together: own,
                ..run.clone()
            });
        }
    }
    runs
}

/// Every owner at every phase with every set of `count` down peers outside its partition.
fn every_set(hosts: u64, partitions: u64, count: usize) -> Vec<Run> {
    fn choose(from: &[u64], count: usize, held: &mut Vec<u64>, out: &mut Vec<Vec<u64>>) {
        if count == 0 {
            return out.push(held.clone());
        }
        for at in 0..from.len() {
            held.push(from[at]);
            choose(&from[at + 1..], count - 1, held, out);
            held.pop();
        }
    }
    let mut runs = Vec::new();
    for run in placed(hosts, partitions) {
        let mut sets = Vec::new();
        choose(&outside(&run), count, &mut Vec::new(), &mut sets);
        runs.extend(sets.into_iter().map(|down| Run {
            down,
            ..run.clone()
        }));
    }
    runs
}

/// Runs each row of the file that `OZS_ROWS` names: `kind hosts partitions count named together lot seed dropped
/// wait`, where `lot` 0 takes every set of `count` down peers and any other number draws that many runs.
#[test]
fn outside_votes_of_the_rows() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let path = std::env::var("OZS_ROWS").expect("OZS_ROWS names the rows");
    let rows = std::fs::read_to_string(path).unwrap();
    for row in rows
        .lines()
        .filter(|row| !row.is_empty() && !row.starts_with('#'))
    {
        let words: Vec<&str> = row.split_whitespace().collect();
        let [
            kind,
            hosts,
            partitions,
            count,
            named,
            together,
            lot,
            seed,
            dropped,
            wait,
        ] = words[..]
        else {
            panic!("a row of ten words: {row}");
        };
        let number = |word: &str| word.parse::<u64>().unwrap();
        let (hosts, partitions) = (number(hosts), number(partitions));
        let (count, lot, seed) = (number(count) as usize, number(lot) as usize, number(seed));
        let mut runs = match kind {
            "up" => placed(hosts, partitions),
            "own" => partitioned(hosts, partitions, true),
            "other" => partitioned(hosts, partitions, false),
            "peers" if lot == 0 => every_set(hosts, partitions, count),
            "peers" => by_lot(hosts, partitions, count, lot, seed),
            _ => panic!("no kind {kind}"),
        };
        for run in &mut runs {
            run.named = match named {
                "all" => Named::All,
                "moved" => Named::Moved,
                _ => panic!("no naming {named}"),
            };
            run.together = together == "together";
            (run.dropped, run.wait) = (number(dropped), number(wait));
        }
        report(row, &runs);
    }
}

fn taken_over_behind_a_lost_partition(hosts: u64, partitions: u64) {
    let mut runs = partitioned(hosts, partitions, true);
    runs.iter_mut().for_each(|run| run.wait = 600);
    let (counts, _) = sweep(&runs);
    assert_eq!(counts.get(&None), None, "{}", line(&counts));
}

#[test]
fn outside_each_shard_of_a_lost_partition_of_two_gets_its_nomination() {
    taken_over_behind_a_lost_partition(8, 4);
}

#[test]
fn outside_each_shard_of_a_lost_partition_of_three_gets_its_nomination() {
    taken_over_behind_a_lost_partition(12, 4);
}
