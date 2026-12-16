//! A `Live` Report-basis tenure of generation `g` serves a client's GETs through the production duties, linked to
//! the production agent of its host, while the shard record flips to generation `g + 1` on another volume of the
//! same host. [`paired`] reads, at every owner turn, the heartbeat the agent sealed for its peers, the messages the
//! agent addressed to the displaced process and the GETs the client completed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{Events, Listing, view_duties};
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::detect::DetectBounds;
use crate::failover::detect::beat;
use crate::failover::detect::host::WatchBounds;
use crate::failover::detect::tests::key;
use crate::failover::records::{
    AttachmentEvent, CreationSource, ERA, EventKind, Host, Lineage, ShardRecord, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::failover::report::{Phase, Reader, RecoveryStatus};
use crate::failover::restart::tests::{host, shard_now, volume_id};
use crate::failover::serving::{Cause, State};
use crate::failover::sim::host as host_of;
use crate::failover::takeover::tests::{c_host, holder_of};
use crate::host::agent::tests::{boot_of, keys, reader_key, reporting};
use crate::host::agent::{Agent, Inputs, Outputs, Synced};
use crate::host::duties::{Linked, Open};
use crate::host::link::tests::run;
use crate::host::link::{Inbound, Link, Status};
use crate::host::recover::{Role, role};
use crate::host::serve::loop_tests::{ROUND_US, Rounds, staged};
use crate::host::{Exit, HostGate};
use crate::net::ownership::{
    ActivatedEpoch, Shard, ShardGeneration, Validity, VolumeState as Wire,
};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::layout;

/// The detector window and the status period of both agents, ten rounds.
const H: u64 = 1_000;

fn spare() -> VolumeId {
    VolumeId::new("vol-a1").unwrap()
}

/// `Reads` controls the outcome of the displaced tenure's record views after the flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    Answered,
    Unavailable,
}

/// Host C's agent turns over zero statuses under `Silent`. Under `Reading` it turns over the status of one process
/// that serves another shard and whose record reads answer at every status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Peers {
    Silent,
    Reading,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Case {
    /// Owner turns between the third view and the flip.
    pub(super) phase: u64,
    pub(super) reads: Reads,
    pub(super) peers: Peers,
    /// Owner turns from the flip to the first sync of the owner's agent that reads the flipped record. Under `None`
    /// every sync of that agent precedes the flip.
    pub(super) sync_lag: Option<u64>,
    /// When set, the agent takes, once per status period from the flip on, the status of a process of this host
    /// that serves the new generation on the spare volume and whose record reads answer.
    pub(super) successor: bool,
    /// When set, every sync also lists the record of a second shard that host C owns with host 21 as its standby.
    pub(super) second_shard: bool,
    /// When set, the owner's agent sends displacements.
    pub(super) displacing: bool,
    /// Every `jump.0` rounds after the flip the clock gains `jump.1` microseconds.
    pub(super) jump: (u64, u64),
    pub(super) horizon: u64,
}

/// Each time field counts serving-clock microseconds from the flip's commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) hits: u64,
    pub(super) last_hit: Option<u64>,
    pub(super) misses: u64,
    pub(super) first_miss: Option<u64>,
    pub(super) others: u64,
    pub(super) withheld: Option<u64>,
    pub(super) ended: Option<(u64, Exit)>,
    pub(super) cause: Option<Cause>,
    /// Time when the owner's agent first seals a heartbeat that marks the displaced tenure's volume retired.
    pub(super) beat_retired: Option<u64>,
    /// Count of owner turns at which the latest sealed heartbeat marks the displaced tenure's volume retired while
    /// that tenure's ownership claim asserts SERVING and LIVE.
    pub(super) contradicted: u64,
    /// Count of hits whose GET the client sent at or after `beat_retired`.
    pub(super) hits_behind_beat: u64,
    /// Counts of the messages the agent addressed to the displaced process after the flip, in the order peer read
    /// time, nomination, request, displacement.
    pub(super) messages: [u64; 4],
    /// Largest count of entries of the stage's shard in one heartbeat of the owner's agent.
    pub(super) entries: usize,
    /// Set when a heartbeat marks the new generation's volume retired.
    pub(super) successor_retired: bool,
    /// Set when the agent addresses a displacement to the process of the new generation.
    pub(super) successor_displaced: bool,
    /// The role the records give the displaced volume's next incarnation at the row's end.
    pub(super) next: Option<Role>,
    /// Count of host reports the agent sealed after the flip, and the count of those that hold an entry of the
    /// displaced volume that reads serving at the displaced tenure's generation.
    pub(super) reports: (u64, u64),
    pub(super) refusals: usize,
}

