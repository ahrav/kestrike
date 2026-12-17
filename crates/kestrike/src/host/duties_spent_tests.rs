//! When the shard record's chain ends at `LSN_LIMIT + 1`, the open returns `WriteRefused::Spent`.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::capture_tests::{GetRun, capture_duties_under, policy_every, replaced, shard_record};
use super::tests::{Filling, TEST_VIEW_US as VIEW_US, fill_step, periods, records};
use super::{Duties, Open};
use crate::failover::report::Observed;
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::warm_volume_at;
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::checkpoint::WriteRefused;
use crate::storage::device::sim::Media;

use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::{invalidation_of, object_key};
use crate::storage::{FillPublishError, InvalidateError, LSN_LIMIT, WorkBudget};

/// The record names a checkpoint of objects 1 to 4 and one suffix `[LSN_LIMIT, LSN_LIMIT + 1)` certified to its end,
/// whose one block replaces object 2 and holds the invalidation of object 3.
pub(crate) fn spent_volume() -> (Shared, Media) {
    let (store, media, _) = warm_volume_at(LSN_LIMIT, (1, 1), |replace, entries| {
        let three = (entries.iter()).find(|entry| entry.key == object_key(3));
        vec![
            replace,
            invalidation_of(three.expect("the checkpoint holds object 3")),
        ]
    });
    let record = shard_record(&store);
    let last = record.ancestry.as_slice().last().copied();
    assert_eq!(
        last.map(|suffix| suffix.end),
        Some(LSN_LIMIT + 1),
        "premise"
    );
    (store, media)
}

#[derive(Debug)]
pub(super) struct Spent {
    pub(super) opens: Vec<Result<bool, WriteRefused>>,
    pub(super) open: Open,
    pub(super) observed: Observed,
    pub(super) entry_spent: Option<bool>,
    pub(super) fill: Option<Result<(), FillPublishError>>,
    pub(super) invalidate: Option<Result<(), InvalidateError>>,
    pub(super) served: Vec<(u8, Fetched, Vec<u8>)>,
    /// The shard record's commits from the open's stop to the run's end.
    pub(super) writes: usize,
    pub(super) attempts: u32,
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

/// The run restarts over `volume`. After the open stops, the run sends GETs of objects 1 to 3, a FILL of object 9 and
/// an INVALIDATE of object 1. The run ends when every request has completed and at least twelve view periods have
/// elapsed since the open stopped.
fn spent_tenure(volume: (Shared, Media), capture: bool) -> (Spent, (Shared, Media)) {
    staged_over(volume, |mut stage| {
        let mut duties = if capture {
            capture_duties_under(&stage, policy_every(1_000_000))
        } else {
            let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
            let gates = (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            );
            let lane = Lane::inline(client, stage.storage);
            Duties::new(gates, lane, records(), None, bounds(), periods())
        };
        let (store, storage) = (stage.store.clone(), stage.storage);
        let stopped = Cell::new(None::<(u64, usize)>);
        let gets = RefCell::new(GetRun::new(&[1, 2, 3]));
        let (got, ended) = (Cell::new(false), Cell::new(false));
        let mut filling: Filling<'_> = None;
        let (mut fill, mut invalidate, mut entry_spent) = (None, None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if stopped.get().is_some() && !got.get() {
                    got.set(gets.borrow_mut().turn(rounds));
                }
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Stopped && stopped.get().is_none() {
                    stopped.set(Some((now, commits(&store))));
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
                }
                entry_spent = owner.report_entry(now, &duties.observed()).map(|e| e.spent);
                ended.set(got.get() && invalidate.is_some() && now >= at + 12 * VIEW_US);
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
    ];
    assert_eq!(spent.served, hits, "{case}: hits from the warm load");
    assert_eq!(spent.writes, 0, "{case}: no write behind the stop");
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
        let (first, volume) = spent_tenure(volume, capture);
        assert_stopped_on_spent(&first, before + 1, &format!("capture {capture}, first"));
        let (second, _) = spent_tenure(volume, capture);
        assert_stopped_on_spent(&second, before + 2, &format!("capture {capture}, restart"));
    }
}

#[test]
fn a_spent_refusal_settles_the_open_stopped_with_and_without_a_capture_policy_and_owes_no_reopen() {
    staged_over(
        crate::host::serve::tests::warm_volume_certified(0),
        |stage| {
            for capture in [true, false] {
                let mut duties = if capture {
                    capture_duties_under(&stage, policy_every(1_000_000))
                } else {
                    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
                    let gates = (
                        &HostGate::qualified(),
                        crate::failover::reconcile::StandbyGate::qualified(),
                    );
                    let lane = Lane::inline(client, stage.storage);
                    Duties::new(gates, lane, records(), None, bounds(), periods())
                };
                (duties.open, duties.writing) = (Open::Opening, true);
                duties.settle(Err(WriteRefused::Spent), Open::Opened, 0);
                let owed = (duties.capture.as_ref()).is_some_and(|capture| capture.publish_due);
                assert_eq!(
                    (duties.open, duties.open_again, owed, duties.writing),
                    (Open::Stopped, false, false, false),
                    "capture {capture}"
                );
                assert!(duties.observed().spent, "capture {capture}");
                let mut chain = capture_duties_under(&stage, policy_every(1_000_000));
                (chain.open, chain.writing) = (Open::Opening, true);
                chain.settle(Err(WriteRefused::Chain), Open::Opened, 0);
                let owed = (chain.capture.as_ref()).is_some_and(|capture| capture.publish_due);
                assert_eq!(
                    (chain.open, chain.open_again, owed, chain.observed().spent),
                    (Open::Opened, true, true, false),
                    "the control: a Chain refusal under a capture policy owes a reopen"
                );
            }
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
    let (unchecked, _) = spent_tenure(spent_volume(), true);
    PLANT.with(|plant| plant.set(None));
    let coded = WriteRefused::Store(StoreError::Codec(CodecError::Field));
    assert_eq!(unchecked.opens, [Err(coded)], "the codec names the state");
    assert_eq!(unchecked.open, Open::Stopped);
    assert_eq!(
        (unchecked.observed.spent, unchecked.entry_spent),
        (false, Some(false)),
        "the report reads no spent"
    );
}
