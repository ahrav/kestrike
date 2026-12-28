//! The capped self-suspicion count beside the shipped one, over real agents on the simulated network. Each run is made
//! under both forms with the same faults, and a message's loss is drawn from its sender, receiver, time and kind, so
//! both forms lose the same ones. The hosts that run and serve are compared: a witness
//! of such an owner is a nomination that moves a sound shard.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::agent::tests::{directory_stated, host_key, record};
use super::agent_hosts_tests::{H, Hosts, Q, Sent, watch_bounds};
use super::outside_threshold_tests::{CAPPED, SHIPPED};
use super::outside_zone_size_tests::{Counts, line, print};
use crate::failover::arbiter::Partition;
use crate::failover::detect::tests::{Trial, set_trial};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::sim::host;
use crate::storage::seeded::SplitMix64;

/// The window from which on the records name a host that joined, each host having synced the records before.
const JOINS: u64 = 10;

/// The window of the fault.
const AT: u64 = 30;

/// A directory version: each host's partition, or `None` where the version does not list it, and the retired hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    placed: Vec<(u64, u32)>,
    retired: Vec<u64>,
}

impl Version {
    fn even(sizes: &[u64]) -> Self {
        let mut placed = Vec::new();
        for row in 0..sizes.iter().copied().max().unwrap() {
            for at in (0..sizes.len()).filter(|&at| row < sizes[at]) {
                placed.push((placed.len() as u64 + 1, at as u32));
            }
        }
        let retired = Vec::new();
        Self { placed, retired }
    }

    fn members(&self, partition: u32) -> Vec<u64> {
        let of = self.placed.iter().filter(|(_, at)| *at == partition);
        of.map(|(h, _)| *h).collect()
    }

    fn partition(&self, h: u64) -> Option<u32> {
        let of = self.placed.iter().find(|(n, _)| *n == h);
        of.map(|(_, at)| *at)
    }

    fn partitions(&self) -> u32 {
        self.placed.iter().map(|(_, at)| at + 1).max().unwrap()
    }

    fn hosts(&self) -> Vec<(Host, Partition)> {
        let of = self.placed.iter();
        of.map(|&(h, at)| (host(h), Partition(at))).collect()
    }
}

#[derive(Debug, Clone)]
struct Case {
    /// The version that places every host of the run.
    first: Version,
    /// An older and a newer version: a host named here reads the newer from its window on, and any other host the older.
    versions: Option<(Version, Version, BTreeMap<u64, u64>)>,
    /// Pairs `(owner, standby)`, one shard each.
    roles: Vec<(u64, u64)>,
    /// The roles that the records state ahead of window [`JOINS`], one for each of `roles` with the same owner.
    before: Option<Vec<(u64, u64)>>,
    /// The hosts that stop at the fault.
    lost: Vec<u64>,
    /// The directed links that carry nothing from the fault on.
    dead: BTreeSet<(u64, u64)>,
    /// The windows behind the fault after which the dead links carry again.
    heals: Option<u64>,
    /// The share of heartbeats and of probe messages that the network drops, in thousandths, drawn from `seed`.
    beats: u64,
    probes: u64,
    seed: u64,
    phase: u64,
    windows: u64,
}

/// The windows behind the fault at which `(observer, owner)` first and last had a witness.
type Seen = BTreeMap<(u64, u64), (u64, u64)>;

/// One shard of each host with its nearest standby of another partition.
fn ring(version: &Version) -> Vec<(u64, u64)> {
    let all = &version.placed;
    let next = |at: usize| {
        let others = (1..all.len()).map(|by| all[(at + by) % all.len()]);
        let (owner, mine) = all[at];
        let apart = |(_, at): &(u64, u32)| *at != mine;
        others.filter(apart).map(move |(h, _)| (owner, h)).next()
    };
    (0..all.len()).filter_map(next).collect()
}

