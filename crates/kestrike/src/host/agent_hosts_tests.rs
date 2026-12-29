//! The simulation runs one [`Agent`] per host on a simulated network.

use super::HostGate;
use super::agent::tests::{directory, keys, record, reporting};
use super::agent::{Agent, HostSample, Inputs, Synced};
use super::link::tests::run;
use super::link::{Inbound, Status};
use super::time_namespace::Source;
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::WatchBounds;
use crate::failover::detect::probe;
use crate::failover::detect::tests::planted;
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::Phase;
use crate::failover::sim::host;
use crate::failover::withhold::{W_US, Withhold};
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::seeded::SplitMix64;

/// The detector window, 1 s.
pub(crate) const H: u64 = 1_000_000;
/// The time between two turns of one host, a quarter window.
pub(crate) const Q: u64 = H / 4;

pub(crate) fn watch_bounds() -> WatchBounds {
    WatchBounds {
        detect: DetectBounds {
            h: H,
            d: 3,
            tau: 0,
            jitter: H / 2,
            peer_grace: 2 * H,
            exit_windows: 2,
            dwell: 3 * H,
            hosts: 12,
        },
        arbiter: ArbiterBounds {
            h: H,
            holder_grace: H / 2,
            k: 2,
            rounds: 3,
            clock_age: 100 * H,
            dwell: 2 * H,
            hosts: 8,
        },
        shards: 16,
        per_tick: 4,
        self_suspect: crate::host::agent::SELF_SUSPECT,
    }
}

pub(crate) struct Process {
    pub(crate) shard: u32,
    volume: VolumeId,
    pub(crate) tenure: Option<(ShardGeneration, ActivatedEpoch)>,
    /// The host's local time of the tenure's last successful shard-record read.
    read_at: Option<u64>,
    withhold: Withhold,
    work: u64,
    /// The network time of the first turn whose [`Withhold::withholds`] held.
    pub(crate) withheld_at: Option<u64>,
    /// The process becomes eligible for a shard-record read when the host's local clock reaches `read_due`.
    read_due: u64,
    /// The network time of the last turn whose [`Withhold::withholds`] held.
    pub(crate) withheld_last: Option<u64>,
    /// The network time of the first turn after `withheld_at` whose [`Withhold::withholds`] was false.
    pub(crate) served_again_at: Option<u64>,
    /// The greatest age, at a turn whose [`Withhold::withholds`] held, of the withhold's peer read time.
    pub(crate) oldest_peer_read_us: u64,
}

impl Process {
    fn of(record: &ShardRecord, serving: bool) -> Self {
        let epoch = ActivatedEpoch::new(2 * record.attempts).unwrap();
        Self {
            shard: record.shard.get(),
            volume: record.active,
            tenure: serving.then_some((record.generation, epoch)),
            read_at: None,
            withhold: Withhold::default(),
            work: 0,
            withheld_at: None,
            read_due: 0,
            withheld_last: None,
            served_again_at: None,
            oldest_peer_read_us: 0,
        }
    }

    fn status(&self, now: u64) -> Status {
        let phase = match self.tenure {
            Some(_) => Phase::Serving,
            None => Phase::Standby,
        };
        let shard = Shard::new(self.shard).unwrap();
        Status {
            tenure: self.tenure,
            report_age_us: self.tenure.map(|_| 0),
            read_age_us: self.read_at.map(|at| now - at),
            io: self.work,
            completions: self.work,
            ..Status::idle(shard, self.volume, run(self.shard), phase)
        }
    }
}

#[derive(Clone)]
enum Datagram {
    Beat(Vec<u8>),
    Probe([u8; probe::LEN]),
}

struct Carried {
    arrives: u64,
    sent: u64,
    from: usize,
    boots: u8,
    first_copy: bool,
    sender_read: Option<u64>,
    datagram: Datagram,
}

pub(crate) struct Node {
    pub(crate) host: Host,
    pub(crate) agent: Agent,
    boots: u8,
    clock_skew: u64,
    pub(crate) reads_store: bool,
    pub(crate) stopped: bool,
    pub(crate) paused_until: u64,
    pub(crate) processes: Vec<Process>,
    inbox: Vec<Carried>,
    last_read_on_network_clock: Option<u64>,
    latest_read_of_a_sender_whose_heartbeat_arrived: Option<u64>,
    newest_sent_heartbeat_taken_from: Vec<Option<(u64, u64)>>,
    turned: Option<u64>,
    pub(crate) form: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Witness {
    pub(crate) at: u64,
    pub(crate) observer: usize,
    pub(crate) boot: u8,
    pub(crate) owner: Host,
    pub(crate) owner_heard_in_last_window: bool,
    pub(crate) suspecting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) at: u64,
    pub(crate) probe: bool,
    pub(crate) kind: u8,
    pub(crate) bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) turn: u64,
    pub(crate) to: usize,
    pub(crate) from: usize,
    pub(crate) sent: u64,
    pub(crate) boot: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wire {
    pub(crate) sent: u64,
    pub(crate) taken: u64,
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) from_boot: u8,
    pub(crate) to_boot: u8,
    pub(crate) asker_boot: u8,
    pub(crate) kind: u8,
    pub(crate) reading: u8,
    pub(crate) suspect: u64,
    pub(crate) generation: u64,
    pub(crate) verified: bool,
}