fn watch_bounds() -> WatchBounds {
    WatchBounds {
        detect: DetectBounds {
            h: H,
            d: 3,
            tau: 0,
            jitter: 500,
            peer_grace: 2_000,
            exit_windows: 2,
            dwell: 3_000,
            hosts: 12,
        },
        arbiter: ArbiterBounds {
            h: H,
            holder_grace: 500,
            k: 2,
            rounds: 3,
            clock_age: 1_000_000,
            dwell: 2_000,
            hosts: 8,
        },
        shards: 16,
        per_tick: 4,
        self_suspect: 3,
    }
}

fn placement() -> Vec<(Host, Partition)> {
    vec![
        (host(), Partition(1)),
        (c_host(), Partition(9)),
        (host_of(21), Partition(2)),
        (host_of(22), Partition(3)),
    ]
}

fn agent_of(own: Host) -> Agent {
    let peers: Vec<_> = [host(), c_host(), host_of(21), host_of(22)]
        .into_iter()
        .filter(|peer| *peer != own)
        .collect();
    Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own, &peers),
        reporting(own, 3 * H),
    )
    .unwrap()
}

/// Commits the flip as the shard simulation's fixture commits it: a provisioned spare on the owner's host, the
/// flip of the shard record, and the displaced volume's record at `Retired`.
fn flip(store: &Shared) {
    let mut reconciler = store_client(store);
    let record = VolumeRecord {
        volume: spare(),
        state: VolumeState::Fresh,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![AttachmentEvent {
            seq: 0,
            kind: EventKind::Attach,
            host: host(),
            era: ERA,
            instance: None,
        }],
        shard: None,
    };
    reconciler.create(Key::Volume(spare()), record).unwrap();
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let spared = ShardRecord {
        spare: Some((spare(), host())),
        ..*read.value()
    };
    let read = reconciler.replace(&read, spared).unwrap();
    reconciler.flip(&read).unwrap();
    let old = reconciler
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..old.value().clone()
    };
    reconciler.replace(&old, retired).unwrap();
}

type Pending = Option<(RequestId, u64, Vec<u8>)>;

/// A GET sent at or after `point` counts in `row`; an earlier complete GET supplies the `expected` bytes.
fn pump(
    rounds: &Rounds<'_>,
    now: u64,
    (point, beat): (Option<u64>, Option<u64>),
    (pending, expected): (&RefCell<Pending>, &RefCell<Option<Vec<u8>>>),
    row: &RefCell<Row>,
) {
    let mut held = pending.borrow_mut();
    let done = held.as_mut().and_then(|(id, sent, bytes)| {
        rounds
            .fetched(*id, bytes)
            .map(|outcome| (*sent, outcome, core::mem::take(bytes)))
    });
    let Some((sent, outcome, bytes)) = done else {
        return;
    };
    *held = None;
    let mut expected = expected.borrow_mut();
    let exact = expected.as_ref().is_some_and(|known| *known == bytes);
    let mut row = row.borrow_mut();
    match (point.filter(|at| sent >= *at), outcome) {
        (None, Fetched::Complete) => {
            expected.get_or_insert(bytes);
        }
        (Some(at), Fetched::Complete) if exact => {
            row.hits += 1;
            row.last_hit = Some(now - at);
            row.hits_behind_beat += u64::from(beat.is_some_and(|beat| sent >= beat));
        }
        (Some(at), Fetched::Missing) => {
            row.misses += 1;
            row.first_miss.get_or_insert(now - at);
        }
        (Some(_), _) => row.others += 1,
        (None, _) => {}
    }
}