/// [`ring`] and a shard of each host of `partition` for each of `observers`.
fn watched(version: &Version, partition: u32, observers: &[u64]) -> Vec<(u64, u64)> {
    let mut roles = ring(version);
    for &observer in observers {
        for owner in version.members(partition) {
            if !roles.contains(&(owner, observer)) {
                roles.push((owner, observer));
            }
        }
    }
    roles
}

/// A draw that the message alone decides.
fn drawn_of(seed: u64, sent: &Sent) -> u64 {
    let link = (sent.from as u64) << 9 | (sent.to as u64) << 1 | u64::from(sent.probe);
    let mut draws =
        SplitMix64::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ sent.at << 18 ^ link);
    draws.next_u64();
    draws.next_u64() >> 11
}

/// The times each owner was named: its witnesses, with those less than four windows apart counted as one.
type Moves = BTreeMap<u64, usize>;

fn run(case: &Case, trial: Trial) -> (Seen, Moves) {
    set_trial(Some(trial));
    let placed = case.first.hosts();
    let stated_by = |roles: &[(u64, u64)]| -> Vec<ShardRecord> {
        let rows = roles.iter().zip(1..);
        rows.map(|(&(owner, standby), shard)| record(shard, owner, Some(standby)))
            .collect()
    };
    let records = stated_by(&case.roles);
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (placed.len().max(12), records.len());
    let mut hosts = Hosts::placed(&placed, records, bounds);
    if let Some(before) = &case.before {
        hosts.records = stated_by(before);
    }
    let stated = |number: u64, version: &Version| {
        let placed = version.hosts();
        let retired = &version.retired;
        directory_stated(number, (&placed, &[]), retired, host_key, host_key)
    };
    let base = case
        .versions
        .as_ref()
        .map_or(&case.first, |(old, _, _)| old);
    hosts.relist(stated(1, base));
    let at = AT * H + case.phase * Q;
    let numbers: Vec<u64> = case.first.placed.iter().map(|(h, _)| *h).collect();
    let (dead, heals) = (case.dead.clone(), case.heals);
    let (beats, probes, seed) = (case.beats, case.probes, case.seed);
    hosts.delivery_delays = Box::new(move |sent| {
        let cut = sent.at >= at
            && heals.is_none_or(|heals| sent.at < at + heals * H)
            && dead.contains(&(numbers[sent.from], numbers[sent.to]));
        let share = if sent.probe { probes } else { beats };
        let dropped = share > 0 && drawn_of(seed, &sent) % 1000 < share;
        if cut || dropped { Vec::new() } else { vec![0] }
    });
    for window in 0..AT + case.windows {
        if window == JOINS && case.before.is_some() {
            hosts.records = stated_by(&case.roles);
        }
        if window == AT {
            hosts.run_until(at);
            for &h in &case.lost {
                let node = hosts.node(h);
                hosts.nodes[node].stopped = true;
            }
        }
        if let Some((_, version, readers)) = &case.versions {
            for (&h, _) in readers.iter().filter(|(_, from)| **from == window) {
                let node = hosts.node(h);
                hosts.nodes[node].listed = Some(stated(2, version));
            }
        }
        let phase = if window >= AT { case.phase * Q } else { 0 };
        hosts.run_until((window + 1) * H + phase);
        hosts.first_deliveries.clear();
    }
    set_trial(None);
    let mut seen = Seen::new();
    let mut last: BTreeMap<u64, u64> = BTreeMap::new();
    let mut moves = Moves::new();
    for witness in &hosts.witnesses {
        let window = (witness.at.saturating_sub(at)).div_ceil(H);
        let key = (
            hosts.nodes[witness.observer].host.get(),
            witness.owner.get(),
        );
        seen.entry(key).or_insert((window, window)).1 = window;
        if last
            .insert(key.1, window)
            .is_none_or(|before| before + 3 < window)
        {
            *moves.entry(key.1).or_default() += 1;
        }
    }
    (seen, moves)
}

fn over<T: Sync, R: Send>(work: &[T], read: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(one) = work.get(at) else { break };
                    let result = read(one);
                    all.lock().unwrap().push((at, result));
                }
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|(at, _)| *at);
    all.into_iter().map(|(_, result)| result).collect()
}