pub(crate) type Spans = Vec<(usize, std::ops::Range<u64>)>;
pub(crate) type Placed = Vec<(Host, Partition)>;

pub(crate) struct Hosts {
    pub(crate) now: u64,
    pub(crate) nodes: Vec<Node>,
    pub(crate) records: Vec<ShardRecord>,
    directory: Directory<HostProjection>,
    pub(crate) delivery_delays: Box<dyn FnMut(Sent) -> Vec<u64>>,
    pub(crate) cut_from_every_peer: Vec<(usize, std::ops::Range<u64>)>,
    pub(crate) witnesses: Vec<Witness>,
    pub(crate) first_deliveries: Vec<Taken>,
    pub(crate) reads_dated_late: Vec<(u64, usize)>,
    /// When a process reaches `read_due`, its next read eligibility begins `view_us` after the host's local `now`.
    /// [`Hosts::new`] sets `view_us` to `Q`, one turn.
    pub(crate) view_us: u64,
    pub(crate) asked: std::collections::BTreeMap<(usize, u64), Vec<u64>>,
    pub(crate) wire: Vec<Wire>,
    pub(crate) mute: Spans,
    pub(crate) distrust: Spans,
    pub(crate) views: Vec<(u64, usize, Placed)>,
    pub(crate) counts: Vec<(u64, usize, Placed, bool)>,
    pub(crate) gaps: Vec<(usize, u64, u64)>,
    pub(crate) booted: Vec<(usize, u8, u64)>,
    pub(crate) light: bool,
    turns: Vec<(u64, usize)>,
    bounds: WatchBounds,
}

fn counted(_: &Agent) -> Vec<(Host, Partition)> {
    Vec::new()
}

fn agent_of(own: Host, boots: u8) -> Agent {
    agent_under(own, boots, watch_bounds())
}

fn agent_under(own: Host, boots: u8, bounds: WatchBounds) -> Agent {
    let stamp = u64::from(boots) * 1_000;
    agent_keyed(own, (boots, stamp), bounds, [own.get() as u8; 32])
}

fn agent_keyed(own: Host, (boots, stamp): (u8, u64), bounds: WatchBounds, key: [u8; 32]) -> Agent {
    let mut boot = [0x40 | own.get() as u8; 16];
    boot[0] = boots;
    Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot, stamp),
        bounds,
        super::agent::Keys::of(&key),
        reporting(own, 3 * H),
    )
    .unwrap()
}

impl Hosts {
    pub(crate) fn new(hosts: usize, records: Vec<ShardRecord>) -> Self {
        let apart = |n: u64| (host(n), Partition(n as u32));
        let placement: Vec<(Host, Partition)> = (1..=hosts as u64).map(apart).collect();
        Self::placed(&placement, records, watch_bounds())
    }

    pub(crate) fn placed(
        placement: &[(Host, Partition)],
        records: Vec<ShardRecord>,
        bounds: WatchBounds,
    ) -> Self {
        let hosts = placement.len();
        let peers: Vec<Host> = placement.iter().map(|(peer, _)| *peer).collect();
        let nodes = (peers.iter().enumerate())
            .map(|(at, &own)| Node {
                host: own,
                agent: agent_under(own, 1, bounds),
                boots: 1,
                clock_skew: at as u64 * 7 * H,
                reads_store: true,
                stopped: false,
                paused_until: 0,
                processes: (records.iter())
                    .filter(|r| r.owner == own || r.standby == Some(own))
                    .map(|r| Process::of(r, r.owner == own))
                    .collect(),
                inbox: Vec::new(),
                last_read_on_network_clock: None,
                latest_read_of_a_sender_whose_heartbeat_arrived: None,
                newest_sent_heartbeat_taken_from: vec![None; hosts],
                turned: None,
                form: crate::failover::detect::host::BOTH,
            })
            .collect();
        Self {
            now: 0,
            nodes,
            records,
            directory: directory(1, placement),
            delivery_delays: Box::new(|_| vec![0]),
            cut_from_every_peer: Vec::new(),
            witnesses: Vec::new(),
            first_deliveries: Vec::new(),
            reads_dated_late: Vec::new(),
            view_us: Q,
            asked: std::collections::BTreeMap::new(),
            wire: Vec::new(),
            mute: Vec::new(),
            distrust: Vec::new(),
            views: Vec::new(),
            counts: Vec::new(),
            gaps: Vec::new(),
            booted: Vec::new(),
            light: false,
            turns: (0..hosts)
                .map(|at| (at as u64 * Q / hosts as u64, at))
                .collect(),
            bounds,
        }
    }

    pub(crate) fn set_form(&mut self, at: usize, form: u8) {
        let node = &mut self.nodes[at];
        node.form = form;
        node.agent.form(form);
    }

    pub(crate) fn relist(&mut self, directory: Directory<HostProjection>) {
        self.directory = directory;
    }

    pub(crate) fn stagger(&mut self, offsets: &[u64]) {
        self.turns = offsets.iter().map(|offset| offset % Q).zip(0..).collect();
        self.turns.sort_unstable();
    }

    pub(crate) fn node(&self, own: u64) -> usize {
        (self.nodes.iter())
            .position(|node| node.host == host(own))
            .unwrap()
    }

