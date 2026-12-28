//! These tests run one agent per host on the simulated network, with several hosts in each placement partition.

use std::collections::{BTreeMap, BTreeSet};

use super::agent::tests::{directory_stated, host_key, record};
use super::agent_hosts_tests::{H, Hosts, watch_bounds};
use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::sim::host;
use crate::storage::seeded::SplitMix64;

type Sizes = &'static [u64];

const FOUR_OF_THREE: Sizes = &[3, 3, 3, 3];

const AT: u64 = 30 * H;
const WAIT: u64 = 40;

fn placement(sizes: Sizes) -> Vec<(Host, Partition)> {
    let mut placed = Vec::new();
    for row in 0..sizes.iter().copied().max().unwrap() {
        for (at, _) in sizes.iter().enumerate().filter(|(_, size)| row < **size) {
            placed.push((host(placed.len() as u64 + 1), Partition(at as u32)));
        }
    }
    placed
}

fn members(sizes: Sizes, partition: u32) -> Vec<u64> {
    let placed = placement(sizes);
    let of = placed.iter().filter(|(_, at)| at.0 == partition);
    of.map(|(h, _)| h.get()).collect()
}

fn everyone(sizes: Sizes) -> Vec<u64> {
    (1..=sizes.iter().sum::<u64>()).collect()
}

fn records(sizes: Sizes, most: usize) -> Vec<ShardRecord> {
    let placed = placement(sizes);
    let mut records = Vec::new();
    for (at, &(owner, mine)) in placed.iter().enumerate() {
        let others = (1..placed.len()).map(|by| placed[(at + by) % placed.len()]);
        for (standby, _) in others.filter(|&(_, p)| p != mine).take(most) {
            let number = records.len() as u32 + 1;
            records.push(record(number, owner.get(), Some(standby.get())));
        }
    }
    records
}

fn zone_of(sizes: Sizes, records: Vec<ShardRecord>) -> Hosts {
    let placed = placement(sizes);
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (placed.len(), records.len());
    Hosts::placed(&placed, records, bounds)
}

fn zone(sizes: Sizes) -> Hosts {
    let large = sizes.iter().sum::<u64>() > 16;
    zone_of(sizes, records(sizes, if large { 7 } else { usize::MAX }))
}

fn stop(hosts: &mut Hosts, lost: &[u64]) {
    for &h in lost {
        let at = hosts.node(h);
        hosts.nodes[at].stopped = true;
    }
}

fn cut(hosts: &mut Hosts, group: &[u64], from: u64, heals: Option<u64>) {
    let group: BTreeSet<usize> = group.iter().map(|&h| hosts.node(h)).collect();
    hosts.delivery_delays = Box::new(move |sent| {
        let parted = group.contains(&sent.from) != group.contains(&sent.to);
        let open = sent.at < from || heals.is_some_and(|heals| sent.at >= heals);
        if parted && !open { Vec::new() } else { vec![0] }
    });
}

fn cut_links(hosts: &mut Hosts, links: &[(u64, u64)], from: u64) {
    let node = |h: u64| hosts.node(h);
    let links: BTreeSet<(usize, usize)> = (links.iter())
        .flat_map(|&(a, b)| [(node(a), node(b)), (node(b), node(a))])
        .collect();
    hosts.delivery_delays = Box::new(move |sent| {
        let dead = sent.at >= from && links.contains(&(sent.from, sent.to));
        if dead { Vec::new() } else { vec![0] }
    });
}

fn witnessed(hosts: &Hosts, since: u64) -> BTreeMap<u64, BTreeMap<u64, u64>> {
    let mut seen: BTreeMap<u64, BTreeMap<u64, u64>> = BTreeMap::new();
    for witness in hosts.witnesses.iter().filter(|w| w.at >= since) {
        let observer = hosts.nodes[witness.observer].host.get();
        let first = seen.entry(witness.owner.get()).or_default();
        let windows = (witness.at - since).div_ceil(H);
        first.entry(observer).or_insert(windows);
    }
    seen
}

fn hold(hosts: &mut Hosts, owners: &[u64], from: u64) {
    for &h in owners {
        let at = hosts.node(h);
        hosts.nodes[at].held_from = Some(from);
    }
}

