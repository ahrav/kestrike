//! `Walk` runs one `Agent` for each of the six hosts beside the zone loop of a `Cell`.
//! `Walk::published` emits one `Starting` status for `self.owner.host` when `now` equals the start time returned by
//! `started(since, now)`.
//! `Walk::attempt` requires the standby to nominate `record.active` with a matching witness shard and target while
//! `self.now < witness.until_us`. The owner's mark in the volume record gates `take_over` for that nomination.

use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::{Revalidated, WatchBounds};
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::report::{Health, Phase, Reader, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::failover::zone_loop::slot::{MOVE_WINDOW_US, MOVES_MAX, UNCOUNTED};
use crate::failover::zone_loop::status::{Blocker, Moved, ShardState};
use crate::host::HostGate;
use crate::host::agent::tests::{
    boot_of, directory, keys, last_sync, planted, reader_key, reporting, slices,
};
use crate::host::agent::{Agent, HostSample, Inputs, RESTART_GRACE_US, Synced};
use crate::host::link::tests::run;
use crate::host::link::{Inbound, Status};
use crate::host::time_namespace::Source;
use crate::net::ownership::ShardGeneration;

use super::actuate::{Cell, take_over};
use super::moves::{BOUND, Row, enrolls, row, zone};
use super::observe::S;
use super::returned_owner::raise;
use super::takeover_fence::{detach_calls, marked, nominating};

const HOSTS: u64 = 6;
const TURN: u64 = S / 2;
const TICK: u64 = 10 * S;
const WINDOW: u64 = S;
const BACKOFF_MAX: u64 = 8 * S;

fn bounds() -> WatchBounds {
    let h = WINDOW;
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
            holder_grace: h / 2,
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

/// For `now >= since`, `started` returns the one-based start number and timestamp of the latest start at or before
/// `now`. For `now < since`, it returns `(1, since)`.
fn started(since: u64, now: u64) -> (u32, u64) {
    let (mut number, mut at, mut backoff) = (1, since, S);
    while at + TURN + backoff <= now {
        at += TURN + backoff;
        number += 1;
        backoff = (2 * backoff).min(BACKOFF_MAX);
    }
    (number, at)
}

#[derive(Clone, Default)]
struct Mail {
    beats: Vec<Vec<u8>>,
    senders: Vec<Host>,
    probes: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, Copy)]
struct Looping {
    host: Host,
    since: u64,
    first_pid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Move {
    at: u64,
    from: Host,
    to: Host,
}

#[derive(Debug, Clone, Copy)]
struct Read {
    at: u64,
    row: Row,
    moved: Option<Moved>,
    enrolls: bool,
    owner: Host,
    standby: Option<Host>,
}

/// A run of syncs that one agent accepted over one reading of the record: the times of its first and last sync, with
/// the generation and the attempts that the record read.
type SyncRun = (u64, u64, (ShardGeneration, u32));

struct Walk {
    cell: Cell,
    agents: Vec<Agent>,
    mail: Vec<Mail>,
    directory: Directory<HostProjection>,
    now: u64,
    pids: Vec<u32>,
    owner: Looping,
    load_us: u64,
    serves: bool,
    progresses: bool,
    /// `bumps` raises the record once more in the turn of each takeover's write, as the successor's next start
    /// does, so the first sync that names the successor owner reads the record two attempts above the one it
    /// was taken over at.
    bumps: bool,
    lost: Option<Host>,
    sealed: Vec<Vec<VolumeEntry>>,
    waits: Option<(Host, u32)>,
    refused: Option<(Host, u64)>,
    fell: Vec<Option<u64>>,
    nominated: Vec<(u64, Host, bool)>,
    named: Vec<Host>,
    moves: Vec<Move>,
    /// The runs of syncs of each host's agent.
    synced: Vec<Vec<SyncRun>>,
    reads: Vec<Read>,
    parts: Vec<ZonePart>,
}

fn index(host: Host) -> usize {
    host.get() as usize - 1
}

fn next_pid(pids: &mut [u32], host: Host) -> u32 {
    let pid = &mut pids[index(host)];
    *pid += 1;
    *pid
}

impl Walk {
    fn new(load_us: u64) -> Self {
        let (cell, owner) = zone(1);
        let hosts: Vec<Host> = (1..=HOSTS).map(host).collect();
        let agent = |own: &Host| {
            let identity = (*own, boot_of(*own), 500);
            let writer = reporting(*own, 3 * S);
            let gate = HostGate::qualified();
            let gate = (&gate, &Source::INITIAL);
            Agent::new(gate, identity, bounds(), keys(*own), writer).unwrap()
        };
        let placement: Vec<(Host, Partition)> = (1..=HOSTS)
            .map(|number| (host(number), Partition(number as u32)))
            .collect();
        let now = cell.now_us;
        let mut pids = vec![0; HOSTS as usize];
        let first_pid = next_pid(&mut pids, owner);
        Self {
            agents: hosts.iter().map(agent).collect(),
            mail: vec![Mail::default(); HOSTS as usize],
            directory: directory(1, &placement),
            now,
            pids,
            owner: Looping {
                host: owner,
                since: now,
                first_pid,
            },
            load_us,
            serves: false,
            progresses: false,
            bumps: false,
            lost: None,
            sealed: vec![Vec::new(); HOSTS as usize],
            waits: None,
            refused: None,
            fell: vec![None; HOSTS as usize],
            nominated: Vec::new(),
            named: Vec::new(),
            moves: Vec::new(),
            synced: vec![Vec::new(); HOSTS as usize],
            reads: Vec::new(),
            parts: Vec::new(),
            cell,
        }
    }

    fn published(&mut self) -> Vec<Vec<Status>> {
        let now = self.now;
        let record = self.cell.shard(1);
        let idle =
            |pid: u32, phase: Phase| Status::idle(record.shard, record.active, run(pid), phase);
        let mut statuses = vec![Vec::new(); HOSTS as usize];
        let Looping {
            host: owner,
            since,
            first_pid,
        } = self.owner;
        let (number, start) = started(since, now);
        if self.serves && !self.moves.is_empty() {
            if now >= since && now.is_multiple_of(S) {
                let entry = super::deposed::serving(&record);
                statuses[index(owner)].push(Status {
                    tenure: entry.tenure,
                    entry: Some(entry),
                    ..idle(first_pid, Phase::Serving)
                });
            }
        } else if self.progresses && !self.moves.is_empty() && now < since {
            if now.is_multiple_of(S) {
                let entry = VolumeEntry {
                    serving: Some(crate::failover::serving::State::Recovering),
                    phase: Some(Phase::Recovering),
                    ..super::deposed::serving(&record)
                };
                statuses[index(owner)].push(Status {
                    tenure: entry.tenure,
                    entry: Some(entry),
                    ..idle(first_pid, Phase::Recovering)
                });
            }
        } else if now == start {
            let pid = first_pid + number - 1;
            self.pids[index(owner)] = pid;
            statuses[index(owner)].push(idle(pid, Phase::Starting));
        }
        let waiting = record.standby.map(|standby| match self.waits {
            Some((host, pid)) if host == standby => (standby, pid),
            _ => (standby, next_pid(&mut self.pids, standby)),
        });
        self.waits = waiting;
        if let Some((standby, pid)) = waiting.filter(|_| now.is_multiple_of(S)) {
            statuses[index(standby)].push(idle(pid, Phase::Standby));
        }
        if let Some(lost) = self.lost {
            statuses[index(lost)].clear();
        }
        statuses
    }

    fn lose(&mut self, lost: Host) {
        self.cell.lose(lost.get());
        self.lost = Some(lost);
    }

    fn turn(&mut self) {
        let now = self.now;
        let statuses = self.published();
        let records = [self.cell.shard(1)];
        let mut next = vec![Mail::default(); HOSTS as usize];
        let mut nominations: Vec<(Host, VolumeId, Revalidated, bool)> = Vec::new();
        for (at, agent) in self.agents.iter_mut().enumerate() {
            let own = host(at as u64 + 1);
            if self.lost == Some(own) {
                self.mail[at] = Mail::default();
                continue;
            }
            let Mail {
                beats,
                senders,
                probes,
            } = std::mem::take(&mut self.mail[at]);
            let heard = senders.contains(&records[0].owner);
            let inputs = Inputs {
                statuses: &statuses[at],
                other_version_statuses: 0,
                unstarted_owners: None,
                heartbeats: &slices(&beats),
                probes: &slices(&probes),
                sync: Some(Synced {
                    records: &records,
                    directory: &self.directory,
                }),
                clock: Clock::Trusted { sampled_at: now },
                wall_us: now,
                host: HostSample::UNAVAILABLE,
                unread: &[],
                attempts: &[],
            };
            let out = agent.turn(now, inputs);
            if let Some((accepted, read)) = last_sync(agent, records[0].shard) {
                match self.synced[at].last_mut() {
                    Some((_, last, held)) if *held == read => *last = accepted,
                    _ => self.synced[at].push((accepted, accepted, read)),
                }
            }
            if let Some(report) = &out.report {
                let read = Reader::default().accept(report, reader_key).unwrap();
                self.sealed[at].clone_from(&read.entries);
            }
            for (to, bytes) in out.heartbeats {
                next[index(to)].beats.push(bytes);
                next[index(to)].senders.push(own);
            }
            for (to, bytes) in out.probes {
                next[index(to)].probes.push(bytes.to_vec());
            }
            for (to, message) in out.messages {
                if let Inbound::Nominate(witness) = message {
                    nominations.push((own, to, witness, heard));
                }
            }
            if self.fell[at].is_none() && !agent.healthy(now) {
                self.fell[at] = Some(now);
            }
        }
        self.mail = next;
        for (by, to, witness, heard) in nominations {
            self.attempt(by, to, witness, heard);
        }
        self.now += TURN;
    }

    fn attempt(&mut self, by: Host, to: VolumeId, witness: Revalidated, heard: bool) {
        let record = self.cell.shard(1);
        let named = record.standby == Some(by)
            && record.active == to
            && record.shard == witness.shard
            && Target::of(&record) == witness.target;
        if !named || self.now >= witness.until_us {
            return;
        }
        self.nominated.push((self.now, by, heard));
        if !marked(&self.cell.volume(1), record.owner) {
            self.refused = Some((by, self.now));
            return;
        }
        let to = take_over(&self.cell, 1);
        if self.bumps {
            raise(&self.cell);
        }
        self.moves.push(Move {
            at: self.now,
            from: record.owner,
            to,
        });
        self.owner = Looping {
            host: to,
            since: self.now + TURN + self.load_us,
            first_pid: next_pid(&mut self.pids, to),
        };
        (self.refused, self.waits) = (None, None);
    }

    fn tick(&mut self) {
        let (at, now) = (self.cell.now_us, self.now);
        assert_eq!(at, now, "the loop's clock and the agents' clock");
        let record = self.cell.shard(1);
        for number in 1..=HOSTS {
            if self.lost.is_some_and(|lost| lost.get() == number) {
                continue;
            }
            let health = match self.agents[number as usize - 1].healthy(now) {
                true => Health::Healthy,
                false => Health::Unhealthy,
            };
            self.cell.fixture.health.insert(number, health);
            let refused = self.refused.filter(|&(by, at)| {
                by.get() == number && record.standby == Some(by) && now - at <= TICK
            });
            let entry = refused.map(|(_, at)| nominating(&record, Some(now - at)));
            let sealed = self.sealed[number as usize - 1].iter().copied();
            let entries: Vec<VolumeEntry> = entry.into_iter().chain(sealed).collect();
            self.cell.fixture.publish(number, &entries);
        }
        let directory = Ok(self.cell.fixture.directory());
        let tick = (self.cell.zone).tick(directory, &mut self.cell.fixture.world, at);
        self.cell.actuate(&tick.survey);
        self.cell.after_actuate();
        let after = self.cell.shard(1);
        let (row, moved) = row(&tick.survey);
        self.reads.push(Read {
            at,
            row,
            moved,
            enrolls: enrolls(&tick.survey),
            owner: after.owner,
            standby: after.standby,
        });
        if let Some(standby) = after.standby.filter(|_| after.standby != record.standby) {
            self.named.push(standby);
        }
        self.parts.push(tick.part);
        for _ in 0..TICK / TURN {
            self.turn();
        }
    }
}

const _: () = assert!(MOVES_MAX == 2);

const BACKOFFS: [u64; 10] = [1, 2, 4, 8, 8, 8, 8, 8, 8, 8];

fn start_at(since: u64, number: usize) -> u64 {
    let waits = BACKOFFS[..number - 1].iter();
    since + waits.map(|backoff| TURN + backoff * S).sum::<u64>()
}

struct Moved1 {
    walk: Walk,
    first: Host,
    second: Host,
    one: Move,
    last_us: u64,
}

fn one_move(load_us: u64) -> Moved1 {
    one_move_of(Walk::new(load_us))
}

fn one_move_of(mut walk: Walk) -> Moved1 {
    let (start, first) = (walk.now, walk.owner.host);
    let second = walk.cell.shard(1).standby.expect("the zone's standby");
    while walk.moves.is_empty() {
        assert!(walk.now < start + MOVE_WINDOW_US, "no move in an hour");
        walk.tick();
    }
    let one = walk.moves[0];
    let first_fall = start_at(start, 11);
    assert_eq!(first_fall, start + 68 * S);
    assert_eq!(first_fall - start_at(start, 10), 8 * S + TURN);
    assert!(start_at(start, 10) - start <= RESTART_GRACE_US);
    assert_eq!(walk.fell[index(first)], Some(first_fall));
    let (nominated, by, heard) = walk.nominated[0];
    assert_eq!(by, second);
    assert!(
        heard,
        "the first nomination follows a heartbeat of the owner"
    );
    let windows = first_fall + 3 * WINDOW..=first_fall + 10 * WINDOW;
    assert!(windows.contains(&nominated), "nominated at {nominated}");
    assert_eq!((one.from, one.to), (first, second));
    assert!(one.at > nominated);
    let last_us = (one.at / TICK + 1) * TICK;
    Moved1 {
        walk,
        first,
        second,
        one,
        last_us,
    }
}

#[test]
fn a_shard_whose_owner_exits_behind_every_start_moves_once_and_keeps_its_second_owner() {
    let Moved1 {
        mut walk,
        second,
        one,
        last_us,
        ..
    } = one_move(0);
    while walk.now < last_us + MOVE_WINDOW_US {
        walk.tick();
    }
    let held: Vec<&Read> = (walk.reads.iter())
        .filter(|read| read.at >= last_us)
        .collect();
    assert_eq!(held.len() as u64, MOVE_WINDOW_US / TICK);
    let moved = Some(Moved { count: 1, last_us });
    for read in &held {
        let at = read.at;
        assert_eq!((read.row, read.moved), (BOUND, moved), "at {at}");
        assert_eq!((read.owner, read.standby), (second, None), "at {at}");
        assert!(!read.enrolls, "at {at}");
    }
    for part in &walk.parts[walk.parts.len() - held.len()..] {
        let blocked = part.blockers[Blocker::MoveBound.position()];
        assert_eq!((blocked, part.moved_unserved), (1, 1));
    }
    assert_eq!(walk.named, []);

    for _ in 0..60 {
        walk.tick();
    }
    let third = walk
        .cell
        .shard(1)
        .standby
        .expect("a standby behind the hour");
    assert_eq!(walk.named, [third]);
    assert_eq!(walk.moves, [one]);
    assert_eq!(walk.fell[index(second)], None);
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 1);
}

const LOAD: u64 = 120 * S;

/// Runs `walk`, whose successor's first load lasts `LOAD`, through one move and the hour behind it. The shard
/// moves once, the loop names the successor a standby inside that load and holds one counted move from the
/// successor's first short start on, and the successor's host reads healthy throughout. Returns the walk and the
/// move.
fn kept_through_a_first_load(walk: Walk) -> (Walk, Move) {
    let Moved1 {
        mut walk,
        first,
        second,
        one,
        last_us,
    } = one_move_of(walk);
    while walk.now < last_us + MOVE_WINDOW_US {
        walk.tick();
    }
    assert_eq!(walk.moves, [one]);
    let third = walk
        .cell
        .shard(1)
        .standby
        .expect("the first load's standby");
    assert_eq!(walk.named, [third]);
    assert!(third != first && third != second);
    let began = one.at + TURN + LOAD;
    let named = (walk.reads.iter()).find(|read| read.standby == Some(third));
    let named = named.expect("a read behind the designation").at;
    assert!(named < began, "named at {named}, the load ends at {began}");
    let withheld = (ShardState::Protected, Some(Blocker::MoveBound));
    let moved = Some(Moved { count: 1, last_us });
    let shown = (began / TICK + 2) * TICK;
    for read in walk.reads.iter().filter(|read| read.at >= shown) {
        let at = read.at;
        assert_eq!((read.row, read.moved), (withheld, moved), "at {at}");
        assert_eq!((read.owner, read.standby), (second, Some(third)), "at {at}");
    }
    assert_eq!(walk.fell[index(second)], None);
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 1);
    (walk, one)
}

