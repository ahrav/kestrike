//! Each `Drawn` specifies a simulated host-agent run: initial state, network parameters, and scheduled events.

use std::collections::{BTreeMap, BTreeSet};

use super::agent::tests::{directory_stated, record};
use super::agent_hosts_tests::{H, Hosts, Q, Sent, Wire, watch_bounds};
use crate::failover::arbiter::Partition;
use crate::failover::detect::host::BOTH;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::storage::seeded::SplitMix64;

const AT: u64 = 12 * H;
const SILENT: u8 = 2;
const HEARD: u8 = 1;
const NONE: (bool, u8) = (false, 0);
const LOT: u64 = 1_000_000;
const NEW: u64 = 10_000_000;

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
}

pub(crate) fn drawn_of(seed: u64, sent: &Sent) -> u64 {
    let link = (sent.from as u64) << 12 | (sent.to as u64) << 3 | u64::from(sent.kind);
    let mut draws =
        SplitMix64::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ sent.at << 21 ^ link);
    draws.next_u64();
    draws.next_u64() >> 11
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    Cut {
        links: Vec<(u64, u64)>,
        from: u64,
        until: u64,
        what: u8,
    },
    Down {
        host: u64,
        from: u64,
        until: u64,
        lower: bool,
    },
    Pause {
        host: u64,
        from: u64,
        until: u64,
    },
    Relist {
        at: u64,
        version: Version,
        rekeyed: Vec<u64>,
    },
    Records {
        at: u64,
        off: Vec<usize>,
    },
    Mute {
        host: u64,
        from: u64,
        until: u64,
    },
    Distrust {
        host: u64,
        from: u64,
        until: u64,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Drawn {
    pub(crate) version: Version,
    pub(crate) nodes: Vec<(u64, u32)>,
    pub(crate) roles: Vec<(u64, u64)>,
    pub(crate) off: Vec<usize>,
    pub(crate) starts: Vec<u64>,
    pub(crate) seed: u64,
    pub(crate) lost: u64,
    pub(crate) delay: u64,
    pub(crate) copies: u64,
    pub(crate) events: Vec<Event>,
    pub(crate) fault: u64,
    pub(crate) until: u64,
}

fn key_of(h: u64, rekeyed: bool) -> [u8; 32] {
    [h as u8 ^ if rekeyed { 0xA5 } else { 0 }; 32]
}

fn stated(number: u64, version: &Version, rekeyed: &[u64]) -> Directory<HostProjection> {
    let placed: Vec<(Host, Partition)> = (version.placed.iter())
        .map(|&(h, at)| (host(h), Partition(at)))
        .collect();
    let key = |h: Host| key_of(h.get(), rekeyed.contains(&h.get()));
    directory_stated(number, (&placed, &[]), &version.retired, key, key)
}

fn listed(roles: &[(u64, u64)], off: &[usize]) -> Vec<ShardRecord> {
    let named = roles.iter().zip(1..).enumerate();
    let on = named.filter(|(at, _)| !off.contains(at));
    on.map(|(_, (&(owner, standby), shard))| record(shard, owner, Some(standby)))
        .collect()
}

type Cut = (BTreeSet<(u64, u64)>, u64, u64, u8);

enum Act<'a> {
    Stop(u64),
    Start(u64, bool),
    Pause(u64, u64),
    Relist(&'a Version, &'a [u64]),
    Records(&'a [usize]),
}

pub(crate) fn play(drawn: &Drawn) -> Hosts {
    play_by(drawn, &|_| BOTH, false, &|_| false)
}

fn advance(hosts: &mut Hosts, end: u64, done: &dyn Fn(&Hosts) -> bool) -> bool {
    while hosts.now < end {
        hosts.run_until(hosts.now + Q);
        if done(hosts) {
            return true;
        }
    }
    false
}

pub(crate) fn play_by(
    drawn: &Drawn,
    form: &dyn Fn(u64) -> u8,
    light: bool,
    done: &dyn Fn(&Hosts) -> bool,
) -> Hosts {
    let universe: Vec<(Host, Partition)> = (drawn.nodes.iter())
        .map(|&(h, at)| (host(h), Partition(at)))
        .collect();
    let all = listed(&drawn.roles, &[]);
    let mut bounds = watch_bounds();
    (bounds.detect.hosts, bounds.shards) = (universe.len().max(12), all.len().max(1));
    let mut hosts = Hosts::placed(&universe, all, bounds);
    hosts.set_records(listed(&drawn.roles, &drawn.off));
    hosts.relist(stated(1, &drawn.version, &[]));
    hosts.stagger(&drawn.starts);
    hosts.light = light;
    for (at, (h, _)) in drawn.nodes.iter().enumerate() {
        hosts.set_form(at, form(*h));
    }
    for (node, start) in hosts.nodes.iter_mut().zip(&drawn.starts) {
        node.paused_until = start - start % Q;
    }
    let numbers: Vec<u64> = drawn.nodes.iter().map(|(h, _)| *h).collect();
    let mut cuts: Vec<Cut> = Vec::new();
    let mut acts: Vec<(u64, Act<'_>)> = Vec::new();
    for event in &drawn.events {
        let node = |h: &u64| numbers.iter().position(|n| n == h).unwrap();
        match event {
            Event::Cut {
                links,
                from,
                until,
                what,
            } => cuts.push((links.iter().copied().collect(), *from, *until, *what)),
            Event::Down {
                host,
                from,
                until,
                lower,
            } => {
                acts.push((*from, Act::Stop(*host)));
                if *until != u64::MAX {
                    acts.push((*until, Act::Start(*host, *lower)));
                }
            }
            Event::Pause { host, from, until } => acts.push((*from, Act::Pause(*host, *until))),
            Event::Relist {
                at,
                version,
                rekeyed,
            } => acts.push((*at, Act::Relist(version, rekeyed))),
            Event::Records { at, off } => acts.push((*at, Act::Records(off))),
            Event::Mute { host, from, until } => hosts.mute.push((node(host), *from..*until)),
            Event::Distrust { host, from, until } => {
                hosts.distrust.push((node(host), *from..*until));
            }
        }
    }
    let (lost, delay, copies, seed) = (drawn.lost, drawn.delay, drawn.copies, drawn.seed);
    let heals = std::env::var("OZS_HEAL").is_ok_and(|v| v == "1");
    let senders = numbers.clone();
    hosts.delivery_delays = Box::new(move |sent: Sent| {
        let link = (senders[sent.from], senders[sent.to]);
        let draw = drawn_of(seed, &sent);
        let cut = |(links, from, until, what): &Cut| {
            let kind = [true, sent.kind == 0, sent.kind != 0, true, sent.kind == 3];
            let kind = kind[usize::from(*what)];
            let carries = *what == 3 && ((sent.at.saturating_sub(*until)) / H).is_multiple_of(3);
            let behind = sent.at >= *until && !carries && (*what == 3 || !heals);
            let held = (*from..*until).contains(&sent.at) || behind;
            kind && held && links.contains(&link)
        };
        if cuts.iter().any(cut) || draw % 1000 < lost {
            return Vec::new();
        }
        let first = (draw >> 10) % (delay + 1);
        match (draw >> 40) % 1000 < copies {
            true => vec![first, (draw >> 20) % (3 * H)],
            false => vec![first],
        }
    });
    acts.sort_by_key(|(at, _)| *at);
    let (mut number, mut keyed) = (1, Vec::new());
    let settled = std::env::var("OZS_PLACED").is_ok_and(|v| v == "1");
    let (mut current, mut off_now) = (&drawn.version, &drawn.off[..]);
    let named = |version: &Version, off: &[usize]| {
        let placed = |h: u64| version.placed.iter().any(|(n, _)| *n == h);
        let apart = |at: &usize| !placed(drawn.roles[*at].0) || !placed(drawn.roles[*at].1);
        let out = (0..drawn.roles.len()).filter(|at| off.contains(at) || (settled && apart(at)));
        listed(&drawn.roles, &out.collect::<Vec<usize>>())
    };
    for (at, act) in acts {
        if advance(&mut hosts, at.min(drawn.until), done) {
            return hosts;
        }
        let node = |h: u64| numbers.iter().position(|n| *n == h).unwrap();
        match act {
            Act::Stop(h) => hosts.nodes[node(h)].stopped = true,
            Act::Start(h, lower) => {
                let key = key_of(h, keyed.contains(&h));
                hosts.restart_agent_keyed(node(h), lower, key, at);
            }
            Act::Pause(h, until) => {
                let paused = &mut hosts.nodes[node(h)].paused_until;
                *paused = (*paused).max(until);
            }
            Act::Relist(version, rekeyed) => {
                number += 1;
                hosts.relist(stated(number, version, rekeyed));
                for &(h, _) in &drawn.nodes {
                    let turns = rekeyed.contains(&h) != keyed.contains(&h);
                    if turns && !hosts.nodes[node(h)].stopped {
                        let key = key_of(h, rekeyed.contains(&h));
                        hosts.restart_agent_keyed(node(h), false, key, at);
                    }
                }
                keyed = rekeyed.to_vec();
                current = version;
                if settled {
                    hosts.set_records(named(current, off_now));
                }
            }
            Act::Records(off) => {
                off_now = off;
                hosts.set_records(named(current, off_now));
            }
        }
    }
    advance(&mut hosts, drawn.until, done);
    hosts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Code {
    Heard,
    Behind,
    Unanswered,
    Standing,
    Once,
    Early,
    Untrue,
    Boot,
    Pause,
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) code: Code,
    pub(crate) observer: u64,
    pub(crate) owner: u64,
    pub(crate) at: u64,
    pub(crate) host: u64,
    pub(crate) when: u64,
    pub(crate) suspecting: bool,
    pub(crate) told: bool,
    pub(crate) reading: u8,
}

fn newer_heartbeats(hosts: &Hosts) -> BTreeMap<(usize, usize), Vec<u64>> {
    let mut heard: BTreeMap<(usize, usize), Vec<u64>> = BTreeMap::new();
    let mut newest: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    for taken in &hosts.first_deliveries {
        let last = newest.entry((taken.to, taken.from)).or_insert(0);
        if taken.sent >= *last {
            heard
                .entry((taken.to, taken.from))
                .or_default()
                .push(taken.turn);
        }
        *last = (*last).max(taken.sent);
    }
    heard
}

struct Standing<'a> {
    newest: &'a Wire,
    since: Option<u64>,
    run: Vec<&'a Wire>,
}

fn standing<'a>(answers: impl Iterator<Item = &'a Wire>) -> Option<Standing<'a>> {
    let mut held: Option<Standing<'a>> = None;
    for answer in answers {
        let (mut since, mut run) = match held.take() {
            Some(before) if answer.sent <= before.newest.sent => {
                held = Some(before);
                continue;
            }
            Some(before) => (before.since, before.run),
            None => (None, Vec::new()),
        };
        match answer.reading == SILENT {
            true => {
                since.get_or_insert(answer.taken);
                run.push(answer);
            }
            false => (since, run) = (None, Vec::new()),
        }
        held = Some(Standing {
            newest: answer,
            since,
            run,
        });
    }
    held
}

