//! The test checks the detach fence by sending client GETs to the displaced tenure after the generation flip.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{Events, Listing, view_duties};
use crate::failover::bounds::Bounds;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::records::{
    AttachmentEvent, CreationSource, ERA, EventKind, Lineage, ShardRecord, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::{host, own, shard_now, volume_id};
use crate::failover::serving::{Cause, State};
use crate::failover::takeover::tests::{
    c_host, c_pair, fence_owner, holder_of, stored_c, takeover_of,
};
use crate::failover::withhold::W_US;
use crate::host::duties::Open;
use crate::host::duties::tests::TEST_VIEW_US;
use crate::host::fencer_tests::fencer_of;
use crate::host::recover::{Role, Sources, recover};
use crate::host::recover_tests::{own_holds, reached_over, tenure};
use crate::host::serve::loop_tests::{ROUND_US, Rounds, Stage, staged, staged_by};
use crate::host::serve::tests::{host_over, warm_volume};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Inputs};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::device::sim::{Fault, Media};
use crate::storage::gate_fixture::{Control, Ticking, arena_with, limits};
use crate::storage::page_coverage::{Interval, Progress};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::{layout, object_key, storage};
use crate::storage::{CacheVersion, DeviceStatus};

const DETACHED: u16 = (0x3 << 9) | (0x70 << 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Answered,
    Unavailable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    hits: u64,
    last_hit: Option<u64>,
    exposed: usize,
    misses: u64,
    first_miss: Option<u64>,
    others: u64,
    withheld: Option<u64>,
    ended: Option<(u64, Exit)>,
    cause: Option<Cause>,
    views: usize,
}