const SHAPES: [&[u64]; 7] = [
    &[2, 2, 2, 2],
    &[2, 2, 2, 2, 2, 2],
    &[2, 2, 2, 2, 2, 2, 2, 2],
    &[3, 3, 3, 3],
    &[4, 4, 4, 4],
    &[4, 4, 4, 4, 4, 4],
    &[3, 3, 3, 3, 3, 3, 3, 3],
];

fn name(sizes: &[u64]) -> String {
    format!("{} of {}", sizes.len(), sizes[0])
}

/// The sound owners that each form's witnesses name, as `(observer, owner)`.
struct Pair {
    shipped: (Seen, Moves),
    capped: (Seen, Moves),
}

fn sound(case: &Case, seen: &Seen) -> BTreeSet<(u64, u64)> {
    let of = seen.keys().filter(|(_, owner)| !case.lost.contains(owner));
    of.copied().collect()
}

/// The windows from the fault to the first witness of each lost owner at each of its standbys that runs.
fn moved(case: &Case, seen: &Seen, counts: &mut Counts) {
    for (owner, standby) in &case.roles {
        if case.lost.contains(owner) && !case.lost.contains(standby) {
            let first = seen.get(&(*standby, *owner)).map(|(first, _)| *first);
            *counts.entry(first).or_default() += 1;
        }
    }
}

/// Runs each case under both forms and prints, for each, the sound owners it nominates, summed over the runs, and
/// those the capped form nominates in a run in which the shipped form does not.
fn told(row: &str, shape: &str, cases: &[Case]) {
    let begun = std::time::Instant::now();
    let read = over(cases, |case| Pair {
        shipped: run(case, SHIPPED),
        capped: run(case, CAPPED),
    });
    let owners =
        |pairs: &BTreeSet<(u64, u64)>| pairs.iter().map(|(_, o)| *o).collect::<BTreeSet<u64>>();
    let (mut today, mut capped, mut extra, mut fewer) = (0, 0, 0, 0);
    let (mut runs_today, mut runs_capped, mut runs_extra) = (0, 0, 0);
    // The added owners by who names them: the cut observer alone, with others, and others without it.
    let mut named_by = (0, 0, 0);
    let mut times = (0, 0);
    let mut example = None;
    let (mut before, mut behind) = (Counts::new(), Counts::new());
    for (case, pair) in cases.iter().zip(&read) {
        let (a, b) = (
            owners(&sound(case, &pair.shipped.0)),
            owners(&sound(case, &pair.capped.0)),
        );
        let more: Vec<u64> = b.difference(&a).copied().collect();
        if !a.is_empty() && std::env::var_os("OZS_NAMES").is_some() {
            let by: Vec<_> = pair
                .shipped
                .0
                .iter()
                .filter(|((_, o), _)| a.contains(o))
                .collect();
            let read = case.versions.as_ref().map(|(_, _, readers)| readers);
            print(&format!(
                "NAMED\t{row}\t{shape}\tby {by:?}\tdead {:?}\treaders {read:?}\tnamed later {}",
                case.dead,
                case.before.is_some()
            ));
        }
        (today, capped, extra) = (today + a.len(), capped + b.len(), extra + more.len());
        fewer += a.difference(&b).count();
        runs_today += usize::from(!a.is_empty());
        runs_capped += usize::from(!b.is_empty());
        runs_extra += usize::from(!more.is_empty());
        if !more.is_empty() && example.is_none() {
            let named = pair.capped.0.iter();
            let by: Vec<_> = named.filter(|((_, o), _)| more.contains(o)).collect();
            example = Some(format!(
                "dead {:?} lost {:?} phase {} seed {} by {by:?}",
                case.dead, case.lost, case.phase, case.seed
            ));
        }
        // The observer with the most dead links towards it, the owner left out: the one cut off from the partition.
        for owner in &more {
            let inbound = |h: u64| case.dead.iter().filter(|(_, to)| *to == h).count();
            let hosts = case
                .first
                .placed
                .iter()
                .map(|(h, _)| *h)
                .filter(|h| h != owner);
            let cut = hosts.max_by_key(|&h| inbound(h)).unwrap();
            let by = pair.capped.0.keys().filter(|(_, named)| named == owner);
            let by: BTreeSet<u64> = by.map(|(observer, _)| *observer).collect();
            named_by.0 += usize::from(by.contains(&cut) && by.len() == 1);
            named_by.1 += usize::from(by.contains(&cut) && by.len() > 1);
            named_by.2 += usize::from(!by.contains(&cut));
        }
        let sum = |moves: &Moves| -> usize {
            let of = moves.iter().filter(|(owner, _)| !case.lost.contains(owner));
            of.map(|(_, count)| count).sum()
        };
        times.0 += sum(&pair.shipped.1);
        times.1 += sum(&pair.capped.1);
        moved(case, &pair.shipped.0, &mut before);
        moved(case, &pair.capped.0, &mut behind);
    }
    print(&format!(
        "SOUND\t{row}\t{shape}\truns {}\ttoday {today} in {runs_today}\tcapped {capped} in {runs_capped}\textra {extra} in {runs_extra}\tfewer {fewer}\tby {named_by:?}\ttimes {times:?}\t{} ms\t{}",
        cases.len(),
        begun.elapsed().as_millis(),
        example.unwrap_or_default(),
    ));
    if !before.is_empty() {
        print(&format!("LOST\t{row}\t{shape}\ttoday\t{}", line(&before)));
        print(&format!("LOST\t{row}\t{shape}\tcapped\t{}", line(&behind)));
    }
}

