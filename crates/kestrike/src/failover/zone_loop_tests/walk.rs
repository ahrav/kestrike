//! `Walk` runs one `Agent` for each of the six hosts beside the zone loop of a `Cell`. The loop reads the reports that
//! the agents seal, as their writers give the bytes, and both read one directory listing. Its first tick still reads the
//! reports that the fixture published as it enrolled the zone's standby.
//! `Walk::published` emits one `Starting` status for `self.owner.host` when `now` equals the start time returned by
//! `started(since, now)`, unless that owner serves. A first owner that `Walk::opened` starts publishes a `Serving`
//! status each second until the first move, its start included, and no `Starting` one. Each host whose pair the volume
//! record enrolls for a live attach publishes its wait each second. `Walk::hand_off` is the first owner's planned
//! transfer, which counts as a move of the walk.
//! `Walk::attempt` requires the standby to nominate `record.active` with a matching witness shard and target while
//! `self.now < witness.until_us`. The owner's mark in the volume record gates `take_over` for that nomination.

use core::num::NonZeroU64;

use crate::failover::arbiter::{ArbiterBounds, Clock};
use crate::failover::detect::beat::{self, BeatError, BeatKey};
use crate::failover::detect::host::{Revalidated, WatchBounds, WatchRefusal};
use crate::failover::detect::{DetectBounds, Failure, Liveness};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    CoveragePage, ERA, Host, NamedCheckpoint, RecordedPair, ShardRecord, VolumeId,
};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::report::{
    BuildIdentity, Health, HostReport, Members, Phase, Reader, RecordedRole, ReportKey,
    VolumeEntry, Writer,
};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::sim::host;
use crate::failover::standbys::room;
use crate::failover::zone_loop::actuate::{Outcome, Verdict};
use crate::failover::zone_loop::directory::{Directory, DirectoryState, HostProjection};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::slot::{MOVE_WINDOW_US, MOVES_MAX, UNCOUNTED};
use crate::failover::zone_loop::status::{Blocker, Moved, ShardState};
use crate::host::HostGate;
use crate::host::agent::tests::{boot_of, fired, planted, slices};
use crate::host::agent::{Agent, HostSample, Inputs, Keys, RESTART_GRACE_US, Synced};
use crate::host::lane::admits_transfer;
use crate::host::link::tests::run;
use crate::host::link::{Inbound, Status};
use crate::host::time_namespace::Source;
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};
use crate::storage::store::{Key, Outgoing};
use crate::storage::{Readiness, Session};

use super::actuate::{Cell, advanced, shard, take_over};
use super::directory::{host_key, host_keys, instance};
use super::moves::{BOUND, Row, enrolls, row, zone};
use super::observe::{BUILD, S, owner};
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

/// A heartbeat of one sender by the nonce of its boot and its sequence.
type Beat = ([u8; 16], u64);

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
    /// Each agent's latest sealed report, as its writer gave the bytes.
    sealed: Vec<Option<Vec<u8>>>,
    /// Each report with a served tenure that an agent seals, whether or not the loop reads it: the turn and the host.
    served: Vec<(u64, Host)>,
    /// The process of each host that waits on the shard.
    waits: Vec<Option<u32>>,
    refused: Option<(Host, u64)>,
    fell: Vec<Option<u64>>,
    /// Each nomination that [`Walk::attempt`] takes: the time, the nominating host, and whether that turn's mail of
    /// its agent held a heartbeat of the owner, the turn refused none but heartbeats of hosts that the agent does not
    /// track, and its detector then read the owner's host as declared unhealthy. The walk does not read which
    /// heartbeat the detector admitted.
    nominated: Vec<(u64, Host, bool)>,
    /// Each nomination that an agent sends, whatever it names: the time, the agent's host and the target it names.
    sent: Vec<(u64, Host, Target)>,
    /// Each target that an agent's sync takes in place of its last: the turn, the agent's host and the target. A sync
    /// counts as taken where the turn refused none and the agent's detector then tracks the hosts that the record
    /// names beside its own, and no other.
    synced: Vec<(u64, Host, Target)>,
    /// Each heartbeat of the owner to the standby its record names: the time it left, which it is, and its health bit.
    beats: Vec<(u64, Beat, bool)>,
    /// Each heartbeat of that standby to the owner: the time it left, and the owner's heartbeat that it acknowledges.
    acks: Vec<(u64, Beat)>,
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