#[test]
fn a_successor_whose_first_load_outlasts_the_loop_s_ticks_keeps_the_shard_beside_its_named_standby()
{
    kept_through_a_first_load(Walk::new(LOAD));
}

/// One takeover beside a loop and agents that `Walk` builds once and never starts again. The record is raised
/// once more in the turn of the takeover's write, so the successor's agent, which synced the first owner's
/// record in that turn, reads its host as owner for the first time one turn later and two attempts above its
/// nomination. That gap between its two syncs, `TURN`, is an input of the case, read from the syncs that each
/// agent accepted.
#[test]
fn a_successor_whose_agent_first_reads_its_takeover_behind_a_bump_keeps_the_shard_beside_its_named_standby()
 {
    let bumped = Walk {
        bumps: true,
        ..Walk::new(LOAD)
    };
    let (start, aimed) = (bumped.now, bumped.cell.shard(1));
    let (walk, one) = kept_through_a_first_load(bumped);
    let read = |raises| (aimed.generation, aimed.attempts + raises);
    let ended = walk.now - TURN;
    let synced = vec![(start, one.at, read(0)), (one.at + TURN, ended, read(2))];
    assert_eq!(
        walk.synced,
        vec![synced; HOSTS as usize],
        "each agent reads the takeover behind the bump alone, one turn behind its last read ahead of it"
    );
}

