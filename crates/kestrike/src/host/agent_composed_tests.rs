//! Two hosts through the production driver, duties and agent: A owns the warm volume's shard and C is its named
//! standby. A's agent turns every round over its owner's status. C's agent turns over a fixed standby status until
//! C's standby wait starts and then over the statuses the wait publishes to C's link, the heartbeats A's agent sent until the loss or isolation, and, once a suspect has an open probe round, the DEAD
//! votes of two probers in partitions 2 and 3, which stand in for the indirect probes of other hosts' agents. In the
//! held case A's agent goes on turning over a held status after A's process stops, so its heartbeats report A
//! unhealthy, and the probers read the declared hold. In the denied case A's next incarnation holds at a bump the
//! store denies and hands over no final status, so A's agent turns over no status after that incarnation's
//! `Starting` one and reports A unhealthy once that status is older than the restart grace. In the capture case A's
//! duties run under a capture policy and C's agent turns ahead of A's each round, so C's detector admits each
//! heartbeat of A's agent a round after that agent sent it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::agent::tests::{answer, directory, keys, reader_key, reporting, slices};
use super::agent::{Agent, Inputs, Outputs, RESTART_GRACE_US, STALE_US, Synced};
use super::duties::tests::{periods, records};
use super::duties::{Duties, Linked, Records, STATUS_US};
use super::fencer_tests::fencer_of;
use super::incarnation::tests::{Slow, Watched};
use super::inputs_tests::inputs_of;
use super::lane::Lane;
use super::lane::tests::bounds as suffix_bounds;
use super::link::tests::run;
use super::link::{Inbound, Link, Status, StatusCell};
use super::recover::{Recovery, Role, Signals, gaining, role, stand_by};
use super::recover_tests::{Identity, own_holds, restarted_over};
use super::serve::loop_tests::{
    CLIENT_END, OWNER_END, ROUND_US, Rounds, SOURCES, Stage, TestOwner, staged_by, staged_over,
    staged_over_on,
};
use super::serve::tests::warm_volume_certified;
use super::{Exit, HostGate};
use crate::failover::arbiter::{ArbiterBounds, Clock, Partition};
use crate::failover::attachments::InstanceId;
use crate::failover::detect::beat;
use crate::failover::detect::host::{Reading, WatchBounds};
use crate::failover::detect::tests::{DECLARED, SILENT, key, planted};
use crate::failover::detect::{DetectBounds, Failure, Liveness};
use crate::failover::fencing_tests::watched_start;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, Namespace, ShardRecord};
use crate::failover::report::{
    Members, Phase, Reader, Recovery as Part, RecoveryCheck, RecoveryKind, RecoveryNext,
    RecoveryOutcome, RecoveryStatus, StoreClass,
};
use crate::failover::restart::tests::{host as a_host, shard_now, volume_id};
use crate::failover::retire::Target;
use crate::failover::sim::{Plane, host};
use crate::failover::takeover::tests::{
    c_host, c_pair, fence_owner, holder_of, instance_of, stored_c,
};
use crate::failover::withhold::W_US;
use crate::host::time_namespace::Source;
use crate::net::link::Faults;
use crate::net::ownership::ActivatedEpoch;
use crate::net::{FRAGMENT_LEN, Outcome as Fetched, RequestId, SessionState};
use crate::storage::ServingClock;
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::{Control, Ticking, ZeroClock, arena_with, registry};
use crate::storage::page_coverage::FENCE_WAIT_US;
use crate::storage::store::dynamo::classify;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome as StoreOutcome, Store, Unavailable, Write,
};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage, storage_bodied};
use crate::storage::{CacheVersion, EngineBudget};

const H: u64 = 1_000;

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
        sync: None,
    }
}

fn placement() -> Vec<(Host, Partition)> {
    vec![
        (a_host(), Partition(1)),
        (c_host(), Partition(9)),
        (host(21), Partition(2)),
        (host(22), Partition(3)),
    ]
}

fn clock(now: u64) -> Clock {
    Clock::Trusted { sampled_at: now }
}

fn agent_of(own: Host, store: &Shared) -> Agent {
    agent_among(own, &[shard_now(store)], &placement())
}

/// `own`'s agent behind one sync of `records` over the hosts of `placement`.
fn agent_among(own: Host, records: &[ShardRecord], placement: &[(Host, Partition)]) -> Agent {
    let boot = super::agent::tests::boot_of(own);
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot, 1_000),
        watch_bounds(),
        keys(own),
        reporting(own, 3 * H),
    )
    .unwrap();
    sync(&mut agent, records, placement, 0);
    agent
}

fn dead_votes(agent: &Agent, own: Host, reading: Reading) -> Vec<Vec<u8>> {
    let requests: Vec<_> = agent.watch().probes().collect();
    (requests.into_iter())
        .flat_map(|r| [21, 22].map(|prober| answer(r, prober, own, reading)))
        .collect()
}

pub(super) fn beats_to(out: &Outputs, to: Host) -> Vec<Vec<u8>> {
    (out.heartbeats.iter())
        .filter(|(peer, _)| *peer == to)
        .map(|(_, bytes)| bytes.clone())
        .collect()
}

fn deliver(out: &Outputs, link: &Link) -> usize {
    let mut nominations = 0;
    for (to, message) in &out.messages {
        assert_eq!(*to, volume_id());
        nominations += usize::from(matches!(message, Inbound::Nominate(_)));
        assert!(link.inbox.deliver(*message), "the inbox holds the message");
    }
    nominations
}

pub(super) struct Standby {
    pub(super) agent: Agent,
    pub(super) link: &'static Link,
    now: Cell<u64>,
    pub(super) inbound: RefCell<Vec<Vec<u8>>>,
    nominations: Cell<usize>,
    /// The probers' DEAD reading of a suspect.
    pub(super) reading: Reading,
    /// The failure kinds C's detector read of A after each turn, in order.
    read: RefCell<Vec<Failure>>,
    fence: Option<Shared>,
    /// Whether C's standby wait runs. Before it does, C's agent turns over a fixed standby status in its place; while
    /// it runs, over the statuses the wait publishes to C's link.
    waiting: Cell<bool>,
}

impl Standby {
    pub(super) fn new(store: &Shared) -> Self {
        Self {
            agent: agent_of(c_host(), store),
            link: Box::leak(Box::default()),
            now: Cell::new(0),
            inbound: RefCell::new(Vec::new()),
            nominations: Cell::new(0),
            reading: SILENT,
            read: RefCell::new(Vec::new()),
            waiting: Cell::new(false),
            fence: None,
        }
    }

    pub(super) fn turn(&mut self, now: u64) {
        self.now.set(now);
        let statuses: Vec<Status> = match self.waiting.get() {
            true => self.link.status.take().into_iter().collect(),
            false => vec![Status::idle(shard(), volume_id(), run(3), Phase::Standby)],
        };
        let beats = self.inbound.take();
        let beats: Vec<&[u8]> = beats.iter().map(Vec::as_slice).collect();
        let votes = dead_votes(&self.agent, c_host(), self.reading);
        let out = self.agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                heartbeats: &beats,
                probes: &slices(&votes),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        self.nominations
            .set(self.nominations.get() + deliver(&out, self.link));
        if self.nominations.get() > 0
            && let Some(store) = self.fence.take()
        {
            fence_owner(&store);
        }
        if let Some(Liveness::Dead(s)) = self.agent.watch().liveness(a_host()) {
            self.read.borrow_mut().push(s.failure);
        }
    }
}

struct Owner {
    agent: Agent,
    link: &'static Link,
}

fn instance(h: Host) -> Option<InstanceId> {
    Some(instance_of(h))
}

fn linked_duties<'w>(
    stage: &Stage<'w>,
    records: Records<'w>,
    link: &'w Link,
) -> Duties<'w, Shared, MemLog, TestPlatform> {
    linked_duties_over(stage, stage.store.clone(), records, link)
}

fn linked_duties_over<'w, S: Store>(
    stage: &Stage<'w>,
    store: S,
    records: Records<'w>,
    link: &'w Link,
) -> Duties<'w, S, MemLog, TestPlatform> {
    let client = Client::open(store, MemLog::default()).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records,
        None,
        suffix_bounds(),
        periods(),
    )
    .linked(Linked {
        link,
        run: crate::host::link::tests::run(1),
        status_us: H,
        recovery: Some(RecoveryStatus::NO_ATTEMPT),
        ended: None,
    })
}

fn retained(n: u8) -> Vec<u8> {
    let fill = if n == 2 { 0xee } else { n };
    [&object_key(n)[..4], &[fill; 40][..]].concat()
}

#[derive(Default)]
struct Gets {
    pending: Option<(u8, RequestId, Vec<u8>)>,
    done: Vec<(u8, Option<Vec<u8>>)>,
}

