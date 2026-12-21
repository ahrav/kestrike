//! When the shard record's chain ends at `LSN_LIMIT + 1`, the open returns `WriteRefused::Spent`.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::capture_tests::{GetRun, capture_duties_under, policy_every, replaced, shard_record};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, fill_step, periods, records};
use super::{Duties, Open};
use crate::failover::report::Observed;
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::{restart_short_of_live, warm_volume_at};
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::checkpoint::WriteRefused;
use crate::storage::device::sim::Media;

use crate::storage::page_coverage::{Entry, Interval};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::{block_unit, invalidation_of, object_key, storage};
use crate::storage::{
    CacheVersion, FillPublishError, IO_UNIT, InvalidateError, LSN_LIMIT, MetadataOutcome,
    Readiness, WorkBudget,
};

/// The record names a checkpoint of objects 1 to 4 and one suffix `[LSN_LIMIT, LSN_LIMIT + 1)` certified to its end,
/// whose one block replaces object 2 and holds the invalidation of object 3.
pub(crate) fn spent_volume() -> (Shared, Media) {
    spent_volume_certified(1)
}

/// The record certifies the first `certified` blocks of the suffix described in [`spent_volume`].
fn spent_volume_certified(certified: u64) -> (Shared, Media) {
    let (store, media, _) = warm_volume_at(LSN_LIMIT, (certified, 1), |replace, entries| {
        let three = (entries.iter()).find(|entry| entry.key == object_key(3));
        vec![
            replace,
            invalidation_of(three.expect("the checkpoint holds object 3")),
        ]
    });
    let record = shard_record(&store);
    let reach = crate::failover::records::Reach::Shared;
    assert_eq!(record.reach, reach, "premise: the stand-in for ebs");
    let last = record.ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| suffix.end),
        Some(LSN_LIMIT + 1),
        "premise"
    );
    (store, media)
}

type Early = (Result<(), InvalidateError>, bool, Vec<Entry>, usize);

#[derive(Debug)]
pub(super) struct Spent {
    pub(super) opens: Vec<Result<bool, WriteRefused>>,
    pub(super) open: Open,
    pub(super) observed: Observed,
    pub(super) entry_spent: Option<bool>,
    pub(super) fill: Option<Result<(), FillPublishError>>,
    pub(super) invalidate: Option<Result<(), InvalidateError>>,
    /// The `invalidate_interval` result for object 9, a key outside the warm load's residents.
    pub(super) absent: Option<Result<(), InvalidateError>>,
    pub(super) direct: Option<Result<(), InvalidateError>>,
    pub(super) wire_sent: Option<bool>,
    pub(super) invalidated: bool,
    pub(super) held: usize,
    pub(super) early: Option<Early>,
    pub(super) covered: Option<(bool, bool)>,
    pub(super) served: Vec<(u8, Fetched, Vec<u8>)>,
    /// The shard record's, the volume record's and the coverage pages' commits from the open's stop to the run's end.
    pub(super) writes: usize,
    pub(super) attempts: u32,
}

/// The wire INVALIDATE and `invalidate_interval` use `ABSENT` for object 9.
pub(crate) const ABSENT: (u64, u64) = (0, 1 << 20);

fn absent_interval() -> Interval {
    let (low, high) = ABSENT;
    Interval::new(CacheVersion(low), CacheVersion(high)).expect("an ordered interval")
}

pub(crate) fn page_commits(store: &Shared) -> usize {
    let pages = shard_record(store).pages.get();
    let store = store.0.borrow();
    (0..pages)
        .map(|page| store.commit_count(&Key::Page(shard(), page)))
        .sum()
}

fn commits(store: &Shared) -> usize {
    let volume = Key::Volume(shard_record(store).active);
    let paged = page_commits(store);
    let store = store.0.borrow();
    store.commit_count(&Key::Shard(shard())) + store.commit_count(&volume) + paged
}

impl<S, L, P> Duties<'_, S, L, P>
where
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
    P: crate::storage::Platform,
{
    pub(crate) fn inline_opens(&mut self) -> Vec<Result<bool, WriteRefused>> {
        self.lane.inline_mut().opens().to_vec()
    }
}

fn duties_on<'w>(
    stage: &crate::host::serve::loop_tests::Stage<'w>,
    capture: bool,
) -> super::capture_tests::CaptureDuties<'w> {
    if capture {
        let duties = capture_duties_under(stage, policy_every(1_000_000));
        return duties.rolling(super::roll_tests::deadline());
    }
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let lane = Lane::inline(client, stage.storage);
    Duties::new(gates, lane, records(), None, bounds(), periods())
}