pub(crate) fn check(hosts: &Hosts) -> Vec<Finding> {
    let onset = u64::from(watch_bounds().detect.d) * H;
    let heard = newer_heartbeats(hosts);
    let mut findings = Vec::new();
    for witness in &hosts.witnesses {
        let (o, own) = (witness.observer, hosts.nodes[witness.observer].host);
        let Some(x) = hosts.nodes.iter().position(|n| n.host == witness.owner) else {
            continue;
        };
        let before = |at: &u64| *at <= witness.at;
        let view = (hosts.views.iter().rev()).find(|(at, node, _)| *node == o && before(at));
        let counted = (hosts.counts.iter().rev()).find(|(at, node, ..)| *node == o && before(at));
        let (Some((_, _, view)), Some((_, _, counted, _))) = (view, counted) else {
            continue;
        };
        let Some(&(_, inside)) = view.iter().find(|(h, _)| *h == witness.owner) else {
            continue;
        };
        let node_of = |h: Host| hosts.nodes.iter().position(|n| n.host == h);
        let outside: Vec<(usize, Host)> = (view.iter())
            .filter(|(h, at)| *at != inside && *h != own)
            .filter_map(|(h, _)| Some((node_of(*h)?, *h)))
            .collect();
        let mut found = |code: Code, host: u64, when: u64, (told, reading): (bool, u8)| {
            findings.push(Finding {
                code,
                observer: own.get(),
                owner: witness.owner.get(),
                at: witness.at,
                host,
                when,
                suspecting: witness.suspecting,
                told,
                reading,
            });
        };
        let about = |m: &&Wire| {
            m.verified && m.to == o && m.suspect == witness.owner.get() && before(&m.taken)
        };
        let asked = hosts.asked.get(&(o, witness.owner.get()));
        let last = asked.and_then(|times| times.iter().rev().find(|at| **at < witness.at));
        let last = last.copied().unwrap_or(witness.at);
        for &(r, name) in &outside {
            let times = heard.get(&(r, x)).map_or(&[][..], |times| &times[..]);
            let recent = times
                .iter()
                .rev()
                .find(|u| **u <= last && **u + onset > last);
            if let Some(&u) = recent {
                let said = |m: &&Wire| m.from == r && m.kind.is_multiple_of(2) && m.sent >= u;
                let told = hosts.wire.iter().filter(about).any(|m| said(&m));
                let heard = |m: &Wire| said(&m) && m.kind == 4 && m.reading == HEARD;
                let heard = hosts.wire.iter().filter(about).any(heard);
                found(Code::Heard, name.get(), u, (told, u8::from(heard)));
            }
        }
        if !witness.suspecting {
            let bounds = watch_bounds();
            let rest = u64::from(bounds.arbiter.rounds) * H + bounds.detect.jitter;
            let asked = |m: &&Wire| {
                let asks = m.from == o && m.from_boot == witness.boot && m.kind % 2 == 1;
                asks && m.suspect == witness.owner.get() && before(&m.sent)
            };
            let newest = hosts.wire.iter().filter(asked).max_by_key(|m| m.sent);
            let generation = newest.map(|m| m.generation);
            let vetoes = |m: &&Wire| {
                let answers =
                    m.asker_boot == witness.boot && outside.iter().any(|(r, _)| *r == m.from);
                let heard = m.kind == 4 && m.reading == HEARD && Some(m.generation) == generation;
                heard && answers && m.taken + rest > witness.at
            };
            if let Some(m) = hosts.wire.iter().filter(about).find(vetoes) {
                found(Code::Behind, hosts.nodes[m.from].host.get(), m.taken, NONE);
            }
            continue;
        }
        let required = (outside.iter()).filter(|(_, h)| counted.iter().all(|(c, _)| c != h));
        let mut first = 0;
        let mut whole = true;
        let mut lasts = Vec::new();
        for &(r, name) in required {
            let answers = hosts.wire.iter().filter(about);
            let answers =
                answers.filter(|m| m.from == r && m.kind == 4 && m.to_boot == witness.boot);
            let Some(held) = standing(answers) else {
                found(Code::Unanswered, name.get(), 0, NONE);
                whole = false;
                continue;
            };
            let Some(since) = held.since else {
                found(
                    Code::Standing,
                    name.get(),
                    held.newest.taken,
                    (false, held.newest.reading),
                );
                whole = false;
                continue;
            };
            first = first.max(since);
            let times = heard.get(&(r, x)).map_or(&[][..], |times| &times[..]);
            for answer in &held.run {
                let untrue = times
                    .iter()
                    .find(|u| **u <= answer.sent && **u + onset > answer.sent);
                if let Some(&u) = untrue {
                    found(Code::Untrue, name.get(), u, NONE);
                }
            }
            let later = |boot: u8| boot > held.newest.from_boot;
            let beats = hosts.first_deliveries.iter();
            let known = (beats.filter(|t| t.to == o && t.from == r && before(&t.turn)))
                .any(|t| later(t.boot))
                || (hosts.wire.iter())
                    .any(|m| m.to == o && m.from == r && before(&m.taken) && later(m.from_boot));
            if known {
                found(Code::Boot, name.get(), held.newest.sent, NONE);
            }
            lasts.push((name, held.newest.sent, held.run.len()));
        }
        if !whole {
            continue;
        }
        let mut twice = witness.at >= first.saturating_add(H);
        if !twice {
            found(Code::Early, 0, first, NONE);
        }
        for &(name, sent, answers) in &lasts {
            if sent < first || answers < 2 {
                found(Code::Once, name.get(), sent, NONE);
                twice = false;
            }
        }
        if !twice {
            continue;
        }
        let sent = lasts.iter().map(|(_, sent, _)| *sent).min();
        let start = sent.map_or(u64::MAX, |sent| sent.min(witness.at - H));
        let paused = |&&(node, _, to): &&(usize, u64, u64)| node == o && to > start && before(&to);
        if let Some(&(_, _, to)) = hosts.gaps.iter().find(paused) {
            found(Code::Pause, 0, to, NONE);
        }
        let counts: Vec<_> = (hosts.counts.iter())
            .filter(|(at, node, ..)| *node == o && before(at))
            .collect();
        for (at, (when, _, counted, _)) in counts.iter().enumerate() {
            let stood = counts.get(at + 1).is_none_or(|next| next.0 > start);
            let apart = counted.iter().find(|(_, at)| *at != inside);
            if let (true, true, Some((y, _))) = (witness.suspecting, stood, apart) {
                found(Code::Outside, y.get(), *when, NONE);
                break;
            }
        }
    }
    findings
}

