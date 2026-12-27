use super::HostGate;
use super::agent::tests::{
    boot_of, directory, keys, planted as agent_planted, record, reporting, slices,
};
use super::agent::{Agent, HostSample, Inputs, RESTART_GRACE_US, Synced, Unbuilt};
use super::link::tests::run;
use super::link::{Inbound, Status};
use super::time_namespace::Source;
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::{Revalidated, SyncBounds, WatchBounds, WatchRefusal};
use crate::failover::detect::tests::planted;
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::{Ended, Phase, held_tenure};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::{Directory, HostProjection};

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
        sync: None,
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
    /// The owner publishes `Serving` at 0 and first starts at 1 s. Each start before `until` publishes only
    /// `Starting`. The next start follows after 0.5 s plus a backoff that starts at 1 s and doubles to a cap of 8 s.
    /// The first start at or after `until` raises the attempt count 2 s after that start and publishes `Serving`
    /// from 5 s after that start.
    Refused {
        until: u64,
    },
    Holds {
        held: (u64, u64),
        again: u64,
    },
}

impl Process {
    /// Returns the number and the time of the latest start at or before `now`, or `None` before the first start.
    fn refused(now: u64, until: u64) -> Option<(u32, u64)> {
        let (mut number, mut at, mut backoff) = (1, SECOND, SECOND);
        while at < until && at + TURN + backoff <= now {
            at += TURN + backoff;
            number += 1;
            backoff = (2 * backoff).min(8 * SECOND);
        }
        (at <= now).then_some((number, at))
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handed {
    Nothing,
    Whole,
    Short(u32),
    First,
    Reversed,
    Twice,
}

type Hands = Box<dyn Fn(usize, u64, bool) -> Handed>;

struct Zone {
    now: u64,
    b: WatchBounds,
    agents: Vec<Agent>,
    mail: Vec<Mail>,
    directory: Directory<HostProjection>,
    records: Vec<ShardRecord>,
    first: Vec<ShardRecord>,
    processes: Vec<(u32, u64, Process)>,
    outage: u64,
    reads: Option<Box<dyn Fn(usize, u64) -> bool>>,
    hands: Option<Hands>,
    takes: bool,
    lost: Option<(u64, u64)>,
    witnessed: Vec<(u64, u32)>,
    duplicates: usize,
    /// The times at which each host's health bit changed, starting from true.
    turned: Vec<Vec<u64>>,
    moved: Vec<Move>,
}

fn agent_of(b: WatchBounds, own: Host, boot: [u8; 16], booted_at_us: u64) -> Agent {
    let writer = reporting(own, 3 * SECOND);
    let gate = (&HostGate::qualified(), &Source::INITIAL);
    Agent::new(gate, (own, boot, booted_at_us), b, keys(own), writer).unwrap()
}

impl Zone {
    fn new(b: WatchBounds, shards: &[(u32, u64, Process)]) -> Self {
        let owned = |&(shard, standby, process)| (shard, OWNER, standby, process);
        Self::out(b, 0, &shards.iter().map(owned).collect::<Vec<_>>())
    }

    fn out(b: WatchBounds, outage: u64, shards: &[(u32, u64, u64, Process)]) -> Self {
        let hosts: Vec<Host> = (1..=HOSTS).map(host).collect();
        let agent = |own: &Host| agent_of(b, *own, boot_of(*own), 500);
        let placement: Vec<(Host, Partition)> = (1..=HOSTS)
            .map(|n| (host(n), Partition(n as u32)))
            .collect();
        let records: Vec<ShardRecord> = (shards.iter())
            .map(|&(shard, owner, standby, _)| record(shard, owner, Some(standby)))
            .collect();
        Self {
            now: 0,
            b,
            agents: hosts.iter().map(agent).collect(),
            mail: vec![Default::default(); HOSTS as usize],
            directory: directory(1, &placement),
            first: records.clone(),
            records,
            processes: (shards.iter())
                .map(|&(shard, owner, _, process)| (shard, owner, process))
                .collect(),
            outage,
            reads: None,
            hands: None,
            takes: true,
            lost: None,
            witnessed: Vec::new(),
            duplicates: 0,
            turned: vec![Vec::new(); HOSTS as usize],
            moved: Vec::new(),
        }
    }

    fn answers(&self, at: usize, now: u64) -> bool {
        match &self.reads {
            Some(reads) => reads(at, now),
            None => now == 0 || now >= self.outage,
        }
    }

    fn handed(&self, at: usize, now: u64) -> Option<Vec<ShardRecord>> {
        let up = self.answers(at, now);
        let handed = match &self.hands {
            Some(hands) => hands(at, now, up),
            None if up => Handed::Whole,
            None => Handed::Nothing,
        };
        let records = &self.records;
        match handed {
            Handed::Nothing => None,
            Handed::Whole => Some(records.clone()),
            Handed::Short(without) => {
                let listed = |r: &&ShardRecord| r.shard.get() != without;
                Some(records.iter().filter(listed).copied().collect())
            }
            Handed::First => Some(self.first.clone()),
            Handed::Reversed => Some(records.iter().rev().copied().collect()),
            Handed::Twice => Some(records.iter().chain(records.first()).copied().collect()),
        }
    }

    fn restart(&mut self, n: u64) {
        let boot = [n as u8 | 0xB0; 16];
        self.agents[n as usize - 1] = agent_of(self.b, host(n), boot, 500 + self.now);
        self.mail[n as usize - 1] = Mail::default();
    }

    fn fell(&self) -> Option<u64> {
        self.turned[OWNER as usize - 1].first().copied()
    }

    fn published(&mut self) -> Vec<Vec<Status>> {
        let now = self.now;
        let mut statuses = vec![Vec::new(); HOSTS as usize];
        for &(shard, owner, process) in &self.processes {
            let record = (self.records.iter_mut()).find(|r| r.shard.get() == shard);
            let record = record.unwrap();
            if record.owner != host(owner) {
                continue;
            }
            let started = match process {
                Process::Refused { until } => Process::refused(now, until),
                _ => None,
            };
            let good = started.filter(|&(_, at)| match process {
                Process::Refused { until } => at >= until,
                _ => false,
            });
            let rises = match process {
                Process::Restarts { every, .. } => now.is_multiple_of(every),
                _ => good.is_some_and(|(_, at)| now == at + 2 * SECOND),
            };
            if rises {
                record.attempts += 1;
            }
            let (shard, volume) = (record.shard, record.active);
            let idle = |pid: u32, phase: Phase| Status::idle(shard, volume, run(pid), phase);
            let tenure = held_tenure(Target::of(record));
            let served = |pid: u32| Status {
                tenure,
                ..idle(pid, Phase::Serving)
            };
            let each_second = now.is_multiple_of(SECOND);
            let status = match process {
                Process::Serves => each_second.then(|| idle(1, Phase::Serving)),
                Process::Silent => None,
                Process::SilentUntil(until) => {
                    (each_second && now >= until).then(|| idle(1, Phase::Serving))
                }
                Process::Held => each_second.then(|| idle(1, Phase::Held)),
                Process::Holds { held, again } => {
                    let holds = (held.0..held.1).contains(&now) || now >= again;
                    let phase = match holds {
                        true => Phase::Held,
                        false => Phase::Serving,
                    };
                    each_second.then(|| idle(1, phase))
                }
                Process::Restarts {
                    every,
                    ended,
                    serves,
                } => {
                    let (start, since) = ((now / every) as u32, now % every);
                    let status = match since {
                        0 => idle(start + 1, Phase::Starting),
                        _ if serves => served(start + 1),
                        _ => idle(start + 1, Phase::Recovering),
                    };
                    let labelled = Status { ended, ..status };
                    since.is_multiple_of(SECOND).then_some(labelled)
                }
                Process::Refused { .. } => match (started, good) {
                    (None, _) => (now == 0).then(|| served(1)),
                    (Some((number, at)), None) => {
                        (now == at).then(|| idle(number + 1, Phase::Starting))
                    }
                    (Some((number, at)), Some(_)) => {
                        let since = now - at;
                        let status = match since / SECOND {
                            0 => idle(number + 1, Phase::Starting),
                            1..=4 => idle(number + 1, Phase::Recovering),
                            _ => served(number + 1),
                        };
                        (since.is_multiple_of(SECOND) && since != SECOND).then_some(status)
                    }
                },
            };
            statuses[owner as usize - 1].extend(status);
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
        for (at, statuses) in statuses.iter().enumerate() {
            let handed = self.handed(at, now);
            let Mail { beats, probes } = std::mem::take(&mut self.mail[at]);
            if (self.lost).is_some_and(|(n, from)| n as usize == at + 1 && now >= from) {
                continue;
            }
            let agent = &mut self.agents[at];
            let inputs = Inputs {
                statuses,
                heartbeats: &slices(&beats),
                probes: &slices(&probes),
                sync: handed.as_ref().map(|records| Synced {
                    records,
                    directory: &self.directory,
                }),
                clock: Clock::Trusted { sampled_at: now },
                wall_us: now,
                host: HostSample::UNAVAILABLE,
            };
            let out = agent.turn(now, inputs);
            let duplicate = |refusal: &&WatchRefusal| **refusal == WatchRefusal::Duplicate;
            self.duplicates += out.refused.iter().filter(duplicate).count();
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
        let unhealthy: Vec<bool> = (self.agents.iter())
            .map(|agent| !agent.healthy(now))
            .collect();
        for (turned, &unhealthy) in self.turned.iter_mut().zip(&unhealthy) {
            if unhealthy == turned.len().is_multiple_of(2) {
                turned.push(now);
            }
        }
        for (by, to, witness) in nominated {
            self.witnessed.push((now, witness.shard.get()));
            if self.takes {
                self.take(by, to, witness, &unhealthy);
            }
        }
        self.now += TURN;
    }

    fn take(&mut self, by: Host, to: VolumeId, witness: Revalidated, unhealthy: &[bool]) {
        let answered = self.answers(by.get() as usize - 1, self.now);
        let record = (self.records.iter_mut()).find(|r| r.shard == witness.shard);
        let record = record.unwrap();
        let named = record.standby == Some(by)
            && record.active == to
            && Target::of(record) == witness.target;
        if named && self.now < witness.until_us && answered {
            let owner_unhealthy = unhealthy[record.owner.get() as usize - 1];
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
            assert_eq!(
                (twin.fell(), zone.fell()),
                (Some(fell), Some(fell)),
                "{name}"
            );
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
        assert_eq!((twin.fell(), zone.fell()), (Some(fell), Some(fell)), "{h}");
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
            assert_eq!(zone.fell(), Some(0), "window {h}, holder grace {grace}");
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
        let speaks = (fell + 3 * h / 2).next_multiple_of(SECOND);
        assert_eq!(zone.turned[OWNER as usize - 1], [fell, speaks], "{h}");
        assert!(zone.moved.is_empty(), "{h}: {:?}", zone.moved);
    }
}

#[test]
fn a_shard_whose_owner_restarts_and_never_serves_moves_once_a_start_comes_more_than_one_grace_behind_the_first()
 {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let every = 5 * h / 2;
        let zone = Zone::new(bounds(h, h / 2), &[(LOOPING, STANDBY, restarts(h))]).run();
        let fell = (RESTART_GRACE_US / every + 1) * every;
        assert_eq!(zone.fell(), Some(fell), "window {h}");
        let moved = zone.moved(LOOPING);
        assert!(
            moved.is_some_and(|at| at <= fell + 10 * h),
            "window {h}: moved at {moved:?}, the bit fell at {fell}"
        );
        assert!(zone.moved.iter().all(|m| m.owner_unhealthy), "window {h}");
    }
}

const FELL: u64 = 69 * SECOND;
const _: () = assert!(
    FELL - SECOND > RESTART_GRACE_US && FELL - SECOND - 8 * SECOND - TURN <= RESTART_GRACE_US
);

fn refused(count: usize, until: u64) -> [(u32, u64, u64, Process); 3] {
    let process = |n| match n < count {
        true => Process::Refused { until },
        false => Process::Serves,
    };
    [
        (1, 1, 2, process(0)),
        (2, 2, 3, process(1)),
        (3, 3, 4, process(2)),
    ]
}

#[test]
fn no_shard_moves_from_three_owners_that_serve_again_behind_a_store_outage() {
    for (outage, serves) in [(120 * SECOND, 125 * SECOND), (300 * SECOND, 312 * SECOND)] {
        for h in [SECOND, 2 * SECOND, 3 * SECOND] {
            for b in graced(h) {
                let grace = b.arbiter.holder_grace;
                let name = format!("outage {outage}, window {h}, holder grace {grace}");
                let zone = Zone::out(b, outage, &refused(3, outage)).run();
                assert!(zone.moved.is_empty(), "{name}: {:?}", zone.moved);
                for owner in 0..3 {
                    assert_eq!(
                        zone.turned[owner],
                        [FELL, serves],
                        "{name}: host {}",
                        owner + 1
                    );
                }
                assert!(zone.turned[3..].iter().all(Vec::is_empty), "{name}");
            }
        }
    }
}

#[test]
fn a_store_away_for_five_minutes_moves_each_shard_of_two_restarting_owners_once() {
    let outage = 300 * SECOND;
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let zone = Zone::out(bounds(h, h / 2), outage, &refused(2, outage)).run();
        let mut shards: Vec<u32> = zone.moved.iter().map(|m| m.shard).collect();
        shards.sort_unstable();
        assert_eq!(shards, [1, 2], "window {h}: {:?}", zone.moved);
        for m in &zone.moved {
            assert!(
                m.owner_unhealthy && (outage..=outage + 13 * TURN).contains(&m.at),
                "window {h}: {m:?}"
            );
        }
        for owner in 0..2 {
            assert_eq!(zone.turned[owner].first(), Some(&FELL), "window {h}");
        }
        assert!(zone.turned[2..].iter().all(Vec::is_empty), "window {h}");
    }
}

#[test]
fn the_control_that_asks_no_heartbeat_behind_a_nomination_takes_shards_from_owners_that_serve() {
    let outage = 120 * SECOND;
    let zone = planted("unconfirmed", || {
        Zone::out(bounds(SECOND, SECOND / 2), outage, &refused(3, outage)).run()
    });
    let at = 125 * SECOND;
    let served = |shard| Move {
        shard,
        at,
        owner_unhealthy: false,
    };
    assert_eq!(
        zone.moved,
        [served(1), served(2)],
        "the control takes two shards from owners whose bit reads true"
    );
}

#[test]
fn an_unhealthy_heartbeat_that_arrives_in_the_publishing_turn_confirms_as_its_owner_serves() {
    let outage = 125 * SECOND;
    let zone = Zone::out(bounds(SECOND, SECOND / 2), outage, &refused(3, outage)).run();
    let serves = 133 * SECOND + TURN;
    for owner in 0..3 {
        assert_eq!(zone.turned[owner], [FELL, serves], "host {}", owner + 1);
    }
    let served = |shard| Move {
        shard,
        at: serves,
        owner_unhealthy: false,
    };
    assert_eq!(
        zone.moved,
        [served(1), served(2)],
        "the owners' heartbeats of 133 s arrive in the turn at 133.5 s that publishes"
    );
}

#[test]
fn a_nomination_behind_a_rise_passes_at_the_end_of_its_wait_as_its_owner_serves() {
    let h = 3 * SECOND;
    let run = |outage: u64| Zone::out(bounds(h, h / 2), outage, &refused(1, outage)).run();
    let taken = |at: u64, owner_unhealthy: bool| Move {
        shard: 1,
        at,
        owner_unhealthy,
    };
    let zone = run(137 * SECOND);
    let serves = 142 * SECOND;
    assert_eq!(zone.turned[0], [FELL, serves]);
    assert_eq!(
        zone.moved,
        [taken(144 * SECOND, false)],
        "an outage of 137 s: the owner's bit reads true from 142 s"
    );
    let zone = run(145 * SECOND);
    assert_eq!(zone.turned[0], [FELL, 145 * SECOND + TURN]);
    assert_eq!(
        zone.moved,
        [taken(145 * SECOND, true)],
        "an outage of 145 s: the shard moves as the store returns"
    );
}

#[test]
fn every_shard_that_moves_behind_a_store_outage_leaves_an_owner_that_reads_unhealthy() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        for count in 1..=3 {
            for seconds in [104, 105, 110, 120, 150, 180, 300] {
                let outage = seconds * SECOND;
                let zone = Zone::out(bounds(h, h / 2), outage, &refused(count, outage)).run();
                for m in &zone.moved {
                    let turned = &zone.turned[m.shard as usize - 1];
                    let behind = turned.get(1).map(|&served| m.at.saturating_sub(served));
                    assert!(
                        m.owner_unhealthy || behind.is_some_and(|behind| behind < h),
                        "window {h}, {count} owners, {seconds} s: {m:?} behind {turned:?}"
                    );
                }
            }
        }
        let outage = 150 * SECOND;
        let zone = Zone::out(bounds(h, h / 2), outage, &refused(1, outage)).run();
        let moved = zone.moved(1);
        assert!(
            moved.is_some_and(|at| (outage..=outage + 2 * h).contains(&at)),
            "window {h}: the one restarting owner's shard moved at {moved:?}"
        );
        assert!(zone.moved.iter().all(|m| m.owner_unhealthy), "window {h}");
    }
}

fn syncing(h: u64) -> WatchBounds {
    WatchBounds {
        sync: Some(SyncBounds {
            period: TURN,
            late: h / 2,
        }),
        ..bounds(h, h / 2)
    }
}

fn tenth(h: u64) -> WatchBounds {
    WatchBounds {
        sync: Some(SyncBounds {
            period: 10 * h,
            late: h / 2,
        }),
        ..bounds(h, h / 2)
    }
}

fn first_at(zone: &Zone, from: u64) -> Option<u64> {
    let mut sent = zone.witnessed.iter().map(|&(at, _)| at);
    sent.find(|&at| at >= from)
}

fn sent_in(zone: &Zone, span: std::ops::Range<u64>) -> usize {
    let within = |sent: &&(u64, u32)| span.contains(&sent.0);
    zone.witnessed.iter().filter(within).count()
}

#[test]
fn the_bounds_refuse_a_sync_period_of_zero_a_late_below_the_jitter_and_a_gap_past_the_clock() {
    let h = SECOND;
    let with = |period: u64, late: u64| WatchBounds {
        sync: Some(SyncBounds { period, late }),
        ..bounds(h, h / 2)
    };
    let gap = |b: WatchBounds| b.validate().map(|b| b.sync.map(|sync| sync.gap()));
    assert_eq!(gap(with(0, h)), Err(WatchRefusal::Sync));
    assert_eq!(gap(with(TURN, h / 2 - 1)), Err(WatchRefusal::Sync));
    assert_eq!(gap(with(u64::MAX, h / 2)), Err(WatchRefusal::Sync));
    assert_eq!(gap(with(TURN, h / 2)), Ok(Some(TURN + h / 2)));
    assert_eq!(gap(with(10 * h, h)), Ok(Some(11 * h)));
    assert_eq!(gap(bounds(h, h / 2)), Ok(None));
    let built = |b: WatchBounds| {
        let gate = (&HostGate::qualified(), &Source::INITIAL);
        let identity = (host(OWNER), boot_of(host(OWNER)), 500);
        let writer = reporting(host(OWNER), 3 * SECOND);
        Agent::new(gate, identity, b, keys(host(OWNER)), writer).err()
    };
    assert_eq!(
        built(with(TURN, h / 2 - 1)),
        Some(Unbuilt::Watch(WatchRefusal::Sync))
    );
    assert_eq!(built(with(TURN, h / 2)), None);
    let grace = RESTART_GRACE_US;
    assert_eq!(
        built(with(grace - h / 2, h / 2)),
        Some(Unbuilt::Watch(WatchRefusal::Sync))
    );
    assert_eq!(built(with(grace - h / 2 - 1, h / 2)), None);
}

#[test]
fn a_store_that_no_host_reads_moves_no_shard_of_an_owner_that_restarts_through_it_and_serves_behind_it()
 {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        for count in 1..=2 {
            for seconds in [104, 110, 150, 300, 500] {
                let outage = seconds * SECOND;
                let name = format!("window {h}, {count} owners, {seconds} s");
                let zone = Zone::out(syncing(h), outage, &refused(count, outage)).run();
                assert!(zone.moved.is_empty(), "{name}: {:?}", zone.moved);
                assert_eq!(zone.witnessed, [], "{name}");
                for turned in &zone.turned[..count] {
                    assert_eq!((turned.first(), turned.len()), (Some(&FELL), 2), "{name}");
                }
                let twin = Zone::out(bounds(h, h / 2), outage, &refused(count, outage)).run();
                let nominated = sent_in(&twin, FELL..outage);
                assert!(seconds < 150 || nominated > 0, "{name}: the twin");
            }
        }
    }
}