fn base(first: &Version, roles: Vec<(u64, u64)>, phase: u64) -> Case {
    Case {
        first: first.clone(),
        versions: None,
        roles,
        before: None,
        lost: Vec::new(),
        dead: BTreeSet::new(),
        heals: None,
        beats: 0,
        probes: 0,
        seed: 1,
        phase,
        windows: 40,
    }
}

fn asked() -> bool {
    let asked = std::env::var_os("OZS_COUNTS").is_some();
    if !asked {
        eprintln!("not run: OZS_COUNTS asks for the counts");
    }
    asked
}

fn links(from: u64, to: &[u64], both: bool, dead: &mut BTreeSet<(u64, u64)>) {
    for &peer in to {
        dead.insert((peer, from));
        if both {
            dead.insert((from, peer));
        }
    }
}

/// Every observer with every other partition: the observer hears nothing from it and, where `both`, is not heard by
/// it. `others` picks, for a host of the partition, the sets of further observers that have lost that one host.
fn observers(
    sizes: &[u64],
    both: bool,
    others: impl Fn(&Version, u64, u32, u64) -> Vec<Vec<u64>>,
) -> Vec<Case> {
    let version = Version::even(sizes);
    let mut cases = Vec::new();
    for &(observer, mine) in &version.placed {
        for partition in (0..version.partitions()).filter(|p| *p != mine) {
            let members = version.members(partition);
            for &one in &members {
                for further in others(&version, observer, partition, one) {
                    let watching: Vec<u64> = [&[observer], &further[..]].concat();
                    let roles = watched(&version, partition, &watching);
                    let mut case = base(&version, roles, cases.len() as u64 % 4);
                    case.seed = cases.len() as u64 + 1;
                    links(observer, &members, both, &mut case.dead);
                    further
                        .iter()
                        .for_each(|&h| links(h, &[one], both, &mut case.dead));
                    cases.push(case);
                }
            }
        }
    }
    cases
}

fn elsewhere(version: &Version, observer: u64, partition: u32) -> Vec<(u64, u32)> {
    let mine = version.partition(observer).unwrap();
    let others = version
        .placed
        .iter()
        .filter(|(_, p)| *p != mine && *p != partition);
    others.copied().collect()
}

