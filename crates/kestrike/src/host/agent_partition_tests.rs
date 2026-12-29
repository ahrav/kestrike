//! Each simulated host runs one agent.

use std::collections::{BTreeMap, BTreeSet};

use super::agent::tests::{directory_stated, host_key, record};
use super::agent_hosts_tests::{H, Hosts, Q, Sent, watch_bounds};
use crate::failover::arbiter::Partition;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::sim::host;
use crate::storage::seeded::SplitMix64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) placed: Vec<(u64, u32)>,
    pub(crate) retired: Vec<u64>,
}

impl Version {
    pub(crate) fn even(sizes: &[u64]) -> Self {
        let mut placed = Vec::new();
        for row in 0..sizes.iter().copied().max().unwrap() {
            for at in (0..sizes.len()).filter(|&at| row < sizes[at]) {
                placed.push((placed.len() as u64 + 1, at as u32));
            }
        }
        let retired = Vec::new();
        Self { placed, retired }
    }

    pub(crate) fn members(&self, partition: u32) -> Vec<u64> {
        let of = self.placed.iter().filter(|(_, at)| *at == partition);
        of.map(|(h, _)| *h).collect()
    }

    pub(crate) fn outside(&self, partition: u32) -> Vec<u64> {
        let of = self.placed.iter().filter(|(_, at)| *at != partition);
        of.map(|(h, _)| *h).collect()
    }

    pub(crate) fn partitions(&self) -> u32 {
        self.placed.iter().map(|(_, at)| at + 1).max().unwrap()
    }