    fn send(&mut self, from: usize, to: Host, datagram: Datagram, sent: u64) {
        let to = self.nodes.iter().position(|node| node.host == to).unwrap();
        let cut = (self.cut_from_every_peer.iter())
            .any(|(node, span)| (*node == from || *node == to) && span.contains(&sent));
        if cut {
            return;
        }
        let sender_read = self.nodes[from].last_read_on_network_clock;
        if let Datagram::Probe(bytes) = &datagram
            && (bytes[2] == 1 || bytes[2] == 3)
        {
            let suspect = u64::from_be_bytes(bytes[28..36].try_into().unwrap());
            let times = self.asked.entry((from, suspect)).or_default();
            if times.last() != Some(&sent) {
                times.push(sent);
            }
        }
        let identity = Sent {
            from,
            to,
            at: sent,
            probe: matches!(datagram, Datagram::Probe(_)),
            kind: match &datagram {
                Datagram::Beat(_) => 0,
                Datagram::Probe(bytes) => bytes[2],
            },
            bytes: match &datagram {
                Datagram::Beat(bytes) => bytes.len(),
                Datagram::Probe(bytes) => bytes.len(),
            },
        };
        let boots = self.nodes[from].boots;
        for (copy, delay) in (self.delivery_delays)(identity).into_iter().enumerate() {
            self.nodes[to].inbox.push(Carried {
                arrives: sent + delay,
                sent,
                from,
                boots,
                first_copy: copy == 0,
                sender_read,
                datagram: datagram.clone(),
            });
        }
    }

    pub(crate) fn run_until(&mut self, end: u64) {
        while self.now < end {
            for turn in 0..self.turns.len() {
                let (offset, at) = self.turns[turn];
                self.turn(at, self.now + offset);
            }
            self.now += Q;
        }
    }

    fn turn(&mut self, at: usize, network: u64) {
        let view_us = self.view_us;
        let node = &mut self.nodes[at];
        if node.stopped {
            node.inbox.clear();
            return;
        }
        if network < node.paused_until {
            return;
        }
        let own = node.host;
        let now = network + node.clock_skew;
        let limit = self.bounds.detect.h + self.bounds.detect.jitter;
        if let Some(last) = node.turned.replace(network)
            && network - last > limit
        {
            self.gaps.push((at, last, network));
        }
        let within = |spans: &Spans| {
            (spans.iter()).any(|(node, span)| *node == at && span.contains(&network))
        };
        let (mute, distrusted) = (within(&self.mute), within(&self.distrust));
        if node.reads_store {
            let records = &self.records;
            let owned = |p: &Process| {
                let record = records.iter().find(|r| r.shard.get() == p.shard);
                record.is_some_and(|r| r.owner == own && r.active == p.volume)
            };
            node.processes.retain(|p| p.tenure.is_none() || owned(p));
        }
        for process in &mut node.processes {
            process.work += 1;
            if now < process.read_due {
                continue;
            }
            process.read_due = now + view_us;
            match (process.tenure, node.reads_store) {
                (None, _) => {}
                (Some(_), true) => {
                    process.read_at = Some(now);
                    process.withhold.refresh(now);
                    node.last_read_on_network_clock = Some(network);
                }
                (Some(_), false) => process.withhold.failed(now),
            }
        }
        let statuses: Vec<Status> = (node.processes.iter())
            .filter(|p| !mute || p.tenure.is_some())
            .map(|p| p.status(now))
            .collect();
        let (mut due, later): (Vec<_>, Vec<_>) =
            (node.inbox.drain(..)).partition(|carried| carried.arrives <= network);
        node.inbox = later;
        due.sort_by_key(|carried| carried.arrives);
        let mut beats: Vec<&[u8]> = Vec::new();
        let mut probes: Vec<&[u8]> = Vec::new();
        for carried in &due {
            match &carried.datagram {
                Datagram::Beat(bytes) => {
                    beats.push(bytes);
                    node.latest_read_of_a_sender_whose_heartbeat_arrived = node
                        .latest_read_of_a_sender_whose_heartbeat_arrived
                        .max(carried.sender_read);
                    let newest = &mut node.newest_sent_heartbeat_taken_from[carried.from];
                    if newest.is_none_or(|(sent, _)| carried.sent > sent) {
                        *newest = Some((carried.sent, network));
                    }
                    if carried.first_copy {
                        self.first_deliveries.push(Taken {
                            turn: network,
                            to: at,
                            from: carried.from,
                            sent: carried.sent,
                            boot: carried.boots,
                        });
                    }
                }
                Datagram::Probe(bytes) => {
                    probes.push(bytes);
                    if self.light {
                        continue;
                    }
                    let keys = self.directory.keys();
                    let key = |sender: Host| keys.probe(sender).map(|key| key.keyed());
                    self.wire.push(Wire {
                        verified: probe::open(bytes, own, key).is_ok(),
                        sent: carried.sent,
                        taken: network,
                        from: carried.from,
                        to: at,
                        from_boot: carried.boots,
                        to_boot: node.boots,
                        asker_boot: bytes[12],
                        kind: bytes[2],
                        reading: bytes[3],
                        suspect: u64::from_be_bytes(bytes[28..36].try_into().unwrap()),
                        generation: u64::from_be_bytes(bytes[40..48].try_into().unwrap()),
                    });
                }
            }
        }
        let sync = node.reads_store.then_some(Synced {
            records: &self.records,
            directory: &self.directory,
        });
        let inputs = Inputs {
            statuses: &statuses,
            other_version_statuses: 0,
            heartbeats: &beats,
            probes: &probes,
            sync,
            clock: match distrusted {
                true => Clock::Untrusted,
                false => Clock::Trusted { sampled_at: now },
            },
            wall_us: now,
            host: HostSample::UNAVAILABLE,
        };
        let out = node.agent.turn(now, inputs);
        let left = node.agent.watch().census().suspect_left;
        let suspecting = left.is_some_and(|left| left > 0);
        let view = node.agent.watch().placement();
        if !self.light {
            let seen = self.views.iter().rev().find(|(_, node, _)| *node == at);
            if seen.is_none_or(|(_, _, seen)| seen != view) {
                self.views.push((network, at, view.to_vec()));
            }
            let counted = counted(&node.agent);
            let seen = self.counts.iter().rev().find(|(_, node, ..)| *node == at);
            if seen.is_none_or(|(_, _, seen, was)| (seen, *was) != (&counted, suspecting)) {
                self.counts.push((network, at, counted, suspecting));
            }
        }
        let boot = node.boots;
        for (volume, message) in &out.messages {
            match message {
                Inbound::Peer { read_at } => {
                    let named = node.processes.iter_mut().find(|p| p.volume == *volume);
                    if let Some(process) = named {
                        process.withhold.peer(*read_at);
                    }
                }
                Inbound::Nominate(witness) => self.witnesses.push(Witness {
                    at: network,
                    observer: at,
                    boot,
                    owner: witness.target.owner,
                    owner_heard_in_last_window: false,
                    suspecting,
                }),
                Inbound::Request(_) => {}
            }
        }
        for process in &mut node.processes {
            if process.withhold.withholds(now) {
                process.withheld_at.get_or_insert(network);
                process.withheld_last = Some(network);
                let read_at = process.withhold.peer_read_at();
                let age = read_at.map_or(0, |at| now.saturating_sub(at));
                process.oldest_peer_read_us = process.oldest_peer_read_us.max(age);
            } else if process.withheld_at.is_some() {
                process.served_again_at.get_or_insert(network);
            }
        }
        let minted = (self.witnesses.iter_mut().rev()).take_while(|witness| witness.at == network);
        for witness in minted.filter(|witness| witness.observer == at) {
            let owner = (self.nodes.iter()).position(|node| node.host == witness.owner);
            let newest =
                owner.and_then(|owner| self.nodes[at].newest_sent_heartbeat_taken_from[owner]);
            witness.owner_heard_in_last_window = newest.is_some_and(|(_, turn)| turn + H > network);
        }
        let node = &self.nodes[at];
        let sent_to_a_process = (out.messages.iter())
            .filter_map(|(_, message)| match message {
                Inbound::Peer { read_at } => *read_at,
                _ => None,
            })
            .max();
        let dated = node.agent.watch().peer_read_at().max(sent_to_a_process);
        let skew = node.clock_skew;
        let read = node.latest_read_of_a_sender_whose_heartbeat_arrived;
        if dated.is_some_and(|dated| read.is_none_or(|read| dated > read + skew)) {
            self.reads_dated_late.push((network, at));
        }
        for (to, bytes) in out.heartbeats {
            self.send(at, to, Datagram::Beat(bytes), network);
        }
        for (to, bytes) in out.probes {
            self.send(at, to, Datagram::Probe(bytes), network);
        }
    }