#[test]
fn the_control_that_counts_the_bound_from_the_gap_takes_the_shards_of_owners_that_serve_behind_five_minutes()
 {
    let outage = 300 * SECOND;
    let zone = agent_planted("bound-from-gap", || {
        Zone::out(syncing(SECOND), outage, &refused(2, outage)).run()
    });
    let mut shards: Vec<u32> = zone.moved.iter().map(|m| m.shard).collect();
    shards.sort_unstable();
    assert_eq!(
        shards,
        [1, 2],
        "two graces behind the gap's start end inside the outage"
    );
}

fn jittered(h: u64) -> impl Fn(usize, u64, bool) -> Handed {
    move |_, now, _| {
        let period = 10 * h;
        let late = match (now / period) % 2 {
            0 => 0,
            _ => h / 2,
        };
        match now % period == late {
            true => Handed::Whole,
            false => Handed::Nothing,
        }
    }
}

fn alone(b: WatchBounds, process: Process, jitter: Option<u64>) -> Zone {
    let mut zone = Zone::new(b, &[(DEAD, STANDBY, process)]);
    if let Some(h) = jitter {
        zone.hands = Some(Box::new(jittered(h)));
    }
    zone.run()
}

#[test]
fn an_owner_process_that_alone_never_serves_is_taken_over_at_its_twin_s_turn_under_each_sync_period()
 {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let rows = [
            (syncing(h), restarts(h), None),
            (syncing(h), Process::Silent, None),
            (syncing(h), Process::Held, None),
            (tenth(h), Process::Silent, Some(h)),
            (tenth(h), Process::Held, Some(h)),
        ];
        for (b, process, jitter) in rows {
            let name = format!("window {h}, {process:?}, jittered {jitter:?}");
            let twin = alone(bounds(h, h / 2), process, jitter);
            let zone = alone(b, process, jitter);
            assert!(twin.moved(DEAD).is_some(), "{name}");
            assert_eq!(
                (&zone.moved, &zone.turned, &zone.witnessed),
                (&twin.moved, &twin.turned, &twin.witnessed),
                "{name}"
            );
        }
    }
}

