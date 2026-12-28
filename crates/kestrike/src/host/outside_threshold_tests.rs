//! Trials of the self-suspicion threshold over real agents on the simulated network: the shipped count, two larger
//! counts, a count that follows the largest partition, and a count to which one partition adds two suspects at most.
//! Each trial runs a lost partition, a lost host, an observer or a group cut off, owners that declare together, and
//! a directory that changes while a partition is down.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::agent::tests::{directory_stated, host_key, record};
use super::agent_hosts_tests::{H, Hosts, Q, watch_bounds};
use super::outside_zone_size_tests::{Counts, line, print};
use crate::failover::arbiter::Partition;
use crate::failover::detect::tests::{Suspects, Trial, set_retired, set_trial};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::sim::host;
use crate::storage::seeded::SplitMix64;

const AT: u64 = 30;
const WAIT: u64 = 40;

pub(super) const SHIPPED: Trial = counted(3);
const FOUR: Trial = counted(4);
const FIVE: Trial = counted(5);
const LARGEST: Trial = Trial {
    suspects: Suspects::Largest,
    brake: None,
};
const LARGEST_BRAKE_3: Trial = Trial {
    suspects: Suspects::Largest,
    brake: Some(3),
};
pub(super) const CAPPED: Trial = Trial {
    suspects: Suspects::Capped(2),
    brake: None,
};
/// No observer suspects itself.
const OUT: Trial = counted(usize::MAX);

const TRIALS: [(&str, Trial); 5] = [
    ("3", SHIPPED),
    ("4", FOUR),
    ("5", FIVE),
    ("largest+1", LARGEST),
    ("capped", CAPPED),
];

const fn counted(count: usize) -> Trial {
    Trial {
        suspects: Suspects::Count(count),
        brake: None,
    }
}

/// The hosts of each partition, by the partition.
type Sizes = &'static [u64];

const SHAPES: [Sizes; 7] = [
    &[2, 2, 2, 2],
    &[2, 2, 2, 2, 2, 2],
    &[2, 2, 2, 2, 2, 2, 2, 2],
    &[3, 3, 3, 3],
    &[4, 4, 4, 4],
    &[4, 4, 4, 4, 4, 4],
    &[3, 3, 3, 3, 3, 3, 3, 3],
];

#[derive(Debug, Clone)]
enum Fault {
    /// The hosts stop together.
    Lost(Vec<u64>),
    /// No datagram passes between the group and the other hosts, and each side hears itself.
    Cut(Vec<u64>),
    /// The owners' processes hold, each from its own number of windows behind the first.
    Held(Vec<(u64, u64)>),
}

#[derive(Debug, Clone)]
struct Case {
    sizes: Sizes,
    fault: Fault,
    /// The hosts that stop 20 windows ahead of the fault.
    early: Vec<u64>,
    trial: Trial,
    phase: u64,
    /// The hosts the first directory leaves out.
    later: Vec<u64>,
    /// The window behind the fault from which on every host reads a second directory, which lists `later` as active
    /// and these hosts as retired.
    relisted: Option<(u64, Vec<u64>)>,
    /// The windows behind a cut after which datagrams pass again.
    heals: Option<u64>,
}

/// One standby's witnesses of one owner: the windows from the fault to the first, and to the last.
#[derive(Debug, Clone, Copy)]
struct Seen {
    first: u64,
    last: u64,
}

/// The hosts are numbered across the partitions first, so neighbours stand in different ones.
fn placement(sizes: Sizes) -> Vec<(Host, Partition)> {
    let mut placed = Vec::new();
    for row in 0..sizes.iter().copied().max().unwrap() {
        for (at, _) in sizes.iter().enumerate().filter(|(_, size)| row < **size) {
            placed.push((host(placed.len() as u64 + 1), Partition(at as u32)));
        }
    }
    placed
}

fn members(sizes: Sizes, partition: usize) -> Vec<u64> {
    let placed = placement(sizes);
    let of = placed.iter().filter(|(_, at)| at.0 as usize == partition);
    of.map(|(h, _)| h.get()).collect()
}