fn watched(hosts: &mut Hosts, until: u64) -> BTreeSet<u64> {
    let mut suspecting = BTreeSet::new();
    while hosts.now < until {
        hosts.run_until((hosts.now + H).min(until));
        for node in hosts.nodes.iter().filter(|node| !node.stopped) {
            let left = node.agent.watch().census().suspect_left;
            if left.is_some_and(|left| left > 0) {
                suspecting.insert(node.host.get());
            }
        }
    }
    suspecting
}

#[derive(Debug, PartialEq, Eq)]
struct Read {
    gone_nominated: Vec<u64>,
    rest_nominated: Vec<u64>,
    by_gone: Vec<u64>,
    windows: Option<(u64, u64)>,
    pairs: (usize, usize),
    suspecting: Vec<u64>,
}

fn reading(hosts: &Hosts, since: u64, gone: &[u64], suspecting: BTreeSet<u64>) -> Read {
    let seen = witnessed(hosts, since);
    let outside = |h: &u64| !gone.contains(h);
    let by = |inside: bool| {
        let named = seen.iter().filter(move |(_, standbys)| {
            standbys
                .keys()
                .any(|standby| gone.contains(standby) == inside)
        });
        named.map(|(owner, _)| *owner)
    };
    let firsts = seen.iter().filter(|(owner, _)| gone.contains(owner));
    let firsts = firsts.flat_map(|(_, standbys)| standbys.iter());
    let firsts: Vec<u64> = firsts
        .filter(|(standby, _)| outside(standby))
        .map(|(_, first)| *first)
        .collect();
    let running = |h: u64| !hosts.nodes[hosts.node(h)].stopped;
    let pair = |r: &&ShardRecord| {
        let standby = r.standby.unwrap().get();
        gone.contains(&r.owner.get()) && outside(&standby) && running(standby)
    };
    let moved: BTreeSet<u64> = by(false).chain(by(true)).filter(outside).collect();
    Read {
        gone_nominated: by(false).filter(|owner| gone.contains(owner)).collect(),
        rest_nominated: moved.into_iter().collect(),
        by_gone: by(true).collect(),
        windows: (firsts.iter().min().copied()).zip(firsts.iter().max().copied()),
        pairs: (hosts.records.iter().filter(pair).count(), firsts.len()),
        suspecting: suspecting.into_iter().collect(),
    }
}

fn row(name: &str, read: &Read) {
    eprintln!(
        "ROW\t{name}\tgone owners nominated {:?}\tsound owners outside nominated {:?}\tnominated from inside {:?}\tfirst witness in windows {:?}\tpairs with a witness {} of {}\tobservers that suspected themselves {:?}",
        read.gone_nominated,
        read.rest_nominated,
        read.by_gone,
        read.windows,
        read.pairs.1,
        read.pairs.0,
        read.suspecting,
    );
}

fn started(sizes: Sizes) -> Hosts {
    let mut hosts = zone(sizes);
    hosts.run_until(AT);
    assert_eq!(hosts.witnesses, [], "a witness ahead of the fault");
    hosts
}

fn lost_together(sizes: Sizes, lost: &[u64]) -> Read {
    let mut hosts = started(sizes);
    stop(&mut hosts, lost);
    let suspecting = watched(&mut hosts, AT + WAIT * H);
    reading(&hosts, AT, lost, suspecting)
}

fn cut_off(sizes: Sizes, group: &[u64], heals: Option<u64>) -> Read {
    let mut hosts = zone(sizes);
    cut(&mut hosts, group, AT, heals.map(|windows| AT + windows * H));
    hosts.run_until(AT);
    assert_eq!(hosts.witnesses, [], "a witness ahead of the cut");
    let suspecting = watched(&mut hosts, AT + WAIT * H);
    reading(&hosts, AT, group, suspecting)
}

const FOUR_OF_FOUR: Sizes = &[4, 4, 4, 4];
const FOUR_OF_TWELVE: Sizes = &[12, 12, 12, 12];

fn survivors(sizes: Sizes, gone: &[u64]) -> Vec<u64> {
    let all = everyone(sizes).into_iter();
    all.filter(|h| !gone.contains(h)).collect()
}

#[test]
fn each_owner_of_a_lost_partition_of_three_four_and_twelve_is_nominated_by_every_standby_outside_it()
 {
    for (sizes, pairs) in [
        (FOUR_OF_THREE, 27),
        (FOUR_OF_FOUR, 48),
        (FOUR_OF_TWELVE, 84),
    ] {
        let lost = members(sizes, 0);
        let read = lost_together(sizes, &lost);
        row(&format!("a lost partition of {}", lost.len()), &read);
        assert_eq!(read.gone_nominated, lost);
        assert_eq!(read.pairs, (pairs, pairs));
        assert_eq!((&read.rest_nominated, &read.by_gone), (&vec![], &vec![]));
        assert_eq!(read.suspecting, [0u64; 0]);
    }
}

