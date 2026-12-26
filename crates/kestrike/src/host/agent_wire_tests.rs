use super::{
    Agent, Inputs, OWN, REPORT_US, Synced, boot_of, keys, placement, record, reporting, slices,
    status,
};
use crate::failover::detect::tests::{bounds, clock};
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::Phase;
use crate::failover::sim::host;
use crate::host::HostGate;
use crate::host::link::{Inbound, Status};

const OWNER: u64 = 11;
const PROBER: u64 = 21;
const THIRD: u64 = 22;

fn agent_of(own: u64) -> Agent {
    let all = [OWN, 11, 12, 13, 14, 21, 22, 31];
    let peers: Vec<Host> = (all.into_iter())
        .filter(|peer| *peer != own)
        .map(host)
        .collect();
    Agent::new(
        &HostGate::qualified(),
        (host(own), boot_of(host(own)), 500),
        bounds(),
        keys(host(own), &peers),
        reporting(host(own), REPORT_US),
    )
    .unwrap()
}

struct Wire {
    hosts: Vec<u64>,
    agents: Vec<Agent>,
    beats: Vec<Vec<Vec<u8>>>,
    probes: Vec<Vec<Vec<u8>>>,
}

impl Wire {
    fn new(hosts: &[u64]) -> Self {
        Self {
            hosts: hosts.to_vec(),
            agents: hosts.iter().map(|&own| agent_of(own)).collect(),
            beats: vec![Vec::new(); hosts.len()],
            probes: vec![Vec::new(); hosts.len()],
        }
    }

    fn at(&self, own: u64) -> usize {
        self.hosts.iter().position(|&h| h == own).unwrap()
    }

    /// `cut(from, to)` drops the heartbeats and probe messages `from` sends `to`.
    fn turn(
        &mut self,
        (own, now): (u64, u64),
        statuses: &[Status],
        sync: Option<Synced<'_>>,
        cut: &dyn Fn(u64, u64) -> bool,
    ) -> Vec<(VolumeId, Inbound)> {
        let at = self.at(own);
        let beats = std::mem::take(&mut self.beats[at]);
        let probes = std::mem::take(&mut self.probes[at]);
        let out = self.agents[at].turn(
            now,
            Inputs {
                statuses,
                heartbeats: &slices(&beats),
                probes: &slices(&probes),
                sync,
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        for (peer, bytes) in out.heartbeats {
            let to = self.hosts.iter().position(|&h| host(h) == peer);
            if let Some(to) = to.filter(|_| !cut(own, peer.get())) {
                self.beats[to].push(bytes);
            }
        }
        for (peer, bytes) in out.probes {
            let to = self.hosts.iter().position(|&h| host(h) == peer);
            if let Some(to) = to.filter(|_| !cut(own, peer.get())) {
                self.probes[to].push(bytes.to_vec());
            }
        }
        out.messages
    }

    fn hears(&self, own: u64, of: u64, now: u64) -> bool {
        self.agents[self.at(own)].watch().hears(host(of), now)
    }
}

fn working(shard: u32, phase: Phase, now: u64) -> Status {
    Status {
        io: 1_000 + now,
        completions: 1_000 + now,
        ..status(shard, phase)
    }
}

fn waiting(shard: u32) -> Status {
    Status {
        pending: 0,
        ..status(shard, Phase::Standby)
    }
}

fn nominated(messages: &[(VolumeId, Inbound)], shard: u32) -> usize {
    let volume = record(shard, OWNER, None).active;
    let names = |(of, message): &&(VolumeId, Inbound)| {
        *of == volume && matches!(message, Inbound::Nominate(_))
    };
    messages.iter().filter(names).count()
}

#[derive(Clone, Copy)]
struct Order {
    period: u64,
    holds: bool,
    unheard_until: u64,
    late: (u64, u64),
    stops: Option<u64>,
}

const HEARD: Order = Order {
    period: 10,
    holds: false,
    unheard_until: 260,
    late: (600, 720),
    stops: None,
};

fn late_prober(order: Order) -> (usize, usize) {
    let mut records = vec![record(1, OWNER, Some(OWN))];
    if order.holds {
        records.push(record(2, PROBER, Some(THIRD)));
    }
    let placement = placement();
    let mut wire = Wire::new(&[OWNER, PROBER, THIRD, OWN]);
    let (mut heard, mut all) = (0, 0);
    for now in (0..=1_000).step_by(10) {
        let sync = || {
            (now == 0).then_some(Synced {
                records: &records,
                placement: &placement,
            })
        };
        let cut = |from: u64, to: u64| {
            let pair = |a: u64, b: u64| (from, to) == (a, b) || (from, to) == (b, a);
            let early = pair(OWNER, PROBER) && (200..order.unheard_until).contains(&now);
            let late = (pair(OWNER, OWN) || pair(OWNER, THIRD))
                && (order.late.0..order.late.1).contains(&now);
            early || late
        };
        if order.stops.is_none_or(|at| now < at) {
            let serving = [working(1, Phase::Serving, now)];
            wire.turn((OWNER, now), &serving, sync(), &cut);
        }
        if now < 240 || now.is_multiple_of(order.period) {
            let own = if now >= 240 {
                Phase::Held
            } else {
                Phase::Serving
            };
            let statuses = [working(2, own, now)];
            let fed = if order.holds { &statuses[..] } else { &[] };
            wire.turn((PROBER, now), fed, sync(), &cut);
        }
        wire.turn((THIRD, now), &[], sync(), &cut);
        let messages = wire.turn((OWN, now), &[waiting(1)], sync(), &cut);
        all += nominated(&messages, 1);
        if wire.hears(PROBER, OWNER, now) {
            heard += nominated(&messages, 1);
        }
    }
    (heard, all)
}

#[test]
fn a_prober_that_hears_the_owner_gives_the_standby_no_second_partition() {
    let rows = [(10, false), (10, true), (30, false), (30, true)];
    let order = |(period, holds)| Order {
        period,
        holds,
        ..HEARD
    };
    let sent = rows.map(|row| late_prober(order(row)));
    assert_eq!(sent, [(0, 0); 4], "each prompt prober, then each late one");
}

#[test]
fn a_prober_that_does_not_hear_the_owner_still_votes_dead() {
    for (period, holds) in [(10, false), (30, false), (30, true)] {
        let unheard = Order {
            period,
            holds,
            unheard_until: u64::MAX,
            ..HEARD
        };
        let (heard, all) = late_prober(unheard);
        assert_eq!(heard, 0, "{period} {holds}");
        assert!(all > 0, "{period} {holds}");
    }
}

#[test]
fn a_lost_owner_is_nominated_on_the_vote_of_a_late_prober() {
    for (period, holds) in [(10, false), (30, false), (30, true)] {
        let lost = Order {
            period,
            holds,
            late: (0, 0),
            stops: Some(600),
            ..HEARD
        };
        let (heard, all) = late_prober(lost);
        assert_eq!(heard, 0, "{period} {holds}");
        assert!(all > 0, "{period} {holds}");
    }
}