fn send(rounds: &Rounds<'_>, now: u64, pending: &RefCell<Pending>, stopping: bool) {
    let active = rounds.client.borrow().state() == SessionState::Active;
    let mut held = pending.borrow_mut();
    if held.is_none()
        && active
        && !stopping
        && let Ok(id) = rounds.try_get(1)
    {
        *held = Some((id, now, Vec::new()));
    }
}

fn beats_to(out: &Outputs, to: Host) -> Vec<Vec<u8>> {
    (out.heartbeats.iter())
        .filter(|(peer, _)| *peer == to)
        .map(|(_, bytes)| bytes.clone())
        .collect()
}

/// One turn of `agent` at `now`. A nonempty `records` is the turn's sync.
fn turn_of(
    agent: &mut Agent,
    now: u64,
    (statuses, beats, records): (&[Status], &[Vec<u8>], &[ShardRecord]),
) -> Outputs {
    let beats: Vec<&[u8]> = beats.iter().map(Vec::as_slice).collect();
    let placement = placement();
    agent.turn(
        now,
        Inputs {
            statuses,
            heartbeats: &beats,
            sync: (!records.is_empty()).then_some(Synced {
                records,
                placement: &placement,
            }),
            clock: Clock::Trusted { sampled_at: now },
            ..Inputs::NONE
        },
    )
}

/// A serving status of `volume` under `tenure` whose Report and record read are `age` old.
fn serving(shard: Shard, volume: VolumeId, pid: u32, tenure: (u64, u32), age: u64) -> Status {
    Status {
        tenure: Some((
            ShardGeneration::new(tenure.0).unwrap(),
            ActivatedEpoch::new(tenure.1).unwrap(),
        )),
        report_age_us: Some(age),
        read_age_us: Some(age),
        ..Status::idle(shard, volume, run(pid), Phase::Serving)
    }
}