    fn serve(&mut self, at: usize, shard: u32) {
        let record = (self.records.iter())
            .find(|r| r.shard.get() == shard)
            .unwrap();
        let node = &mut self.nodes[at];
        node.processes.retain(|p| p.shard != shard);
        node.processes.push(Process::of(record, true));
    }

    pub(crate) fn take_over(&mut self, shard: u32) {
        let record = (self.records.iter_mut())
            .find(|r| r.shard.get() == shard)
            .unwrap();
        record.owner = record.standby.take().unwrap();
        record.attempts += 1;
        let taker = record.owner;
        let at = self.nodes.iter().position(|node| node.host == taker);
        self.serve(at.unwrap(), shard);
    }

    pub(crate) fn flip_to_spare(&mut self, shard: u32, spare: u64) {
        let record = (self.records.iter_mut())
            .find(|r| r.shard.get() == shard)
            .unwrap();
        let volume = VolumeId::new(&format!("vol-{:02x}", 0xa0 + shard)).unwrap();
        record.spare = Some((volume, host(spare)));
        *record = crate::failover::flip::flipped(record).unwrap();
        record.attempts = 1;
        let at = self.node(spare);
        self.serve(at, shard);
    }

    pub(crate) fn restart_agent(&mut self, at: usize) {
        let node = &mut self.nodes[at];
        node.boots += 1;
        node.agent = agent_under(node.host, node.boots, self.bounds);
        node.agent.form(node.form);
    }

    pub(crate) fn restart_agent_keyed(&mut self, at: usize, lower: bool, key: [u8; 32], now: u64) {
        let node = &mut self.nodes[at];
        node.boots += 1;
        let stamp = match lower {
            true => 500 - u64::from(node.boots),
            false => u64::from(node.boots) * 1_000,
        };
        node.agent = agent_keyed(node.host, (node.boots, stamp), self.bounds, key);
        node.agent.form(node.form);
        (node.stopped, node.turned) = (false, None);
        self.booted.push((at, node.boots, now));
    }