const SHAPES: [&[u64]; 6] = [
    &[3, 3, 3, 3],
    &[4, 4, 4],
    &[2, 2, 2, 2],
    &[3, 3, 3],
    &[4, 3, 3, 2],
    &[3, 3, 2],
];

fn pick<T: Copy>(draws: &mut SplitMix64, of: &[T]) -> T {
    of[draws.below(of.len() as u64) as usize]
}

pub(crate) fn one_way(from: &[u64], to: &[u64]) -> Vec<(u64, u64)> {
    let pairs = from.iter().flat_map(|&a| to.iter().map(move |&b| (a, b)));
    pairs.filter(|(a, b)| a != b).collect()
}

pub(crate) fn both_ways(a: &[u64], b: &[u64]) -> Vec<(u64, u64)> {
    [one_way(a, b), one_way(b, a)].concat()
}

fn sparse(draws: &mut SplitMix64, version: &Version, inside: &[u64]) -> Vec<(u64, u64)> {
    let all: Vec<u64> = version.placed.iter().map(|(h, _)| *h).collect();
    let apart = |owner: u64| {
        let of = |h: u64| version.placed.iter().find(|(n, _)| *n == h).unwrap().1;
        let others = all.iter().copied().filter(|h| of(*h) != of(owner));
        others.collect::<Vec<u64>>()
    };
    let mut roles = Vec::new();
    for &owner in inside {
        for _ in 0..1 + draws.below(2) {
            roles.push((owner, pick(draws, &apart(owner))));
        }
    }
    for _ in 0..3 {
        let owner = pick(draws, &all);
        roles.push((owner, pick(draws, &apart(owner))));
    }
    roles.sort_unstable();
    roles.dedup();
    roles
}

