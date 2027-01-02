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
use super::recover_tests::{Identity, restarted_over};
use super::serve::loop_tests::{
    CLIENT_END, OWNER_END, ROUND_US, Rounds, Stage, TestOwner, staged_by, staged_over,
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
    RecoveryOutcome, RecoveryStatus, Refusal as ReportedRefusal, StoreClass,
    Withdrawal as ReportedWithdrawal, WriterId,
};
use crate::failover::restart::tests::{host as a_host, shard_now, volume_id};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Denial, State};
use crate::failover::sim::{Plane, host};
use crate::failover::takeover::tests::{
    c_host, c_pair, fence_owner, holder_of, instance_of, stored_c,
};
use crate::failover::withhold::W_US;
use crate::host::time_namespace::Source;
use crate::net::ownership::ActivatedEpoch;
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::AuthorityRefusal;
use crate::storage::EngineBudget;
use crate::storage::Operation;
use crate::storage::ServingClock;
use crate::storage::device::sim::{Media, Origin};
use crate::storage::gate_fixture::{
    Control, ReportPeriod, Ticking, Windowed, ZeroClock, arena_with, registry,
};
use crate::storage::page_coverage::FENCE_WAIT_US;
use crate::storage::store::dynamo::classify;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome as StoreOutcome, Store, Unavailable, Write,
};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage};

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
    let boot = super::agent::tests::boot_of(own);
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot, 1_000),
        watch_bounds(),
        keys(own),
        reporting(own, 3 * H),
    )
    .unwrap();
    resync(&mut agent, store, 0);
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