#[test]
fn the_control_that_reads_a_gap_of_three_windows_beside_a_period_of_ten_holds_a_shard_whose_owner_never_serves()
 {
    let h = SECOND;
    let fell = RESTART_GRACE_US + TURN;
    let twin = alone(bounds(h, h / 2), Process::Silent, Some(h));
    let zone = agent_planted("short-gap", || alone(tenth(h), Process::Silent, Some(h)));
    let (moved, alone) = (zone.moved(DEAD), twin.moved(DEAD).expect("the twin moves"));
    assert!(alone <= fell + 10 * h, "{alone}");
    let bound = 10 * h + h / 2 + 2 * RESTART_GRACE_US;
    assert!(
        moved.is_none_or(|at| at >= bound),
        "each sync arms the hold, to two graces behind the second: {moved:?}"
    );
}

const LOST: u64 = 100 * SECOND;

fn lost_inside(b: WatchBounds) -> Zone {
    let outage = 2 * RUN;
    let mut zone = Zone::out(b, outage, &refused(1, outage));
    zone.lost = Some((OWNER, LOST));
    zone.run()
}

#[test]
fn a_declared_owner_that_falls_silent_inside_the_hold_is_nominated_within_one_window_of_its_twin() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let (twin, zone) = (lost_inside(bounds(h, h / 2)), lost_inside(syncing(h)));
        assert!(sent_in(&twin, FELL..LOST) > 0, "window {h}: the twin");
        let silent = first_at(&twin, LOST + 2 * h);
        assert!(
            silent.is_some_and(|at| at <= LOST + 10 * h),
            "window {h}: {silent:?}"
        );
        let silent = silent.unwrap();
        let first = first_at(&zone, 0);
        assert!(
            first.is_some_and(|at| (silent..=silent + h).contains(&at)),
            "window {h}: {first:?} against {silent}"
        );
    }
}