    pub(crate) fn set_records(&mut self, records: Vec<ShardRecord>) {
        for record in &records {
            for node in &mut self.nodes {
                let (owns, stands_by) =
                    (record.owner == node.host, record.standby == Some(node.host));
                let held = node.processes.iter().any(|p| p.shard == record.shard.get());
                if (owns || stands_by) && !held {
                    node.processes.push(Process::of(record, owns));
                }
            }
        }
        self.records = records;
    }

    fn name_standby(&mut self, shard: u32, at: usize) {
        let record = (self.records.iter_mut())
            .find(|r| r.shard.get() == shard)
            .unwrap();
        let node = &mut self.nodes[at];
        let held = node.processes.iter().any(|p| p.shard == shard);
        if record.standby.is_none() && record.owner != node.host && !held {
            record.standby = Some(node.host);
            node.processes.push(Process::of(record, false));
        }
    }

    pub(crate) fn withheld_at(&self, own: u64, shard: u32) -> Option<u64> {
        let node = &self.nodes[self.node(own)];
        let process = node.processes.iter().find(|p| p.shard == shard);
        process.unwrap().withheld_at
    }
}

const DISPLACED_AT: u64 = 10 * H;

/// Host 1's store reads fail starting at `DISPLACED_AT`. Its last read succeeded one turn earlier, so its age
/// first exceeds `W_US` at the turn `DISPLACED_AT + W_US`.
fn displaced(records: Vec<ShardRecord>, displace: impl FnOnce(&mut Hosts)) -> Hosts {
    let mut hosts = Hosts::new(3, records);
    hosts.run_until(DISPLACED_AT);
    hosts.nodes[0].reads_store = false;
    displace(&mut hosts);
    hosts.run_until(DISPLACED_AT + 60 * H);
    assert_eq!(hosts.reads_dated_late, []);
    hosts
}

#[test]
fn a_displaced_owner_that_no_record_names_withholds_when_a_named_one_does() {
    let named = vec![record(1, 1, Some(2)), record(2, 3, Some(1))];
    let named = displaced(named, |hosts| hosts.take_over(1));
    assert_eq!(named.withheld_at(1, 1), Some(DISPLACED_AT + W_US));
    let unnamed = displaced(vec![record(1, 1, Some(2))], |hosts| hosts.take_over(1));
    assert_eq!(unnamed.records[0].owner, host(2));
    assert_eq!(unnamed.records[0].standby, None);
    assert_eq!(unnamed.withheld_at(1, 1), Some(DISPLACED_AT + W_US));
}

#[test]
fn an_owner_displaced_by_a_flip_to_a_spare_on_another_host_withholds() {
    let records = vec![record(1, 1, None)];
    let flipped = displaced(records, |hosts| hosts.flip_to_spare(1, 3));
    assert_eq!(flipped.records[0].owner, host(3));
    assert_eq!(flipped.withheld_at(1, 1), Some(DISPLACED_AT + W_US));
}

#[test]
fn an_owner_of_three_shards_all_taken_over_withholds_each_tenure() {
    let records = vec![
        record(1, 1, Some(2)),
        record(2, 1, Some(3)),
        record(3, 1, Some(2)),
    ];
    let taken = displaced(records, |hosts| {
        (1..=3).for_each(|shard| hosts.take_over(shard))
    });
    for shard in 1..=3 {
        assert_eq!(taken.withheld_at(1, shard), Some(DISPLACED_AT + W_US));
    }
}

const STORE_CUT_AT: u64 = 20 * H;
const OUTAGE_END: u64 = STORE_CUT_AT + 120 * H;
const HOST_1_LAST_ANSWERED_READ: u64 = 17_500_000;
const HOST_2_LAST_ANSWERED_READ: u64 = 25_125_000;

fn two_owners_at_the_shipped_view_period() -> Hosts {
    let mut hosts = Hosts::new(2, vec![record(1, 1, Some(2)), record(2, 2, Some(1))]);
    hosts.view_us = super::duties::VIEW_US;
    hosts.delivery_delays = Box::new(|_| vec![H]);
    hosts
}

fn serving_process(hosts: &Hosts, own: u64) -> &Process {
    let node = &hosts.nodes[hosts.node(own)];
    let serving = node.processes.iter().find(|p| p.tenure.is_some());
    serving.expect("the host serves a shard")
}

#[test]
fn an_owner_cut_off_six_seconds_ahead_of_its_peer_serves_again_ten_seconds_behind_its_read() {
    let mut hosts = two_owners_at_the_shipped_view_period();
    hosts.run_until(STORE_CUT_AT);
    hosts.nodes[0].reads_store = false;
    hosts.run_until(STORE_CUT_AT + 6 * H);
    hosts.nodes[1].reads_store = false;
    hosts.run_until(OUTAGE_END);
    assert_eq!(hosts.reads_dated_late, []);
    let early = serving_process(&hosts, 1);
    let withheld_at = early.withheld_at.expect("the early owner withholds");
    assert!(
        HOST_1_LAST_ANSWERED_READ + 5 * H < withheld_at && withheld_at < STORE_CUT_AT + 6 * H,
        "the early owner first withholds at {withheld_at}"
    );
    let served_again_at = early.served_again_at;
    let served_again_at = served_again_at.expect("the early owner serves again in the outage");
    assert!(
        STORE_CUT_AT + 6 * H < served_again_at
            && served_again_at <= HOST_2_LAST_ANSWERED_READ + 10 * H + Q,
        "the early owner serves again at {served_again_at}"
    );
    assert!(
        early.withheld_last < Some(served_again_at),
        "the early owner withholds again at {:?}",
        early.withheld_last
    );
    assert_eq!(serving_process(&hosts, 2).withheld_at, None);
}

