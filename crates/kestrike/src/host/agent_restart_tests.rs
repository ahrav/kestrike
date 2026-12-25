use super::HostGate;
use super::agent::tests::{boot_of, keys, record, reporting, slices};
use super::agent::{Agent, HostSample, Inputs, RESTART_GRACE_US, Synced};
use super::link::tests::run;
use super::link::{Inbound, Status};
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::{Revalidated, WatchBounds};
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::{Ended, Phase, held_tenure};
use crate::failover::retire::Target;
use crate::failover::sim::host;

const SECOND: u64 = 1_000_000;
const TURN: u64 = SECOND / 2;
const RUN: u64 = 600 * SECOND;
const HOSTS: u64 = 5;
const OWNER: u64 = 1;
const STANDBY: u64 = 2;
const OTHER: u64 = 3;
const DEAD: u32 = 1;
const LOOPING: u32 = 2;

fn bounds(h: u64, holder_grace: u64) -> WatchBounds {
    WatchBounds {
        detect: DetectBounds {
            h,
            d: 3,
            tau: 0,
            jitter: h / 2,
            peer_grace: 2 * h,
            exit_windows: 2,
            dwell: 3 * h,
            hosts: 8,
        },
        arbiter: ArbiterBounds {
            h,
            holder_grace,
            k: 2,
            rounds: 3,
            clock_age: 100 * h,
            dwell: 2 * h,
            hosts: 8,
        },
        shards: 8,
        per_tick: 4,
        self_suspect: 3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Process {
    Serves,
    Silent,
    SilentUntil(u64),
    Held,
    Restarts {
        every: u64,
        ended: Option<Ended>,
        serves: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Move {
    shard: u32,
    at: u64,
    owner_unhealthy: bool,
}

#[derive(Clone, Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    probes: Vec<Vec<u8>>,
}

struct Zone {
    now: u64,
    agents: Vec<Agent>,
    mail: Vec<Mail>,
    placement: Vec<(Host, Partition)>,
    records: Vec<ShardRecord>,
    processes: Vec<(u32, Process)>,
    fell: Option<u64>,
    moved: Vec<Move>,
}

impl Zone {
    fn new(b: WatchBounds, shards: &[(u32, u64, Process)]) -> Self {
        let hosts: Vec<Host> = (1..=HOSTS).map(host).collect();
        let agent = |own: &Host| {
            let peers: Vec<Host> = hosts.iter().copied().filter(|h| h != own).collect();
            let identity = (*own, boot_of(*own), 500);
            let writer = reporting(*own, 3 * SECOND);
            Agent::new(
                &HostGate::qualified(),
                identity,
                b,
                keys(*own, &peers),
                writer,
            )
            .unwrap()
        };
        Self {
            now: 0,
            agents: hosts.iter().map(agent).collect(),
            mail: vec![Default::default(); HOSTS as usize],
            placement: (1..=HOSTS)
                .map(|n| (host(n), Partition(n as u32)))
                .collect(),
            records: (shards.iter())
                .map(|&(shard, standby, _)| record(shard, OWNER, Some(standby)))
                .collect(),
            processes: (shards.iter())
                .map(|&(shard, _, process)| (shard, process))
                .collect(),
            fell: None,
            moved: Vec::new(),
        }
    }

    fn published(&mut self) -> Vec<Vec<Status>> {
        let now = self.now;
        let mut statuses = vec![Vec::new(); HOSTS as usize];
        for &(shard, process) in &self.processes {
            let record = (self.records.iter_mut()).find(|r| r.shard.get() == shard);
            let record = record.unwrap();
            if record.owner != host(OWNER) {
                continue;
            }
            if let Process::Restarts { every, .. } = process
                && now.is_multiple_of(every)
            {
                record.attempts += 1;
            }
            let (shard, volume) = (record.shard, record.active);
            let idle = |pid: u32, phase: Phase| Status::idle(shard, volume, run(pid), phase);
            let tenure = held_tenure(Target::of(record));
            let each_second = now.is_multiple_of(SECOND);
            let status = match process {
                Process::Serves => each_second.then(|| idle(1, Phase::Serving)),
                Process::Silent => None,
                Process::SilentUntil(until) => {
                    (each_second && now >= until).then(|| idle(1, Phase::Serving))
                }
                Process::Held => each_second.then(|| idle(1, Phase::Held)),
                Process::Restarts {
                    every,
                    ended,
                    serves,
                } => {
                    let (start, since) = ((now / every) as u32, now % every);
                    let status = match since {
                        0 => idle(start + 1, Phase::Starting),
                        _ if serves => Status {
                            tenure,
                            ..idle(start + 1, Phase::Serving)
                        },
                        _ => idle(start + 1, Phase::Recovering),
                    };
                    let labelled = Status { ended, ..status };
                    since.is_multiple_of(SECOND).then_some(labelled)
                }
            };
            statuses[OWNER as usize - 1].extend(status);
        }
        for record in &self.records {
            if let Some(standby) = record.standby.filter(|_| now.is_multiple_of(SECOND)) {
                let waiting = Status::idle(record.shard, record.active, run(1), Phase::Standby);
                statuses[standby.get() as usize - 1].push(waiting);
            }
        }
        statuses
    }

    fn turn(&mut self) {
        let now = self.now;
        let statuses = self.published();
        let mut next = vec![Mail::default(); HOSTS as usize];
        let mut nominated = Vec::new();
        for (at, agent) in self.agents.iter_mut().enumerate() {
            let Mail { beats, probes } = std::mem::take(&mut self.mail[at]);
            let inputs = Inputs {
                statuses: &statuses[at],
                heartbeats: &slices(&beats),
                probes: &slices(&probes),
                sync: Some(Synced {
                    records: &self.records,
                    placement: &self.placement,
                }),
                clock: Clock::Trusted { sampled_at: now },
                wall_us: now,
                host: HostSample::UNAVAILABLE,
            };
            let out = agent.turn(now, inputs);
            for (to, bytes) in out.heartbeats {
                next[to.get() as usize - 1].beats.push(bytes);
            }
            for (to, bytes) in out.probes {
                next[to.get() as usize - 1].probes.push(bytes.to_vec());
            }
            for (to, message) in out.messages {
                if let Inbound::Nominate(witness) = message {
                    nominated.push((host(at as u64 + 1), to, witness));
                }
            }
        }
        self.mail = next;
        let owner_unhealthy = !self.agents[OWNER as usize - 1].healthy(now);
        if owner_unhealthy && self.fell.is_none() {
            self.fell = Some(now);
        }
        for (by, to, witness) in nominated {
            self.take(by, to, witness, owner_unhealthy);
        }
        self.now += TURN;
    }

    fn take(&mut self, by: Host, to: VolumeId, witness: Revalidated, owner_unhealthy: bool) {
        let record = (self.records.iter_mut()).find(|r| r.shard == witness.shard);
        let record = record.unwrap();
        let named = record.standby == Some(by)
            && record.active == to
            && Target::of(record) == witness.target;
        if named && self.now < witness.until_us {
            record.owner = by;
            record.standby = None;
            record.attempts += 1;
            self.moved.push(Move {
                shard: witness.shard.get(),
                at: self.now,
                owner_unhealthy,
            });
        }
    }

    fn run(mut self) -> Self {
        while self.now <= RUN {
            self.turn();
        }
        self
    }

    fn moved(&self, shard: u32) -> Option<u64> {
        let moves = self.moved.iter().filter(|m| m.shard == shard);
        moves.map(|m| m.at).next()
    }
}

fn restarts(h: u64) -> Process {
    Process::Restarts {
        every: 5 * h / 2,
        ended: None,
        serves: false,
    }
}

fn graced(h: u64) -> [WatchBounds; 2] {
    [bounds(h, h / 2), bounds(h, 2 * h)]
}

fn beside(dead: Process, fell: u64) {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        for b in graced(h) {
            let grace = b.arbiter.holder_grace;
            let name = format!("window {h}, holder grace {grace}");
            let shards = |looping| [(DEAD, STANDBY, dead), (LOOPING, STANDBY, looping)];
            let twin = Zone::new(b, &shards(Process::Serves)).run();
            let zone = Zone::new(b, &shards(restarts(h))).run();
            assert_eq!((twin.fell, zone.fell), (Some(fell), Some(fell)), "{name}");
            let alone = twin.moved(DEAD).expect(&name);
            assert!(
                (fell + 3 * h..=fell + 6 * h).contains(&alone),
                "{name}: {alone}"
            );
            let moved = zone.moved(DEAD);
            assert!(
                moved.is_some_and(|at| at <= fell + 10 * h),
                "{name}: the dead shard moved at {moved:?} beside {} attempts",
                zone.records[1].attempts
            );
            assert!(zone.moved.iter().all(|m| m.owner_unhealthy), "{name}");
        }
    }
}

#[test]
fn a_silent_shard_beside_a_restarting_process_moves_to_their_standby() {
    beside(Process::Silent, RESTART_GRACE_US + TURN);
}

#[test]
fn a_held_shard_beside_a_restarting_process_moves_to_their_standby() {
    beside(Process::Held, 0);
}

#[test]
fn a_silent_shard_whose_standby_is_another_host_moves_as_its_twin_does() {
    let fell = RESTART_GRACE_US + TURN;
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let b = bounds(h, h / 2);
        let shards = |looping| [(DEAD, OTHER, Process::Silent), (LOOPING, STANDBY, looping)];
        let twin = Zone::new(b, &shards(Process::Serves)).run();
        let zone = Zone::new(b, &shards(restarts(h))).run();
        assert_eq!((twin.fell, zone.fell), (Some(fell), Some(fell)), "{h}");
        let alone = twin.moved(DEAD).expect("the twin moves");
        assert!(
            (fell + 3 * h..=fell + 6 * h).contains(&alone),
            "{h}: {alone}"
        );
        assert_eq!(zone.moved(DEAD), Some(alone), "{h}");
        assert!(zone.moved.iter().all(|m| m.owner_unhealthy), "{h}");
    }
}

#[test]
fn a_shard_whose_owner_holds_behind_every_restart_moves_to_its_standby() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        for b in graced(h) {
            let grace = b.arbiter.holder_grace;
            let held = Process::Restarts {
                every: 5 * h / 2,
                ended: Some(Ended::Held),
                serves: false,
            };
            let zone = Zone::new(b, &[(LOOPING, STANDBY, held)]).run();
            assert_eq!(zone.fell, Some(0), "window {h}, holder grace {grace}");
            let moved = zone.moved(LOOPING);
            assert!(
                moved.is_some_and(|at| at <= 10 * h),
                "window {h}, holder grace {grace}: moved at {moved:?} at {} attempts",
                zone.records[0].attempts
            );
            assert!(zone.moved.iter().all(|m| m.owner_unhealthy));
        }
    }
}

#[test]
fn a_host_that_reads_healthy_again_keeps_its_shards_beside_a_restarting_process() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let fell = RESTART_GRACE_US + TURN;
        let speaks = Process::SilentUntil(fell + 3 * h / 2);
        let served = Process::Restarts {
            every: 5 * h / 2,
            ended: None,
            serves: true,
        };
        let shards = [(DEAD, STANDBY, speaks), (LOOPING, STANDBY, served)];
        let zone = Zone::new(bounds(h, h / 2), &shards).run();
        assert_eq!(zone.fell, Some(fell), "{h}");
        assert!(zone.moved.is_empty(), "{h}: {:?}", zone.moved);
    }
}