impl Gets {
    fn step(&mut self, rounds: &Rounds<'_>) {
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.pending.is_none() && self.done.len() < 4 {
            let n = self.done.len() as u8 + 1;
            self.pending = Some((n, rounds.get(n), Vec::new()));
        }
        if let Some((n, id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            let body = (outcome == Fetched::Complete).then(|| std::mem::take(bytes));
            self.done.push((*n, body));
            self.pending = None;
        }
    }
}

struct Succeeded {
    exit: Exit,
    served: Vec<(u8, Option<Vec<u8>>)>,
    nominations: usize,
}

fn succeed(store: &Shared, media: &Media, registry: &Control, standby: &mut Standby) -> Succeeded {
    succeed_beside(store, media, registry, standby, &mut |_, _| {})
}

/// C's takeover and tenure as in [`succeed`], with `beside` called at each of C's standby periods before C's agent
/// turns, with the period's time and C, for the hosts that go on running beside it.
fn succeed_beside(
    store: &Shared,
    media: &Media,
    registry: &Control,
    standby: &mut Standby,
    beside: &mut dyn FnMut(u64, &Standby),
) -> Succeeded {
    succeed_through(
        &mut client(store),
        (store, media),
        registry,
        standby,
        beside,
    )
}

fn succeed_through<S: Store>(
    client: &mut Client<S, MemLog>,
    (store, media): (&Shared, &Media),
    registry: &Control,
    standby: &mut Standby,
    beside: &mut dyn FnMut(u64, &Standby),
) -> Succeeded {
    let stop = AtomicBool::new(false);
    let periods = Cell::new(0);
    let link = standby.link;
    standby.waiting.set(true);
    let standby = RefCell::new(standby);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    attempts.settle(c_pair(), crate::failover::report::Barrier::Settled);
    let own = instance_of(c_host()).as_str().to_owned();
    let mut plane = Plane {
        listed: [(volume_id(), vec![own])].into(),
        down: 0,
    };
    staged_by(
        (registry.clone(), c_pair(), false),
        (store.clone(), media.clone()),
        (|| storage(1), 0),
        |disk, arena, fencing_clock, serving| {
            let fencer = fencer_of(disk, c_pair(), arena, fencing_clock);
            let recovery = stand_by(
                (
                    &HostGate::qualified(),
                    &StandbyGate::qualified(),
                    &Source::INITIAL,
                ),
                (&inputs_of(c_host()), &instance, &mut |_, _, _, _| Ok(())),
                (client, &mut plane),
                &stored_c(),
                (
                    |_| panic!("the named standby persists nothing"),
                    &mut || panic!("the enrolled standby asks for no device"),
                ),
                fencer,
                serving,
                Signals {
                    settling: &mut crate::host::Settling::new(false),
                    stop: &stop,
                    period: |_| {
                        periods.set(periods.get() + 1);
                        assert!(periods.get() < 50, "no takeover");
                        let mut standby = standby.borrow_mut();
                        let now = standby.now.get() + H;
                        beside(now, &standby);
                        standby.turn(now);
                        true
                    },
                    nominations: || standby.borrow().link.inbox.nomination(),
                    now: || standby.borrow().now.get(),
                    status: &link.status,
                    run: crate::host::link::tests::run(3),
                    window_us: H,
                    recovery: &mut attempts,
                },
            );
            match recovery {
                Ok(tenure) => *tenure,
                Err(ended) => panic!("the standby ended {:?}", ended.exit),
            }
        },
        |mut stage| {
            let link: &'static Link = Box::leak(Box::default());
            let mut duties = linked_duties(
                &stage,
                Records {
                    holder: holder_of(c_host()),
                    instance: &instance,
                },
                link,
            );
            let mut gets = Gets::default();
            let (served, _) = stage.serve_until(
                |rounds, _, stop| {
                    gets.step(rounds);
                    if gets.done.len() == 4 {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner: &mut TestOwner<'_>, now| duties.turn(owner, now),
            );
            Succeeded {
                exit: served.exit,
                served: gets.done,
                nominations: standby.borrow().nominations.get(),
            }
        },
    )
}

fn agents(store: &Shared) -> (Owner, Standby) {
    let owner = Owner {
        agent: agent_of(a_host(), store),
        link: Box::leak(Box::default()),
    };
    (owner, Standby::new(store))
}

fn exchange(owner: &mut Owner, standby: &mut Standby, now: u64, isolated: bool) {
    let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
    let out = owner.agent.turn(
        now,
        Inputs {
            statuses: &statuses,
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    for (to, message) in &out.messages {
        assert_eq!(*to, volume_id());
        assert!(owner.link.inbox.deliver(*message));
    }
    if !isolated {
        standby
            .inbound
            .borrow_mut()
            .extend(beats_to(&out, c_host()));
    }
    standby.turn(now);
}

/// A serves the warm volume for 30 turns while its agent's heartbeats reach C's, then A's process stops. Returns the
/// stage's registry and media, A's exit, and both agents.
fn serve_beside(volume: (Shared, Media), store: &Shared) -> (Control, Media, Exit, Owner, Standby) {
    staged_over(volume, |mut stage| {
        let (mut owner, mut standby) = agents(store);
        let mut duties = linked_duties(&stage, records(), owner.link);
        let turns = Cell::new(0);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if turns.get() >= 30 {
                    stop.store(true, Ordering::Release);
                }
            },
            |a: &mut TestOwner<'_>, now| {
                turns.set(turns.get() + 1);
                let exit = duties.turn(a, now);
                exchange(&mut owner, &mut standby, now, false);
                exit
            },
        );
        (
            stage.registry.clone(),
            stage.media.clone(),
            served.exit,
            owner,
            standby,
        )
    })
}

/// Host loss: A stops with its heartbeats. C's agent nominates A's target, C's standby wait takes the shard
/// over and the tenure serves the retained set `Live`, and A's next incarnation derives `Unnamed` from the records.
#[test]
fn a_lost_owners_standby_takes_over_and_serves_the_retained_set() {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, _, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(standby.nominations.get(), 0, "A's heartbeats kept it alive");
    standby.fence = Some(store.clone());
    let census = super::first_end_tests::counting(super::first_end_tests::Faulting::Nothing);
    let succeeded = succeed(&store, &media, &registry, &mut standby);
    super::first_end_tests::counted(&census);
    assert_eq!(succeeded.exit, Exit::Stopped);
    assert!(succeeded.nominations >= 1);
    let census = census.borrow();
    assert!(
        census.commands > 0,
        "{census:?}: C's tenure read the medium"
    );
    assert_eq!(
        census.at_activation_unit, 0,
        "{census:?}: no command of C's takeover and tenure covers the activation unit"
    );
    let record = shard_now(&store);
    assert_eq!((record.owner, record.standby), (c_host(), None));
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(succeeded.served, expected, "C serves the retained set");
    let next = role(&mut client(&store), shard(), &holder_of(a_host()));
    assert_eq!(next, Ok(Role::Unnamed), "A's next incarnation");
}

#[test]
fn a_takeover_whose_fence_fenced_a_page_a_status_period_behind_its_begin_publishes_a_recovering_status_and_a_quicker_one_none()
 {
    for (call_us, phase) in [(STATUS_US, Phase::Recovering), (1, Phase::Standby)] {
        let volume = warm_volume_certified(0);
        let store = volume.0.clone();
        let (registry, media, exit, _, mut standby) = serve_beside(volume, &store);
        assert_eq!(exit, Exit::Stopped);
        standby.fence = Some(store.clone());
        let slow = Slow {
            now_us: 0,
            call_us,
            throttles: 1,
        };
        let watched = Watched {
            inner: store.clone(),
            first: None,
            slow: Some(slow),
        };
        let mut client = Client::open(watched, MemLog::default()).unwrap();
        let both = (&store, &media);
        let succeeded = succeed_through(&mut client, both, &registry, &mut standby, &mut |_, _| {});
        assert_eq!(succeeded.exit, Exit::Stopped, "calls of {call_us} us");
        assert_eq!(shard_now(&store).owner, c_host(), "calls of {call_us} us");
        let last = standby.link.status.take().expect("a status");
        assert_eq!(
            (last.phase, last.run()),
            (phase, run(3)),
            "calls of {call_us} us"
        );
        assert_eq!(last.entry.is_none(), phase == Phase::Recovering);
    }
}

#[test]
fn a_takeover_whose_fence_met_three_throttled_writes_of_a_page_takes_the_tenure_with_its_store_clock_under_one_fence_wait()
 {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, _, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    standby.fence = Some(store.clone());
    let slow = Slow {
        now_us: 0,
        call_us: 1,
        throttles: 3,
    };
    let watched = Watched {
        inner: store.clone(),
        first: None,
        slow: Some(slow),
    };
    let mut client = Client::open(watched, MemLog::default()).unwrap();
    let both = (&store, &media);
    let succeeded = succeed_through(&mut client, both, &registry, &mut standby, &mut |_, _| {});
    let clock_us = client.pause(0);
    assert_eq!(succeeded.exit, Exit::Stopped);
    assert_eq!(shard_now(&store).owner, c_host());
    assert!(
        clock_us.is_some_and(|us| us < FENCE_WAIT_US),
        "{clock_us:?}"
    );
}

/// The status A's agent turns over once A's process has stopped: a process of A's shard and volume that reports
/// `Held`.
fn held_status() -> Status {
    Status::idle(shard(), volume_id(), run(2), Phase::Held)
}

/// One turn of A's agent over the held status at `now`, its heartbeats to C delivered; returns A's health bit.
fn held_turn(owner: &mut Owner, standby: &Standby, now: u64) -> bool {
    let statuses = [held_status()];
    let out = owner.agent.turn(
        now,
        Inputs {
            statuses: &statuses,
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    standby
        .inbound
        .borrow_mut()
        .extend(beats_to(&out, c_host()));
    owner.agent.healthy(now)
}

/// A held owner: A serves, then its process stops and A's agent goes on turning over a `Held` status, so every
/// heartbeat it sends reports A unhealthy. C's detector reads the declared hold, the probers' DEAD votes read it too
/// in the one prober class, and C's agent nominates A's target on the ordinary quorum. C's standby wait takes the
/// shard over warm and serves the retained set, and the record names C owner with no standby.
#[test]
fn a_held_owners_standby_takes_it_over_on_one_class_and_serves_the_retained_set() {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    assert_eq!(standby.nominations.get(), 0, "A's heartbeats kept it alive");
    standby.fence = Some(store.clone());
    standby.reading = DECLARED;
    let unhealthy = Cell::new(true);
    let succeeded = succeed_beside(&store, &media, &registry, &mut standby, &mut |now, c| {
        let healthy = held_turn(&mut owner, c, now);
        unhealthy.set(unhealthy.get() && !healthy);
    });
    assert!(
        unhealthy.get(),
        "A's agent reported A unhealthy at every turn"
    );
    let read = standby.read.borrow();
    assert!(
        read.contains(&Failure::Declared) && !read.contains(&Failure::Silent),
        "C read A's hold declared and never silent: {read:?}"
    );
    assert_eq!(succeeded.exit, Exit::Stopped);
    assert!(succeeded.nominations >= 1);
    let record = shard_now(&store);
    assert_eq!((record.owner, record.standby), (c_host(), None));
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(succeeded.served, expected, "C serves the retained set");
}

/// The nominations C's agent sends in 20 standby periods while A's agent turns over a held status, with the probers
/// answering `reading` in the one prober class; the run stops at the first nomination.
fn held_nominations(reading: Reading) -> usize {
    let store = warm_volume_certified(0).0.clone();
    let (mut owner, mut standby) = agents(&store);
    standby.reading = reading;
    for n in 1..=20 {
        let now = n * H;
        assert!(!held_turn(&mut owner, &standby, now), "A reads unhealthy");
        standby.turn(now);
        if standby.nominations.get() > 0 {
            break;
        }
    }
    standby.nominations.get()
}

/// The held owner's nomination rests on the declared reading: DEAD votes of the one prober class that read the hold
/// declared nominate, and gray votes of that one class, the probers reading an observed stall, nominate nothing,
/// because gray evidence needs a second observer class.
#[test]
fn a_held_owner_is_nominated_on_declared_votes_and_not_on_gray_votes_of_one_class() {
    assert!(held_nominations(DECLARED) >= 1);
    assert_eq!(
        held_nominations(Reading::Dead(Failure::Gray)),
        0,
        "gray votes of one class"
    );
}

/// The control whose detector reads `D` declared windows as an observed stall fails the held-owner case: C never
/// nominates A, so no takeover starts.
#[test]
fn the_control_that_reads_a_declared_hold_as_a_stall_nominates_no_held_owner() {
    let nominations = planted("declared-as-gray", || held_nominations(DECLARED));
    assert_eq!(nominations, 0, "the control nominates no held owner");
}

/// The unheld-park test uses a restart grace of 3,500 detector windows. A parked row stands aside from the silence
/// rule while its receipt is at most [`STALE_US`] old, so this grace exceeds that bound.
const SCALED_GRACE: u64 = 3_500 * H;
const _: () = assert!(
    SCALED_GRACE > STALE_US,
    "a parked row stands aside while its receipt is at most STALE_US old, so the case scales its grace above it"
);

fn unheld_park_turns(standing: bool) -> (usize, Vec<bool>) {
    let store = warm_volume_certified(0).0.clone();
    let (mut owner, mut standby) = agents(&store);
    owner.agent.set_restart_grace(SCALED_GRACE);
    standby.reading = DECLARED;
    let parked = Status {
        volume: volume_id(),
        shard: shard(),
        ..super::agent::tests::unheld_parked(shard().get())
    };
    let parked = Status {
        entry: parked
            .entry
            .map(|entry| crate::failover::report::VolumeEntry {
                volume: volume_id(),
                ..entry
            }),
        ..parked
    };
    let mut bits = Vec::new();
    for n in 1..=3_600 {
        let now = n * H;
        let published = [parked];
        let statuses: &[Status] = if standing || n == 1 { &published } else { &[] };
        let inputs = Inputs {
            statuses,
            clock: clock(now),
            ..Inputs::NONE
        };
        let out = owner.agent.turn(now, inputs);
        (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
        bits.push(owner.agent.healthy(now));
        standby.turn(now);
    }
    (standby.nominations.get(), bits)
}

#[test]
fn a_stopped_unheld_park_reads_silent_past_the_grace_and_its_standby_is_nominated() {
    let (nominations, bits) = unheld_park_turns(false);
    let received = H;
    let silent_from = ((received + SCALED_GRACE) / H) as usize;
    assert_eq!(bits.iter().position(|healthy| !healthy), Some(silent_from));
    assert!(bits[silent_from..].iter().all(|healthy| !healthy));
    assert!(nominations >= 1, "C's agent nominates A's target");
    let (nominations, bits) = unheld_park_turns(true);
    assert!(bits.iter().all(|healthy| *healthy), "a standing park");
    assert_eq!(nominations, 0, "a standing park");
}

pub(super) const TURN_US: u64 = 100 * H;

pub(super) fn agent_turning_each(own: Host, store: &Shared) -> Agent {
    let fast = watch_bounds();
    let bounds = WatchBounds {
        detect: DetectBounds {
            h: TURN_US,
            jitter: 100 * fast.detect.jitter,
            peer_grace: 100 * fast.detect.peer_grace,
            dwell: 100 * fast.detect.dwell,
            ..fast.detect
        },
        arbiter: ArbiterBounds {
            h: TURN_US,
            holder_grace: 100 * fast.arbiter.holder_grace,
            clock_age: 100 * fast.arbiter.clock_age,
            dwell: 100 * fast.arbiter.dwell,
            ..fast.arbiter
        },
        ..fast
    };
    let boot = super::agent::tests::boot_of(own);
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot, 1_000),
        bounds,
        keys(own),
        reporting(own, 3 * TURN_US),
    )
    .unwrap();
    resync(&mut agent, store, 0);
    agent
}

fn fence_statuses() -> (Vec<(u64, Status)>, u64) {
    let recovering = Status::idle(shard(), volume_id(), run(2), Phase::Recovering);
    let cell = StatusCell::default();
    let mut publish = gaining(&cell, recovering);
    let published = Arc::new(Mutex::new(Vec::new()));
    let (taken, log) = (cell.clone(), Arc::clone(&published));
    let watch = move |begun_us: u64, at_us: u64| {
        publish(begun_us, at_us);
        if let Some(status) = taken.take() {
            log.lock().unwrap().push((at_us - begun_us, status));
        }
    };
    let (ended, end_us) = watched_start(1_024, (4_000, 400), Box::new(watch));
    assert!(ended, "the fence ended refused at {end_us}");
    let published = published.lock().unwrap().clone();
    (published, end_us)
}

fn fence_turns(published: &[(u64, Status)], end_us: u64) -> (usize, Vec<bool>) {
    let store = warm_volume_certified(0).0.clone();
    let mut owner = Owner {
        agent: agent_turning_each(a_host(), &store),
        link: Box::leak(Box::default()),
    };
    let mut standby = Standby {
        agent: agent_turning_each(c_host(), &store),
        reading: DECLARED,
        ..Standby::new(&store)
    };
    let starting = Status::idle(shard(), volume_id(), run(2), Phase::Starting);
    let mut published = published.iter().peekable();
    let mut bits = Vec::new();
    for n in 1..=end_us / TURN_US + 1 {
        let now = n * TURN_US;
        let mut statuses: Vec<Status> = (n == 1).then_some(starting).into_iter().collect();
        while let Some((_, status)) = published.next_if(|(at, _)| TURN_US + at <= now) {
            statuses.push(*status);
        }
        let inputs = Inputs {
            statuses: &statuses,
            clock: clock(now),
            ..Inputs::NONE
        };
        let out = owner.agent.turn(now, inputs);
        (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
        bits.push(owner.agent.healthy(now));
        standby.turn(now);
    }
    (standby.nominations.get(), bits)
}

#[test]
fn a_fence_that_gains_for_102_s_keeps_its_host_healthy_and_its_standby_unnominated_and_one_with_no_status_is_nominated_past_the_grace()
 {
    let (published, end_us) = fence_statuses();
    assert!((101_400_000..103_400_000).contains(&end_us), "{end_us}");
    let gaps = published.windows(2).map(|pair| pair[1].0 - pair[0].0);
    assert!(gaps.clone().all(|gap| gap >= STATUS_US), "{published:?}");
    assert!(gaps.max().unwrap() < 2 * STATUS_US, "{published:?}");
    let phases = published.iter().map(|(_, status)| status.phase);
    assert!(phases.clone().all(|phase| phase == Phase::Recovering));
    assert!((90..=102).contains(&phases.count()), "{}", published.len());

    let (nominations, bits) = fence_turns(&published, end_us);
    assert!(bits.iter().all(|healthy| *healthy), "a fence that gains");
    assert_eq!(nominations, 0, "a fence that gains");

    let (nominations, bits) = fence_turns(&[], end_us);
    let silent_from = ((TURN_US + RESTART_GRACE_US) / TURN_US) as usize;
    assert_eq!(bits.iter().position(|healthy| !healthy), Some(silent_from));
    assert!(bits[silent_from..].iter().all(|healthy| !healthy));
    assert!(nominations >= 1, "C's agent nominates A's target");
}

/// One GET of A's client: the object, the request, whether the client issued it after C's preempt, the network
/// ordinal its first datagram carries, the bytes it surfaced and its outcome.
struct Asked {
    n: u8,
    id: RequestId,
    after: bool,
    /// [`Rounds::carried`] when the client admitted the GET. The client sends nothing between two polls, and its
    /// next poll sends the GET first, so the GET's first datagram carries this ordinal.
    sent: u64,
    bytes: Vec<u8>,
    outcome: Option<Fetched>,
}

/// Every GET A's client issued across C's preempt, each followed to its outcome or through the drain after A's
/// exit, and the network ordinal of the first datagram sent after the preempt.
#[derive(Default)]
struct Ledger {
    asked: Vec<Asked>,
    fence: Option<u64>,
    /// The GETs issued before the preempt that were still open when it ran.
    open_at_fence: usize,
}

impl Ledger {
    fn collect(&mut self, rounds: &Rounds<'_>) {
        for asked in (self.asked.iter_mut()).filter(|asked| asked.outcome.is_none()) {
            asked.outcome = rounds.fetched(asked.id, &mut asked.bytes);
        }
    }

    /// Collects every open GET, then, while the client's session is active, asks A for objects 1 to 4 in turn: one
    /// GET at a time before the preempt, and one GET after it, retried each round until the client admits it.
    /// `preempted` holds once C's preempt ran; A's owner sends nothing between the preempt and this call, so the fence
    /// is the first ordinal sent after the preempt.
    fn step(&mut self, rounds: &Rounds<'_>, preempted: bool) {
        self.collect(rounds);
        if preempted && self.fence.is_none() {
            self.fence = Some(rounds.carried());
            self.open_at_fence = (self.asked.iter())
                .filter(|asked| asked.outcome.is_none())
                .count();
        }
        let after = self.fence.is_some();
        let ask = if after {
            !self.asked.iter().any(|asked| asked.after)
        } else {
            self.asked.iter().all(|asked| asked.outcome.is_some())
        };
        if !ask || rounds.client.borrow().state() != SessionState::Active {
            return;
        }
        let n = (self.asked.len() % 4) as u8 + 1;
        if let Ok(id) = rounds.try_get(n) {
            self.asked.push(Asked {
                n,
                id,
                after,
                sent: rounds.carried(),
                bytes: Vec::new(),
                outcome: None,
            });
        }
    }
}

/// Rounds the stage runs after A's exit and teardown, so every datagram A sent reaches the client.
const DRAIN_ROUNDS: usize = 200;

struct Isolated {
    exit: Exit,
    ledger: Ledger,
    succeeded: Succeeded,
    /// The datagrams that reached the client carrying an ordinal at or after the fence.
    to_client: usize,
    /// The GETs issued after the preempt whose first datagram A's end received whole.
    reached: usize,
    in_flight: usize,
}

/// An isolated live owner through the drain: A keeps serving while its heartbeats stop reaching C, C takes the
/// shard over through a fencer on the reservation table `c_registry` returns for A's, and A's client asks A for every
/// object C serves after the preempt.
fn isolated(c_registry: fn(&Control) -> Control) -> Isolated {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let (mut owner, mut standby) = agents(&store);
        let mut duties = linked_duties(&stage, records(), owner.link);
        let (registry, media) = (c_registry(&stage.registry), stage.media.clone());
        let turns = Cell::new(0);
        let succeeded = RefCell::new(None);
        let ledger = RefCell::new(Ledger::default());
        let (served, _) = stage.serve_until(
            |rounds, _, _| {
                let preempted = succeeded.borrow().is_some();
                ledger.borrow_mut().step(rounds, preempted);
            },
            |a: &mut TestOwner<'_>, now| {
                turns.set(turns.get() + 1);
                let exit = duties.turn(a, now);
                let isolated = turns.get() > 20;
                exchange(&mut owner, &mut standby, now, isolated);
                if succeeded.borrow().is_none() && standby.nominations.get() > 0 {
                    fence_owner(&store);
                    let taken = succeed(&store, &media, &registry, &mut standby);
                    *succeeded.borrow_mut() = Some(taken);
                }
                exit
            },
        );
        let mut ledger = ledger.into_inner();
        for _ in 0..DRAIN_ROUNDS {
            stage.rounds.round();
            ledger.collect(&stage.rounds);
        }
        let fence = ledger.fence.expect("C's preempt ran while A served");
        Isolated {
            exit: served.exit,
            succeeded: succeeded.into_inner().unwrap(),
            to_client: stage.rounds.delivered_since(CLIENT_END, fence),
            reached: (ledger.asked.iter())
                .filter(|asked| asked.after && stage.rounds.delivered(OWNER_END, asked.sent))
                .count(),
            in_flight: stage.rounds.in_flight(CLIENT_END),
            ledger,
        }
    })
}

/// The objects A's client received complete in a GET issued after the preempt that C also served.
fn served_by_both(isolated: &Isolated) -> Vec<u8> {
    (isolated.ledger.asked.iter())
        .filter(|asked| asked.after && asked.outcome == Some(Fetched::Complete))
        .map(|asked| asked.n)
        .filter(|n| (isolated.succeeded.served.iter()).any(|(m, body)| m == n && body.is_some()))
        .collect()
}

/// An isolated live owner: A keeps serving while its heartbeats stop reaching C. C takes the shard over
/// and serves the retained set; A then observes its deposition and exits `Deposed`. One ledger follows every GET of
/// A's client across the preempt and through a drain after A's teardown: A sends the client no datagram after the
/// preempt, so no GET open at the preempt and none issued after it receives a byte A sent after it, and the GETs
/// for the objects C serves reach A and stay unanswered with nothing left in flight.
#[test]
fn an_isolated_owner_is_deposed_and_no_object_is_served_by_both_tenures_after_the_preempt() {
    let isolated = isolated(Control::clone);
    assert_eq!(isolated.exit, Exit::Deposed, "A observed its deposition");
    assert_eq!(isolated.succeeded.exit, Exit::Stopped);
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(
        isolated.succeeded.served, expected,
        "C serves the retained set"
    );
    let ledger = &isolated.ledger;
    let before: Vec<_> = (ledger.asked.iter()).filter(|asked| !asked.after).collect();
    assert!(
        (before.iter())
            .any(|asked| asked.outcome == Some(Fetched::Complete)
                && asked.bytes == retained(asked.n)),
        "A served the retained bytes before the preempt"
    );
    assert_eq!(
        ledger.open_at_fence, 1,
        "a GET issued before the preempt was open when it ran"
    );
    assert_eq!(
        isolated.to_client, 0,
        "A sent the client no datagram after the preempt"
    );
    let after: Vec<_> = (ledger.asked.iter()).filter(|asked| asked.after).collect();
    assert_eq!(after.len(), 1, "A's client asked A once after the preempt");
    assert!(
        (isolated.succeeded.served.iter()).any(|(n, body)| *n == after[0].n && body.is_some()),
        "for an object C serves"
    );
    assert_eq!(
        isolated.reached,
        after.len(),
        "A's end received the first datagram of each GET issued after the preempt"
    );
    assert_eq!(isolated.in_flight, 0, "the drain delivered every datagram");
    assert!(
        (after.iter()).all(|asked| asked.outcome.is_none() && asked.bytes.is_empty()),
        "A answered no GET issued after the preempt"
    );
    let both = served_by_both(&isolated);
    assert!(
        both.is_empty(),
        "objects both tenures served after the preempt: {both:?}"
    );
}

/// The control: C's fencer acts on a copy of the reservation table, so C's preempt leaves A's reservation in place
/// and A goes on reading the device after C's takeover. A then serves objects C serves to GETs issued after the
/// preempt, which the ledger sees: the isolation case's "objects both tenures served after the preempt" assertion
/// fails.
#[test]
fn the_control_whose_preempt_misses_the_predecessor_fails_the_isolation_case() {
    let isolated = isolated(|shared| {
        let apart = registry();
        {
            let (table, mut copy) = (shared.borrow(), apart.borrow_mut());
            copy.entries = table.entries.clone();
            copy.rtype = table.rtype;
        }
        apart
    });
    assert_eq!(isolated.succeeded.exit, Exit::Stopped, "C still took over");
    assert!(
        !served_by_both(&isolated).is_empty(),
        "the control serves an object from both tenures after the preempt"
    );
}

#[derive(Clone)]
struct Failing {
    store: Shared,
    reads_fail: Rc<Cell<bool>>,
}

impl Store for Failing {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match self.reads_fail.get() {
            true => Err(Unavailable),
            false => self.store.read(key),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> StoreOutcome {
        self.store.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

const DISPLACED_READ_US: u64 = 12_000_000;

struct Displaced {
    exit: Exit,
    named: (Host, Option<Host>),
    gets: Vec<(u64, Fetched, usize)>,
}

fn displaced_with_failing_store_reads() -> Displaced {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let (mut owner, mut standby) = agents(&store);
        let reads_fail = Rc::new(Cell::new(false));
        let failing = Failing {
            store: stage.store.clone(),
            reads_fail: Rc::clone(&reads_fail),
        };
        let mut duties = linked_duties_over(&stage, failing, records(), owner.link);
        let apart = registry();
        {
            let (table, mut copy) = (stage.registry.borrow(), apart.borrow_mut());
            copy.entries = table.entries.clone();
            copy.rtype = table.rtype;
        }
        let media = stage.media.clone();
        let turns = Cell::new(0);
        let taken_at = Cell::new(None::<u64>);
        let mut serving = None::<Status>;
        let mut to_owner = Vec::<Vec<u8>>::new();
        let gets = RefCell::new(Vec::<(u64, Fetched, usize)>::new());
        let pending = RefCell::new(None::<(u64, RequestId, Vec<u8>)>);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let Some(taken) = taken_at.get() else {
                    return;
                };
                if turn % 30 == 0 {
                    rounds.skip.set(rounds.skip.get() + 400 * H);
                }
                let now = turn * ROUND_US + rounds.skip.get();
                let mut pending = pending.borrow_mut();
                if let Some((sent, id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    gets.borrow_mut()
                        .push((*sent - taken, outcome, bytes.len()));
                    *pending = None;
                }
                if now >= taken + DISPLACED_READ_US {
                    if pending.is_none() {
                        stop.store(true, Ordering::Release);
                    }
                } else if pending.is_none()
                    && let Ok(id) = rounds.try_get(1)
                {
                    *pending = Some((now, id, Vec::new()));
                }
            },
            |a: &mut TestOwner<'_>, now| {
                turns.set(turns.get() + 1);
                let exit = duties.turn(a, now);
                let Some(status) = serving else {
                    exchange(&mut owner, &mut standby, now, turns.get() > 20);
                    if standby.nominations.get() > 0 {
                        fence_owner(&store);
                        let taken = succeed(&store, &media, &apart, &mut standby);
                        assert_eq!(taken.exit, Exit::Stopped, "C took over");
                        reads_fail.set(true);
                        let record = shard_now(&store);
                        let epoch = ActivatedEpoch::new(2 * record.attempts).unwrap();
                        serving = Some(Status {
                            tenure: Some((record.generation, epoch)),
                            report_age_us: Some(0),
                            read_age_us: Some(0),
                            ..Status::idle(shard(), volume_id(), run(3), Phase::Serving)
                        });
                        taken_at.set(Some(now));
                    }
                    return exit;
                };
                let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
                let out = owner.agent.turn(
                    now,
                    Inputs {
                        statuses: &statuses,
                        heartbeats: &slices(&to_owner),
                        clock: clock(now),
                        ..Inputs::NONE
                    },
                );
                for (_, message) in &out.messages {
                    assert!(owner.link.inbox.deliver(*message));
                }
                let at = standby.now.get().max(now);
                standby.now.set(at);
                let records = [shard_now(&store)];
                let placement = placement();
                let turned = standby.agent.turn(
                    at,
                    Inputs {
                        statuses: &[status],
                        heartbeats: &slices(&beats_to(&out, c_host())),
                        sync: Some(Synced {
                            records: &records,
                            directory: &directory(1, &placement),
                        }),
                        clock: clock(at),
                        ..Inputs::NONE
                    },
                );
                to_owner = beats_to(&turned, a_host());
                exit
            },
        );
        let record = shard_now(&store);
        Displaced {
            exit: served.exit,
            named: (record.owner, record.standby),
            gets: gets.into_inner(),
        }
    })
}