fn spent_tenure(volume: (Shared, Media), capture: bool, early: bool) -> (Spent, (Shared, Media)) {
    staged_over(volume, |mut stage| {
        let mut duties = duties_on(&stage, capture);
        let (store, storage) = (stage.store.clone(), stage.storage);
        let stopped = Cell::new(None::<(u64, usize)>);
        let gets = RefCell::new(GetRun::new(&[1, 2, 3, 9]));
        let (mutated, got, ended) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let (wired, acknowledged) = (Cell::new(None::<bool>), Cell::new(false));
        let mut filling: Filling<'_> = None;
        let (mut fill, mut invalidate, mut absent, mut entry_spent) = (None, None, None, None);
        let mut direct = None;
        let (mut held, mut pre, mut covered) = (0, None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let mut client = rounds.client.borrow_mut();
                acknowledged.set(acknowledged.get() || client.take_invalidated().is_some());
                let active = client.state() == crate::net::SessionState::Active;
                if mutated.get() && active && wired.get().is_none() {
                    let (low, high) = ABSENT;
                    wired.set(Some(client.invalidate(object_key(9), low, high).is_ok()));
                }
                drop(client);
                if mutated.get() && !got.get() {
                    got.set(gets.borrow_mut().turn(rounds));
                }
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let settled = matches!(duties.open, Open::Opened | Open::Stopped);
                if early && pre.is_none() && !settled && owner.readiness() == Readiness::Live {
                    let mut budget = WorkBudget::new(1 << 20);
                    let hold = owner.invalidate_interval(
                        &object_key(8),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
                    let mut acknowledged = Vec::new();
                    let written = owner.cover_pending(&mut client, &mut acknowledged, now);
                    let opens = duties.lane.inline_mut().opens().len();
                    pre = Some((hold.map(drop), written.is_ok(), acknowledged, opens));
                }
                if stopped.get().is_some() {
                    held = held.max(owner.held_invalidations());
                }
                let exit = duties.turn(owner, now);
                if duties.open == Open::Stopped && stopped.get().is_none() {
                    stopped.set(Some((now, commits(&store))));
                    let fencing = owner.coverage_mut().expect("the fencing");
                    let refused = |n| !fencing.admits(&object_key(n), CacheVersion(4));
                    covered = Some((refused(8), refused(9)));
                }
                let Some((at, _)) = stopped.get() else {
                    return exit;
                };
                if fill.is_none() {
                    fill = fill_step(owner, storage, &mut filling, 9);
                } else if invalidate.is_none() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let refused = owner.invalidate(&object_key(1), 4, &mut budget);
                    invalidate = Some(refused.map(drop));
                    direct = Some(owner.invalidate(&object_key(9), 4, &mut budget).map(drop));
                    let refused = owner.invalidate_interval(
                        &object_key(9),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    absent = Some(refused.map(drop));
                    mutated.set(true);
                }
                held = held.max(owner.held_invalidations());
                entry_spent = owner.report_entry(now, &duties.observed()).map(|e| e.spent);
                ended.set(got.get() && wired.get().is_some() && now >= at + 12 * VIEW_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, at_stop) = stopped.get().expect("the open stopped");
        let spent = Spent {
            opens: duties.lane.inline_mut().opens().to_vec(),
            open: duties.open,
            observed: duties.observed(),
            entry_spent,
            fill,
            invalidate,
            absent,
            direct,
            wire_sent: wired.get(),
            invalidated: acknowledged.get(),
            held,
            early: pre,
            covered,
            served: gets.into_inner().done,
            writes: commits(&store) - at_stop,
            attempts: shard_record(&store).attempts,
        };
        (spent, (store, stage.media.clone()))
    })
}

fn assert_stopped_on_spent(spent: &Spent, attempts: u32, case: &str) {
    assert_eq!(spent.opens, [Err(WriteRefused::Spent)], "{case}: one open");
    assert_eq!(
        (spent.open, spent.observed.spent),
        (Open::Stopped, true),
        "{case}"
    );
    assert_eq!(
        spent.entry_spent,
        Some(true),
        "{case}: the owner entry reads spent"
    );
    assert_eq!(spent.wire_sent, Some(true), "{case}: the wire INVALIDATE");
    assert!(
        !spent.invalidated,
        "{case}: no INVALIDATED reaches the client"
    );
    assert_eq!(spent.held, 0, "{case}: the owner holds no INVALIDATE");
    assert_eq!(spent.writes, 0, "{case}: no write behind the stop");
    assert_eq!(
        spent.absent,
        Some(Err(InvalidateError::History)),
        "{case}: object 9"
    );
    assert_eq!(
        spent.direct,
        Some(Err(InvalidateError::History)),
        "{case}: object 9, direct"
    );
    assert_eq!(spent.fill, Some(Err(FillPublishError::History)), "{case}");
    assert_eq!(
        spent.invalidate,
        Some(Err(InvalidateError::History)),
        "{case}"
    );
    let hits = [
        (1, Fetched::Complete, replaced(1)),
        (2, Fetched::Complete, replaced(2)),
        (3, Fetched::Missing, Vec::new()),
        (9, Fetched::Missing, Vec::new()),
    ];
    assert_eq!(spent.served, hits, "{case}: hits from the warm load");
    let observed = &spent.observed;
    assert_eq!(
        (
            observed.roll_due,
            observed.roll_active,
            observed.publication_due
        ),
        (None, Some(false), None),
        "{case}: no suffix step sampled the log and no roll runs"
    );
    assert_eq!(spent.attempts, attempts, "{case}: E");
}

#[test]
fn a_tenure_behind_a_spent_sequence_serves_hits_refuses_mutations_and_a_restart_holds_the_same() {
    for capture in [true, false] {
        let volume = spent_volume();
        let before = shard_record(&volume.0).attempts;
        let (first, volume) = spent_tenure(volume, capture, false);
        assert_stopped_on_spent(&first, before + 1, &format!("capture {capture}, first"));
        let (second, _) = spent_tenure(volume, capture, false);
        assert_stopped_on_spent(&second, before + 2, &format!("capture {capture}, restart"));
        assert_eq!(
            (first.covered, second.covered),
            (Some((false, false)), Some((false, false))),
            "capture {capture}: a refused INVALIDATE leaves object 9 outside the coverage"
        );
    }
}

#[test]
fn a_spent_open_certifies_the_block_its_load_read_and_a_later_hole_in_it_holds_the_restart() {
    let volume = spent_volume_certified(0);
    let before = shard_record(&volume.0).attempts;
    let (first, (store, media)) = spent_tenure(volume, false, false);
    assert_stopped_on_spent(&first, before + 1, "uncertified, first");
    let last = shard_record(&store).ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| (suffix.certified, suffix.end)),
        Some((LSN_LIMIT + 1, LSN_LIMIT + 1)),
        "the open certified the block ahead of its stop"
    );
    let at = block_unit(LSN_LIMIT) as usize * IO_UNIT;
    (media.borrow_mut()[at..at + IO_UNIT].iter_mut()).for_each(|byte| *byte = !*byte);
    let (exit, outcome) = restart_short_of_live((&store, &own_holds(), &media), || storage(1));
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    assert!(
        matches!(outcome, Some(MetadataOutcome::Unloadable(_))),
        "{outcome:?}"
    );
}