#[test]
fn outside_capped_beside_today_with_one_observer_cut_from_a_partition() {
    if !asked() {
        return;
    }
    let alone = |_: &Version, _: u64, _: u32, _: u64| vec![Vec::new()];
    let second = |v: &Version, o: u64, p: u32, _: u64| -> Vec<Vec<u64>> {
        elsewhere(v, o, p).iter().map(|(h, _)| vec![*h]).collect()
    };
    let two = |v: &Version, o: u64, p: u32, _: u64| -> Vec<Vec<u64>> {
        let of = elsewhere(v, o, p);
        let pairs = of.iter().flat_map(|a| of.iter().map(move |b| (*a, *b)));
        let apart = pairs.filter(|(a, b)| a.0 < b.0 && a.1 != b.1);
        apart
            .map(|(a, b)| vec![a.0, b.0])
            .step_by(if v.placed.len() > 12 { 7 } else { 1 })
            .collect()
    };
    let all_but_one = |v: &Version, o: u64, p: u32, _: u64| -> Vec<Vec<u64>> {
        let of: Vec<u64> = (v.placed.iter())
            .filter(|(h, at)| *h != o && *at != p)
            .map(|(h, _)| *h)
            .collect();
        let without = |left: &u64| of.iter().copied().filter(|h| h != left).collect();
        of.iter().map(without).collect()
    };
    let all = |v: &Version, o: u64, p: u32, _: u64| -> Vec<Vec<u64>> {
        vec![
            (v.placed.iter())
                .filter(|(h, at)| *h != o && *at != p)
                .map(|(h, _)| *h)
                .collect(),
        ]
    };
    for sizes in shapes() {
        let shape = name(sizes);
        for (way, both) in [("both ways", true), ("inbound", false)] {
            for (share, loss) in [
                ("", 0),
                (", 10 percent lost", 100),
                (", 30 percent lost", 300),
            ] {
                let lossy = |cases: Vec<Case>| {
                    let mut cases = thinned(cases);
                    for case in &mut cases {
                        (case.beats, case.probes) = (loss, loss);
                    }
                    cases
                };
                let row = |name: &str| format!("{name}, {way}{share}");
                told(&row("alone"), &shape, &lossy(observers(sizes, both, alone)));
                told(
                    &row("second"),
                    &shape,
                    &lossy(observers(sizes, both, second)),
                );
                told(
                    &row("two more"),
                    &shape,
                    &lossy(observers(sizes, both, two)),
                );
                told(
                    &row("all but one"),
                    &shape,
                    &lossy(observers(sizes, both, all_but_one)),
                );
                told(&row("all"), &shape, &lossy(observers(sizes, both, all)));
            }
        }
    }
}

/// Each owner's shards, one for each standby outside its partition, or the seven nearest past 16 hosts.
fn full(version: &Version) -> Vec<(u64, u64)> {
    let all = &version.placed;
    let most = if all.len() > 16 { 7 } else { all.len() };
    let mut roles = Vec::new();
    for (at, &(owner, mine)) in all.iter().enumerate() {
        let others = (1..all.len()).map(|by| all[(at + by) % all.len()]);
        let apart = others.filter(|(_, p)| *p != mine).take(most);
        roles.extend(apart.map(|(h, _)| (owner, h)));
    }
    roles
}

#[test]
fn outside_capped_beside_today_under_message_loss() {
    if !asked() {
        return;
    }
    for sizes in shapes() {
        let (shape, version) = (name(sizes), Version::even(sizes));
        for (kind, beats, probes) in [
            ("none lost", 0, 0),
            ("probes 10", 0, 100),
            ("probes 30", 0, 300),
            ("all 10", 100, 100),
            ("all 30", 300, 300),
        ] {
            let mut cases = Vec::new();
            for partition in 0..version.partitions() {
                for seed in 0..32 {
                    cases.push(Case {
                        lost: version.members(partition),
                        beats,
                        probes,
                        seed: u64::from(partition) * 100 + seed + 1,
                        ..base(&version, full(&version), seed % 4)
                    });
                }
            }
            told(&format!("lost partition, {kind}"), &shape, &cases);
        }
    }
}

