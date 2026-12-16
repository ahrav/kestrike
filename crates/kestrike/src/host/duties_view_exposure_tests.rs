//! A `Live` Report-basis tenure of generation `g` serves a client's GETs through the production duties while the
//! shard record flips to generation `g + 1` on another volume. [`displaced`] sends sequential GETs for one
//! object. It counts a hit when the client sends the GET after the flip commits and receives the object's bytes.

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
use crate::failover::serving::{Cause, Event, State};
use crate::failover::takeover::tests::{c_host, c_pair, holder_of, stored_c, takeover_of};
use crate::failover::withhold::{LONE_WITHHOLDS, M_US, W_US};
use crate::host::duties::Open;
use crate::host::duties::tests::{Filling, TEST_VIEW_US, fill_step};
use crate::host::fencer_tests::fencer_of;
use crate::host::recover::{Role, Sources, recover};
use crate::host::recover_tests::{own_holds, reached_over, tenure};
use crate::host::serve::loop_tests::{ROUND_US, Rounds, Stage, staged, staged_by};
use crate::host::serve::tests::{host_over, warm_volume};
use crate::host::{Exit, HostGate, Inputs, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::device::sim::{Fault, Media};
use crate::storage::gate_fixture::{Control, Ticking, arena_with, limits};
use crate::storage::page_coverage::{Interval, Progress};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::{layout, object_key, storage};
use crate::storage::{CacheVersion, DeviceStatus};

/// `Reads` controls the outcome of the displaced tenure's record views after the flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Answered,
    Unavailable,
}

/// `Peers` controls the peer input the displaced tenure takes each turn after the flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Peers {
    /// The tenure takes zero peer inputs per turn.
    Silent,
    /// Each turn carries a peer's shard-record read sent at that turn.
    Reading,
    /// Each turn carries a peer read sent before the flip.
    Failing,
}

/// Each time field counts serving-clock microseconds from the flip's commit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    hits: u64,
    last_hit: Option<u64>,
    misses: u64,
    first_miss: Option<u64>,
    others: u64,
    withheld: Option<u64>,
    ended: Option<(u64, Exit)>,
    cause: Option<Cause>,
    filled: Option<(u64, bool)>,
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

/// A pending GET carries its request ID, send time, and bytes received so far.
type Pending = Option<(RequestId, u64, Vec<u8>)>;