#[test]
fn a_lost_partition_beside_one_more_lost_host_is_left_to_a_person() {
    let mut lost = members(FOUR_OF_THREE, 0);
    lost.push(2);
    let read = lost_together(FOUR_OF_THREE, &lost);
    row(
        "a lost partition of three and one more host, together",
        &read,
    );
    assert_eq!(read.gone_nominated, [0u64; 0]);
    assert_eq!(read.suspecting, survivors(FOUR_OF_THREE, &lost));

    let mut hosts = started(FOUR_OF_THREE);
    hosts.run_until(AT);
    stop(&mut hosts, &[2]);
    hosts.run_until(AT + 20 * H);
    let early = witnessed(&hosts, AT);
    assert_eq!(early.keys().copied().collect::<Vec<_>>(), [2]);
    stop(&mut hosts, &members(FOUR_OF_THREE, 0));
    let suspecting = watched(&mut hosts, AT + (20 + WAIT) * H);
    let read = reading(&hosts, AT + 23 * H, &lost, suspecting);
    row(
        "a lost partition of three, 20 windows behind one more host",
        &read,
    );
    assert_eq!(read.gone_nominated, [0u64; 0]);
    assert_eq!(read.suspecting, survivors(FOUR_OF_THREE, &lost));
}

#[test]
fn three_hosts_lost_in_three_partitions_are_left_to_a_person() {
    let lost = [1, 2, 3];
    let read = lost_together(FOUR_OF_THREE, &lost);
    row("three hosts lost in three partitions", &read);
    assert_eq!(read.gone_nominated, [0u64; 0]);
    assert_eq!(read.suspecting, survivors(FOUR_OF_THREE, &lost));
}

#[test]
fn an_observer_cut_off_alone_nominates_nobody_and_loses_its_own_shards() {
    let read = cut_off(FOUR_OF_THREE, &[1], None);
    row("one observer cut off alone", &read);
    assert_eq!(read.gone_nominated, [1]);
    assert_eq!((&read.rest_nominated, &read.by_gone), (&vec![], &vec![]));
    assert_eq!(read.suspecting, [1]);
}

#[test]
fn half_the_partitions_cut_from_the_other_half_nominate_nobody() {
    let mut half = members(FOUR_OF_THREE, 0);
    half.extend(members(FOUR_OF_THREE, 1));
    half.sort_unstable();
    let read = cut_off(FOUR_OF_THREE, &half, None);
    row("half the partitions cut from the other half", &read);
    assert_eq!((&read.gone_nominated, &read.by_gone), (&vec![], &vec![]));
    assert_eq!(read.rest_nominated, [0u64; 0]);
    assert_eq!(read.suspecting, everyone(FOUR_OF_THREE));
}

#[test]
fn a_sound_partition_that_is_cut_off_loses_every_owner_to_the_standbys_outside_it() {
    for (sizes, pairs) in [(FOUR_OF_THREE, 27), (FOUR_OF_FOUR, 48)] {
        let group = members(sizes, 0);
        let read = cut_off(sizes, &group, None);
        row(
            &format!("a sound partition of {} cut off", group.len()),
            &read,
        );
        assert_eq!(read.gone_nominated, group);
        assert_eq!(read.pairs, (pairs, pairs));
        assert_eq!((&read.rest_nominated, &read.by_gone), (&vec![], &vec![]));
        assert_eq!(
            read.suspecting, group,
            "each host of the group hears nobody"
        );
    }
}

#[test]
fn three_owners_that_declare_together_are_held_by_the_brake_in_one_partition_and_in_three() {
    for (name, owners) in [
        ("one partition", [1, 5, 9]),
        ("three partitions", [1, 2, 3]),
    ] {
        let mut hosts = started(FOUR_OF_THREE);
        hold(&mut hosts, &owners, AT);
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let read = reading(&hosts, AT, &owners, suspecting);
        row(&format!("three owners of {name} declare together"), &read);
        assert_eq!(read.gone_nominated, [0u64; 0], "{name}");
        assert_eq!(read.rest_nominated, [0u64; 0], "{name}");
        assert_eq!(read.suspecting, [0u64; 0], "{name}");
    }
}