#[test]
fn outside_capped_beside_today_with_nobody_lost_for_2000_windows() {
    if !asked() {
        return;
    }
    for sizes in shapes() {
        let (shape, version) = (name(sizes), Version::even(sizes));
        for loss in [0, 100, 300, 500, 600, 700] {
            let cases: Vec<Case> = (1..=16)
                .map(|seed| Case {
                    beats: loss,
                    probes: loss,
                    seed,
                    windows: 2_000 - AT,
                    ..base(&version, full(&version), seed % 4)
                })
                .collect();
            told(&format!("nobody lost, {loss} in 1000"), &shape, &cases);
        }
    }
}

/// How two directory versions differ.
#[derive(Debug, Clone, Copy)]
enum Change {
    /// The newer version places one host in another partition.
    Moved,
    /// The newer version lists one running host retired.
    Retired,
    /// The newer version adds a host to a partition.
    Grown,
}

/// What fails while the hosts read two versions.
#[derive(Debug, Clone, Copy)]
enum Fault {
    Nothing,
    /// The members of a partition of the newer version stop.
    LostNewer,
    /// The members of a partition of the older version stop.
    LostOlder,
    /// One observer loses its links to a partition of the older or of the newer version.
    Cut,
    /// [`Fault::Cut`], and one observer of another partition loses its link to one of those hosts.
    CutBesideASecond,
}

fn pick<T: Copy>(draws: &mut SplitMix64, from: &[T]) -> T {
    from[draws.below(from.len() as u64) as usize]
}

/// One case drawn: the change, who reads the newer version and from when, and the fault.
fn drawn(sizes: &[u64], change: Change, fault: Fault, loss: u64, draws: &mut SplitMix64) -> Case {
    let grown = matches!(change, Change::Grown);
    let mut first = Version::even(sizes);
    let mut added = None;
    if grown {
        let joins = draws.below(sizes.len() as u64) as u32;
        let number = first.placed.len() as u64 + 1;
        first.placed.push((number, joins));
        added = Some(number);
    }
    let (mut older, mut newer) = (first.clone(), first.clone());
    let one = pick(draws, &first.placed);
    match change {
        Change::Moved => {
            let others: Vec<u32> = (0..sizes.len() as u32).filter(|p| *p != one.1).collect();
            let to = pick(draws, &others);
            let at = newer.placed.iter().position(|(h, _)| *h == one.0).unwrap();
            newer.placed[at].1 = to;
        }
        Change::Retired => newer.retired = vec![one.0],
        Change::Grown => older.placed.retain(|(h, _)| Some(*h) != added),
    }
    let staggered = draws.below(2) == 0;
    let mut readers = BTreeMap::new();
    for &(h, _) in &first.placed {
        let from = AT - 10 + draws.below(40);
        if Some(h) == added {
            readers.insert(h, 0);
        } else if staggered {
            readers.insert(h, from);
        } else if draws.below(2) == 0 {
            readers.insert(h, 5);
        }
    }
    let named_added = draws.below(2) == 0;
    // A joined host is named standby of one shard of each owner outside its partition, and owns none.
    let mut roles = full(&older);
    let mut before = None;
    if let Some(joined) = added.filter(|_| named_added) {
        before = Some(roles.clone());
        let mut renamed = BTreeSet::new();
        for (owner, standby) in &mut roles {
            if newer.partition(*owner) != newer.partition(joined) && renamed.insert(*owner) {
                *standby = joined;
            }
        }
    }
    let of = |version: &Version, partition: u32| version.members(partition);
    let partition = draws.below(sizes.len() as u64) as u32;
    let either = if draws.below(2) == 0 { &older } else { &newer };
    let mut case = base(&first, roles, draws.below(4));
    case.before = before;
    (case.beats, case.probes, case.seed) = (loss, loss, draws.next_u64());
    case.windows = 60;
    match fault {
        Fault::Nothing => {}
        Fault::LostNewer => case.lost = of(&newer, partition),
        Fault::LostOlder => case.lost = of(&older, partition),
        Fault::Cut | Fault::CutBesideASecond => {
            let members = of(either, partition);
            let outside: Vec<u64> = (first.placed.iter().map(|(h, _)| *h))
                .filter(|h| !members.contains(h))
                .collect();
            let observer = pick(draws, &outside);
            links(observer, &members, true, &mut case.dead);
            if matches!(fault, Fault::CutBesideASecond) {
                let mine = either.partition(observer);
                let others: Vec<u64> = outside
                    .iter()
                    .copied()
                    .filter(|h| either.partition(*h) != mine)
                    .collect();
                links(
                    pick(draws, &others),
                    &[pick(draws, &members)],
                    true,
                    &mut case.dead,
                );
            }
        }
    }
    case.versions = Some((older, newer, readers));
    case
}