/// A shard of each owner for each standby outside its partition, or for `most` of them where the zone has more than
/// 16 hosts: the nearest behind the owner in host order.
fn records(sizes: Sizes, without: &[u64]) -> Vec<ShardRecord> {
    let placed = placement(sizes);
    let most = if placed.len() > 16 { 7 } else { placed.len() };
    let mut records = Vec::new();
    for (at, &(owner, mine)) in placed.iter().enumerate() {
        let others = (1..placed.len()).map(|by| placed[(at + by) % placed.len()]);
        let apart = others.filter(|&(h, p)| p != mine && !without.contains(&h.get()));
        for (standby, _) in apart.take(most) {
            if !without.contains(&owner.get()) {
                let number = records.len() as u32 + 1;
                records.push(record(number, owner.get(), Some(standby.get())));
            }
        }
    }
    records
}

fn seen(case: &Case) -> BTreeMap<(u64, u64), Seen> {
    set_trial(Some(case.trial));
    let placed = placement(case.sizes);
    let records = records(case.sizes, &case.later);
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (placed.len(), records.len());
    let mut hosts = Hosts::placed(&placed, records, bounds);
    let listed: Vec<(Host, Partition)> = (placed.iter().copied())
        .filter(|(h, _)| !case.later.contains(&h.get()))
        .collect();
    hosts.relist(directory_stated(1, (&listed, &[]), &[], host_key, host_key));
    let at = AT * H + case.phase * Q;
    if let Fault::Cut(group) = &case.fault {
        let group: BTreeSet<usize> = group.iter().map(|h| *h as usize - 1).collect();
        let heals = case.heals;
        hosts.delivery_delays = Box::new(move |sent| {
            let parted = group.contains(&sent.from) != group.contains(&sent.to);
            let parted = parted && heals.is_none_or(|heals| sent.at < at + heals * H);
            if sent.at >= at && parted {
                Vec::new()
            } else {
                vec![0]
            }
        });
    }
    if let Fault::Held(owners) = &case.fault {
        for &(h, behind) in owners {
            hosts.nodes[h as usize - 1].held_from = Some(at + behind * H);
        }
    }
    hosts.run_until((AT - 20) * H);
    case.early
        .iter()
        .for_each(|&h| hosts.nodes[h as usize - 1].stopped = true);
    hosts.run_until(at);
    let early = hosts
        .witnesses
        .iter()
        .filter(|w| !case.early.contains(&w.owner.get()));
    assert_eq!(early.count(), 0, "a witness ahead of the fault: {case:?}");
    if let Fault::Lost(lost) = &case.fault {
        lost.iter()
            .for_each(|&h| hosts.nodes[h as usize - 1].stopped = true);
    }
    if let Some((behind, retired)) = &case.relisted {
        hosts.run_until(at + behind * H);
        hosts.relist(directory_stated(
            2,
            (&placed, &[]),
            retired,
            host_key,
            host_key,
        ));
        set_retired(retired.iter().copied().map(host).collect());
    }
    hosts.run_until(at + WAIT * H);
    set_trial(None);
    set_retired(Vec::new());
    let mut seen = BTreeMap::new();
    for witness in hosts.witnesses.iter().filter(|w| w.at >= at) {
        let window = (witness.at - at).div_ceil(H);
        let key = (witness.observer as u64 + 1, witness.owner.get());
        let entry = seen.entry(key).or_insert(Seen {
            first: window,
            last: window,
        });
        entry.last = window;
    }
    seen
}

fn across<R: Send>(cases: &[Case], read: impl Fn(&Case) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = read(case);
                    all.lock().unwrap().push(result);
                }
            });
        }
    });
    all.into_inner().unwrap()
}

fn name(sizes: Sizes) -> String {
    let words: Vec<String> = sizes.iter().map(u64::to_string).collect();
    words.join("/")
}

fn case(sizes: Sizes, fault: Fault, trial: Trial, phase: u64) -> Case {
    Case {
        sizes,
        fault,
        early: Vec::new(),
        trial,
        phase,
        later: Vec::new(),
        relisted: None,
        heals: None,
    }
}