pub(super) fn paired(case: Case) -> Row {
    let row = RefCell::new(Row::default());
    let earlier = crate::host::agent::tests::displace(case.displacing);
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (duties, logged) = view_duties(&stage, Some(listing));
        let link: &'static Link = Box::leak(Box::default());
        let mut duties = duties.linked(Linked {
            link,
            run: run(1),
            status_us: H,
            recovery: Some(RecoveryStatus::NO_ATTEMPT),
        });
        let store = stage.store.clone();
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let (mut a, mut c) = (agent_of(host()), agent_of(c_host()));
        let before = shard_now(&store);
        let generation = before.generation.get();
        let other = Shard::new(shard().get() + 1).unwrap();
        let elsewhere = VolumeId::new("vol-c2").unwrap();
        let second = ShardRecord {
            shard: other,
            active: elsewhere,
            owner: c_host(),
            standby: Some(host_of(21)),
            ..before
        };
        let listed = |record: ShardRecord| match case.second_shard {
            true => vec![record, second],
            false => vec![record],
        };
        for agent in [&mut a, &mut c] {
            let out = turn_of(agent, 0, (&[], &[], &listed(before)));
            assert!(out.refused.is_empty(), "{:?}", out.refused);
        }
        let mut to_a: Vec<Vec<u8>> = Vec::new();
        let (flipped, beat) = (Cell::new(None::<u64>), Cell::new(None::<u64>));
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut base, mut due, mut turns, mut flip_turn) = (None, None, 0_u64, None::<u64>);
        let mut retired_now = false;
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if let Some(at) = flipped.get() {
                    if case.jump.0 > 0 && turn % case.jump.0 == 0 {
                        rounds.skip.set(rounds.skip.get() + case.jump.1);
                    }
                    if turn * ROUND_US + rounds.skip.get() >= at + case.horizon {
                        stop.store(true, Ordering::Release);
                    }
                }
                let now = turn * ROUND_US + rounds.skip.get();
                let points = (flipped.get(), beat.get());
                pump(rounds, now, points, (&pending, &expected), &row);
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |owner, now| {
                turns += 1;
                last.set(now);
                if flipped.get().is_none() && duties.open == Open::Opened {
                    let seen = views.borrow().len();
                    let base = *base.get_or_insert(seen);
                    if due.is_none() && seen >= base + 3 {
                        due = Some(turns + case.phase);
                    }
                    if due == Some(turns) {
                        let known = expected.borrow().as_ref().map(Vec::len);
                        assert!(known.is_some_and(|len| len > 0), "premise: a GET's bytes");
                        assert_eq!(owner.authority_report().state, State::Serving);
                        flip(&store);
                        flipped.set(Some(now));
                        flip_turn = Some(turns);
                        fail.set(case.reads == Reads::Unavailable);
                    }
                }
                let exit = duties.turn(owner, now);
                let since = flip_turn.map(|at| turns - at);
                let period = turns % (H / ROUND_US) == 0;
                let mut statuses: Vec<Status> = link.status.take().into_iter().collect();
                if case.successor && since.is_some() && period {
                    statuses.push(serving(shard(), spare(), 2, (generation + 1, 2), 0));
                }
                let synced = match (since, case.sync_lag) {
                    (None, _) => period,
                    (Some(since), Some(lag)) => since == lag || (since > lag && period),
                    (Some(_), None) => false,
                };
                let records = match synced {
                    true => listed(shard_now(&store)),
                    false => Vec::new(),
                };
                let out = turn_of(&mut a, now, (&statuses, &to_a, &records));
                let reading = case.peers == Peers::Reading && period;
                let peer = reading.then(|| serving(other, elsewhere, 7, (3, 2), 0));
                let from_a = beats_to(&out, c_host());
                let out_c = turn_of(&mut c, now, (peer.as_slice(), &from_a, &[]));
                to_a = beats_to(&out_c, host());
                if let Some(at) = flipped.get() {
                    let mut row = row.borrow_mut();
                    row.refusals += out.refused.len() + out_c.refused.len();
                    for (to, message) in &out.messages {
                        let kind = match message {
                            Inbound::Peer { .. } => 0,
                            Inbound::Nominate(_) => 1,
                            Inbound::Request(_) => 2,
                            Inbound::Displaced { .. } => 3,
                        };
                        row.messages[kind] += u64::from(*to == volume_id());
                        row.successor_displaced |= kind == 3 && *to == spare();
                    }
                    if let Some(bytes) = from_a.last() {
                        let (_, entries) = beat::decode(bytes, c_host(), key).unwrap();
                        let own: Vec<beat::Entry> =
                            entries.filter(|entry| entry.shard == shard()).collect();
                        let retired = |g: u64| {
                            (own.iter())
                                .any(|e| e.generation.get() == g && e.volume == Wire::Retired)
                        };
                        row.entries = row.entries.max(own.len());
                        retired_now = retired(generation);
                        row.successor_retired |= retired(generation + 1);
                        if retired_now && beat.get().is_none() {
                            beat.set(Some(now));
                            row.beat_retired = Some(now - at);
                        }
                    }
                    if let Some(report) = &out.report {
                        let sealed = Reader::default().accept(report, reader_key).unwrap();
                        let stale = sealed.entries.iter().any(|entry| {
                            entry.volume == volume_id()
                                && entry.serving == Some(State::Serving)
                                && entry.tenure.is_some_and(|(g, _)| g.get() == generation)
                        });
                        row.reports.0 += 1;
                        row.reports.1 += u64::from(stale);
                    }
                    let asserted = Validity::SERVING | Validity::LIVE;
                    let claims = (owner.ownership_claim())
                        .is_some_and(|(bits, _)| bits & asserted == asserted);
                    row.contradicted += u64::from(retired_now && claims && exit.is_none());
                    if owner.authority_report().withheld {
                        row.withheld.get_or_insert(now - at);
                    }
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
                    }
                }
                for (to, message) in &out.messages {
                    if *to == volume_id() {
                        assert!(link.inbox.deliver(*message), "the inbox holds the message");
                    }
                }
                exit
            },
        );
        let at = flipped.get().expect("the flip committed");
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        assert_eq!(shard_now(&stage.store).generation.get(), generation + 1);
        row.next = role(&mut store_client(&stage.store), shard(), &holder_of(host())).ok();
    });
    crate::host::agent::tests::displace(earlier);
    row.into_inner()
}