#[test]
fn the_control_that_holds_a_silent_reading_too_nominates_no_owner_lost_inside_the_hold() {
    let zone = planted("held-silent", || lost_inside(syncing(SECOND)));
    assert_eq!(zone.witnessed, [], "the hold stands to the run's end");
}

const BACK: u64 = 100 * SECOND;

fn pair_started_again(b: WatchBounds) -> Zone {
    let held = Process::Holds {
        held: (40 * SECOND, 2 * RUN),
        again: 2 * RUN,
    };
    let shards = [(1, 1, 2, held), (3, 3, 4, Process::Serves)];
    let mut zone = Zone::out(b, 0, &shards);
    zone.reads = Some(Box::new(|_, now| !(5 * SECOND..BACK).contains(&now)));
    while zone.now <= RUN {
        if zone.now == 30 * SECOND {
            zone.restart(1);
            zone.restart(2);
        }
        zone.turn();
    }
    zone
}

#[test]
fn a_standby_that_starts_with_no_sync_on_record_counts_its_gap_from_its_own_start() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let end = BACK + RESTART_GRACE_US;
        let twin = pair_started_again(bounds(h, h / 2)).moved(1);
        assert!(
            twin.is_some_and(|at| (BACK..end).contains(&at)),
            "window {h}: the twin moved at {twin:?}"
        );
        let moved = pair_started_again(syncing(h)).moved(1);
        assert!(
            moved.is_some_and(|at| (end..=end + 5 * h).contains(&at)),
            "window {h}: moved at {moved:?}"
        );
    }
}