/// The coverage page acknowledges object 8's INVALIDATE before any open, and the entry stands covered at the `Spent`
/// stop and behind the restart's fence.
#[test]
fn an_invalidate_a_coverage_page_acknowledged_before_the_open_settled_stands_covered_behind_a_restart()
 {
    let volume = spent_volume();
    let before = shard_record(&volume.0).attempts;
    let (first, volume) = spent_tenure(volume, false, true);
    let (hold, written, acknowledged, opens) = first.early.clone().expect("the early INVALIDATE");
    assert_eq!(
        (hold, written, opens),
        (Ok(()), true, 0),
        "held and written ahead of any open"
    );
    assert_eq!(
        acknowledged,
        [(object_key(8), absent_interval())],
        "the page write acknowledged it"
    );
    assert_stopped_on_spent(&first, before + 1, "early, first");
    assert_eq!(
        first.covered,
        Some((true, false)),
        "early, first: object 8 covered at the stop"
    );
    let (second, _) = spent_tenure(volume, false, false);
    assert_stopped_on_spent(&second, before + 2, "early, restart");
    assert_eq!(
        second.covered,
        Some((true, false)),
        "the restart's fence carries the acknowledged INVALIDATE of object 8"
    );
}

#[test]
fn a_spent_refusal_settles_the_open_stopped_with_and_without_a_capture_policy_and_owes_no_reopen() {
    staged_over(
        crate::host::serve::tests::warm_volume_certified(0),
        |stage| {
            for capture in [true, false] {
                let mut duties = duties_on(&stage, capture);
                (duties.open, duties.writing) = (Open::Opening, true);
                duties.settle(Err(WriteRefused::Spent), Open::Opened, 0);
                let owed = (duties.capture.as_ref()).is_some_and(|capture| capture.publish_due);
                assert_eq!(
                    (duties.open, duties.open_again, owed, duties.writing),
                    (Open::Stopped, false, false, false),
                    "capture {capture}"
                );
                assert!(duties.observed().spent, "capture {capture}");
            }
            let mut chain = capture_duties_under(&stage, policy_every(1_000_000));
            (chain.open, chain.writing) = (Open::Opening, true);
            chain.settle(Err(WriteRefused::Chain), Open::Opened, 0);
            let owed = (chain.capture.as_ref()).is_some_and(|capture| capture.publish_due);
            assert_eq!(
                (chain.open, chain.open_again, owed, chain.observed().spent),
                (Open::Opened, true, true, false),
                "the control: a Chain refusal under a capture policy owes a reopen"
            );
        },
    );
}