fn primary(draws: &mut SplitMix64, version: &Version, s: u32, x: u64, fault: u64) -> Vec<Event> {
    let (inside, outside) = (version.members(s), version.outside(s));
    let mut hearers: Vec<u64> = (0..draws.below(3)).map(|_| pick(draws, &outside)).collect();
    hearers.sort_unstable();
    hearers.dedup();
    let deaf: Vec<u64> = (outside.iter().copied())
        .filter(|h| !hearers.contains(h))
        .collect();
    let beside: Vec<u64> = inside.iter().copied().filter(|h| *h != x).collect();
    let down = |host: u64| Event::Down {
        host,
        from: fault,
        until: u64::MAX,
        lower: false,
    };
    let mut events = Vec::new();
    match draws.below(8) {
        0 | 1 => events.extend(inside.iter().map(|&host| down(host))),
        2..=4 => {
            let link = match draws.below(4) {
                0 => one_way,
                _ => both_ways,
            };
            let cut = |links, from, until| Event::Cut {
                links,
                from,
                until,
                what: 0,
            };
            events.push(cut(link(&beside, &outside), fault, u64::MAX));
            events.push(cut(link(&[x], &deaf), fault, u64::MAX));
            match draws.below(4) {
                0 => {}
                1 => {
                    let from = fault + draws.below(H);
                    events.push(cut(link(&[x], &hearers), from, u64::MAX));
                }
                2 => {
                    let until = fault + 3 * H + draws.below(6 * H);
                    events.push(cut(link(&[x], &hearers), fault, until));
                }
                _ => events.push(cut(link(&[x], &hearers), fault, u64::MAX)),
            }
        }
        5 => {
            events.push(down(x));
            let more = draws.below(inside.len() as u64 - 1) as usize;
            events.extend(beside.iter().take(more).map(|&host| down(host)));
        }
        6 => events.push(Event::Cut {
            links: both_ways(&[x], &deaf),
            from: fault,
            until: u64::MAX,
            what: 0,
        }),
        _ => {}
    }
    events
}