    fn hosts(&self) -> Vec<(Host, Partition)> {
        let of = self.placed.iter();
        of.map(|&(h, at)| (host(h), Partition(at))).collect()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Fault {
    pub(crate) links: BTreeSet<(u64, u64)>,
    pub(crate) from: u64,
    pub(crate) until: u64,
    pub(crate) every: u64,
}

impl Fault {
    pub(crate) fn between(a: &[u64], b: &[u64], from: u64) -> Self {
        let pairs = a.iter().flat_map(|&x| b.iter().map(move |&y| (x, y)));
        Self {
            links: pairs.flat_map(|(x, y)| [(x, y), (y, x)]).collect(),
            from,
            until: u64::MAX,
            every: 1,
        }
    }

    fn cuts(&self, link: (u64, u64), at: u64) -> bool {
        let carries = at >= self.until && ((at - self.until) / H).is_multiple_of(self.every);
        at >= self.from && !carries && self.links.contains(&link)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct History {
    pub(crate) version: Version,
    pub(crate) roles: Vec<(u64, u64)>,
    pub(crate) starts: Vec<u64>,
    pub(crate) stops: Vec<(u64, u64)>,
    pub(crate) faults: Vec<Fault>,
    pub(crate) lost: u64,
    pub(crate) delay: u64,
    pub(crate) seed: u64,
    pub(crate) relists: Vec<(u64, Version)>,
    pub(crate) deaf: Vec<u64>,
    pub(crate) until: u64,
}

impl History {
    pub(crate) fn of(version: &Version, roles: Vec<(u64, u64)>, windows: u64) -> Self {
        Self {
            version: version.clone(),
            roles,
            starts: Vec::new(),
            stops: Vec::new(),
            faults: Vec::new(),
            lost: 0,
            delay: 0,
            seed: 1,
            relists: Vec::new(),
            deaf: Vec::new(),
            until: windows * H,
        }
    }

    pub(crate) fn drawn(mut self, seed: u64, lost: u64, delay: u64) -> Self {
        let mut draws = SplitMix64::new(seed ^ 0x5EED_0A20_13AB_CDEF);
        self.starts = (self.version.placed.iter())
            .map(|_| draws.below(H))
            .collect();
        (self.seed, self.lost, self.delay) = (seed, lost, delay);
        self
    }

    pub(crate) fn stopping(mut self, lost: &[u64], at: u64) -> Self {
        self.stops.extend(lost.iter().map(|&h| (h, at)));
        self
    }

    pub(crate) fn running(&self, h: u64, at: u64) -> bool {
        !(self.stops.iter()).any(|&(stopped, from)| stopped == h && from <= at)
    }
}

pub(crate) fn drawn_of(seed: u64, sent: &Sent) -> u64 {
    let link = (sent.from as u64) << 12 | (sent.to as u64) << 3 | u64::from(sent.kind);
    let mut draws =
        SplitMix64::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ sent.at << 21 ^ link);
    draws.next_u64();
    draws.next_u64() >> 11
}

fn stated(
    number: u64,
    version: &Version,
) -> crate::failover::zone_loop::directory::Directory<
    crate::failover::zone_loop::directory::HostProjection,
> {
    let placed = version.hosts();
    directory_stated(number, (&placed, &[]), &version.retired, host_key, host_key)
}

pub(crate) fn run(history: &History) -> Hosts {
    let placed = history.version.hosts();
    let records: Vec<ShardRecord> = (history.roles.iter().zip(1..))
        .map(|(&(owner, standby), shard)| record(shard, owner, Some(standby)))
        .collect();
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (placed.len().max(12), records.len().max(1));
    let mut hosts = Hosts::placed(&placed, records, bounds);
    hosts.relist(stated(1, &history.version));
    if !history.starts.is_empty() {
        hosts.stagger(&history.starts);
        for (node, start) in hosts.nodes.iter_mut().zip(&history.starts) {
            node.paused_until = start - start % Q;
        }
    }
    let numbers: Vec<u64> = history.version.placed.iter().map(|(h, _)| *h).collect();
    let (faults, lost, delay, seed) = (
        history.faults.clone(),
        history.lost,
        history.delay,
        history.seed,
    );
    let deaf = history.deaf.clone();
    hosts.delivery_delays = Box::new(move |sent| {
        let link = (numbers[sent.from], numbers[sent.to]);
        let draw = drawn_of(seed, &sent);
        let cut = faults.iter().any(|fault| fault.cuts(link, sent.at));
        let unread = sent.kind == 3 && deaf.contains(&link.1);
        match cut || unread || draw % 1000 < lost {
            true => Vec::new(),
            false => vec![(draw >> 10) % (delay + 1)],
        }
    });
    let mut events: Vec<(u64, usize, bool)> = (0..history.stops.len())
        .map(|at| (history.stops[at].1, at, true))
        .chain((0..history.relists.len()).map(|at| (history.relists[at].0, at, false)))
        .collect();
    events.sort_unstable();
    for (at, which, stops) in events {
        hosts.run_until(at.min(history.until));
        match stops {
            true => {
                let node = hosts.node(history.stops[which].0);
                hosts.nodes[node].stopped = true;
            }
            false => hosts.relist(stated(which as u64 + 2, &history.relists[which].1)),
        }
    }
    hosts.run_until(history.until);
    hosts
}

pub(crate) type Named = BTreeMap<(u64, u64), (u64, u64)>;

pub(crate) fn named(hosts: &Hosts) -> Named {
    let mut seen = Named::new();
    for witness in &hosts.witnesses {
        let observer = hosts.nodes[witness.observer].host.get();
        let times = seen
            .entry((observer, witness.owner.get()))
            .or_insert((witness.at, witness.at));
        times.1 = witness.at;
    }
    seen
}

pub(crate) fn sound(history: &History, hosts: &Hosts) -> BTreeSet<u64> {
    let running = |witness: &&super::agent_hosts_tests::Witness| {
        history.running(witness.owner.get(), witness.at)
    };
    let of = hosts.witnesses.iter().filter(running);
    of.map(|witness| witness.owner.get()).collect()
}

pub(crate) fn ring(version: &Version) -> Vec<(u64, u64)> {
    let all = &version.placed;
    let next = |at: usize| {
        let others = (1..all.len()).map(|by| all[(at + by) % all.len()]);
        let (owner, mine) = all[at];
        let apart = |(_, at): &(u64, u32)| *at != mine;
        others.filter(apart).map(move |(h, _)| (owner, h)).next()
    };
    (0..all.len()).filter_map(next).collect()
}

pub(crate) fn full(version: &Version) -> Vec<(u64, u64)> {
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

const AT: u64 = 30 * H;
const FOUR_OF_THREE: [u64; 4] = [3; 4];

fn suspecting(hosts: &Hosts, h: u64) -> bool {
    let left = hosts.nodes[hosts.node(h)]
        .agent
        .watch()
        .census()
        .suspect_left;
    left.is_some_and(|left| left > 0)
}

fn first_windows(history: &History, hosts: &Hosts, lost: &[u64]) -> Vec<Option<u64>> {
    let seen = named(hosts);
    let waits = |&&(owner, standby): &&(u64, u64)| {
        lost.contains(&owner) && history.running(standby, history.until)
    };
    let pairs = history.roles.iter().filter(waits);
    pairs
        .map(|&(owner, standby)| {
            let first = seen.get(&(standby, owner)).map(|(first, _)| *first);
            first.map(|first| first.saturating_sub(AT).div_ceil(H))
        })
        .collect()
}

fn lost_whole(sizes: &[u64], windows: u64) -> (History, Vec<u64>) {
    let version = Version::even(sizes);
    let lost = version.members(0);
    let history = History::of(&version, full(&version), 30 + windows).stopping(&lost, AT);
    (history, lost)
}

#[test]
fn every_standby_outside_a_lost_partition_names_its_owners_while_it_suspects_itself() {
    for sizes in [[3; 4], [4; 4], [12; 4]] {
        let (history, lost) = lost_whole(&sizes, 20);
        let hosts = run(&history);
        let firsts = first_windows(&history, &hosts, &lost);
        eprintln!(
            "ROW\ta lost partition of {}\tfirst witness in windows {firsts:?}",
            lost.len()
        );
        assert!(
            firsts.iter().all(|first| *first == Some(6)),
            "{sizes:?}: the third empty window closes in window 4, every host outside has answered at the \
             close in window 5 and again at the close in window 6: {firsts:?}"
        );
        assert_eq!(sound(&history, &hosts), BTreeSet::new(), "{sizes:?}");
        for h in history.version.outside(0) {
            assert!(
                suspecting(&hosts, h),
                "{sizes:?}: host {h} counts the lost hosts"
            );
        }
    }
}

#[test]
fn a_lost_partition_beside_one_more_lost_host_names_nobody() {
    let version = Version::even(&FOUR_OF_THREE);
    for (name, roles) in [
        ("a host that records name", full(&version)),
        ("a spare host", without(&version, 2)),
    ] {
        let lost = [version.members(0), vec![2]].concat();
        let history = History::of(&version, roles, 70).stopping(&lost, AT);
        let hosts = run(&history);
        assert_eq!(named(&hosts), Named::new(), "{name}: host 2 answers nobody");
    }
}

#[test]
fn a_partition_that_every_other_host_has_lost_is_named_while_its_hosts_run() {
    let version = Version::even(&FOUR_OF_THREE);
    let (inside, outside) = (version.members(0), version.outside(0));
    let mut history = History::of(&version, full(&version), 50);
    history.faults = vec![Fault::between(&inside, &outside, AT)];
    let hosts = run(&history);
    let firsts = first_windows(&history, &hosts, &inside);
    assert!(
        firsts
            .iter()
            .all(|first| first.is_some_and(|first| first <= 8)),
        "{firsts:?}"
    );
    let by_outside: BTreeSet<u64> = (named(&hosts).keys())
        .filter(|(observer, _)| outside.contains(observer))
        .map(|(_, owner)| *owner)
        .collect();
    assert_eq!(by_outside, inside.iter().copied().collect());
}

#[test]
fn half_the_partitions_cut_from_the_other_half_name_nobody() {
    let version = Version::even(&FOUR_OF_THREE);
    let near: Vec<u64> = [version.members(0), version.members(1)].concat();
    let far: Vec<u64> = [version.members(2), version.members(3)].concat();
    let mut history = History::of(&version, full(&version), 70);
    history.faults = vec![Fault::between(&near, &far, AT)];
    assert_eq!(named(&run(&history)), Named::new());
}

#[test]
fn a_zone_of_two_partitions_names_no_owner_of_its_lost_partition() {
    let (history, _) = lost_whole(&[6, 6], 40);
    assert_eq!(
        named(&run(&history)),
        Named::new(),
        "the hosts that answer stand in one partition"
    );
}

fn without(version: &Version, spare: u64) -> Vec<(u64, u64)> {
    let named = |(o, s): &(u64, u64)| *o != spare && *s != spare;
    full(version).into_iter().filter(named).collect()
}

#[test]
fn a_host_outside_a_lost_partition_that_holds_no_heartbeat_of_its_owners_holds_every_naming() {
    let version = Version::even(&FOUR_OF_THREE);
    let lost = version.members(0);
    let mut history = History::of(&version, without(&version, 2), 31).stopping(&lost, AT);
    let mut hosts = run(&history);
    let spare = hosts.node(2);
    hosts.restart_agent(spare);
    hosts.run_until(AT + 40 * H);
    history.until = AT + 40 * H;
    assert_eq!(
        named(&hosts),
        Named::new(),
        "host 2 started behind the loss"
    );
}

#[test]
fn a_dead_link_to_one_host_outside_a_lost_partition_holds_that_observer_alone() {
    let (mut history, lost) = lost_whole(&FOUR_OF_THREE, 20);
    history.faults = vec![Fault::between(&[2], &[3], AT)];
    let hosts = run(&history);
    let seen = named(&hosts);
    for &(owner, standby) in history
        .roles
        .iter()
        .filter(|(owner, _)| lost.contains(owner))
    {
        let held = standby == 2 || standby == 3;
        assert_eq!(
            seen.contains_key(&(standby, owner)),
            !held,
            "{standby} for {owner}"
        );
    }
}

#[test]
fn a_spare_cut_from_one_partition_holds_no_standby_that_it_answers() {
    let version = Version::even(&FOUR_OF_THREE);
    let lost = version.members(0);
    let mut roles: Vec<(u64, u64)> = ring(&version)
        .into_iter()
        .filter(|r| r.0 != 2 && r.1 != 2)
        .collect();
    roles.extend(lost.iter().flat_map(|&owner| [(owner, 6), (owner, 10)]));
    roles.dedup();
    let mut history = History::of(&version, roles, 50).stopping(&lost, AT);
    history.faults = vec![Fault::between(&[2], &version.members(2), 0)];
    let hosts = run(&history);
    let seen = named(&hosts);
    for &owner in &lost {
        for standby in [6, 10] {
            assert!(
                seen.contains_key(&(standby, owner)),
                "{standby} for {owner}: {seen:?}"
            );
        }
    }
}

#[test]
fn a_host_that_reads_no_ask_holds_the_naming_of_every_host_that_asks_it() {
    let (mut history, _) = lost_whole(&FOUR_OF_THREE, 40);
    history.deaf = vec![2];
    let seen = named(&run(&history));
    let others: Vec<_> = seen.keys().filter(|(observer, _)| *observer != 2).collect();
    assert_eq!(others, [&(0u64, 0u64); 0], "host 2 sends no answer");
}

fn halves(version: &Version) -> (Vec<u64>, Vec<u64>) {
    let near = [version.members(0), version.members(1)].concat();
    let far = [version.members(2), version.members(3)].concat();
    (near, far)
}

fn pairs(owners: &[u64], standbys: &[u64]) -> Vec<(u64, u64)> {
    let all = owners
        .iter()
        .flat_map(|o| standbys.iter().map(move |s| (*o, *s)));
    all.collect()
}

fn owners_named(hosts: &Hosts, owners: &[u64]) -> Vec<(u64, u64)> {
    let seen = named(hosts);
    let of = seen.keys().filter(|(_, owner)| owners.contains(owner));
    of.copied().collect()
}

#[test]
fn two_cuts_less_than_a_heartbeat_apart_name_no_owner_that_the_second_partition_hears() {
    let version = Version::even(&FOUR_OF_THREE);
    let (a, b) = (version.members(0), version.members(1));
    let (_, far) = halves(&version);
    let mut history = History::of(&version, vec![(1, 3), (5, 4), (9, 8)], 70);
    let phase = [7 * H / 10, 3 * H / 10, 0, 0];
    history.starts = (version.placed.iter())
        .map(|(_, at)| phase[*at as usize])
        .collect();
    history.faults = vec![
        Fault::between(&a, &far, AT + 6 * H / 10),
        Fault::between(&b, &far, AT + 14 * H / 10),
    ];
    let hosts = run(&history);
    assert_eq!(
        named(&hosts),
        Named::new(),
        "hosts 2, 6 and 10 hear owner 1 and answer nobody of partitions 2 and 3"
    );
}

#[test]
fn half_a_zone_that_tracks_one_partition_of_the_other_half_names_none_of_its_owners() {
    let version = Version::even(&FOUR_OF_THREE);
    let (near, far) = halves(&version);
    let mut history = History::of(&version, pairs(&version.members(0), &far), 70);
    history.faults = vec![Fault::between(&near, &far, AT)];
    assert_eq!(named(&run(&history)), Named::new());
}

#[test]
fn an_observer_cut_from_the_hosts_that_hear_a_cut_off_partition_names_none_of_its_owners() {
    let version = Version::even(&FOUR_OF_THREE);
    let (owners, beside) = (version.members(0), version.members(1));
    let (_, far) = halves(&version);
    let deaf: Vec<u64> = (version.outside(0).into_iter())
        .filter(|h| *h != 2)
        .collect();
    let rows = [
        (
            "the partition beside the owners hears them",
            vec![
                Fault::between(&owners, &far, AT),
                Fault::between(&[12], &beside, AT),
            ],
        ),
        (
            "host 2 alone hears the owners",
            vec![
                Fault::between(&owners, &deaf, AT),
                Fault::between(&[12], &[2], AT),
            ],
        ),
    ];
    for (name, faults) in rows {
        let mut history = History::of(&version, full(&version), 70);
        history.faults = faults;
        let hosts = run(&history);
        assert_eq!(owners_named(&hosts, &owners), [], "{name}");
        assert!(suspecting(&hosts, 12), "{name}");
    }
}

#[test]
fn a_directory_that_moves_the_second_partition_of_a_half_split_starts_no_naming() {
    let version = Version::even(&FOUR_OF_THREE);
    let (near, far) = halves(&version);
    let beside = version.members(1);
    for behind in [4, 5, 6, 7, 8, 9] {
        let mut moved = version.clone();
        for entry in moved.placed.iter_mut().filter(|(h, _)| beside.contains(h)) {
            entry.1 = 7;
        }
        let mut history = History::of(&version, full(&version), 70);
        history.faults = vec![Fault::between(&near, &far, AT)];
        history.relists = vec![(AT + behind * H, moved)];
        let hosts = run(&history);
        assert_eq!(
            named(&hosts),
            Named::new(),
            "moved {behind} windows behind the cut"
        );
    }
}

#[test]
fn a_partition_whose_link_carries_in_every_second_or_third_window_keeps_its_owners() {
    let version = Version::even(&FOUR_OF_THREE);
    for every in [2, 3] {
        let mut history = History::of(&version, full(&version), 90);
        history.faults = vec![Fault {
            until: AT + 3 * H,
            every,
            ..Fault::between(&version.members(0), &version.outside(0), AT)
        }];
        assert_eq!(named(&run(&history)), Named::new(), "every {every}. window");
    }
}

#[test]
fn one_host_that_hears_a_cut_off_partition_of_four_holds_every_naming_at_sixteen_hosts() {
    let version = Version::even(&[4; 4]);
    let (owners, outside) = (version.members(0), version.outside(0));
    for &hearer in &outside {
        let deaf: Vec<u64> = (outside.iter().copied()).filter(|h| *h != hearer).collect();
        let mut history = History::of(&version, full(&version), 70);
        history.faults = vec![Fault::between(&owners, &deaf, AT)];
        assert_eq!(
            named(&run(&history)),
            Named::new(),
            "host {hearer} hears the owners"
        );
    }
}

#[test]
fn an_answer_older_than_a_vote_s_life_ends_the_naming() {
    let (mut history, lost) = lost_whole(&FOUR_OF_THREE, 40);
    let askers: Vec<u64> = (history.version.outside(0).into_iter())
        .filter(|h| *h != 2)
        .collect();
    let stops = AT + 12 * H;
    history.faults = vec![Fault {
        links: askers.iter().map(|&h| (h, 2)).collect(),
        from: stops,
        until: u64::MAX,
        every: 1,
    }];
    let hosts = run(&history);
    let seen = named(&hosts);
    for &(owner, standby) in history
        .roles
        .iter()
        .filter(|(owner, _)| lost.contains(owner))
    {
        let (first, last) = seen[&(standby, owner)];
        assert!(first < stops, "{standby} names {owner} at {first}");
        assert!(
            last < stops + 5 * H,
            "host 2 takes no ask from {stops} on and a vote counts for three windows and a half: \
             {standby} names {owner} last at {last}"
        );
    }
}

#[test]
fn three_lost_owners_beside_a_host_of_their_partition_that_runs_are_named_by_nobody() {
    let version = Version::even(&[4; 4]);
    for (name, roles) in [
        ("a host that records name", full(&version)),
        ("a spare host", without(&version, 13)),
    ] {
        let history = History::of(&version, roles, 70).stopping(&[1, 5, 9], AT);
        let hosts = run(&history);
        assert_eq!(
            named(&hosts),
            Named::new(),
            "{name}: every host outside partition 0 hears host 13 of that partition"
        );
    }
}

#[test]
fn a_directory_that_moves_a_host_outside_a_lost_partition_starts_the_answers_anew() {
    let (mut history, lost) = lost_whole(&FOUR_OF_THREE, 20);
    let mut moved = history.version.clone();
    moved.placed.iter_mut().find(|(h, _)| *h == 12).unwrap().1 = 2;
    history.relists = vec![(AT + 4 * H + H / 2, moved)];
    let hosts = run(&history);
    let seen = named(&hosts);
    let pairs = history
        .roles
        .iter()
        .filter(|(owner, _)| lost.contains(owner));
    for &(owner, standby) in pairs {
        let first = seen[&(standby, owner)].0.saturating_sub(AT).div_ceil(H);
        let expected = if standby == 12 { 9 } else { 8 };
        assert_eq!(
            first, expected,
            "{standby} for {owner}: the new placement is taken in window 5 and round 1 is asked anew at the \
             close in window 6; every host has answered at the close in window 7 and again at the close in \
             window 8. Host 12 holds no vote of a moved host, so its probe cycle that opened in window 4 \
             reads UNKNOWN at the close in window 8, and it names at the next close"
        );
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) answered: usize,
    pub(crate) wrong: Vec<(u64, u64, u64, bool)>,
    pub(crate) race: Vec<(u64, u64, u64, u64, bool)>,
}

pub(crate) fn judged(history: &History, hosts: &Hosts) -> Judged {
    let onset = u64::from(watch_bounds().detect.d) * H;
    let partition = |h: u64| {
        history
            .version
            .placed
            .iter()
            .find(|(n, _)| *n == h)
            .map(|(_, at)| *at)
    };
    let mut heard: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for witness in &hosts.witnesses {
        heard.entry(witness.owner.get()).or_default();
    }
    let mut newest: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    for taken in &hosts.first_deliveries {
        let (owner, hearer) = (
            hosts.nodes[taken.from].host.get(),
            hosts.nodes[taken.to].host.get(),
        );
        let Some(times) = heard.get_mut(&owner) else {
            continue;
        };
        let last = newest.entry((taken.to, taken.from)).or_insert(0);
        if taken.sent >= *last && partition(hearer) != partition(owner) {
            times.push(taken.turn);
        }
        *last = (*last).max(taken.sent);
    }
    let mut judged = Judged::default();
    for witness in &hosts.witnesses {
        let (observer, owner) = (
            hosts.nodes[witness.observer].host.get(),
            witness.owner.get(),
        );
        let asked = hosts.asked.get(&(witness.observer, owner));
        let before = asked.and_then(|times| times.iter().rev().find(|at| **at < witness.at));
        let sent = before.copied().unwrap_or(witness.at);
        let times = &heard[&owner];
        let answered = witness.suspecting;
        judged.answered += usize::from(answered);
        if times.iter().any(|at| *at <= sent && at + onset > sent) {
            judged.wrong.push((observer, owner, witness.at, answered));
        } else if let Some(first) = times.iter().find(|at| **at > sent && **at <= witness.at) {
            let behind = witness.at - first;
            judged
                .race
                .push((observer, owner, witness.at, behind, answered));
        }
    }
    judged
}

#[test]
fn drawn_returns_of_an_owner_that_every_other_host_had_lost_give_no_wrong_naming() {
    let version = Version::even(&[4; 4]);
    let (inside, outside) = (version.members(0), version.outside(0));
    let mut draws = SplitMix64::new(2909);
    let (mut named_runs, mut raced) = (0, Vec::new());
    for seed in 1..=96 {
        let owner = inside[draws.below(4) as usize];
        let first = outside[draws.below(12) as usize];
        let second = outside[draws.below(12) as usize];
        let back = AT + 3 * H + draws.below(5 * H);
        let mut history = History::of(&version, full(&version), 45).drawn(seed, 0, 0);
        let cut = AT + draws.below(H);
        let mut returns = Fault::between(&[owner], &[first, second], cut);
        returns.until = back;
        let rest: Vec<u64> = (outside.iter().copied())
            .filter(|h| *h != first && *h != second)
            .collect();
        let others: Vec<u64> = inside.iter().copied().filter(|h| *h != owner).collect();
        history.faults = vec![
            Fault::between(&others, &outside, cut),
            Fault::between(&[owner], &rest, cut),
            returns,
        ];
        let hosts = run(&history);
        let judged = judged(&history, &hosts);
        assert_eq!(
            judged.wrong,
            [],
            "seed {seed}: hosts {first} and {second} hear owner {owner} again from {back}"
        );
        assert_eq!(
            judged.answered,
            hosts.witnesses.len(),
            "seed {seed}: each observer counts the four hosts of partition 0 and suspects itself"
        );
        named_runs += usize::from(!hosts.witnesses.is_empty());
        raced.extend(judged.race.iter().map(|race| race.3));
    }
    eprintln!(
        "ROW\tdrawn returns at sixteen hosts\truns with a witness {named_runs} of 96\twitnesses behind a heartbeat that came after the last round was asked {}\tthe longest time from that heartbeat to the witness {:?}",
        raced.len(),
        raced.iter().max()
    );
    assert!(
        named_runs > 48,
        "{named_runs} of 96 histories name an owner"
    );
    assert!(
        raced.iter().all(|behind| *behind < H),
        "a round is asked one window ahead of the tick that judges it: {raced:?}"
    );
}