#[test]
fn negative_control_an_open_without_the_spent_check_stops_on_a_codec_error_and_the_entry_reads_no_spent()
 {
    use crate::failover::records::CodecError;
    use crate::storage::checkpoint::{PLANT, Plant};
    use crate::storage::store::StoreError;
    PLANT.with(|plant| plant.set(Some(Plant::Unspent)));
    let (unchecked, _) = spent_tenure(spent_volume(), true, false);
    PLANT.with(|plant| plant.set(None));
    let coded = WriteRefused::Store(StoreError::Codec(CodecError::Field));
    assert_eq!(unchecked.opens, [Err(coded)], "the codec names the state");
    assert_eq!(unchecked.open, Open::Stopped);
    assert_eq!(
        (unchecked.observed.spent, unchecked.entry_spent),
        (false, Some(false)),
        "the report reads no spent"
    );
    assert_eq!(
        (unchecked.absent, unchecked.direct, unchecked.invalidated),
        (Some(Ok(())), Some(Ok(())), true),
        "the mutation latch follows a Spent stop alone: object 9's INVALIDATE is held and acknowledged"
    );
    assert!(
        unchecked.held >= 1 && unchecked.writes >= 1,
        "the control holds the pair and writes its page: {} held, {} writes",
        unchecked.held,
        unchecked.writes
    );
}

#[test]
fn negative_control_a_spent_stop_without_the_mutation_latch_acknowledges_an_absent_keys_invalidate()
{
    use crate::storage::checkpoint::{PLANT, Plant};
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let (unlatched, _) = spent_tenure(spent_volume(), false, false);
    PLANT.with(|plant| plant.set(None));
    assert_eq!(unlatched.opens, [Err(WriteRefused::Spent)], "one open");
    assert_eq!(
        (unlatched.open, unlatched.observed.spent),
        (Open::Stopped, true),
        "the stop stands"
    );
    assert_eq!(
        (unlatched.absent, unlatched.direct, unlatched.invalidated),
        (Some(Ok(())), Some(Ok(())), true),
        "the wire INVALIDATE is acknowledged"
    );
}

type Refused = (Result<(), InvalidateError>, Result<(), InvalidateError>);

fn refusals_at_the_stop() -> [Refused; 3] {
    use crate::failover::serving::{Cause, Event};
    staged_over(spent_volume(), |mut stage| {
        let mut duties = duties_on(&stage, false);
        let storage = stage.storage;
        let mut refusals = None;
        stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Stopped {
                    return exit;
                }
                let mut budget = WorkBudget::new(1 << 20);
                let mut refused = |owner: &mut crate::host::serve::loop_tests::TestOwner<'_>| {
                    let direct = owner.invalidate(&object_key(9), 4, &mut budget);
                    let held = owner.invalidate_interval(
                        &object_key(9),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    (direct.map(drop), held.map(drop))
                };
                let serving = refused(owner);
                storage.close();
                let closed = refused(owner);
                owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                refusals = Some([serving, closed, refused(owner)]);
                Some(Exit::Stopped)
            },
        );
        refusals.expect("the open stopped")
    })
}

