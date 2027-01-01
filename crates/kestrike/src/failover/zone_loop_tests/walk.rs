//! `Walk` runs one `Agent` for each of the six hosts beside the zone loop of a `Cell`.
//! `Walk::published` emits one `Starting` status for `self.owner.host` when `now` equals the start time returned by
//! `started(since, now)`. A first owner that `Walk::opened` starts publishes a `Serving` status each second until the
//! first move, its start included, and no `Starting` one. `Walk::hand_off` is the first owner's planned transfer, which
//! counts as a move of the walk.
//! `Walk::attempt` requires the standby to nominate `record.active` with a matching witness shard and target while
//! `self.now < witness.until_us`. The owner's mark in the volume record gates `take_over` for that nomination.

use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::beat;
use crate::failover::detect::host::{Revalidated, WatchBounds};
use crate::failover::detect::tests::key;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, NamedCheckpoint, ShardRecord, VolumeId};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::report::{Health, Members, Phase, Reader, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::room;
use crate::failover::zone_loop::actuate::Outcome;
use crate::failover::zone_loop::directory::{Directory, DirectoryState, HostProjection};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::slot::{MOVE_WINDOW_US, MOVES_MAX, UNCOUNTED};
use crate::failover::zone_loop::status::{Blocker, Moved, ShardState};
use crate::host::HostGate;
use crate::host::agent::tests::{boot_of, directory, keys, planted, reader_key, reporting, slices};
use crate::host::agent::{Agent, HostSample, Inputs, RESTART_GRACE_US, Synced};
use crate::host::lane::admits_transfer;
use crate::host::link::tests::run;
use crate::host::link::{Inbound, Status};
use crate::host::time_namespace::Source;
use crate::storage::Session;
use crate::storage::store::{Key, Outgoing};

use super::actuate::{Cell, advanced, shard, take_over};
use super::moves::{BOUND, Row, enrolls, row, zone};
use super::observe::{S, owner};
use super::over_ticks::view_of;
use super::takeover_fence::{detach_calls, marked, nominating};
use super::units::slot_host;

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

struct Walk {
    cell: Cell,
    agents: Vec<Agent>,
    mail: Vec<Mail>,
    directory: Directory<HostProjection>,
    now: u64,
    pids: Vec<u32>,
    owner: Looping,
    load_us: u64,
    /// The tenure of a first owner that serves, until its planned transfer.
    session: Option<Session>,
    serves: bool,
    progresses: bool,
    lost: Option<Host>,
    sealed: Vec<Vec<VolumeEntry>>,
    waits: Option<(Host, u32)>,
    refused: Option<(Host, u64)>,
    fell: Vec<Option<u64>>,
    nominated: Vec<(u64, Host, bool)>,
    /// Each nomination that an agent sends, whatever it names: the time, the agent's host and the target it names.
    sent: Vec<(u64, Host, Target)>,
    /// The turn at which the agents first read each record of another owner or attempt.
    synced: Vec<(u64, Target)>,
    /// Each heartbeat of the owner to the standby its record names: the time it left, and its health bit.
    beats: Vec<(u64, bool)>,
    named: Vec<Host>,
    moves: Vec<Move>,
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
        Self::over(zone(1), load_us)
    }

    fn over((cell, owner): (Cell, Host), load_us: u64) -> Self {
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
            session: None,
            serves: false,
            progresses: false,
            lost: None,
            sealed: vec![Vec::new(); HOSTS as usize],
            waits: None,
            refused: None,
            fell: vec![None; HOSTS as usize],
            nominated: Vec::new(),
            sent: Vec::new(),
            synced: Vec::new(),
            beats: Vec::new(),
            named: Vec::new(),
            moves: Vec::new(),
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
        let serves = match self.moves.is_empty() {
            true => self.session.is_some(),
            false => self.serves,
        };
        if serves {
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
        let target = Target::of(&records[0]);
        if self.synced.last().is_none_or(|&(_, read)| read != target) {
            self.synced.push((now, target));
        }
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
            if let Some(report) = &out.report {
                let read = Reader::default().accept(report, reader_key).unwrap();
                self.sealed[at].clone_from(&read.entries);
            }
            for (to, bytes) in out.heartbeats {
                if (own, Some(to)) == (records[0].owner, records[0].standby) {
                    let (header, _) = beat::decode(&bytes, to, key).unwrap();
                    self.beats.push((now, header.healthy));
                }
                next[index(to)].beats.push(bytes);
                next[index(to)].senders.push(own);
            }
            for (to, bytes) in out.probes {
                next[index(to)].probes.push(bytes.to_vec());
            }
            for (to, message) in out.messages {
                if let Inbound::Nominate(witness) = message {
                    self.sent.push((now, own, witness.target));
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
        self.moved(record.owner, to);
    }

    /// The first owner's start. Its bump opens the tenure that it serves.
    fn opened(mut self) -> Self {
        let mut client = owner(self.cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let session = Session::activate(client.bump(&read).unwrap());
        self.session = Some(session.unwrap());
        self
    }

    /// The planned transfer of the first owner's tenure, over a checkpoint that the tenure names, to the standby that
    /// the record names. The checks and the write are the product's; the scene runs no drain, certify or withdrawal
    /// ahead of them.
    fn hand_off(&mut self) {
        let session = self.session.take().expect("the first owner's tenure");
        let mut client = owner(self.cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let record = *read.value();
        let to = record.standby.expect("the transfer's target");
        let checkpoint = Some(NamedCheckpoint {
            slot: 0,
            session: session.get(),
            capture: 1,
            units: 1,
        });
        let named = ShardRecord {
            checkpoint,
            ..record
        };
        let read = client.replace(&read, named).unwrap();
        admits_transfer(&mut client, read.value(), to, None).unwrap();
        let (gate, outgoing) = (StandbyGate::qualified(), Outgoing::of(&session));
        client.transfer(&gate, &read, &outgoing, to).unwrap();
        self.moved(record.owner, to);
    }

    fn moved(&mut self, from: Host, to: Host) {
        self.moves.push(Move {
            at: self.now,
            from,
            to,
        });
        self.owner = Looping {
            host: to,
            since: self.now + TURN + self.load_us,
            first_pid: next_pid(&mut self.pids, to),
        };
        (self.refused, self.waits) = (None, None);
    }

    fn tick(&mut self) -> (Survey, Vec<Outcome>) {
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
        let outcomes = self.cell.actuate(&tick.survey);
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
        (tick.survey, outcomes)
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

#[test]
fn a_successor_whose_first_load_outlasts_the_loop_s_ticks_keeps_the_shard_beside_its_named_standby()
{
    let Moved1 {
        mut walk,
        first,
        second,
        one,
        last_us,
    } = one_move(LOAD);
    while walk.now < last_us + MOVE_WINDOW_US {
        walk.tick();
    }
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
    assert_eq!(walk.moves, [one]);
    assert_eq!(walk.fell[index(second)], None);
    assert_eq!(fired_on_parts("moved-unserved", &walk.parts), 1);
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
    let (moves, fired) = planted("unmarked", || {
        let Moved1 {
            mut walk,
            second,
            one,
            last_us,
            ..
        } = one_move(LOAD);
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
    let violation = "with the takeover's mark unread the shard moves a second time inside the hour";
    let [one, two] = moves[..] else {
        panic!("{violation}: {moves:?}")
    };
    assert_eq!(two.from, one.to, "{violation}");
    assert!(two.at - one.at < MOVE_WINDOW_US, "{violation}");
    assert!(fired);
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

const HELD: u64 = 600 * S;

/// The shard's first owner serves it, hands it to `second` by a planned transfer and takes it back at a nomination of
/// its own. That takeover stops behind its write: each later start ends short of service.
///
/// Phase one: the loop has read both changes of owner, so MOVE-BOUND (`zone_loop::slot`) withholds a new standby need.
/// It withholds neither a standby that the record already names nor the fresh need of a lost owner. Ahead of each
/// reading of the hold the case reads that nothing else keeps `third` out: the warm-up is over, every report advanced
/// on this tick, the census and the host have room, and the host is listed active and reads live and healthy.
///
/// Phase two: a new loop holds no count of the moves and names `third`. The agent of the first owner lives on, and it
/// first read the record of its takeover one attempt above the nomination that it sent, so it marked that takeover
/// (`took_over` in `host::agent`). Its heartbeats therefore read healthy (HOST-HEALTH) and `third` sends no nomination,
/// to whatever volume, shard or target, up to the hour's end. With that mark unread, `third` nominates inside one tick
/// of the loop.
///
/// `second` takes no place as a standby: the fence ended its attach, and no owner serves behind the transfer, so no
/// owner's Report shows its key absent and its pair stays recorded (ENDED-NEVER-RETIRES). At equal rank the loop takes
/// the lower host number, so a new loop that read `second` as open would name it ahead of `third`.
///
/// Two readings rest on the run alone: one heartbeat a window, and one tick as enough for the last nomination.
#[test]
fn a_former_owner_s_stopped_take_back_gets_no_standby_and_one_that_a_new_loop_names_sends_no_nomination()
 {
    let mut walk = Walk::new(0).opened();
    let first = walk.owner.host;
    let second = walk.cell.shard(1).standby.expect("the zone's standby");
    let third = host(3);
    assert!(second < third && third != first);
    let shows = |survey: &Survey, of: Host, phase: Phase| {
        let report = view_of(survey, of).report.as_ref().unwrap();
        report
            .entries
            .iter()
            .any(|entry| entry.phase == Some(phase))
    };
    let serves = |survey: &Survey| (1..=HOSTS).any(|of| shows(survey, host(of), Phase::Serving));
    walk.tick();
    let (survey, _) = walk.tick();
    assert!(shows(&survey, first, Phase::Serving), "a served tenure");

    // Placement admits `first` and this host beside `second`, and the loop ranks a former owner last.
    let other = host(6);
    walk.cell.drain(other);
    walk.cell.drops = false;
    walk.hand_off();
    while walk.moves.len() < 2 {
        let handed = walk.moves[0].at;
        assert!(walk.now < handed + MOVE_WINDOW_US, "no return in an hour");
        walk.tick();
    }
    let road: Vec<(Host, Host)> = walk.moves.iter().map(|one| (one.from, one.to)).collect();
    assert_eq!(road, [(first, second), (second, first)]);
    let &(_, by, target) = walk.sent.last().unwrap();
    let read = Target {
        owner: first,
        attempts: target.attempts + 1,
        ..target
    };
    let synced = (walk.moves[1].at + TURN, read);
    assert_eq!((by, walk.synced.last()), (first, Some(&synced)));
    walk.cell.list(other, DirectoryState::Active);
    let pinned = |walk: &Walk| -> Vec<Host> {
        let held = walk.cell.volume(1);
        held.ended_pairs().map(|recorded| recorded.host).collect()
    };

    let last_us = walk.now;
    let count = MOVES_MAX;
    let moved = Some(Moved { count, last_us });
    while walk.now < last_us + HELD {
        let at = walk.now;
        let (survey, _) = walk.tick();
        let (part, candidate) = (walk.parts.last().unwrap(), view_of(&survey, third));
        let headroom = candidate.report.as_ref().unwrap().host.headroom;
        let census = matches!(part.census, Members::Known { used, limit } if used < limit);
        let host_room = room(headroom.attachments, 0) && room(headroom.recovery, 0);
        let published = |of| view_of(&survey, host(of)).advanced_us == Some(at);
        let reports = (1..=HOSTS).all(published);
        let loop_reads = (part.flags.warm_up, reports, census, host_room);
        assert_eq!(loop_reads, (false, true, true, true), "at {at}");
        let reads = (
            candidate.entry.state,
            candidate.verdict,
            candidate.unhealthy,
        );
        let admissible = (DirectoryState::Active, HostEvidence::Live, 0);
        assert_eq!(reads, admissible, "at {at}");
        let stopped = (shows(&survey, first, Phase::Starting), serves(&survey));
        assert_eq!(stopped, (true, false), "at {at}");
        let read = walk.reads.last().unwrap();
        let held = (read.row, read.moved, read.enrolls);
        assert_eq!(held, (BOUND, moved, false), "at {at}");
        let named = (read.owner, read.standby, slot_host(&walk.cell, 1));
        assert_eq!(named, (first, None, None), "at {at}");
        assert_eq!(pinned(&walk), [second], "at {at}");
    }

    walk.cell.restart();
    let mut acts = Vec::new();
    while walk.cell.shard(1).standby.is_none() {
        let inside = walk.now < last_us + MOVE_WINDOW_US;
        assert!(inside, "the new loop names nobody in the hour");
        let (_, outcomes) = walk.tick();
        let warming = walk.parts.last().unwrap().flags.warm_up;
        acts.extend(advanced(&outcomes).into_iter().map(|act| (warming, act)));
    }
    let named_us = walk.now - TICK;
    let enrollment = ["reserve", "record", "attach", "designate"];
    assert_eq!(acts, enrollment.map(|act| (false, act)));
    let named = (slot_host(&walk.cell, 1), walk.cell.shard(1).standby);
    assert_eq!(named, (Some(third), Some(third)));

    while walk.now < last_us + MOVE_WINDOW_US {
        let at = walk.now;
        let (survey, _) = walk.tick();
        let read = walk.reads.last().unwrap();
        let named = (read.row, read.owner, read.standby);
        let protected = (ShardState::Protected, None);
        assert_eq!(named, (protected, first, Some(third)), "at {at}");
        let waits = (shows(&survey, third, Phase::Standby), serves(&survey));
        assert_eq!(waits, (true, false), "at {at}");
        assert_eq!(pinned(&walk), [second], "at {at}");
    }
    let waited_us = walk.now - named_us;
    assert!(waited_us > TICK, "waited {waited_us}");
    let sends = |walk: &Walk| {
        let sent = walk.sent.iter().filter(|&&(_, by, _)| by == third);
        sent.count()
    };
    assert_eq!(sends(&walk), 0);
    let beats = walk.beats.iter().filter(|&&(at, _)| at >= named_us);
    let healthy: Vec<bool> = beats.map(|&(_, healthy)| healthy).collect();
    assert_eq!(healthy, vec![true; (waited_us / WINDOW) as usize]);

    planted("unmarked", || walk.tick());
    let mut nominated = walk.nominated.iter().map(|&(_, by, _)| by);
    assert!(nominated.any(|by| by == third), "with the mark unread");
}