#[test]
fn the_control_that_starts_no_gap_ahead_of_a_first_sync_moves_the_shard_inside_the_grace() {
    let zone = agent_planted("unstarted", || pair_started_again(syncing(SECOND)));
    let moved = zone.moved(1);
    assert!(
        moved.is_some_and(|at| at < BACK + RESTART_GRACE_US),
        "the shard moves inside the grace behind the first sync: {moved:?}"
    );
}

const FAILS: u64 = 40 * SECOND;
const CLOSED: u64 = 44 * SECOND;

fn failing(every: u64, until: u64) -> impl Fn(usize, u64) -> bool {
    move |_, now| !(FAILS..until).contains(&now) || (now - FAILS) % every >= CLOSED - FAILS
}

fn cut_off(b: WatchBounds, process: Process, every: u64, until: u64) -> Zone {
    let mut zone = Zone::new(b, &[(DEAD, STANDBY, process)]);
    zone.reads = Some(Box::new(failing(every, until)));
    zone.takes = false;
    zone.run()
}

fn quiet_tens(zone: &Zone, from: u64, to: u64) -> Vec<u64> {
    let tens = (from..to).step_by(10);
    let quiet = |ten: &u64| sent_in(zone, ten * SECOND..(ten + 10) * SECOND) == 0;
    tens.filter(quiet).collect()
}