fn relisted(draws: &mut SplitMix64, version: &Version, s: u32, joiner: (u64, u32)) -> Event {
    let (inside, outside) = (version.members(s), version.outside(s));
    let all: Vec<u64> = version.placed.iter().map(|(h, _)| *h).collect();
    let mut next = version.clone();
    let mut rekeyed = Vec::new();
    let place = |next: &mut Version, h: u64, at: u32| {
        next.placed.iter_mut().find(|(n, _)| *n == h).unwrap().1 = at;
    };
    match draws.below(6) {
        0 => {
            let to = (s + 1 + draws.below(u64::from(version.partitions()) - 1) as u32)
                % version.partitions();
            place(&mut next, pick(draws, &inside), to);
        }
        1 => place(&mut next, pick(draws, &outside), s),
        2 => next.placed.push(joiner),
        3 => next.retired.push(pick(draws, &all)),
        4 => {
            let gone = pick(draws, &outside);
            next.placed.retain(|(h, _)| *h != gone);
        }
        _ => rekeyed.push(pick(draws, &all)),
    }
    Event::Relist {
        at: 0,
        version: next,
        rekeyed,
    }
}

pub(crate) fn draw(seed: u64) -> Drawn {
    let mut draws = SplitMix64::new(seed ^ 0x0AC1_E5EE_D5ED_0001);
    let d = &mut draws;
    let mut mix = SplitMix64::new(seed ^ 0x0031_D0FA_11C1_A55E);
    let taught = |from: u64, parity: u64| (from..NEW).contains(&seed) && seed % 2 == parity;
    let wide = taught(3 * LOT, 0) || (seed >= NEW && mix.below(8) == 0);
    let third = taught(3 * LOT, 1) || (seed >= NEW && mix.below(8) == 0);
    let lot = (LOT..NEW).contains(&seed) || (seed >= NEW && mix.below(4) == 0);
    let shape = pick(d, &SHAPES);
    let version = Version::even(match wide {
        true => &[4, 4, 4, 4],
        false => shape,
    });
    let all: Vec<u64> = version.placed.iter().map(|(h, _)| *h).collect();
    let parts = u64::from(version.partitions());
    let s = d.below(parts) as u32;
    let (inside, outside) = (version.members(s), version.outside(s));
    let x = pick(d, &inside);
    let fault = AT + d.below(H);
    let joiner = (all.len() as u64 + 1, d.below(parts) as u32);
    let mut nodes = version.placed.clone();
    nodes.push(joiner);
    let mut roles = match d.below(4) {
        0 | 1 => full(&version),
        2 => ring(&version),
        _ => sparse(d, &version, &inside),
    };
    let joined = roles.len();
    roles.push((x, joiner.0));
    let starts = nodes.iter().map(|_| d.below(H)).collect();
    let mut events = primary(d, &version, s, x, fault);
    if third {
        for event in &mut events {
            if let Event::Cut { until, what, .. } = event {
                (*until, *what) = (fault + 3 * H, 3);
            }
        }
    }
    let time = |d: &mut SplitMix64| fault - 2 * H + d.below(14 * H);
    let ends = |d: &mut SplitMix64, from: u64, least: u64, most: u64| match d.below(3) {
        0 => u64::MAX,
        _ => from + least + d.below(most),
    };
    for _ in 0..d.below(3) {
        let set = |d: &mut SplitMix64| match d.below(5) {
            0 => vec![pick(d, &all)],
            1 => vec![x],
            2 => version.members(d.below(parts) as u32),
            3 => outside.clone(),
            _ => vec![pick(d, &outside)],
        };
        let (a, b) = (set(d), set(d));
        let from = time(d);
        let links = match d.below(3) {
            0 => one_way(&a, &b),
            _ => both_ways(&a, &b),
        };
        let until = ends(d, from, H / 5, 8 * H);
        events.push(Event::Cut {
            links,
            from,
            until,
            what: 0,
        });
    }
    if d.below(5) < 2 {
        let host = match d.below(3) {
            0 => x,
            1 => pick(d, &outside),
            _ => pick(d, &all),
        };
        let from = time(d);
        let until = match d.below(2) {
            0 => from + 1 + d.below(H / 2),
            _ => ends(d, from, H / 2, 6 * H),
        };
        let lower = d.below(2) == 0;
        events.push(Event::Down {
            host,
            from,
            until,
            lower,
        });
    }
    if d.below(3) == 0 {
        let from = fault + 2 * H + d.below(8 * H);
        let until = from + 8 * H / 5 + d.below(3 * H);
        let host = pick(d, &outside);
        events.push(Event::Pause { host, from, until });
    }
    if d.below(5) < 2 {
        let mut event = relisted(d, &version, s, joiner);
        if let Event::Relist { at, .. } = &mut event {
            *at = time(d);
        }
        events.push(event);
    }
    if d.below(3) == 0 {
        let gone: Vec<u64> = match d.below(3) {
            0 => vec![pick(d, &outside)],
            1 => inside.iter().copied().filter(|h| *h != x).take(1).collect(),
            _ => inside.iter().copied().filter(|h| *h != x).collect(),
        };
        let named = |role: &(u64, u64)| gone.contains(&role.0) || gone.contains(&role.1);
        let mut off: Vec<usize> = (0..roles.len()).filter(|at| named(&roles[*at])).collect();
        off.push(joined);
        let at = fault + d.below(10 * H);
        events.push(Event::Records { at, off });
        if d.below(2) == 0 {
            let at = at + H + d.below(6 * H);
            let off = Vec::new();
            events.push(Event::Records { at, off });
        }
    }
    if d.below(5) < 2 {
        let from = fault + d.below(5 * H);
        let until = from + 4 * H + d.below(8 * H);
        let host = pick(d, &outside);
        events.push(Event::Mute { host, from, until });
    }
    if d.below(3) == 0 {
        let from = fault - H + d.below(10 * H);
        let until = from + H / 2 + d.below(5 * H);
        let host = pick(d, &outside);
        events.push(Event::Distrust { host, from, until });
    }
    if seed >= NEW && mix.below(4) == 0 {
        let from = fault + 2 * H + mix.below(8 * H);
        let until = from + H + mix.below(H / 2);
        let host = pick(&mut mix, &outside);
        events.push(Event::Pause { host, from, until });
    }
    if lot {
        let mut lots = SplitMix64::new(seed ^ 0x10D5_0F1E_AD11_2850);
        let share = 5 + lots.below(11);
        for (at, &a) in all.iter().enumerate() {
            for &b in &all[at + 1..] {
                if lots.below(100) < share {
                    let (links, until) = (both_ways(&[a], &[b]), u64::MAX);
                    let what = match seed >= 2 * LOT {
                        true => lots.below(3) as u8,
                        false => 0,
                    };
                    events.push(Event::Cut {
                        links,
                        from: 0,
                        until,
                        what,
                    });
                }
            }
        }
    }
    Drawn {
        version,
        nodes,
        roles,
        off: vec![joined],
        starts,
        seed,
        lost: [0, 0, 0, 0, 0, 0, 50, 50, 100, 100][d.below(10) as usize],
        delay: [
            0,
            0,
            0,
            0,
            H / 2,
            H / 2,
            H / 2,
            3 * H / 2,
            3 * H / 2,
            3 * H / 2,
        ][d.below(10) as usize],
        copies: [0, 0, 0, 0, 0, 0, 0, 50, 50, 50][d.below(10) as usize],
        events,
        fault,
        until: fault + 24 * H,
    }
}