const LONG_LOAD: u64 = 600 * S;

#[test]
fn a_successor_lost_behind_a_first_load_of_ten_minutes_is_taken_over_by_the_standby_named_in_the_load()
 {
    let mut walk = Walk::new(LONG_LOAD);
    walk.progresses = true;
    let Moved1 {
        mut walk,
        first,
        second,
        one,
        ..
    } = one_move_of(walk);
    while walk.now < one.at + TURN + LONG_LOAD {
        walk.tick();
    }
    let third = walk.cell.shard(1).standby.expect("the load's standby");
    assert_eq!(walk.named, [third]);
    assert!(third != first && third != second);
    assert_eq!(walk.moves, [one]);
    assert_eq!(walk.fell[index(second)], None);
    for read in walk.reads.iter().filter(|read| read.at > one.at) {
        assert_eq!(read.row.1, None, "at {}", read.at);
    }
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 0);

    let lost = walk.now;
    walk.lose(second);
    let mut detached = None;
    while walk.moves.len() < 2 {
        assert!(walk.now < lost + MOVE_WINDOW_US, "no takeover in an hour");
        let at = walk.now;
        walk.tick();
        if detach_calls(&walk.cell, second) > 0 {
            detached.get_or_insert(at);
        }
    }
    let two = walk.moves[1];
    assert_eq!((two.from, two.to), (second, third));
    let behind = walk.nominated.iter().find(|(at, ..)| *at >= lost);
    let (nominated, by, _) = *behind.expect("a nomination behind the loss");
    assert_eq!(by, third);
    let windows = lost + 3 * WINDOW..=lost + 10 * WINDOW;
    assert!(windows.contains(&nominated), "nominated at {nominated}");
    let detach = lost + 20 * S;
    assert_eq!(
        detached,
        Some(detach),
        "the first tick behind the nomination ends the attach, and the next detaches"
    );
    assert_eq!(
        two.at,
        detach + 2 * 300 * S + 2 * 10 * S,
        "the takeover writes on the tick of the mark, two settle times and two ticks behind the detach"
    );
    let last_us = (two.at / TICK + 1) * TICK;
    for _ in 0..6 {
        walk.tick();
    }
    let moved = Some(Moved { count: 2, last_us });
    for read in walk.reads.iter().filter(|read| read.at >= last_us) {
        let at = read.at;
        assert_eq!((read.row, read.moved), (BOUND, moved), "at {at}");
        assert_eq!((read.owner, read.standby), (third, None), "at {at}");
    }
    assert_eq!(walk.moves, [one, two]);
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 1);
}