/// The windows from the fault to the first witness of each owner in `gone`, over the standbys that run, and the
/// pairs that still have a witness in the run's last three windows.
fn takeovers(case: &Case, gone: &[u64]) -> (Counts, u64) {
    let seen = seen(case);
    let down = |h: u64| gone.contains(&h) || case.early.contains(&h);
    let mut counts = Counts::new();
    let mut standing = 0;
    for record in records(case.sizes, &case.later) {
        let (owner, standby) = (record.owner.get(), record.standby.unwrap().get());
        if gone.contains(&owner) && !down(standby) {
            let pair = seen.get(&(standby, owner));
            *counts.entry(pair.map(|pair| pair.first)).or_default() += 1;
            standing += u64::from(pair.is_some_and(|pair| pair.last + 3 >= WAIT));
        }
    }
    (counts, standing)
}

fn print_takeovers(row: &str, sizes: Sizes, trial: &str, cases: &[(Case, Vec<u64>)]) {
    let gone: Vec<Vec<u64>> = cases.iter().map(|(_, gone)| gone.clone()).collect();
    let only: Vec<Case> = cases.iter().map(|(case, _)| case.clone()).collect();
    let indexed: Vec<(usize, Case)> = only.into_iter().enumerate().collect();
    let next = AtomicUsize::new(0);
    let all = Mutex::new((Counts::new(), 0));
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((at, case)) = indexed.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (counts, standing) = takeovers(case, &gone[*at]);
                    let mut all = all.lock().unwrap();
                    for (windows, count) in counts {
                        *all.0.entry(windows).or_default() += count;
                    }
                    all.1 += standing;
                }
            });
        }
    });
    let (counts, standing) = all.into_inner().unwrap();
    print(&format!(
        "TRIAL\t{row}\t{}\tthreshold {trial}\truns {}\t{}\tstanding at the end {standing}",
        name(sizes),
        cases.len(),
        line(&counts)
    ));
}

const PHASES: std::ops::Range<u64> = 0..4;

fn everyone(sizes: Sizes) -> Vec<u64> {
    (1..=sizes.iter().sum::<u64>()).collect()
}

fn lost(sizes: Sizes, gone: Vec<u64>, trial: Trial, phase: u64) -> (Case, Vec<u64>) {
    (case(sizes, Fault::Lost(gone.clone()), trial, phase), gone)
}

/// `count` hosts of `count` partitions, drawn.
fn spread(draws: &mut SplitMix64, sizes: Sizes, count: usize) -> Vec<u64> {
    let mut left: Vec<usize> = (0..sizes.len()).collect();
    let mut taken = Vec::new();
    for _ in 0..count {
        let partition = left.swap_remove(draws.below(left.len() as u64) as usize);
        let of = members(sizes, partition);
        taken.push(of[draws.below(of.len() as u64) as usize]);
    }
    taken
}

#[test]
fn outside_threshold_trials_of_a_loss() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for sizes in SHAPES {
        let partitions = 0..sizes.len();
        for (name, trial) in TRIALS {
            let whole = |phase| {
                let partitions = partitions.clone();
                partitions.map(move |p| lost(sizes, members(sizes, p), trial, phase))
            };
            let cases: Vec<_> = PHASES.flat_map(whole).collect();
            print_takeovers("lost partition", sizes, name, &cases);
            let one = |phase| {
                let hosts = everyone(sizes).into_iter();
                hosts.map(move |h| lost(sizes, vec![h], trial, phase))
            };
            let cases: Vec<_> = PHASES.flat_map(one).collect();
            print_takeovers("lost host", sizes, name, &cases);
            let mut cases = Vec::new();
            for p in partitions.clone() {
                let gone = members(sizes, p);
                for other in everyone(sizes).into_iter().filter(|h| !gone.contains(h)) {
                    let (case, gone) = lost(sizes, gone.clone(), trial, other % 4);
                    let early = vec![other];
                    cases.push((Case { early, ..case }, gone));
                }
            }
            print_takeovers("lost partition beside one down", sizes, name, &cases);
            for count in 2..=sizes.len().min(5) {
                let mut draws = SplitMix64::new(17 + count as u64);
                let drawn =
                    (0..64).map(|at| lost(sizes, spread(&mut draws, sizes, count), trial, at % 4));
                let cases: Vec<_> = drawn.collect();
                print_takeovers(
                    &format!("{count} hosts of {count} partitions"),
                    sizes,
                    name,
                    &cases,
                );
            }
        }
    }
}