#[test]
fn a_store_that_fails_four_seconds_in_ten_or_in_fifty_holds_a_declared_owner_for_two_graces_and_no_longer()
 {
    let h = SECOND;
    let until = 334 * SECOND;
    let fell = RESTART_GRACE_US + TURN;
    let twin = cut_off(bounds(h, h / 2), Process::Silent, 10 * SECOND, until);
    let alone = first_at(&twin, 0);
    assert!(alone.is_some_and(|at| at <= fell + 10 * h), "{alone:?}");
    let bound = CLOSED + 2 * RESTART_GRACE_US;
    for every in [10 * SECOND, 50 * SECOND] {
        let zone = cut_off(syncing(h), Process::Silent, every, until);
        let first = first_at(&zone, 0);
        assert!(
            first.is_some_and(|at| (bound..=bound + 5 * h).contains(&at)),
            "every {every}: {first:?}"
        );
        assert_eq!(quiet_tens(&zone, 170, 600), [0; 0], "every {every}");
    }
    let beat = cut_off(syncing(h), Process::Silent, 64 * SECOND, until);
    assert_eq!(sent_in(&beat, 0..CLOSED + RESTART_GRACE_US), 0);
    assert_eq!(sent_in(&beat, 105 * SECOND..bound), 0);
    let first = first_at(&beat, bound);
    assert!(first.is_some_and(|at| at <= bound + 5 * h), "{first:?}");
    assert_eq!(quiet_tens(&beat, 170, 600), [0; 0]);
    let apart = cut_off(syncing(h), Process::Silent, 100 * SECOND, until);
    assert_eq!(sent_in(&apart, 142 * SECOND..bound), 0);
    let first = first_at(&apart, bound);
    assert!(first.is_some_and(|at| at <= bound + 5 * h), "{first:?}");
    assert_eq!(quiet_tens(&apart, 170, 600), [0; 0]);
}

#[test]
fn the_control_whose_run_ends_with_its_hold_holds_a_declared_owner_past_two_graces_at_a_beat_of_64_s()
 {
    for every in [64 * SECOND, 100 * SECOND] {
        let zone = agent_planted("run-ends-with-its-hold", || {
            cut_off(syncing(SECOND), Process::Silent, every, 334 * SECOND)
        });
        let quiet = quiet_tens(&zone, 170, 330);
        assert!(
            quiet.len() >= 3,
            "each gap starts a run of its own, every {every}: {quiet:?}"
        );
    }
}

#[test]
fn the_control_that_ends_a_spent_run_at_its_next_sync_holds_the_owner_again_at_a_later_gap() {
    for every in [10 * SECOND, 50 * SECOND] {
        let zone = agent_planted("rearmed", || {
            cut_off(syncing(SECOND), Process::Silent, every, 334 * SECOND)
        });
        let quiet = quiet_tens(&zone, 170, 330);
        assert!(
            quiet.len() >= 5,
            "a later gap holds the owner again, every {every}: {quiet:?}"
        );
    }
}

#[test]
fn gaps_two_graces_apart_each_hold_a_declared_owner_for_one_grace_behind_their_first_sync() {
    let h = SECOND;
    let every = 130 * SECOND;
    let zone = cut_off(syncing(h), Process::Silent, every, 334 * SECOND);
    for closed in [CLOSED, CLOSED + every, CLOSED + 2 * every] {
        let end = closed + RESTART_GRACE_US;
        assert_eq!(sent_in(&zone, closed - 2 * SECOND..end), 0, "{closed}");
        let first = first_at(&zone, end);
        assert!(
            first.is_some_and(|at| at <= end + 5 * h),
            "{closed}: {first:?}"
        );
    }
}

#[test]
fn a_spent_bound_ends_where_the_owner_s_bit_reads_true_and_a_later_gap_holds_its_next_declaration()
{
    let h = SECOND;
    let (served, again) = (200 * SECOND, 250 * SECOND);
    let held = Process::Holds {
        held: (50 * SECOND, served),
        again,
    };
    let run = || cut_off(syncing(h), held, 10 * SECOND, 2 * RUN);
    let zone = run();
    let spent = CLOSED + 2 * RESTART_GRACE_US;
    assert_eq!(sent_in(&zone, 0..spent), 0);
    assert!(sent_in(&zone, spent..served) > 0);
    let bound = CLOSED + 160 * SECOND + 2 * RESTART_GRACE_US;
    assert_eq!(sent_in(&zone, served + 5 * h..bound), 0);
    let first = first_at(&zone, bound);
    assert!(first.is_some_and(|at| at <= bound + 5 * h), "{first:?}");
    let kept = agent_planted("spent-kept", run);
    assert!(
        sent_in(&kept, again..bound) > 0,
        "the control whose bound stays spent holds no second declaration"
    );
}

fn broken(b: WatchBounds, handed: Handed) -> Zone {
    let outage = 150 * SECOND;
    let mut zone = Zone::out(b, outage, &refused(1, outage));
    zone.hands = Some(Box::new(move |at, _, up| {
        match (up, at + 1 == STANDBY as usize) {
            (true, _) => Handed::Whole,
            (false, true) => handed,
            (false, false) => Handed::Nothing,
        }
    }));
    zone.run()
}

#[test]
fn a_caller_that_hands_some_of_the_records_or_its_last_read_where_a_read_failed_ends_the_standby_s_gap()
 {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        for handed in [Handed::Short(3), Handed::First] {
            let twin = broken(bounds(h, h / 2), handed);
            let zone = broken(syncing(h), handed);
            assert!(twin.moved(1).is_some(), "window {h}, {handed:?}");
            assert_eq!(
                (&zone.moved, &zone.witnessed),
                (&twin.moved, &twin.witnessed),
                "window {h}, {handed:?}"
            );
        }
        let kept = broken(syncing(h), Handed::Nothing);
        assert!(kept.moved.is_empty(), "window {h}: {:?}", kept.moved);
    }
}