#[test]
fn a_lost_partition_whose_hosts_the_directory_retires_is_nominated_as_one_that_stays_listed() {
    let lost = members(FOUR_OF_THREE, 0);
    let placed = placement(FOUR_OF_THREE);
    for window in [2, 4, 8, 20] {
        let mut hosts = started(FOUR_OF_THREE);
        stop(&mut hosts, &lost);
        let mut suspecting = watched(&mut hosts, AT + window * H);
        hosts.relist(directory_stated(
            2,
            (&placed, &[]),
            &lost,
            host_key,
            host_key,
        ));
        suspecting.extend(watched(&mut hosts, AT + WAIT * H));
        let read = reading(&hosts, AT, &lost, suspecting);
        row(
            &format!("a lost partition retired at window {window}"),
            &read,
        );
        assert_eq!(read.gone_nominated, lost, "window {window}");
        assert_eq!(read.pairs, (27, 27), "window {window}");
        assert_eq!(read.suspecting, [0u64; 0], "window {window}");
    }
}

#[test]
fn three_owners_of_one_partition_that_declare_and_then_stop_are_nominated() {
    let lost = members(FOUR_OF_THREE, 0);
    let mut hosts = started(FOUR_OF_THREE);
    hold(&mut hosts, &lost, AT);
    let mut suspecting = watched(&mut hosts, AT + 10 * H);
    let declaring = reading(&hosts, AT, &lost, suspecting.clone());
    row("three owners of one partition declare", &declaring);
    assert_eq!(declaring.gone_nominated, [0u64; 0], "the brake holds");
    stop(&mut hosts, &lost);
    suspecting.extend(watched(&mut hosts, AT + (10 + WAIT) * H));
    let read = reading(&hosts, AT + 10 * H, &lost, suspecting);
    row("three owners of one partition declare and stop", &read);
    assert_eq!(read.gone_nominated, lost);
    assert_eq!(read.suspecting, [0u64; 0]);
}

#[test]
fn a_cut_of_a_sound_partition_moves_nothing_where_it_heals_inside_three_windows() {
    let group = members(FOUR_OF_THREE, 0);
    let rows: [(u64, &[u64], Option<u64>); 3] =
        [(3, &[], None), (4, &[5, 9], Some(5)), (8, &group, Some(9))];
    for (heals, nominated, last) in rows {
        let mut hosts = zone(FOUR_OF_THREE);
        cut(&mut hosts, &group, AT, Some(AT + heals * H));
        hosts.run_until(AT);
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let read = reading(&hosts, AT, &group, suspecting);
        row(
            &format!("a sound partition of three cut off for {heals} windows"),
            &read,
        );
        let witnessed = hosts.witnesses.iter().map(|w| (w.at - AT).div_ceil(H));
        let witnessed = witnessed.max();
        eprintln!("ROW\tthe last witness of the cut of {heals} windows\twindow {witnessed:?}");
        assert_eq!(read.gone_nominated, nominated, "{heals} windows");
        assert_eq!(witnessed, last, "{heals} windows");
        assert_eq!(read.rest_nominated, [0u64; 0], "{heals} windows");
        assert_eq!(read.by_gone, [0u64; 0], "{heals} windows");
    }
}

#[test]
fn three_lost_hosts_in_an_observer_s_own_partition_leave_it_unsuspecting() {
    let sizes: Sizes = &[4, 3, 3, 3];
    let mates = members(sizes, 0);
    let (kept, lost) = (mates[0], &mates[1..]);
    let read = lost_together(sizes, lost);
    row("three hosts lost in a partition of four", &read);
    assert_eq!(read.gone_nominated, lost);
    assert_eq!(
        read.suspecting, [0u64; 0],
        "host {kept} shares their partition"
    );
}

#[test]
fn a_lost_partition_in_a_zone_of_two_partitions_gathers_no_quorum() {
    let sizes: Sizes = &[3, 3];
    let lost = members(sizes, 0);
    let read = lost_together(sizes, &lost);
    row("a lost partition of three in 3/3", &read);
    assert_eq!(
        read.gone_nominated, [0u64; 0],
        "the probers stand in one partition"
    );
    assert_eq!(read.suspecting, [0u64; 0]);
}