#[test]
fn an_owner_cut_off_alone_beside_one_peer_at_the_shipped_view_period_withholds_to_the_end() {
    let mut hosts = two_owners_at_the_shipped_view_period();
    hosts.run_until(STORE_CUT_AT);
    hosts.nodes[0].reads_store = false;
    hosts.run_until(OUTAGE_END);
    assert_eq!(hosts.reads_dated_late, []);
    let alone = serving_process(&hosts, 1);
    let withheld_at = alone.withheld_at.expect("the owner withholds");
    assert!(
        HOST_1_LAST_ANSWERED_READ + 5 * H < withheld_at && withheld_at < STORE_CUT_AT + 6 * H,
        "the owner first withholds at {withheld_at}"
    );
    assert_eq!(
        (alone.served_again_at, alone.withheld_last),
        (None, Some(OUTAGE_END - Q)),
        "the owner withholds at each of its turns from the first to the last"
    );
    assert!(
        alone.oldest_peer_read_us > W_US,
        "premise: at one turn the youngest peer read the owner holds is older than W_US, {} us",
        alone.oldest_peer_read_us
    );
    assert_eq!(serving_process(&hosts, 2).withheld_at, None);
}

pub(crate) const HISTORY_END: u64 = 40 * H;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Never,
    /// Until host 1 stops at the drawn time, the history applies its usual host faults to host 1 and delivery
    /// faults to its datagrams.
    Disturbed,
    /// Until host 1 stops at the drawn time, the history keeps all peer links intact, limits pauses and restarts to
    /// other hosts, and delivers each datagram from host 1 exactly once with zero delay.
    HeardInOrder,
}

/// `seed` drives separate draws for datagram delivery and host events. With a stop, host 1 stops for good at the
/// returned time.
pub(crate) fn history(seed: u64, stop: Stop) -> (Hosts, Option<u64>) {
    let records = vec![
        record(1, 1, Some(2)),
        record(2, 3, Some(4)),
        record(3, 5, Some(6)),
    ];
    let mut hosts = Hosts::new(6, records);
    let spared = stop == Stop::HeardInOrder;
    hosts.delivery_delays = Box::new(move |sent: Sent| {
        let identity = (sent.from as u64) << 60
            | (sent.to as u64) << 56
            | u64::from(sent.probe) << 55
            | sent.at;
        let mut fate = SplitMix64::new(seed ^ identity.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        match fate.below(20) {
            _ if spared && sent.from == 0 => vec![0],
            0 | 1 => vec![],
            2 => vec![Q * (1 + fate.below(8))],
            3 => vec![0, Q * (1 + fate.below(12))],
            _ => vec![0],
        }
    });
    let mut draw = SplitMix64::new(seed ^ 0x5EED);
    let stopped_at = (stop != Stop::Never).then(|| (10 + draw.below(20)) * H);
    let mut outage = false;
    while hosts.now < HISTORY_END {
        let at = draw.below(6) as usize;
        let shard = 2 + draw.below(2) as usize;
        let span = Q * (1 + draw.below(20));
        match draw.below(64) {
            0 | 1 if spared && at == 0 => {}
            2 if spared => {}
            0 => hosts.nodes[at].paused_until = hosts.now + span,
            1 => hosts.restart_agent(at),
            2 => hosts
                .cut_from_every_peer
                .push((at, hosts.now..hosts.now + span)),
            3 => hosts.nodes[at].reads_store = !hosts.nodes[at].reads_store,
            4 => {
                outage = !outage;
                hosts
                    .nodes
                    .iter_mut()
                    .for_each(|node| node.reads_store = !outage);
            }
            5 if hosts.records[shard - 1].standby.is_some() => hosts.take_over(shard as u32),
            6 => hosts.name_standby(shard as u32, at),
            _ => {}
        }
        if stopped_at == Some(hosts.now) {
            hosts.nodes[0].stopped = true;
        }
        hosts.run_until(hosts.now + Q);
    }
    (hosts, stopped_at)
}

const HISTORIES: u64 = 300;

#[test]
fn no_agent_dates_a_peer_read_later_than_the_last_read_of_a_host_whose_heartbeat_reached_it() {
    let late = |seed: u64| history(seed, Stop::Never).0.reads_dated_late.len();
    let histories: Vec<u64> = (0..HISTORIES).filter(|&seed| late(seed) > 0).collect();
    assert_eq!(
        histories, [0u64; 0],
        "histories with a peer read dated late"
    );
    let planted = planted("read-by-last-sent", || {
        (0..HISTORIES).filter(|&seed| late(seed) > 0).count()
    });
    assert!(
        planted > 0,
        "a read dated by the last sent heartbeat is late in no history"
    );
}

const OWNER: usize = 0;
const STANDBY: usize = 1;
const CUT_AT: u64 = 10 * H;
const STANDBY_TURNS_BEHIND_OWNER: u64 = Q / 6;

fn six() -> Hosts {
    Hosts::new(6, vec![record(1, 1, Some(2))])
}

fn witnesses_of(hosts: &Hosts, owner: usize) -> impl Iterator<Item = u64> + '_ {
    let owner = hosts.nodes[owner].host;
    (hosts.witnesses.iter())
        .filter(move |witness| witness.owner == owner)
        .map(|witness| witness.at)
}