/// The agents' directory: the listing that the loop reads, under the hosts' heartbeat and probe keys.
fn projected(cell: &Cell) -> Directory<HostProjection> {
    let listing = cell.fixture.listing.clone().unwrap();
    let keys = host_keys(&listing);
    Directory::new(listing, keys).unwrap()
}

impl Walk {
    fn new(load_us: u64) -> Self {
        let (cell, owner) = zone(1);
        let hosts: Vec<Host> = (1..=HOSTS).map(host).collect();
        let agent = |own: &Host| {
            let identity = (*own, boot_of(*own), 500);
            let number = own.get();
            let period = NonZeroU64::new(3 * S).unwrap();
            let build = BuildIdentity {
                era: ERA,
                digest: Some(BUILD),
            };
            let writer = Writer::new(*own, &host_key(number), period).unwrap();
            let writer = (writer, build, Some(instance(number)));
            let gate = HostGate::qualified();
            let gate = (&gate, &Source::INITIAL);
            let keys = Keys::of(&host_key(number));
            Agent::new(gate, identity, bounds(), keys, writer).unwrap()
        };
        let now = cell.now_us;
        let mut pids = vec![0; HOSTS as usize];
        let first_pid = next_pid(&mut pids, owner);
        Self {
            agents: hosts.iter().map(agent).collect(),
            mail: vec![Mail::default(); HOSTS as usize],
            directory: projected(&cell),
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
            sealed: vec![None; HOSTS as usize],
            served: Vec::new(),
            waits: vec![None; HOSTS as usize],
            refused: None,
            fell: vec![None; HOSTS as usize],
            nominated: Vec::new(),
            sent: Vec::new(),
            synced: Vec::new(),
            beats: Vec::new(),
            acks: Vec::new(),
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
        for (at, waiting) in self.waits.iter_mut().enumerate() {
            let own = host(at as u64 + 1);
            let Some(wait) = self.cell.fixture.waits(own.get()).pop() else {
                *waiting = None;
                continue;
            };
            let pid = *waiting.get_or_insert_with(|| next_pid(&mut self.pids, own));
            if !now.is_multiple_of(S) {
                continue;
            }
            let refused = (self.refused)
                .filter(|&(by, at)| by == own && record.standby == Some(by) && now - at <= TICK);
            let entry = refused.map_or(wait, |(_, at)| nominating(&record, Some(now - at)));
            statuses[at].push(Status {
                target: Some(Target::of(&record)),
                sampled_us: Some(now),
                entry: Some(entry),
                ..idle(pid, Phase::Standby)
            });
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
        let beat_key = |host: Host| Some(BeatKey::derive(&host_key(host.get())));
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
                host: HostSample {
                    headroom: self.cell.fixture.headroom,
                    ..HostSample::UNAVAILABLE
                },
                unread: &[],
                attempts: &[],
            };
            let out = agent.turn(now, inputs);
            // An agent refuses the heartbeat of a host that it does not track. A turn that refuses nothing else took its
            // sync and each heartbeat of a tracked host.
            let untracked = WatchRefusal::Beat(BeatError::Sender);
            let took = out.refused.iter().all(|refusal| *refusal == untracked);
            // A sync that the agent applied leaves its detector tracking each other host that the record names.
            let named =
                |of: Host| of != own && (records[0].owner == of || records[0].standby == Some(of));
            let mut others = (1..=HOSTS).map(host);
            let applied = others.all(|of| agent.watch().liveness(of).is_some() == named(of));
            let last = self.synced.iter().rfind(|&&(_, by, _)| by == own);
            if took && applied && last.is_none_or(|&(.., read)| read != target) {
                self.synced.push((now, own, target));
            }
            let declared = matches!(
                agent.watch().liveness(records[0].owner),
                Some(Liveness::Dead(suspicion)) if suspicion.failure == Failure::Declared
            );
            let heard = heard && took && declared;
            if let Some(report) = out.report {
                let key = |host: Host| Some(ReportKey::derive(&host_key(host.get())));
                if serves(&Reader::default().accept(&report, key).unwrap()) {
                    self.served.push((now, own));
                }
                self.sealed[at] = Some(report);
            }
            for (to, bytes) in out.heartbeats {
                if (own, Some(to)) == (records[0].owner, records[0].standby) {
                    let (header, _) = beat::decode(&bytes, to, beat_key).unwrap();
                    let beat = (header.boot, header.sequence);
                    self.beats.push((now, beat, header.healthy));
                }
                if (to, Some(own)) == (records[0].owner, records[0].standby) {
                    let (header, _) = beat::decode(&bytes, to, beat_key).unwrap();
                    self.acks.push((now, (header.ack_boot, header.ack)));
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

    /// The first owner's start. Its bump opens the tenure that it serves, and page 0 takes that tenure's fence. The
    /// walk runs no start-up of it: [`Walk::published`] gives its `Serving` statuses.
    fn opened(mut self) -> Self {
        let mut client = owner(self.cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let session = Session::activate(client.bump(&read).unwrap()).unwrap();
        let page = client.read::<CoveragePage>(Key::Page(shard(1), 0)).unwrap();
        let fenced = CoveragePage {
            fence: session.get(),
            ..page.value().clone()
        };
        client.replace(&page, fenced).unwrap();
        self.session = Some(session);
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
        self.refused = None;
    }

    fn tick(&mut self) -> (Survey, Vec<Outcome>) {
        let (at, now) = (self.cell.now_us, self.now);
        assert_eq!(at, now, "the loop's clock and the agents' clock");
        let record = self.cell.shard(1);
        for (own, report) in (1..=HOSTS).map(host).zip(&self.sealed) {
            let report = report.clone().filter(|_| self.lost != Some(own));
            (self.cell.fixture.world.reports).extend(report.map(|report| (own, report)));
        }
        let listing = self.cell.fixture.listing.as_ref().unwrap();
        if listing.version != self.directory.version() {
            self.directory = projected(&self.cell);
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

/// The agent of `moved.from`, which starts from `start` on and never serves, turns its host unhealthy at the eleventh
/// start. `moved.to` nominates 3 to 10 windows behind that, in a turn whose mail held a heartbeat of the owner and
/// behind which its own detector reads the declared fall, and then takes over.
fn declared(walk: &Walk, start: u64, moved: Move) {
    let fall = start_at(start, 11);
    assert_eq!(fall, start + 68 * S);
    assert_eq!(fall - start_at(start, 10), 8 * S + TURN);
    assert!(start_at(start, 10) - start <= RESTART_GRACE_US);
    assert_eq!(walk.fell[index(moved.from)], Some(fall));
    let (nominated, by, heard) = walk.nominated[0];
    assert_eq!(by, moved.to);
    assert!(
        heard,
        "the first nomination follows a heartbeat of the owner in the turn's mail and the owner's declared fall"
    );
    let windows = fall + 3 * WINDOW..=fall + 10 * WINDOW;
    assert!(windows.contains(&nominated), "nominated at {nominated}");
    assert!(moved.at > nominated);
}

fn one_move_of(mut walk: Walk) -> Moved1 {
    let (start, first) = (walk.now, walk.owner.host);
    let second = walk.cell.shard(1).standby.expect("the zone's standby");
    while walk.moves.is_empty() {
        assert!(walk.now < start + MOVE_WINDOW_US, "no move in an hour");
        walk.tick();
    }
    let one = walk.moves[0];
    declared(&walk, start, one);
    assert_eq!((one.from, one.to), (first, second));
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
        (walk.moves, fired())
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

/// The hour of MOVE-BOUND as its decision states it.
const HOUR: u64 = 3_600 * S;

/// The least part of the hour that is left once the new loop has named its standby: 59 minutes.
const NAMED: u64 = 3_540 * S;

/// What a report's entry of the shard's active volume says of its process: phase, role, tenure and serving state.
type Shown = (
    Option<Phase>,
    Option<RecordedRole>,
    Option<(ShardGeneration, ActivatedEpoch)>,
    Option<State>,
);

/// The entry that an agent seals for a start that has reached no tenure (`short_of_service` of `zone_loop::plan`).
const SHORT: Option<Shown> = Some((Some(Phase::Starting), None, None, None));
const WAITS: Option<Shown> = Some((
    Some(Phase::Standby),
    Some(RecordedRole::Standby),
    None,
    None,
));

/// The entry of the shard's active volume in the report of `of` that `survey` read.
fn stated<'s>(walk: &Walk, survey: &'s Survey, of: Host) -> Option<&'s VolumeEntry> {
    let record = walk.cell.shard(1);
    let report = view_of(survey, of).report.as_ref()?;
    let own = |entry: &&VolumeEntry| (entry.shard, entry.volume) == (record.shard, record.active);
    report.entries.iter().find(own)
}

fn shown(walk: &Walk, survey: &Survey, of: Host) -> Option<Shown> {
    let entry = stated(walk, survey, of)?;
    Some((entry.phase, entry.role, entry.tenure, entry.serving))
}

/// Whether `report` holds an entry of a served tenure.
fn serves(report: &HostReport) -> bool {
    let mut entries = report.entries.iter();
    entries
        .any(|entry| entry.phase == Some(Phase::Serving) || entry.serving == Some(State::Serving))
}

fn anybody_serves(survey: &Survey) -> bool {
    let mut reports = (1..=HOSTS).filter_map(|of| view_of(survey, host(of)).report.as_ref());
    reports.any(|report| serves(report))
}

struct TakenBack {
    walk: Walk,
    first: Host,
    third: Host,
    /// The pair of the second owner as the volume record held it beside the first.
    pair: RecordedPair,
    /// The loop's first tick behind the takeover of `first`.
    last_us: u64,
}

/// The shard's first owner serves it, hands it to `second` by a planned transfer and takes it back at a nomination of
/// its own. That takeover stops behind its write: each later start ends short of service and writes no record, as each
/// start of `second` does. The agent of `first` lives through all of it. It first reads its host as owner again exactly
/// one attempt above the nomination that it sent, which is the condition of the takeover's mark (`took_over` in
/// `host::agent`). Behind a later start's bump that first read would stand two attempts above it, with no mark.
///
/// `second` takes no place as a standby from then on: the fence ended its attach, and no owner serves behind the
/// transfer, so no owner's Report shows its key absent and its ended pair stays recorded (ENDED-NEVER-RETIRES). The
/// fixture's drop of ended pairs reads that the owner's instance runs and not that it serves, so the walk turns it off:
/// that the pair stays is a premise of the walk and no result of it.
/// Placement beside `first` admits `second` and `third` alone.
fn taken_back() -> TakenBack {
    let mut walk = Walk::new(0).opened();
    let first = walk.owner.host;
    walk.tick();
    let (survey, _) = walk.tick();
    let record = walk.cell.shard(1);
    let session = walk.session.as_ref().expect("the first owner's tenure");
    let tenure = (session.generation(), session.epoch());
    let serving = (
        Some(Phase::Serving),
        Some(RecordedRole::Owner),
        Some(tenure),
        Some(State::Serving),
    );
    assert_eq!(shown(&walk, &survey, first), Some(serving));
    let second = record.standby.expect("the zone's standby");
    let third = host(3);
    assert!(third != first && third != second);

    // Placement beside `second` admits `first` and this host, and of two hosts that tie on its earlier ranks the loop
    // puts a former owner last.
    let other = host(6);
    walk.cell.drain(other);
    walk.cell.drops = false;
    let held = walk.cell.volume(1);
    let recorded = held.pairs.iter().find(|recorded| recorded.host == second);
    let pair = *recorded.expect("the standby's enrolled pair");
    walk.hand_off();
    while walk.moves.len() < 2 {
        let handed = walk.moves[0].at;
        assert!(walk.now < handed + HOUR, "no return in an hour");
        walk.tick();
    }
    let [handed, back] = walk.moves[..] else {
        panic!("{:?}", walk.moves)
    };
    assert_eq!((handed.from, handed.to), (first, second));
    assert_eq!((back.from, back.to), (second, first));
    declared(&walk, handed.at + TURN, back);
    let (&(sent, by, target), &(taken, taker, _)) =
        (walk.sent.last().unwrap(), walk.nominated.last().unwrap());
    assert_eq!([(sent, by), (taken, taker)], [(back.at, first); 2]);
    let read = Target {
        owner: first,
        attempts: target.attempts + 1,
        ..target
    };
    let synced = walk.synced.iter().rfind(|&&(_, own, _)| own == first);
    assert_eq!(synced, Some(&(back.at + TURN, first, read)));
    walk.cell.list(other, DirectoryState::Active);
    let last_us = walk.now;
    TakenBack {
        walk,
        first,
        third,
        pair,
        last_us,
    }
}

/// The recorded pairs that pin an ended attach.
fn pinned(walk: &Walk) -> Vec<RecordedPair> {
    walk.cell.volume(1).ended_pairs().copied().collect()
}

/// A new loop beside the agents of [`taken_back`], read to the end of the hour behind the return.
struct NewLoop {
    back: TakenBack,
    /// The tick that designates `third`.
    named_us: u64,
    /// Whether the plant `unmarked`, which arms the last tick of an `unread` walk alone, read the takeover's mark of
    /// `first` as absent there.
    fired: bool,
}

/// The loop alone starts again at the return. It holds no count of the moves, so it names `third` behind its warm-up.
/// With `unread`, the agents of the last tick read no takeover mark.
fn new_loop(unread: bool) -> NewLoop {
    let mut back = taken_back();
    let end = back.last_us + HOUR;
    let (first, third, pair) = (back.first, back.third, back.pair);
    let walk = &mut back.walk;
    walk.cell.restart();
    let mut acts = Vec::new();
    while walk.cell.shard(1).standby.is_none() {
        assert!(walk.now < end, "the new loop names nobody in the hour");
        let (survey, outcomes) = walk.tick();
        let warming = walk.parts.last().unwrap().flags.warm_up;
        let early = warming && enrolls(&survey);
        assert!(!early, "an enrollment planned under the warm-up");
        acts.push((warming, advanced(&outcomes)));
    }
    let named_us = walk.now - TICK;
    let warm = acts.iter().take_while(|(warming, _)| *warming).count();
    let (held, enrolling) = acts.split_at(warm);
    assert!(
        warm > 0 && held.iter().all(|(_, acts)| acts.is_empty()),
        "{acts:?}"
    );
    let enrolling: Vec<(bool, &str)> = (enrolling.iter())
        .flat_map(|(warming, acts)| acts.iter().map(|&act| (*warming, act)))
        .collect();
    let enrollment = ["reserve", "record", "attach", "designate"];
    assert_eq!(enrolling, enrollment.map(|act| (false, act)));
    let named = (slot_host(&walk.cell, 1), walk.cell.shard(1).standby);
    assert_eq!(named, (Some(third), Some(third)));
    assert!(end - named_us >= NAMED, "named at {named_us}");

    // The survey of the designating tick was read ahead of that write, so the next one is the first that can read it. The
    // checks run on every survey from there to the last, which stands one tick ahead of the hour's end.
    let mut latched = false;
    while walk.now < end {
        let at = walk.now;
        let survey;
        (survey, latched) = match unread && at == end - TICK {
            true => planted("unmarked", || (walk.tick().0, fired())),
            false => (walk.tick().0, false),
        };
        let read = walk.reads.last().unwrap();
        let named = (read.row, read.owner, read.standby);
        let protected = (ShardState::Protected, None);
        assert_eq!(named, (protected, first, Some(third)), "at {at}");
        let shows = (shown(walk, &survey, third), anybody_serves(&survey));
        assert_eq!(shows, (WAITS, false), "at {at}");
        // The loop dates a wait by an entry that the record names and that does not read its device detached
        // (WAITS-SEEN). A readiness that the entry leaves unobserved passes, and the wait that the product builds from
        // the records leaves it so.
        let wait = stated(walk, &survey, third).unwrap();
        let dated = (wait.named, wait.readiness == Some(Readiness::Detached));
        assert_eq!(dated, (Some(true), false), "at {at}");
        assert_eq!(pinned(walk), [pair], "at {at}");
    }
    let taken = walk.moves[1].at;
    let later: Vec<_> = (walk.served.iter())
        .filter(|&&(at, _)| at > taken)
        .collect();
    assert!(later.is_empty(), "taken over at {taken}: {later:?}");
    NewLoop {
        back,
        named_us,
        fired: latched,
    }
}

/// The former owner of [`taken_back`] gets no standby for the hour behind its return, and a standby that a new loop
/// names beside it sends no nomination in that hour. The second half rests on the takeover's mark in the agent of
/// `first`: that agent still runs, and [`taken_back`] asserts that it first read its host as owner exactly one attempt
/// above its nomination.
///
/// The loop that read both changes of owner withholds a new standby need (MOVE-BOUND in `zone_loop::slot`). It withholds
/// neither a standby that the record already names nor the fresh need of a lost owner. Ahead of each reading of the
/// hold the case reads that `third` is admissible: the warm-up is over, every agent's report advanced on this tick,
/// every host reads live, the census and the host have room, and the host is listed active and states itself healthy.
/// The same loop with no change counted reserves `third` on the first tick of that hour, and the census then holds its
/// slot.
///
/// A new loop holds no count and names `third`. The heartbeats of `first` read healthy under that mark (HOST-HEALTH in
/// `host::agent`), `third` takes each of them in, and it sends no nomination, to whatever volume, shard or target. The
/// same walk with the mark unread in its last tick reads the same up to that tick in what the case compares: the moves,
/// the tick that names `third`, each nomination sent by its time, its sender and its target, and each heartbeat of
/// `first` to the standby that its record then names, by its time, boot, sequence and health bit. In that tick `third`
/// nominates.
///
/// Two readings rest on the run alone: the 59 minutes, and one tick as enough for that nomination. One heartbeat a
/// window is the agent's own cadence (`host::agent`), and the case reads that it holds between these two hosts.
#[test]
fn a_former_owner_s_stopped_take_back_gets_no_standby_and_one_that_a_new_loop_names_sends_no_nomination()
 {
    let TakenBack {
        mut walk,
        first,
        third,
        pair,
        last_us,
    } = taken_back();
    let moves = walk.moves.clone();
    let moved = Some(Moved { count: 2, last_us });
    while walk.now < last_us + HOUR {
        let at = walk.now;
        let (survey, _) = walk.tick();
        let (part, candidate) = (walk.parts.last().unwrap(), view_of(&survey, third));
        let stated = &candidate.report.as_ref().unwrap().host;
        let headroom = stated.headroom;
        let census = matches!(part.census, Members::Known { used, limit } if used < limit);
        let host_room = room(headroom.attachments, 0) && room(headroom.recovery, 0);
        let mut views = (1..=HOSTS).map(|of| view_of(&survey, host(of)));
        let reports =
            views.all(|view| (view.advanced_us, view.verdict) == (Some(at), HostEvidence::Live));
        let loop_reads = (part.flags.warm_up, reports, census, host_room);
        assert_eq!(loop_reads, (false, true, true, true), "at {at}");
        let reads = (candidate.entry.state, stated.health, candidate.unhealthy);
        let admissible = (DirectoryState::Active, Some(Health::Healthy), 0);
        assert_eq!(reads, admissible, "at {at}");
        let stopped = (shown(&walk, &survey, first), anybody_serves(&survey));
        assert_eq!(stopped, (SHORT, false), "at {at}");
        let read = walk.reads.last().unwrap();
        let held = (read.row, read.moved, read.enrolls);
        assert_eq!(held, (BOUND, moved, false), "at {at}");
        let named = (read.owner, read.standby, slot_host(&walk.cell, 1));
        assert_eq!(named, (first, None, None), "at {at}");
        assert_eq!(pinned(&walk), [pair], "at {at}");
    }
    assert_eq!(walk.moves, moves);
    // No agent seals a report with a served tenure on a turn behind the takeover's write.
    let taken = moves[1].at;
    let later: Vec<_> = (walk.served.iter())
        .filter(|&&(at, _)| at > taken)
        .collect();
    assert!(later.is_empty(), "taken over at {taken}: {later:?}");

    /// Sets the loop's count of moves back on this thread, where the control fails as well.
    struct Counting;
    impl Drop for Counting {
        fn drop(&mut self) {
            UNCOUNTED.set(false);
        }
    }
    let counting = Counting;
    UNCOUNTED.set(true);
    let mut uncounted = taken_back();
    let (survey, outcomes) = uncounted.walk.tick();
    drop(counting);
    let slot = slot_host(&uncounted.walk.cell, 1);
    let uncounted = (uncounted.walk.moves, uncounted.last_us);
    assert_eq!(uncounted, (moves.clone(), last_us));
    let ((state, _), _) = row(&survey);
    let starts = matches!(state, ShardState::Enrolling { host, .. } if host == third);
    let reserved = |outcome: &Outcome| {
        let reserve = matches!(outcome.step, Step::Reserve { host, .. } if host == third);
        reserve && outcome.verdict == Verdict::Advance
    };
    assert!(
        starts && outcomes.iter().any(reserved),
        "{state:?}: {outcomes:?}"
    );
    assert_eq!(slot, Some(third));

    let [mut marked, unread] = [false, true].map(new_loop);
    let end = last_us + HOUR;
    let cut = end - TICK;
    let history = |new: &NewLoop| {
        let walk = &new.back.walk;
        let ahead = walk.beats.iter().filter(|&&(at, ..)| at < cut);
        let beats: Vec<(u64, Beat, bool)> = ahead.copied().collect();
        let ahead = walk.sent.iter().filter(|&&(at, ..)| at < cut);
        let sent: Vec<(u64, Host, Target)> = ahead.copied().collect();
        (walk.now, walk.moves.clone(), new.named_us, sent, beats)
    };
    assert_eq!(history(&marked), history(&unread));
    assert_eq!(marked.back.walk.moves, moves);
    let sends = |new: &NewLoop| {
        let sent = new.back.walk.sent.iter();
        sent.filter(|&&(_, by, _)| by == third).count()
    };
    assert_eq!(sends(&marked), 0);
    // The reply to the hour's last heartbeat leaves one window later.
    for _ in 0..WINDOW / TURN {
        marked.back.walk.turn();
    }
    let beats: Vec<(u64, Beat, bool)> = (marked.back.walk.beats.iter())
        .filter(|&&(at, ..)| (marked.named_us..end).contains(&at))
        .map(|&(at, beat, healthy)| (at / WINDOW, beat, healthy))
        .collect();
    let windows = marked.named_us / WINDOW..end / WINDOW;
    let each = windows.map(|window| (window, true));
    let healthy = beats.iter().map(|&(window, _, healthy)| (window, healthy));
    assert_eq!(Vec::from_iter(healthy), Vec::from_iter(each));
    // One boot sends every heartbeat of the interval and its sequences rise, so each pair names one send.
    let sends: Vec<Beat> = beats.iter().map(|&(_, beat, _)| beat).collect();
    let rises = |pair: &[Beat]| pair[0].0 == pair[1].0 && pair[0].1 < pair[1].1;
    assert_eq!(sends.windows(2).find(|pair| !rises(pair)), None);
    let acks: Vec<(u64, Beat)> = (marked.back.walk.acks.iter())
        .filter(|&&(at, _)| (marked.named_us + WINDOW..end + WINDOW).contains(&at))
        .map(|&(at, beat)| (at / WINDOW, beat))
        .collect();
    let replies = beats.iter().map(|&(window, beat, _)| (window + 1, beat));
    assert_eq!(acks, Vec::from_iter(replies));

    // `Walk::attempt` takes a nomination that names the stored record's shard, volume and target and is in time.
    let nominated = unread.back.walk.nominated.iter();
    let by_third = nominated
        .filter(|&&(at, by, _)| by == third && (cut..end).contains(&at))
        .count();
    assert!(unread.fired && by_third > 0, "with the mark unread");
}