#[test]
fn an_unhealthy_observer_beside_a_lost_partition_nominates_its_owners_and_is_nominated_itself() {
    let lost = members(FOUR_OF_THREE, 0);
    let mut hosts = started(FOUR_OF_THREE);
    hold(&mut hosts, &[2], AT - 10 * H);
    hosts.run_until(AT);
    stop(&mut hosts, &lost);
    let suspecting = watched(&mut hosts, AT + WAIT * H);
    let seen = witnessed(&hosts, AT);
    let read = reading(&hosts, AT, &lost, suspecting);
    row("a lost partition beside a host that declares", &read);
    assert_eq!(read.gone_nominated, lost);
    assert_eq!(read.pairs, (27, 27));
    assert_eq!(read.rest_nominated, [2], "the declaring host's own shards");
    assert_eq!(read.suspecting, [0u64; 0]);
    for owner in &lost {
        assert!(
            seen[owner].contains_key(&2),
            "host 2 nominates owner {owner}"
        );
    }
}

fn relisted(hosts: &mut Hosts, sizes: Sizes, moved: &[u64], to: u32) {
    let mut placed = placement(sizes);
    for entry in placed.iter_mut().filter(|(h, _)| moved.contains(&h.get())) {
        entry.1 = Partition(to);
    }
    hosts.relist(directory_stated(2, (&placed, &[]), &[], host_key, host_key));
}

#[test]
fn a_silent_partition_that_a_directory_moves_whole_is_nominated_and_one_host_moved_alone_stops_it()
{
    let lost = members(FOUR_OF_THREE, 0);
    for (name, moved, nominated) in [
        ("whole", &lost[..], &lost[..]),
        ("by one host", &lost[..1], &lost[1..]),
    ] {
        let mut hosts = started(FOUR_OF_THREE);
        stop(&mut hosts, &lost);
        let mut suspecting = watched(&mut hosts, AT + 2 * H);
        relisted(&mut hosts, FOUR_OF_THREE, moved, 7);
        suspecting.extend(watched(&mut hosts, AT + WAIT * H));
        let read = reading(&hosts, AT, &lost, suspecting);
        row(&format!("a lost partition moved {name} at window 2"), &read);
        assert_eq!(read.gone_nominated, nominated, "{name}");
    }
}

fn one_partition_tracked() -> Hosts {
    let placed: Vec<(Host, Partition)> = [(1, 0), (2, 0), (3, 0), (4, 1), (5, 2), (6, 3)]
        .into_iter()
        .map(|(h, p)| (host(h), Partition(p)))
        .collect();
    let records: Vec<ShardRecord> = (1..=3).map(|n| record(n, u64::from(n), Some(4))).collect();
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (placed.len(), records.len());
    Hosts::placed(&placed, records, bounds)
}

#[test]
fn an_observer_whose_tracked_peers_share_one_partition_nominates_nobody_through_its_own_cut() {
    for (name, lost) in [("every owner sound", None), ("one owner lost", Some(1))] {
        let mut hosts = one_partition_tracked();
        cut(&mut hosts, &[4], AT, Some(AT + 10 * H));
        hosts.run_until(AT);
        stop(&mut hosts, &lost.into_iter().collect::<Vec<_>>());
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let seen = witnessed(&hosts, AT);
        eprintln!(
            "ROW\tan observer that tracks one partition, cut off for 10 windows, {name}\twitnesses {seen:?}\tobservers that suspected themselves {suspecting:?}"
        );
        let owners: Vec<u64> = seen.keys().copied().collect();
        assert_eq!(owners, lost.into_iter().collect::<Vec<_>>(), "{name}");
        assert_eq!(
            suspecting,
            BTreeSet::from([4]),
            "{name}: host 4 hears neither host 5 nor host 6 through its cut"
        );
    }
}

#[test]
fn an_unhealthy_observer_that_loses_a_sound_partition_names_none_of_its_owners_as_nominator_or_prober()
 {
    let lost_to_2: Vec<(u64, u64)> = members(FOUR_OF_THREE, 0)
        .into_iter()
        .map(|owner| (2, owner))
        .collect();
    let beside_3 = [&lost_to_2[..], &[(3, 1)]].concat();
    for (name, links) in [
        ("as nominator", lost_to_2),
        ("as prober of host 3", beside_3),
    ] {
        let mut hosts = zone(FOUR_OF_THREE);
        hold(&mut hosts, &[2], AT - 10 * H);
        cut_links(&mut hosts, &links, AT);
        hosts.run_until(AT);
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let seen = witnessed(&hosts, AT);
        eprintln!(
            "ROW\tan unhealthy observer cut from a sound partition of three, {name}\twitnesses of {:?}\tobservers that suspected themselves {suspecting:?}",
            seen.keys().collect::<Vec<_>>(),
        );
        let owners: Vec<u64> = seen.keys().copied().collect();
        assert_eq!(owners, [2], "{name}: the declaring host alone is named");
        assert!(!seen[&2].contains_key(&2), "{name}");
        assert_eq!(suspecting, BTreeSet::new(), "{name}");
    }
}

