use super::HostGate;
use super::agent::tests::{boot_of, directory, keys, record, reporting, slices};
use super::agent::{Agent, HostSample, Inputs, RESTART_GRACE_US, Synced};
use super::link::tests::run;
use super::link::{Inbound, Status};
use super::time_namespace::Source;
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::{Revalidated, WatchBounds};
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
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Process {
    Serves,
    Silent,
    SilentUntil(u64),
    Held,
    HeldFrom(u64),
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

struct Zone {
    now: u64,
    b: WatchBounds,
    agents: Vec<Agent>,
    mail: Vec<Mail>,
    directory: Directory<HostProjection>,
    records: Vec<ShardRecord>,
    processes: Vec<(u32, u64, Process)>,
    outage: u64,
    away: &'static [(u64, u64)],
    unread: Option<(usize, u64, u64)>,
    started: Option<(u64, u64)>,
    /// The times at which each host's health bit changed, starting from true.
    turned: Vec<Vec<u64>>,
    moved: Vec<Move>,
}

fn agent_of(b: WatchBounds, own: Host, boot: [u8; 16]) -> Agent {
    let writer = reporting(own, 3 * SECOND);
    let gate = (&HostGate::qualified(), &Source::INITIAL);
    Agent::new(gate, (own, boot, 500), b, keys(own), writer).unwrap()
}

impl Zone {
    fn new(b: WatchBounds, shards: &[(u32, u64, Process)]) -> Self {
        let owned = |&(shard, standby, process)| (shard, OWNER, standby, process);
        Self::out(b, 0, &shards.iter().map(owned).collect::<Vec<_>>())
    }

    fn out(b: WatchBounds, outage: u64, shards: &[(u32, u64, u64, Process)]) -> Self {
        let hosts: Vec<Host> = (1..=HOSTS).map(host).collect();
        let agent = |own: &Host| agent_of(b, *own, boot_of(*own));
        let placement: Vec<(Host, Partition)> = (1..=HOSTS)
            .map(|n| (host(n), Partition(n as u32)))
            .collect();
        Self {
            now: 0,
            b,
            agents: hosts.iter().map(agent).collect(),
            mail: vec![Default::default(); HOSTS as usize],
            directory: directory(1, &placement),
            records: (shards.iter())
                .map(|&(shard, owner, standby, _)| record(shard, owner, Some(standby)))
                .collect(),
            processes: (shards.iter())
                .map(|&(shard, owner, _, process)| (shard, owner, process))
                .collect(),
            outage,
            away: &[],
            unread: None,
            started: None,
            turned: vec![Vec::new(); HOSTS as usize],
            moved: Vec::new(),
        }
    }

    fn gone(&self, now: u64) -> bool {
        let away = |&(from, to): &(u64, u64)| (from..to).contains(&now);
        self.away.iter().any(away)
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
                Process::HeldFrom(from) => {
                    let phase = match now >= from {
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
        if let Some((n, _)) = self.started.filter(|&(_, at)| at == now) {
            let at = n as usize - 1;
            self.agents[at] = agent_of(self.b, host(n), [n as u8 | 0xB0; 16]);
            self.mail[at] = Mail::default();
        }
        let up = (now == 0 || now >= self.outage) && !self.gone(now);
        let unread = self.unread;
        for (at, agent) in self.agents.iter_mut().enumerate() {
            let unread = unread.is_some_and(|(n, from, to)| n == at && (from..to).contains(&now));
            let synced = up && !unread;
            let Mail { beats, probes } = std::mem::take(&mut self.mail[at]);
            let inputs = Inputs {
                statuses: &statuses[at],
                other_version_statuses: 0,
                heartbeats: &slices(&beats),
                probes: &slices(&probes),
                sync: synced.then_some(Synced {
                    records: &self.records,
                    directory: &self.directory,
                }),
                clock: Clock::Trusted { sampled_at: now },
                wall_us: now,
                host: HostSample::UNAVAILABLE,
                unread: None,
                attempts: None,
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
        let unhealthy: Vec<bool> = (self.agents.iter())
            .map(|agent| !agent.healthy(now))
            .collect();
        for (turned, &unhealthy) in self.turned.iter_mut().zip(&unhealthy) {
            if unhealthy == turned.len().is_multiple_of(2) {
                turned.push(now);
            }
        }
        for (by, to, witness) in nominated {
            self.take(by, to, witness, &unhealthy);
        }
        self.now += TURN;
    }

    fn take(&mut self, by: Host, to: VolumeId, witness: Revalidated, unhealthy: &[bool]) {
        let answers = self.now >= self.outage && !self.gone(self.now);
        let record = (self.records.iter_mut()).find(|r| r.shard == witness.shard);
        let record = record.unwrap();
        let named = record.standby == Some(by)
            && record.active == to
            && Target::of(record) == witness.target;
        if named && self.now < witness.until_us && answers {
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

struct Order {
    name: &'static str,
    standbys: [u64; 3],
    held_from: [u64; 3],
    away: &'static [(u64, u64)],
    unread: Option<(usize, u64, u64)>,
    started: Option<(u64, u64)>,
    moves_from: [u64; 3],
}

#[test]
fn three_owners_that_hold_apart_each_lose_their_shard_on_their_host_s_own_word() {
    const OUT: (u64, u64) = (5 * SECOND, 100 * SECOND);
    let h = SECOND;
    let orders = [
        Order {
            name: "between two store outages",
            standbys: [4, 4, 5],
            held_from: [102, 108, 114],
            away: &[OUT, (118 * SECOND, 300 * SECOND)],
            unread: None,
            started: None,
            moves_from: [102, 108, 300],
        },
        Order {
            name: "in two store outages one answered read apart",
            standbys: [4, 4, 5],
            held_from: [40, 50, 110],
            away: &[OUT, (OUT.1 + TURN, 130 * SECOND)],
            unread: None,
            started: None,
            moves_from: [100, 100, 130],
        },
        Order {
            name: "while their standby's own reads fail",
            standbys: [4, 4, 4],
            held_from: [40, 60, 80],
            away: &[],
            unread: Some((3, OUT.0, OUT.1)),
            started: None,
            moves_from: [40, 60, 80],
        },
        Order {
            name: "beside a start of their standby's agent",
            standbys: [4, 4, 4],
            held_from: [110, 125, 140],
            away: &[OUT],
            unread: None,
            started: Some((4, 127 * SECOND)),
            moves_from: [110, 130, 140],
        },
    ];
    for order in orders {
        let process = |n: usize| Process::HeldFrom(order.held_from[n] * SECOND);
        let shard = |n: usize| (n as u32 + 1, n as u64 + 1, order.standbys[n], process(n));
        let shards: Vec<_> = (0..3).map(shard).collect();
        let mut zone = Zone::out(bounds(h, h / 2), 0, &shards);
        (zone.away, zone.unread, zone.started) = (order.away, order.unread, order.started);
        let zone = zone.run();
        for (shard, from) in (1..).zip(order.moves_from) {
            let at = zone.moved(shard);
            let within = |at: u64| (from * SECOND..=from * SECOND + 6 * h).contains(&at);
            assert!(
                at.is_some_and(within),
                "{}: shard {shard} moved at {at:?}",
                order.name
            );
        }
        assert_eq!(zone.moved.len(), 3, "{}: {:?}", order.name, zone.moved);
        assert!(
            zone.moved.iter().all(|m| m.owner_unhealthy),
            "{}: {:?}",
            order.name,
            zone.moved
        );
    }
}

fn renamed(change: Option<(usize, u64)>) -> Zone {
    let held = Process::HeldFrom(110 * SECOND);
    let shards = [
        (1, 1, 4, held),
        (2, 2, 4, held),
        (3, 3, 4, Process::HeldFrom(111 * SECOND)),
        (4, 1, 5, held),
        (5, 5, 1, Process::Serves),
    ];
    let mut zone = Zone::out(bounds(SECOND, SECOND / 2), 0, &shards);
    while zone.now <= RUN {
        if let Some((record, standby)) = change.filter(|_| zone.now == 150 * SECOND) {
            zone.records[record].standby = Some(host(standby));
        }
        zone.turn();
    }
    zone
}

#[test]
fn no_shard_of_three_hosts_that_declare_together_moves_where_a_record_names_their_standby_for_one_more_shard()
 {
    let declaring = |zone: &Zone| zone.turned[..3].iter().all(|turned| turned.len() == 1);
    let still = renamed(None);
    assert_eq!(still.moved, [], "the records do not change");
    assert!(declaring(&still), "{:?}", still.turned);
    let serving = renamed(Some((4, 4)));
    assert_eq!(
        serving.moved,
        [],
        "host 4 is named standby of a shard of host 5, which serves"
    );
    let zone = renamed(Some((3, 4)));
    assert_eq!(
        zone.moved,
        [],
        "host 4 is named standby of a further held shard of host 1"
    );
}