/// The owners that each side of a cut nominates, all of them alive: the most and the least of a run, and the runs in
/// which the smaller side nominates one.
fn print_cut(row: &str, sizes: Sizes, trial: &str, cases: &[Case]) {
    let read = across(cases, |case| {
        let Fault::Cut(group) = &case.fault else {
            panic!("a cut")
        };
        let seen = seen(case);
        let nominated = |inside: bool| {
            let by = seen.keys().filter(|(by, _)| group.contains(by) == inside);
            by.map(|(_, owner)| *owner).collect::<BTreeSet<u64>>().len()
        };
        (nominated(true), nominated(false))
    });
    let ends = |side: fn(&(usize, usize)) -> usize| {
        let of = || read.iter().map(side);
        (of().min().unwrap(), of().max().unwrap())
    };
    let ((inner_least, inner_most), (outer_least, outer_most)) = (ends(|r| r.0), ends(|r| r.1));
    print(&format!(
        "CUT\t{row}\t{}\tthreshold {trial}\truns {}\towners nominated by the group {inner_least}..{inner_most}\tby the rest {outer_least}..{outer_most}",
        name(sizes),
        cases.len(),
    ));
}

#[test]
fn outside_threshold_trials_of_a_cut() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    for sizes in SHAPES {
        let trials = TRIALS.into_iter().chain([("out", OUT)]);
        for (name, trial) in trials {
            let cut = |group: Vec<u64>, phase, heals| Case {
                heals,
                ..case(sizes, Fault::Cut(group), trial, phase)
            };
            for (row, heals) in [("", None), (" that heals", Some(12))] {
                let one = |phase| {
                    everyone(sizes)
                        .into_iter()
                        .map(move |h| cut(vec![h], phase, heals))
                };
                let cases: Vec<_> = PHASES.flat_map(one).collect();
                print_cut(&format!("one host{row}"), sizes, name, &cases);
                let whole = |phase| {
                    let partitions = 0..sizes.len();
                    partitions.map(move |p| cut(members(sizes, p), phase, heals))
                };
                let cases: Vec<_> = PHASES.flat_map(whole).collect();
                print_cut(&format!("one partition{row}"), sizes, name, &cases);
                let half = |phase| {
                    let first = (0..sizes.len() / 2)
                        .flat_map(|p| members(sizes, p))
                        .collect();
                    cut(first, phase, heals)
                };
                let cases: Vec<_> = PHASES.map(half).collect();
                print_cut(&format!("half the partitions{row}"), sizes, name, &cases);
                for count in 2..=sizes.len().min(5) {
                    let mut draws = SplitMix64::new(29 + count as u64);
                    let drawn =
                        (0..32).map(|at| cut(spread(&mut draws, sizes, count), at % 4, heals));
                    let cases: Vec<_> = drawn.collect();
                    let row = format!("{count} hosts of {count} partitions{row}");
                    print_cut(&row, sizes, name, &cases);
                }
            }
        }
    }
}