pub(crate) fn shrink(mut drawn: Drawn, holds: &dyn Fn(&Drawn) -> bool) -> Drawn {
    loop {
        let mut smaller = false;
        for at in (0..drawn.events.len()).rev() {
            let mut next = drawn.clone();
            next.events[at] = Event::Records {
                at: u64::MAX,
                off: Vec::new(),
            };
            if next.events[at] != drawn.events[at] && holds(&next) {
                (drawn, smaller) = (next, true);
            }
        }
        for field in 0..3 {
            let mut next = drawn.clone();
            let value = match field {
                0 => &mut next.lost,
                1 => &mut next.delay,
                _ => &mut next.copies,
            };
            if std::mem::take(value) != 0 && holds(&next) {
                (drawn, smaller) = (next, true);
            }
        }
        if !smaller {
            return drawn;
        }
    }
}

fn windows(drawn: &Drawn, at: u64) -> String {
    match at {
        u64::MAX => "the end".to_owned(),
        at => format!("{:.2}", (at as f64 - drawn.fault as f64) / H as f64),
    }
}

pub(crate) fn told(drawn: &Drawn) -> String {
    let w = |at: &u64| windows(drawn, *at);
    let mut lines = vec![format!(
        "hosts by partition {:?}, {} roles {:?}, seed {}, lost {} of 1000, delays up to {} us, copies {} of 1000, \
         times in windows behind the first fault",
        drawn.version.placed,
        drawn.roles.len(),
        &drawn.roles[..drawn.roles.len().min(12)],
        drawn.seed,
        drawn.lost,
        drawn.delay,
        drawn.copies
    )];
    for event in &drawn.events {
        lines.push(match event {
            Event::Cut {
                links,
                from,
                until,
                what,
            } => {
                let back = links.iter().all(|(a, b)| links.contains(&(*b, *a)));
                let first = links.first().map_or(0, |(a, _)| *a);
                let far: BTreeSet<u64> = (links.iter().filter(|(a, _)| *a == first))
                    .map(|(_, b)| *b)
                    .collect();
                let near: BTreeSet<u64> = (links.iter().filter(|(a, _)| !far.contains(a)))
                    .map(|(a, _)| *a)
                    .collect();
                let way = if back {
                    "both ways between"
                } else {
                    "one way from"
                };
                let what = [
                    "every datagram",
                    "heartbeats",
                    "probe messages",
                    "every datagram, and two windows in three behind its end",
                    "asks",
                ][usize::from(*what)];
                format!(
                    "cut {way} {near:?} and {far:?}, {what}, {} to {}",
                    w(from),
                    w(until)
                )
            }
            Event::Down {
                host,
                from,
                until,
                lower,
            } => format!(
                "host {host} down {} to {}, lower stamp {lower}",
                w(from),
                w(until)
            ),
            Event::Pause { host, from, until } => {
                format!("host {host} pauses {} to {}", w(from), w(until))
            }
            Event::Relist {
                at,
                version,
                rekeyed,
            } => format!(
                "directory at {}: placed {:?}, retired {:?}, rekeyed {rekeyed:?}",
                w(at),
                version.placed,
                version.retired
            ),
            Event::Records { at, .. } if *at == u64::MAX => continue,
            Event::Records { at, off } => {
                let gone: Vec<(u64, u64)> = off.iter().map(|at| drawn.roles[*at]).collect();
                format!("records at {}: without {gone:?}", w(at))
            }
            Event::Mute { host, from, until } => {
                format!(
                    "host {host} standby status absent {} to {}",
                    w(from),
                    w(until)
                )
            }
            Event::Distrust { host, from, until } => {
                format!("host {host} clock untrusted {} to {}", w(from), w(until))
            }
        });
    }
    lines.join("\n  ")
}