#[test]
fn outside_capped_beside_today_on_two_directory_versions() {
    if !asked() {
        return;
    }
    const LOT: usize = 2_000;
    let changes = std::env::var("OZS_CHANGES").unwrap_or_default();
    let uneven: [&[u64]; 2] = [&[2, 2, 2, 2], &[3, 3, 3, 3]];
    let shapes = uneven
        .into_iter()
        .chain([&[4, 4, 4, 4][..], &[2, 2, 2, 2, 2, 2][..]]);
    for sizes in shapes {
        for change in [Change::Moved, Change::Retired, Change::Grown] {
            if !changes.is_empty()
                && !changes.contains(&format!("{change:?}@{}x{}", sizes.len(), sizes[0]))
            {
                continue;
            }
            for fault in [
                Fault::Nothing,
                Fault::LostNewer,
                Fault::LostOlder,
                Fault::Cut,
                Fault::CutBesideASecond,
            ] {
                let only_whole = std::env::var_os("OZS_NAMES").is_some();
                for loss in [0, 300].into_iter().take(if only_whole { 1 } else { 2 }) {
                    let mut draws = SplitMix64::new(71);
                    let cases: Vec<Case> = (0..LOT)
                        .map(|_| drawn(sizes, change, fault, loss, &mut draws))
                        .collect();
                    let row = format!("{change:?}, {fault:?}, {loss} in 1000 lost, seed 71");
                    told(&row, &name(sizes), &cases);
                }
            }
        }
    }
}

/// Whether `OZS_SHAPES` names this shape, as in [`shapes`], or is not set.
fn shapes_named(sizes: &[u64]) -> bool {
    let short = format!("{}x{}", sizes.len(), sizes[0]);
    let named = std::env::var("OZS_SHAPES").ok();
    named.is_none_or(|named| named.split(',').any(|one| one == short))
}

/// The shapes that `OZS_SHAPES` names, as `4x3` for four partitions of three, or all of [`SHAPES`].
fn shapes() -> Vec<&'static [u64]> {
    let named = std::env::var("OZS_SHAPES").ok();
    let short = |sizes: &[u64]| format!("{}x{}", sizes.len(), sizes[0]);
    let asked = |sizes: &&[u64]| {
        let named = named
            .as_ref()
            .map(|named| named.split(',').any(|one| one == short(sizes)));
        named.unwrap_or(true)
    };
    SHAPES.into_iter().filter(asked).collect()
}

/// Every `OZS_STEP`-th case, where the variable is set.
fn thinned(cases: Vec<Case>) -> Vec<Case> {
    let step = std::env::var("OZS_STEP")
        .ok()
        .map(|step| step.parse().unwrap());
    cases.into_iter().step_by(step.unwrap_or(1)).collect()
}