const HISTORIES: u64 = 128;

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    histories: u64,
    with_a_witness: u64,
    witnesses: u64,
    by_a_declaring_observer: u64,
    of_a_sound_owner: u64,
}

fn drawn_history(sizes: Sizes, seed: u64) -> Tally {
    let mut draws = SplitMix64::new(seed);
    let all = everyone(sizes);
    let pick = |draws: &mut SplitMix64, count: u64| -> Vec<u64> {
        let mut left = all.clone();
        (0..count.min(left.len() as u64))
            .map(|_| left.swap_remove(draws.below(left.len() as u64) as usize))
            .collect()
    };
    let partition = |draws: &mut SplitMix64| members(sizes, draws.below(sizes.len() as u64) as u32);
    let stopped = match draws.below(3) {
        0 => partition(&mut draws),
        1 => {
            let count = 1 + draws.below(3);
            pick(&mut draws, count)
        }
        _ => Vec::new(),
    };
    let held_count = draws.below(3);
    let held: Vec<u64> = pick(&mut draws, held_count)
        .into_iter()
        .filter(|h| !stopped.contains(h))
        .collect();
    let held_from = AT + draws.below(8) * H;
    let group = match draws.below(6) {
        0 => partition(&mut draws),
        1 => pick(&mut draws, 1),
        _ => Vec::new(),
    };
    let cut_from = AT + draws.below(4) * H;
    let heals = (draws.below(2) == 0).then(|| cut_from + (5 + draws.below(20)) * H);
    let mut hosts = zone(sizes);
    cut(&mut hosts, &group, cut_from, heals);
    hold(&mut hosts, &held, held_from);
    hosts.run_until(AT);
    assert_eq!(
        hosts.witnesses,
        [],
        "seed {seed}: a witness ahead of the faults"
    );
    stop(&mut hosts, &stopped);
    hosts.run_until(AT + WAIT * H);
    let cut_off = |observer: u64, owner: u64, at: u64| {
        let from_outside = group.contains(&owner) && !group.contains(&observer);
        let healed = heals.is_some_and(|heals| at >= heals + 6 * H);
        from_outside && at >= cut_from && !healed
    };
    let mut tally = Tally {
        histories: 1,
        with_a_witness: u64::from(!hosts.witnesses.is_empty()),
        witnesses: hosts.witnesses.len() as u64,
        ..Tally::default()
    };
    for witness in &hosts.witnesses {
        let observer = hosts.nodes[witness.observer].host.get();
        let owner = witness.owner.get();
        let faulted = stopped.contains(&owner)
            || held.contains(&owner)
            || cut_off(observer, owner, witness.at);
        tally.of_a_sound_owner += u64::from(!faulted);
        tally.by_a_declaring_observer += u64::from(held.contains(&observer));
        assert!(
            !stopped.contains(&observer),
            "seed {seed}: a stopped host minted a witness"
        );
    }
    tally
}

fn histories(sizes: Sizes, count: u64) -> Tally {
    let next = std::sync::atomic::AtomicU64::new(0);
    let total = std::sync::Mutex::new(Tally::default());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= count {
                        break;
                    }
                    let one = drawn_history(sizes, seed);
                    let mut total = total.lock().unwrap();
                    total.histories += one.histories;
                    total.with_a_witness += one.with_a_witness;
                    total.witnesses += one.witnesses;
                    total.by_a_declaring_observer += one.by_a_declaring_observer;
                    total.of_a_sound_owner += one.of_a_sound_owner;
                }
            });
        }
    });
    total.into_inner().unwrap()
}