fn minted_once_the_standby_took_a_heartbeat_sent_from(
    hosts: &Hosts,
    (owner, standby): (usize, usize),
    from: u64,
) -> Vec<u64> {
    let heard = (hosts.first_deliveries.iter())
        .find(|taken| (taken.to, taken.from) == (standby, owner) && taken.sent >= from)
        .map(|taken| taken.turn)
        .expect("the standby takes a heartbeat the owner sent behind its return");
    witnesses_of(hosts, owner)
        .filter(|at| *at >= heard)
        .collect()
}

fn cut(start_quarters: u64, quarters: u64) -> Vec<u64> {
    let mut hosts = six();
    let start = CUT_AT + start_quarters * Q;
    let end = start + quarters * Q;
    hosts.cut_from_every_peer.push((OWNER, start..end));
    hosts.run_until(end + 12 * H);
    minted_once_the_standby_took_a_heartbeat_sent_from(&hosts, (OWNER, STANDBY), end)
}

#[test]
fn no_witness_is_minted_once_the_standby_took_a_heartbeat_of_an_owner_cut_for_two_to_four_windows()
{
    let rows = || (9..=15).flat_map(|quarters| (0..4).map(move |start| (start, quarters)));
    let minted = || rows().filter(|&(start, quarters)| !cut(start, quarters).is_empty());
    assert_eq!(
        minted().collect::<Vec<_>>(),
        [],
        "(start, length) in quarter windows"
    );
    let without = planted("returning-reads-dead", || minted().count());
    assert!(
        without > 0,
        "no row mints a witness behind the return without the rule"
    );
}

fn stopped(start_quarters: u64) -> Option<u64> {
    let mut hosts = six();
    let stop = CUT_AT + start_quarters * Q;
    hosts.run_until(stop);
    hosts.nodes[OWNER].stopped = true;
    hosts.run_until(stop + 12 * H);
    witnesses_of(&hosts, OWNER).min()
}

#[test]
fn a_stopped_owner_s_first_witness_comes_at_the_same_turn_with_the_rule_and_without_it() {
    for start in 0..4 {
        let last_heartbeat = CUT_AT - H * u64::from(start == 0);
        let taken = last_heartbeat + STANDBY_TURNS_BEHIND_OWNER;
        let third_empty_close = taken + 4 * H;
        let first = Some(third_empty_close + H);
        assert_eq!(stopped(start), first, "{start}");
        let without = planted("returning-reads-dead", || stopped(start));
        assert_eq!(without, first, "{start} without the rule");
    }
}

fn three_owners() -> Vec<u64> {
    let records = vec![
        record(1, 1, Some(4)),
        record(2, 2, Some(5)),
        record(3, 3, Some(6)),
    ];
    let mut hosts = Hosts::new(6, records);
    let end = CUT_AT + 7 * H;
    for (owner, windows) in [(0, 7), (1, 5), (2, 2)] {
        let span = end - windows * H..end;
        hosts.cut_from_every_peer.push((owner, span));
    }
    hosts.run_until(end + 12 * H);
    let behind = |owner: usize| {
        minted_once_the_standby_took_a_heartbeat_sent_from(&hosts, (owner, owner + 3), end)
    };
    (0..3).flat_map(behind).collect()
}

#[test]
fn three_owners_cut_in_turn_and_returned_together_take_no_witness_behind_their_return() {
    assert_eq!(three_owners(), [0u64; 0]);
    let without = planted("returning-reads-dead", three_owners);
    assert!(
        !without.is_empty(),
        "the rows mint no witness without the rule"
    );
}

#[test]
fn a_returned_owner_that_stops_again_takes_its_next_witness_behind_its_second_empty_window() {
    let back = CUT_AT + 6 * H;
    let mut hosts = six();
    hosts.cut_from_every_peer.push((OWNER, CUT_AT + Q..back));
    hosts.run_until(back + Q);
    hosts.nodes[OWNER].stopped = true;
    hosts.run_until(back + 10 * H);
    let taken = back + STANDBY_TURNS_BEHIND_OWNER;
    assert!(
        witnesses_of(&hosts, OWNER).any(|at| at < taken),
        "a witness ahead of the return"
    );
    let second_empty_close = taken + 3 * H;
    assert_eq!(
        witnesses_of(&hosts, OWNER).find(|at| *at >= taken),
        Some(second_empty_close + Q),
        "the probers answer the request of that close a quarter window later"
    );
}
struct HeardNowAndThen {
    first_heartbeat_taken: u64,
    last_heartbeat_taken_before_each_witness: Vec<(u64, u64)>,
}