/// Host 9 joins a zone of eight, and the records name it standby of one shard where `named`. Host 7 still reads the
/// directory ahead of the join when its agent restarts. Nobody is down and no message is lost: the owners that a
/// witness names within 60 windows.
fn named_behind_a_restart(named: bool) -> BTreeSet<u64> {
    let newer = Version::even(&[3, 2, 2, 2]);
    let mut older = newer.clone();
    older.placed.retain(|(h, _)| *h != 9);
    let before = ring(&older);
    let mut behind = before.clone();
    let shard = behind.iter_mut().find(|(owner, _)| *owner == 2).unwrap();
    shard.1 = 9;
    let stated_by = |roles: &[(u64, u64)]| -> Vec<ShardRecord> {
        let rows = roles.iter().zip(1..);
        rows.map(|(&(owner, standby), shard)| record(shard, owner, Some(standby)))
            .collect()
    };
    let mut hosts = Hosts::placed(&newer.hosts(), stated_by(&behind), watch_bounds());
    let stated = |number: u64, version: &Version| {
        let placed = version.hosts();
        directory_stated(number, (&placed, &[]), &[], host_key, host_key)
    };
    hosts.records = stated_by(&before);
    hosts.relist(stated(1, &older));
    for h in (1..=9).filter(|&h| h != 7) {
        let node = hosts.node(h);
        hosts.nodes[node].listed = Some(stated(2, &newer));
    }
    hosts.run_until(10 * H);
    if named {
        hosts.records = stated_by(&behind);
    }
    hosts.run_until(12 * H);
    let restarted = hosts.node(7);
    hosts.restart_agent(restarted);
    hosts.run_until(72 * H);
    hosts.witnesses.iter().map(|w| w.owner.get()).collect()
}

#[test]
fn outside_a_restarted_agent_on_the_older_directory_keeps_its_shard_where_no_record_names_the_new_host()
 {
    assert_eq!(named_behind_a_restart(false), BTreeSet::new());
}

#[test]
fn outside_a_restarted_agent_on_the_older_directory_keeps_its_shard_where_a_record_names_the_new_host()
 {
    assert_eq!(named_behind_a_restart(true), BTreeSet::new());
}

/// One observer is cut off from a whole partition, and of the other hosts outside it `hears` still hear one of its
/// hosts, drawn, while no message is lost otherwise. `OZS_RUNS` runs a row by lot, or 400.
#[test]
fn outside_capped_beside_today_by_the_hosts_that_still_hear_the_owner() {
    if !asked() {
        return;
    }
    let runs = std::env::var("OZS_RUNS").map_or(400, |runs| runs.parse().unwrap());
    let shapes: [&[u64]; 7] = [
        &[2, 2, 2, 2],
        &[3, 3, 3, 3],
        &[4, 4, 4, 4],
        &[2, 2, 2, 2, 2, 2, 2, 2],
        &[4, 4, 4, 4, 4, 4],
        &[3, 3, 3, 3, 3, 3, 3, 3],
        &[6, 6, 6, 6, 6, 6, 6, 6],
    ];
    for sizes in shapes {
        if !shapes_named(sizes) {
            continue;
        }
        for windows in [40, 200] {
            for hears in [1, 2, 3, 4, 6, 8, 12, 16, 20, 24, 28] {
                let mut draws = SplitMix64::new(83);
                let version = Version::even(sizes);
                let cases: Vec<Case> = (0..runs)
                    .filter_map(|at| {
                        let partition = draws.below(sizes.len() as u64) as u32;
                        let members = version.members(partition);
                        let owner = pick(&mut draws, &members);
                        let all = version.placed.iter().map(|(h, _)| *h);
                        let mut outside: Vec<u64> = all.filter(|h| !members.contains(h)).collect();
                        let cut = outside.swap_remove(draws.below(outside.len() as u64) as usize);
                        for _ in 0..hears {
                            if outside.is_empty() {
                                return None;
                            }
                            outside.swap_remove(draws.below(outside.len() as u64) as usize);
                        }
                        let watching = [&[cut][..], &outside[..]].concat();
                        let mut case =
                            base(&version, watched(&version, partition, &watching), at % 4);
                        case.windows = windows;
                        links(cut, &members, true, &mut case.dead);
                        for &h in &outside {
                            links(h, &[owner], true, &mut case.dead);
                        }
                        Some(case)
                    })
                    .collect();
                if !cases.is_empty() {
                    let row = format!("{hears} hear the owner, {windows} windows, seed 83");
                    told(&row, &name(sizes), &cases);
                }
            }
        }
    }
}