#[test]
fn the_control_that_reads_no_takeover_mark_moves_the_shard_a_second_time_inside_the_hour() {
    for bumps in [false, true] {
        let (moves, fired) = planted("unmarked", || {
            let walk = Walk {
                bumps,
                ..Walk::new(LOAD)
            };
            let Moved1 {
                mut walk,
                second,
                one,
                last_us,
                ..
            } = one_move_of(walk);
            while walk.moves.len() < 2 && walk.now < last_us + MOVE_WINDOW_US {
                walk.tick();
            }
            assert!(
                walk.fell[index(second)].is_some_and(|fell| fell < one.at + TURN + LOAD),
                "the successor's host reads unhealthy inside its first load: {:?}",
                walk.fell[index(second)]
            );
            (walk.moves, crate::host::agent::tests::fired())
        });
        let violation =
            "with the takeover's mark unread the shard moves a second time inside the hour";
        let [one, two] = moves[..] else {
            panic!("{violation}, bumps {bumps}: {moves:?}")
        };
        assert_eq!(two.from, one.to, "{violation}, bumps {bumps}");
        assert!(
            two.at - one.at < MOVE_WINDOW_US,
            "{violation}, bumps {bumps}"
        );
        assert!(fired, "the plant changed a read of the mark, bumps {bumps}");
    }
}