fn heard_in_one_window_of(every: u64, late_quarters: u64) -> HeardNowAndThen {
    let mut hosts = six();
    let from = CUT_AT + 5 * H;
    hosts.cut_from_every_peer.push((OWNER, CUT_AT + Q..from));
    hosts.delivery_delays = Box::new(move |sent: Sent| {
        let kept = (sent.at / H).is_multiple_of(every);
        match (sent.from == OWNER && sent.at >= from, kept) {
            (true, false) => vec![],
            (true, true) => vec![late_quarters * Q],
            (false, _) => vec![0],
        }
    });
    hosts.run_until(from + 60 * H);
    let taken: Vec<u64> = (hosts.first_deliveries.iter())
        .filter(|taken| (taken.to, taken.from) == (STANDBY, OWNER) && taken.sent >= from)
        .map(|taken| taken.turn)
        .collect();
    let with_last_taken = |at: u64| {
        let last = taken.iter().rev().find(|turn| **turn <= at)?;
        Some((*last, at))
    };
    HeardNowAndThen {
        first_heartbeat_taken: taken[0],
        last_heartbeat_taken_before_each_witness: witnesses_of(&hosts, OWNER)
            .filter_map(with_last_taken)
            .collect(),
    }
}

const RETURN_SPAN: u64 = 3 * H + 2 * H;

#[test]
fn an_owner_heard_in_one_window_of_two_or_three_is_nominated_within_a_window_of_its_return_span_s_end()
 {
    for (every, late_quarters) in [2, 3].into_iter().flat_map(|n| (0..4).map(move |q| (n, q))) {
        let row = heard_in_one_window_of(every, late_quarters);
        let first = row.last_heartbeat_taken_before_each_witness.first();
        let span_ends = row.first_heartbeat_taken + RETURN_SPAN;
        assert!(
            first.is_some_and(|(_, witness)| (span_ends..=span_ends + H).contains(witness)),
            "one window of {every}, taken {late_quarters} quarter windows late: {first:?}"
        );
    }
}

#[test]
fn an_owner_heard_in_every_window_from_its_return_takes_no_witness() {
    for late_quarters in 0..4 {
        let row = heard_in_one_window_of(1, late_quarters);
        assert_eq!(
            row.last_heartbeat_taken_before_each_witness,
            [],
            "{late_quarters}"
        );
        let without = planted("returning-reads-dead", || {
            heard_in_one_window_of(1, late_quarters)
        });
        assert_ne!(
            without.last_heartbeat_taken_before_each_witness,
            [],
            "{late_quarters}"
        );
    }
}

#[test]
fn an_owner_heard_in_one_window_of_four_or_five_takes_each_witness_more_than_two_windows_behind_its_last_heartbeat()
 {
    for (every, late_quarters) in [4, 5].into_iter().flat_map(|n| (0..4).map(move |q| (n, q))) {
        let row = heard_in_one_window_of(every, late_quarters);
        let behind = row.last_heartbeat_taken_before_each_witness;
        assert!(!behind.is_empty(), "{every}, {late_quarters}");
        assert!(
            (behind.iter()).all(|(taken, witness)| witness - taken > 2 * H),
            "one window of {every}, taken {late_quarters} quarter windows late: {behind:?}"
        );
    }
}

const WITNESSES_OF_OWNERS_HEARD_PAST_THEIR_RETURN_SPAN: usize = 1;

#[test]
fn no_witness_names_an_owner_the_standby_heard_in_the_last_window_inside_its_return_span() {
    let heard = |seed: u64| {
        let (hosts, _) = history(seed, Stop::Never);
        let heard = |witness: &&Witness| witness.owner_heard_in_last_window;
        hosts.witnesses.iter().filter(heard).count()
    };
    let with: Vec<(u64, usize)> = (0..HISTORIES)
        .map(|seed| (seed, heard(seed)))
        .filter(|(_, heard)| *heard > 0)
        .collect();
    let total: usize = with.iter().map(|(_, heard)| heard).sum();
    assert!(
        total <= WITNESSES_OF_OWNERS_HEARD_PAST_THEIR_RETURN_SPAN,
        "(history, witnesses): {with:?}"
    );
    let without = planted("returning-reads-dead", || {
        (0..HISTORIES).map(heard).sum::<usize>()
    });
    assert!(without > 100, "{without}");
}

fn first_witness_behind_the_stop(seed: u64, stop: Stop) -> Option<u64> {
    let (hosts, stopped_at) = history(seed, stop);
    witnesses_of(&hosts, OWNER).find(|at| Some(*at) >= stopped_at)
}

fn first_witnesses_with_the_rule_and_without_it(stop: Stop) -> Vec<(u64, Option<u64>, u64)> {
    let rows = (0..HISTORIES).filter_map(|seed| {
        let first = || first_witness_behind_the_stop(seed, stop);
        let (with, without) = (first(), planted("returning-reads-dead", first));
        without.map(|without| (seed, with, without))
    });
    let rows: Vec<_> = rows.collect();
    assert!(
        rows.len() as u64 > HISTORIES / 2,
        "{} stopped owners took a witness without the rule",
        rows.len()
    );
    rows
}

#[test]
fn a_stopped_owner_heard_in_order_until_its_stop_takes_its_first_witness_no_later_with_the_rule() {
    for (seed, with, without) in first_witnesses_with_the_rule_and_without_it(Stop::HeardInOrder) {
        assert!(
            with.is_some_and(|with| with <= without),
            "history {seed}: {with:?} against {without}"
        );
    }
}

#[test]
fn a_stopped_owner_under_every_fault_takes_its_first_witness_at_most_a_window_behind_the_return_span()
 {
    for (seed, with, without) in first_witnesses_with_the_rule_and_without_it(Stop::Disturbed) {
        assert!(
            with.is_some_and(|with| with <= without + RETURN_SPAN + H),
            "history {seed}: {with:?} against {without}"
        );
    }
}