#[test]
fn a_displaced_owner_that_no_record_names_answers_misses_once_its_read_is_older_than_the_withhold()
{
    let row = displaced_with_failing_store_reads();
    assert_eq!(row.exit, Exit::Stopped);
    assert_eq!(row.named, (c_host(), None), "the record names A nowhere");
    let bytes = |from: u64, to: u64| {
        let sent = (row.gets.iter()).filter(|(sent, ..)| (from..to).contains(sent));
        sent.filter(|(_, outcome, bytes)| *outcome == Fetched::Complete && *bytes > 0)
            .count()
    };
    assert!(
        bytes(W_US / 2, W_US) > 0,
        "A serves its hits behind the takeover"
    );
    let later: Vec<_> = (row.gets.iter())
        .filter(|(sent, ..)| *sent >= W_US)
        .collect();
    assert!(
        (later.iter()).all(|(_, outcome, bytes)| {
            *bytes == 0 && matches!(outcome, Fetched::Missing | Fetched::Failed(_))
        }),
        "each GET sent the withhold's age behind the takeover hands out no byte: {later:?}"
    );
    assert!(
        !later.is_empty(),
        "GETs sent behind that age had their outcome"
    );
}

/// One turn of `agent` at `now` that syncs the shard record `store` holds.
fn resync(agent: &mut Agent, store: &Shared, now: u64) {
    sync(agent, &[shard_now(store)], &placement(), now);
}