#[test]
fn drawn_histories_of_stops_declarations_and_cuts_move_no_sound_owner() {
    let shapes: [(&str, Sizes, bool); 3] = [
        ("six agents in two partitions of three", &[3, 3], false),
        ("nine agents in three partitions of three", &[3, 3, 3], true),
        (
            "twelve agents in four partitions of three",
            FOUR_OF_THREE,
            true,
        ),
    ];
    for (name, sizes, quorum) in shapes {
        let tally = histories(sizes, HISTORIES);
        eprintln!("ROW\thistories of {name}\t{tally:?}");
        assert_eq!(tally.of_a_sound_owner, 0, "{name}");
        assert_eq!(tally.histories, HISTORIES, "{name}");
        assert_eq!(
            tally.witnesses > 0,
            quorum,
            "{name}: votes of two partitions other than the owner's"
        );
        assert_eq!(tally.by_a_declaring_observer > 0, quorum, "{name}");
    }
}

fn records_of(owners: &[u64], standbys: &[u64]) -> Vec<ShardRecord> {
    let pairs = owners
        .iter()
        .flat_map(|o| standbys.iter().map(move |s| (*o, *s)));
    let numbered = pairs.zip(1..);
    numbered
        .map(|((owner, standby), shard)| record(shard, owner, Some(standby)))
        .collect()
}

fn halves() -> (Vec<u64>, Vec<u64>) {
    let near = [members(FOUR_OF_THREE, 0), members(FOUR_OF_THREE, 1)].concat();
    let far = [members(FOUR_OF_THREE, 2), members(FOUR_OF_THREE, 3)].concat();
    (near, far)
}

#[test]
fn half_a_zone_that_tracks_one_partition_of_the_other_half_nominates_none_of_its_owners() {
    let (near, far) = halves();
    let owners = members(FOUR_OF_THREE, 0);
    let mut hosts = zone_of(FOUR_OF_THREE, records_of(&owners, &far));
    cut(&mut hosts, &near, AT, None);
    hosts.run_until(AT);
    assert_eq!(hosts.witnesses, [], "a witness ahead of the cut");
    let suspecting = watched(&mut hosts, AT + WAIT * H);
    let read = reading(&hosts, AT, &owners, suspecting);
    row(
        "half the partitions cut from the other half, one partition named by no record",
        &read,
    );
    assert_eq!(
        (&read.gone_nominated, read.pairs),
        (&vec![], (18, 0)),
        "hosts 2, 6 and 10 of partition 1 are named by no record and fall silent with the owners"
    );
    assert_eq!(read.suspecting, everyone(FOUR_OF_THREE));
}

#[test]
fn a_lost_partition_is_nominated_beside_a_spare_host_that_runs_and_left_to_a_person_beside_one_that_is_down()
 {
    let owners = members(FOUR_OF_THREE, 0);
    let standbys = [members(FOUR_OF_THREE, 2), members(FOUR_OF_THREE, 3)].concat();
    for (name, down, nominated) in [
        ("that runs", None, &owners[..]),
        ("that is down", Some(2), &[][..]),
    ] {
        let mut hosts = zone_of(FOUR_OF_THREE, records_of(&owners, &standbys));
        hosts.run_until(AT);
        let lost: Vec<u64> = owners.iter().copied().chain(down).collect();
        stop(&mut hosts, &lost);
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let read = reading(&hosts, AT, &owners, suspecting);
        row(
            &format!("a lost partition of three beside a spare host {name}"),
            &read,
        );
        assert_eq!(
            read.gone_nominated, nominated,
            "host 2 of partition 1, {name}"
        );
        let stopped = match down {
            Some(_) => survivors(FOUR_OF_THREE, &lost),
            None => Vec::new(),
        };
        assert_eq!(read.suspecting, stopped, "host 2 of partition 1, {name}");
    }
}

fn links_between(a: &[u64], b: &[u64]) -> Vec<(u64, u64)> {
    let pairs = a.iter().flat_map(|x| b.iter().map(move |y| (*x, *y)));
    pairs.collect()
}