const SHORT: u64 = 20 * 2_500;
const LONG: u64 = 15_000_000;

fn case(
    reads: Reads,
    peers: Peers,
    sync_lag: Option<u64>,
    (successor, second_shard): (bool, bool),
) -> Case {
    let long = reads == Reads::Unavailable;
    Case {
        phase: 2,
        reads,
        peers,
        sync_lag,
        successor,
        second_shard,
        displacing: false,
        jump: if long { (30, 400_000) } else { (0, 0) },
        horizon: if long { LONG } else { SHORT },
    }
}

/// The grid of the present form: both kinds of view, both kinds of peer, three sync lags, and the four zones a
/// co-located successor's status and a second shard's record make.
fn grid(displacing: bool) -> Vec<(Case, Row)> {
    let mut rows = Vec::new();
    for reads in [Reads::Answered, Reads::Unavailable] {
        for peers in [Peers::Silent, Peers::Reading] {
            for sync_lag in [Some(0), Some(10), None] {
                for zone in [(false, false), (true, false), (false, true), (true, true)] {
                    let case = Case {
                        displacing,
                        ..case(reads, peers, sync_lag, zone)
                    };
                    let row = paired(case);
                    let form = if displacing { "DISPLACING" } else { "PRESENT" };
                    println!(
                        "ROW {form} {reads:?} {peers:?} lag={sync_lag:?} zone={zone:?} {row:?}"
                    );
                    rows.push((case, row));
                }
            }
        }
    }
    rows
}