#[test]
fn outside_threshold_trials_of_owners_that_declare() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let trials = [
        ("3", SHIPPED),
        ("4", FOUR),
        ("5", FIVE),
        ("largest+1", LARGEST),
        ("largest+1, brake 3", LARGEST_BRAKE_3),
        ("capped", CAPPED),
    ];
    for sizes in SHAPES {
        for (name_of, trial) in trials {
            for behind in [0, 1, 2] {
                for count in 1..=6u64 {
                    let mut draws = SplitMix64::new(41 + count);
                    let cases: Vec<Case> = (0..64)
                        .map(|at| {
                            let mut left = everyone(sizes);
                            let mut owners = Vec::new();
                            for held in 0..count {
                                let pick = draws.below(left.len() as u64) as usize;
                                owners.push((left.swap_remove(pick), held * behind));
                            }
                            case(sizes, Fault::Held(owners), trial, at % 4)
                        })
                        .collect();
                    let mut moved = across(&cases, |case| {
                        let seen = seen(case);
                        seen.keys()
                            .map(|(_, owner)| *owner)
                            .collect::<BTreeSet<u64>>()
                            .len()
                    });
                    moved.sort_unstable();
                    print(&format!(
                        "HELD\t{}\tthreshold {name_of}\tspaced {behind} windows\tdeclare {count}\truns 64\towners nominated {}..{} mid {}",
                        name(sizes),
                        moved[0],
                        moved[moved.len() - 1],
                        moved[(moved.len() - 1) / 2],
                    ));
                }
            }
        }
    }
}

const GROWS_LOST: Sizes = &[4, 3, 3, 3];
const GROWS_OTHER: Sizes = &[3, 4, 3, 3];

const LISTED: Trial = Trial {
    suspects: Suspects::Listed,
    brake: None,
};

#[test]
fn outside_threshold_trials_of_uneven_and_changing_zones() {
    if std::env::var_os("OZS_COUNTS").is_none() {
        return eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    let uneven: [Sizes; 4] = [&[5, 3, 3, 3], &[4, 2, 2, 2], &[6, 3, 3, 3], &[2, 2, 2, 5]];
    let trials = [
        ("3", SHIPPED),
        ("largest+1", LARGEST),
        ("largest+1, retired left out", LISTED),
        ("capped", CAPPED),
    ];
    for sizes in uneven {
        for (name, trial) in trials {
            for p in 0..sizes.len() {
                let cases: Vec<_> = PHASES
                    .map(|phase| lost(sizes, members(sizes, p), trial, phase))
                    .collect();
                print_takeovers(&format!("lost partition {p}"), sizes, name, &cases);
            }
        }
    }
    for (name, trial) in trials {
        for (sizes, retire) in [
            (uneven[0], 1),
            (uneven[0], 2),
            (uneven[0], 4),
            (uneven[1], 2),
        ] {
            for window in [2, 4, 8, 20] {
                let gone = members(sizes, 0);
                let retired: Vec<u64> = gone[..retire].to_vec();
                let cases: Vec<_> = PHASES
                    .map(|phase| {
                        let (case, gone) = lost(sizes, gone.clone(), trial, phase);
                        let relisted = Some((window, retired.clone()));
                        (Case { relisted, ..case }, gone)
                    })
                    .collect();
                let row = format!("{retire} of the lost retired at window {window}");
                print_takeovers(&row, sizes, name, &cases);
            }
        }
        for (sizes, grows) in [(GROWS_LOST, 0), (GROWS_OTHER, 1)] {
            for window in [2, 4, 8, 20] {
                let later = vec![*members(sizes, grows).last().unwrap()];
                let gone: Vec<u64> = members(sizes, 0);
                let gone: Vec<u64> = gone.into_iter().filter(|h| !later.contains(h)).collect();
                let cases: Vec<_> = PHASES
                    .map(|phase| {
                        let (case, gone) = lost(sizes, gone.clone(), trial, phase);
                        let (later, relisted) = (later.clone(), Some((window, Vec::new())));
                        (
                            Case {
                                later,
                                relisted,
                                ..case
                            },
                            gone,
                        )
                    })
                    .collect();
                let row = format!("a host joins partition {grows} at window {window}");
                print_takeovers(&row, sizes, name, &cases);
            }
        }
    }
    for (name, trial) in trials {
        let sizes: Sizes = &[12, 12, 12, 12];
        let whole = (0..4).map(|p| lost(sizes, members(sizes, p), trial, p as u64));
        print_takeovers("lost partition", sizes, name, &whole.collect::<Vec<_>>());
    }
}