/// A GET sent at or after `point` counts in `row`. Otherwise, the first complete GET supplies the `expected` bytes
/// for hit comparisons.
fn pump(
    rounds: &Rounds<'_>,
    now: u64,
    point: Option<u64>,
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

fn displaced(phase: u64, reads: Reads, peers: Peers, jump: (u64, u64), horizon: u64) -> Row {
    displaced_under((false, None), phase, reads, peers, jump, horizon)
}

/// `fill` sets the minimum delay from the flip's commit before the tenure starts a local FILL of object 9.
fn displaced_under(
    (lone, fill): (bool, Option<u64>),
    phase: u64,
    reads: Reads,
    peers: Peers,
    jump: (u64, u64),
    horizon: u64,
) -> Row {
    LONE_WITHHOLDS.set(lone);
    let row = RefCell::new(Row::default());
    staged(|mut stage| {
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let store = stage.store.clone();
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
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
                if let Some(at) = flipped.get() {
                    let read_at = match peers {
                        Peers::Silent => None,
                        Peers::Reading => Some(now),
                        Peers::Failing => Some(at.saturating_sub(1)),
                    };
                    if read_at.is_some() {
                        owner.authority_event(Event::Peer { read_at }, now);
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some(at) = flipped.get() {
                    let mut row = row.borrow_mut();
                    if owner.authority_report().withheld {
                        row.withheld.get_or_insert(now - at);
                    }
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    if row.filled.is_none() && fill.is_some_and(|after| now >= at + after) {
                        row.filled = fill_step(owner, storage, &mut filling, 9)
                            .map(|published| (now - at, published.is_ok()));
                    }
                    row.views = views.borrow().len() - viewed;
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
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
        assert_eq!(shard_now(&stage.store).generation.get(), before + 1);
    });
    LONE_WITHHOLDS.set(false);
    row.into_inner()
}

/// `slow_reports` stages a same-host restart of the warm volume whose authority reports every `period`
/// microseconds under a serving window of four periods.
fn slow_reports<R>(period: u64, body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    let (store, media) = warm_volume();
    let recovered = store.clone();
    staged_by(
        (own_holds(), own(), false),
        (store, media),
        (|| storage(1), 0),
        move |disk, arena, fencing_clock, serving| {
            let limits = limits();
            let bounds = Bounds::new(
                limits.registrants(),
                1,
                4 * period,
                limits.report_timeout(),
                period,
                0,
            )
            .unwrap();
            let inputs = Inputs::new(shard(), holder_of(host()), bounds, limits, 4).unwrap();
            let log = fresh_tests::Log::default();
            let mut local = fresh_tests::holding(&log, crate::failover::assignment_tests::record());
            let fencer = fencer_of(disk, own(), arena, fencing_clock);
            let mut attempts = RecoveryStatus::NO_ATTEMPT;
            tenure(recover(
                &HostGate::qualified(),
                (Role::Restart, reached_over(&recovered)),
                (&inputs, &[]),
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

/// `succeed` returns only after C acknowledges the INVALIDATE for object 1 across the full cache-version range.
fn succeed(store: &Shared, registry: &Control, media: &Media) {
    let (disk, _control) = host_over(registry, media, c_pair());
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let mut client = store_client(store);
    let done = takeover_of(store, c_host())
        .run(&mut client, &stored_c(), &mut fencer)
        .expect("C's takeover");
    let (_, _, _, mut fencing, _, _) = done.into_parts();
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

fn released(phase: u64, reads: Reads, release: bool, (period, pause): (u64, u64)) -> Row {
    let row = RefCell::new(Row::default());
    slow_reports(period, |mut stage| {
        stage.rounds.frozen.set(true);
        let paused = Cell::new(false);
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let (store, registry, media) = (
            stage.store.clone(),
            stage.registry.clone(),
            stage.media.clone(),
        );
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let taken = Cell::new(None::<u64>);
        let conflict = Cell::new(false);
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut age, mut due, mut turns, mut viewed) = (None::<u64>, None, 0_u64, 0);
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if taken.get().is_some() && !paused.replace(true) {
                    rounds.skip.set(rounds.skip.get() + pause);
                }
                let now = turn * ROUND_US + rounds.skip.get();
                if taken.get().is_some_and(|at| now >= at + pause + 4 * period) {
                    stop.store(true, Ordering::Release);
                }
                if conflict.get() {
                    for command in rounds.control.held() {
                        if !command.moved && !command.posted {
                            let status = DeviceStatus::Nvme(0x83 << 1);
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
                        conflict.set(!release);
                        if release {
                            registry.borrow_mut().entries.clear();
                        }
                        fail.set(reads == Reads::Unavailable);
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
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        assert_eq!(shard_now(&stage.store).owner, c_host());
    });
    row.into_inner()
}

const JUMP: (u64, u64) = (30, 400_000);
const VIEW_ROUNDS: u64 = TEST_VIEW_US / ROUND_US;

#[test]
fn a_displaced_tenure_whose_views_are_answered_returns_bytes_until_its_next_view() {
    let phases = [0, VIEW_ROUNDS / 3, 2 * VIEW_ROUNDS / 3, VIEW_ROUNDS - 1];
    let rows = phases.map(|phase| {
        let horizon = 20 * TEST_VIEW_US;
        let row = displaced(phase, Reads::Answered, Peers::Silent, (0, 0), horizon);
        println!("ROW flip answered phase={phase} view={TEST_VIEW_US} {row:?}");
        (TEST_VIEW_US - phase * ROUND_US, row)
    });
    for (left, row) in &rows {
        assert_eq!(row.ended, Some((*left, Exit::Deposed)));
        assert_eq!(
            (row.cause, row.views, row.misses, row.withheld),
            (Some(Cause::Flipped), 1, 0, None)
        );
        assert!(row.last_hit.is_none_or(|last| last < *left));
    }
    assert_eq!(rows.each_ref().map(|(_, row)| row.hits), [5, 3, 1, 0]);
}

#[test]
fn a_displaced_tenure_whose_views_fail_returns_bytes_until_a_peer_read_withholds_them() {
    for phase in [0, VIEW_ROUNDS / 2] {
        let run = |peers| {
            let row = displaced(phase, Reads::Unavailable, peers, JUMP, 3 * W_US);
            println!("ROW flip unavailable {peers:?} phase={phase} W={W_US} M={M_US} {row:?}");
            row
        };
        let (silent, failing, reading) =
            (run(Peers::Silent), run(Peers::Failing), run(Peers::Reading));
        assert_eq!(silent, failing);
        assert_eq!(
            (silent.withheld, silent.misses, &silent.ended, silent.cause),
            (None, 0, &None, None)
        );
        assert!(silent.last_hit.is_some_and(|last| last > 3 * W_US - JUMP.1));
        let withheld = reading.withheld.expect("a peer's later read withholds");
        assert!(withheld > W_US && withheld <= W_US + JUMP.1, "{withheld}");
        let first = reading.first_miss.expect("a withheld GET ends as a miss");
        assert!(first <= withheld + 5 * ROUND_US, "{first}");
        assert!(reading.hits > 0 && reading.last_hit.is_some_and(|last| last < first));
        assert_eq!((&reading.ended, reading.cause), (&None, None));
    }
}

#[test]
fn the_lone_withhold_stops_a_tenure_that_hears_no_peer_and_keeps_one_whose_peers_fail() {
    let under = |peers| {
        let row = displaced_under((true, None), 0, Reads::Unavailable, peers, JUMP, 3 * W_US);
        println!("ROW flip lone-withholds unavailable {peers:?} phase=0 {row:?}");
        row
    };
    let present = |peers| displaced(0, Reads::Unavailable, peers, JUMP, 3 * W_US);
    assert_eq!(under(Peers::Silent), present(Peers::Reading));
    assert_eq!(under(Peers::Reading), present(Peers::Reading));
    assert_eq!(under(Peers::Failing), present(Peers::Failing));
    let horizon = 20 * TEST_VIEW_US;
    let answered = displaced_under(
        (true, None),
        0,
        Reads::Answered,
        Peers::Silent,
        (0, 0),
        horizon,
    );
    let unarmed = displaced(0, Reads::Answered, Peers::Silent, (0, 0), horizon);
    assert_eq!(answered, unarmed);
}

#[test]
fn a_displaced_tenure_publishes_a_fill_behind_the_flip_and_under_the_withhold() {
    let horizon = 20 * TEST_VIEW_US;
    let behind = displaced_under(
        (false, Some(0)),
        0,
        Reads::Answered,
        Peers::Silent,
        (0, 0),
        horizon,
    );
    println!("ROW flip fill answered {behind:?}");
    assert_eq!(behind.filled, Some((ROUND_US, true)));
    let under = displaced_under(
        (false, Some(W_US + M_US)),
        0,
        Reads::Unavailable,
        Peers::Reading,
        JUMP,
        3 * W_US,
    );
    println!("ROW flip fill withheld {under:?}");
    let (at, published) = under.filled.expect("the FILL ended");
    assert!(published && under.withheld.is_some_and(|since| since < at));
}

#[test]
fn a_readmitted_predecessor_returns_bytes_until_its_next_report_or_answered_view() {
    for period in [5_000, 20_000] {
        let rounds = period / ROUND_US;
        for phase in [2, rounds / 2, rounds - 10] {
            let left = period - phase * ROUND_US;
            let failed = released(phase, Reads::Unavailable, true, (period, 0));
            println!("ROW release unavailable phase={phase} period={period} {failed:?}");
            assert_eq!((failed.cause, &failed.ended), (Some(Cause::Unheld), &None));
            assert!(failed.hits > 0, "{failed:?}");
            assert!(
                failed
                    .last_hit
                    .is_some_and(|last| last <= left + 2 * ROUND_US)
            );
            let answered = released(phase, Reads::Answered, true, (period, 0));
            println!("ROW release answered phase={phase} period={period} {answered:?}");
            let (at, exit) = answered.ended.clone().expect("a view ends the tenure");
            assert_eq!(exit, Exit::Deposed);
            assert!(at <= TEST_VIEW_US && answered.views == 1, "{answered:?}");
            assert!(
                answered
                    .last_hit
                    .is_none_or(|last| last <= at.min(left + 2 * ROUND_US))
            );
        }
    }
}

#[test]
fn a_predecessor_under_a_standing_reservation_returns_no_byte() {
    for reads in [Reads::Answered, Reads::Unavailable] {
        for phase in [2, 20, 40] {
            let row = released(phase, reads, false, (5_000, 0));
            println!("ROW standing {reads:?} phase={phase} period=5000 {row:?}");
            assert_eq!((row.hits, row.misses), (0, 0));
            assert!(matches!(row.cause, Some(Cause::Status(_))), "{row:?}");
            let (at, exit) = row.ended.expect("the status ends the tenure");
            assert_eq!(exit, Exit::Rerun(Rerun::Withdrawn));
            assert!(at <= 3 * ROUND_US, "{at}");
        }
    }
}

#[test]
fn a_pause_of_the_readmitted_predecessor_adds_no_byte_past_its_report_period() {
    let period = 5_000;
    for phase in [2, 20, 40] {
        let left = period - phase * ROUND_US;
        for pause in [3_000, 10_000, 30_000] {
            let row = released(phase, Reads::Unavailable, true, (period, pause));
            println!("ROW release pause={pause} phase={phase} period={period} {row:?}");
            assert_eq!(row.cause, Some(Cause::Unheld));
            assert!(row.last_hit.is_none_or(|last| last <= left + 2 * ROUND_US));
            assert!(pause < left || row.hits == 0, "{row:?}");
        }
    }
}