/// The agent of the displaced tenure's host seals heartbeats that mark that tenure's volume retired from its first
/// sync of the flipped record. It addresses peer read times of other hosts to the displaced process and nothing
/// else, with or without a co-located successor's status. The displaced tenure keeps its SERVING and LIVE claim
/// and returns the object's bytes until its own answered view. With its views unavailable it returns them until
/// the withhold, which needs a peer the agent still tracks after the sync.
#[test]
fn the_agent_of_a_displaced_tenures_host_reads_the_flip_and_tells_the_process_nothing() {
    let rows = grid(false);
    assert_eq!(rows.len(), 48);
    for (case, row) in &rows {
        assert_eq!(row.messages[1..], [0, 0, 0], "{case:?}");
        assert!(!row.successor_displaced, "{case:?}");
        // When only the flipped record names host C, syncing it on the flip turn ends peer tracking of C before
        // the first peer read.
        let cut = !case.second_shard && case.sync_lag == Some(0);
        let silent = case.peers == Peers::Silent || cut;
        assert_eq!(row.messages[0] == 0, silent, "{case:?}");
        assert_eq!(
            row.beat_retired.is_some(),
            case.sync_lag.is_some(),
            "{case:?}"
        );
        assert_eq!(row.contradicted > 0, case.sync_lag.is_some(), "{case:?}");
        assert_eq!(row.entries, 1 + usize::from(case.successor), "{case:?}");
        assert_eq!(
            row.successor_retired,
            case.successor && case.sync_lag != Some(0),
            "{case:?}"
        );
        let tracked = case.second_shard || case.sync_lag.is_none();
        match (case.reads, case.peers == Peers::Reading && tracked) {
            (Reads::Answered, _) => {
                assert_eq!(row.ended, Some((2_300, Exit::Deposed)), "{case:?}");
                assert_eq!((row.hits, row.cause), (5, Some(Cause::Flipped)), "{case:?}");
            }
            (Reads::Unavailable, true) => {
                assert!(row.withheld.is_some_and(|at| at > 5_000_000), "{case:?}");
                assert_eq!((row.hits, row.ended.clone()), (91, None), "{case:?}");
            }
            (Reads::Unavailable, false) => {
                assert!(
                    row.reports.0 > 30 && row.reports.0 == row.reports.1,
                    "{case:?}"
                );
                assert_eq!((row.withheld, row.ended.clone()), (None, None), "{case:?}");
                assert!(row.last_hit.is_some_and(|at| at > 14_000_000), "{case:?}");
            }
        }
    }
    // A co-located successor's status changes no reading of the displaced process.
    for pair in rows.chunks(2) {
        let [(alone, a), (beside, b)] = pair else {
            panic!("rows come in pairs");
        };
        assert!(!alone.successor && beside.successor);
        let of = |row: &Row| {
            (
                row.hits,
                row.last_hit,
                row.withheld,
                row.ended.clone(),
                row.messages,
            )
        };
        assert_eq!(of(a), of(b), "{alone:?}");
    }
}

/// With the agent's displacement armed, the displaced tenure ends `Deposed` on the owner turn after the agent's
/// first sync of the flipped record, whatever its own views return and whatever peers the agent tracks. A sync that
/// precedes the flip sends nothing, and each such row equals the present form's row. The process of the new
/// generation is sent no displacement, also while the sync predates its activation.
#[test]
fn a_displacement_from_the_hosts_agent_ends_the_displaced_tenure_one_turn_behind_its_sync() {
    let present = grid(false);
    let rows = grid(true);
    for ((case, row), (_, before)) in rows.iter().zip(&present) {
        assert!(!row.successor_displaced, "{case:?}");
        assert_eq!(row.next, Some(Role::Retired), "{case:?}");
        let Some(lag) = case.sync_lag else {
            assert_eq!(row, before, "{case:?}");
            continue;
        };
        assert_eq!(row.messages[3], 1, "{case:?}");
        assert_eq!(row.reports.1, 0, "{case:?}");
        assert_eq!(
            row.ended,
            Some(((lag + 1) * ROUND_US, Exit::Deposed)),
            "{case:?}"
        );
        assert_eq!(row.cause, Some(Cause::Flipped), "{case:?}");
        assert_eq!((row.withheld, row.misses), (None, 0), "{case:?}");
        assert!(
            row.last_hit.is_none_or(|at| at <= (lag + 1) * ROUND_US),
            "{case:?}"
        );
        assert!(row.hits <= before.hits, "{case:?}");
    }
}

/// The control of the generation order: a rule that compares volumes alone sends a displacement to the process of
/// the new generation in each row whose sync predates that process's status.
#[test]
fn a_displacement_rule_that_ignores_the_generation_order_displaces_the_successor_behind_a_lagging_sync()
 {
    let earlier = crate::host::agent::tests::displace_unordered(true);
    let mut sent = Vec::new();
    for sync_lag in [Some(0), Some(10), None] {
        let case = Case {
            displacing: true,
            ..case(Reads::Answered, Peers::Silent, sync_lag, (true, true))
        };
        sent.push(paired(case).successor_displaced);
    }
    crate::host::agent::tests::displace_unordered(earlier);
    assert_eq!(sent, [false, true, true]);
}