fn faults(hosts: &Hosts) -> Vec<Finding> {
    let kept =
        |finding: &Finding| finding.code != Code::Heard || (finding.suspecting && finding.told);
    check(hosts).into_iter().filter(kept).collect()
}

fn sweep(seeds: std::ops::Range<u64>) {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(16)) as u64;
    let found = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for thread in 0..threads {
            let (found, seeds) = (&found, seeds.clone());
            scope.spawn(move || {
                for seed in seeds.filter(|seed| seed % threads == thread) {
                    let drawn = draw(seed);
                    let Some(first) = faults(&play(&drawn)).first().copied() else {
                        continue;
                    };
                    let same = |f: &Finding| f.code == first.code;
                    let small = shrink(drawn, &|next| faults(&play(next)).iter().any(same));
                    let line = format!("seed {seed}: {first:?}\n  {}", told(&small));
                    found.lock().unwrap().push(line);
                }
            });
        }
    });
    let found = found.into_inner().unwrap();
    assert!(
        found.is_empty(),
        "{} drawn histories give a witness that breaks the rule:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn drawn_histories_give_no_witness_that_breaks_the_rule() {
    sweep(NEW..NEW + 3_000);
}

fn fixed(sizes: &[u64], roles: Vec<(u64, u64)>, events: Vec<Event>, seed: u64) -> Drawn {
    let version = Version::even(sizes);
    let mut nodes = version.placed.clone();
    nodes.push((nodes.len() as u64 + 1, 0));
    let starts = match seed {
        0 => vec![0; nodes.len()],
        seed => {
            let mut draws = SplitMix64::new(seed);
            nodes.iter().map(|_| draws.below(H)).collect()
        }
    };
    Drawn {
        version,
        nodes,
        roles,
        off: Vec::new(),
        starts,
        seed,
        lost: 0,
        delay: 0,
        copies: 0,
        events,
        fault: AT,
        until: AT + 16 * H,
    }
}