#[test]
fn the_control_that_counts_no_move_names_a_standby_and_raises_no_alarm() {
    UNCOUNTED.set(true);
    let Moved1 {
        mut walk,
        second,
        one,
        last_us,
        ..
    } = one_move(0);
    while walk.now < last_us + MOVE_WINDOW_US {
        walk.tick();
    }
    UNCOUNTED.set(false);
    let violation = "the planted count names a standby behind one takeover and raises no alarm";
    assert!(walk.reads.iter().all(|read| read.row != BOUND));
    assert_eq!(walk.named.len(), 1, "{violation}: {:?}", walk.named);
    assert_eq!(walk.moves, [one]);
    assert_eq!(walk.fell[index(second)], None);
    let fired = fired_on_parts("moved-unserved", &walk.parts);
    assert_eq!(fired, 0, "{violation}");
}

#[test]
fn a_shard_whose_successor_serves_moves_once_and_gets_its_standby_with_no_alarm() {
    let serving = Walk {
        serves: true,
        ..Walk::new(0)
    };
    let Moved1 {
        mut walk,
        first,
        second,
        one,
        last_us,
    } = one_move_of(serving);
    while walk.now < last_us + 600 * S {
        walk.tick();
    }
    let third = walk.cell.shard(1).standby.expect("the successor's standby");
    assert_eq!(walk.named, [third]);
    assert!(third != second);
    let behind: Vec<&Read> = (walk.reads.iter())
        .filter(|read| read.at >= last_us)
        .collect();
    for read in &behind {
        assert_eq!((read.owner, read.moved), (second, None), "at {}", read.at);
        assert!(read.row.1 != Some(Blocker::MoveBound), "at {}", read.at);
    }
    assert_eq!(walk.moves, [one]);
    assert_eq!(one.from, first);
    assert_eq!(walk.fell[index(second)], None);
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 0);
}