#[test]
fn an_observer_cut_from_the_hosts_that_hear_a_cut_off_partition_nominates_none_of_its_owners() {
    let owners = members(FOUR_OF_THREE, 0);
    let beside = members(FOUR_OF_THREE, 1);
    let (_, far) = halves();
    let outside = survivors(FOUR_OF_THREE, &owners);
    let hearer = [2];
    let deaf: Vec<u64> = (outside.iter().copied()).filter(|h| *h != 2).collect();
    let rows = [
        (
            "the partition beside the owners hears them",
            [links_between(&owners, &far), links_between(&[12], &beside)].concat(),
        ),
        (
            "host 2 alone hears the owners",
            [links_between(&owners, &deaf), links_between(&[12], &hearer)].concat(),
        ),
    ];
    for (name, links) in rows {
        let mut hosts = zone(FOUR_OF_THREE);
        cut_links(&mut hosts, &links, AT);
        hosts.run_until(AT);
        assert_eq!(hosts.witnesses, [], "a witness ahead of the cut");
        let suspecting = watched(&mut hosts, AT + WAIT * H);
        let seen = witnessed(&hosts, AT);
        let by_12: Vec<u64> = (seen.iter())
            .filter(|(_, standbys)| standbys.contains_key(&12))
            .map(|(owner, _)| *owner)
            .collect();
        eprintln!(
            "ROW\tobserver 12 cut from the hosts that hear a cut-off partition, {name}\twitnesses {seen:?}\tobservers that suspected themselves {suspecting:?}"
        );
        assert_eq!(by_12, [0u64; 0], "{name}: {seen:?}");
        assert!(suspecting.contains(&12), "{name}: {suspecting:?}");
    }
}

#[test]
fn a_directory_that_moves_the_second_partition_of_a_half_split_starts_no_nomination() {
    let (near, _) = halves();
    let beside = members(FOUR_OF_THREE, 1);
    for behind in [4, 5, 6, 7, 8, 9] {
        let mut hosts = zone(FOUR_OF_THREE);
        cut(&mut hosts, &near, AT, None);
        hosts.run_until(AT);
        let mut suspecting = watched(&mut hosts, AT + behind * H);
        relisted(&mut hosts, FOUR_OF_THREE, &beside, 7);
        suspecting.extend(watched(&mut hosts, AT + WAIT * H));
        let seen = witnessed(&hosts, AT);
        eprintln!(
            "ROW\thalf the partitions cut from the other half, partition 1 moved {behind} windows behind\twitnesses {seen:?}\tobservers that suspected themselves {suspecting:?}"
        );
        assert_eq!(
            seen,
            BTreeMap::new(),
            "moved {behind} windows behind the cut"
        );
    }
}

#[test]
fn a_partition_whose_link_carries_in_every_second_window_keeps_its_owners() {
    let group: BTreeSet<u64> = members(FOUR_OF_THREE, 0).into_iter().collect();
    for every in [2, 3] {
        let mut hosts = zone(FOUR_OF_THREE);
        let inside: BTreeSet<usize> = group.iter().map(|&h| hosts.node(h)).collect();
        hosts.delivery_delays = Box::new(move |sent| {
            let parted = inside.contains(&sent.from) != inside.contains(&sent.to);
            let window = sent.at.saturating_sub(AT) / H;
            let carried = sent.at < AT || (window >= 3 && (window - 3).is_multiple_of(every));
            if parted && !carried {
                Vec::new()
            } else {
                vec![0]
            }
        });
        hosts.run_until(AT);
        let suspecting = watched(&mut hosts, AT + 60 * H);
        let seen = witnessed(&hosts, AT);
        eprintln!(
            "ROW\ta partition cut off for 3 windows whose link then carries in every {every}. window\twitnesses {seen:?}\tobservers that suspected themselves {suspecting:?}"
        );
        assert_eq!(seen, BTreeMap::new(), "every {every}. window");
    }
}

#[test]
fn one_host_that_hears_a_cut_off_partition_of_four_holds_every_takeover_off_at_sixteen_hosts() {
    let owners = members(FOUR_OF_FOUR, 0);
    let outside = survivors(FOUR_OF_FOUR, &owners);
    let mut named = BTreeMap::new();
    for &hearer in &outside {
        let deaf: Vec<u64> = (outside.iter().copied()).filter(|h| *h != hearer).collect();
        let mut hosts = zone(FOUR_OF_FOUR);
        cut_links(&mut hosts, &links_between(&owners, &deaf), AT);
        hosts.run_until(AT);
        watched(&mut hosts, AT + WAIT * H);
        let seen = witnessed(&hosts, AT);
        if !seen.is_empty() {
            named.insert(hearer, seen.keys().copied().collect::<Vec<u64>>());
        }
    }
    eprintln!(
        "ROW\ta sound partition of four that every host outside but one has lost, each hearer in turn\towners named by hearer {named:?}"
    );
    assert_eq!(
        named,
        BTreeMap::new(),
        "eleven hosts stand outside beside each observer"
    );
}