fn flip(store: &Shared) {
    let mut reconciler = store_client(store);
    let volume = VolumeId::new("vol-a1").unwrap();
    let record = VolumeRecord {
        volume,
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
    reconciler.create(Key::Volume(volume), record).unwrap();
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let spared = ShardRecord {
        spare: Some((volume, host())),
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

/// For a GET sent at or after `point`, `row.exposed` counts each response byte the client collects, with or without
/// an outcome. The pending buffer preserves the full response, so a completed pre-`point` GET can initialize
/// `expected` and a later hit requires an exact match.
fn pump(
    rounds: &Rounds<'_>,
    now: u64,
    point: Option<u64>,
    (pending, expected): (&RefCell<Pending>, &RefCell<Option<Vec<u8>>>),
    row: &RefCell<Row>,
) {
    let mut held = pending.borrow_mut();
    let done = held.as_mut().and_then(|(id, sent, bytes)| {
        let before = bytes.len();
        let outcome = rounds.fetched(*id, bytes);
        if point.is_some_and(|at| *sent >= at) {
            row.borrow_mut().exposed += bytes.len() - before;
        }
        outcome.map(|outcome| (*sent, outcome, core::mem::take(bytes)))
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
        }
        (Some(at), Fetched::Missing) => {
            row.misses += 1;
            row.first_miss.get_or_insert(now - at);
        }
        (Some(_), _) => {
            row.others += 1;
        }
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

fn displaced_under(
    detached: bool,
    phase: u64,
    reads: Reads,
    jump: (u64, u64),
    horizon: u64,
) -> Row {
    let row = RefCell::new(Row::default());
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let store = stage.store.clone();
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let flipped = Cell::new(None::<u64>);
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut base, mut due, mut turns, mut viewed) = (None, None, 0_u64, 0);
        let before = shard_now(&stage.store).generation.get();
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if let Some(at) = flipped.get() {
                    if jump.0 > 0 && turn % jump.0 == 0 {
                        rounds.skip.set(rounds.skip.get() + jump.1);
                    }
                    if turn * ROUND_US + rounds.skip.get() >= at + horizon {
                        stop.store(true, Ordering::Release);
                    }
                }
                let now = turn * ROUND_US + rounds.skip.get();
                if detached && flipped.get().is_some() {
                    for command in rounds.control.held() {
                        if !command.moved && !command.posted {
                            let status = DeviceStatus::Nvme(DETACHED);
                            let _ = rounds
                                .control
                                .try_fault(command.token, Fault::Status(status));
                        }
                    }
                }
                pump(rounds, now, flipped.get(), (&pending, &expected), &row);
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |owner, now| {
                turns += 1;
                last.set(now);
                if flipped.get().is_none() && duties.open == Open::Opened {
                    let seen = views.borrow().len();
                    let base = *base.get_or_insert(seen);
                    if due.is_none() && seen >= base + 3 {
                        due = Some(turns + phase);
                    }
                    if due == Some(turns) {
                        let known = expected.borrow().as_ref().map(Vec::len);
                        assert!(known.is_some_and(|len| len > 0), "premise: a GET's bytes");
                        assert_eq!(owner.authority_report().state, State::Serving);
                        flip(&store);
                        flipped.set(Some(now));
                        fail.set(reads == Reads::Unavailable);
                        viewed = seen;
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some(at) = flipped.get() {
                    let mut row = row.borrow_mut();
                    if owner.authority_report().withheld {
                        row.withheld.get_or_insert(now - at);
                    }
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    row.views = views.borrow().len() - viewed;
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
                    }
                }
                exit
            },
        );
        let at = flipped.get().expect("the flip committed");
        let now = stage.rounds.now.get();
        pump(&stage.rounds, now, Some(at), (&pending, &expected), &row);
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        assert_eq!(shard_now(&stage.store).generation.get(), before + 1);
    });
    row.into_inner()
}

fn slow_reports<R>(period: u64, body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    let (store, media) = warm_volume();
    let recovered = store.clone();
    staged_by(
        (own_holds(), own(), false),
        (store, media),
        (|| storage(1), 0),
        move |disk, arena, fencing_clock, serving| {
            let limits = limits();
            let timeout = limits.report_timeout();
            let bounds = Bounds::new(limits.registrants(), 1, 4 * period, timeout, period, 0);
            let inputs = Inputs::new(shard(), holder_of(host()), bounds.unwrap(), limits, 4);
            let log = fresh_tests::Log::default();
            let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
            let fencer = fencer_of(disk, own(), arena, fencing_clock);
            let mut attempts = RecoveryStatus::NO_ATTEMPT;
            tenure(recover(
                (&HostGate::qualified(), &Source::INITIAL),
                (Role::Restart, reached_over(&recovered)),
                (&inputs.unwrap(), &[]),
                Sources {
                    client: &mut store_client(&recovered),
                    local: &mut local,
                    plane: &mut fresh_tests::plane(),
                    refusals: &mut Refusals::default(),
                },
                fencer,
                serving,
                (&mut attempts, 0),
            ))
        },
        body,
    )
}

/// `succeed` returns only after `fence_owner` has marked A and C acknowledges the INVALIDATE for object 1 across the
/// full cache-version range.
fn succeed(store: &Shared, registry: &Control, media: &Media) {
    fence_owner(store);
    let (disk, _control) = host_over(registry, media, c_pair());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let mut client = store_client(store);
    let done = takeover_of(store, c_host()).run(&mut client, &stored_c(), &mut fencer);
    let mut fencing = done.expect("C's takeover").into_parts().fencing;
    let entry = (
        object_key(1),
        Interval::new(CacheVersion(0), CacheVersion(u64::MAX)).unwrap(),
    );
    let mut progress = Progress::Unresolved;
    for _ in 0..4 {
        progress = fencing
            .cover_page(&mut client, &[entry])
            .expect("C's page write");
        if progress == Progress::Done {
            break;
        }
    }
    assert_eq!(progress, Progress::Done, "premise: C's INVALIDATE");
}

const JUMP: (u64, u64) = (30, 400_000);
const VIEW_ROUNDS: u64 = TEST_VIEW_US / ROUND_US;

/// A `Live` Report-basis tenure serves a client's GETs through the production duties while the shard record flips
/// to the next generation on another volume. The `detached` case models loss of access to the displaced volume from
/// the generation flip onward. The attached case verifies that the displaced tenure can serve a GET under the same
/// conditions.
#[test]
fn a_displaced_tenure_behind_a_settled_detach_returns_no_byte_behind_the_flip() {
    let cases = [
        (Reads::Answered, 0, (0, 0), 20 * TEST_VIEW_US),
        (Reads::Unavailable, 0, JUMP, 3 * W_US),
        (Reads::Unavailable, VIEW_ROUNDS / 2, JUMP, 3 * W_US),
    ];
    for (reads, phase, jump, horizon) in cases {
        let attached = displaced_under(false, phase, reads, jump, horizon);
        println!("ROW attached {reads:?} phase={phase} {attached:?}");
        assert!(
            attached.hits > 0,
            "{reads:?} phase {phase}: the plant reads no byte: {attached:?}"
        );
        let fenced = displaced_under(true, phase, reads, jump, horizon);
        println!("ROW detached {reads:?} phase={phase} {fenced:?}");
        assert_eq!(
            (fenced.hits, fenced.last_hit, fenced.exposed),
            (0, None, 0),
            "{reads:?} phase {phase}: {fenced:?}"
        );
        assert!(
            fenced.misses + fenced.others > 0,
            "{reads:?} phase {phase}: no GET behind the flip: {fenced:?}"
        );
    }
}

fn released(phase: u64, detached: bool, period: u64) -> Row {
    let row = RefCell::new(Row::default());
    slow_reports(period, |mut stage| {
        stage.rounds.frozen.set(true);
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let (store, registry, media) = (
            stage.store.clone(),
            stage.registry.clone(),
            stage.media.clone(),
        );
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let taken = Cell::new(None::<u64>);
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut age, mut due, mut turns, mut viewed) = (None::<u64>, None, 0_u64, 0);
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let now = turn * ROUND_US + rounds.skip.get();
                if taken.get().is_some_and(|at| now >= at + 4 * period) {
                    stop.store(true, Ordering::Release);
                }
                if detached && taken.get().is_some() {
                    for command in rounds.control.held() {
                        if !command.moved && !command.posted {
                            let status = DeviceStatus::Nvme(DETACHED);
                            let _ = rounds
                                .control
                                .try_fault(command.token, Fault::Status(status));
                        }
                    }
                }
                rounds.control.tick(64);
                pump(rounds, now, taken.get(), (&pending, &expected), &row);
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |owner, now| {
                turns += 1;
                last.set(now);
                if taken.get().is_none() && duties.open == Open::Opened {
                    let current = owner.authority_report().report_age_us;
                    let renewed = age.zip(current).is_some_and(|(before, now)| now < before);
                    if due.is_none() && renewed && expected.borrow().is_some() {
                        due = Some(turns + phase);
                    }
                    age = current;
                    if due == Some(turns) {
                        assert_eq!(owner.authority_report().state, State::Serving);
                        succeed(&store, &registry, &media);
                        taken.set(Some(now));
                        registry.borrow_mut().entries.clear();
                        fail.set(true);
                        viewed = views.borrow().len();
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some(at) = taken.get() {
                    let mut row = row.borrow_mut();
                    row.views = views.borrow().len() - viewed;
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
                    }
                }
                exit
            },
        );
        let at = taken.get().expect("the takeover ran");
        let now = stage.rounds.now.get();
        pump(&stage.rounds, now, Some(at), (&pending, &expected), &row);
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        assert_eq!(shard_now(&stage.store).owner, c_host());
    });
    row.into_inner()
}

/// A Report-basis tenure serves GETs while the takeover fence marks it and its standby C takes over; C's
/// registration then leaves the emptied reservation table. In the `detached` case every device command of the
/// predecessor fails from the takeover on, as on a device the control plane no longer lists. The attached case
/// verifies that the predecessor serves a GET behind the takeover under the same conditions.
#[test]
fn a_predecessor_behind_the_takeover_fence_returns_no_byte_behind_the_successors_takeover() {
    for period in [5_000, 20_000] {
        let rounds = period / ROUND_US;
        for phase in [2, rounds / 2] {
            let attached = released(phase, false, period);
            println!("ROW takeover attached phase={phase} period={period} {attached:?}");
            assert!(
                attached.hits > 0,
                "phase {phase}: the plant reads no byte: {attached:?}"
            );
            let fenced = released(phase, true, period);
            println!("ROW takeover detached phase={phase} period={period} {fenced:?}");
            assert_eq!(
                (fenced.hits, fenced.last_hit, fenced.exposed),
                (0, None, 0),
                "phase {phase}: {fenced:?}"
            );
            assert!(
                fenced.misses + fenced.others > 0,
                "phase {phase}: no GET behind the takeover: {fenced:?}"
            );
        }
    }
}

/// When a GET sent behind the boundary is pending and `rounds.control.pending() > 0`, the link starts dropping every
/// new datagram toward the owner, including any acknowledgements the client sends for the GET's DATA. The GET
/// surfaces its DATA and remains pending after the final `pump`, and `row.exposed` counts its surfaced DATA exactly
/// once.
#[test]
fn a_get_behind_the_boundary_that_surfaces_data_and_no_outcome_counts_its_bytes_as_exposed() {
    use crate::net::link::Faults;
    let row = RefCell::new(Row::default());
    let pending: RefCell<Pending> = RefCell::new(None);
    staged(|mut stage| {
        let expected = RefCell::new(None::<Vec<u8>>);
        let (point, withheld) = (Cell::new(None::<u64>), Cell::new(false));
        let surfaced_at = Cell::new(None::<u64>);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let now = turn * ROUND_US + rounds.skip.get();
                let active = rounds.client.borrow().state() == SessionState::Active;
                if point.get().is_none() && active {
                    point.set(Some(now));
                }
                pump(rounds, now, point.get(), (&pending, &expected), &row);
                if !withheld.get() && pending.borrow().is_some() && rounds.control.pending() > 0 {
                    let losing = Faults {
                        loss: 100,
                        ..Faults::default()
                    };
                    rounds.fault_toward_owner(losing);
                    withheld.set(true);
                }
                let surfaced =
                    (pending.borrow().as_ref()).is_some_and(|(_, _, bytes)| !bytes.is_empty());
                if surfaced && surfaced_at.get().is_none() {
                    surfaced_at.set(Some(turn));
                }
                if surfaced_at.get().is_some_and(|at| turn >= at + 20) {
                    stop.store(true, Ordering::Release);
                }
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |_, _| None,
        );
        assert_eq!(served.exit, Exit::Stopped);
        let now = stage.rounds.now.get();
        pump(&stage.rounds, now, point.get(), (&pending, &expected), &row);
    });
    let row = row.into_inner();
    let held = pending.into_inner();
    let surfaced = held.as_ref().map_or(0, |(_, _, bytes)| bytes.len());
    assert!(
        surfaced > 0,
        "premise: the GET has DATA and no outcome: {held:?}"
    );
    assert_eq!(
        (row.hits, row.misses, row.others),
        (0, 0, 0),
        "premise: no GET behind the boundary has an outcome: {row:?}"
    );
    assert_eq!(
        row.exposed, surfaced,
        "the surfaced bytes count once: {row:?}"
    );
}