/// One turn of A's agent over the status A's link holds, then one of C's, with A's heartbeats delivered to C unless
/// `isolated`. Returns the report A's agent sealed in the turn.
fn exchange(owner: &mut Owner, standby: &mut Standby, now: u64, isolated: bool) -> Option<Vec<u8>> {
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
    out.report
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

/// One turn of `agent` at `now` that syncs the shard record `store` holds, with what it sent.
pub(super) fn resync(agent: &mut Agent, store: &Shared, now: u64) -> Outputs {
    let records = [shard_now(store)];
    let placement = placement();
    let out = agent.turn(
        now,
        Inputs {
            sync: Some(Synced {
                records: &records,
                directory: &directory(1, &placement),
            }),
            clock: clock(now),
            ..Inputs::NONE
        },
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    out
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

/// The serving clock of an owner under [`watch`]: the stage's round clock plus the microseconds the scene has
/// moved this clock alone.
struct Moved {
    rounds: Rc<Cell<u64>>,
    ahead: Rc<Cell<u64>>,
}

impl ServingClock for Moved {
    fn now_us(&self) -> Option<u64> {
        Some(self.rounds.get() + self.ahead.get())
    }
}

/// One owner on the stage, with every span in rounds. The anchor is the first round behind C's preempt where C
/// takes over, and the round behind the owner's twentieth turn where it does not.
#[derive(Clone, Copy)]
struct Scene {
    /// The Report period of the owner's authority; `None` leaves the double's, one round.
    period: Option<u64>,
    /// The serving window of the owner's authority; `None` leaves the stage's, whose end no scene reaches.
    window: Option<u64>,
    /// How far the owner's serving clock alone moves at the anchor.
    serving_moves: u64,
    /// How far the stage's clock moves at the anchor: the turn clock, the client's clock and the serving clock.
    stage_moves: u64,
    /// Whether A's heartbeats stop reaching C behind A's twentieth turn, as in [`isolated`], so C takes over.
    takeover: bool,
    /// How many rounds from the anchor on the owner's double delivers no completion of a reservation command.
    silent: u64,
}

/// An owner that C takes over, with a Report each round, no clock moved and every Report answered.
const TAKEN: Scene = Scene {
    period: None,
    window: None,
    serving_moves: 0,
    stage_moves: 0,
    takeover: true,
    silent: 0,
};

/// The rounds behind the anchor at which the stage stops a tenure that has not ended.
const WATCHED_ROUNDS: u64 = 400;

type Authority = (State, Option<AuthorityRefusal>, Option<Cause>);
type Entry = (
    Option<Phase>,
    Option<State>,
    Option<ReportedRefusal>,
    Option<ReportedWithdrawal>,
);

/// How one count of served reads stands to an earlier one; `None` where either report holds no count.
type Counted = Option<std::cmp::Ordering>;
const ROSE: Counted = Some(std::cmp::Ordering::Greater);
const STOOD: Counted = Some(std::cmp::Ordering::Equal);

/// What a scene read of its owner, from the anchor on where a field names no other span.
#[derive(Debug, PartialEq)]
struct Seen {
    exit: Exit,
    /// The authority in the turn ahead of the anchor.
    before: Authority,
    /// The authority in each turn the owner took, as each reading with the turns in a row that read it.
    turns: Vec<(Authority, u64)>,
    /// The shard's entry in each report A's agent sealed, and how its count of served reads stands to the count of
    /// the report before it.
    sealed: Vec<(Entry, Counted)>,
    /// Whether A's agent read its host healthy at every turn of the tenure.
    healthy: bool,
    nominations: usize,
    /// Whether the owner's device accepted a read in the poll of a turn that reads [`SERVES`].
    reads: bool,
    /// Whether it accepted a read, or refused a medium submit, at any other time: in the poll of a turn that reads a
    /// refusal or a withdrawal, or behind the last poll.
    refused_reads: bool,
    /// The owner's Reports that the double took.
    reports: usize,
    /// Whether a datagram that the owner sent behind the preempt reached the client.
    replies: bool,
    /// The outcome of each GET issued behind the preempt, and the objects that both tenures served behind it with the
    /// bytes of the retained set.
    behind: Vec<Option<Fetched>>,
    both: Vec<u8>,
    /// The GETs of the whole tenure that ended with an outcome other than [`Fetched::Complete`].
    failed: Vec<Fetched>,
}

/// Runs the stage's owner through the production serving loop and duties beside its own agent and C's, over a warm
/// certified volume, and stops a tenure that stands [`WATCHED_ROUNDS`] behind the anchor.
fn watch(scene: Scene) -> Seen {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let settings = (
        (scene.period).map(|rounds| ReportPeriod::of(rounds * ROUND_US)),
        (scene.window).map(|rounds| Windowed::of(rounds * ROUND_US)),
    );
    staged_over(volume, |mut stage| {
        let ahead = Rc::new(Cell::new(0));
        let clock = Moved {
            rounds: Rc::clone(&stage.rounds.now),
            ahead: Rc::clone(&ahead),
        };
        (stage.owner.as_mut().expect("the stage's owner")).set_serving_clock(Box::new(clock));
        let (registry, media) = (stage.registry.clone(), stage.media.clone());
        let holder = (registry.borrow().entries.iter())
            .find_map(|entry| entry.holder.then_some(entry.pair))
            .expect("the owner's pair holds the table");
        let (mut owner, mut standby) = agents(&store);
        // `Periods::new` holds the duties' periods to the window that the scene caps (POLL-WITHIN-WINDOW), as a host's
        // configuration holds them to the owner's own window. A scene that caps none builds them under the double's
        // `u64::MAX`, which is no window of an owner's start. C's authority and duties are built under the double's own
        // period and window.
        let mut duties = linked_duties(&stage, records(), owner.link);
        drop(settings);
        let (turns, round_now) = (Cell::new(0), Cell::new(0));
        let anchor = Cell::new(None::<(u64, usize, usize)>);
        // The reads that the owner's device accepted up to the newest poll, beside those with the medium submits that
        // it refused, and both counts for the polls whose turn reads `SERVES`. C's device counts its own.
        let device = stage.rounds.control.clone();
        let submits = || {
            let reads = device.accepted(Operation::Read);
            let refused = device.refused(Origin::Model) + device.refused(Origin::Script);
            (reads, reads + refused)
        };
        let (polled, open) = (Cell::new((0, 0)), Cell::new((0, 0)));
        let since = || anchor.get().map(|(at, ..)| round_now.get() - at);
        let succeeded = RefCell::new(None::<Succeeded>);
        let ledger = RefCell::new(Ledger::default());
        let mut before = SERVES;
        let mut read = Vec::<(Authority, u64)>::new();
        let (mut sealed, mut counted) = (Vec::new(), None);
        let (mut reader, mut writer) = (Reader::default(), None);
        let mut healthy = true;
        let (served, _) = stage.serve_until(
            |rounds, round, stop| {
                let preempted = succeeded.borrow().is_some();
                ledger.borrow_mut().step(rounds, preempted);
                round_now.set(round);
                let reached = preempted || (!scene.takeover && turns.get() >= 20);
                if reached && anchor.get().is_none() {
                    let mut table = registry.borrow_mut();
                    anchor.set(Some((round, submits().1, table.reports_by(holder))));
                    polled.set(submits());
                    table.silent = (scene.silent > 0).then_some(holder);
                    rounds
                        .skip
                        .set(rounds.skip.get() + scene.stage_moves * ROUND_US);
                    ahead.set(scene.serving_moves * ROUND_US);
                }
                if since() == Some(scene.silent) {
                    registry.borrow_mut().silent = None;
                }
                if since().is_some_and(|since| since >= WATCHED_ROUNDS) {
                    stop.store(true, Ordering::Release);
                }
            },
            |a: &mut TestOwner<'_>, now| {
                turns.set(turns.get() + 1);
                let report = a.authority_report();
                let reading = (report.state, report.refusal, report.withdrawal);
                let (reads, tried) = submits();
                let (read_before, tried_before) = polled.replace((reads, tried));
                if since().is_some() && reading == SERVES {
                    let (open_reads, open_tried) = open.get();
                    open.set((
                        open_reads + reads - read_before,
                        open_tried + tried - tried_before,
                    ));
                }
                let exit = duties.turn(a, now);
                let isolated = scene.takeover && turns.get() > 20;
                let bytes = exchange(&mut owner, &mut standby, now, isolated);
                healthy &= owner.agent.healthy(now);
                let entry = bytes.map(|bytes| {
                    let (entry, served) = entry_of(&mut reader, &mut writer, &bytes);
                    let before = std::mem::replace(&mut counted, served);
                    (
                        entry,
                        served.zip(before).map(|(now, before)| now.cmp(&before)),
                    )
                });
                match since() {
                    None => before = reading,
                    Some(since) => {
                        match read.last_mut() {
                            Some((last, turns)) if *last == reading => *turns += 1,
                            _ => read.push((reading, 1)),
                        }
                        sealed.extend(entry);
                        // The drain behind the last turn waits for the Reports that a silent double keeps.
                        if exit.is_some() || since >= WATCHED_ROUNDS {
                            registry.borrow_mut().silent = None;
                        }
                    }
                }
                if scene.takeover && succeeded.borrow().is_none() && standby.nominations.get() > 0 {
                    fence_owner(&store);
                    let taken = succeed(&store, &media, &registry, &mut standby);
                    *succeeded.borrow_mut() = Some(taken);
                }
                exit
            },
        );
        assert!(served.teardown.is_ok(), "the owner drained and shut down");
        let mut ledger = ledger.into_inner();
        for _ in 0..DRAIN_ROUNDS {
            stage.rounds.round();
            ledger.collect(&stage.rounds);
        }
        let (_, tried, reports) = anchor.get().expect("the tenure reached its anchor");
        let table = registry.borrow();
        let c_served = succeeded.into_inner().map_or(Vec::new(), |taken| {
            assert_eq!(taken.exit, Exit::Stopped, "C serves to its stop");
            taken.served
        });
        let behind: Vec<_> = (ledger.asked.iter()).filter(|asked| asked.after).collect();
        Seen {
            exit: served.exit,
            before,
            turns: read,
            sealed,
            healthy,
            nominations: standby.nominations.get(),
            reads: open.get().0 > 0,
            refused_reads: submits().1 - tried > open.get().1,
            reports: table.reports_by(holder) - reports,
            replies: (ledger.fence)
                .is_some_and(|fence| stage.rounds.delivered_since(CLIENT_END, fence) > 0),
            behind: behind.iter().map(|asked| asked.outcome).collect(),
            both: (behind.iter())
                .filter(|asked| {
                    let body = retained(asked.n);
                    let whole = asked.outcome == Some(Fetched::Complete) && asked.bytes == body;
                    whole && c_served.contains(&(asked.n, Some(body)))
                })
                .map(|asked| asked.n)
                .collect(),
            failed: (ledger.asked.iter())
                .filter_map(|asked| asked.outcome)
                .filter(|outcome| *outcome != Fetched::Complete)
                .collect(),
        }
    })
}

/// The entry of the shard's active volume in the report `bytes` that the owner's agent seals, with its count of served
/// reads. `reader` reads every report of the walk, so it refuses one that it took before, and `writer` holds the host
/// and the boot of the walk's first report, so a report that another writer of the host seals fails here.
fn entry_of(
    reader: &mut Reader,
    writer: &mut Option<WriterId>,
    bytes: &[u8],
) -> (Entry, Option<u64>) {
    let report = reader.accept(bytes, reader_key).unwrap();
    assert_eq!(report.writer.host, a_host());
    assert_eq!(
        report.writer,
        *writer.get_or_insert(report.writer),
        "one writer seals every report of a walk"
    );
    let entry = (report.entries.iter())
        .find(|entry| (entry.shard, entry.volume) == (shard(), volume_id()))
        .expect("the report holds the active volume's entry");
    let words = (entry.phase, entry.serving, entry.refusal, entry.withdrawal);
    (words, entry.served)
}

const SERVES: Authority = (State::Serving, None, None);
const TIMED_OUT: Authority = (State::Serving, Some(AuthorityRefusal::ReportTimeout), None);
const EXPIRED: Authority = (
    State::Serving,
    Some(AuthorityRefusal::Admission(Denial::WindowExpired)),
    None,
);
const WITHDRAWN: Authority = (
    State::Withdrawn,
    Some(AuthorityRefusal::ForeignHigher),
    Some(Cause::RecordedHolder),
);

const fn sealed_serving(refusal: Option<ReportedRefusal>) -> Entry {
    (Some(Phase::Serving), Some(State::Serving), refusal, None)
}

/// Which of the Report, the serving window and the shard record ends an owner's serving. A Report certified behind
/// C's preempt names C's pair and withdraws the owner. The window ends one window behind the submission of the last
/// Report that was certified, and from then on the owner refuses its reads and keeps its tenure. The record, which
/// the duties view, deposes it where C took over. So an unanswered Report or an ended window deposes nobody: with
/// no takeover the owner serves again once a Report is certified, and stands to its stop where none is.
///
/// Every scene reads the health bit true at every turn, so none shows that the bit can move. The double answers from
/// a modeled table and is no evidence of a device.
#[test]
fn an_unanswered_report_or_an_ended_window_refuses_an_owner_s_reads_and_deposes_nobody() {
    let serves_on = || Seen {
        exit: Exit::Deposed,
        before: SERVES,
        turns: vec![(SERVES, 21)],
        sealed: vec![(sealed_serving(None), ROSE)],
        healthy: true,
        nominations: 3,
        reads: true,
        refused_reads: false,
        reports: 0,
        replies: true,
        behind: vec![Some(Fetched::Complete)],
        both: vec![3],
        failed: Vec::new(),
    };
    let withdraws = || Seen {
        turns: vec![(WITHDRAWN, 21)],
        sealed: vec![(
            (
                Some(Phase::Withdrawn),
                Some(State::Withdrawn),
                Some(ReportedRefusal::ForeignHigher),
                Some(ReportedWithdrawal::RecordedHolder),
            ),
            ROSE,
        )],
        reads: false,
        replies: false,
        behind: vec![None],
        both: Vec::new(),
        ..serves_on()
    };
    // A Report each thousand rounds leaves none due between the preempt and the deposition.
    let between = Scene {
        period: Some(1_000),
        ..TAKEN
    };
    let (short, wide) = (Some(50), Some(1_100));

    // The next Report withdraws the owner; with none due it serves on, and both tenures serve object 3.
    assert_eq!(watch(between), serves_on());
    assert_eq!(watch(TAKEN), withdraws());
    let window = short;
    assert_eq!(watch(Scene { window, ..TAKEN }), withdraws());
    let window = wide;
    let between_wide = Scene { window, ..between };
    assert_eq!(watch(between_wide), serves_on());
    let serving_moves = 200;
    let inside = Scene {
        serving_moves,
        ..between_wide
    };
    assert_eq!(watch(inside), serves_on());

    // A serving clock past the period makes a Report due, which is certified a turn on. In the one poll until then
    // the owner submits a read, whose reply its withdrawal denies, and behind that poll its device takes no read and
    // refuses no medium submit; an ended window refuses the read as well.
    let serving_moves = 1_200;
    let past = |scene| Scene {
        serving_moves,
        ..scene
    };
    let open_a_turn = Seen {
        turns: vec![(SERVES, 1), (WITHDRAWN, 20)],
        reads: true,
        reports: 1,
        ..withdraws()
    };
    assert_eq!(watch(past(between)), open_a_turn);
    let expired_a_turn = Seen {
        turns: vec![(EXPIRED, 1), (WITHDRAWN, 20)],
        reports: 1,
        ..withdraws()
    };
    assert_eq!(watch(past(between_wide)), expired_a_turn);

    // The stage's clock brings the duties' view on with it, so the record deposes the owner in its second turn.
    let stage_moves = 1_200;
    let past_whole = |scene| Scene {
        stage_moves,
        ..scene
    };
    let deposed_at_once = |reading, refusal, reads| Seen {
        turns: vec![(reading, 1), (WITHDRAWN, 1)],
        sealed: vec![(sealed_serving(refusal), ROSE)],
        nominations: 2,
        reads,
        reports: 1,
        ..withdraws()
    };
    // Whether the open turn sends the client a datagram is not held: the client's and the owner's timers moved too.
    let seen = Seen {
        replies: false,
        ..watch(past_whole(between))
    };
    assert_eq!(seen, deposed_at_once(SERVES, None, true));
    let refusal = Some(ReportedRefusal::Admission);
    let seen = watch(past_whole(between_wide));
    assert_eq!(seen, deposed_at_once(EXPIRED, refusal, false));

    // Past the pending Report's deadline and the window's end the refusal names the Report.
    let (window, serving_moves) = (short, 200);
    let late = Scene {
        window,
        serving_moves,
        ..TAKEN
    };
    let timed_out_a_turn = Seen {
        turns: vec![(TIMED_OUT, 1), (WITHDRAWN, 20)],
        reports: 1,
        ..withdraws()
    };
    assert_eq!(watch(late), timed_out_a_turn);

    // No Report is certified behind the preempt, so none withdraws the owner. `Machine::renew` puts the window's
    // end one window behind the last certified Report's submission, two rounds ahead of the anchor, and a Report
    // past its deadline moves it nowhere. A serving clock 40 rounds on reads that end ahead of the owner's
    // deposition and an unmoved one does not: the window's end, and not that deadline, decides whether the owner
    // refuses ahead of it.
    let silent = u64::MAX;
    let unanswered = |scene| Scene { silent, ..scene };
    let timed_out = Some(ReportedRefusal::ReportTimeout);
    let (window, serving_moves) = (short, 40);
    let ends_ahead = Seen {
        turns: vec![(SERVES, 8), (TIMED_OUT, 13)],
        sealed: vec![(sealed_serving(timed_out), ROSE)],
        reports: 1,
        ..serves_on()
    };
    let near = Scene {
        window,
        serving_moves,
        ..TAKEN
    };
    assert_eq!(watch(unanswered(near)), ends_ahead);
    let outlasts = Seen {
        reports: 1,
        ..serves_on()
    };
    let seen = watch(unanswered(Scene { window, ..TAKEN }));
    assert_eq!(seen, outlasts);
    // The scene of `expired_a_turn` with its Report unanswered: refused at every turn and withdrawn at none.
    let never_withdrawn = Seen {
        turns: vec![(EXPIRED, 2), (TIMED_OUT, 19)],
        sealed: vec![(sealed_serving(timed_out), ROSE)],
        reads: false,
        reports: 1,
        replies: false,
        behind: vec![None],
        both: Vec::new(),
        ..serves_on()
    };
    let seen = watch(unanswered(past(between_wide)));
    assert_eq!(seen, never_withdrawn);

    // Nobody takes over, and each owner stands to its stop.
    let window = short;
    let kept = Scene {
        window,
        takeover: false,
        ..TAKEN
    };
    let stands = || Seen {
        exit: Exit::Stopped,
        turns: vec![(SERVES, 401)],
        sealed: vec![(sealed_serving(None), ROSE); 13],
        nominations: 0,
        reports: 401,
        replies: false,
        behind: Vec::new(),
        both: Vec::new(),
        ..serves_on()
    };
    assert_eq!(watch(kept), stands());
    // The first report in the refusal counts the reads ahead of it, and behind that report the count stands still.
    let refusing = |counted| (sealed_serving(timed_out), counted);
    let (open, silent) = ((sealed_serving(None), ROSE), 100);
    let answered_again = Seen {
        turns: vec![(SERVES, 48), (TIMED_OUT, 53), (SERVES, 300)],
        sealed: [&[open, refusing(ROSE), refusing(STOOD)][..], &[open; 10]].concat(),
        reports: 302,
        // The client asks for one object at a time, so one GET meets the refusal; its answer waits for the window.
        failed: vec![Fetched::Failed(crate::net::Status::OwnerUnavailable)],
        ..stands()
    };
    assert_eq!(watch(Scene { silent, ..kept }), answered_again);
    let refuses_to_its_stop = Seen {
        turns: vec![(SERVES, 48), (TIMED_OUT, 353)],
        sealed: [&[open, refusing(ROSE)][..], &[refusing(STOOD); 11]].concat(),
        reports: 1,
        ..stands()
    };
    assert_eq!(watch(unanswered(kept)), refuses_to_its_stop);
    let far = Scene {
        takeover: false,
        ..between
    };
    let one_report = Seen {
        reports: 1,
        ..stands()
    };
    assert_eq!(watch(past(far)), one_report);
    let reopened = Seen {
        turns: vec![(EXPIRED, 1), (SERVES, 400)],
        reports: 1,
        ..stands()
    };
    // Whether a GET falls into the one refused turn is not held.
    let window = wide;
    let seen = Seen {
        failed: Vec::new(),
        ..watch(past(Scene { window, ..far }))
    };
    assert_eq!(seen, reopened);
}

#[path = "agent_rollout_grade_tests.rs"]
mod rollout_grade_tests;