fn sync(agent: &mut Agent, records: &[ShardRecord], placement: &[(Host, Partition)], now: u64) {
    let out = agent.turn(
        now,
        Inputs {
            sync: Some(Synced {
                records,
                directory: &directory(1, placement),
            }),
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
}

/// A's restart after its process stopped, through `recover` on A's pair, whose bump reply is lost and whose bump
/// commits when `commit` holds; the final status `held_status` builds for it, handed over to A's link.
fn held_restart(store: &Shared, registry: &Control, commit: bool, owner: &Owner) -> Status {
    use crate::storage::store::sim::Arm;
    let read = shard_now(store);
    let status = held_at_bump(store, registry, Arm::Timeout { commit })
        .expect("the held restart's final status");
    assert_eq!(shard_now(store).attempts, read.attempts + u32::from(commit));
    assert!(super::recover::hand_over(&owner.link.status, status, 8).is_ok());
    status
}

fn held_at_bump(
    store: &Shared,
    registry: &Control,
    bump: crate::storage::store::sim::Arm,
) -> Option<Status> {
    use crate::storage::store::sim::Arm;
    let arena = crate::storage::gate_fixture::arena_with(16, 9);
    let clock = crate::storage::gate_fixture::Ticking::default();
    let read = shard_now(store);
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, bump] {
        store.schedule(arm);
    }
    let disk = super::fencer_tests::host(registry, crate::failover::restart::tests::own(), 1).0;
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let serving = Box::new(ZeroClock);
    let marks = (&mut attempts, 0);
    let recovery = super::recover_tests::recovered_on(
        Role::Restart,
        store,
        disk,
        &arena,
        &clock,
        serving,
        marks,
    );
    let super::recover::Recovery::Ended(ended) = recovery else {
        panic!("the restart acquired a tenure or waits");
    };
    assert_eq!(
        ended.exit,
        Exit::Held {
            recovery: crate::failover::retire::Target::of(&read)
        }
    );
    super::recover::held_status(
        (&holder_of(a_host()), shard(), run(2)),
        &ended.exit,
        &attempts,
        1,
    )
}

/// HOST-HEALTH with the real publisher: A serves, stops, and its next incarnation's restart holds after a bump whose
/// reply is lost, at either outcome of that bump. `held_status` builds the final status and `hand_over` gives it to
/// A's link; A's agent takes it once and goes on turning, reports A unhealthy in every heartbeat, and C's standby
/// takes the shard over warm and serves the retained set.
#[test]
fn a_restart_held_after_an_unanswered_bump_is_taken_over_by_its_named_standby() {
    for commit in [false, true] {
        let volume = warm_volume_certified(0);
        let store = volume.0.clone();
        let (registry, media, exit, mut owner, mut standby) = serve_beside(volume, &store);
        assert_eq!(exit, Exit::Stopped);
        let held = held_restart(&store, &registry, commit, &owner);
        standby.fence = Some(store.clone());
        let now = standby.now.get() + H;
        resync(&mut owner.agent, &store, now);
        resync(&mut standby.agent, &store, now);
        standby.now.set(now);
        standby.reading = DECLARED;
        let unhealthy = Cell::new(true);
        let succeeded = succeed_beside(&store, &media, &registry, &mut standby, &mut |now, c| {
            let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
            assert!(statuses.iter().all(|status| *status == held));
            let out = owner.agent.turn(
                now,
                Inputs {
                    statuses: &statuses,
                    clock: clock(now),
                    ..Inputs::NONE
                },
            );
            c.inbound.borrow_mut().extend(beats_to(&out, c_host()));
            unhealthy.set(unhealthy.get() && !owner.agent.healthy(now));
        });
        assert!(
            unhealthy.get(),
            "commit {commit}: A read unhealthy at every turn"
        );
        assert!(succeeded.nominations >= 1, "commit {commit}");
        let record = shard_now(&store);
        assert_eq!(
            (record.owner, record.standby),
            (c_host(), None),
            "commit {commit}"
        );
        let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
        assert_eq!(succeeded.served, expected, "commit {commit}");
    }
}

#[test]
fn a_restart_held_on_a_bump_that_was_not_sent_is_reported_and_taken_over_by_its_named_standby() {
    use crate::storage::store::sim::Arm;
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    let read = shard_now(&store);
    let built = held_at_bump(&store, &registry, Arm::Unsent);
    assert_eq!(shard_now(&store), read, "the bump reached no record");
    let diagnostic = built.and_then(|status| status.entry);
    assert!(
        diagnostic.is_some_and(|entry| entry.held_unsent() && !entry.held_restart()),
        "held_status builds the final status of the hold: {built:?}"
    );
    let held = built.unwrap();
    assert!(super::recover::hand_over(&owner.link.status, held, 8).is_ok());
    standby.fence = Some(store.clone());
    let now = standby.now.get() + H;
    resync(&mut owner.agent, &store, now);
    resync(&mut standby.agent, &store, now);
    standby.now.set(now);
    standby.reading = DECLARED;
    let unhealthy = Cell::new(true);
    let sealed = RefCell::new(Vec::new());
    let succeeded = succeed_beside(&store, &media, &registry, &mut standby, &mut |now, c| {
        let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
        assert!(statuses.iter().all(|status| *status == held));
        let out = owner.agent.turn(
            now,
            Inputs {
                statuses: &statuses,
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            let entries = report.entries.iter().filter(|e| e.shard == shard());
            sealed
                .borrow_mut()
                .push(entries.copied().collect::<Vec<_>>());
        }
        c.inbound.borrow_mut().extend(beats_to(&out, c_host()));
        unhealthy.set(unhealthy.get() && !owner.agent.healthy(now));
    });
    assert!(unhealthy.get(), "A read unhealthy at every turn");
    assert!(succeeded.nominations >= 1);
    let record = shard_now(&store);
    assert_eq!((record.owner, record.standby), (c_host(), None));
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(succeeded.served, expected);
    let sealed = sealed.into_inner();
    assert!(!sealed.is_empty(), "A's agent sealed a report");
    for entries in sealed {
        let [entry] = entries.as_slice() else {
            panic!("one entry of the shard in each report: {entries:?}");
        };
        assert!(entry.held_unsent() && !entry.held_restart());
        // The fields the alarm row `hold-store` reads.
        assert_eq!(
            (entry.recovery.next, entry.recovery.store),
            (Some(RecoveryNext::Hold), Some(StoreClass::Refused))
        );
    }
}

/// The store as a principal reaches it under a deny of its writes: every read passes, and every write returns the
/// outcome the production classifier gives DynamoDB's `AccessDeniedException` and reaches no record.
struct Denying {
    store: Shared,
    denies: bool,
    /// The writes denied so far.
    writes: Rc<Cell<u32>>,
}

impl Store for Denying {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> StoreOutcome {
        if !self.denies {
            return self.store.write(key, write);
        }
        self.writes.set(self.writes.get() + 1);
        classify("com.amazonaws.dynamodb.v20120810#AccessDeniedException")
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// What A's second incarnation left when the store denied its restart's bump.
struct Denied {
    /// The shard record the restart read.
    read: ShardRecord,
    exit: Exit,
    /// The recovery part the refusal gives the restart's one attempt.
    part: Part,
    /// The writes the store denied.
    writes: u32,
    /// The final status the incarnation handed over to A's link, `None` when `held_status` built none.
    last: Option<Status>,
    /// When A's agent took the incarnation's `Starting` status.
    started: u64,
}

/// A's second incarnation under a deny of its writes, as the caller of `recover` drives it. Both agents sync the
/// shard record one period after C's last turn. The incarnation publishes `Starting`, which A's agent takes in the
/// next period's turn, whose heartbeats reach C; its restart runs through `recover` on A's pair, which marks the
/// volume's recovery status, and holds at the denied bump; and it asks `held_status` for its final status over that
/// status and hands over the one `held_status` builds, the caller's steps for a restart held after an unanswered
/// bump.
fn denied_restart(
    store: &Shared,
    registry: &Control,
    owner: &mut Owner,
    standby: &mut Standby,
) -> Denied {
    refused_restart(store, registry, owner, standby, (true, true))
}

fn refused_restart(
    store: &Shared,
    registry: &Control,
    owner: &mut Owner,
    standby: &mut Standby,
    (denies, handed): (bool, bool),
) -> Denied {
    if !denies {
        registry.borrow_mut().budget = Some(0);
    }
    let read = shard_now(store);
    let now = standby.now.get() + H;
    resync(&mut owner.agent, store, now);
    resync(&mut standby.agent, store, now);
    let starting = Status::idle(shard(), volume_id(), run(2), Phase::Starting);
    assert!(owner.link.status.publish(starting), "the Starting status");
    let started = now + H;
    let out = owner_turn(owner, started);
    (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
    standby.turn(started);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let writes = Rc::new(Cell::new(0));
    let denying = Denying {
        store: store.clone(),
        denies,
        writes: writes.clone(),
    };
    let disk = super::fencer_tests::host(registry, crate::failover::restart::tests::own(), 1).0;
    let device = (disk, &arena, &clock as &dyn ServingClock);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let ended = match restarted_over(
        Identity::owner(),
        (denying, super::recover_tests::reached_over(store)),
        device,
        Box::new(ZeroClock),
        &mut attempts,
    ) {
        Recovery::Ended(ended) => ended,
        _ => panic!("the restart acquired a tenure or waits"),
    };
    assert!(ended.refusal.is_some(), "the restart's refusal");
    let last = super::recover::held_status(
        (&holder_of(a_host()), shard(), run(2)),
        &ended.exit,
        &attempts,
        1,
    );
    if let Some(status) = last.filter(|_| handed) {
        assert!(super::recover::hand_over(&owner.link.status, status, 8).is_ok());
    }
    Denied {
        read,
        exit: ended.exit.clone(),
        part: attempts.recovery(1),
        writes: writes.get(),
        last,
        started,
    }
}

/// One turn of A's agent at `now` over the status its link holds.
fn owner_turn(owner: &mut Owner, now: u64) -> Outputs {
    let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
    owner.agent.turn(
        now,
        Inputs {
            statuses: &statuses,
            clock: clock(now),
            ..Inputs::NONE
        },
    )
}

/// A's side of a restart the store denied while the ended incarnation has no successor, from the turn after its
/// `Starting` status to one microsecond past the restart grace.
struct DeniedHold {
    denied: Denied,
    /// For each report A's agent sealed: whether it holds an entry of the shard, and its producer-missing gauge.
    reports: Vec<(bool, Members)>,
    /// A's health bit at each turn, with the turn's time since the `Starting` status.
    health: Vec<(u64, bool)>,
}

/// A serves and stops, its next incarnation's restart is denied ([`denied_restart`]), and A's agent goes on turning
/// over what the ended incarnation left it: every period for 39 periods, then past the status staleness bound, at the
/// restart grace and one microsecond past it.
fn denied_hold() -> DeniedHold {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, _media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    let denied = denied_restart(&store, &registry, &mut owner, &mut standby);
    let turns = (1..40).map(|n| n * H).chain([
        STALE_US + 3 * H,
        10 * STALE_US,
        RESTART_GRACE_US,
        RESTART_GRACE_US + 1,
    ]);
    let (mut reports, mut health) = (Vec::new(), Vec::new());
    for after in turns {
        let now = denied.started + after;
        if let Some(report) = owner_turn(&mut owner, now).report {
            let report = Reader::default().accept(&report, reader_key).unwrap();
            let held = report.entries.iter().any(|entry| entry.shard == shard());
            reports.push((held, report.host.producer_missing));
        }
        health.push((after, owner.agent.healthy(now)));
    }
    DeniedHold {
        denied,
        reports,
        health,
    }
}

/// A restart held on a refused bump reaches no host report. A serves and stops, and its next incarnation's restart
/// holds at a bump the store denies: it ends `Exit::Held` at the record it read with the refusal {restart, refused,
/// bump, hold, refused}, and the denied bump is its one write. `held_status` builds a final status for a bump whose
/// reply is unknown alone, so the incarnation hands over none. While it has no successor, no report A's agent seals
/// holds an entry of the shard and each counts the owned role without a producer, and A's health bit reads healthy
/// through the restart grace and unhealthy one microsecond past it.
#[test]
fn a_restart_held_on_a_denied_bump_hands_over_no_final_status_and_reaches_no_report() {
    let hold = denied_hold();
    let denied = &hold.denied;
    assert_eq!(
        denied.exit,
        Exit::Held {
            recovery: Target::of(&denied.read)
        }
    );
    let part = denied.part;
    assert_eq!(
        (part.kind, part.outcome, part.check, part.next, part.store),
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Bump),
            Some(RecoveryNext::Hold),
            Some(StoreClass::Refused)
        )
    );
    assert_eq!(
        denied.writes, 1,
        "the denied bump is the restart's one write"
    );
    assert_eq!(
        denied.last, None,
        "a restart held on a denied bump hands over no final status"
    );
    let missing = Members::Known { used: 1, limit: 1 };
    assert!(
        hold.reports.len() >= 10
            && hold
                .reports
                .iter()
                .all(|report| *report == (false, missing)),
        "no report holds an entry of the shard and each counts its owned role without a producer: {:?}",
        hold.reports
    );
    assert!(
        (hold.health.iter()).all(|&(after, healthy)| healthy == (after <= RESTART_GRACE_US)),
        "A reads healthy through the restart grace and unhealthy past it: {:?}",
        hold.health
    );
    let last = hold.health.last().copied();
    assert_eq!(last, Some((RESTART_GRACE_US + 1, false)));
}

/// The restart grace of A's agent in [`denied_takeover`], two detector windows.
const SHORT_GRACE_US: u64 = 2 * H;

/// A restart the store denied and its named standby's takeover.
struct DeniedTakeover {
    denied: Denied,
    /// A's health bit at each of its agent's turns beside C's wait, with the turn's time since the `Starting` status.
    health: Vec<(u64, bool)>,
    /// The failure kinds C's detector read of A.
    read: Vec<Failure>,
    succeeded: Succeeded,
    /// The shard record after C's tenure.
    record: ShardRecord,
}

/// A serves and stops, its next incarnation's restart is denied ([`denied_restart`]) and has no successor, and A's
/// agent, its restart grace shortened to [`SHORT_GRACE_US`], goes on turning beside C's standby wait, whose store
/// client the deny does not reach.
fn denied_takeover() -> DeniedTakeover {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    let denied = denied_restart(&store, &registry, &mut owner, &mut standby);
    standby.fence = Some(store.clone());
    owner.agent.set_restart_grace(SHORT_GRACE_US);
    standby.reading = DECLARED;
    let mut health = Vec::new();
    let succeeded = succeed_beside(&store, &media, &registry, &mut standby, &mut |now, c| {
        let out = owner_turn(&mut owner, now);
        c.inbound.borrow_mut().extend(beats_to(&out, c_host()));
        health.push((now - denied.started, owner.agent.healthy(now)));
    });
    DeniedTakeover {
        denied,
        health,
        read: standby.read.take(),
        succeeded,
        record: shard_now(&store),
    }
}

/// The hold of a restart the store denied ends in its named standby's takeover. The ended incarnation hands over no
/// final status and has no successor, so A's agent reads A healthy until its `Starting` status is older than the
/// restart grace and unhealthy from then on, in heartbeats that still reach C. C's detector reads the declaration
/// and never a silence, C's agent nominates A's target, and C's standby, whose writes the deny does not reach, takes
/// the shard over by the one write after the denied bump, one attempt above the record the restart read, and serves
/// the retained set.
#[test]
fn a_restart_held_on_a_denied_bump_is_taken_over_by_its_named_standby_past_the_restart_grace() {
    let taken = denied_takeover();
    let health = &taken.health;
    assert!(
        health
            .iter()
            .all(|&(after, healthy)| healthy == (after <= SHORT_GRACE_US)),
        "A reads healthy through the restart grace and unhealthy past it: {health:?}"
    );
    assert_eq!(health.first(), Some(&(H, true)), "a turn inside the grace");
    assert!(
        health.iter().any(|&(_, healthy)| !healthy),
        "a turn past the grace: {health:?}"
    );
    assert!(
        taken.read.contains(&Failure::Declared) && !taken.read.contains(&Failure::Silent),
        "C read A declared and never silent: {:?}",
        taken.read
    );
    assert_eq!(taken.succeeded.exit, Exit::Stopped);
    assert!(taken.succeeded.nominations >= 1);
    let (read, record) = (&taken.denied.read, &taken.record);
    assert_eq!((record.owner, record.standby), (c_host(), None));
    assert_eq!(
        (record.generation, record.attempts),
        (read.generation, read.attempts + 1),
        "the takeover's write is the one write after the denied bump"
    );
    let expected: Vec<_> = (1..=4).map(|n| (n, Some(retained(n)))).collect();
    assert_eq!(
        taken.succeeded.served, expected,
        "C serves the retained set"
    );
}

/// The control: a held-restart predicate that reads every store class as `unknown` builds a final status for the
/// denied bump, which the incarnation hands over and A's agent latches. Every report A's agent then seals holds the
/// shard's entry, and A reads unhealthy at every turn, inside the restart grace, in the hold with no successor and
/// ahead of C's takeover alike.
#[test]
fn the_control_whose_held_restart_takes_every_store_class_reports_the_denied_bump() {
    use crate::failover::report::ANY_STORE_CLASS;
    ANY_STORE_CLASS.set(true);
    let (hold, taken) = (denied_hold(), denied_takeover());
    ANY_STORE_CLASS.set(false);
    assert!(
        hold.denied.last.is_some() && taken.denied.last.is_some(),
        "the planted predicate hands over a final status for the denied bump"
    );
    assert!(
        !hold.reports.is_empty() && hold.reports.iter().all(|&(held, _)| held),
        "the planted predicate puts the shard's entry in every report: {:?}",
        hold.reports
    );
    for health in [&hold.health, &taken.health] {
        assert_eq!(health.first(), Some(&(H, false)), "a turn inside the grace");
        assert!(
            health.iter().all(|&(_, healthy)| !healthy),
            "the planted predicate turns A unhealthy inside the restart grace: {health:?}"
        );
    }
}

type Sealed = Vec<(bool, Vec<(Option<crate::failover::serving::State>, bool)>)>;

fn sealed_beside(volume: (Shared, Media), stops: bool) -> Sealed {
    let store = volume.0.clone();
    staged_over(volume, |mut stage| {
        let mut owner = Owner {
            agent: agent_of(a_host(), &store),
            link: Box::leak(Box::default()),
        };
        let mut duties = linked_duties(&stage, records(), owner.link);
        let record = shard_now(&store);
        let tenure = crate::failover::report::held_tenure(Target::of(&record));
        let mut reader = Reader::default();
        let sealed = RefCell::new(Sealed::new());
        let (mut stopped, mut behind) = (false, false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                let sealed = sealed.borrow();
                if sealed.iter().filter(|(behind, _)| *behind == stops).count() >= 4 {
                    stop.store(true, Ordering::Release);
                }
            },
            |a: &mut TestOwner<'_>, now| {
                let exit = duties.turn(a, now);
                let statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
                behind |= stopped && !statuses.is_empty();
                stopped = duties.observed().spent;
                let out = owner.agent.turn(
                    now,
                    Inputs {
                        statuses: &statuses,
                        clock: clock(now),
                        ..Inputs::NONE
                    },
                );
                if let Some(bytes) = &out.report {
                    let report = reader.accept(bytes, reader_key);
                    let report = report.expect("the reader accepts the sealed report");
                    let own = (report.entries.iter())
                        .filter(|entry| entry.shard == shard())
                        .map(|entry| {
                            assert_eq!(
                                (entry.volume, entry.tenure),
                                (record.active, tenure),
                                "the entry names the record's active volume and the tenure's (g, 2E)"
                            );
                            (entry.serving, entry.spent)
                        })
                        .collect();
                    sealed.borrow_mut().push((behind, own));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        sealed.into_inner()
    })
}

#[test]
fn a_spent_stop_reaches_the_report_the_owners_agent_seals_from_the_linked_status() {
    use crate::failover::serving::State;
    let serving = |spent| vec![(Some(State::Serving), spent)];
    let spent = sealed_beside(crate::host::duties::spent_tests::spent_volume(), true);
    let behind: Vec<_> = spent.iter().filter(|(behind, _)| *behind).collect();
    assert!(
        behind.len() >= 4 && behind.iter().all(|(_, own)| *own == serving(true)),
        "each report sealed from a status built behind the stop holds the tenure's entry with the spent flag: \
         {spent:?}"
    );
    let unspent = sealed_beside(warm_volume_certified(0), false);
    assert!(
        unspent.len() >= 4
            && unspent
                .iter()
                .all(|sealed| *sealed == (false, serving(false))),
        "a tenure whose record leaves LSNs seals the entry with no spent flag: {unspent:?}"
    );
}

struct Rerun {
    unhealthy: Vec<u64>,
    sealed: Vec<bool>,
    nominations: usize,
    read: Vec<Failure>,
}

fn rerun_behind(delay: u64, named: bool) -> Rerun {
    use crate::failover::report::Ended;
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, _media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    if !named {
        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
            standby: None,
            ..record
        });
    }
    let held = refused_restart(&store, &registry, &mut owner, &mut standby, (false, true));
    assert!(matches!(held.exit, Exit::Held { .. }), "{:?}", held.exit);
    assert_eq!(held.part.check, Some(RecoveryCheck::FirstReport));
    assert!(
        held.last.is_some(),
        "the held restart builds its final status"
    );
    standby.reading = DECLARED;
    let record = shard_now(&store);
    let tenure = crate::failover::report::held_tenure(Target {
        attempts: record.attempts + 1,
        ..Target::of(&record)
    });
    let starting = Status {
        ended: Some(Ended::Held),
        ..Status::idle(shard(), volume_id(), run(3), Phase::Starting)
    };
    let serving = Status {
        tenure,
        ..Status::idle(shard(), volume_id(), run(3), Phase::Serving)
    };
    let (mut unhealthy, mut sealed) = (Vec::new(), Vec::new());
    for after in 1..=delay + 12 {
        let now = held.started + after * H;
        if after == delay {
            assert!(owner.link.status.publish(starting), "the successor starts");
        }
        if after > delay {
            assert!(owner.link.status.publish(serving), "the successor serves");
        }
        let out = owner_turn(&mut owner, now);
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            let own = report.entries.iter().find(|entry| entry.shard == shard());
            sealed.push(own.is_some_and(|entry| entry.held_shape().is_some()));
        }
        (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
        standby.turn(now);
        if !owner.agent.healthy(now) {
            unhealthy.push(after);
        }
    }
    Rerun {
        unhealthy,
        sealed,
        nominations: standby.nominations.get(),
        read: standby.read.take(),
    }
}

#[test]
fn a_sealed_refusal_starts_no_nomination_where_the_successor_serves_twenty_windows_later() {
    let rerun = rerun_behind(20, true);
    let held = rerun.sealed.iter().filter(|held| **held).count();
    assert!(
        held >= 5,
        "the reports of the delay hold the entry: {:?}",
        rerun.sealed
    );
    assert_eq!(
        rerun.sealed.last(),
        Some(&false),
        "the serving successor ends the entry"
    );
    assert_eq!(
        rerun.unhealthy,
        [20],
        "the bit turns at the successor's Starting status alone"
    );
    assert!(!rerun.read.contains(&Failure::Declared), "{:?}", rerun.read);
    assert_eq!(rerun.nominations, 0, "C nominates no takeover");
    let unnamed = rerun_behind(20, false);
    assert_eq!((unnamed.unhealthy, unnamed.nominations), (vec![], 0));
}

/// The window closes of C's detector the capture case watches.
const WATCHED: usize = 5;

/// What stood behind one window close of C's detector in A's capturing tenure: the consecutive stalled windows C's
/// detector counted for A, the metadata and the payload commands A's volume had counted as ended, and the requests
/// A had answered.
#[derive(Debug, Clone, Copy)]
struct Close {
    stalled: u32,
    metadata: u64,
    payload: u64,
    answered: u64,
}

/// A's capturing tenure as C's detector read it.
#[derive(Debug)]
struct Captured {
    /// Each window close of C's detector behind the first heartbeat of A's agent, in order, through the last
    /// watched one.
    closes: Vec<Close>,
    /// How many of `closes` stand ahead of the watch: ahead of the first heartbeat of A's agent whose status counted
    /// an ended command of a capture pass. The [`WATCHED`] closes behind them are the watched ones.
    ahead: usize,
    /// The heartbeats of the watch that carried a command in `pending`, each ahead of a watched close.
    working: usize,
}

impl Captured {
    /// The stalled counts at the closes ahead of the watch and at the watched ones.
    fn stalled(&self) -> (Vec<u32>, Vec<u32>) {
        let stalled = |closes: &[Close]| closes.iter().map(|close| close.stalled).collect();
        let (ahead, watched) = self.closes.split_at(self.ahead);
        (stalled(ahead), stalled(watched))
    }
}

/// Each round C's agent turns first, over the heartbeats A's agent sent the round before, and A's agent then turns
/// over A's status of the round, so a window C's detector closes is read before A's next heartbeat reaches it. The
/// watch starts at the first heartbeat of A's agent whose status was built with an ended command of a capture pass
/// in the volume's report, and the tenure stops once C's detector closed [`WATCHED`] windows behind it. With
/// `payload_alone`, A's agent turns over statuses whose `io` holds the volume report's four payload counters alone.
///
/// # Panics
///
/// Where the tenure ends before the watch has its [`WATCHED`] closes.
fn captured_under_watch(payload_alone: bool) -> Captured {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let serve = || {
        staged_over(volume, |mut stage| {
            let (mut owner, mut standby) = agents(&store);
            let policy = super::duties::capture_tests::policy_bounded(1_000_000, 1 << 12);
            let mut duties = linked_duties(&stage, records(), owner.link)
                .capturing(policy, EngineBudget::unlimited())
                .expect("the stage's storage admits a capture policy");
            let mut captured = Captured {
                closes: Vec::new(),
                ahead: 0,
                working: 0,
            };
            // The metadata commands ended when a capture pass first had a command at the device, and whether the
            // newest status A's agent turned over counted an ended command of a pass.
            let mut pass = None;
            let mut counted = false;
            let (mut beating, mut watching) = (false, false);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |a: &mut TestOwner<'_>, now| {
                    super::duties::capture_tests::owe_each_slot(&mut duties);
                    let exit = duties.turn(a, now);
                    let report = a.volume_report();
                    let payload = report.reads_done
                        + report.reads_failed
                        + report.writes_done
                        + report.writes_failed;
                    let metadata = report.metadata_done + report.metadata_failed;
                    let watch = standby.agent.watch();
                    let closes = watch.deadline().is_some_and(|due| due <= now);
                    assert!(
                        !closes || standby.inbound.borrow().is_empty(),
                        "a turn that closes a window admits no heartbeat behind the close"
                    );
                    standby.turn(now);
                    if closes && beating {
                        let stalled = standby.agent.watch().stalled(a_host());
                        captured.closes.push(Close {
                            stalled: stalled.expect("C's detector tracks A"),
                            metadata,
                            payload,
                            answered: a.answered(),
                        });
                    }
                    if pass.is_none() && report.metadata_submitted > metadata {
                        pass = Some(metadata);
                    }
                    let mut statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
                    if payload_alone {
                        statuses.iter_mut().for_each(|status| status.io = payload);
                    }
                    if !statuses.is_empty() {
                        counted = pass.is_some_and(|base| metadata > base);
                    }
                    let out = owner.agent.turn(
                        now,
                        Inputs {
                            statuses: &statuses,
                            clock: clock(now),
                            ..Inputs::NONE
                        },
                    );
                    deliver(&out, owner.link);
                    let beats = beats_to(&out, c_host());
                    if !beats.is_empty() {
                        beating = true;
                        if counted && !watching {
                            watching = true;
                            captured.ahead = captured.closes.len();
                        }
                        // A heartbeat behind the last watched close is read by no close of `closes`.
                        let read = watching && captured.closes.len() < captured.ahead + WATCHED;
                        let carrying = |bytes: &&Vec<u8>| {
                            let opened = beat::decode(bytes, c_host(), key);
                            let (header, _) = opened.expect("C's key opens A's heartbeat");
                            header.pending > 0
                        };
                        let carried = beats.iter().filter(carrying).count();
                        captured.working += if read { carried } else { 0 };
                    }
                    (standby.inbound.borrow_mut()).extend(beats);
                    let watched = watching && captured.closes.len() == captured.ahead + WATCHED;
                    exit.or(watched.then_some(Exit::Stopped))
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            assert!(
                watching && captured.closes.len() == captured.ahead + WATCHED,
                "the tenure stopped behind the last watched close: {captured:?}"
            );
            captured
        })
    };
    crate::host::serve::tests::inline(serve)
}

/// A capture pass under the detector. A answers no request and no payload command ends, while its capture passes
/// write their checkpoints through metadata commands, one or more ending in each watched window, and one watched
/// heartbeat or more carries a command in `pending`. C's detector reads A through the heartbeats of A's agent and
/// counts no stalled window of A at any watched close.
///
/// Ahead of the watch the window at the first pass's onset reads stalled, by the detector's own rule: its heartbeat
/// carries the pass's first command, submitted on the turn that built its status, and nothing ended since the
/// heartbeat before it. It is one window, and the count stays below `D` at every close.
#[test]
fn a_capture_pass_that_serves_no_request_reads_no_stalled_window_at_the_standby() {
    let captured = captured_under_watch(false);
    let (ahead, watched) = captured.closes.split_at(captured.ahead);
    let mut before = ahead.last().expect("a close ahead of the watch");
    for close in watched {
        assert_eq!(
            (close.payload, close.answered),
            (captured.closes[0].payload, 0),
            "no payload command ended and A answered no request: {captured:?}"
        );
        assert!(
            close.metadata > before.metadata,
            "a metadata command of a pass ended in every watched window: {captured:?}"
        );
        before = close;
    }
    assert!(
        captured.working > 0,
        "a watched heartbeat carried a command in `pending`: {captured:?}"
    );
    let (ahead, watched) = captured.stalled();
    assert_eq!(
        ahead,
        [0, 1],
        "the onset's one stalled window: {captured:?}"
    );
    assert_eq!(
        watched, [0; WATCHED],
        "C's detector counts no stalled window of A: {captured:?}"
    );
    let d = watch_bounds().detect.d;
    assert!(
        captured.closes.iter().all(|close| close.stalled < d),
        "the stalled count stays below D at every close: {captured:?}"
    );
}

/// The control: A's agent turns over statuses whose `io` holds the four payload counters alone, which stand still
/// through the capture passes. A watched heartbeat that carries a command in `pending` then carries a progress sum
/// that stands still, and C's detector counts a stalled window of A at a watched close. Ahead of the watch the
/// control reads what the case reads.
#[test]
fn the_control_whose_statuses_count_payload_commands_alone_reads_stalled_windows() {
    let captured = captured_under_watch(true);
    assert!(
        captured.working > 0,
        "a watched heartbeat carried a command in `pending`: {captured:?}"
    );
    let (ahead, watched) = captured.stalled();
    assert_eq!(
        ahead,
        [0, 1],
        "the onset's one stalled window: {captured:?}"
    );
    assert!(
        watched.iter().any(|&stalled| stalled > 0),
        "the control reads a stalled window at a watched close: {captured:?}"
    );
}

/// What the one upload of an otherwise quiet owner waits for, and how its client left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waits {
    /// Its client's PREPARE: the owner granted the upload, and the client sends nothing behind its BEGIN.
    Prepare,
    /// Its client's data: the client sent the first and the third of five fragments, and the second never comes.
    Data,
    /// The data that A's own receive path loses: the client sends the fragments behind the first, and none reaches A.
    Lost,
    /// Room in the journal: the client sent its PREPARE, and the store denies the reservation that opens the log.
    Room,
    /// A's grant of the upload: the transport takes no frame toward the client, so the grant stays queued at A.
    Grant,
    /// A's grant as well: the transport takes each frame toward the client, and the link loses it.
    Unheard,
    /// Its write: the fill wrote of the first four of five fragments, and the device ends no command. The client owes
    /// the fifth.
    Command,
}

/// One window close of C's detector behind the start of the wait: how C's detector reads A there, and the newest
/// status A's agent turned over, with the payload and metadata commands A's volume had out when A built it.
#[derive(Debug, Clone, Copy)]
struct Waited {
    stalled: u32,
    liveness: Option<Liveness>,
    hears: bool,
    status: Status,
    commands: u64,
}

/// The turns A is quiet ahead of its client's BEGIN: no request is live, no command is out and no count moves.
const QUIET: u32 = 20;

/// The window closes of C's detector a wait is watched for.
const WAITED: usize = 8;

/// A serves the warm volume beside C's agent. Once A was quiet for [`QUIET`] turns its client starts one upload, which
/// comes to wait as `waits` says, and with `read` the client then sends a GET of the upload's key, which A parks
/// behind the upload. Returns the [`WAITED`] closes of C's detector behind the turn on which A reached that state. As
/// in [`captured_under_watch`], C's agent turns first in each round, over the heartbeats of the round before. With
/// `every`, A's agent turns over statuses whose `pending` holds every live request beside the commands that are out.
///
/// # Panics
///
/// Where A is not serving at a watched close, or its counts of ended work moved since the wait began.
fn waited_under_watch(waits: Waits, read: bool, every: bool) -> Vec<Waited> {
    const LEN: u32 = 5 * FRAGMENT_LEN;
    let fragment = [0x5a; FRAGMENT_LEN as usize];
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let bodied = || storage_bodied(65, LEN as usize);
    SOURCES.set(4);
    staged_over_on(volume, own_holds(), bodied, |mut stage| {
        SOURCES.set(0);
        let (mut owner, mut standby) = agents(&store);
        standby.reading = Reading::Dead(Failure::Gray);
        let denying = Denying {
            store: stage.store.clone(),
            denies: waits == Waits::Room,
            writes: Rc::default(),
        };
        let mut duties = linked_duties_over(&stage, denying, records(), owner.link);
        let (quiet, waiting, ended) = (Cell::new(0), Cell::new(false), Cell::new(false));
        let receipted = Cell::new(false);
        let (mut upload, mut prepared, mut supplied, mut sent) = (None, false, 0, None);
        let mut counts = None;
        let mut newest = None::<(Status, u64)>;
        let mut closes = Vec::new();
        let (served, _) = stage.serve_until(
            |rounds, turn, _| {
                if quiet.get() < QUIET || ended.get() {
                    rounds.frozen.set(false);
                    return;
                }
                let Some(id) = upload else {
                    let mut client = rounds.client.borrow_mut();
                    let begun = client.put(
                        object_key(200),
                        CacheVersion(0),
                        turn * ROUND_US,
                        30_000_000,
                    );
                    upload = Some(begun.expect("premise: the client starts its PUT"));
                    drop(client);
                    let (would_block, loss) = match waits {
                        Waits::Grant => (100, 0),
                        Waits::Unheard => (0, 100),
                        _ => (0, 0),
                    };
                    rounds.fault_toward_client(Faults {
                        would_block,
                        loss,
                        ..Faults::default()
                    });
                    return;
                };
                if !matches!(waits, Waits::Prepare | Waits::Grant | Waits::Unheard) {
                    rounds.frozen.set(waits == Waits::Command);
                    let mut client = rounds.client.borrow_mut();
                    prepared = prepared || client.prepare(id, 0, LEN, 60_000).is_ok();
                    let fragments: &[u32] = match waits {
                        Waits::Data => &[0, 2],
                        Waits::Lost if !receipted.get() => &[0],
                        Waits::Lost | Waits::Command => &[0, 1, 2, 3],
                        _ => &[],
                    };
                    while let Some(&index) = fragments.get(supplied) {
                        if client.supply(id, index, &fragment).is_err() {
                            break;
                        }
                        supplied += 1;
                    }
                    let receipt = client.put_receipt(id);
                    receipted.set(receipt.is_some_and(|(_, base, _)| base == 1));
                    if waits == Waits::Lost && receipted.get() {
                        rounds.fault_toward_owner(Faults {
                            loss: 100,
                            ..Faults::default()
                        });
                    }
                    assert_eq!(client.put_outcome(id), None, "{waits:?}: the upload waits");
                }
                if read && waiting.get() && sent.is_none() {
                    sent = Some(rounds.get(200));
                }
            },
            |a: &mut TestOwner<'_>, now| {
                let exit = duties.turn(a, now);
                let (report, puts) = (a.volume_report(), a.put_report());
                let done = report.reads_done
                    + report.reads_failed
                    + report.writes_done
                    + report.writes_failed
                    + report.metadata_done
                    + report.metadata_failed;
                let out =
                    report.reads_submitted + report.writes_submitted + report.metadata_submitted
                        - done;
                let still = a.census().live() == 0 && out == 0 && counts == Some(done);
                if quiet.get() < QUIET {
                    counts = Some(done);
                    quiet.set(if still { quiet.get() + 1 } else { 0 });
                }
                let arrived = match waits {
                    Waits::Prepare | Waits::Grant | Waits::Unheard => puts.begun == 1,
                    Waits::Data | Waits::Lost => receipted.get(),
                    Waits::Room => puts.journal_waits == 1,
                    Waits::Command => report.writes_submitted > report.writes_done,
                };
                waiting.set(waiting.get() || arrived);
                let watched = waiting.get() && (!read || a.parked_count() == 1);
                let due = standby.agent.watch().deadline();
                standby.turn(now);
                if watched && due.is_some_and(|due| due <= now) {
                    let (status, commands) = newest.expect("A's agent turned over a status");
                    assert_eq!(status.phase, Phase::Serving);
                    assert_eq!((counts, a.answered()), (Some(done), 0), "nothing ended");
                    let watch = standby.agent.watch();
                    closes.push(Waited {
                        stalled: watch.stalled(a_host()).expect("C's detector tracks A"),
                        liveness: watch.liveness(a_host()),
                        hears: watch.hears(a_host(), now),
                        status,
                        commands,
                    });
                }
                let mut statuses: Vec<Status> = owner.link.status.take().into_iter().collect();
                if every {
                    let live = u64::from(a.census().live());
                    (statuses.iter_mut()).for_each(|status| status.pending = out + live);
                }
                newest = statuses.last().map(|status| (*status, out)).or(newest);
                let out = owner.agent.turn(
                    now,
                    Inputs {
                        statuses: &statuses,
                        clock: clock(now),
                        ..Inputs::NONE
                    },
                );
                deliver(&out, owner.link);
                (standby.inbound.borrow_mut()).extend(beats_to(&out, c_host()));
                ended.set(closes.len() == WAITED);
                exit.or(ended.get().then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        closes
    })
}

/// What C's detector read of A at each of `closes`: the stalled windows, the liveness and whether C vouches for A.
fn readings(closes: &[Waited]) -> Vec<(u32, Option<Liveness>, bool)> {
    (closes.iter())
        .map(|close| (close.stalled, close.liveness, close.hears))
        .collect()
}

/// C's readings of an owner whose work does not stand still.
const ALIVE: [(u32, Option<Liveness>, bool); WAITED] = [(0, Some(Liveness::Alive), true); WAITED];

/// A client starts an upload at a quiet owner and sends nothing more. The owner has no work of its own open, and its
/// counts stand still because its client is silent. C's detector counts no stalled window of A, reads A alive and
/// vouches for it at every close of the wait.
#[test]
fn a_put_that_waits_on_its_client_alone_reads_no_stall_at_the_standby() {
    assert_eq!(
        readings(&waited_under_watch(Waits::Prepare, false, false)),
        ALIVE,
        "an owner that waits on a client reads alive at its standby"
    );
}

/// The same owner once its fill took the data the client sent: the first fragment is taken, the second never came, and
/// the third stands in the lane behind it. No fragment is left for the fill to take and no write of it is out, so the
/// upload waits on its client alone.
#[test]
fn a_put_that_lacks_a_fragment_of_its_client_reads_no_stall_at_the_standby() {
    assert_eq!(
        readings(&waited_under_watch(Waits::Data, false, false)),
        ALIVE,
        "an owner that waits on a client's data reads alive at its standby"
    );
}

/// A GET of the key such an upload fills parks behind it. It waits for what the upload waits for, its client, and it
/// is no open work of the owner either.
#[test]
fn a_get_parked_behind_a_put_that_waits_on_its_client_reads_no_stall_at_the_standby() {
    assert_eq!(
        readings(&waited_under_watch(Waits::Data, true, false)),
        ALIVE,
        "an owner whose read waits for a client's upload reads alive at its standby"
    );
}

/// The control: A's agent turns over statuses whose `pending` holds every live request, the upload that waits on its
/// client among them. C's detector then counts the windows of the wait as stalled, and C no longer vouches for A.
#[test]
fn the_control_whose_statuses_count_every_live_request_reads_a_client_s_silence_as_a_stall() {
    let read = readings(&waited_under_watch(Waits::Prepare, false, true));
    assert!(
        (read.iter()).any(|&(stalled, _, hears)| stalled >= 3 && !hears),
        "the control reads a stall of an owner that waits on its client: {read:?}"
    );
}

/// A limit of the count. A's receive path loses every frame behind an upload's first fragment, while the client goes
/// on sending, or A's send path loses the grant behind a transport that took it. In both A holds what it holds where a
/// client fell silent, so it cannot tell them apart, and C reads it alive for as long as the upload lives, which is to
/// the deadline its BEGIN named at the most.
#[test]
fn an_owner_that_loses_an_upload_s_frames_reads_as_one_whose_client_is_silent() {
    let read = [Waits::Lost, Waits::Unheard]
        .map(|waits| readings(&waited_under_watch(waits, false, false)));
    assert_eq!(
        read,
        [ALIVE, ALIVE],
        "the owner publishes no open work of its own"
    );
}

/// An upload that waits for room in the journal, one whose grant A has yet to send and one whose write the device does
/// not end are A's own open work, and so is a GET parked behind the last. Each status counts the request beside the
/// commands that are out. C's detector counts each window of the wait as stalled, but for the first where a heartbeat
/// from ahead of the wait falls in it, and holds A dead of the failure `Gray` at the close that makes `D`, the third.
/// It reads A alive at no later close and vouches for it at none.
#[test]
fn a_put_that_waits_for_room_or_for_its_write_reads_gray_at_the_standby() {
    for (waits, read) in [
        (Waits::Room, false),
        (Waits::Grant, false),
        (Waits::Command, false),
        (Waits::Command, true),
    ] {
        let closes = waited_under_watch(waits, read, false);
        let stalled: Vec<_> = closes.iter().map(|close| close.stalled).collect();
        let first = stalled[0];
        assert!(first <= 1, "{waits:?} {read}: {stalled:?}");
        let each: Vec<_> = (first..).take(WAITED).collect();
        assert_eq!(stalled, each, "{waits:?} {read}: each window stalls");
        for close in &closes[1..] {
            let (pending, commands) = (close.status.pending, close.commands);
            assert_eq!(commands > 0, waits == Waits::Command, "{waits:?} {read}");
            assert_eq!(
                pending,
                commands + 1 + u64::from(read),
                "{waits:?} {read}: the commands out, the upload and the GET behind it"
            );
        }
        for close in &closes {
            let (alive, below) = (close.liveness == Some(Liveness::Alive), close.stalled < 3);
            assert_eq!((alive, close.hears), (below, below), "{waits:?} {close:?}");
        }
        let third = closes.iter().find(|close| close.stalled == 3);
        let Some(Liveness::Dead(suspicion)) = third.and_then(|close| close.liveness) else {
            panic!("{waits:?} {read}: {third:?}");
        };
        assert_eq!(suspicion.failure, Failure::Gray, "{waits:?} {read}");
    }
}

/// Three owners are quiet, each with one upload that waits on its client, and A falls silent behind two heartbeats.
/// C stands by for all four. Each of the three goes on publishing the status a real owner in that state published, and
/// each window's probes read it gray. C counts A alone as a suspect of its own link, so it raises no repair demand and
/// names itself A's successor, and A's alone.
#[test]
fn a_standby_of_three_owners_that_wait_on_clients_still_succeeds_a_fourth_that_is_dead() {
    let waited = waited_under_watch(Waits::Prepare, false, false);
    let status = waited.last().expect("a watched close").status;
    let store = warm_volume_certified(0).0;
    let quiet = [(31, 4), (32, 5), (33, 6)];
    let placement: Vec<_> = (placement().into_iter())
        .chain(quiet.map(|(owner, partition)| (host(owner), Partition(partition))))
        .collect();
    let records: Vec<_> = [shard_now(&store)]
        .into_iter()
        .chain((1..).zip(quiet).map(|(shard, (owner, _))| {
            super::agent::tests::record(shard, owner, Some(c_host().get()))
        }))
        .collect();
    let mut owners: Vec<_> = (records.iter())
        .map(|record| (record, agent_among(record.owner, &records, &placement)))
        .collect();
    let mut standby = agent_among(c_host(), &records, &placement);
    let (mut named, mut demands) = (Vec::new(), Vec::new());
    for now in (1..=12).map(|window| window * H) {
        let beats: Vec<_> = (owners.iter_mut())
            .filter(|(record, _)| record.owner != a_host() || now <= 2 * H)
            .flat_map(|(record, agent)| {
                let status = Status {
                    shard: record.shard,
                    volume: record.active,
                    entry: None,
                    ..status
                };
                let inputs = Inputs {
                    statuses: &[status],
                    clock: clock(now),
                    ..Inputs::NONE
                };
                beats_to(&agent.turn(now, inputs), c_host())
            })
            .collect();
        let requests: Vec<_> = standby.watch().probes().collect();
        let votes: Vec<_> = (requests.into_iter())
            .flat_map(|request| {
                let failure = match request.suspect == a_host() {
                    true => Failure::Silent,
                    false => Failure::Gray,
                };
                [21, 22].map(|prober| answer(request, prober, c_host(), Reading::Dead(failure)))
            })
            .collect();
        let out = standby.turn(
            now,
            Inputs {
                statuses: &[Status::idle(shard(), volume_id(), run(3), Phase::Standby)],
                heartbeats: &slices(&beats),
                probes: &slices(&votes),
                clock: clock(now),
                ..Inputs::NONE
            },
        );
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        demands.extend(out.repair);
        named.extend(standby.watch().published().iter().map(|named| named.shard));
    }
    assert_eq!(
        demands,
        [],
        "three owners that are heard are no fault of C's link"
    );
    named.dedup();
    assert_eq!(named, [shard()], "the dead owner's shard alone");
}

#[path = "agent_rollout_grade_tests.rs"]
mod rollout_grade_tests;