fn firsts(hosts: &Hosts) -> BTreeMap<(u64, u64), u64> {
    let mut firsts = BTreeMap::new();
    for witness in &hosts.witnesses {
        let pair = (
            hosts.nodes[witness.observer].host.get(),
            witness.owner.get(),
        );
        firsts.entry(pair).or_insert(witness.at);
    }
    firsts
}

fn unasked(mut drawn: Drawn) -> Drawn {
    let all: Vec<u64> = drawn.nodes.iter().map(|(h, _)| *h).collect();
    drawn.events.push(Event::Cut {
        links: one_way(&all, &all),
        from: 0,
        until: u64::MAX,
        what: 4,
    });
    drawn
}

#[test]
fn an_owner_that_two_hosts_past_the_draw_of_eight_hear_is_named_by_nobody() {
    let version = Version::even(&[4; 4]);
    let deaf: Vec<u64> = (version.outside(0).into_iter())
        .filter(|h| *h != 10 && *h != 12)
        .collect();
    let cut = Event::Cut {
        links: both_ways(&[1], &deaf),
        from: AT,
        until: u64::MAX,
        what: 0,
    };
    let drawn = fixed(&[4; 4], vec![(1, 3)], vec![cut], 0);
    let hosts = play(&drawn);
    assert_eq!(
        firsts(&hosts),
        BTreeMap::new(),
        "hosts 10 and 12 answer HEARD"
    );
    assert_eq!(faults(&hosts), []);
    let named: Vec<(u64, u64)> = firsts(&play(&unasked(drawn))).into_keys().collect();
    assert_eq!(
        named,
        [(3, 1)],
        "with every ask lost, the eight requests of host 3 pass hosts 10 and 12 and nine hosts answer DEAD"
    );
}

#[test]
fn a_lost_host_is_named_at_the_same_turn_with_the_asks_and_with_every_ask_lost() {
    for (sizes, seed) in [[2; 4], [3; 4], [4; 4]]
        .into_iter()
        .flat_map(|sizes| (1..=8).map(move |seed| (sizes, seed)))
    {
        let version = Version::even(&sizes);
        let down = Event::Down {
            host: 1,
            from: AT,
            until: u64::MAX,
            lower: false,
        };
        let drawn = fixed(&sizes, full(&version), vec![down], seed);
        let asked = firsts(&play(&drawn));
        let standbys = full(&version)
            .iter()
            .filter(|(owner, _)| *owner == 1)
            .count();
        assert_eq!(asked.len(), standbys, "{sizes:?}, seed {seed}: {asked:?}");
        assert_eq!(
            asked,
            firsts(&play(&unasked(drawn))),
            "{sizes:?}, seed {seed}"
        );
    }
}