#[test]
fn the_latch_reads_history_while_the_authority_serves_and_withdrawn_once_it_withdrew() {
    use crate::storage::checkpoint::{PLANT, Plant};
    let [serving, closed, withdrawn] = refusals_at_the_stop();
    let history = Err(InvalidateError::History);
    assert_eq!(serving, (history, history), "the authority serves");
    let shut = Err(InvalidateError::Closed);
    assert_eq!(
        closed,
        (shut, history),
        "the storage closed: the direct INVALIDATE reads Closed"
    );
    let gone = Err(InvalidateError::Withdrawn);
    assert_eq!(
        withdrawn,
        (shut, gone),
        "the authority withdrew as well: the interval INVALIDATE reads Withdrawn"
    );
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let [serving, ..] = refusals_at_the_stop();
    PLANT.with(|plant| plant.set(None));
    assert_eq!(
        serving,
        (Ok(()), Ok(())),
        "the control: without the latch both INVALIDATEs of the absent key succeed"
    );
}

#[derive(Debug)]
struct Flight {
    hold: Result<(), InvalidateError>,
    held: (usize, usize),
    ended: bool,
    acknowledged: Vec<Entry>,
    covered: bool,
}

fn flight_at_the_stop(volume: (Shared, Media)) -> (Flight, (Shared, Media)) {
    use crate::storage::page_coverage::Cover;
    staged_over(volume, |mut stage| {
        let mut duties = duties_on(&stage, false);
        let store = stage.store.clone();
        let (mut flight, mut seen) = (None, None);
        stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let settled = matches!(duties.open, Open::Opened | Open::Stopped);
                if flight.is_none() && !settled && owner.readiness() == Readiness::Live {
                    let mut budget = WorkBudget::new(1 << 20);
                    let hold = owner.invalidate_interval(
                        &object_key(8),
                        absent_interval(),
                        4,
                        &mut budget,
                    );
                    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
                    let begun = owner.cover_begin(None, now).expect("the fencing stands");
                    let mut request = begun.expect("the held pair starts a page write");
                    let (before, mut acknowledged) = (page_commits(&store), Vec::new());
                    let reply = loop {
                        let reply = request.run(&mut client);
                        if page_commits(&store) > before {
                            break reply;
                        }
                        match owner.cover_end(reply, &mut acknowledged, now) {
                            Ok(Cover::Next(next)) => request = next,
                            other => panic!("the write ended ahead of its commit: {other:?}"),
                        }
                    };
                    assert!(acknowledged.is_empty(), "the committing reply is in flight");
                    flight = Some((hold.map(drop), reply, owner.held_invalidations()));
                }
                let exit = duties.turn(owner, now);
                if duties.open != Open::Stopped {
                    return exit;
                }
                let (hold, reply, held) =
                    flight.take().expect("the pair was held ahead of the stop");
                let at_stop = owner.held_invalidations();
                let mut acknowledged = Vec::new();
                let ended = owner.cover_end(reply, &mut acknowledged, now).is_ok();
                let fencing = owner.coverage_mut().expect("the fencing");
                seen = Some(Flight {
                    hold,
                    held: (held, at_stop),
                    ended,
                    acknowledged,
                    covered: !fencing.admits(&object_key(8), CacheVersion(4)),
                });
                Some(Exit::Stopped)
            },
        );
        (
            seen.expect("the open stopped"),
            (store, stage.media.clone()),
        )
    })
}

#[test]
fn a_page_write_in_flight_at_the_stop_acknowledges_nothing_and_its_committed_page_stands_behind_a_restart()
 {
    use crate::storage::checkpoint::{PLANT, Plant};
    let (flight, volume) = flight_at_the_stop(spent_volume());
    assert_eq!(
        (flight.hold, flight.held),
        (Ok(()), (1, 0)),
        "held ahead of the stop, dropped at it"
    );
    assert!(flight.ended, "the reply ends its write");
    assert_eq!(flight.acknowledged, [], "the latch acknowledges nothing");
    assert!(flight.covered, "object 8 stays covered at the stop");
    let (restart, _) = spent_tenure(volume, false, false);
    assert_eq!(
        restart.covered,
        Some((true, false)),
        "the restart's fence carries the page that committed"
    );
    PLANT.with(|plant| plant.set(Some(Plant::Unlatched)));
    let (unlatched, _) = flight_at_the_stop(spent_volume());
    PLANT.with(|plant| plant.set(None));
    assert_eq!(
        (unlatched.held, unlatched.acknowledged),
        ((1, 1), vec![(object_key(8), absent_interval())]),
        "the control: without the latch the reply acknowledges the pair"
    );
}