#[test]
fn a_caller_that_hands_a_slice_without_a_shard_gets_no_nomination_of_that_shard() {
    let h = SECOND;
    let twin = broken(bounds(h, h / 2), Handed::Nothing);
    assert!(sent_in(&twin, FELL..150 * SECOND) > 0);
    for b in [bounds(h, h / 2), syncing(h)] {
        let zone = broken(b, Handed::Short(1));
        assert_eq!(sent_in(&zone, 0..150 * SECOND), 0);
    }
}

#[test]
fn records_handed_in_another_order_leave_every_turn_as_it_is() {
    for b in [bounds(SECOND, SECOND / 2), syncing(SECOND)] {
        let outage = 150 * SECOND;
        let ordered = Zone::out(b, outage, &refused(2, outage)).run();
        let mut zone = Zone::out(b, outage, &refused(2, outage));
        zone.hands = Some(Box::new(|_, _, up| match up {
            true => Handed::Reversed,
            false => Handed::Nothing,
        }));
        let zone = zone.run();
        assert_eq!(
            (&zone.moved, &zone.turned, &zone.witnessed),
            (&ordered.moved, &ordered.turned, &ordered.witnessed)
        );
    }
}

#[test]
fn a_sync_the_agent_refuses_ends_no_gap() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let zone = broken(syncing(h), Handed::Twice);
        assert_eq!(zone.duplicates, 299, "window {h}");
        assert!(zone.moved.is_empty(), "window {h}: {:?}", zone.moved);
        assert_eq!(zone.witnessed, [], "window {h}");
    }
}

fn held_at<const N: usize>(b: WatchBounds, standbys: [u64; N], held: [(u64, u64); N]) -> Zone {
    let process = |n: usize| Process::Holds {
        held: (held[n].0 * SECOND, held[n].1 * SECOND),
        again: 2 * RUN,
    };
    let shard = |n: usize| (n as u32 + 1, n as u64 + 1, standbys[n], process(n));
    let shards: Vec<_> = (0..N).map(shard).collect();
    let mut zone = Zone::out(b, 0, &shards);
    zone.reads = Some(Box::new(|_, now| !(AWAY..BACK).contains(&now)));
    zone.run()
}

fn held_from<const N: usize>(b: WatchBounds, standbys: [u64; N], from: [u64; N]) -> Zone {
    held_at(b, standbys, from.map(|at| (at, 2 * RUN / SECOND)))
}

fn moves<const N: usize>(zone: &Zone) -> [Option<u64>; N] {
    std::array::from_fn(|n| zone.moved(n as u32 + 1))
}

const TWO: [u64; 3] = [4, 4, 5];
const ONE: [u64; 3] = [4, 4, 4];
const SPACED: [u64; 3] = [110, 125, 140];
const CLOSE: [u64; 3] = [101, 102, 103];
const TOGETHER: [u64; 3] = [110, 110, 111];
const AWAY: u64 = 5 * SECOND;
const HELD_TO: u64 = BACK + RESTART_GRACE_US;

fn stays<const N: usize>(zone: &Zone) -> [bool; N] {
    moves::<N>(zone).map(|moved| moved.is_none())
}

fn as_with_no_hold<const N: usize>(h: u64, standbys: [u64; N], from: [u64; N]) -> [bool; N] {
    let twin = held_from(bounds(h, h / 2), standbys, from);
    let zone = held_from(syncing(h), standbys, from);
    let stays = stays(&zone);
    assert_eq!(stays, self::stays(&twin), "window {h}, {from:?}");
    for (shard, held) in (1..).zip(from) {
        let free = (held * SECOND).max(HELD_TO.min(RUN));
        let moved = zone.moved(shard).is_none_or(|at| at < AWAY || at >= free);
        assert!(moved, "window {h}, {from:?}: {:?}", zone.moved);
    }
    assert!(zone.moved.iter().all(|m| m.owner_unhealthy), "{from:?}");
    stays
}

#[test]
fn three_owners_that_hold_one_after_another_behind_a_store_s_return_each_lose_their_shard() {
    let h = SECOND;
    let within = |moved: Option<u64>, from: u64, windows: u64| {
        moved.is_some_and(|at| (from..=from + windows * h).contains(&at))
    };
    for b in [bounds(h, h / 2), syncing(h)] {
        for from in [SPACED, [200, 215, 230], [200, 201, 202]] {
            let behind = moves::<3>(&held_from(b, TWO, from));
            let held = from.map(|at| at * SECOND);
            let from = match (b.sync, from == SPACED) {
                (Some(_), true) => [HELD_TO; 3],
                _ => held,
            };
            for (moved, from) in behind.into_iter().zip(from) {
                assert!(within(moved, from, 6), "{:?}: {behind:?}", b.sync);
            }
        }
    }
    for from in [SPACED, CLOSE, [40, 50, 110], [90, 105, 120], [40, 50, 98]] {
        for standbys in [TWO, ONE, [4, 5, 4]] {
            assert_eq!(as_with_no_hold(h, standbys, from), [false; 3], "{from:?}");
            let moved = moves::<3>(&held_from(syncing(h), standbys, from));
            let bound = |at: Option<u64>| within(at, HELD_TO, 10);
            assert!(moved.into_iter().all(bound), "{from:?}: {moved:?}");
        }
    }
    let [first, second, third] = moves(&held_from(syncing(h), TWO, SPACED));
    assert!(
        first < second && third < second,
        "the other standby waits for no declaration dated a span from its own: {third:?}"
    );
}

#[test]
fn the_control_whose_span_holds_the_onset_windows_keeps_three_owners_that_held_a_second_apart() {
    let zone = planted("span-of-onset", || held_from(syncing(SECOND), TWO, CLOSE));
    assert_eq!(
        stays(&zone),
        [true; 3],
        "a span of the onset keeps three owners that held a second apart"
    );
}

#[test]
fn one_standby_takes_three_owners_over_in_the_order_they_held_and_two_windows_apart() {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let zone = held_from(syncing(h), ONE, SPACED);
        let moved = moves::<3>(&zone).map(|at| at.expect("each shard moves"));
        let released = HELD_TO.next_multiple_of(h);
        assert_eq!(moved, [0, 2, 4].map(|n| released + n * h + TURN), "{h}");
    }
    let four = [110, 120, 130, 140];
    assert_eq!(as_with_no_hold(SECOND, [5; 4], four), [false; 4]);
    let moved = moves::<4>(&held_from(syncing(SECOND), [5; 4], four));
    let after = |n: u64| Some(HELD_TO + 2 * n * SECOND + TURN);
    assert_eq!(moved, [0, 1, 2, 3].map(after));
}

#[test]
fn the_control_that_releases_every_held_declaration_at_the_hold_s_end_gives_one_standby_three_takeovers_in_one_turn()
 {
    let zone = planted("released-at-once", || {
        held_from(syncing(SECOND), ONE, SPACED)
    });
    assert_eq!(
        moves(&zone),
        [Some(HELD_TO + TURN); 3],
        "one standby takes the three over in one turn"
    );
}

#[test]
fn three_owners_brake_where_the_last_reads_declared_less_than_two_windows_behind_the_first_as_with_no_hold()
 {
    for h in [SECOND, 2 * SECOND, 3 * SECOND] {
        let w = h / SECOND;
        for standbys in [TWO, ONE] {
            for apart in 0..=3 {
                let braked = [apart < 2; 3];
                let third = [120, 120, 120 + apart * w];
                assert_eq!(as_with_no_hold(h, standbys, third), braked, "{third:?}");
                let pair = [120, 120 + apart * w, 120 + apart * w];
                assert_eq!(as_with_no_hold(h, standbys, pair), braked, "{pair:?}");
                let chain = [120, 120 + apart * w, 120 + 2 * apart * w];
                let braked = [apart < 1; 3];
                assert_eq!(as_with_no_hold(h, standbys, chain), braked, "{chain:?}");
            }
        }
    }
}

#[test]
fn three_owners_that_hold_inside_one_store_outage_or_at_its_edges_do_as_with_no_hold() {
    let h = SECOND;
    for standbys in [TWO, ONE] {
        for from in [[40, 50, 60], [70, 80, 90], [1, 40, 50], [40, 50, 97]] {
            assert_eq!(as_with_no_hold(h, standbys, from), [true; 3], "{from:?}");
        }
        let ahead = [0, 40, 50];
        assert_eq!(as_with_no_hold(h, standbys, ahead), [false; 3]);
        let zone = held_from(syncing(h), standbys, ahead);
        assert_eq!(zone.moved(1), Some(4 * SECOND + TURN));
    }
}

#[test]
fn a_fourth_owner_that_holds_behind_three_that_brake_together_stays_as_with_no_hold() {
    let h = SECOND;
    for standbys in [[5; 4], [4, 5, 4, 5]] {
        for fourth in [120, 170] {
            let inside = [110, 110, 110, fourth];
            assert_eq!(as_with_no_hold(h, standbys, inside), [true; 4]);
        }
        for fourth in [110, 170] {
            let outage = [40, 50, 60, fourth];
            assert_eq!(as_with_no_hold(h, standbys, outage), [true; 4]);
        }
    }
}

#[test]
fn an_owner_that_serves_again_while_the_brake_holds_frees_the_two_others_as_with_no_hold() {
    let h = SECOND;
    let end = 2 * RUN / SECOND;
    for (serves, freed) in [(130, HELD_TO), (200, 200 * SECOND)] {
        for standbys in [TWO, ONE] {
            let held = [(110, serves), (110, end), (111, end)];
            let twin = moves(&held_at(bounds(h, h / 2), standbys, held));
            let moved = moves::<3>(&held_at(syncing(h), standbys, held));
            let both = serves * SECOND + 3 * TURN;
            assert_eq!(twin, [None, Some(both), Some(both)], "{serves}");
            assert_eq!(moved[0], None, "{serves}");
            for at in &moved[1..] {
                let within = at.is_some_and(|at| (freed..=freed + 4 * h).contains(&at));
                assert!(within, "{serves}: {moved:?}");
            }
        }
    }
}

fn none_stays(zone: &Zone) -> bool {
    zone.moved.len() == zone.records.len()
}

#[test]
fn the_control_that_dates_a_declaration_inside_the_gap_moves_three_owners_that_held_inside_or_ahead_of_one_outage()
 {
    for from in [[40, 50, 60], [1, 40, 50]] {
        let zone = planted("dated-in-gap", || held_from(syncing(SECOND), TWO, from));
        assert!(
            none_stays(&zone),
            "a declaration dated inside the gap counts against none of its outage, {from:?}"
        );
    }
}

#[test]
fn the_control_whose_held_declarations_count_against_none_moves_three_owners_that_held_together() {
    let zone = planted("held-uncounted", || {
        held_from(syncing(SECOND), TWO, TOGETHER)
    });
    assert!(none_stays(&zone), "three that held together move");
}

#[test]
fn the_control_that_counts_no_three_against_a_fourth_moves_the_fourth_owner_behind_three_that_brake()
 {
    let zone = planted("ungrouped", || {
        held_from(syncing(SECOND), [5; 4], [110, 110, 110, 120])
    });
    assert_eq!(
        stays(&zone),
        [true, true, true, false],
        "the fourth moves behind three that brake"
    );
}
